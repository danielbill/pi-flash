//! PF 插件市场——市场卡本体（090-4）：**PF v1 定稿内部设计，不得擅自发挥**
//! 72×72 预览槽 · 名称 16 semibold · 描述 · meta 行（发布人 · 发布时间 ····
//! [安装]）。安装/更新动作挂卡内按钮（pf_install / pf_update）。

use gpui::prelude::*;
use gpui::{AnyElement, FontWeight, IntoElement, MouseButton, SharedString, px, rgb};

use pi_link::pf_plugins::{IndexEntry, LedgerEntry};

use super::{Chat, MONO, accent_alpha, installed_in, ledger_version_of, pf_updatable_entry};
use crate::appearance::theme::Theme;
use crate::i18n::tr;
use crate::market::pi_native_market::design::Metrics;

/// 描述截断字数（2026-11-29 用户定夺）：卡定高 150px、无 overflow 裁剪，
/// 长描述会画出卡外盖住 meta 行，超 50 字截断补 …。
const DESC_MAX_CHARS: usize = 50;

/// 两列布局下单卡宽下限（逻辑 px）：不足即整页转单列。取 400 = 兜底卡宽
/// （~380）之上、常规窗宽能容双排之下的整数档。
const CARD_MIN_W: f32 = 400.;

/// 是否单列：窄屏（<768，与 pi 页同口径）或两列已挤到单卡不足 [`CARD_MIN_W`]。
/// **卡宽（[`card`]）与行分块（`render::all_body` 的 `cols`）必须共用这个
/// 谓词**——两处口径不一致就会出现「行按两列排、卡宽按一列算」的错位（2026-12
/// 实测：末排卡宽与首排不一致的根因之一）。
pub(super) fn single_col(m: &Metrics) -> bool {
    m.narrow || m.card_w < CARD_MIN_W
}

/// 卡片作者行：**域与包名**，从 npm 全名派生（不写死发布人）。
/// `@scope/name` → `scope · name`；
/// 无 scope 的包名原样返回。
fn owner_line(name: &str) -> String {
    match name.strip_prefix('@').and_then(|rest| rest.split_once('/')) {
        Some((scope, slug)) if !scope.is_empty() && !slug.is_empty() => {
            format!("{scope} · {slug}")
        }
        _ => name.to_string(),
    }
}

