//! 未提交变更页渲染（039）：工具条 + 可变行高 list 快照（2026-12-29：
//! 文件头复用搜索页 card_header 卡 2 行、diff 行 1 行，等高 vlist 装不下，
//! 换 `gpui::list`——虚拟化语义不变）。
//!
//! 视觉口径：红绿底白字一期（用户定案，语法高亮二期）；行不折行（Zed
//! diff 默认不折行同款，长行横向截断）；行号 gutter **单列**（Zed 同款：
//! 新文件行号、删除行无号、新增行绿号），宽度按 Zed `Editor::
//! gutter_dimensions` 同款口径以 ch 推进；文件头复用 search/results.rs 的
//! `card_header`（2026-12-29 用户定案：禁止另画一套）。

use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString, WeakEntity, Window, div, px, rgb};
use std::rc::Rc;

use super::{DiffRow, DiffRowKind, URow, diff_line_h};
use crate::Chat;
use crate::appearance::theme::{Theme, rgba_a, theme as T};
use crate::i18n::tr;
use crate::session::diff::CellKind;
use crate::ui::kit::Btn;
use crate::ui::tokens::{checkbox, radius, space};

use crate::ui::{BtnSize, BtnVariant, button_base};

/// 行号列几何——照 Zed `Editor::gutter_dimensions` 口径（与 search/results.rs
/// 同一公式）：号码区 = ch_advance × max(位数,4)，左右 padding 各 1ch。
/// **单列**（2026-12-29 对齐 Zed：新文件行号；删除行无号；新增行绿号）。
#[derive(Clone, Copy)]
struct Gutter {
    num_w: f32,
    left: f32,
    right: f32,
}

impl Gutter {
    fn total(&self) -> f32 {
        self.num_w + self.left + self.right
    }
}

/// `min_line_number_digits`（Zed 默认 4）
const MIN_LINE_NUMBER_DIGITS: usize = 4;

