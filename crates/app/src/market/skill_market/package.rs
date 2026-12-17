//! SkillHub 技能市场——单张技能卡（090-5，原型 v2 卡片结构）：
//! 左预览块 | 右信息列（名+版本 / 描述 / 元信息 / 徽标 / 链接 / 安装盒）。
//! 唯一动作 = 安装 → 转圈 → ✓ 已装（用户定夺：无卸载/更新/启停）。

use gpui::prelude::*;
use gpui::{AnyElement, IntoElement, MouseButton, SharedString, Styled};

use super::super::pi_native_market::design::{self as d, Metrics, px18, sp};
use super::{Chat, desc_of};
use crate::i18n::tr;
use pi_link::market::skillhub::{Entry, format_downloads, score_pct};

/// 来源徽标：(标签, 着色)。official=官方(sage 绿) / enterprise=企业(sunkissed
/// 黄) / 其余=社区（无底色描边款）。颜色取 pi.dev 徽标三色档。
fn source_chip(e: &Entry) -> (&'static str, Option<u32>) {
    match e.source.as_str() {
        "official" => ("market.skill.src_official", Some(0xa3a473)),
        "enterprise" => ("market.skill.src_ent", Some(0xe1b06e)),
        _ => ("market.skill.src_com", None),
    }
}

