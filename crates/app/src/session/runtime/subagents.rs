//! 子代理派发账本（**内存态**，符合 `pf-context::state` 契约：内存为主、
//! 不落盘、丢了大不了重建）。
//!
//! 为什么需要这一层：派发入口只有一个（扩展 pf-subagents 的 `subagent` 工具
//! `spawn` / `resume` 动作 → `SubagentManager`），但调用它的人有两种——模型
//! 直接调，或 codemode 脚本里的 `tools.subagent`。后者在 transcript 里只留一个 `codemode` 块
//! （内层调用仅存进父块的 `nestedCalls`，且有损），**扫消息永远看不见**：
//! 2026-11-08 实测一轮派 3 个、点阵 0 个；而更根本的病是渲染层在每次重建
//! 时全量重扫 transcript 反推状态，没有会话状态层。
//!
//! 真源是 pi 进程里的 `SubagentManager.descriptors()`；宿主侧只保留它的
//! 内存副本，靠 pi 的事件流增量喂（两条 `tool_execution_*` 对两种调用者
//! 一视同仁）：
//! - `tool_execution_start{toolCallId, toolName, args}` —— 派发
//! - `tool_execution_end{result.details: child_id / stop_reason}` —— 终态
//! - `subagent-settled` 条目 / `subagent-completion` 消息 —— 按 child_id
//!   补终态（后台派发的 toolResult 只是 ack）
//!
//! 四工具合一（2026-12-09）后同一个 `subagent` 工具还承载三个控制动作
//! （`list` / `send_message` / `interrupt`）：它们没有子会话、没有终态，
//! **不进账本**（进了一条就是一行永远转圈的幽灵卡——上一轮整合的真机
//! bug）。每一次判类都经 [`classify_args`] / [`classify_block`] /
//! [`classify_details`]，消费方不得再按工具名硬判。
//!
//! 会话重开（`project_rpc_messages` 整表替换）时用 [`SubagentLedger::reset_and_seed`]
//! 从快照一次性重建：历史轮次只能从 transcript 的派发块恢复（嵌套
//! 调用留不下块，历史点无法回放——本会话内实时路径不受影响）。

use std::collections::{HashMap, HashSet};

use crate::session::messages::Msg;
use crate::session::subagent_panel::DotTone;

/// 扩展 pf-subagents 注册的统一工具名（`extensions/pf-subagents/src/index.ts`
/// `TOOL_NAME`）：一次调用 = 一个 `action`，派发（`spawn` / `resume`）与
/// 控制（`list` / `send_message` / `interrupt`）同名不同类。
pub(crate) const SUBAGENT_TOOL: &str = "subagent";
/// 四工具时代的派发工具名：合并前转录里的块与结果仍挂在它名下——它只做
/// 派发，一律按派发处理。
pub(crate) const AGENT_TOOL: &str = "agent";

/// 一次子代理工具调用的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubagentCall {
    /// `spawn` / `resume`：占账本一行、有子会话、有终态。
    Dispatch,
    /// `list` / `send_message` / `interrupt`：没有子会话、没有终态，只是一张
    /// 普通工具卡。
    Control,
}

/// 是否子代理工具族（统一工具或旧派发名）。
pub(crate) fn is_subagent_tool(tool_name: &str) -> bool {
    tool_name == SUBAGENT_TOOL || tool_name == AGENT_TOOL
}

/// 调用参数（或结果 details）里的 `action` 是否派发动作。参数校验挡在 pi
/// 侧（缺 action 的调用根本不会执行），所以 None 只可能是宿主无法判类的
/// 场景。
fn is_dispatch_action(value: Option<&serde_json::Value>) -> bool {
    matches!(
        value.and_then(|v| v.get("action")).and_then(|v| v.as_str()),
        Some("spawn" | "resume")
    )
}

