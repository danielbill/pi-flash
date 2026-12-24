//! doc 预览划选二期（pi-flash-ks7w 二期）：作用域选区回归。
//!
//! 锁三件事：
//! ① 同 scope 的多个 TextView（doc 预览段落/列表项）能跨块拖选，方向不限
//!    ——用户报的「列表选中最后一项再往上选不动」；
//! ② doc 预览表格单元格也挂同一 scope，跨格可拖选，Ctrl+C 合并文本
//!    （同行单元格空格连接、行间换行，对齐 vendor table 口径）；
//! ③ 点选区外清选，take_last_selected_text 回落 None；
//! ④ 三期报障：含 `$0/$0`（被解析成行内公式）的表格列必须可选可拷；
//!    含行内 code/粗体的富段碎片与 code 盒同 scope，跨表向上拖选整段
//!    连续可选且复制文本不丢词、不多空格。

use super::MdBlock;
use super::doc::{DOC_SELECTION_SCOPE, doc_blocks, render_doc_item};
use gpui::{
    Context, InteractiveElement, IntoElement, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Render, Styled, TestAppContext, VisualTestContext,
    Window, div, px,
};
use gpui_component::text::{TextView, take_last_selected_text};
use std::rc::Rc;

/// 测试平台窗口不会在 notify 后自动重绘，每次状态变化后显式重画。
fn paint(window: &mut VisualTestContext) {
    window.update(|window, cx| window.draw(cx).clear());
    window.run_until_parked();
}

fn pt(p: (f32, f32)) -> gpui::Point<gpui::Pixels> {
    gpui::point(px(p.0), px(p.1))
}

fn mouse_down(window: &mut VisualTestContext, p: (f32, f32)) {
    window.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: pt(p),
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
}

/// 按下 → 拖动 → 松开 → 重画，返回 take_last_selected_text。
fn drag(window: &mut VisualTestContext, from: (f32, f32), to: (f32, f32)) -> Option<String> {
    paint(window);
    mouse_down(window, from);
    paint(window);
    window.simulate_event(MouseMoveEvent {
        position: pt(to),
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    window.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: pt(to),
        modifiers: Modifiers::default(),
        click_count: 1,
    });
    paint(window);
    window.update(|_, cx| take_last_selected_text(cx))
}

fn bounds(window: &mut VisualTestContext, sel: &'static str) -> gpui::Bounds<gpui::Pixels> {
    window
        .debug_bounds(sel)
        .unwrap_or_else(|| panic!("应有 debug_bounds: {sel}"))
}

fn mid_y(b: gpui::Bounds<gpui::Pixels>) -> f32 {
    f32::from(b.top()) + f32::from(b.size.height) / 2.
}

/// 直接两个挂同一 scope 的 selectable TextView（同 doc 预览挂法）。
struct TwoProbe;

impl Render for TwoProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(300.))
            .text_size(px(16.))
            .line_height(gpui::relative(1.5))
            .child(
                div().debug_selector(|| "ta".into()).child(
                    TextView::markdown("scope-a", "Alpha one two", window, cx)
                        .selectable()
                        .selection_scope(DOC_SELECTION_SCOPE),
                ),
            )
            .child(
                div().debug_selector(|| "tb".into()).child(
                    TextView::markdown("scope-b", "Beta three four", window, cx)
                        .selectable()
                        .selection_scope(DOC_SELECTION_SCOPE),
                ),
            )
    }
}

