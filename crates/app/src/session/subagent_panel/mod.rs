//! 子代理导航数据面（044-0 验收⑥）——**完全由主会话消息推导**
//! （pi-flash-9eck，2026-11-08 用户定夺：descriptor 落盘 + 父会话 catalog
//! 读取整链删除；主会话对子代理只有无状态引用，子会话不回补任何东西）。
//!
//! 事实源只有一个：**消息流**。
//! - caller 交付：`agent` 工具卡自身 result details（运行中 status=running /
//!   终态 stop_reason 齐全，扩展 tool.ts `success()`）；
//! - background 交付：派发 result 只有 status=started，终态在父会话
//!   `subagent-completion` custom 消息里（扩展 onCompleted 落盘，5554fa4a）。
//!
//! 设计判据（2026-11-08 用户定夺，bug「重启后点阵先黑后青」）：
//! **一个子会话只有一个状态**。终态进内存时一次性折进卡片
//! （[`crate::session::messages::apply_completion_messages`]——装载路径
//! `project_rpc_messages` 与 custom 消息摄入各一处），此后卡片 spinner、
//! 导航第三行点、点开子会话读到的都是同一份 details。不存在"先灰后青"两段
//! 式渲染，也没有任何轮询：点阵是导航缓存 [`NavData`] 的一个字段，跟着
//! `notify_list` 的消息版本一起重建。
//!
//! [`NavData`]: crate::session::runtime::NavData

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::Chat;
use crate::session::Block;
use crate::session::runtime::ChildStatus;

/// fn bar【子代理】列表面板的一行（数据面 = 当前活跃 runtime 的
/// [`crate::session::runtime::SubagentLedger`]；不另存事实源）。
#[derive(Clone, Debug)]
pub(crate) struct SubagentListRow {
    pub call_id: String,
    pub child_id: Option<String>,
    /// 这一行的子会话文件（账本记录自带）：点标题直接开它，不经
    /// [`Chat::session_file_for_child`]（按 child_id 反查，重号会开错）。
    pub session_file: Option<PathBuf>,
    pub label: Option<String>,
    pub profile: Option<String>,
    pub status: ChildStatus,
    /// 派发轮序（0 基；显示时 +1）
    pub turn: usize,
    /// 派发时刻（Unix ms；0 = 快照重建的行，时间未知）
    pub started_at_ms: i64,
    /// 收尾时刻（Unix ms；0 = 未收尾 / 未知）
    pub settled_at_ms: i64,
    /// 快照重建行的 pi 工具时长（秒；起点 0 时面板兑底显它）
    pub duration_s: Option<i64>,
}

impl SubagentListRow {
    /// 面板排序键：运行中置顶；结束行按完成时刻倒序（时刻未知退回派发序）。
    fn sort_key(&self) -> (bool, i64, usize) {
        (
            matches!(self.status, ChildStatus::Running),
            self.settled_at_ms.max(self.started_at_ms),
            self.turn,
        )
    }

    /// 后一次运行并入同一代理的这一行：脸面换成它，名字留给最早的。
    fn absorb_run(&mut self, later: SubagentListRow) {
        if self.label.as_deref().unwrap_or("").is_empty() {
            self.label = later.label;
        }
        if self.profile.is_none() {
            self.profile = later.profile;
        }
        // 续跑被拒不改代理的状态；但如果之前全是被拒的，以最新为准
        if !matches!(later.status, ChildStatus::Rejected)
            || matches!(self.status, ChildStatus::Rejected)
        {
            self.call_id = later.call_id;
            self.child_id = later.child_id;
            self.session_file = later.session_file;
            self.status = later.status;
            self.turn = later.turn;
            self.started_at_ms = later.started_at_ms;
            self.settled_at_ms = later.settled_at_ms;
            self.duration_s = later.duration_s;
        }
    }
}

/// 面板一行 = 一个代理（044-5 §3）：同一个子会话文件的多次运行（spawn →
/// 被打断 → resume）并成一行——脸面取**最新一次未被拒的运行**，名字取
/// 最早的非空 label（spawn 起的名；续跑调用自己只有 message 前缀凑的兜底
/// 标题）。没有子会话文件的行各自独立。输入按账本顺序（最早在前）。
///
/// 用户定稿（2026-12-10）：被打断的子代理续跑后，菜单里**不是冒出一条新
/// 记录**，而是原来那一行改状态、按续跑时刻回到列表顶部。
pub(crate) fn merge_by_lineage(rows: Vec<SubagentListRow>) -> Vec<SubagentListRow> {
    use std::collections::HashMap;
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<SubagentListRow> = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(key) = row
            .session_file
            .as_deref()
            .map(crate::services::workspace::path_key)
        else {
            out.push(row);
            continue;
        };
        match index.get(key.as_str()) {
            Some(&i) => out[i].absorb_run(row),
            None => {
                index.insert(key, out.len());
                out.push(row);
            }
        }
    }
    out
}

