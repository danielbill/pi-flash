//! 编辑器状态栏浮层（023 fileView，Obsidian 同款）。
//!
//! 贴编辑区底缘 + 与控制面板相对的一侧（panel 在左 → 状态栏贴右缘，
//! panel 在右 → 贴左缘）；窗角（贴底+贴侧那角）方、其余三角 10px
//! （tokens::editor_statusbar，规范 §10.8）。内容三件居中：
//! x 行 y 字 z 字符——「字」= 小说文稿字数口径（super::stats）。
//!
//! 数据源 FileTab.stats：InputEvent::Change 订阅里整扫重算，变化才
//! cx.notify()（Chat 级重渲染是浮层数值活的前提，view.rs 订阅闭包）。
//! 本函数纯读状态，不做统计（统计不在渲染帧，避免大稿每帧整扫）。

use gpui::{AnyElement, SharedString, div, prelude::*, px, rgb};
use std::path::Path;

use crate::Chat;
use crate::appearance::theme::theme as T;
use crate::i18n::{tf, tr};
use crate::ui::tokens::{editor_statusbar, space};

/// 挂 file_view 主体外层（relative 包裹层）的 absolute 浮层；binary tab
/// （图片/灰屏）无统计，调用侧不挂。
pub(crate) fn editor_statusbar(chat: &Chat, path: &Path) -> AnyElement {
    let t = T();
    let stats = chat
        .ws
        .file_cache
        .get(path)
        .map(|f| f.stats)
        .unwrap_or_default();
    let font = crate::appearance::panel_font();

    // Obsidian 同构：贴窗缘的底角方（与控制面板相对侧），其余三角 10
    let r = px(editor_statusbar::R);
    let (tl, tr_r, bl, br) = if chat.layout.panel_right {
        (r, r, px(0.), r) // 面板在右 → 状态栏贴左缘 → 左下角方
    } else {
        (r, r, r, px(0.)) // 面板在左 → 状态栏贴右缘 → 右下角方
    };

    div()
        .absolute()
        .bottom_0()
        .when(chat.layout.panel_right, |d| d.left_0())
        .when(!chat.layout.panel_right, |d| d.right_0())
        .w(px(editor_statusbar::W))
        .h(px(editor_statusbar::H))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(space::SP7))
        .bg(rgb(t.bg_panel))
        .border_1()
        .border_color(rgb(t.border))
        .rounded_tl(tl)
        .rounded_tr(tr_r)
        .rounded_bl(bl)
        .rounded_br(br)
        .font_family(font.family)
        .text_size(crate::appearance::ui_size(11.))
        .text_color(rgb(t.text_muted))
        .child(stat_item(stats.lines, "editor_statusbar.line_count"))
        .child(stat_item(stats.words, "editor_statusbar.word_count"))
        .child(stat_item(stats.chars, "editor_statusbar.char_count"))
        .into_any_element()
}

fn stat_item(n: u32, key: &'static str) -> AnyElement {
    div()
        .child(SharedString::from(tf(tr(key), &[("n", n.to_string())])))
        .into_any_element()
}
