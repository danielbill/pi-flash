//! 095-1-T3：会话的后台任务视图（`tasks/` 顶层任务域的子域，与 046 的
//! 自动任务**平级不合并**——task 与 session 互嵌，归属在任务域）。
//!
//! 数据面只有一处：当前会话旁的 `tasks.jsonl`（扩展写的 append-only 台账）。
//! 本模块只读、只派生视图：
//! - [`ledger`]：台账 → 运行中/历史行（started 建、updated 补、settled 收口）；
//! - [`orphan`]：running 行 pid 探活，死了判 lost（只改视图，不写台账）；
//! - [`panel`]：fn bar【任务】按钮的锚定弹层；
//! - [`bg`]：psp 会话列表的后台任务标记（全列表投影索引，1s 门控）。
//!
//! 任务完成通知与 pf-subagents 完全同款：agent 通知 = pi 原生 custom
//! message（`task-completion`，display:false，PF 三路径过滤不渲染）；人的
//! 通知 = `ctx.ui.notify` 扩展消息 toast；状态详情走本面板。
//!
//! 刷新点：面板打开、收到 task.* 事件（面板关着也刷按钮数字）、切会话、
//! 1s mtime 兜底。运行中行的 elapsed 由面板按本地时钟渲染（1s tick），台账
//! 不存 elapsed（§4.2）。

pub(crate) mod bg;
pub(crate) mod ledger;
pub(crate) mod orphan;
pub(crate) mod panel;

use std::path::PathBuf;
use std::rc::Rc;

use crate::Chat;

/// 每会话的任务视图状态（`Chat` 直属字段 `agent_tasks`）。
pub(crate) struct AgentTasksState {
    /// 面板开着（fn bar 按钮点亮）
    pub(crate) open: bool,
    /// 按钮 bounds 槽位（canvas 每帧写入；弹层锚定）
    pub(crate) anchor: Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// 当前会话的台账视图行（运行中在前，历史 ≤30）
    pub(crate) rows: Vec<ledger::AgentTaskRow>,
    /// rows 属于哪个会话文件（切会话即失效重载）
    pub(crate) owner: Option<PathBuf>,
    /// elapsed 的 1s tick 上次时刻
    last_tick_ms: i64,
    /// 台账 mtime 兜底探测上次时刻（面板关着也要让按钮数字自己出现）
    last_probe_ms: i64,
    /// 当前台账的 (len, mtime_ms) 签名：未变不重读
    ledger_sig: Option<(u64, i64)>,
    /// psp 会话列表的后台任务标记投影（[`bg::BgIndex`]：会话 → 运行中
    /// 数；1s mtime 门控，渲染层查表零读盘）
    pub(crate) bg: bg::BgIndex,
}

impl Default for AgentTasksState {
    fn default() -> Self {
        Self {
            open: false,
            anchor: Rc::new(std::cell::RefCell::new(None)),
            rows: Vec::new(),
            owner: None,
            last_tick_ms: 0,
            last_probe_ms: 0,
            ledger_sig: None,
            bg: bg::BgIndex::default(),
        }
    }
}

impl AgentTasksState {
    pub(crate) fn running_count(&self) -> usize {
        self.rows.iter().filter(|r| r.status.is_running()).count()
    }

    pub(crate) fn done_count(&self) -> usize {
        self.rows.len() - self.running_count()
    }
}

impl Chat {
    /// 当前活跃会话文件（没有活跃 runtime / 还没起进程 → None）
    pub(crate) fn agent_tasks_session(&self, cx: &gpui::Context<Self>) -> Option<PathBuf> {
        self.pool
            .runtimes
            .get(&self.pool.active_key)
            .and_then(|rt| rt.read(cx).file.clone())
    }

    /// 重载当前会话的台账视图（只读文件；KB 级，点击/事件时调用）。
    pub(crate) fn agent_tasks_sync(&mut self, cx: &mut gpui::Context<Self>) {
        let __t = std::time::Instant::now();
        let session = self.agent_tasks_session(cx);
        let (rows, lost, sig) = match session.as_deref() {
            Some(path) => {
                let ledger_path = pi_link::paths::agent_task_ledger_path(path);
                let sig = ledger_sig(&ledger_path);
                let mut rows = ledger::load(&ledger_path);
                let lost = orphan::apply(&mut rows);
                // 裁决后重新排序：lost 行从「运行中」组落到历史组
                (ledger::shape(rows), lost, sig)
            }
            None => (Vec::new(), 0, None),
        };
        if lost > 0 {
            // 只进日志：视图裁决不写台账，避免与扩展双写
            pf_context::log(
                "agent_tasks",
                &format!("orphan adjudication: {lost} task(s) marked lost"),
            );
        }
        self.agent_tasks.rows = rows;
        self.agent_tasks.owner = session;
        self.agent_tasks.ledger_sig = sig;
        // 压测仪器（PI_FLASH_PERF 门控）：整读 + parse + 孤儿裁决 + 排序
        crate::perf_span("tasks.ledger_sync", __t);
    }