/// 子代理列表面板状态（`Chat` 直属字段 `subagent_list`）。
///
/// 与 [`crate::tasks::agent::AgentTasksState`] 同构：open/anchor/owner/scroll
/// 都由 fn bar 与 120ms 泵驱动；`rev` 是账本修订号，泵只比数字，不遍历记录。
pub(crate) struct SubagentListState {
    pub(crate) open: bool,
    pub(crate) anchor: Rc<RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    pub(crate) rows: Vec<SubagentListRow>,
    pub(crate) owner: Option<PathBuf>,
    /// elapsed 的 1s tick 上次时刻（面板开着才用）
    last_tick_ms: i64,
    rev: u64,
}

impl Default for SubagentListState {
    fn default() -> Self {
        Self {
            open: false,
            anchor: Rc::new(RefCell::new(None)),
            rows: Vec::new(),
            owner: None,
            last_tick_ms: 0,
            rev: 0,
        }
    }
}

impl SubagentListState {
    pub(crate) fn running_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| matches!(r.status, ChildStatus::Running))
            .count()
    }

    pub(crate) fn done_count(&self) -> usize {
        self.rows.len() - self.running_count()
    }
}

impl Chat {
    /// 从当前活跃 runtime 的账本重建列表行（只读内存，零读盘）。
    ///
    /// 先按代理合并（[`merge_by_lineage`]：续跑不冒新行），再排序：运行中
    /// 置顶，结束行按完成时刻在下方倒序（用户定稿 2026-11-30）。
    pub(crate) fn subagent_list_sync(&mut self, cx: &mut gpui::Context<Self>) {
        let __t = std::time::Instant::now();
        let session = self.agent_tasks_session(cx);
        let (mut rows, rev) = match self.pool.runtimes.get(&self.pool.active_key) {
            Some(rt) => {
                let r = rt.read(cx);
                let rev = r.subagents.revision();
                let rows = r
                    .subagents
                    .records()
                    .map(|(call_id, rec)| SubagentListRow {
                        call_id: call_id.to_string(),
                        child_id: rec.child_id.clone(),
                        session_file: rec.session_file.clone().map(PathBuf::from),
                        label: rec.label.clone(),
                        profile: rec.profile.clone(),
                        status: rec.status,
                        turn: rec.turn,
                        started_at_ms: rec.started_at_ms,
                        settled_at_ms: rec.settled_at_ms,
                        duration_s: rec.replay_duration_s,
                    })
                    .collect();
                // 续跑 = 同一个代理再来一次运行：菜单里是原行改状态，不是新行
                let rows = merge_by_lineage(rows);
                (rows, rev)
            }
            None => (Vec::new(), 0),
        };
        rows.sort_by(|a, b| b.sort_key().cmp(&a.sort_key()));
        self.subagent_list.rows = rows;
        self.subagent_list.owner = session;
        self.subagent_list.rev = rev;
        // 压测仪器（PI_FLASH_PERF 门控）：账本映射 + 排序
        crate::perf_span("tasks.subagent_sync", __t);
    }

    /// fn bar【子代理】按钮：开/关面板（打开时同步账本）。
    ///
    /// 无内容时按钮是 disable 态，这里也兼底：空账本不开面板。
    pub(crate) fn subagent_list_toggle(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.subagent_list.open && self.subagent_list.rows.is_empty() {
            return;
        }
        self.subagent_list.open = !self.subagent_list.open;
        if self.subagent_list.open {
            // fn bar 两个面板互斥：同一时刻只锚一个
            self.agent_tasks.open = false;
            self.subagent_list_sync(cx);
        }
        cx.notify();
    }

    /// 子代理行【停止】：扩展命令 `/pf-subagent-stop <child_id>`（pf-subagents
    /// 的 `subagent({ action: "interrupt" })` 同一实现；RPC 没有工具调用通道，扩展命令是
    /// 用户能调同一能力的唯一入口）。扩展没装/没注册 → 不发（不吃 prompt
    /// 变成一轮对话）。
    pub(crate) fn subagent_stop(&mut self, child_id: &str, cx: &mut gpui::Context<Self>) {
        let cmd = panel::STOP_COMMAND;
        let Some(rt) = self.pool.runtimes.get(&self.pool.active_key).cloned() else {
            pf_context::log(
                "subagents",
                &format!("stop skipped: no runtime ({child_id})"),
            );
            return;
        };
        let sent = {
            let r = rt.read(cx);
            if r.commands.iter().any(|c| c.name == cmd) {
                r.rpc(&pi_link::protocol::Command::Prompt {
                    message: format!("/{cmd} {child_id}"),
                    images: Vec::new(),
                    streaming_behavior: None,
                })
            } else {
                false
            }
        };
        if !sent {
            pf_context::log(
                "subagents",
                &format!("stop skipped: /{cmd} unavailable ({child_id})"),
            );
        }
        cx.notify();
    }