/// 描述超长截断（超出 `max` 字补省略号；与 `pool::tab_title` 同形口径）。
fn elide_chars(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

pub(super) fn card(
    weak: &gpui::WeakEntity<Chat>,
    e: &IndexEntry,
    m: &Metrics,
    t: &'static Theme,
    busy: bool,
    icons: &[(String, SharedString)],
    ledger: &[LedgerEntry],
) -> AnyElement {
    let installed = installed_in(ledger, &e.name);
    // 090-10：已装且索引版本更高**且**新版 min_pf 满足（082 v2 定稿：提示
    // 算法加门，本版装不上的新版不出）→ 卡片出「更新」钮 + 版本号 ↑
    let updatable =
        installed && ledger_version_of(ledger, &e.name).is_some_and(|v| pf_updatable_entry(v, e));
    // 卡宽：定宽等值。双列 card_w = (W − gap)/2，真值唯一落在 Metrics::card_w
    // （design.rs），这里只取用——所有行逐卡同宽，不靠 grow 分余量（余量按行
    // 分，末排卡少会变宽）；shrink_0 防挤压。单列（窄屏 / 两列挤过 400 下限，
    // 同 [`single_col`]）直接吃满行。
    let width = if single_col(m) {
        gpui::div().w_full()
    } else {
        gpui::div().w(px(m.card_w)).flex_shrink_0()
    };

    // ── 预览槽：72×72 顶部对齐 · 底色跟卡片（t.bg，不抢眼）· 无边框 ──
    // icon 用 hint 档（text_faint）= 非行动信息，不抢标题/安装钮的注意力。
    // 装了就用**插件自己的图标**（与状态栏 tab 同一资产，`plugins/<id>/assets/…`），
    // 未装/无 status_bar 的包回通用 package。
    // 取图链：status_bar 图标 → 市场清单声明的包图标（pf-market/1 `icon`，
    // 无 status_bar 的 v3 插件从这里给卡片图；仅已安装时解析——
    // 资产随包落盘才存在）→ 通用 package。
    let plugin_icon = pi_link::pf_plugins::dir_aliases(&e.name)
        .into_iter()
        .find_map(|alias| {
            icons
                .iter()
                .find(|(pkg, _)| *pkg == alias)
                .map(|(_, icon)| icon.clone())
        })
        .or_else(|| {
            let icon = e.icon.as_deref()?;
            if !installed {
                return None;
            }
            let alias = pi_link::pf_plugins::dir_aliases(&e.name)
                .into_iter()
                .next()?;
            Some(crate::pf_plugin::contrib_icon_path(&alias, icon))
        });
    // 插件自己的图标用**正常图标色**（text_muted）；还没装的包没有图标资产，
    // 回通用 package 时才降成 hint 档（text_faint），不抢标题/安装钮
    let icon_el: AnyElement = match plugin_icon {
        Some(path) => gpui::svg()
            .path(path)
            .text_color(rgb(t.text_muted))
            .size(px(30.))
            .into_any_element(),
        None => crate::ui::icon("package", 28., t.text_faint),
    };
    let preview = gpui::div()
        .size(px(72.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(t.bg))
        .rounded(px(8.))
        .child(icon_el);

    // ── 名称（16 semibold）+ 版本号（mono，跟在标题后）──
    let name = gpui::div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            gpui::div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(16.))
                .child(e.display.zh.clone()),
        )
        .children((!e.version.is_empty()).then(|| {
            let mut v = gpui::div()
                .flex()
                .items_center()
                .gap(px(2.))
                .font_family(MONO)
                .text_size(px(11.))
                .text_color(rgb(t.text_faint))
                .child(SharedString::from(format!("v{}", e.version)));
            if updatable {
                // ↑ 可更新标记（对齐 settings-扩展页范式），行内跟在版本号后
                v = v.child(crate::ui::icon("arrow-up", 11., t.accent));
            }
            v
        }));

    // ── 描述（无则不渲染；超 DESC_MAX_CHARS 截断防画出卡外）──
    let desc = e.desc.as_ref().map(|d| {
        gpui::div()
            .text_color(rgb(t.text_dim))
            .child(elide_chars(&d.zh, DESC_MAX_CHARS))
    });

    // ── meta 行：发布人 · 发布时间 ···· [安装]（同行，贴底）──
    let meta = gpui::div()
        .flex()
        .items_center()
        .gap(px(8.))
        .mt_auto()
        .child(
            gpui::div()
                .text_size(px(11.))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(owner_line(&e.name))),
        )
        .child(
            gpui::div()
                .text_size(px(11.))
                .text_color(rgb(t.text_faint))
                .child(e.published_at.clone()),
        )
        .child(gpui::div().flex_1())
        .child(install_btn(weak, e, installed, updatable, busy, t));

    let body = gpui::div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(name)
        .children(desc)
        .child(meta);

    // ── 卡片：150px 高（定稿）· padding 10 · items_start ──
    // 背景 = 内容区底色 `t.bg`（与最外层同色，2026-10-23 用户定夺），
    // 靠 1px 描边成型；段盒底是 bg_panel，因此卡片会显得“浮”在上面。
    width
        .h(px(150.))
        .p(px(10.))
        .flex()
        .items_start()
        .gap(px(12.))
        .bg(rgb(t.bg))
        .border_1()
        .border_color(rgb(t.border))
        .rounded(px(8.))
        // hover：**不上底色**（bg_hover 会上出一块脏色，用户 2026-10-23 否决），
        // 只给描边加 accent，且加粗到 2px（1px 在浅色主题下几乎看不出来）
        .hover(|s| s.border_2().border_color(accent_alpha(t, 0.42)))
        .child(preview)
        .child(body)
        .into_any_element()
}

