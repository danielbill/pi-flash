//! vendor gpui-component 编辑器区间/光标字符边界消毒（crash-1797691024，
//! 2026-12-15）的回归测试。vendor 测试目标因 workspace 排除跑不了，按惯例
//! 放 app 侧（同 vendor_text_boundary.rs / vendor_text_selection.rs）。
//!
//! 事故：md 文件编辑器标题行 `## 深度结论（手工填写）` 上退格删尾部全角
//! 括号 `）` 两连崩，panic 点 = state.rs push_history 的
//! `text.slice(range)`——ropey 2.0 beta 只收字符边界索引，而选区/区间来源
//! 多样（utf16 往返、IME marked、公开 API 携带的脏光标），可能落在多字节
//! 字符中间。修复：两个编辑入口（replace_text_in_range /
//! replace_and_mark_text_in_range）与公开选区入口（set_selected_range* /
//! set_cursor_offset→move_to / select_to）统一钳回字符边界（start=Left
//! floor / end=Right ceil，与 RopeExt::replace 内部裁剪同口径），脏偏移
//! 不再进任何 ropey 切片 / tree-sitter InputEdit。
//!
//! 用例走公开 API：`set_selected_range` 造脏光标 + `replace`（→
//! replace_text_in_range_silent → replace_text_in_range → push_history，
//! 与退格 `replace_text_in_range(None, "")` 同管线）。修复前
//! `backspace_at_mid_char_deletes_whole_char` 在 push_history 直接 panic。

use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::input::InputState;

/// 真实事故文件第 33 行附近小样：标题行带全角括号，正文含多字节。
/// `## ` 3 字节 + 深度结论 12 + `（` 3 + 手工填写 12 + `）` 3 = 33 字节，
/// `）` 占 30..33，行含换行共 34 字节。
const DOC: &str =
    "## 深度结论（手工填写）\n\n1. **大盘没有横盘，是旧口径挖了坑**：官方 month 窗口下 Top-20。\n";
const CLOSE_PAREN: std::ops::Range<usize> = 30..33;

fn open<'a>(
    cx: &'a mut TestAppContext,
    doc: &str,
) -> (Entity<InputState>, &'a mut VisualTestContext) {
    cx.update(|cx| gpui_component::init(cx));
    let doc = doc.to_string();
    // md 文件编辑器 = code_editor("markdown")（同 crates/app editor kind 配置）
    let (ed, window) = cx.add_window_view(move |window, cx| {
        InputState::new(window, cx)
            .code_editor("markdown")
            .soft_wrap(true)
    });
    window.update(|window, cx| {
        ed.update(cx, |st, scx| st.set_value(doc, window, scx));
    });
    (ed, window)
}

fn doc_len(window: &mut VisualTestContext, ed: &Entity<InputState>) -> usize {
    window.update(|_, cx| ed.read(cx).text().len())
}

fn text(window: &mut VisualTestContext, ed: &Entity<InputState>) -> String {
    window.update(|_, cx| ed.read(cx).text().to_string())
}

fn selection(window: &mut VisualTestContext, ed: &Entity<InputState>) -> std::ops::Range<usize> {
    window.update(|_, cx| ed.read(cx).selected_range())
}

#[gpui::test]
fn backspace_at_mid_char_deletes_whole_char(cx: &mut TestAppContext) {
    let (ed, window) = open(cx, DOC);

    // 事故形态：光标落进 `）`（3 字节）中间（字节 31）——修复前
    // set_selected_range 原样放行，退格在 push_history 的 slice(31..31) panic。
    window.update(|window, cx| {
        ed.update(cx, |st, scx| {
            st.set_selected_range(31..31, scx);
            st.replace("", window, scx);
        });
    });

    let got = text(window, &ed);
    assert_eq!(
        got,
        "## 深度结论（手工填写\n\n1. **大盘没有横盘，是旧口径挖了坑**：官方 month 窗口下 Top-20。\n",
        "脏光标退格必须整字删除 `）`"
    );
    assert_eq!(selection(window, &ed), 30..30, "光标应落在删除点边界");
    // 编辑管线没炸 = push_history 的 old_text 与实删区间恒相等（undo 一致性）
    assert_eq!(doc_len(window, &ed), got.len());
}