    /// 120ms 泵调用：账本修订号或会话属主变了才重建（面板关闭也更新，
    /// 否则按钮上的运行数要等用户点开才出现）；面板开着且有运行中 → 1s 重绘
    /// 一次刷「运行时长」。返回是否 notify。
    pub(crate) fn subagent_list_tick(&mut self, now_ms: i64, cx: &mut gpui::Context<Self>) -> bool {
        let mut dirty = false;
        if self.subagent_list.open && now_ms - self.subagent_list.last_tick_ms >= 1000 {
            self.subagent_list.last_tick_ms = now_ms;
            dirty = self.subagent_list.running_count() > 0;
        }
        let rev = match self.pool.runtimes.get(&self.pool.active_key) {
            Some(rt) => rt.read(cx).subagents.revision(),
            None => 0,
        };
        let session = self.agent_tasks_session(cx);
        if session != self.subagent_list.owner || rev != self.subagent_list.rev {
            self.subagent_list_sync(cx);
            dirty = true;
        }
        if dirty {
            cx.notify();
        }
        dirty
    }
}

impl Chat {
    /// 设置-子代理页模块开关翻转 → 进程面生效。工具清单是 spawn 参数
    /// （RPC 无运行时切换）：
    /// - 全池标记 [`SessionRuntime::pending_subagents_reload`]——运行中的
    ///   会话由 `rebind_pending` 推迟到下一轮空闲发送；
    /// - 活跃会话已起进程且空闲：立刻重绑（同 `/reload` 的 `--session`
    ///   复接，消息不丢）——工具定义面板立即可见工具消失/回归，不用等
    ///   下一次发送；草稿（无进程）不为了翻开关凭空 spawn。
    ///
    /// 为什么必须重绑：扩展在 `spawn` 时以 `-e` 挂载（[`pi_link::subagents::
    /// mount_target`]），`--tools` allowlist 也只在那时拼——活进程上的工具
    /// 注册不会自更新。2026-11-08 真机 bug 的另一半。
    pub(crate) fn apply_subagent_switch(&mut self, cx: &mut gpui::Context<Self>) {
        for rt in self.pool.runtimes.values() {
            rt.update(cx, |r, _| r.pending_subagents_reload = true);
        }
        let rt = self.rt();
        let rebind_now = {
            let r = rt.read(cx);
            // 独立 `!` bash 也在活进程里跑；重绑会把它连带杀掉——同样推迟
            !r.observer && !r.agent_running && !r.bash_running && r.agent.session.is_some()
        };
        if rebind_now {
            rt.update(cx, |r, cx| {
                r.rebind_pending(cx);
            });
        }
        cx.notify();
    }

