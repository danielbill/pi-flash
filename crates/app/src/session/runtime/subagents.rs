//! 子代理派发账本（**内存态**，符合 `pf-context::state` 契约：内存为主、
//! 不落盘、丢了大不了重建）。
//!
//! 为什么需要这一层：派发入口只有一个（扩展 pf-subagents 的 `agent` 工具
//! → `SubagentManager`），但调用它的人有两种——模型直接调，或 codemode
//! 脚本里的 `tools.agent`。后者在 transcript 里只留一个 `codemode` 块
//! （内层调用仅存进父块的 `nestedCalls`，且有损），**扫消息永远看不见**：
//! 2026-11-08 实测一轮派 3 个、点阵 0 个；而更根本的病是渲染层在每次重建
//! 时全量重扫 transcript 反推状态，没有会话状态层。
//!
//! 真源是 pi 进程里的 `SubagentManager.descriptors()`；宿主侧只保留它的
//! 内存副本，靠 pi 的事件流增量喂（两条 `tool_execution_*` 对两种调用者
//! 一视同仁）：
//! - `tool_execution_start{toolCallId, toolName, parentToolCallId}` —— 派发
//! - `tool_execution_end{result.details: child_id / stop_reason}` —— 终态
//! - `subagent-settled` 条目 / `subagent-completion` 消息 —— 按 child_id
//!   补终态（后台派发的 toolResult 只是 ack）
//!
//! 会话重开（`project_rpc_messages` 整表替换）时用 [`SubagentLedger::reset_and_seed`]
//! 从快照一次性重建：历史轮次只能从 transcript 的 `agent` 块恢复（嵌套
//! 调用留不下块，历史点无法回放——本会话内实时路径不受影响）。

use std::collections::HashMap;

use crate::session::messages::Msg;
use crate::session::subagent_panel::DotTone;

/// 扩展 pf-subagents 注册的派发工具名（`extensions/pf-subagents/src/index.ts` `TOOL_NAME`）。
pub(crate) const AGENT_TOOL: &str = "agent";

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
    pub profile: Option<String>,
    pub child_id: Option<String>,
    pub status: ChildStatus,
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