#[gpui::test]
fn scope_selection_spans_blocks_both_directions(cx: &mut TestAppContext) {
    cx.update(|cx| gpui_component::init(cx));
    let (_, window) = cx.add_window_view(|_, _| TwoProbe);
    paint(window);
    paint(window);
    let a = bounds(window, "ta");
    let b = bounds(window, "tb");

    // 向上拖（用户报的场景）：锚点在下方块 B 右缘，头在上方块 A 左缘
    let sel = drag(
        window,
        (f32::from(b.right()) - 2., mid_y(b)),
        (f32::from(a.left()) + 1., mid_y(a)),
    )
    .unwrap_or_else(|| panic!("跨块向上拖应能选到文本"));
    let ai = sel.find("Alpha one two").expect("应选到上方块全文");
    let bi = sel.find("Beta three four").expect("应选到下方块全文");
    assert!(ai < bi, "文本应按文档序合并: {sel:?}");

    // 向下拖：锚点在 A 左缘，头在 B 右缘
    let sel = drag(
        window,
        (f32::from(a.left()) + 1., mid_y(a)),
        (f32::from(b.right()) - 2., mid_y(b)),
    )
    .unwrap_or_else(|| panic!("向下拖也应选到文本"));
    assert_eq!(sel, "Alpha one two\nBeta three four");

    // 右键（预览区右键菜单链路）不得破坏既有划选：仍可取到同一文本
    paint(window);
    window.simulate_event(MouseDownEvent {
        button: MouseButton::Right,
        position: pt((f32::from(b.left()) + 10., mid_y(b))),
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    window.simulate_event(MouseUpEvent {
        button: MouseButton::Right,
        position: pt((f32::from(b.left()) + 10., mid_y(b))),
        modifiers: Modifiers::default(),
        click_count: 1,
    });
    paint(window);
    assert_eq!(
        window
            .update(|_, cx| take_last_selected_text(cx))
            .as_deref(),
        Some("Alpha one two\nBeta three four"),
        "右键不得破坏既有划选"
    );

    // 点选区外（空白处）→ 选区清除
    paint(window);
    mouse_down(window, (5., 300.));
    window.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: pt((5., 300.)),
        modifiers: Modifiers::default(),
        click_count: 1,
    });
    paint(window);
    assert!(
        window.update(|_, cx| take_last_selected_text(cx)).is_none(),
        "点选区外应清选"
    );
}

/// doc 预览真路径：单块渲染（表格）或多块竖排（列表）。
struct DocProbe {
    blocks: Rc<Vec<MdBlock>>,
    single: bool,
}

impl Render for DocProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut col = div().w(px(420.)).flex().flex_col();
        if self.single {
            col = col.child(render_doc_item(&self.blocks, 0, None));
        } else {
            for ix in 0..self.blocks.len() {
                col = col.child(render_doc_item(&self.blocks, ix, None));
            }
        }
        col
    }
}

#[gpui::test]
fn doc_list_items_select_across_items_upward(cx: &mut TestAppContext) {
    cx.update(|cx| gpui_component::init(cx));
    let blocks = doc_blocks("- 条目一\n- 条目二\n- 条目三\n- 条目四\n");
    assert!(blocks.len() >= 4, "应有四个列表块: {blocks:?}");
    let (_, window) = cx.add_window_view(|_, _| DocProbe {
        blocks,
        single: false,
    });
    paint(window);
    paint(window);
    // 块 ix 的 id = ix * SEL_STRIDE + 0（1024 步进）
    let first = bounds(window, "md-sel-0");
    let last = bounds(window, "md-sel-3072");
    // 选中最后一项（右下）再往上拖到首项（左上）
    let sel = drag(
        window,
        (f32::from(last.right()) - 2., mid_y(last)),
        (f32::from(first.left()) + 1., mid_y(first)),
    )
    .unwrap_or_else(|| panic!("列表跨项向上拖应能选到文本"));
    let mut at = 0;
    for word in ["条目一", "条目二", "条目三", "条目四"] {
        let ix = sel[at..]
            .find(word)
            .unwrap_or_else(|| panic!("{word} 应在选区里: {sel:?}"))
            + at;
        assert!(ix >= at, "四项应按顺序合并: {sel:?}");
        at = ix + word.len();
    }
}

#[gpui::test]
fn doc_table_cells_selectable_and_copy_row_major(cx: &mut TestAppContext) {
    cx.update(|cx| gpui_component::init(cx));
    let blocks = doc_blocks("| h1 | h2 |\n|---|---|\n| c1 | c2 |\n");
    let (_, window) = cx.add_window_view(|_, _| DocProbe {
        blocks,
        single: true,
    });
    paint(window);
    paint(window);
    // 块 0 表格：表头两格 + 正文两格 = md-sel-0..3（全部是 TextView 成员）
    let h1 = bounds(window, "md-sel-0");
    let h2 = bounds(window, "md-sel-1");
    let c1 = bounds(window, "md-sel-2");
    let c2 = bounds(window, "md-sel-3");
    assert!(h1.top() < c1.top(), "表头应在正文上方");
    assert!(h1.left() < h2.left(), "两列应左右排开");

    // 从 h1 左缘往下拖到 c2 右缘：四格全选
    let sel = drag(
        window,
        (f32::from(h1.left()) + 1., mid_y(h1)),
        (f32::from(c2.right()) - 2., mid_y(c2)),
    )
    .unwrap_or_else(|| panic!("表格应可跨格拖选"));
    assert_eq!(sel, "h1 h2\nc1 c2");

    // 反向也成立：从 c2 右下往上拖回 h1 左上
    let sel = drag(
        window,
        (f32::from(c2.right()) - 2., mid_y(c2)),
        (f32::from(h1.left()) + 1., mid_y(h1)),
    )
    .unwrap_or_else(|| panic!("表格向上跨格也应可选"));
    assert_eq!(sel, "h1 h2\nc1 c2");

    // 单格内只选正文格 c1：拖过 c1 自己
    let sel = drag(
        window,
        (f32::from(c1.left()) + 1., mid_y(c1)),
        (f32::from(c1.right()) - 2., mid_y(c1)),
    )
    .unwrap_or_else(|| panic!("单元格内应可选"));
    assert_eq!(sel, "c1");
}

