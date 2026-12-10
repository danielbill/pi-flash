//! 095-1-T3：会话的后台任务视图（`tasks/` 顶层任务域的子域，与 046 的
//! 自动任务**平级不合并**——task 与 session 互嵌，归属在任务域）。
//!
//! 数据面只有一处：会话旁的 `tasks.jsonl`（扩展写的 append-only 台账）。
//! 本模块只派生视图；唯一写动作是孤儿裁决的 settled(lost) 标记行（见
//! [`orphan`]）：
//! - [`ledger`]：台账全文 → 视图行（started 建、updated 补、settled 收口）；
//! - [`orphan`]：running 行 pid 探活，死了判 lost；判定即标记（2026-12-10）
//!   ——补写 settled(lost) 行收口僵尸组（`ledger::append_lost_markers`，
//!   append-only，仅无活 runtime 会话；活会话不动盘等扩展 quit stopAll
//!   自愈）；被标记行不再显示（面板/聚合过滤 Lost）；
//! - [`index`]：**PF 侧唯一台账投影**（单会话行 / 全 PF 总数 / 面板行 /
//!   聚合视图全从这里查；读盘路径结构性唯一，见该文件模块注释）；
//! - [`panel`]：fn bar【任务】按钮的锚定弹层。
//!
//! 任务完成通知与 pf-subagents 完全同款：agent 通知 = pi 原生 custom
//! message（`task-completion`，display:false，PF 三路径过滤不渲染）；人的
//! 通知 = `ctx.ui.notify` 扩展消息 toast；状态详情走本面板。
//!
//! 刷新点：事件到达（置脏，[`index`]）、面板打开/切会话（强制取数）、
//! 1s mtime 节拍（兜底）。elapsed 由面板按本地时钟渲染（1s tick），台账
//! 不存 elapsed（§4.2）。**会话标识恒为程序派生**（活动 runtime 的会话
//! 文件 / 台账文件名反推），永不接受 agent 提供。

pub(crate) mod index;
pub(crate) mod ledger;
pub(crate) mod orphan;
pub(crate) mod panel;

use std::path::PathBuf;
use std::rc::Rc;

use ledger::{AgentCarrier, AgentStatus, AgentTaskRow};

/// 每会话的任务视图状态（`Chat` 直属字段 `agent_tasks`）。
///
/// 行数据**不在本结构里存真**——全部查 [`index::AgentTaskIndex`]，这里只持
/// 「面板开没开 / 属主是谁」这类 UI 状态。
pub(crate) struct AgentTasksState {
    /// 面板开着（fn bar 按钮点亮）
    pub(crate) open: bool,
    /// 按钮 bounds 槽位（canvas 每帧写入；弹层锚定）
    pub(crate) anchor: Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// 面板属主会话文件（程序派生：活动 runtime 的会话；切会话即跟随）
    pub(crate) owner: Option<PathBuf>,
    /// elapsed 的 1s tick 上次时刻
    last_tick_ms: i64,
    /// 唯一台账投影（单会话行 / 全 PF 总数 / 聚合视图的共同数据面）
    pub(crate) index: index::AgentTaskIndex,
}

impl Default for AgentTasksState {
    fn default() -> Self {
        Self {
            open: false,
            anchor: Rc::new(std::cell::RefCell::new(None)),
            owner: None,
            last_tick_ms: 0,
            index: index::AgentTaskIndex::default(),
        }
    }
}

impl AgentTasksState {
    /// 当前面板属主会话的视图行（查投影，不读盘）。只回 shell 载体：
    /// 决策 #22 后同一张流水还有子代理活性行，它们不进 095-1 面板
    /// （子代理面板继续用内存账本，字段更富）；被标记失联（Lost）的
    /// 也不再显示（2026-12-10 用户令，含内存翻失与磁盘标记两来路）。
    pub(crate) fn rows(&self) -> Vec<AgentTaskRow> {
        match self.owner.as_deref() {
            Some(p) => self
                .index
                .rows_of(p)
                .iter()
                .filter(|r| {
                    r.carrier == AgentCarrier::Shell && !matches!(r.status, AgentStatus::Lost)
                })
                .cloned()
                .collect(),
            None => Vec::new(),
        }
    }

    pub(crate) fn running_count(&self) -> usize {
        self.rows().iter().filter(|r| r.status.is_running()).count()
    }

    pub(crate) fn done_count(&self) -> usize {
        self.rows().len() - self.running_count()
    }
}

/// 台账文件签名（len, mtime_ms）；不存在 = None。`index` 是唯一调用方。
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