/// 按**调用参数**判类（`tool_execution_start.args`）。旧名一律派发；统一
/// 工具看 `args.action`，不是派发动作（含缺失）一律控制——宁可少一行，不能
/// 多一行幽灵卡。
pub(crate) fn classify_args(
    tool_name: &str,
    args: Option<&serde_json::Value>,
) -> Option<SubagentCall> {
    match tool_name {
        AGENT_TOOL => Some(SubagentCall::Dispatch),
        SUBAGENT_TOOL => Some(if is_dispatch_action(args) {
            SubagentCall::Dispatch
        } else {
            SubagentCall::Control
        }),
        _ => None,
    }
}

/// 按**块的 args 原文**判类（transcript 块 / 流式半截 JSON）。完整 JSON 走
/// [`classify_args`]；解析失败（流式生成中）时读 `"action"` 键后面已生成
/// 的值片段（可能只有一两个字母）：片段只与控制动作词前缀匹配才算控制，
/// 有歧义（`s`：spawn / send_message 皆可）或还没写到 action 一律按派发——
/// 派发卡从首帧起就该是子代理卡，args 收齐后判类自然转精确。
pub(crate) fn classify_block(tool_name: &str, args: &str) -> Option<SubagentCall> {
    if tool_name != SUBAGENT_TOOL {
        return classify_args(tool_name, None);
    }
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(args) {
        return classify_args(tool_name, Some(&v));
    }
    const CONTROL: [&str; 3] = ["list", "send_message", "interrupt"];
    const DISPATCH: [&str; 2] = ["spawn", "resume"];
    // `"action"` 键之后、第一个引号起、到下一个引号（或末尾）止 = 值片段
    let value = args
        .split("\"action\"")
        .nth(1)
        .and_then(|rest| rest.split('"').nth(1))
        .unwrap_or("");
    let only_control = !value.is_empty()
        && CONTROL.iter().any(|w| w.starts_with(value))
        && !DISPATCH.iter().any(|w| w.starts_with(value));
    Some(if only_control {
        SubagentCall::Control
    } else {
        SubagentCall::Dispatch
    })
}

/// 按**结果 details** 判类（`tool_execution_end` / toolResult）。统一工具的
/// details 带 `action`（控制动作成功/失败都带）；没有 `action` 的只会是
/// 派发失败（抛错路径没有 details），按派发算才能落「派发失败」卡。
pub(crate) fn classify_details(
    tool_name: &str,
    details: Option<&serde_json::Value>,
) -> Option<SubagentCall> {
    if tool_name != SUBAGENT_TOOL {
        return classify_args(tool_name, None);
    }
    Some(
        match details
            .and_then(|d| d.get("action"))
            .and_then(|v| v.as_str())
        {
            Some("spawn" | "resume") => SubagentCall::Dispatch,
            Some("list" | "send_message" | "interrupt") => SubagentCall::Control,
            _ => SubagentCall::Dispatch,
        },
    )
}

/// 派发调用的展示字段 + 子会话文件（账本 / 面板 / 子会话标题同源）。
#[derive(Debug, Default, Clone)]
pub(crate) struct DispatchIdentity {
    pub label: Option<String>,
    pub profile: Option<String>,
    /// `label` 不是模型给的，是 `resume` 的 `message` 前 25 字凑的：ack 一到
    /// （details.label = 谱系继承来的名字，044-5 §3）就该被盖掉。
    pub label_is_fallback: bool,
    /// `resume` 的 `sessionFile`：调用参数里就有，不必等 ack——续跑那一行
    /// 首帧就能按子会话文件并回它所属的代理。
    pub session_file: Option<String>,
}

