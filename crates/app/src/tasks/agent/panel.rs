//! 任务面板（095-1 §8.2）：fn bar【任务】按钮的锚定弹层。
//!
//! 2026-11-29 与子代理面板统一：面板壳/行版式在
//! [`crate::session::fn_bar::panel`]，本文件只把台账行映射成通用行。
//!
//! v1 只读：运行中任务 + 最近完成（≤30 条）。行内信息 = 状态 / 命令 / 耗时 /
//! 输出大小；点输出行在资源管理器里定位输出文件（模型侧用 `read_task_output`
//! 读内容，人看文件更直接）。
//!
//! 纪律：面板只渲染 [`super::AgentTasksState`] 的缓存行，不自己读盘；刷新点
//! 在 mod.rs（打开/事件/切会话/1s mtime 兜底）。elapsed 由 1s tick 触发重绘。

use gpui::AnyElement;

use crate::services::format::{fmt_duration_ms, now_ms};
use crate::session::fn_bar::panel::{self, PanelAction, PanelKind, PanelRow};

use super::ledger::AgentTaskRow;

/// 人类可读的字节量（台账只有数字，面板别显示 510244）
fn fmt_bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.)
    } else {
        format!("{:.1} MB", n as f64 / (1024. * 1024.))
    }
}

fn row(r: &AgentTaskRow) -> PanelRow {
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
    let meta = {
        let mut parts = vec![crate::i18n::tr(super::ledger::label_key(r.status)).to_string()];
        parts.push(format!("#{}", r.task_id));
        if r.output_bytes > 0 {
            parts.push(fmt_bytes(r.output_bytes));
        }
        parts.join(" · ")
    };
    PanelRow {
        title,
        status: r.status,
        meta,
        right: fmt_duration_ms(r.elapsed_ms(now_ms())),
        action: r
            .output_path
            .clone()
            .map(PanelAction::Reveal)
            .unwrap_or(PanelAction::None),
    }
}

/// 覆盖层入口（overlay_stack 调用）；`None` = 面板没开。
pub(crate) fn overlay(
    chat: &crate::Chat,
    weak: &gpui::WeakEntity<crate::Chat>,
    window: &gpui::Window,
    _cx: &gpui::Context<crate::Chat>,
) -> Option<AnyElement> {
    if !chat.agent_tasks.open {
        return None;
    }
    let anchor = chat.agent_tasks.anchor.borrow().map(|b| crate::PillAnchor {
        center_x: b.center().x,
        top: b.origin.y,
        bottom: b.origin.y + b.size.height,
    });
    let rows: Vec<PanelRow> = chat.agent_tasks.rows.iter().map(row).collect();
    Some(panel::overlay(
        weak,
        window,
        PanelKind::Tasks,
        crate::i18n::tr("agent_task.panel_title"),
        chat.agent_tasks.running_count(),
        chat.agent_tasks.done_count(),
        crate::i18n::tr("agent_task.panel_empty"),
        anchor,
        &chat.agent_tasks.scroll,
        &rows,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_labels_stay_short() {
        assert_eq!(fmt_bytes(7), "7 B");
        assert_eq!(fmt_bytes(2048), "2.0 KB");
        assert_eq!(fmt_bytes(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn row_falls_back_to_command_then_id() {
        let mut r = AgentTaskRow {
            task_id: "task_x".into(),
            command: String::new(),
            description: None,
            status: pf_context::domain::tasks::TaskStatus::Completed,
            pid: None,
            started_at: 0,
            ended_at: Some(1),
            duration_ms: Some(1),
            exit_code: Some(0),
            output_path: None,
            output_bytes: 0,
        };
        assert_eq!(row(&r).title, "#task_x");
        r.command = "cargo test".into();
        assert_eq!(row(&r).title, "cargo test");
        r.description = Some("跑测试".into());
        assert_eq!(row(&r).title, "跑测试");
    }
}