fn gutter_for(files: &[super::UDiffFile], cx: &gpui::App) -> Gutter {
    let mut widest = 1u64;
    for f in files {
        for r in &f.rows {
            if let URow::Line(l) = r {
                widest = widest.max(l.new_no.unwrap_or(0));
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
    let ch_adv = f32::from(
        cx.text_system()
            .ch_advance(font_id, size)
            .unwrap_or(px(font.size * 0.6)),
    );
    let ch_w = f32::from(
        cx.text_system()
            .ch_width(font_id, size)
            .unwrap_or(px(ch_adv)),
    );
    Gutter {
        num_w: (ch_adv * digits as f32).round(),
        left: ch_w.round(),
        right: ch_w.round(),
    }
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
    let all_checked = staged_count == chat.ws.diff_files.len() && !chat.ws.diff_files.is_empty();
    let commit_open = chat.ws.diff_commit_open;
    let all_folded = !chat.ws.diff_files.is_empty()
        && chat
            .ws
            .diff_files
            .iter()
            .all(|f| chat.ws.diff_collapsed.contains(&f.path));

    // 行数据快照：vlist 闭包只摸 Arc（重建即整体换入，无逐行查 ws）
    let rows = chat.ws.diff_rows.clone();
    let files = chat.ws.diff_files.clone();
    let collapsed = chat.ws.diff_collapsed.clone();
    let empty_key: &'static str = if chat.ws.diff_loading {
        "git_diff.loading"
    } else {
        "git_diff.empty"
    };
    let is_empty = rows.is_empty();

    let weak_fold = weak.clone();
    let weak_stage_all = weak.clone();
    let weak_rows = weak.clone();

    div()
        .id("git-diff-page")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(rgb(t.bg))
        .text_color(rgb(t.text))
        // ---- 工具条（2026-12-29 定案：高 40px；折叠全部 | 变更数 | 全部暂存 | 提交&推送）----
        .child(
            div()
                .flex_shrink_0()
                .h(px(40.))
                .flex()
                .items_center()
                // 右侧三组件（统计/全部勾选/提交&推送）间距 20px（用户定稿；
                // 折叠钮与右组之间是 flex_1 弹簧，gap 对它们无视觉影响）
                .gap(px(20.))
                .px(px(space::SP4))
                .border_b_1()
                .border_color(rgb(t.border))
                // 折叠全部/展开全部（全部已折叠时翻转）
                .child(crate::ui::kit::config_button(
                    "gd-collapse-all",
                    &weak_fold,
                    &tr(if all_folded {
                        "git_diff.expand_all"
                    } else {
                        "git_diff.collapse_all"
                    }),
                    Btn::Secondary,
                    true,
                    chat.ws.diff_files.is_empty(),
                    |c, cx| c.diff_collapse_all(cx),
                ))
                .child(div().flex_1())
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
                // 全部勾选/全部取消（2 态翻转；文案用「勾选」不用「暂存」
                // ——用户 2026-12-29 定案；底层仍是真实 git 暂存区）
                .child(crate::ui::kit::config_button(
                    "gd-stage-all",
                    &weak_stage_all,
                    &tr(if all_checked {
                        "git_diff.uncheck_all"
                    } else {
                        "git_diff.check_all"
                    }),
                    Btn::Secondary,
                    true,
                    chat.ws.diff_files.is_empty(),
                    move |c, cx| c.diff_stage_all(!all_checked, cx),
                ))
                // 提交&推送：定宽 80px + 暂存计数 (n)（b93213e2 曾误删
                // count，2026-12-29 用户指出补回；config_button 不可定宽，
                // 走 git_panel.rs 旧钮同款 button_base 自拼，字号 10 防折行）
                .child({
                    let commit_label = if staged_count > 0 {
                        format!("{}({staged_count})", tr("git.commit"))
                    } else {
                        tr("git.commit").to_string()
                    };
                    let weak_commit = weak.clone();
                    button_base("gd-commit", BtnSize::Md, BtnVariant::Primary)
                        // 最小宽 80px，带 (n) 时按需拓宽（用户定稿）；字号 10 防折行
                        .min_w(px(80.))
                        .px(px(space::SP3))
                        .text_size(crate::appearance::ui_size(10.))
                        .when(staged_count == 0, |s| s.opacity(0.5))
                        .on_mouse_down(gpui::MouseButton::Left, {
                            let disabled = staged_count == 0;
                            move |_: &gpui::MouseDownEvent, _w, cx| {
                                if disabled {
                                    return;
                                }
                                let _ = weak_commit.update(cx, |c, cx| c.diff_open_commit_row(cx));
                            }
                        })
                        .child(SharedString::from(commit_label))
                }),
        )
        // ---- Commit 录入行（Zed CommitModal 同位简版；展开时出现）----
        .children(commit_open.then(|| commit_row(chat, window, cx, t)))
        // ---- 行列表（可变行高 gpui::list；空态占位同 vlist 口径）----
        .child(if is_empty {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(t.text_faint))
                .child(SharedString::from(tr(empty_key)))
                .into_any_element()
        } else {
            div()
                .id("git-diff-scroll-wrap")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                // gpui div 默认 block：不显式 flex 列，内层 list 的 flex_1
                // 失效、列表不撑高 → 整页不可见（file_tree 同坑）
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    gpui::list(chat.ws.diff_list_state.clone(), move |ix, _window, _cx| {
                        render_row(ix, &rows, &files, &collapsed, gutter, weak_rows.clone())
                    })
                    .flex_1()
                    .min_h_0(),
                )
                .into_any_element()
        })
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
    // 暂存计数 (n)：与 topbar 提交&推送钮同款（用户 2026-12-29 定稿）
    let staged_count = chat.ws.diff_files.iter().filter(|f| f.staged).count();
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
                .child(SharedString::from(if staged_count > 0 {
                    format!("{}({staged_count})", tr("git.commit"))
                } else {
                    tr("git.commit").to_string()
                })),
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

/// 文件头：**复用搜索结果页 `card_header`**（用户令：禁止另画一套）。
/// 内条与收展钮点击 = 折叠切换；左槽暂存 checkbox；右槽统计 + 二进制
/// 标 + 打开文件（Zed 文件头同位）。
fn header_row(f: &super::UDiffFile, is_collapsed: bool, weak: WeakEntity<Chat>) -> AnyElement {
    use crate::search::results::{HeaderCallbacks, card_header};
    let t = T();
    let path = f.path.clone();
    let name_start = path.rfind('/').map(|i| i + 1).unwrap_or(0);
    let name: SharedString = path[name_start..].to_string().into();
    let dir: SharedString = path[..name_start].trim_end_matches('/').to_string().into();

    // 折叠切换（内条 open 与收展钮 toggle 同行为）
    let weak_a = weak.clone();
    let path_a = path.clone();
    let weak_b = weak.clone();
    let path_b = path.clone();

    // 左槽：暂存 checkbox（真实暂存区；点击不触发折叠）
    let path_stage = path.clone();
    let weak_stage = weak.clone();
    let staged = f.staged;
    let left = Some(
        div()
            .id(SharedString::from(format!("gd-hs-{path}")))
            .flex_shrink_0()
            .w(px(checkbox::SIZE_XL))
            .cursor_pointer()
            .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                let _ = weak_stage.update(cx, |c, cx| c.diff_stage_file(&path_stage, !staged, cx));
            })
            .child(crate::ui::kit::checkbox_xl(staged))
            .into_any_element(),
    );

    // 右槽：+a −b 统计 + 二进制标 + 打开文件（删除文件无可开，隐藏）
    let weak_open = weak.clone();
    let path_open = path.clone();
    let right = Some(
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::SP2))
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(crate::appearance::file_font().family.clone())
                    .text_size(crate::appearance::ui_size(10.5))
                    .flex()
                    .items_center()
                    .gap(px(space::SP1))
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
            .when(f.binary, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(crate::appearance::ui_size(10.))
                        .text_color(rgb(t.text_faint))
                        .child(SharedString::from(tr("git_diff.binary"))),
                )
            })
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
                        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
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
            .into_any_element(),
    );

    card_header(
        format!("gd-{path}"),
        name,
        dir,
        left,
        right,
        is_collapsed,
        HeaderCallbacks {
            open: Rc::new(move |cx| {
                let _ = weak_a.update(cx, |c, cx| c.diff_toggle_collapse(&path_a, cx));
            }),
            toggle: Rc::new(move |cx| {
                let _ = weak_b.update(cx, |c, cx| c.diff_toggle_collapse(&path_b, cx));
            }),
        },
        t,
    )
}