/// `label` 与 `profile` 原样取 args；`resume` 没有 label（续聊沿用原子代理
/// 的名，args 里不带），退回 `message` 前 25 字——否则面板行标题退化成
/// call 号。
pub(crate) fn dispatch_identity(args: &serde_json::Value) -> DispatchIdentity {
    let pick = |key: &str| {
        args.get(key)
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let resume = args.get("action").and_then(|v| v.as_str()) == Some("resume");
    let label = pick("label");
    DispatchIdentity {
        label_is_fallback: resume && label.is_none(),
        label: label.or_else(|| {
            resume
                .then(|| pick("message").map(|m| m.chars().take(25).collect()))
                .flatten()
        }),
        profile: pick("profile"),
        session_file: if resume { pick("sessionFile") } else { None },
    }
}

/// 只要两个展示字段的调用方（工具卡 / 快照种子）。
pub(crate) fn dispatch_labels(args: &serde_json::Value) -> (Option<String>, Option<String>) {
    let identity = dispatch_identity(args);
    (identity.label, identity.profile)
}

/// 子会话终态（与扩展 `SubagentResult.stopReason` 同口径）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChildStatus {
    Running,
    Completed,
    Aborted,
    MaxTurns,
    Error,
    /// 被拒（并发满/参数/深度）：**根本没派出去**，点阵不画（点 = 子代理
    /// 数，不是调用数；`CAPACITY_REACHED` 此前会被画成红点）。
    Rejected,
}

impl ChildStatus {
    /// 点色：**四桶语义**（2026-11-30 用户定规：成功青 / 错误红 / 叫停与
    /// 意外中止黄 / 取消灰），所有任务一视同仁；唯一例外是 Running 也走中性
    /// 灰——background 交付下轮可能先收尾，accent 会让已结束的轮看起来还在
    /// 活动。终态映射经 [`crate::tasks::registry::subagent_status`]，
    /// 本函数只做「四桶 → 视图色」。
    /// 导航第三行点阵已删（2026-11-30 用户定夺），现仅测试观察口使用。
    #[cfg(test)]
    pub(crate) fn tone(self) -> DotTone {
        use pf_context::domain::tasks::TaskStatus;
        match crate::tasks::registry::subagent_status(self) {
            TaskStatus::Running => DotTone::Muted,
            TaskStatus::Completed => DotTone::Notice,
            TaskStatus::Failed => DotTone::Danger,
            TaskStatus::Killed | TaskStatus::Lost => DotTone::Warn,
            // aborted / max_turns / rejected：没跑出结果，橙/灰按视图定
            TaskStatus::Stopped => DotTone::Warn,
            TaskStatus::Cancelled => DotTone::Muted,
        }
    }

    /// 是否占一个点（被拒不占）。仅测试观察口使用（导航点阵已删）。
    #[cfg(test)]
    fn drawn(self) -> bool {
        !matches!(self, ChildStatus::Rejected)
    }

    pub(crate) fn from_stop(stop: &str) -> Self {
        match stop {
            "completed" => ChildStatus::Completed,
            "aborted" => ChildStatus::Aborted,
            "max_turns" => ChildStatus::MaxTurns,
            // 未知终态按异常红处理（与会话列表状态槽同口径）
            _ => ChildStatus::Error,
        }
    }

    fn from_tone(tone: DotTone) -> Self {
        match tone {
            DotTone::Muted => ChildStatus::Running,
            DotTone::Notice => ChildStatus::Completed,
            DotTone::Warn => ChildStatus::Aborted,
            DotTone::Danger => ChildStatus::Error,
        }
    }
}

/// 一次派发的记录。`tool_call_id` 是 pi 的调用 id：直调 = `agent` 调用 id，
/// 嵌套 = `"<codemode 调用 id>/N"`（`NestedToolCallRunner` 的构造法）。
#[derive(Debug, Clone)]
pub(crate) struct ChildRecord {
    /// 嵌套派发时指向发起它的工具调用（codemode）；`None` = 模型直调。
    pub parent_tool_call_id: Option<String>,
    /// 派发时刻的轮序（第 n 条 User 消息 = 第 n 轮，0 基）——**定格**在派发
    /// 那一刻，不随之后到达的消息改写（旧投影实现的差一错根源）。
    pub turn: usize,
    pub label: Option<String>,
    /// `label` 是 resume 的 message 前缀凑的（见 [`dispatch_identity`]）：
    /// ack / 流式帧带继承来的名字时盖掉。
    label_is_fallback: bool,
    pub profile: Option<String>,
    pub child_id: Option<String>,
    pub status: ChildStatus,
    /// 这一行自己的子会话文件（派发 details 的 `session_file`，ack / 流式
    /// 首帧 / 块 details 同源）。面板行点标题**直接用它**，不再按 child_id
    /// 反查消息：childId 每次进程重启从 sub-1 重编号，重开的会话里历史与
    /// 本轮的 sub-2 并存，按 child_id 取首条会打开别的子会话
    /// （2026-12-10 真机：菜单末项点了开的不是它自己的续跑会话）。
    pub session_file: Option<String>,
    /// 派发时所在分支代号（095-0-C/D4）：fork 后旧代记录不再渲染、不再收
    /// 终态（settle 会记 miss 台账）。
    pub branch_gen: u64,
    /// 派发时刻（Unix ms；0 = 未知——transcript 快照重建的行没有时间戳）。
    /// 面板「运行时长」用它算 `now - started_at_ms`。
    pub started_at_ms: i64,
    /// 收尾时刻（Unix ms；0 = 还在跑 / 未知）。面板结束行按它倒序。
    pub settled_at_ms: i64,
    /// 快照重建行携带的 pi 工具时长（result 到达 − 消息开始，秒）。
    /// 实时行 None（走 started/settled 时间戳口径）；时间戳未知（0）的
    /// 重建行用它兜底显「运行时长」——2026-11-30 报障：重开后台账全不显。
    pub replay_duration_s: Option<i64>,
}