#[derive(Debug, Default)]
pub(crate) struct SubagentLedger {
    /// 派发顺序（去重后的 `tool_call_id`）；点阵按它取记录
    order: Vec<String>,
    by_call: HashMap<String, ChildRecord>,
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
        if tool_name != AGENT_TOOL || tool_call_id.is_empty() {
            return false;
        }
        if let Some(rec) = self.by_call.get_mut(tool_call_id) {
            // 重放 / 与快照种子撞车：只补派发面（轮序以种子为准）
            rec.parent_tool_call_id = parent_tool_call_id.map(str::to_string);
            rec.label = args
                .and_then(|a| a.get("label"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            rec.profile = args
                .and_then(|a| a.get("profile"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            self.bump();
            return true;
        }
        self.order.push(tool_call_id.to_string());
        self.by_call.insert(
            tool_call_id.to_string(),
            ChildRecord {
                parent_tool_call_id: parent_tool_call_id.map(str::to_string),
                turn,
                label: args
                    .and_then(|a| a.get("label"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                profile: args
                    .and_then(|a| a.get("profile"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                child_id: None,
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
        if tool_name != AGENT_TOOL || tool_call_id.is_empty() {
            return false;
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
                        label: None,
                        profile: None,
                        child_id,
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
    /// 派发先给 `status=running` + `child_id`）——只补 child_id，不动终态。
    pub(crate) fn touch(&mut self, tool_call_id: &str, details: &serde_json::Value) -> bool {
        let Some(cid) = details.get("child_id").and_then(|v| v.as_str()) else {
            return false;
        };
        let Some(rec) = self.by_call.get_mut(tool_call_id) else {
            return false;
        };
        if rec.child_id.as_deref() == Some(cid) {
            return false;
        }
        rec.child_id = Some(cid.to_string());
        self.bump();
        true
    }

    /// 按 `child_id` 补终态（`subagent-settled` 条目 / `subagent-completion`
    /// 消息）：后台派发的 toolResult 只是 ack，终态走这两条。
    ///
    /// 不命中 = 该 child 属于别的分支/别的会话（fork 后账本只留本代）：
    /// 显式按代数记一条台账，不再当「良性空转」静默吞掉（095-0-C）。
    pub(crate) fn settle(&mut self, child_id: &str, stop: Option<&str>, branch_gen: u64) -> bool {
        let Some(stop) = stop else { return false };
        let status = ChildStatus::from_stop(stop);
        for rec in self.by_call.values_mut() {
            if rec.child_id.as_deref() == Some(child_id) && rec.branch_gen == branch_gen {
                if rec.status == status {
                    return false;
                }
                rec.status = status;
                rec.settled_at_ms = crate::services::format::now_ms();
                self.bump();
                return true;
            }
        }
        pf_context::log(
            "subagents",
            &format!(
                "settle missed: child={child_id} stop={stop} gen={branch_gen} (other branch?)"
            ),
        );
        false
    }

    /// fork 落地后调用：只保留当前分支的记录（旧代记录属于父分支——
    /// 不渲染、也不再接受终态；历史由新分支 transcript 重新 seed）。
    pub(crate) fn retain_branch(&mut self, branch_gen: u64) {
        self.by_call.retain(|_, rec| rec.branch_gen == branch_gen);
        self.order.retain(|k| self.by_call.contains_key(k));
        self.bump();
    }

    /// 快照重建：清空后从 transcript 的 `agent` 块回放（历史轮次）。嵌套
    /// 派发在 transcript 里没有块，历史点无法回放（本会话实时路径不受影响）。
    /// label/profile 从块 args 同源提取（与实时 [`Self::start`] 同口径），
    /// 否则重开后历史行标题退化为 call 号（2026-11-30 报障）；child_id 从
    /// 块 details 同源提取（扩展落盘的 toolResult details）——否则重开后
    /// 面板行 action 全退化 None，点标题打不开子会话观察窗（2026-12-04 报障）。
    pub(crate) fn reset_and_seed(&mut self, msgs: &[Msg], branch_gen: u64) {
        self.order.clear();
        self.by_call.clear();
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
                        profile: seed.profile,
                        child_id: seed.child_id,
                        status: ChildStatus::from_tone(seed.tone),
                        branch_gen,
                        // 快照重建的行：墙钟时间戳未知；时长用 pi 工具时长
                        // 兑底（回放解码时已算好，见 [`AgentCallSeed::duration_s`]）
                        started_at_ms: 0,
                        settled_at_ms: 0,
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

impl super::SessionRuntime {
    /// 装载起点（发 GetMessages 的同时）磁盘快路径 seed：子代理账本的
    /// 事实源是主会话消息流（模块文档 2026-11-08 定夺），权威投影
    /// （get_messages 快照 → `project_rpc_messages` → `reset_and_seed`）
    /// 要等 pi 进程往返 + 全量 ingest，大会话数秒——期间面板按钮灰、
    /// 点开无行。这里读 tail 窗口（256KB/400 条，与 tail 预渲染同窗）
    /// 投影伪消息，completion 折叠后 `reset_and_seed`：面板与消息内容
    /// **同窗**先出最近行（毫秒级；时长新数据 durationMs 精确、老数据
    /// settle−派发兑底，与装载同源），权威投影到达时整表替换，无陈旧
    /// 残留。256KB 直读毫秒级，与 `merge_tail_stamps` 同款主线程口径。
    pub(crate) fn seed_subagents_from_disk(&mut self) {
        let Some(f) = self.file.clone() else {
            return;
        };
        let t0 = std::time::Instant::now();
        let led = disk_seed_ledger(&f, self.branch_gen);
        self.subagents = led;
        crate::perf_span("load.subagent_disk_seed", t0);
    }
}

/// 磁盘 tail → 子代理账本种子（[`SessionRuntime::seed_subagents_from_disk`]
/// 的纯函数体，测试直调）。读不到 / 空 tail 返回空账本。
pub(crate) fn disk_seed_ledger(file: &std::path::Path, branch_gen: u64) -> SubagentLedger {
    let mut led = SubagentLedger::default();
    let entries = pi_link::sessions::read_tail_messages(file, 256 * 1024, 400);
    if entries.is_empty() {
        return led;
    }
    let mut pseudo = crate::session::messages::msgs_from_tail(entries);
    crate::session::messages::apply_completion_messages(&mut pseudo);
    led.reset_and_seed(&pseudo, branch_gen);
    led
}

#[cfg(test)]
#[path = "subagents_tests.rs"]
mod tests;
