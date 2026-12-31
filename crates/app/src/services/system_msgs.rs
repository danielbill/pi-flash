//! 015 系统消息面板数据面：消息聚合盒。定位 = 各消息渠道的**订阅者**
//! （渠道刷新点喂给它），不扫渠道、不自查库；首个渠道 = sche_task_log
//! （046 定时任务运行日志，0.9.6）。内存滚动列表 100 条先进先出；
//! 「已阅线」last_close = 面板最后关闭时刻（UiState 落盘跨重启）——
//! 晚于它的新到消息算未读（tab 红点判据），旧消息渲染用 dim 样式。
//!
//! 已阅口径（015 文档）：每次关闭面板记录 lastCloseAt；面板打开后所有
//! 新消息便视作已阅——关闭时刻 ≥ 打开期间到达的一切消息时刻，所以只在
//! **关闭点**刷一处即可（打开点不动它），渲染层红点在面板开着时不画。

use std::collections::HashMap;

use pf_context::domain::tasks::TaskRun;

use crate::services::scheduler::now_ms;

/// 消息渠道（015：标记渠道方便后续扩展时按渠道分类过滤展示）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SysChannel {
    /// 046 定时任务运行日志。
    ScheTaskLog,
}

/// 单条系统消息（渠道载荷 + 到达时刻）。载荷按渠道解释：渲染与点击
/// 行为都在渠道视图函数里（0.9.6 只有 sche_task_log → tasks/view.rs
/// 的共用行渲染）。
#[derive(Debug, Clone)]
pub(crate) struct SysMsg {
    /// 渠道标记（015 文档：方便后续扩展时按渠道分类过滤展示；当前单
    /// 渠道暂无读点，扩展多渠道过滤时消费）。
    #[allow(dead_code)]
    pub channel: SysChannel,
    /// 到达/发生时刻（ms epoch）。sche_task_log = finished_at（运行中 =
    /// started_at，随对账刷新成终态时刻）。
    pub ts: i64,
    /// 渠道载荷（sche_task_log = 任务运行记录，行渲染 + 开会话/产出行
    /// 全在载荷里）。
    pub run: TaskRun,
    /// 任务名预解析（渲染免查 defs；def 已删则回落 def_id）。
    pub title: String,
}

/// 滚动列表容量（015 文档：维护一个 100 条记录的滚动列表，先进先出）。
pub(crate) const SYS_MSG_CAP: usize = 100;

/// 消息聚合盒（Chat 直属字段 `sys_msgs`）。
pub(crate) struct SysMsgBox {
    /// ts 倒序滚动列表，先进先出（cap [`SYS_MSG_CAP`]）。
    pub items: Vec<SysMsg>,
    /// 已阅线 = 面板最后关闭时刻（ms epoch；0 = 从未关过，全部算新）。
    pub last_close: i64,
    /// 操作栏右组筛选态：true = 只看当日，false = 所有日志（产品默认）。
    /// 启动自 UiState.sysmsg_today_only 读回，切换即落盘（ws_state 同节）。
    pub today_only: bool,
    /// 面板列表滚动句柄（track_scroll 挂载，任务页 log_scroll 同机制）。
    pub scroll: gpui::ScrollHandle,
}

impl SysMsgBox {
    pub(crate) fn new_with_close(last_close: i64) -> Self {
        Self {
            items: Vec::new(),
            last_close,
            today_only: crate::services::workspace::sysmsg_today_only(),
            scroll: gpui::ScrollHandle::new(),
        }
    }

    /// 渠道对账（订阅实现）：任务台账刷新点（`tasks_refresh`，唯一出口）
    /// 喂全量 runs——盒里已有条目按 run.id 原位更新载荷（运行中 → 终态
    /// ts 前移），新条目追加；整体按 ts 倒序重排后截 cap（丢最旧）。
    /// 台账窗口外的盒内旧条目**保留**（FIFO 记忆不随台账 prune 收缩）。
    pub(crate) fn sync_runs(&mut self, runs: &[TaskRun], titles: &HashMap<String, String>) {
        for r in runs {
            let ts = r.finished_at.unwrap_or(r.started_at);
            let title = titles
                .get(&r.def_id)
                .cloned()
                .unwrap_or_else(|| r.def_id.clone());
            match self.items.iter_mut().find(|m| m.run.id == r.id) {
                Some(m) => {
                    m.ts = ts;
                    m.run = r.clone();
                    m.title = title;
                }
                None => self.items.push(SysMsg {
                    channel: SysChannel::ScheTaskLog,
                    ts,
                    run: r.clone(),
                    title,
                }),
            }
        }
        // 运行中条目终态后 ts 前移：倒序重排（稳定序：同 ts 按 run.id 大者新）
        self.items
            .sort_by(|a, b| b.ts.cmp(&a.ts).then(b.run.id.cmp(&a.run.id)));
        self.items.truncate(SYS_MSG_CAP);
    }

