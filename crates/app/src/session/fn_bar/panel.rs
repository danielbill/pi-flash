//! fn bar 锚定列表面板（子代理 / 后台任务共用一套设计）。
//!
//! 2026-11-29 用户定夺：子代理列表与任务列表「内容保持一致，遵循一样的
//! 设计」。两个按钮都住在 fn bar，弹层锚定/面板壳/行版式只能有一份：
//! 本模块提供面板壳与通用行，领域模块只负责把各自账本映射成 [`PanelRow`]。
//!
//! 2026-11-30 用户定规（两条菜单统一样式）：
//! - 宽 400、最高 500（超出滚动），列表 = 统一组件 [`crate::ui::vlist`]
//!   （设置-模型-模型列表同款）；
//! - 与 fn bar 下沿 2px、水平对按钮居中；
//! - 字体字号同 fn bar（[`font::FN_BAR`]）；
//! - 行两行：标题 / 「状态 运行时长 … 【停止】」，停止钮右对齐、仅运行中；
//! - 无内容时按钮 disable（开合判定在各自 `*_toggle`），菜单打不开。
//!
//! 纪律：面板只渲染领域状态里的缓存行，不自己读盘；刷新点在各自 mod.rs
//! （打开 / 事件 / 切会话 / 120ms 泵修订号比对）。

use gpui::prelude::*;
use gpui::{AnyElement, SharedString, Window, div, px, rgb};

use crate::appearance::theme::Theme;
use crate::ui::kit::{SingleLine, icon_btn};
use crate::ui::tokens::{font, radius, space};
use crate::ui::vlist::{VListHeight, vlist};
use pf_context::domain::tasks::TaskStatus;

/// 面板宽（用户定稿 2026-11-30：400）
pub(crate) const PANEL_W: f32 = 400.;
/// 列表最高 500（超出滚动）
pub(crate) const MAX_H: f32 = 500.;
/// 行高：两行文本 + 行内停止钮（ib::SM 22 为高度下界）
pub(crate) const ROW_H: f32 = 52.;
/// 与 fn bar 下沿的间距（用户定稿 2px）
pub(crate) const BAR_GAP: f32 = 2.;

/// 两个面板共用的行数据；领域适配器只填字段，不碰版式。
pub(crate) struct PanelRow {
    pub(crate) title: String,
    pub(crate) status: TaskStatus,
    /// 第二行状态文案（`agent_task.status.*` 的译文）
    pub(crate) status_text: String,
    /// 运行时长（空 = 不显示：子代理快照重建后没有起点）
    pub(crate) duration: String,
    pub(crate) action: PanelAction,
    /// 停止目标；`None` = 该行不出停止钮（非运行中 / 无 id / 扩展没装）
    pub(crate) stop: Option<StopTarget>,
}

/// 标题点击动作（`None` = 只读标题，无 hover/指针）。
#[derive(Clone, Debug)]
pub(crate) enum PanelAction {
    None,
    /// 打开子代理观察窗（子会话）
    OpenSubagent(String),
    /// 后台任务：命令全文弹窗（500×500，`Dialog::TaskCommand`）
    TaskCommand {
        task_id: String,
        command: String,
    },
}

/// 停止钮落到哪个扩展命令（PF 侧没有工具调用通道，扩展命令是唯一公共
/// 入口——与模型调 `stop_task` / `subagent_interrupt` 是同一份实现）。
#[derive(Clone, Debug)]
pub(crate) enum StopTarget {
    /// 子代理 child_id → `/pf-subagent-stop`
    Subagent(String),
    /// 后台任务 taskId → `/pf-task-stop`
    Task(String),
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

