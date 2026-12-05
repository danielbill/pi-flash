//! 未提交变更页渲染（039）：工具条 + vlist 等高行快照。
//!
//! 视觉口径：红绿底白字一期（用户定案，语法高亮二期）；行不折行（Zed
//! diff 默认不折行同款，长行横向截断）；行号 gutter 双列（旧/新），宽度
//! 按 Zed `Editor::gutter_dimensions` 同款口径以 ch 推进。

use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString, StyledText, WeakEntity, Window, div, px, rgb};

use super::{DIFF_ROW_H, DiffRow, DiffRowKind, LIST_ID, URow};
use crate::Chat;
use crate::appearance::theme::{Theme, rgba_a, theme as T};
use crate::i18n::tr;
use crate::session::diff::CellKind;
use crate::ui::kit::Btn;
use crate::ui::tokens::{checkbox, radius, space};
use crate::ui::vlist::{VListHeight, vlist};
use crate::ui::{BtnSize, BtnVariant, button_base};

/// 行号列宽（两侧同宽 = 对称推进，Zed 双 gutter 同形）
const MIN_LINE_NUMBER_DIGITS: usize = 4;

/// 行号列几何：号码区宽 + 两侧 padding（search/results Gutter 同构简化）
#[derive(Clone, Copy)]
struct Gutter {
    num_w: f32,
    total: f32,
}

fn gutter_for(files: &[super::UDiffFile], cx: &gpui::App) -> Gutter {
    let mut widest = 1u64;
    for f in files {
        for r in &f.rows {
            if let URow::Line(l) = r {
                widest = widest.max(l.old_no.unwrap_or(0)).max(l.new_no.unwrap_or(0));
            }
        }
    }
    let digits = {
        let mut n = widest;
        let mut d = 1;
        while n >= 10 {
            n /= 10;
            d += 1;
        }
        d.max(MIN_LINE_NUMBER_DIGITS)
    };
    let font = crate::appearance::file_font();
    let font_id = cx
        .text_system()
        .resolve_font(&gpui::font(font.family.clone()));
    let size = px(font.size);
    let ch_w = f32::from(
        cx.text_system()
            .ch_width(font_id, size)
            .unwrap_or(px(font.size * 0.6)),
    );
    let num_w = (ch_w * digits as f32).round();
    // 左半 ch 缓冲 + 两列号码 + 右 1ch 到正文
    let total = (ch_w * 0.5).round() + num_w * 2. + ch_w;
    Gutter { num_w, total }
}

