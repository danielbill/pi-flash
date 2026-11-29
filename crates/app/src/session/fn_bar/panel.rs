//! fn bar 锚定列表面板（任务 / 子代理共用一套设计）。
//!
//! 2026-11-29 用户定夺：子代理列表与任务列表「内容保持一致，遵循一样的
//! 设计」。两个按钮都住在 fn bar，弹层锚定/面板壳/行版式只能有一份：
//! 本模块提供面板壳与通用行，领域模块只负责把各自账本映射成 [`PanelRow`]。
//!
//! 纪律：面板只渲染领域状态里的缓存行，不自己读盘；刷新点在各自 mod.rs
//! （打开 / 事件 / 切会话 / 120ms 泵修订号比对）。

use gpui::prelude::*;
use gpui::{AnyElement, SharedString, div, px, rgb};

use crate::appearance::theme::Theme;
use crate::session::picker_shell::{empty_row, picker_card, pill_anchor_edges};
use crate::ui::kit::{SingleLine, status_dot};
use crate::ui::tokens::{font, ib, panel_ctrl, radius, space};
use pf_context::domain::tasks::TaskStatus;

pub(crate) const PANEL_W: f32 = 380.;
pub(crate) const ROW_H: f32 = 52.;
pub(crate) const MAX_ROWS: usize = 10;

/// 两个面板共用的行数据；领域适配器只填字段，不碰版式。
pub(crate) struct PanelRow {
    pub(crate) title: String,
    pub(crate) status: TaskStatus,
    pub(crate) meta: String,
    /// 右侧短文本（任务 = 耗时；子代理 = 轮次）
    pub(crate) right: String,
    pub(crate) action: PanelAction,
}

/// 行点击动作（`None` = 只读行，无 hover/指针）。
#[derive(Clone, Debug)]
pub(crate) enum PanelAction {
    None,
    /// 在资源管理器里定位文件（任务输出）
    Reveal(String),
    /// 打开子代理观察窗（子会话）
    OpenSubagent(String),
}

/// 关闭动作落到哪个状态槽位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelKind {
    Tasks,
    Subagents,
}

impl PanelKind {
    fn close(self, chat: &mut crate::Chat) {
        match self {
            PanelKind::Tasks => chat.agent_tasks.open = false,
            PanelKind::Subagents => chat.subagent_list.open = false,
        }
    }
}

/// 统一状态色（任务/子代理同一个六态映射）。
pub(crate) fn status_color(s: TaskStatus, t: &Theme) -> u32 {
    match s {
        TaskStatus::Running => t.accent,
        TaskStatus::Completed => crate::appearance::theme::NOTICE,
        TaskStatus::Failed => t.danger,
        TaskStatus::Killed | TaskStatus::Lost => crate::appearance::theme::WARN,
        TaskStatus::Cancelled | TaskStatus::Stopped => t.text_dim,
    }
}

/// 覆盖层入口。调用方先判 `open`，这里只负责画。
#[allow(clippy::too_many_arguments)]
pub(crate) fn overlay(
    weak: &gpui::WeakEntity<crate::Chat>,
    window: &gpui::Window,
    kind: PanelKind,
    title: &str,
    running: usize,
    done: usize,
    empty: &str,
    anchor: Option<crate::PillAnchor>,
    scroll: &gpui::ScrollHandle,
    rows: &[PanelRow],
) -> AnyElement {
    let t = crate::appearance::theme::theme();
    let vp = window.viewport_size();
    let panel_w = px(PANEL_W);
    let pos = pill_anchor_edges(anchor, vp, panel_w);

    let layer = crate::ui::menu::menu_layer(None, weak, move |c, _cx| {
        kind.close(c);
    });
    let mut children: Vec<AnyElement> = Vec::new();
    for (ix, r) in rows.iter().enumerate() {
        children.push(row(r, ix, weak, t));
    }
    if children.is_empty() {
        children.push(empty_row(SharedString::from(empty.to_string())));
    }
    let body = div()
        .id("fn-bar-panel-list")
        .h(px(list_h(rows.len())))
        .overflow_y_scroll()
        .track_scroll(scroll)
        .flex()
        .flex_col()
        .children(children);
    let card = crate::ui::overlay::stop_click(
        picker_card(pos, panel_w, t)
            .child(header(weak, title, running, done, kind, t))
            .child(body),
    );
    layer.child(card).into_any_element()
}