impl ChildRecord {
    /// 收尾 / 流式帧带来的名字与 profile（续跑时是谱系继承来的，044-5 §3）。
    /// 模型自己给的 `label` 不被盖；只有空着或还是 message 前缀凑的才换。
    /// 返回是否有改动。
    fn take_identity(&mut self, label: Option<String>, profile: Option<String>) -> bool {
        let mut changed = false;
        if let Some(label) = label {
            if (self.label.is_none() || self.label_is_fallback)
                && self.label.as_deref() != Some(label.as_str())
            {
                self.label = Some(label);
                changed = true;
            }
            if self.label_is_fallback {
                self.label_is_fallback = false;
            }
        }
        if let Some(profile) = profile {
            if self.profile.as_deref() != Some(profile.as_str()) {
                self.profile = Some(profile);
                changed = true;
            }
        }
        changed
    }
}

#[derive(Debug, Default)]
pub(crate) struct SubagentLedger {
    /// 派发顺序（去重后的 `tool_call_id`）；点阵按它取记录
    order: Vec<String>,
    by_call: HashMap<String, ChildRecord>,
    /// 已 start、尚未 end 的控制调用 id：控制结果的 details 本就带 action，
    /// 这里兜住 details 缺失的收尾（pi 侧异常收尾）——它们绝不能落成派发行。
    control_calls: HashSet<String>,
    /// 账本修订号（095-1 统一面板）：任何写入都 +1，Chat 的 120ms 泵只比
    /// 这个数决定是否重建子代理列表，不每拍遍历记录。
    rev: u64,
}

impl SubagentLedger {
    /// 派发（`tool_execution_start`）。非派发工具直接忽略，返回 false。
    pub(crate) fn start(
        &mut self,
        tool_call_id: &str,
        tool_name: &str,
        parent_tool_call_id: Option<&str>,
        turn: usize,
        args: Option<&serde_json::Value>,
        branch_gen: u64,
    ) -> bool {
        if tool_call_id.is_empty() {
            return false;
        }
        match classify_args(tool_name, args) {
            Some(SubagentCall::Dispatch) => {}
            Some(SubagentCall::Control) => {
                self.control_calls.insert(tool_call_id.to_string());
                return false;
            }
            None => return false,
        }
        let args = args.unwrap_or(&serde_json::Value::Null);
        let identity = dispatch_identity(args);
        if let Some(rec) = self.by_call.get_mut(tool_call_id) {
            // 重放 / 与快照种子撞车：只补派发面（轮序以种子为准）
            rec.parent_tool_call_id = parent_tool_call_id.map(str::to_string);
            rec.label = identity.label;
            rec.profile = identity.profile;
            rec.label_is_fallback = identity.label_is_fallback;
            if rec.session_file.is_none() {
                rec.session_file = identity.session_file;
            }
            self.bump();
            return true;
        }
        self.order.push(tool_call_id.to_string());
        self.by_call.insert(
            tool_call_id.to_string(),
            ChildRecord {
                parent_tool_call_id: parent_tool_call_id.map(str::to_string),
                turn,
                label: identity.label,
                label_is_fallback: identity.label_is_fallback,
                profile: identity.profile,
                child_id: None,
                // resume：子会话文件首帧即知（044-5 §3）；spawn 等 ack
                session_file: identity.session_file,
                status: ChildStatus::Running,
                branch_gen,
                started_at_ms: crate::services::format::now_ms(),
                settled_at_ms: 0,
                replay_duration_s: None,
            },
        );
        self.bump();
        true
    }