/// 页面入口（content.rs ContentView::GitDiff 臂）。
pub(crate) fn page(
    chat: &mut Chat,
    weak: &WeakEntity<Chat>,
    window: &mut Window,
    cx: &mut Context<Chat>,
) -> AnyElement {
    let t = T();
    let gutter = gutter_for(&chat.ws.diff_files, cx);
    let (add, del) = chat.ws.diff_add_del;
    let staged_count = chat.ws.diff_files.iter().filter(|f| f.staged).count();
    let any_change = add + del > 0 || chat.ws.diff_files.iter().any(|f| f.binary);
    let commit_open = chat.ws.diff_commit_open;

    // 行数据快照：vlist 闭包只摸 Arc（重建即整体换入，无逐行查 ws）
    let rows = chat.ws.diff_rows.clone();
    let files = chat.ws.diff_files.clone();
    let collapsed = chat.ws.diff_collapsed.clone();
    let empty_key: &'static str = if chat.ws.diff_loading {
        "git_diff.loading"
    } else {
        "git_diff.empty"
    };

    let weak_nav = weak.clone();
    let weak_stage_all = weak.clone();
    let weak_unstage_all = weak.clone();
    let weak_rows = weak.clone();

    div()
        .id("git-diff-page")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(rgb(t.bg))
        .text_color(rgb(t.text))
        // ---- 工具条（Zed ProjectDiffToolbar 同位）----
        .child(
            div()
                .flex_shrink_0()
                .h(px(36.))
                .flex()
                .items_center()
                .gap(px(space::SP3))
                .px(px(space::SP4))
                .border_b_1()
                .border_color(rgb(t.border))
                // DiffStat 总计（Zed +40 −16 同形）
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(crate::appearance::file_font().family.clone())
                        .text_size(crate::appearance::ui_size(11.))
                        .flex()
                        .items_center()
                        .gap(px(space::SP2))
                        .child(
                            div()
                                .text_color(rgb(0x4ade80))
                                .child(SharedString::from(format!("+{add}"))),
                        )
                        .child(
                            div()
                                .text_color(rgb(0xf87171))
                                .child(SharedString::from(format!("\u{2212}{del}"))),
                        ),
                )
                // hunk 导航 ↑↓
                .child(crate::ui::kit::icon_toggle(
                    "gd-nav-prev",
                    "arrow-up",
                    false,
                    &weak_nav,
                    "git_diff.prev_hunk",
                    false,
                    |c, cx| c.diff_nav_hunk(-1, cx),
                ))
                .child(crate::ui::kit::icon_toggle(
                    "gd-nav-next",
                    "arrow-down",
                    false,
                    &weak_nav,
                    "git_diff.next_hunk",
                    false,
                    |c, cx| c.diff_nav_hunk(1, cx),
                ))
                .child(div().flex_1())
                // Stage All / Unstage All / Commit（真实暂存区语义）
                .child(crate::ui::kit::config_button(
                    "gd-stage-all",
                    &weak_stage_all,
                    &tr("git_diff.stage_all"),
                    Btn::Secondary,
                    true,
                    !any_change,
                    |c, cx| c.diff_stage_all(true, cx),
                ))
                .child(crate::ui::kit::config_button(
                    "gd-unstage-all",
                    &weak_unstage_all,
                    &tr("git_diff.unstage_all"),
                    Btn::Secondary,
                    true,
                    staged_count == 0,
                    |c, cx| c.diff_stage_all(false, cx),
                ))
                .child(crate::ui::kit::config_button(
                    "gd-commit",
                    weak,
                    &tr("git_diff.commit"),
                    Btn::Primary,
                    true,
                    staged_count == 0,
                    |c, cx| c.diff_open_commit_row(cx),
                )),
        )
        // ---- Commit 录入行（Zed CommitModal 同位简版；展开时出现）----
        .children(commit_open.then(|| commit_row(chat, window, cx, t)))
        // ---- 行列表（vlist 等高快照）----
        .child(
            div()
                .id("git-diff-scroll-wrap")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                // gpui div 默认 block：不显式 flex 列，内层 vlist 的 flex_1
                // 失效、absolute 列表不撑高 → 整页不可见（file_tree 同坑）
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(vlist(
                    LIST_ID,
                    rows.len(),
                    DIFF_ROW_H,
                    VListHeight::Fill,
                    false,
                    true,
                    empty_key,
                    None,
                    move |ix, _window, _cx| {
                        render_row(ix, &rows, &files, &collapsed, gutter, weak_rows.clone())
                    },
                )),
        )
        .into_any_element()
}

/// Commit 录入行：输入框 + 提交钮（Enter = on_submit 已在 boot 装配）。
fn commit_row(
    chat: &mut Chat,
    window: &mut Window,
    cx: &mut Context<Chat>,
    t: &'static Theme,
) -> AnyElement {
    let focused = chat
        .ws
        .diff_commit_input
        .read(cx)
        .has_inner()
        .then(|| chat.ws.diff_commit_input.read(cx).focus_handle_in(cx))
        .is_some_and(|h| h.is_focused(window));
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::SP3))
        .px(px(space::SP4))
        .py(px(space::SP2))
        .border_b_1()
        .border_color(rgb(t.border))
        .bg(rgb(t.bg_panel))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .border_1()
                .rounded(px(radius::CTRL))
                .border_color(rgb(if focused { t.accent } else { t.border }))
                .px(px(space::SP3))
                .py(px(space::SP1))
                .child(chat.ws.diff_commit_input.clone()),
        )
        .child(
            button_base("gd-commit-btn", BtnSize::Md, BtnVariant::Primary)
                .text_size(crate::appearance::ui_size(10.))
                .flex()
                .items_center()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _w, cx| {
                        // 按钮路径不在输入框 update 栈内，read 安全（git
                        // 面板提交钮同款；Enter 路径由 boot 的 on_submit
                        // 走参数传值，禁 read——gpui.md:183 双租约）
                        let msg = this.ws.diff_commit_input.read(cx).value().to_string();
                        this.diff_commit_staged(&msg, cx);
                    }),
                )
                .child(SharedString::from(tr("git_diff.commit"))),
        )
        .into_any_element()
}