    /// fn bar【任务】按钮：开/关面板（打开时同步台账）。
    ///
    /// 无内容时按钮是 disable 态，这里也兼底：空台账不开面板。
    pub(crate) fn agent_tasks_toggle(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.agent_tasks.open && self.agent_tasks.rows.is_empty() {
            return;
        }
        self.agent_tasks.open = !self.agent_tasks.open;
        if self.agent_tasks.open {
            // fn bar 两个面板互斥：同一时刻只锚一个
            self.subagent_list.open = false;
            self.agent_tasks_sync(cx);
        }
        cx.notify();
    }

    /// 任务行【停止】：扩展命令 `/pf-task-stop <taskId>`（pf-taskrunner 的
    /// `stop_task` 同一实现——先标 stopped 再杀进程树，自然退出抢不过）。
    /// 扩展没装/没注册 → 不发（否则会变成一轮用户消息）。
    pub(crate) fn agent_task_stop(&mut self, task_id: &str, cx: &mut gpui::Context<Self>) {
        let cmd = panel::STOP_COMMAND;
        let Some(rt) = self.pool.runtimes.get(&self.pool.active_key).cloned() else {
            pf_context::log(
                "agent_tasks",
                &format!("stop skipped: no runtime ({task_id})"),
            );
            return;
        };
        let sent = {
            let r = rt.read(cx);
            if r.commands.iter().any(|c| c.name == cmd) {
                r.rpc(&pi_link::protocol::Command::Prompt {
                    message: format!("/{cmd} {task_id}"),
                    images: Vec::new(),
                    streaming_behavior: None,
                })
            } else {
                false
            }
        };
        if !sent {
            pf_context::log(
                "agent_tasks",
                &format!("stop skipped: /{cmd} unavailable ({task_id})"),
            );
        }
        cx.notify();
    }

    /// 120ms 泵调用：面板关着也要探测台账变化（按钮运行数不能等点开），
    /// 面板开着且运行中时 1s 刷 elapsed。返回是否 notify。
    pub(crate) fn agent_tasks_tick(&mut self, now_ms: i64, cx: &mut gpui::Context<Self>) -> bool {
        let mut dirty = false;
        // 1s mtime 兜底：S7 首见从 0 读，但 watcher 也可能漏拍；这里只
        // stat，不读文件。
        if now_ms - self.agent_tasks.last_probe_ms >= 1000 {
            self.agent_tasks.last_probe_ms = now_ms;
            let sig = self
                .agent_tasks_session(cx)
                .map(|p| ledger_sig(&pi_link::paths::agent_task_ledger_path(&p)))
                .unwrap_or(None);
            if sig != self.agent_tasks.ledger_sig {
                self.agent_tasks_sync(cx);
                dirty = true;
            }
        }
        if self.agent_tasks.open
            && self.agent_tasks.running_count() > 0
            && now_ms - self.agent_tasks.last_tick_ms >= 1000
        {
            self.agent_tasks.last_tick_ms = now_ms;
            dirty = true;
        }
        if dirty {
            cx.notify();
        }
        dirty
    }

    /// 切会话/事件到达时调用：台账属主变了就重载（面板关着也要更新按钮数字）。
    pub(crate) fn agent_tasks_on_session_change(&mut self, cx: &mut gpui::Context<Self>) {
        let session = self.agent_tasks_session(cx);
        if session != self.agent_tasks.owner {
            self.agent_tasks_sync(cx);
            cx.notify();
        }
    }
}

/// 台账文件签名（len, mtime_ms）；不存在 = None。
fn ledger_sig(path: &std::path::Path) -> Option<(u64, i64)> {
    std::fs::metadata(path).ok().map(|m| {
        (
            m.len(),
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0),
        )
    })
}
