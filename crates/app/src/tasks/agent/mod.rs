//! 095-1-T3：会话的后台任务视图（`tasks/` 顶层任务域的子域，与 046 的
//! 自动任务**平级不合并**——task 与 session 互嵌，归属在任务域）。
//!
//! 数据面只有一处：当前会话旁的 `tasks.jsonl`（扩展写的 append-only 台账）。
//! 本模块只读、只派生视图：
//! - [`ledger`]：台账 → 运行中/历史行（started 建、updated 补、settled 收口）；
//! - [`orphan`]：running 行 pid 探活，死了判 lost（只改视图，不写台账）；
//! - [`panel`]：fn bar【任务】按钮的锚定弹层。
//!
//! 任务完成通知走 pi 原生 custom message（`task-completion`，display:false），
//! 只给 agent，不在 transcript 里渲染卡片；人要看状态走面板。
//!
//! 刷新点：面板打开、收到 task.* 事件（且面板开着）、切会话。运行中行的
//! elapsed 由面板按本地时钟渲染（1s tick），台账不存 elapsed（§4.2）。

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
    /// 面板列表滚动
    pub(crate) scroll: gpui::ScrollHandle,
}

impl Default for AgentTasksState {
    fn default() -> Self {
        Self {
            open: false,
            anchor: Rc::new(std::cell::RefCell::new(None)),
            rows: Vec::new(),
            owner: None,
            last_tick_ms: 0,
            scroll: gpui::ScrollHandle::new(),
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
        let session = self.agent_tasks_session(cx);
        let (rows, lost) = match session.as_deref() {
            Some(path) => {
                let ledger_path = pi_link::paths::agent_task_ledger_path(path);
                let mut rows = ledger::load(&ledger_path);
                let lost = orphan::apply(&mut rows);
                // 裁决后重新排序：lost 行从「运行中」组落到历史组
                (ledger::shape(rows), lost)
            }
            None => (Vec::new(), 0),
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
    }

    /// fn bar【任务】按钮：开/关面板（打开时同步台账）。
    pub(crate) fn agent_tasks_toggle(&mut self, cx: &mut gpui::Context<Self>) {
        self.agent_tasks.open = !self.agent_tasks.open;
        if self.agent_tasks.open {
            self.agent_tasks_sync(cx);
        }
        cx.notify();
    }

    /// 面板开着时 1s 刷一次 elapsed（120ms 泵里调用；返回是否 notify）。
    pub(crate) fn agent_tasks_tick(&mut self, now_ms: i64, cx: &mut gpui::Context<Self>) -> bool {
        if !self.agent_tasks.open || self.agent_tasks.running_count() == 0 {
            return false;
        }
        if now_ms - self.agent_tasks.last_tick_ms < 1000 {
            return false;
        }
        self.agent_tasks.last_tick_ms = now_ms;
        // 台账只在事件到达时变；tick 只驱动 elapsed 重绘，不重读文件
        cx.notify();
        true
    }

    /// 切会话/事件到达时调用：面板开着且台账属主变了就重载。
    pub(crate) fn agent_tasks_on_session_change(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.agent_tasks.open {
            return;
        }
        let session = self.agent_tasks_session(cx);
        if session != self.agent_tasks.owner {
            self.agent_tasks_sync(cx);
        }
    }
}