/// 渲染一行（文件头 / @@ 带 / diff 行）。数据全部来自 Arc 快照，写操作
/// 经 weak 回 Chat。
fn render_row(
    ix: usize,
    rows: &[DiffRow],
    files: &[super::UDiffFile],
    collapsed: &std::collections::HashSet<String>,
    gutter: Gutter,
    weak: WeakEntity<Chat>,
) -> AnyElement {
    let Some(row) = rows.get(ix) else {
        return div().into_any_element();
    };
    let Some(f) = files.get(row.file) else {
        return div().into_any_element();
    };
    match &row.kind {
        DiffRowKind::Header => header_row(f, collapsed.contains(&f.path), weak),
        DiffRowKind::Row(ri) => match f.rows.get(*ri) {
            Some(URow::Hunk(text)) => hunk_band(text, gutter),
            Some(URow::Line(l)) => line_row(l, gutter),
            None => div().into_any_element(),
        },
    }
}

/// 文件头：chevron 折叠 + 路径（目录段淡色）+ 统计 + 暂存 checkbox + Open File。
fn header_row(f: &super::UDiffFile, is_collapsed: bool, weak: WeakEntity<Chat>) -> AnyElement {
    let t = T();
    let path = f.path.clone();
    let path_toggle = path.clone();
    let path_stage = path.clone();
    let path_open = path.clone();
    let weak_toggle = weak.clone();
    let weak_stage = weak.clone();
    let weak_open = weak.clone();
    let staged = f.staged;
    let name_start = path.rfind('/').map(|i| i + 1).unwrap_or(0);
    let mut text = StyledText::new(SharedString::from(path.clone()));
    if name_start > 0 {
        text = text.with_highlights([(
            0..name_start,
            gpui::HighlightStyle {
                color: Some(rgb(t.text_faint).into()),
                ..Default::default()
            },
        )]);
    }
    div()
        .id(SharedString::from(format!("gd-h-{path}")))
        .h(px(DIFF_ROW_H))
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::SP2))
        .px(px(space::SP3))
        .bg(rgb(t.bg_panel))
        .border_b_1()
        .border_color(rgb(t.border))
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            let _ = weak_toggle.update(cx, |c, cx| c.diff_toggle_collapse(&path_toggle, cx));
        })
        // chevron（下=展开，右=折叠；Zed 同形）
        .child(div().flex_shrink_0().child(crate::ui::icon(
            if is_collapsed {
                "chevron-right"
            } else {
                "chevron-down"
            },
            12.,
            t.text_faint,
        )))
        // 路径（目录段淡色；溢出省略）
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_family(crate::appearance::file_font().family.clone())
                .text_size(crate::appearance::ui_size(11.5))
                .child(text),
        )
        // 二进制占位说明
        .when(f.binary, |d| {
            d.child(
                div()
                    .flex_shrink_0()
                    .text_size(crate::appearance::ui_size(10.))
                    .text_color(rgb(t.text_faint))
                    .child(SharedString::from(tr("git_diff.binary"))),
            )
        })
        // 统计 +a −d
        .child(
            div()
                .flex_shrink_0()
                .font_family(crate::appearance::file_font().family.clone())
                .text_size(crate::appearance::ui_size(10.5))
                .flex()
                .items_center()
                .gap(px(space::SP2))
                .child(
                    div()
                        .text_color(rgb(0x4ade80))
                        .child(SharedString::from(format!("+{}", f.add))),
                )
                .child(
                    div()
                        .text_color(rgb(0xf87171))
                        .child(SharedString::from(format!("\u{2212}{}", f.del))),
                ),
        )
        // 暂存 checkbox（真实暂存区；点击不触发折叠）
        .child(
            div()
                .id(SharedString::from(format!("gd-hs-{path}")))
                .flex_shrink_0()
                .w(px(checkbox::SIZE_XL))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let _ =
                        weak_stage.update(cx, |c, cx| c.diff_stage_file(&path_stage, !staged, cx));
                })
                .child(crate::ui::kit::checkbox_xl(staged)),
        )
        // Open File（删除文件无文件可开，隐藏）
        .when(!f.deleted, |d| {
            d.child(
                div()
                    .id(SharedString::from(format!("gd-open-{path}")))
                    .flex_shrink_0()
                    .px(px(space::SP2))
                    .py(px(space::SP1))
                    .rounded(px(radius::INLINE))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(t.bg_hover)))
                    .text_size(crate::appearance::ui_size(10.))
                    .text_color(rgb(t.text_dim))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = weak_open.update(cx, |c, cx| {
                            let Some(root) = c.ws.tree_root.clone() else {
                                return;
                            };
                            let p = root.join(&path_open);
                            c.open_file_tab(p, cx);
                        });
                    })
                    .child(SharedString::from(tr("git_diff.open_file"))),
            )
        })
        .into_any_element()
}

