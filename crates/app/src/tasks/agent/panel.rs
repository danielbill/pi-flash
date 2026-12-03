//! 任务面板（095-1 §8.2）：fn bar【任务】按钮的锚定弹层。
//!
//! 2026-11-29 与子代理面板统一；2026-11-30 用户定规：400×500 封顶统一列表、
//! 行两行——标题 / 「状态 运行时长 … 【停止】」，运行中置顶、结束按完成时刻
//! 倒序（排序在 [`super::ledger::shape`]），点标题打开命令全文弹窗。
//!
//! 纪律：面板只渲染 [`super::AgentTasksState`] 的缓存行，不自己读盘；刷新点
//! 在 mod.rs（打开/事件/切会话/1s mtime 兜底）。elapsed 由 1s tick 触发重绘。

use gpui::AnyElement;

use crate::services::format::{fmt_duration_ms, now_ms};
use crate::session::fn_bar::panel::{self, PanelAction, PanelKind, PanelRow, StopTarget};

use super::ledger::AgentTaskRow;

/// 停止按钮走扩展命令（pf-taskrunner `stop_task` 的同一实现）
pub(crate) const STOP_COMMAND: &str = "pf-task-stop";

fn row(r: &AgentTaskRow, now_ms: i64, can_stop: bool) -> PanelRow {
    let title = r
        .description
        .clone()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| {
            if r.command.is_empty() {
                format!("#{}", r.task_id)
            } else {
                r.command.clone()
            }
        });
    let running = r.status.is_running();
    PanelRow {
        title,
        status: r.status,
        status_text: crate::i18n::tr(super::ledger::label_key(r.status)).to_string(),
        duration: fmt_duration_ms(r.elapsed_ms(now_ms)),
        // 标题点击 = 命令全文弹窗（宽 600、高随内容封顶 500）
        action: PanelAction::TaskCommand {
            task_id: r.task_id.clone(),
            command: r.command.clone(),
        },
        stop: (running && can_stop).then(|| StopTarget::Task(r.task_id.clone())),
    }
}

/// 覆盖层入口（overlay_stack 调用）；`None` = 面板没开。
pub(crate) fn overlay(
    chat: &crate::Chat,
    weak: &gpui::WeakEntity<crate::Chat>,
    window: &gpui::Window,
    cx: &gpui::App,
) -> Option<AnyElement> {
    if !chat.agent_tasks.open {
        return None;
    }
    let __t = std::time::Instant::now();
    let anchor = chat.agent_tasks.anchor.borrow().map(|b| crate::PillAnchor {
        center_x: b.origin.x + b.size.width / 2.,
        top: b.origin.y,
        bottom: b.origin.y + b.size.height,
    });
    let bar = *chat.dlg.fn_bar_rect.borrow();
    let can_stop = chat
        .pool
        .runtimes
        .get(&chat.pool.active_key)
        .is_some_and(|rt| rt.read(cx).commands.iter().any(|c| c.name == STOP_COMMAND));
    let now = now_ms();
    let rows: Vec<PanelRow> = chat
        .agent_tasks
        .rows()
        .iter()
        .map(|r| row(r, now, can_stop))
        .collect();
    let el = panel::overlay(
        weak,
        window,
        PanelKind::Tasks,
        crate::i18n::tr("agent_task.panel_empty"),
        anchor,
        bar,
        &rows,
    );
    // 压测仪器（PI_FLASH_PERF 门控）：打开态每帧一次；关闭态在上面的
    // 早退里，零开销
    crate::perf_span("frame.fnbar.tasks", __t);
    Some(el)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::agent::ledger::AgentCarrier;

    fn sample() -> AgentTaskRow {
        AgentTaskRow {
            task_id: "task_x".into(),
            carrier: AgentCarrier::Shell,
            command: String::new(),
            description: None,
            status: pf_context::domain::tasks::TaskStatus::Running,
            pid: Some(7),
            started_at: 1_000,
            ended_at: None,
            duration_ms: None,
            exit_code: None,
            output_path: None,
            output_bytes: 0,
        }
    }

    #[test]
    fn row_falls_back_to_command_then_id() {
        let mut r = sample();
        assert_eq!(row(&r, 2_000, false).title, "#task_x");
        r.command = "cargo test".into();
        assert_eq!(row(&r, 2_000, false).title, "cargo test");
        r.description = Some("跑测试".into());
        assert_eq!(row(&r, 2_000, false).title, "跑测试");
    }

    #[test]
    fn stop_only_for_running_rows_with_the_command_available() {
        let run = sample();
        assert!(row(&run, 2_000, true).stop.is_some());
        assert!(row(&run, 2_000, false).stop.is_none());
        let mut done = sample();
        done.status = pf_context::domain::tasks::TaskStatus::Completed;
        assert!(row(&done, 2_000, true).stop.is_none());
    }

    #[test]
    fn duration_reads_the_local_clock_while_running() {
        let run = sample();
        assert_eq!(row(&run, 61_000, false).duration, "1m");
    }
}