struct ListProbe {
    blocks: Rc<Vec<MdBlock>>,
    list: gpui::ListState,
}

impl Render for ListProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let blocks = self.blocks.clone();
        div().w(px(820.)).h(px(700.)).flex().flex_col().child(
            gpui::list(self.list.clone(), move |ix, _window, _cx| {
                render_doc_item(&blocks, ix, None)
            })
            .flex_1()
            .min_h_0(),
        )
    }
}

#[gpui::test]
fn doc_rich_paragraph_and_math_cell_selectable_across_table(cx: &mut TestAppContext) {
    cx.update(|cx| gpui_component::init(cx));
    let md = "# 一、免费模型列表\n\n**本期免费榜 +1/-1：`particle-ai/particle-1:free` 回归免费榜（12-23），`scaledown/toolcall-fast:free` 摘牌转付费。**\n\n| 模型 | 免费上榜时间 | AA 指数 | 备注 |\n|---|---|---|---|\n| particle-ai/particle-1:free | 2026-12-23 回归（12-10 曾摘牌；模型本体 10-28 上线，非首发） | AA 未收录（Intelligence / Coding / Agentic 三项均未实测，无法参与 AA 排序，按惯例以厂商自报分占位） | $0/$0，1M ctx，文本+图像输入；上期 12-21 归档口径中未在榜（0 价差集为空），本期 API 复核 prompt /completion 均为 0，双源一致 |\n\nAA 未收录多源佐证（AA 官网本机直连被墙，HTTP 000，以下为替代核验）：smophy（镜像 AA 口径）三项指数均空；AI Tier 无数据。\n";
    let blocks = doc_blocks(md);
    let n = blocks.len();
    let (_, window) = cx.add_window_view(|_, _| ListProbe {
        blocks,
        list: gpui::ListState::new(n, gpui::ListAlignment::Top, px(1000.)),
    });
    paint(window);
    paint(window);
    // 直接点表头第 1 格拖到正文第 4 格（含 $0/$0 公式的备注列）
    let h1 = bounds(window, "md-sel-2048");
    let c4 = bounds(window, "md-sel-2055");
    let sel = drag(
        window,
        (f32::from(h1.left()) + 5., mid_y(h1)),
        (f32::from(c4.right()) - 5., mid_y(c4)),
    )
    .expect("直接点表格内应能起选");
    assert!(
        sel.contains("0/0"),
        "含 $0/$0 公式的备注列必须可选且拷贝含 0/0: {sel}"
    );
    // 从表格下方段落往上拖到标题：跨表 + 跨富段（含行内 code/粗体）连续可选
    let bottom = bounds(window, "md-sel-3072");
    let title = bounds(window, "md-sel-0");
    let up = drag(
        window,
        (f32::from(bottom.left()) + 5., f32::from(bottom.top()) + 8.),
        (f32::from(title.left()) + 5., f32::from(title.top()) + 8.),
    )
    .unwrap_or_else(|| panic!("向上跨表跨富段也应可选"));
    assert!(
        up.contains("本期免费榜 +1/-1：particle-ai/particle-1:free 回归免费榜（12-23），"),
        "富段文本碎片与 code 盒应无缝拼接: {up}"
    );
    assert!(
        up.contains("scaledown/toolcall-fast:free 摘牌转付费。"),
        "富段第二行应可选: {up}"
    );
    assert!(up.contains("0/0"), "跨表选区应包含 0/0: {up}");
}
