//! 编辑器状态栏浮层（023 fileView，Obsidian 同款）。
//!
//! 贴编辑区底缘 + 与控制面板相对的一侧（panel 在左 → 状态栏贴右缘，
//! panel 在右 → 贴左缘）；宽随内容伸缩（两侧 padding 20，tokens::
//! editor_statusbar，规范 §10.8）。圆角 20 只在远离窗缘的外上角一个，
//! 贴窗缘的三个角全方（Obsidian 截图同款）。
//!
//! 内容单文本三件两空格相连：x 行 y 个字 z 个字符——数字千分号；
//! 「字/字符」中文带量词（三语键内自带）；字体族与字号全随面板字体
//! 槽位（panel_font）。数据源 FileTab.stats：InputEvent::Change 订阅里
//! 整扫重算，变化才 cx.notify()（view.rs 订阅闭包）；本函数纯读状态。

use gpui::{AnyElement, SharedString, div, prelude::*, px, rgb};
use std::path::Path;

use crate::Chat;
use crate::appearance::theme::theme as T;
use crate::i18n::{tf, tr};
use crate::ui::tokens::editor_statusbar;

/// 挂 file_view 主体外层（relative 包裹层）的 absolute 浮层；binary tab
/// （图片/灰屏）无统计，调用侧不挂。
pub(crate) fn editor_statusbar(chat: &Chat, path: &Path) -> AnyElement {
    let t = T();
    // 选中态（023 二期）：有选区显示选中区间的字/字符两件（用户定夺
    // 2026-12-08：选中态行数有歧义——选区不含尾换行时跨行也只算 1 行，
    // 去掉行件只留后两组），无选区回全文三件；宽随内容自动缩短
    let ft = chat.ws.file_cache.get(path);
    let sel_active = ft.map(|f| f.sel_stats.is_some()).unwrap_or(false);
    let stats = ft
        .map(|f| f.sel_stats.unwrap_or(f.stats))
        .unwrap_or_default();
    // 字体族 + 字号全随「面板字体」槽位（用户定夺 2026-12-08）
    let font = crate::appearance::panel_font();

    // Obsidian 同款（截图2）：只有「远离窗缘的外上角」一个圆角，贴底
    // + 贴侧的两边共三个角全方
    let r = px(editor_statusbar::R);
    let zero = px(0.);
    let (tl, tr_r, bl, br) = if chat.layout.panel_right {
        (zero, r, zero, zero) // 面板在右 → 状态栏贴左缘 → 外上角 = 右上
    } else {
        (r, zero, zero, zero) // 面板在左 → 状态栏贴右缘 → 外上角 = 左上
    };

    // 三件两空格相连（数字千分号；量词/单位在三语键内自带）；选中态两件
    let text = if sel_active {
        format!(
            "{}  {}",
            item(stats.words, "editor_statusbar.word_count"),
            item(stats.chars, "editor_statusbar.char_count"),
        )
    } else {
        format!(
            "{}  {}  {}",
            item(stats.lines, "editor_statusbar.line_count"),
            item(stats.words, "editor_statusbar.word_count"),
            item(stats.chars, "editor_statusbar.char_count"),
        )
    };

    div()
        .absolute()
        .bottom_0()
        .when(chat.layout.panel_right, |d| d.left_0())
        .when(!chat.layout.panel_right, |d| d.right_0())
        .h(px(editor_statusbar::H))
        .flex()
        .items_center()
        .px(px(editor_statusbar::PAD))
        .bg(rgb(t.chrome)) // 与 topbar/控制面板底部标签栏同色（用户定夺 2026-12-08）
        // 靠边一侧不画描边（用户定夺 2026-12-08）：贴底贴侧两缘无 border；
        // 顶沿（贴编辑区）与远离窗缘的侧沿保留分隔线
        .border_t_1()
        .border_b_0()
        .when(chat.layout.panel_right, |d| d.border_l_0().border_r_1())
        .when(!chat.layout.panel_right, |d| d.border_l_1().border_r_0())
        .border_color(rgb(t.border))
        .rounded_tl(tl)
        .rounded_tr(tr_r)
        .rounded_bl(bl)
        .rounded_br(br)
        .font_family(font.family)
        // 字号 = 面板字号 -1（用户定夺 2026-12-08）
        .text_size(px(font.size - 1.))
        .text_color(rgb(t.text_muted))
        .child(SharedString::from(text))
        .into_any_element()
}

/// 数字千分号（3 位一逗，如 3,034）。
fn thousands(n: u32) -> String {
    let s = n.to_string();
    let len = s.len();
    s.chars().enumerate().fold(
        String::with_capacity(s.len() + s.len() / 3),
        |mut out, (i, c)| {
            if i > 0 && (len - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
            out
        },
    )
}

fn item(n: u32, key: &'static str) -> String {
    tf(tr(key), &[("n", thousands(n))])
}