    /// 内存里反查某个子代理的子会话文件：**兜底**——卡片点击时 details
    /// 还没带 session_file 的窗口期（ack 未到）用。childId 每次进程重启从
    /// sub-1 重编号，同一会话里可能重号：从最新消息往回找（刚派发的那张
    /// 卡最可能是它），拿不到就不开——账本记录自带 session_file 的行
    /// 直接开自己的文件，不经这里。
    pub(crate) fn session_file_for_child(
        &self,
        cx: &mut gpui::Context<Self>,
        child_id: &str,
    ) -> Option<PathBuf> {
        for m in self.rt().read(cx).messages.as_slice().iter().rev() {
            for b in m.blocks.iter().rev() {
                if let Block::ToolCall {
                    details: Some(d), ..
                } = b
                {
                    if d.get("child_id").and_then(|v| v.as_str()) == Some(child_id) {
                        if let Some(sf) = d
                            .get("session_file")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            return Some(PathBuf::from(sf));
                        }
                    }
                }
            }
        }
        None
    }

    /// 主会话里反查某个子会话文件的展示名：派发调用 args 的 label，退回
    /// profile，再退回 prompt（resume 退回 message）首行。打开子会话 tab 的
    /// 标题源（044-0）。
    pub(crate) fn label_for_child(
        &self,
        cx: &mut gpui::Context<Self>,
        path: &Path,
    ) -> Option<String> {
        for m in self.rt().read(cx).messages.as_slice() {
            for b in &m.blocks {
                let Block::ToolCall {
                    name,
                    args,
                    details,
                    ..
                } = b
                else {
                    continue;
                };
                if crate::session::runtime::classify_block(name, args)
                    != Some(crate::session::runtime::SubagentCall::Dispatch)
                {
                    continue;
                }
                let sf = details
                    .as_ref()
                    .and_then(|d| d.get("session_file"))
                    .and_then(|v| v.as_str());
                if !sf.is_some_and(|s| {
                    crate::services::workspace::same_path(std::path::Path::new(s), path)
                }) {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<serde_json::Value>(args) else {
                    continue;
                };
                let label = v
                    .get("label")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        v.get("profile")
                            .and_then(|x| x.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .or_else(|| {
                        v.get("prompt")
                            .and_then(|x| x.as_str())
                            .or_else(|| v.get("message").and_then(|x| x.as_str()))
                            .map(|p| p.chars().take(40).collect())
                    });
                if label.is_some() {
                    return label;
                }
            }
        }
        None
    }
}

/// 历史回放的单个 agent 调用种子：账本快照重建（id/tone/label/profile
/// 全要）专用投影（导航第三行点阵已删，2026-11-30 用户定夺）。
#[derive(Debug, Clone)]
pub(crate) struct AgentCallSeed {
    pub id: String,
    pub tone: DotTone,
    /// 派发 args 的 `label` / `profile`——面板行标题源；args 缺失/解析失败
    /// 时 None（与实时路径 [`crate::session::runtime::SubagentLedger::start`]
    /// 同口径，展示层再自行退回 call_id）。
    pub label: Option<String>,
    pub profile: Option<String>,
    /// pi 工具时长（result 到达 − 消息开始，秒；回放解码时已算好）——
    /// 账本快照重建行的「运行时长」源，墙钟时间戳不可用时兑底
    /// （2026-11-30 报障：app 重开子代理菜单时间列全空）。
    pub duration_s: Option<i64>,
    /// 派发时刻（回放消息墙钟戳，pi message 时间戳 = 生成开始 ≈ 派发
    /// 时刻，分钟级显示精度足够）——快照重建行的时间行「开始于」源；
    /// None（旧快照/取不到）→ 行退化为「用时」（2026-12-06 用户令）。
    pub started_at_ms: Option<i64>,
    /// 派发/终态 toolResult details 的 `child_id`（扩展写入，transcript
    /// 持久化）——快照重建行必须带上，否则重开后面板行 action 退化为
    /// None，点标题打不开子会话观察窗（2026-12-04 报障）。
    pub child_id: Option<String>,
    /// 同一份 details 的 `session_file`——行自己的子会话（child_id 重号时
    /// 按 child_id 反查会开错，2026-12-10 报障）。
    pub session_file: Option<String>,
}

/// 从派发调用 args 取 label/profile（宽松：args_partial/非法 JSON → None），
/// 与实时路径同源（[`crate::session::runtime::dispatch_labels`]）。
fn seed_labels(args: &str) -> (Option<String>, Option<String>) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(args) else {
        return (None, None);
    };
    crate::session::runtime::dispatch_labels(&v)
}