    /// 未读数：晚于已阅线的消息数（tab 红点判据；面板开着时调用方不画）。
    pub(crate) fn unread(&self) -> usize {
        self.items.iter().filter(|m| m.ts > self.last_close).count()
    }

    /// 关闭面板（dock 切走，[`Chat::set_dock_panel`] 收口）：已阅线刷
    /// now + 落盘（UiState.sysmsg_close）。
    pub(crate) fn mark_close(&mut self) {
        self.last_close = now_ms();
        crate::services::workspace::set_sysmsg_close(self.last_close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pf_context::domain::tasks::{Outcome, Trigger};

    fn run(id: i64, started: i64, finished: Option<i64>) -> TaskRun {
        TaskRun {
            id,
            def_id: format!("def-{id}"),
            trigger: Trigger::Schedule,
            started_at: started,
            finished_at: finished,
            outcome: if finished.is_some() {
                Outcome::Ok
            } else {
                Outcome::Running
            },
            session_path: None,
            model: None,
            result_json: None,
        }
    }

    fn titles() -> HashMap<String, String> {
        HashMap::new() // 无 def → title 回落 def_id
    }

    /// 新 run push；终态结算原位更新（同 run.id 不重复，ts 前移）。
    #[test]
    fn sync_runs_new_then_settle_updates_in_place() {
        let mut b = SysMsgBox::new_with_close(0);
        b.sync_runs(&[run(1, 100, None)], &titles());
        assert_eq!(b.items.len(), 1);
        assert_eq!(b.items[0].ts, 100); // 运行中 = started_at
        b.sync_runs(&[run(1, 100, Some(150))], &titles());
        assert_eq!(b.items.len(), 1, "同 id 原位更新不重复");
        assert_eq!(b.items[0].ts, 150, "终态 ts = finished_at");
        assert_eq!(b.items[0].run.outcome, Outcome::Ok);
    }

    /// 乱序喂入 → ts 倒序；台账窗口外的盒内旧条目保留（FIFO 记忆不随
    /// 台账 prune 收缩丢失）。
    #[test]
    fn sync_runs_sorts_desc_and_keeps_stale_entries() {
        let mut b = SysMsgBox::new_with_close(0);
        b.sync_runs(&[run(1, 100, Some(110)), run(2, 200, Some(210))], &titles());
        b.sync_runs(&[run(3, 300, Some(310))], &titles()); // run1/2 已出台账窗口
        assert_eq!(b.items.len(), 3, "窗口外条目保留");
        let tss: Vec<i64> = b.items.iter().map(|m| m.ts).collect();
        let mut sorted = tss.clone();
        sorted.sort_unstable_by(|a, b| b.cmp(a));
        assert_eq!(tss, sorted, "ts 倒序");
    }

    /// 100 条 FIFO：超容丢最旧；def 名预解析回落 def_id。
    #[test]
    fn sync_runs_fifo_cap_hundred() {
        let mut b = SysMsgBox::new_with_close(0);
        let runs: Vec<TaskRun> = (1..=120)
            .map(|i| run(i, i * 10, Some(i * 10 + 5)))
            .collect();
        b.sync_runs(&runs, &titles());
        assert_eq!(b.items.len(), SYS_MSG_CAP);
        assert_eq!(b.items[0].run.id, 120, "最新在前");
        assert_eq!(b.items.last().unwrap().run.id, 21, "丢最旧 20 条");
    }

    /// 已阅线：ts > last_close 计未读；mark_close 后归零；面板打开期间
    /// 到达的消息在关闭后也算已阅（关闭时刻 ≥ 一切打开期消息时刻）。
    #[test]
    fn unread_and_mark_close_semantics() {
        let mut b = SysMsgBox::new_with_close(0);
        b.sync_runs(&[run(1, 100, Some(110)), run(2, 200, Some(210))], &titles());
        assert_eq!(b.unread(), 2, "last_close=0 全新");
        b.last_close = 150; // 上次面板关闭在 110 后、210 前
        assert_eq!(b.unread(), 1);
        assert_eq!(
            b.items.iter().filter(|m| m.ts <= b.last_close).count(),
            1,
            "旧消息 dim 口径"
        );
        // 模拟打开面板期间到达新消息，随后关闭（mark_close 以 now 刷线）
        b.sync_runs(&[run(3, 250, Some(260))], &titles());
        b.last_close = 300; // mark_close 的可测替身（now=300 > 260）
        assert_eq!(b.unread(), 0, "打开期消息随关闭全部已阅");
        // 新消息再到达 → 红点复亮
        b.sync_runs(&[run(4, 350, Some(360))], &titles());
        assert_eq!(b.unread(), 1);
    }
}
