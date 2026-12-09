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
use crate::appearance::theme::{rgba_a, theme as T};
use crate::i18n::tr;
use crate::session::diff::CellKind;
use crate::ui::kit::Btn;
use crate::ui::tokens::{checkbox, radius, space};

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

fn gutter_from_widest(widest: u64, window: &gpui::Window) -> Gutter {
    let digits = {
        let mut n = widest;
        let mut d = 1;
        while n >= 10 {
            n /= 10;
            d += 1;
        }
        d
    };
    // 2026-12-30 用户令：行号列宽**对齐编辑器 numline**——gpui-component
    // CodeEditor layout_line_numbers（vendor input/element.rs）逐值复刻：
    // 位槽数 = max(位数+1, 5)（≤9999 行恒 5 位槽）；左 1ch 右 4ch；宽度
    // 全用 shape_line 量（同 API 同舍入），字体字号同 file_font 槽位（与
    // 编辑器同源），不再用 ch_advance/ch_width 近似
    let len = (digits + 1).max(MIN_LINE_NUMBER_DIGITS + 1);
    let font = crate::appearance::file_font();
    let gfont = gpui::font(font.family.clone());
    let size = px(font.size);
    let shape_w = |s: &str| -> f32 {
        f32::from(
            window
                .text_system()
                .shape_line(
                    s.to_string().into(),
                    size,
                    &[gpui::TextRun {
                        len: s.len(),
                        font: gfont.clone(),
                        color: gpui::black(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                )
                .width,
        )
    };
    let ch = shape_w("0");
    Gutter {
        num_w: shape_w(&"0".repeat(len)),
        left: ch,
        right: ch * 4.,
    }
}

/// 页面入口（content.rs ContentView::GitDiff 臂）。
pub(crate) fn page(
    chat: &mut Chat,
    weak: &WeakEntity<Chat>,
    window: &mut Window,
    _cx: &mut Context<Chat>,
) -> AnyElement {
    let t = T();
    // 行号宽只在 refresh_diff 落地时算一次（ws.diff_gutter_widest），
    // 渲染帧只读标量——原每帧全扫 O(总行数)，滚动持续重扫
    let gutter = gutter_from_widest(chat.ws.diff_gutter_widest, window);
    // +a−b 统计已并入 git_stat_line（topbar 左侧，2026-12-30）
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
    let weak_rows = weak.clone();

    div()
        .id("git-diff-page")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(rgb(t.bg))
        .text_color(rgb(t.text))
        // ---- 工具条（2026-12-30 二简：高 40px；统计 | 弹簧 | 折叠全部）----
        // 用户定稿：右侧「全部勾选/提交&推送」与录入框全删——diff 页只剩
        // 看与勾选，提交通道在文件树侧（git_commit_staged）；
        // 「折叠全部」钉右端；两侧 padding 10px
        .child(
            div()
                .flex_shrink_0()
                .h(px(40.))
                .flex()
                .items_center()
                .gap(px(20.))
                .px(px(10.))
                .border_b_1()
                .border_color(rgb(t.border))
                // git 统计行（⎇ branch | n 个文件 +a −b）＝与文件树头行
                // 共用 git_panel::git_stat_line（2026-12-30 定稿复用），置顶左侧
                .children(
                    crate::function_panel::git_panel::git_stat_line(chat, t)
                        .map(|sl| sl.flex_shrink_0().into_any_element()),
                )
                // 弹簧：统计钉左、折叠钔钉右（2026-12-30 二简：录入框也删
                // 了——提交通道不在 diff 页，文件树侧 git_commit_staged 同款）
                .child(div().flex_1())
                // 折叠全部/展开全部（全部已折叠时翻转）——用户定稿挪右端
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
                )),
        )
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
    // 越界兜底（行表已换、列表结构还没跟上；flatten_rows 保证同步，这里
    // 只防再犯）：占位**必须占一行高**——gpui::list 的前向循环靠「累计高度
    // ≥ 可视高 + overdraw」终止，0 高度占位让循环在残留区一路迭代到底、
    // 把几十万项全渲染一遍（2026-12-09 切项目开 diff 内存 4G 事故）
    let placeholder = || div().h(px(diff_line_h())).w_full().into_any_element();
    let Some(row) = rows.get(ix) else {
        return placeholder();
    };
    let Some(f) = files.get(row.file) else {
        return placeholder();
    };
    match &row.kind {
        DiffRowKind::Header => header_row(f, collapsed.contains(&f.path), weak),
        DiffRowKind::Row(ri) => match f.rows.get(*ri) {
            Some(URow::Hunk(text)) => hunk_band(text, gutter),
            Some(URow::Line(l)) => line_row(l, gutter),
            None => placeholder(),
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
    // 目录段带尾斜杠（2026-12-30 用户定稿：与文件树面板目录段一致，
    // 灰色小字；颜色在 card_header sub 上统一调）；首端补一个空格——
    // 面板是名字+空格+目录一段文本，card_header 名字/目录是两个子件
    // （gap 2px），再补一个字面空格才是用户要的间距
    let dir: SharedString = format!(" {}", &path[..name_start]).into();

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

    // 两侧边距 10px（2026-12-30 用户验收）：共用件 card_header 自带 p(4)
    // 内环，包裹层 px(6) → 可见 border 框恰在 10px。必须用 px 不能用
    // mx：w_full + margin 在 flex 行里宽度=100%+12 溢出，右 margin 被
    // overflow 吃掉 → 右边贴边、左右不对称（2026-12-30 踩坑）
    div()
        .w_full()
        .px(px(6.))
        .child(card_header(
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
        ))
        .into_any_element()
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
