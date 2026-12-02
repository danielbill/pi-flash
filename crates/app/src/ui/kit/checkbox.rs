//! 勾选框（14px 方框 + 选中打勾）。见 §10.4。
//!
//! 原先在 `session/mcp_picker.rs` 与 `session/pi_extension_picker.rs` 各有
//! 一份逐字符相同的实现（090 收口时上移）。

use gpui::prelude::*;
use gpui::{AnyElement, div, px, rgb};

use crate::appearance::theme::theme as T;
use crate::ui::tokens::checkbox;

/// 14px 勾选框：选中 = accent 底 + 反色勾，未选 = 描边 + 面板底。
pub(crate) fn checkbox(checked: bool) -> AnyElement {
    let t = T();
    div()
        .size(px(checkbox::SIZE))
        .flex_shrink_0()
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(if checked { t.accent } else { t.border }))
        .bg(rgb(if checked { t.accent } else { t.bg_panel }))
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |d| {
            d.child(crate::ui::icon("check", checkbox::CHECK, t.accent_contrast))
        })
        .into_any_element()
}

/// 20px XL 档勾选框（038-3 终验收）：只看变更视图行选/全选用。
pub(crate) fn checkbox_xl(checked: bool) -> AnyElement {
    let t = T();
    div()
        .size(px(checkbox::SIZE_XL))
        .flex_shrink_0()
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(if checked { t.accent } else { t.border }))
        .bg(rgb(if checked { t.accent } else { t.bg_panel }))
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |d| {
            d.child(crate::ui::icon(
                "check",
                checkbox::CHECK_XL,
                t.accent_contrast,
            ))
        })
        .into_any_element()
}

/// 20px XL 三态勾选框（038-4 对齐 Zed 目录行）：`partial` = 部分
/// 子文件选中，accent 底 + 白横线（Zed indeterminate 同款）；`checked`
/// 优先级低于 partial。视觉件由 ui/kit 统一产出。
pub(crate) fn checkbox_xl_tri(checked: bool, partial: bool) -> AnyElement {
    let t = T();
    let on = checked || partial;
    div()
        .size(px(checkbox::SIZE_XL))
        .flex_shrink_0()
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(if on { t.accent } else { t.border }))
        .bg(rgb(if on { t.accent } else { t.bg_panel }))
        .flex()
        .items_center()
        .justify_center()
        .when(partial, |d| {
            d.child(crate::ui::icon(
                "minus",
                checkbox::CHECK_XL,
                t.accent_contrast,
            ))
        })
        .when(!partial && checked, |d| {
            d.child(crate::ui::icon(
                "check",
                checkbox::CHECK_XL,
                t.accent_contrast,
            ))
        })
        .into_any_element()
}