    /// 列表 id（vlist 的滚动位按 id 存，两个菜单各一份）
    fn list_id(self) -> &'static str {
        match self {
            PanelKind::Tasks => "fn-bar-task-list",
            PanelKind::Subagents => "fn-bar-subagent-list",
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
///
/// - `bar`：fn bar 的 bounds（canvas 捕获）——菜单顶缘 = 栏下沿 + 2px；
/// - `anchor`：按钮锚点——水平对按钮居中（无锚点 = 视口右侧兜底）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn overlay(
    weak: &gpui::WeakEntity<crate::Chat>,
    window: &Window,
    kind: PanelKind,
    empty: &str,
    anchor: Option<crate::PillAnchor>,
    bar: Option<gpui::Bounds<gpui::Pixels>>,
    rows: &[PanelRow],
) -> AnyElement {
    let t = crate::appearance::theme::theme();
    let vp = window.viewport_size();
    let panel_w = px(PANEL_W);
    let left = match anchor {
        Some(a) => a.center_x - panel_w / 2.,
        None => vp.width - panel_w - px(24.),
    };
    let left = left.min(vp.width - panel_w - px(8.)).max(px(8.));
    let top = bar
        .map(|b| b.origin.y + b.size.height + px(BAR_GAP))
        .or_else(|| anchor.map(|a| a.bottom + px(BAR_GAP)))
        .unwrap_or(px(64.));

    let layer = crate::ui::menu::menu_layer(None, weak, move |c, _cx| {
        kind.close(c);
    });

    let body = if rows.is_empty() {
        empty_row(empty)
    } else {
        let rows: Vec<PanelRow> = rows.iter().map(clone_row).collect();
        let weak_rows = weak.clone();
        vlist(
            kind.list_id(),
            rows.len(),
            ROW_H,
            VListHeight::Capped(MAX_H),
            true,
            true,
            "",
            None,
            move |ix, _window, _cx| row(&rows[ix], ix, &weak_rows, t),
        )
    };

    // 卡片壳：vlist 自带描边/圆角/滚动条，外层只给绝对定位 + 投影 + 底色
    //（再画一层边框就成了双线）。字体族与字号钉面板字体/栏字号（同 fn bar），
    // 否则继承会话页根的会话字体（霞鹭文楷）——与按钮不一致（2026-11-30）。
    let card = crate::ui::overlay::stop_click(
        div()
            .absolute()
            .left(left)
            .top(top)
            .w(panel_w)
            .rounded(px(radius::CARD))
            .bg(rgb(t.bg))
            .font_family(crate::appearance::panel_font().family.clone())
            .text_size(crate::appearance::ui_size(font::FN_BAR))
            .shadow_lg()
            .overflow_hidden()
            .child(body),
    );
    layer.child(card).into_any_element()
}

fn clone_row(r: &PanelRow) -> PanelRow {
    PanelRow {
        title: r.title.clone(),
        status: r.status,
        status_text: r.status_text.clone(),
        duration: r.duration.clone(),
        action: r.action.clone(),
        stop: r.stop.clone(),
    }
}

/// 空态（按钮已 disable 正常打不开；这里只兜「开到一半清空」的竞态）。
fn empty_row(text: &str) -> AnyElement {
    let t = crate::appearance::theme::theme();
    div()
        .px(px(space::SP6))
        .py(px(space::SP5))
        .text_size(crate::appearance::ui_size(font::FN_BAR))
        .text_color(rgb(t.text_dim))
        .child(SharedString::from(text.to_string()))
        .into_any_element()
}

/// 行：第一行标题（可点）、第二行「状态 时长 … 停止钮」。
fn row(
    r: &PanelRow,
    ix: usize,
    weak: &gpui::WeakEntity<crate::Chat>,
    t: &'static Theme,
) -> AnyElement {
    let fs = crate::appearance::ui_size(font::FN_BAR);
    let color = status_color(r.status, t);

    // 标题：只有带动作的行才可点（任务 → 命令弹窗；子代理 → 观察窗）
    let clickable = !matches!(r.action, PanelAction::None);
    let action = r.action.clone();
    let weak_click = weak.clone();
    let title = div()
        .id(SharedString::from(format!("fn-bar-panel-title-{ix}")))
        .text_size(fs)
        .text_color(rgb(t.text))
        .w_full()
        .single_line()
        .when(clickable, move |d| {
            d.cursor_pointer()
                .hover(|s| s.text_color(rgb(t.accent)))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let action = action.clone();
                    let _ = weak_click.update(cx, |c, cx| match action {
                        PanelAction::None => {}
                        PanelAction::OpenSubagent(child_id) => {
                            if let Some(path) = c.session_file_for_child(cx, &child_id) {
                                c.subagent_list.open = false;
                                c.open_subagent_session_window(path, cx);
                            }
                        }
                        PanelAction::TaskCommand { task_id, command } => {
                            c.agent_tasks.open = false;
                            c.dlg.dialog = Some(crate::Dialog::TaskCommand {
                                task_id,
                                command,
                                scroll: gpui::ScrollHandle::new(),
                            });
                            cx.notify();
                        }
                    });
                })
        })
        .child(SharedString::from(r.title.clone()));

    let mut second = div().flex().items_center().gap(px(space::SP3)).child(
        div()
            .text_size(fs)
            .text_color(rgb(color))
            .child(SharedString::from(r.status_text.clone())),
    );
    if !r.duration.is_empty() {
        second = second.child(
            div()
                .text_size(fs)
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(r.duration.clone())),
        );
    }
    second = second.child(div().flex_1());
    if let Some(stop) = &r.stop {
        let stop = stop.clone();
        second = second.child(icon_btn(
            SharedString::from(format!("fn-bar-panel-stop-{ix}")),
            weak,
            "stop",
            "task.stop",
            false,
            move |c, cx| match &stop {
                StopTarget::Task(task_id) => c.agent_task_stop(task_id, cx),
                StopTarget::Subagent(child_id) => c.subagent_stop(child_id, cx),
            },
        ));
    }
    div()
        .id(SharedString::from(format!("fn-bar-panel-row-{ix}")))
        .h(px(ROW_H))
        .px(px(space::SP6))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(space::SP1))
        .child(title)
        .child(second)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_geometry_matches_the_spec() {
        assert_eq!(PANEL_W, 400.);
        assert_eq!(MAX_H, 500.);
        assert_eq!(BAR_GAP, 2.);
        assert_eq!((MAX_H / ROW_H).floor(), 9.);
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