fn header(
    weak: &gpui::WeakEntity<crate::Chat>,
    title: &str,
    running: usize,
    done: usize,
    kind: PanelKind,
    t: &'static Theme,
) -> AnyElement {
    let weak_close = weak.clone();
    let title = title.to_string();
    div()
        // 2026-11-30 用户定案：标题栏 38 = dock 控制栏同高（§5.12 BAR_H）
        .h(px(panel_ctrl::BAR_H))
        .px(px(space::SP5))
        .flex()
        .items_center()
        .gap(px(space::SP3))
        .border_b_1()
        .border_color(rgb(t.border))
        .child(
            div()
                .text_size(crate::appearance::ui_size(font::FN_BAR_PANEL_TITLE))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(t.text))
                .child(SharedString::from(title)),
        )
        .child(
            div()
                .text_size(crate::appearance::ui_size(font::FN_BAR_PANEL_META))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(crate::i18n::tf(
                    "agent_task.panel_counts",
                    &[("run", running.to_string()), ("done", done.to_string())],
                ))),
        )
        .child(div().flex_1())
        .child(
            div()
                .id("fn-bar-panel-close")
                .flex()
                .items_center()
                .justify_center()
                .size(px(ib::SM))
                .rounded(px(radius::INLINE))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t.bg_hover)))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    let _ = weak_close.update(cx, |c, cx| {
                        kind.close(c);
                        cx.notify();
                    });
                })
                .child(crate::ui::icon("x", 12., t.text_dim)),
        )
        .into_any_element()
}

fn row(
    r: &PanelRow,
    ix: usize,
    weak: &gpui::WeakEntity<crate::Chat>,
    t: &'static Theme,
) -> AnyElement {
    let color = status_color(r.status, t);
    let action = r.action.clone();
    let weak_click = weak.clone();
    let clickable = !matches!(action, PanelAction::None);
    div()
        .id(SharedString::from(format!("fn-bar-panel-row-{ix}")))
        .h(px(ROW_H))
        .px(px(space::SP5))
        .flex()
        .items_center()
        .gap(px(space::SP4))
        .when(clickable, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(rgb(t.bg_hover)))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let action = action.clone();
                    let _ = weak_click.update(cx, |c, cx| match action {
                        PanelAction::None => {}
                        PanelAction::Reveal(path) => {
                            crate::services::shell_open::reveal_in_explorer(std::path::Path::new(
                                &path,
                            ));
                        }
                        PanelAction::OpenSubagent(child_id) => {
                            if let Some(path) = c.session_file_for_child(cx, &child_id) {
                                c.subagent_list.open = false;
                                c.open_subagent_session_window(path, cx);
                            }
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
                        .text_size(crate::appearance::ui_size(font::FN_BAR_PANEL_ROW))
                        .text_color(rgb(t.text))
                        .w_full()
                        .single_line()
                        .child(SharedString::from(r.title.clone())),
                )
                .child(
                    div()
                        .text_size(crate::appearance::ui_size(font::FN_BAR_PANEL_META))
                        .text_color(rgb(t.text_dim))
                        .w_full()
                        .single_line()
                        .child(SharedString::from(r.meta.clone())),
                ),
        )
        .child(
            div()
                .text_size(crate::appearance::ui_size(font::FN_BAR_PANEL_META))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(r.right.clone())),
        )
        .into_any_element()
}

/// 列表尺寸：不足按内容高，超过 10 行封顶滚动。
pub(crate) fn list_h(n: usize) -> f32 {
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
        assert_eq!(status_color(TaskStatus::Running, t), t.accent);
        assert_eq!(status_color(TaskStatus::Failed, t), t.danger);
        assert_eq!(
            status_color(TaskStatus::Killed, t),
            crate::appearance::theme::WARN
        );
    }
}