/// 单张技能卡。
pub(super) fn skill_card(
    e: &Entry,
    weak: &gpui::WeakEntity<Chat>,
    m: &Metrics,
    busy: bool,
    installed: bool,
    signed: Option<bool>,
) -> AnyElement {
    // 预览块：网格纹理 + 三条底纹（040-1 复刻）
    let frame = {
        let mut grid_bg = gpui::div().absolute().inset_0().overflow_hidden();
        let cols = (m.frame_w / 14.4).ceil() as usize;
        let rows = (m.frame_h / 14.4).ceil() as usize;
        for i in 0..cols {
            grid_bg = grid_bg.child(
                gpui::div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::px(i as f32 * 14.4))
                    .w(gpui::px(1.))
                    .bg(d::line()),
            );
        }
        for i in 0..rows {
            grid_bg = grid_bg.child(
                gpui::div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(gpui::px(i as f32 * 14.4))
                    .h(gpui::px(1.))
                    .bg(d::line()),
            );
        }
        gpui::div()
            .relative()
            .flex_shrink_0()
            .w(gpui::px(m.frame_w))
            .h(gpui::px(m.frame_h))
            .border_1()
            .border_color(d::line())
            .bg(d::panel_soft())
            .child(grid_bg)
            .child(
                gpui::div()
                    .absolute()
                    .inset_0()
                    .p(gpui::px(sp::FRAME_PAD))
                    .flex()
                    .flex_col()
                    .justify_end()
                    .gap(gpui::px(sp::FRAME_GAP))
                    .child(
                        gpui::div()
                            .h(gpui::px(1.))
                            .w(gpui::relative(0.74))
                            .bg(gpui::rgb(d::ACCENT)),
                    )
                    .child(
                        gpui::div()
                            .h(gpui::px(1.))
                            .w(gpui::relative(0.46))
                            .bg(gpui::rgba(crate::appearance::theme::rgba_a(0x9fa4ab, 0.7))),
                    )
                    .child(
                        gpui::div()
                            .h(gpui::px(1.))
                            .w(gpui::relative(0.61))
                            .bg(gpui::rgba(crate::appearance::theme::rgba_a(0x9fa4ab, 0.7))),
                    ),
            )
    };

    // 徽标行：[skill]（accent 描边款）+ 来源 + 验签
    fn chip(text: &str, tint: Option<u32>, accent: bool) -> AnyElement {
        let (border, bg, fg) = d::badge_colors(if accent { Some("skill") } else { None });
        let mut c = gpui::div()
            .flex()
            .items_center()
            .px(gpui::px(sp::BADGE_PAD_X))
            .py(gpui::px(sp::BADGE_PAD_Y))
            .border_1()
            .border_color(border)
            .text_size(gpui::px(px18::BADGE_FS))
            .line_height(gpui::px(sp::BADGE_LINE_H))
            .font_family(d::MONO)
            .text_color(fg)
            .child(SharedString::from(text.to_string()));
        if let Some(t) = tint.or(if accent { Some(d::ACCENT) } else { None }) {
            c = c
                .bg(gpui::rgba(crate::appearance::theme::rgba_a(t, 0.16)))
                .text_color(gpui::rgb(t));
        } else {
            c = c.when(!accent, |s| s.bg(bg));
        }
        c.into_any_element()
    }

    let (src_key, src_tint) = source_chip(e);
    let mut chips = gpui::div()
        .flex()
        .flex_wrap()
        .gap(gpui::px(6.3))
        .child(chip(tr("market.skill.chip_skill"), None, true));
    chips = chips.child(chip(tr(src_key), src_tint, false));
    if let Some(ok) = signed {
        chips = chips.child(if ok {
            chip(tr("market.skill.signed_ok"), Some(0x5db87a), false)
        } else {
            chip(tr("market.skill.signed_warn"), Some(0xe8993a), false)
        });
    }

    // 名 + 版本
    let name = name_link(e, weak);

    // 元信息行：发布者 · 下载 · 时间 · 评分
    let mut meta = gpui::div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(gpui::px(13.5))
        .font_family(d::MONO)
        .text_size(gpui::px(px18::META_FS))
        .line_height(gpui::px(px18::META_FS * 1.6))
        .text_color(d::muted());
    let author = if e.publisher_name.is_empty() {
        e.source.clone()
    } else {
        e.publisher_name.clone()
    };
    if !author.is_empty() {
        meta = meta.child(SharedString::from(author));
    }
    if e.downloads > 0 {
        meta = meta.child(SharedString::from(format_downloads(e.downloads)));
    }
    let ago = super::ago_label(e.updated_at);
    if !ago.is_empty() {
        meta = meta.child(SharedString::from(ago));
    }
    if e.score > 0. {
        meta = meta.child(SharedString::from(format!(
            "SCORE {:.1}",
            score_pct(e.score)
        )));
    }

    // 链接行：homepage（有才给，不挂死链）
    let mut links = gpui::div()
        .flex()
        .items_center()
        .gap(gpui::px(sp::LINK_ITEM_GAP));
    if !e.homepage.is_empty() {
        let w = weak.clone();
        let url = e.homepage.clone();
        links = links.child(
            gpui::div()
                .id(SharedString::from(format!("skill-link-{}", e.slug)))
                .flex()
                .items_center()
                .gap(gpui::px(sp::LINK_GAP))
                .cursor_pointer()
                .text_size(gpui::px(px18::META_FS))
                .line_height(gpui::px(px18::META_FS))
                .font_family(d::MONO)
                .text_color(d::muted())
                .hover(|mut s| {
                    let st = s.text.get_or_insert_with(Default::default);
                    st.color = Some(gpui::rgb(d::ACCENT).into());
                    st.underline = Some(gpui::UnderlineStyle {
                        thickness: gpui::px(1.),
                        color: Some(gpui::rgb(d::ACCENT).into()),
                        ..Default::default()
                    });
                    s
                })
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let url = url.clone();
                    let _ = w.update(cx, |_, _| crate::services::shell_open::open_url(&url));
                })
                .child(SharedString::from("skillhub.cn")),
        );
    }

    // 安装盒右端三态：已装 ✓ / 转圈 / [ 安装 ]
    let w = weak.clone();
    let slug = e.slug.clone();
    let install_btn: AnyElement = if installed {
        gpui::div()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(gpui::px(sp::COPY_H))
            .px(gpui::px(sp::COPY_PAD_X))
            .font_family(d::MONO)
            .text_size(gpui::px(24.))
            .line_height(gpui::px(24.))
            .text_color(gpui::rgb(0x5db87a))
            .child(SharedString::from("\u{2713}"))
            .into_any_element()
    } else {
        let mut btn = gpui::div()
            .id(SharedString::from(format!("skill-install-{}", e.slug)))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(gpui::px(sp::COPY_H))
            .min_w(gpui::px(72.))
            .px(gpui::px(sp::COPY_PAD_X))
            .border_1()
            .border_color(d::line())
            .text_size(gpui::px(sp::COPY_FS))
            .font_family(d::MONO)
            .text_color(gpui::rgba(crate::appearance::theme::rgba_a(0xd5d8db, 0.8)))
            .child(if busy {
                crate::ui::spinner(11., d::ACCENT).into_any_element()
            } else {
                gpui::div()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, {
                        let w = w.clone();
                        let slug = slug.clone();
                        move |_, _, cx| {
                            let slug = slug.clone();
                            let _ = w.update(cx, |c, cx| c.skill_install(slug, cx));
                        }
                    })
                    .child(bracket("["))
                    .child(SharedString::from(tr("market.btn.install").to_string()))
                    .child(bracket("]"))
                    .into_any_element()
            });
        if busy {
            btn = btn.border_color(d::accent_alpha(0.52));
        } else {
            btn = btn
                .cursor_pointer()
                .hover(|s| s.border_color(d::accent_alpha(0.52)).text_color(d::text()));
        }
        btn.into_any_element()
    };

    let info = gpui::div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(gpui::px(sp::PKG_GAP))
        .p(gpui::px(sp::PKG_PAD))
        .child(name)
        .child(
            gpui::div()
                .h(gpui::px(sp::DESC_LINE_H * 3.))
                .flex_shrink_0()
                .line_clamp(3)
                .font_family(d::SERIF)
                .text_size(gpui::px(px18::DESC_FS))
                .line_height(gpui::px(sp::DESC_LINE_H))
                .text_color(d::copy())
                .child(SharedString::from(desc_of(e))),
        )
        .child(meta)
        .child(chips)
        .child(links)
        // 弹性占位：安装盒贴卡片底
        .child(gpui::div().flex_1())
        .child(
            gpui::div()
                .flex()
                .items_center()
                .justify_between()
                .gap(gpui::px(sp::INSTALL_GAP))
                .pt(gpui::px(sp::INSTALL_PAD_Y))
                .pr(gpui::px(sp::INSTALL_PAD_R))
                .pb(gpui::px(sp::INSTALL_PAD_Y))
                .pl(gpui::px(sp::INSTALL_PAD_L))
                .border_1()
                .border_color(d::line_strong())
                .bg(d::panel())
                .child(
                    gpui::div()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .font_family(d::MONO)
                        .text_size(gpui::px(sp::CODE_FS))
                        .line_height(gpui::px(sp::CODE_LINE_H))
                        .child(
                            gpui::div()
                                .text_color(d::muted())
                                .child(SharedString::from("$")),
                        )
                        .child(
                            gpui::div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_color(d::text())
                                .child(SharedString::from(format!(" skillhub add {}", e.slug))),
                        ),
                )
                .child(install_btn),
        );

    let card = if m.narrow {
        gpui::div()
            .w_full()
            .flex()
            .flex_col()
            .h(gpui::px(m.card_h()))
            .border_1()
            .border_color(d::line_strong())
            .bg(d::panel())
            .child(
                gpui::div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(gpui::px(sp::NARROW_PREVIEW_H))
                    .p(gpui::px(sp::PREVIEW_PAD))
                    .border_b_1()
                    .border_color(d::line())
                    .bg(d::control_bg())
                    .child(frame),
            )
            .child(info)
    } else {
        gpui::div()
            .flex_1()
            .min_w_0()
            .h(gpui::px(m.card_h()))
            .flex()
            .border_1()
            .border_color(d::line_strong())
            .bg(d::panel())
            .child(
                gpui::div()
                    .flex_shrink_0()
                    .w(gpui::px(m.preview_col_w))
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(gpui::px(sp::PREVIEW_PAD))
                    .border_r_1()
                    .border_color(d::line())
                    .bg(d::control_bg())
                    .child(frame),
            )
            .child(info)
    };
    card.into_any_element()
}