    /// 收尾（`tool_execution_end`）。`fallback_turn` 用于没有派发记录就收到
    /// 终态的情形（快照重建后仍在飞的子代理）。
    pub(crate) fn finish(
        &mut self,
        tool_call_id: &str,
        tool_name: &str,
        is_error: bool,
        details: Option<&serde_json::Value>,
        fallback_turn: usize,
        branch_gen: u64,
    ) -> bool {
        if tool_call_id.is_empty() {
            return false;
        }
        // 已 start 的控制调用：收尾时 details 缺 action（pi 侧异常收尾）也绝不
        // 落成派发行——start 记下的类别优先于收尾的猜测
        let class = if self.control_calls.remove(tool_call_id) {
            Some(SubagentCall::Control)
        } else {
            classify_details(tool_name, details)
        };
        match class {
            Some(SubagentCall::Dispatch) => {}
            Some(SubagentCall::Control) => return false,
            None => return false,
        }
        let child_id = details
            .and_then(|d| d.get("child_id"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let stop = details
            .and_then(|d| d.get("stop_reason"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let detail_status = details
            .and_then(|d| d.get("status"))
            .and_then(|v| v.as_str());
        let session_file = details
            .and_then(|d| d.get("session_file"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        // 续跑继承来的名字 / profile（044-5 §3：resume 的 args 不带，ack 的
        // details 带）——谱系没查到时 details 也没有，兜底标题保留
        let label = details
            .and_then(|d| d.get("label"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let profile = details
            .and_then(|d| d.get("profile"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let status = match (stop.as_deref(), is_error, detail_status) {
            (Some(s), _, _) => ChildStatus::from_stop(s),
            // 后台派发（`delivery: parent`）的 toolResult 只是回执：
            // `status=started/running` 不是终态，终态另走 subagent-settled /
            // completion 消息（按 child_id 归位）
            (None, _, Some("started" | "running")) => ChildStatus::Running,
            // 没有终态字段的失败且没拿到 child_id = 准入就被拒（capacity /
            // 参数 / 深度），子代理从未存在
            (None, true, _) if child_id.is_none() => ChildStatus::Rejected,
            (None, true, _) => ChildStatus::Error,
            // 有的后端/前台派发只回结果不带 stop_reason：按成功算
            (None, false, _) => ChildStatus::Completed,
        };
        match self.by_call.get_mut(tool_call_id) {
            Some(rec) => {
                if child_id.is_some() {
                    rec.child_id = child_id;
                }
                if session_file.is_some() {
                    rec.session_file = session_file;
                }
                rec.take_identity(label, profile);
                rec.status = status;
                if !matches!(status, ChildStatus::Running) {
                    rec.settled_at_ms = crate::services::format::now_ms();
                }
            }
            None => {
                let terminal = !matches!(status, ChildStatus::Running);
                self.order.push(tool_call_id.to_string());
                self.by_call.insert(
                    tool_call_id.to_string(),
                    ChildRecord {
                        parent_tool_call_id: None,
                        turn: fallback_turn,
                        label,
                        label_is_fallback: false,
                        profile,
                        child_id,
                        session_file,
                        status,
                        branch_gen,
                        // 没有派发记录（快照重建）：起点未知，终点按收到终态算
                        started_at_ms: 0,
                        settled_at_ms: if terminal {
                            crate::services::format::now_ms()
                        } else {
                            0
                        },
                        replay_duration_s: None,
                    },
                );
            }
        }
        self.bump();
        true
    }

    /// 运行中状态回填（`tool_execution_update.partialResult.details`，前台
    /// 派发先给 `status=running` + `child_id`）——补 child_id /
    /// session_file / 继承来的 label / profile，不动终态。
    pub(crate) fn touch(&mut self, tool_call_id: &str, details: &serde_json::Value) -> bool {
        let cid = details.get("child_id").and_then(|v| v.as_str());
        let sf = details
            .get("session_file")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let pick = |key: &str| {
            details
                .get(key)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let label = pick("label");
        let profile = pick("profile");
        let Some(rec) = self.by_call.get_mut(tool_call_id) else {
            return false;
        };
        let child_changed = cid.is_some() && rec.child_id.as_deref() != cid;
        let file_changed = sf.is_some() && rec.session_file.as_deref() != sf;
        let mut identity_changed = false;
        if let Some(label) = label {
            identity_changed = rec.take_identity(Some(label), profile);
        } else if let Some(profile) = profile {
            identity_changed = rec.take_identity(None, Some(profile));
        }
        if !child_changed && !file_changed && !identity_changed {
            return false;
        }
        if child_changed {
            rec.child_id = cid.map(str::to_string);
        }
        if file_changed {
            rec.session_file = sf.map(str::to_string);
        }
        self.bump();
        true
    }

    /// 按 `child_id` 补终态（`subagent-settled` 条目 / `subagent-completion`
    /// 消息）：后台派发的 toolResult 只是 ack，终态走这两条。
    ///
    /// 不命中 = 该 child 属于别的分支/别的会话（fork 后账本只留本代）：
    /// 显式按代数记一条台账，不再当「良性空转」静默吞掉（095-0-C）。
    ///
    /// **childId 每次进程重启从 sub-1 重编号**（扩展 ledger.ts 注）：重开的
    /// 会话里，历史种子的 sub-2 与本轮实时的 sub-2 并存。终态只落给**尚未
    /// 收口**（Running）的记录——多条都未收口就都落；全部已收口时只看最近
    /// 一条（同值幂等返回 false，异值按新终态改写）。旧实现按 HashMap 任意序
    /// 取第一条、同值即 return：撞上历史行，本轮那条就永远转圈（2026-12-10
    /// 真机：续跑的子代理已完成，fn bar 仍「子代理 1」、行上还有停止框）。
    pub(crate) fn settle(&mut self, child_id: &str, stop: Option<&str>, branch_gen: u64) -> bool {
        let Some(stop) = stop else { return false };
        let status = ChildStatus::from_stop(stop);
        let changed = {
            let mut matched: Vec<&mut ChildRecord> = self
                .by_call
                .values_mut()
                .filter(|rec| {
                    rec.child_id.as_deref() == Some(child_id) && rec.branch_gen == branch_gen
                })
                .collect();
            if matched.is_empty() {
                None
            } else {
                if !matched.iter().any(|rec| rec.status == ChildStatus::Running) {
                    // 全部已收口：只留最近一条（started_at_ms 最大），不看任意序
                    matched.sort_by_key(|rec| std::cmp::Reverse(rec.started_at_ms));
                    matched.truncate(1);
                }
                let now = crate::services::format::now_ms();
                let mut changed = false;
                for rec in matched {
                    if rec.status != status {
                        rec.status = status;
                        rec.settled_at_ms = now;
                        changed = true;
                    }
                }
                Some(changed)
            }
        };
        match changed {
            Some(true) => {
                self.bump();
                true
            }
            Some(false) => false,
            None => {
                pf_context::log(
                    "subagents",
                    &format!(
                        "settle missed: child={child_id} stop={stop} gen={branch_gen} (other branch?)"
                    ),
                );
                false
            }
        }
    }

    /// fork 落地后调用：只保留当前分支的记录（旧代记录属于父分支——
    /// 不渲染、也不再接受终态；历史由新分支 transcript 重新 seed）。
    pub(crate) fn retain_branch(&mut self, branch_gen: u64) {
        self.by_call.retain(|_, rec| rec.branch_gen == branch_gen);
        self.order.retain(|k| self.by_call.contains_key(k));
        self.control_calls.clear();
        self.bump();
    }

    /// 快照重建：清空后从 transcript 的派发块（控制块已被投影层滤掉）回放
    /// （历史轮次）。嵌套
    /// 派发在 transcript 里没有块，历史点无法回放（本会话实时路径不受影响）。
    /// label/profile 从块 args 同源提取（与实时 [`Self::start`] 同口径），
    /// 否则重开后历史行标题退化为 call 号（2026-11-30 报障）；child_id 从
    /// 块 details 同源提取（扩展落盘的 toolResult details）——否则重开后
    /// 面板行 action 全退化 None，点标题打不开子会话观察窗（2026-12-04 报障）。
    pub(crate) fn reset_and_seed(&mut self, msgs: &[Msg], branch_gen: u64) {
        self.order.clear();
        self.by_call.clear();
        self.control_calls.clear();
        for (turn, calls) in crate::session::subagent_panel::project_turn_agent_calls(msgs)
            .into_iter()
            .enumerate()
        {
            for seed in calls {
                if seed.id.is_empty() {
                    continue;
                }
                self.order.push(seed.id.clone());
                self.by_call.insert(
                    seed.id.clone(),
                    ChildRecord {
                        parent_tool_call_id: None,
                        turn,
                        label: seed.label,
                        label_is_fallback: false,
                        profile: seed.profile,
                        child_id: seed.child_id,
                        session_file: seed.session_file,
                        status: ChildStatus::from_tone(seed.tone),
                        branch_gen,
                        // 快照重建的行：起点用回放消息墙钟戳（≈派发时刻，
                        // 2026-12-06 用户令）；终点 = 起点 + pi 工具时长
                        // （duration_s = 结果到达 − 消息开始，回放已算好），
                        // 否则面板 end−start 为负、用时栏空白
                        started_at_ms: seed.started_at_ms.unwrap_or(0),
                        settled_at_ms: {
                            let s = seed.started_at_ms.unwrap_or(0);
                            let e = s + seed.duration_s.unwrap_or(0) * 1000;
                            if e > s { e } else { 0 }
                        },
                        replay_duration_s: seed.duration_s,
                    },
                );
            }
        }
        self.bump();
    }

    /// 按轮投影：第 n 项 = 第 n 轮的点（被拒的调用不占点；末轮无点不补空槽）。
    /// 导航第三行点阵已删（2026-11-30 用户定夺），生产路径不再调用；保留作
    /// 测试观察口（subagents_tests 断言账本状态用）。
    #[cfg(test)]
    pub(crate) fn turn_tones(&self) -> Vec<Vec<DotTone>> {
        let mut out: Vec<Vec<DotTone>> = Vec::new();
        for id in &self.order {
            let Some(rec) = self.by_call.get(id) else {
                continue;
            };
            if !rec.status.drawn() {
                continue;
            }
            while out.len() <= rec.turn {
                out.push(Vec::new());
            }
            out[rec.turn].push(rec.status.tone());
        }
        out
    }

    fn bump(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    /// 列表同步用修订号（只读；不做渲染数据）。
    pub(crate) fn revision(&self) -> u64 {
        self.rev
    }

    /// 快照迭代（095-0-B 聚合视图读；按派发顺序，`(tool_call_id, 记录)`）。
    pub(crate) fn records(&self) -> impl Iterator<Item = (&str, &ChildRecord)> {
        self.order
            .iter()
            .filter_map(|k| self.by_call.get(k).map(|r| (k.as_str(), r)))
    }

    /// 运行中的子代理数（095-0-B 起由 `tasks/registry.rs` 聚合视图消费，
    /// 不再 `allow(dead_code)`；`pf-context::state` 接线时也从这里取）。
    pub(crate) fn running_count(&self) -> u32 {
        self.by_call
            .values()
            .filter(|r| matches!(r.status, ChildStatus::Running))
            .count() as u32
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.order.len()
    }
}

#[cfg(test)]
#[path = "subagents_tests.rs"]
mod tests;
