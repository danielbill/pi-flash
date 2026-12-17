//! SkillHub 技能市场——index 卡分段外壳（090-5）。
//! 全部尺寸/颜色引用 040-1 的 design 字面量层；分段外壳走 `market::shell`
//! 公共件（几何共享、色板注入）。分段防整页重排的理由见 040-1 §3.5。

use gpui::prelude::*;
use gpui::{AnyElement, IntoElement, SharedString, Styled};

use super::super::pi_native_market::design::{self as d, Metrics, px18, sp};
use crate::i18n::tr;

fn card_header(title: AnyElement, right: Option<AnyElement>, m: &Metrics) -> AnyElement {
    crate::market::shell::card_header(title, right, m, d::line())
}

/// 居中外壳：定宽段盒子显式左右留白（`mx_auto` 在列表项里不可靠，040-1 踩点）。
fn centered(inner: gpui::Div, m: &Metrics) -> gpui::Div {
    crate::market::shell::centered(inner, m)
}

/// 段外壳：两侧描边 + 面板底；`top/bottom` = 首/末段补边。
fn slice_shell(m: &Metrics, top: bool, bottom: bool) -> gpui::Div {
    crate::market::shell::slice_shell(m, top, bottom, d::panel(), d::line())
}

/// 标题件：mono + accent 斜杠副题（原型 `标题 <i>/ 副题</i>` 的移植）。
/// 中文不套 `spaced` 字距模拟（CJK 本身等宽，插细空格反而难看）。
pub(super) fn header_title(main: &str, sub: Option<&str>) -> AnyElement {
    let mut t = gpui::div()
        .flex()
        .items_baseline()
        .gap(gpui::px(7.))
        .font_family(d::MONO)
        .font_weight(gpui::FontWeight::BOLD)
        .text_size(gpui::px(px18::TITLE_FS))
        .text_color(d::text())
        .child(SharedString::from(main.to_string()));
    if let Some(sub) = sub {
        t = t.child(
            gpui::div()
                .font_weight(gpui::FontWeight::NORMAL)
                .italic()
                .text_color(gpui::rgba(crate::appearance::theme::rgba_a(0x9fa4ab, 0.9)))
                .child(SharedString::from(format!("/ {sub}"))),
        );
    }
    t.into_any_element()
}

/// ② index 卡上段：数据来源声明头 + 计数 + 工具栏（+ 错误横条）。
pub(super) fn index_head(
    bar: AnyElement,
    banner: Option<AnyElement>,
    shown: usize,
    total: usize,
    page: usize,
    filtered: bool,
    m: &Metrics,
) -> AnyElement {
    let total = if total > 0 { total } else { shown };
    // 计数口径：`1-50 / 6,237`（千分位 + 斜杠空格；过滤/客户端排序时
    // 服务端 total 对过滤集无意义，按本页真实值）
    let range = if shown == 0 {
        format!("0 / {}", crate::market::pi_native_market::thousands(total))
    } else if !filtered && page > 1 {
        let start = (page - 1) * pi_link::market::skillhub::PAGE_SIZE + 1;
        format!(
            "{}-{} / {}",
            crate::market::pi_native_market::thousands(start),
            crate::market::pi_native_market::thousands(start + shown - 1),
            crate::market::pi_native_market::thousands(total)
        )
    } else {
        format!(
            "1-{} / {}",
            shown,
            crate::market::pi_native_market::thousands(total)
        )
    };
    let count = gpui::div()
        .font_family(d::MONO)
        .text_size(gpui::px(px18::COUNT_FS))
        .text_color(d::muted())
        .child(SharedString::from(range));

    let mut body = gpui::div()
        .px(gpui::px(m.card_pad_body))
        .pt(gpui::px(m.card_pad_body))
        .pb(gpui::px(sp::BODY_GAP))
        .child(bar);
    if let Some(b) = banner {
        body = body.child(b);
    }

    // 顶部留白：040-1 由「最近发布」段的 pt(shell_pad) 提供；本页已删该段
    // （090-5），顶部 padding 补在此处，与 pi.dev 页首留白一致
    centered(
        slice_shell(m, true, false)
            .child(card_header(
                header_title(tr("market.skill.src_title"), None),
                Some(count.into_any_element()),
                m,
            ))
            .child(body),
        m,
    )
    .pt(gpui::px(m.shell_pad))
    .into_any_element()
}

/// 错误横条（原型 `.state-banner`：左红条 + 红字）。加载失败与安装失败共用。
pub(super) fn error_banner(err: &str) -> AnyElement {
    gpui::div()
        .mt(gpui::px(sp::BODY_GAP))
        .flex()
        .items_center()
        .gap(gpui::px(9.))
        .py(gpui::px(8.))
        .pl(gpui::px(11.))
        .border_l_2()
        .border_color(gpui::rgb(d::ERROR))
        .bg(gpui::rgba(crate::appearance::theme::rgba_a(0xe8704f, 0.08)))
        .font_family(d::MONO)
        .text_size(gpui::px(px18::META_FS))
        .text_color(gpui::rgb(d::ERROR))
        .child(SharedString::from(err.to_string()))
        .into_any_element()
}

/// ③ 卡行：左右两道内距 + 行间距；卡本身等高（`Metrics::card_h`）。
pub(super) fn row_shell(m: &Metrics) -> gpui::Div {
    crate::market::shell::row_shell(m, false)
}

/// 行 → 外壳（两侧描边 + 居中）。
pub(super) fn row_slice(row: gpui::Div, m: &Metrics) -> AnyElement {
    centered(slice_shell(m, false, false).child(row), m).into_any_element()
}

/// ④ index 卡下段：页码条（末尾带上外壳 4rem 底留白）。
pub(super) fn pager_block(pager: AnyElement, m: &Metrics) -> AnyElement {
    crate::market::shell::pager_block(m, pager, false, sp::SHELL_PAD_BOTTOM, d::panel(), d::line())
}

/// 空态 / 加载态行（纯文本 + 加载转圈，040-1 同款）。
pub(super) fn empty_line(text: &'static str, loading: bool) -> AnyElement {
    let mut line = gpui::div()
        .flex()
        .items_center()
        .gap(gpui::px(9.))
        .py(gpui::px(24.))
        .font_family(d::SERIF)
        .text_size(gpui::px(px18::BODY_FS))
        .text_color(d::muted());
    if loading {
        line = line.child(crate::ui::spinner(14., d::ACCENT));
    }
    line.child(SharedString::from(text)).into_any_element()
}