/// 卡名：slug mono 700 + muted 版本号；点击开 Skillhub 详情页。
fn name_link(e: &Entry, weak: &gpui::WeakEntity<Chat>) -> AnyElement {
    let mut line = gpui::div()
        .flex()
        .items_baseline()
        .gap(gpui::px(7.))
        .min_w_0();
    let url = format!("https://skillhub.cn/skills/{}", e.slug);
    let w = weak.clone();
    let name_el = gpui::div()
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .cursor_pointer()
        .font_family(d::MONO)
        .font_weight(gpui::FontWeight::BOLD)
        .text_size(gpui::px(px18::NAME_FS))
        .line_height(gpui::px(px18::NAME_FS * 1.35))
        .text_color(d::text())
        .hover(|mut s| {
            let st = s.text.get_or_insert_with(Default::default);
            st.color = Some(gpui::rgb(d::ACCENT).into());
            st.underline = Some(gpui::UnderlineStyle {
                thickness: gpui::px(1.),
                color: Some(gpui::rgb(d::ACCENT).into()),
                ..Default::default()
            });
            s
        })
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            let url = url.clone();
            let _ = w.update(cx, |_, _| crate::services::shell_open::open_url(&url));
        })
        .child(SharedString::from(e.slug.clone()));
    line = line.child(name_el);
    if !e.version.is_empty() {
        line = line.child(
            gpui::div()
                .flex_shrink_0()
                .font_family(d::MONO)
                .text_size(gpui::px(px18::META_FS))
                .text_color(d::muted())
                .child(SharedString::from(format!("v{}", e.version))),
        );
    }
    line.into_any_element()
}

/// 按钮括号（accent `[` `]`）。
fn bracket(ch: &'static str) -> AnyElement {
    gpui::div()
        .px(gpui::px(4.6))
        .text_color(gpui::rgb(d::ACCENT))
        .child(SharedString::from(ch))
        .into_any_element()
}