/// 安装钮（v1 定稿）：边框盒内 `[`+安装+`]`；busy = spinner；
/// 已装 = ✓ 绿（accent，不可点）；已装且索引有更高版 = `[`+更新+`]`
/// （090-10，点击走 `pf_update` 覆盖安装链路）。
fn install_btn(
    weak: &gpui::WeakEntity<Chat>,
    e: &IndexEntry,
    installed: bool,
    updatable: bool,
    busy: bool,
    t: &'static Theme,
) -> AnyElement {
    // 已装且无更新：✓ 绿（accent，不可点）
    if installed && !updatable {
        return gpui::div()
            .h(px(33.3))
            .px(px(9.36))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .text_color(rgb(t.accent))
            .child(crate::ui::icon(
                "check",
                crate::ui::tokens::icon::CHECK_CARD,
                t.accent,
            ))
            .into_any_element();
    }

    let label: AnyElement = if busy {
        crate::ui::spinner(11., t.accent)
    } else {
        let name = e.name.clone();
        let weak_c = weak.clone();
        // 更新链路：同款按钮壳，点击走 pf_update（停→覆盖→重载）
        let text = if updatable {
            tr("market.btn.update")
        } else {
            tr("market.btn.install")
        };
        gpui::div()
            .id(SharedString::from(format!("pf-market-install-{}", e.name)))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                let name = name.clone();
                let _ = weak_c.update(cx, |c, cx| {
                    if updatable {
                        c.pf_update(name, cx);
                    } else {
                        c.pf_install(name, false, cx);
                    }
                });
            })
            .child(bracket("[", t))
            .child(text)
            .child(bracket("]", t))
            .into_any_element()
    };

    let mut box_el = gpui::div()
        .id(SharedString::from(format!(
            "pf-market-install-box-{}",
            e.name
        )))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(33.3))
        .min_w(px(72.))
        .px(px(9.36))
        .border_1()
        .border_color(rgb(t.border))
        .text_size(px(11.))
        .font_family(MONO)
        .text_color(rgb(t.text_dim));
    // v1 定稿：busy = 描边 accent 52%；否则 hover 描边 accent 52% + 文字回全亮
    if busy {
        box_el = box_el.border_color(accent_alpha(t, 0.52));
    } else {
        box_el = box_el.cursor_pointer().hover(|s| {
            s.border_color(accent_alpha(t, 0.52))
                .text_color(rgb(t.text))
        });
    }
    box_el.child(label).into_any_element()
}

/// 括号子元素（px4.6 + accent 色）。
fn bracket(ch: &'static str, t: &'static Theme) -> AnyElement {
    gpui::div()
        .px(px(4.6))
        .text_color(rgb(t.accent))
        .child(SharedString::from(ch))
        .into_any_element()
}

#[cfg(test)]
mod elide_chars_tests {
    use super::*;

    #[test]
    fn short_text_passes_through() {
        assert_eq!(elide_chars("快捷面板", 50), "快捷面板");
        assert_eq!(elide_chars("", 50), "");
    }

    #[test]
    fn exact_boundary_not_truncated() {
        let s = "字".repeat(50);
        assert_eq!(elide_chars(&s, 50), s);
    }

    #[test]
    fn over_limit_truncated_with_ellipsis() {
        let s = "字".repeat(51);
        let out = elide_chars(&s, 50);
        assert_eq!(out.chars().count(), 51); // 50 字 + …
        assert!(out.ends_with('…'));
    }

    #[test]
    fn mixed_cjk_ascii_counted_by_chars() {
        // 中英混排按 Unicode scalar 计数（与 fork.rs / response.rs take(50) 同口径）
        let s = format!("{}abc", "使".repeat(48)); // 48 + 3 = 51 chars
        let out = elide_chars(&s, 50);
        assert_eq!(out.chars().count(), 51);
        assert!(out.ends_with("ab…"));
    }
}