/// 同口径的**带 id** 投影——内存账本
/// （[`crate::session::runtime::SubagentLedger`]）靠 `toolCallId` 和实时事件
/// 去重，所以种子回放要带上调用 id；label/profile 同源提取，否则重开后
/// 历史行标题退化为 call 号（2026-11-30 报障）。
pub(crate) fn project_turn_agent_calls(
    msgs: &[crate::session::messages::Msg],
) -> Vec<Vec<AgentCallSeed>> {
    let mut turn_agents: Vec<Vec<AgentCallSeed>> = Vec::new();
    for m in msgs {
        match m.role {
            // 见到 User 先立本轮槽位，后续 agent 调用往它里面填
            crate::session::Role::User => turn_agents.push(Vec::new()),
            crate::session::Role::Assistant => {
                // 首条 User 之前的 assistant 不属于任何轮（会话首帧的
                // 系统提示 / 回放残片），丢弃
                let Some(slot) = turn_agents.last_mut() else {
                    continue;
                };
                for b in &m.blocks {
                    if let Block::ToolCall {
                        name,
                        id,
                        args,
                        duration_s,
                        details,
                        ..
                    } = b
                    {
                        // 控制块（list / send_message / interrupt）不是派发，
                        // 不进种子——否则重开后面板多出一行永远转圈的幽灵卡。
                        if crate::session::runtime::classify_block(name, args)
                            == Some(crate::session::runtime::SubagentCall::Dispatch)
                        {
                            let (label, profile) = seed_labels(args);
                            slot.push(AgentCallSeed {
                                id: id.clone(),
                                tone: dot_tone_of(b),
                                label,
                                profile,
                                duration_s: *duration_s,
                                started_at_ms: m.ts,
                                child_id: details
                                    .as_ref()
                                    .and_then(|d| d.get("child_id"))
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string),
                                session_file: details
                                    .as_ref()
                                    .and_then(|d| d.get("session_file"))
                                    .and_then(|v| v.as_str())
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string),
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    turn_agents
}

pub(crate) mod panel;
pub(crate) mod rows;
pub(crate) use rows::DotTone;
use rows::dot_tone_of;

#[cfg(test)]
mod lineage_tests {
    use super::*;

    fn run(
        call_id: &str,
        file: Option<&str>,
        status: ChildStatus,
        started_at_ms: i64,
        label: Option<&str>,
    ) -> SubagentListRow {
        SubagentListRow {
            call_id: call_id.into(),
            child_id: None,
            session_file: file.map(PathBuf::from),
            label: label.map(str::to_string),
            profile: None,
            status,
            turn: 0,
            started_at_ms,
            settled_at_ms: if matches!(status, ChildStatus::Running) {
                0
            } else {
                started_at_ms + 1_000
            },
            duration_s: None,
        }
    }

    /// 用户定稿（2026-12-10）：被打断的子代理续跑后，原来那一行改状态、
    /// 按续跑时刻回到顶部——不是冒出一条新记录。
    #[test]
    fn an_interrupted_child_and_its_resume_are_one_row() {
        let mut rows = vec![
            run(
                "c1",
                Some("/s/a.jsonl"),
                ChildStatus::Aborted,
                100,
                Some("AI新闻调研"),
            ),
            run(
                "c2",
                Some("/s/b.jsonl"),
                ChildStatus::Completed,
                200,
                Some("Rust生态调研"),
            ),
            run(
                "c3",
                Some("/s/a.jsonl"),
                ChildStatus::Running,
                300,
                Some("接着做"),
            ),
        ];
        rows = merge_by_lineage(rows);
        rows.sort_by(|a, b| b.sort_key().cmp(&a.sort_key()));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].call_id, "c3", "续跑的代理置顶");
        assert_eq!(rows[0].status, ChildStatus::Running);
        assert_eq!(rows[0].started_at_ms, 300, "开始于 = 续跑时刻");
        assert_eq!(
            rows[0].label.as_deref(),
            Some("AI新闻调研"),
            "名字还是 spawn 起的"
        );
        assert_eq!(rows[1].call_id, "c2");
    }

    /// 续跑被拒（文件还在跑 / 不存在）：代理的脸面不变。
    #[test]
    fn a_rejected_resume_does_not_take_over_the_row() {
        let rows = merge_by_lineage(vec![
            run(
                "c1",
                Some("/s/a.jsonl"),
                ChildStatus::Aborted,
                100,
                Some("A"),
            ),
            run("c3", Some("/s/a.jsonl"), ChildStatus::Rejected, 300, None),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].call_id, "c1");
        assert_eq!(rows[0].status, ChildStatus::Aborted);
        assert_eq!(rows[0].started_at_ms, 100);
    }

    /// 没有子会话文件的行（ack 未到 / 外部后端）各自独立，不互相吞并；
    /// 同一文件大小写不同的写法算同一个代理。
    #[test]
    fn rows_without_a_session_file_stand_alone() {
        let rows = merge_by_lineage(vec![
            run("c1", None, ChildStatus::Running, 100, None),
            run("c2", None, ChildStatus::Running, 200, None),
            run("c3", Some("D:/S/A.jsonl"), ChildStatus::Aborted, 300, None),
            run(
                "c4",
                Some("d:/s/a.jsonl"),
                ChildStatus::Completed,
                400,
                None,
            ),
        ]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2].call_id, "c4", "Windows 路径大小写不敏感");
        assert_eq!(rows[2].status, ChildStatus::Completed);
    }

    /// 最早那次运行没名字（旧转录里没写 label）：退回后续运行的名字。
    #[test]
    fn a_nameless_first_run_takes_a_later_runs_name() {
        let rows = merge_by_lineage(vec![
            run("c1", Some("/s/a.jsonl"), ChildStatus::Aborted, 100, None),
            run(
                "c3",
                Some("/s/a.jsonl"),
                ChildStatus::Completed,
                300,
                Some("接着做"),
            ),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label.as_deref(), Some("接着做"));
        assert_eq!(rows[0].call_id, "c3");
    }
}