/// @@ 带：淡蓝底 + 等宽小字（Zed hunk 头同位；保留原文，含行号信息）。
fn hunk_band(text: &str, gutter: Gutter) -> AnyElement {
    let t = T();
    div()
        .h(px(diff_line_h()))
        .w_full()
        .flex()
        .items_center()
        .overflow_hidden()
        .bg(gpui::rgba(rgba_a(0x60a5fa, 0.08)))
        .child(div().w(px(gutter.total())).flex_shrink_0())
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
    // 单列 = 新文件行号（Zed 同款：删除行无号；新增行号绿色）
    let num_txt = l.new_no.map(|n| n.to_string()).unwrap_or_default();
    let num_color = match l.kind {
        CellKind::Added => 0x4ade80,
        _ => t.text_faint,
    };
    div()
        .h(px(diff_line_h()))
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
        // 单列行号 gutter（右对齐号码区；左 1ch 起，右 1ch 隔正文）
        .child(
            div()
                .w(px(gutter.total()))
                .flex_shrink_0()
                .flex()
                .items_center()
                .pl(px(gutter.left))
                .pr(px(gutter.right))
                .font_family(font.family.clone())
                .text_size(px(font.size))
                .text_color(rgb(num_color))
                .child(
                    div()
                        .w(px(gutter.num_w))
                        .whitespace_nowrap()
                        .text_align(gpui::TextAlign::Right)
                        .child(SharedString::from(num_txt)),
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