/// @@ 带：淡蓝底 + 等宽小字（Zed hunk 头同位；保留原文，含行号信息）。
fn hunk_band(text: &str, gutter: Gutter) -> AnyElement {
    let t = T();
    div()
        .h(px(DIFF_ROW_H))
        .w_full()
        .flex()
        .items_center()
        .overflow_hidden()
        .bg(gpui::rgba(rgba_a(0x60a5fa, 0.08)))
        .child(div().w(px(gutter.total)).flex_shrink_0())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(crate::appearance::file_font().family.clone())
                .text_size(crate::appearance::ui_size(10.5))
                .text_color(rgb(t.text_faint))
                .child(SharedString::from(text.to_string())),
        )
        .into_any_element()
}

/// diff 行：双行号 gutter + 红绿底正文（一期白字，无语法高亮）。
fn line_row(l: &super::ULine, gutter: Gutter) -> AnyElement {
    let t = T();
    let font = crate::appearance::file_font();
    let (bg, strip, text_color) = match l.kind {
        CellKind::Added => (
            gpui::rgba(rgba_a(0x22c55e, 0.12)),
            Some(rgba_a(0x22c55e, 0.55)),
            t.text,
        ),
        CellKind::Removed => (
            gpui::rgba(rgba_a(0xf87171, 0.13)),
            Some(rgba_a(0xf87171, 0.55)),
            t.text,
        ),
        _ => (gpui::rgba(0x00000000), None, t.text_dim),
    };
    let old_txt = l.old_no.map(|n| n.to_string()).unwrap_or_default();
    let new_txt = l.new_no.map(|n| n.to_string()).unwrap_or_default();
    div()
        .h(px(DIFF_ROW_H))
        .w_full()
        .flex()
        .items_center()
        .overflow_hidden()
        .when(strip.is_some(), |d| {
            d.border_l_2().border_color(gpui::rgba(strip.unwrap()))
        })
        .when(strip.is_none(), |d| {
            d.border_l_2().border_color(gpui::rgba(0x00000000))
        })
        .bg(bg)
        // 双行号 gutter（旧 | 新；各自右对齐，空侧留白）
        .child(
            div()
                .w(px(gutter.total))
                .flex_shrink_0()
                .flex()
                .items_center()
                .font_family(font.family.clone())
                .text_size(px(font.size))
                .text_color(rgb(t.text_faint))
                .child(
                    div()
                        .w(px(gutter.num_w))
                        .px(px(space::SP1))
                        .whitespace_nowrap()
                        .text_align(gpui::TextAlign::Right)
                        .child(SharedString::from(old_txt)),
                )
                .child(
                    div()
                        .w(px(gutter.num_w))
                        .whitespace_nowrap()
                        .text_align(gpui::TextAlign::Right)
                        .child(SharedString::from(new_txt)),
                ),
        )
        // 正文（不折行，溢出截断；上下文行淡色）
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(font.family.clone())
                .text_size(px(font.size))
                .text_color(rgb(text_color))
                .child(SharedString::from(l.text.clone())),
        )
        .into_any_element()
}
