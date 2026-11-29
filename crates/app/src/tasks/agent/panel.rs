//! 任务面板（095-1 §8.2）：fn bar【任务】按钮的锚定弹层。
//!
//! v1 只读：运行中任务 + 最近完成（≤30 条）。行内信息 = 状态 / 命令 / 耗时 /
//! 输出大小；点输出行在资源管理器里定位输出文件（模型侧用 `read_task_output`
//! 读内容，人看文件更直接）。
//!
//! 纪律：面板只渲染 [`super::AgentTasksState`] 的缓存行，不自己读盘；刷新点
//! 在 mod.rs（打开/事件/切会话）。elapsed 由 1s tick 触发重绘。

use gpui::prelude::*;
use gpui::{AnyElement, SharedString, div, px, rgb};

use crate::appearance::theme::Theme;
use crate::services::format::{fmt_duration_ms, now_ms};
use crate::session::picker_shell::{empty_row, picker_card, pill_anchor_edges};
use crate::ui::kit::{SingleLine, status_dot};
use crate::ui::tokens::{btn, ib, radius, space};

use super::ledger::{AgentStatus, AgentTaskRow};

const PANEL_W: f32 = 380.;
const ROW_H: f32 = 52.;
const MAX_ROWS: usize = 10;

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

fn status_color(s: AgentStatus, t: &Theme) -> u32 {
    match s {
        AgentStatus::Running => t.accent,
        AgentStatus::Completed => crate::appearance::theme::NOTICE,
        AgentStatus::Failed => t.danger,
        AgentStatus::Killed | AgentStatus::Lost => crate::appearance::theme::WARN,
        AgentStatus::Cancelled | AgentStatus::Stopped => t.text_dim,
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
    let t = crate::appearance::theme::theme();
    let states = &chat.agent_tasks;
    let vp = window.viewport_size();
    let panel_w = px(PANEL_W);
    let pos = pill_anchor_edges(
        states.anchor.borrow().map(|b| crate::PillAnchor {
            center_x: b.center().x,
            top: b.origin.y,
            bottom: b.origin.y + b.size.height,
        }),
        vp,
        panel_w,
    );

    let layer = crate::ui::menu::menu_layer(None, weak, |c, _cx| {
        c.agent_tasks.open = false;
    });
    let mut rows: Vec<AnyElement> = Vec::new();
    for (ix, r) in states.rows.iter().enumerate() {
        rows.push(row(r, ix, weak, t));
    }
    if rows.is_empty() {
        rows.push(empty_row(SharedString::from(crate::i18n::tr(
            "agent_task.panel_empty",
        ))));
    }
    let body = div()
        .id("agent-task-panel-list")
        .h(px(list_h(states.rows.len())))
        .overflow_y_scroll()
        .track_scroll(&states.scroll)
        .flex()
        .flex_col()
        .children(rows);
    let card = crate::ui::overlay::stop_click(
        picker_card(pos, panel_w, t)
            .child(header(chat, weak, t))
            .child(body),
    );
    Some(layer.child(card).into_any_element())
}

fn header(
    chat: &crate::Chat,
    weak: &gpui::WeakEntity<crate::Chat>,
    t: &'static Theme,
) -> AnyElement {
    let running = chat.agent_tasks.running_count();
    let done = chat.agent_tasks.done_count();
    let weak_close = weak.clone();
    div()
        .h(px(btn::LG_H + space::SP2))
        .px(px(space::SP5))
        .flex()
        .items_center()
        .gap(px(space::SP3))
        .border_b_1()
        .border_color(rgb(t.border))
        .child(
            div()
                .text_size(crate::appearance::ui_size(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(t.text))
                .child(SharedString::from(crate::i18n::tr(
                    "agent_task.panel_title",
                ))),
        )
        .child(
            div()
                .text_size(crate::appearance::ui_size(10.5))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(crate::i18n::tf(
                    "agent_task.panel_counts",
                    &[("run", running.to_string()), ("done", done.to_string())],
                ))),
        )
        .child(div().flex_1())
        .child(
            div()
                .id("agent-task-panel-close")
                .flex()
                .items_center()
                .justify_center()
                .size(px(ib::SM))
                .rounded(px(radius::INLINE))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t.bg_hover)))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    let _ = weak_close.update(cx, |c, cx| {
                        c.agent_tasks.open = false;
                        cx.notify();
                    });
                })
                .child(crate::ui::icon("x", 12., t.text_dim)),
        )
        .into_any_element()
}

fn row(
    r: &AgentTaskRow,
    ix: usize,
    weak: &gpui::WeakEntity<crate::Chat>,
    t: &'static Theme,
) -> AnyElement {
    let color = status_color(r.status, t);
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
    let elapsed = fmt_duration_ms(r.elapsed_ms(now_ms()));
    let meta = {
        let mut parts = vec![crate::i18n::tr(super::ledger::label_key(r.status)).to_string()];
        parts.push(format!("#{}", r.task_id));
        if r.output_bytes > 0 {
            parts.push(fmt_bytes(r.output_bytes));
        }
        parts.join(" · ")
    };
    let out = r.output_path.clone();
    let weak_click = weak.clone();
    div()
        .id(SharedString::from(format!("agent-task-row-{ix}")))
        .h(px(ROW_H))
        .px(px(space::SP5))
        .flex()
        .items_center()
        .gap(px(space::SP4))
        .when(out.is_some(), |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(rgb(t.bg_hover)))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let path = out.clone().map(std::path::PathBuf::from);
                    let _ = weak_click.update(cx, |_c, _cx| {
                        if let Some(p) = path {
                            crate::services::shell_open::reveal_in_explorer(&p);
                        }
                    });
                })
        })
        .child(status_dot(color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::SP1))
                .child(
                    div()
                        .text_size(crate::appearance::ui_size(11.5))
                        .text_color(rgb(t.text))
                        .w_full()
                        .single_line()
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .text_size(crate::appearance::ui_size(10.5))
                        .text_color(rgb(t.text_dim))
                        .w_full()
                        .single_line()
                        .child(SharedString::from(meta)),
                ),
        )
        .child(
            div()
                .text_size(crate::appearance::ui_size(10.5))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(elapsed)),
        )
        .into_any_element()
}

/// 列表尺寸：不足按内容高，超过 10 行封顶滚动。
fn list_h(n: usize) -> f32 {
    if n == 0 {
        60.
    } else {
        (n as f32 * ROW_H).min(ROW_H * MAX_ROWS as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_height_caps_and_handles_empty() {
        assert_eq!(list_h(0), 60.);
        assert_eq!(list_h(3), 3. * ROW_H);
        assert_eq!(list_h(MAX_ROWS + 5), ROW_H * MAX_ROWS as f32);
    }

    #[test]
    fn status_colors_follow_the_notice_palette() {
        let t = crate::appearance::theme::theme();
        assert_eq!(status_color(AgentStatus::Running, t), t.accent);
        assert_eq!(status_color(AgentStatus::Failed, t), t.danger);
        assert_eq!(
            status_color(AgentStatus::Killed, t),
            crate::appearance::theme::WARN
        );
    }

    #[test]
    fn byte_labels_stay_short() {
        assert_eq!(fmt_bytes(7), "7 B");
        assert_eq!(fmt_bytes(2048), "2.0 KB");
        assert_eq!(fmt_bytes(3 * 1024 * 1024), "3.0 MB");
    }
}