#[gpui::test]
fn backspace_from_dirty_wide_selection_is_safe(cx: &mut TestAppContext) {
    let (ed, window) = open(cx, DOC);

    // 选区端点一好一坏（起 30 边界、止 31 字符中间）：修复前 slice(30..31)
    // panic；修复后止点钳到 33，退格删掉整个 `）`。
    window.update(|window, cx| {
        ed.update(cx, |st, scx| {
            st.set_selected_range(30..31, scx);
            st.replace("", window, scx);
        });
    });

    assert!(
        text(window, &ed).starts_with("## 深度结论（手工填写\n"),
        "端点半坏的选区删除不得 panic，且应按钳后区间删整字"
    );
}

#[gpui::test]
fn set_selected_range_clamps_to_boundaries(cx: &mut TestAppContext) {
    let (ed, window) = open(cx, DOC);
    let len = doc_len(window, &ed);

    // 字符中间的空光标展开为该字符区间（floor..ceil），退格即整字删除
    window.update(|_, cx| {
        ed.update(cx, |st, scx| st.set_selected_range(31..31, scx));
    });
    assert_eq!(selection(window, &ed), CLOSE_PAREN);

    // 越界钳到 len
    window.update(|_, cx| {
        ed.update(cx, |st, scx| {
            st.set_selected_range(len + 100..len + 100, scx)
        });
    });
    assert_eq!(selection(window, &ed), len..len);
}

#[gpui::test]
fn set_cursor_offset_mid_char_clips_left(cx: &mut TestAppContext) {
    let (ed, window) = open(cx, DOC);

    window.update(|_, cx| {
        ed.update(cx, |st, scx| st.set_cursor_offset(31, scx));
    });
    assert_eq!(selection(window, &ed), 30..30, "跳转落点必须钳回边界");
}

#[gpui::test]
fn backspace_sequence_on_heading_tail_stays_correct(cx: &mut TestAppContext) {
    let (ed, window) = open(cx, DOC);

    // 正常路径回归：光标在标题行行尾，退格语义 = 先选前一个字符再删
    //（vendor backspace: select_to(previous_boundary) → replace(None, "")；
    // 空 caret 直接 replace("") 是 no-op，不删东西）
    window.update(|window, cx| {
        ed.update(cx, |st, scx| {
            st.set_cursor_offset(33, scx);
            for _ in 0..3 {
                let cur = st.cursor();
                // 前一字符边界：标题尾部三个字都是 3 字节全角字（33→30→27→24）
                st.set_selected_range(cur - 3..cur, scx);
                st.replace("", window, scx); // 删 `）` `写` `填`
            }
        });
    });
    assert_eq!(
        text(window, &ed),
        "## 深度结论（手工\n\n1. **大盘没有横盘，是旧口径挖了坑**：官方 month 窗口下 Top-20。\n"
    );
    assert_eq!(selection(window, &ed), 24..24); // "## 深度结论（手工" 末尾
}

#[gpui::test]
fn clean_ascii_path_unaffected(cx: &mut TestAppContext) {
    // 纯 ASCII 文档同管线不回归：删除区间与结果逐字节一致
    let (ed, window) = open(cx, "hello world\n");
    window.update(|window, cx| {
        ed.update(cx, |st, scx| {
            st.set_selected_range(5..8, scx); // " wo"
            st.replace("", window, scx);
        });
    });
    assert_eq!(text(window, &ed), "hellorld\n"); // 5..8 = " wo"
    assert_eq!(selection(window, &ed), 5..5);
}
