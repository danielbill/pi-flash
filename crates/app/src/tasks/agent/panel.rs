//! 任务面板（095-1 §8.2）：fn bar【任务】按钮的锚定弹层。
//!
//! 2026-11-29 与子代理面板统一；2026-11-30 用户定规：400×500 封顶统一列表、
//! 行两行——标题 / 「状态 运行时长 … 【停止】」，运行中置顶、结束按完成时刻
//! 倒序（排序在 [`super::ledger::shape`]），点标题打开命令全文弹窗。
//!
//! 纪律：面板只渲染 [`super::AgentTasksState`] 的缓存行，不自己读盘；刷新点
//! 在 mod.rs（打开/事件/切会话/1s mtime 兜底）。elapsed 由 1s tick 触发重绘。

use gpui::prelude::*;
use gpui::{AnyElement, SharedString, Styled, div, px, rgb};

use pf_context::domain::tasks::TaskStatus;

use crate::services::format::{fmt_duration_ms, fmt_msg_time, now_ms};
use crate::session::fn_bar::panel::{self, PanelAction, PanelKind, PanelRow, StopTarget};

use super::ledger::AgentTaskRow;

/// 停止按钮走扩展命令（pf-taskrunner `bash_bg_task` stop 的同一实现）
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
        // 副行（2026-12-06 用户定稿）：`开始于 12月8日 07:32 · 用时 1h2m44s`——
        // 时刻恒取 started_at（运行中/结束态同构更规整）；用时运行中每秒跳
        duration: format!(
            "{} {} · {} {}",
            crate::i18n::tr("agent_task.started_at"),
            fmt_msg_time(r.started_at),
            crate::i18n::tr("stats.duration"),
            fmt_duration_ms(r.elapsed_ms(now_ms)),
        ),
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
        Some(stats_bar(&rows, "monitor-play")),
    );
    // 压测仪器（PI_FLASH_PERF 门控）：打开态每帧一次；关闭态在上面的
    // 早退里，零开销
    crate::perf_span("frame.fnbar.tasks", __t);
    Some(el)
}

/// 统计栏（2026-12-06 用户令）：高度 = fn bar（[`tokens::panel_ctrl::BAR_H`]），
/// 底部全宽 1px 分隔线（导航总结栏同款 alpha）。六组「icon 数字」从左到右：
/// 会话内总任务数（layers，dim，全角冒号）/ 运行中（…，accent）/ 完成
/// （circle-check，NOTICE）/ 异常（circle-slash，WARN：停/杀/失联三态合桶，
/// 与 [`crate::tasks::registry::status_color`] 同口径）/ 失败（circle-x，
/// danger）/ 取消（7px 灰点，text_dim）。数字 11px 全 dim（导航习法：只有
/// icon 带色）。口径 = 面板当前行（[`super::AgentTasksState`] 缓存，含历史）。
/// 面板顶部统计栏（2026-12-06 用户令）：六组计数 = 总数/运行中/完成/
/// 异常(停+杀+失联)/失败/取消；总数 icon 由调用方传（任务面板 =
/// monitor-play，子代理面板 = bot，与 fn bar 归属钮一致），其余五组
/// 两面板完全同构（运行中 circle-play dim、取消 placeholder 灰等）。
pub(crate) fn stats_bar(rows: &[PanelRow], total_icon: &'static str) -> AnyElement {
    use crate::appearance::theme::{NOTICE, WARN};
    use crate::ui::tokens::{icon as tok_icon, panel_ctrl, space};
    let t = crate::appearance::theme::theme();
    let dim = t.text_dim;
    let (mut running, mut completed, mut warn, mut failed, mut cancelled) = (0usize, 0, 0, 0, 0);
    for r in rows {
        match r.status {
            TaskStatus::Running => running += 1,
            TaskStatus::Completed => completed += 1,
            TaskStatus::Killed | TaskStatus::Stopped | TaskStatus::Lost => warn += 1,
            TaskStatus::Failed => failed += 1,
            TaskStatus::Cancelled => cancelled += 1,
        }
    }
    let num = |n: usize, colon: bool, color: u32| {
        div()
            .text_size(crate::appearance::ui_size(11.))
            .text_color(rgb(color))
            .child(SharedString::from(if colon {
                format!("{n}：")
            } else {
                n.to_string()
            }))
    };
    let group = |icon: AnyElement, n: usize, color: u32| {
        div()
            .flex()
            .items_center()
            .gap(px(space::SP4))
            .child(icon)
            .child(num(n, false, color))
    };
    div()
        .h(px(panel_ctrl::BAR_H))
        .flex_shrink_0()
        .flex()
        .items_center()
        // 2026-12-06 用户令：统计行首与列表内容列（列二）对齐——左留白 =
        // 行左留白 + 状态列 + 列间 gap（由常量推导不裸写）
        .pl(px(space::SP6
            + crate::session::fn_bar::panel::DOT_COL
            + space::SP4))
        .pr(px(space::SP6))
        // 组间 gap = 20px（2026-12-06 用户令）
        .gap(px(20.))
        .border_b_1()
        .border_color(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x80)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::SP4))
                // 2026-12-06 用户令：总数 icon 换 monitor-play（与 fn bar
                // 「后台任务」钮一致，原 layers 不达意）；子代理面板传 bot
                .child(crate::ui::icon(total_icon, tok_icon::MD, dim))
                .child(num(rows.len(), true, dim)),
        )
        // 运行中 = circle-play（2026-12-06 用户令，只用于统计栏；列表行
        // 运行中仍不画 icon）。色不用主题色，随总数 icon 同 dim（复令）
        .child(group(
            crate::ui::icon("circle-play", tok_icon::MD, dim),
            running,
            dim,
        ))
        .child(group(
            crate::ui::icon("circle-check", tok_icon::MD, NOTICE),
            completed,
            dim,
        ))
        .child(group(
            crate::ui::icon("circle-slash", tok_icon::MD, WARN),
            warn,
            dim,
        ))
        .child(group(
            crate::ui::icon("circle-x", tok_icon::MD, t.danger),
            failed,
            dim,
        ))
        .child(
            // 取消 = circle-dashed（2026-12-07 用户令，替换 7px 灰点），
            // icon 与数字都用 placeholder 灰（text_faint）
            div()
                .flex()
                .items_center()
                .gap(px(space::SP4))
                .child(crate::ui::icon("circle-dashed", tok_icon::MD, t.text_faint))
                .child(num(cancelled, false, t.text_faint)),
        )
        .into_any_element()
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
            probe_fails: 0,
            first_seen_creation: None,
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
        let d = row(&run, 61_000, false).duration;
        assert!(d.contains("1m"), "{d}");
        assert!(d.contains('·'), "{d}");
    }

    #[test]
    fn meta_line_leads_with_start_time_then_duration() {
        let mut done = sample();
        done.status = pf_context::domain::tasks::TaskStatus::Completed;
        done.started_at = 1_000;
        done.ended_at = Some(61_000);
        let d = row(&done, 999_999, false).duration;
        // 时刻恒取 started_at；用时来自台账时长（ended-started），与 now 无关
        assert!(d.starts_with("开始于"), "{d}");
        assert!(d.contains('·'), "{d}");
        assert!(d.contains("1m"), "{d}");
    }
}
