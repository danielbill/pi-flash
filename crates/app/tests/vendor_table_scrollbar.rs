//! vendor gpui-component TextView 表格横向滚动条的回归（pi-flash-ml0d，2026-12-21）。
//! vendor 测试目标因 workspace 排除跑不了，按惯例放 app 侧（同
//! vendor_text_selection.rs）。这里测的是 **真实代码**：gpui 测试窗口里对
//! 真实 TextView 模拟鼠标按下/拖动/松开，走真实排版与事件派发。
//!
//! 修的用户报障：宽表末列被挤出消息框、没条可拖。根因两层：`render_table`
//! 只有 `overflow_x_scroll`——gpui 核心不画滚动条，滚动位存在元素私有状态里；
//! 且 gpui 滚动范围只看滚动容器的**直接子元素布局盒**，表格行 `w_full` 只占
//! 表框宽 → `scroll_max` 恒 0，光挂条也滚不动。现表框 `track_scroll` 交句柄
//! （`window.use_keyed_state` 存元素状态）+ 行 `.min_w(Σ列地板)` + relative
//! 外壳里挂 absolute 细条 `Scrollbar::horizontal`。本测锁两件事：
//! ① 细条在 thumb 坐标处挡住身后 hitbox——TextView 起选是裸监听，守卫看自身
//!    hitbox 的 is_hovered，所以细条必须 `block_mouse_except_scroll`；且只在真
//!    溢出时才挡（放得下的表末行贴底处照常可划选）。遮挡关系用 hit-test 链
//!    断言（见 `chain_at` 注释：测试窗口鼠标坐标恒为原点，模拟事件走不到守卫）；
//! ② 拖 thumb 真的滚了表——滚前滚后在同一屏幕位置划选，选到的文字不同。

use std::time::Duration;

use gpui::{
    Context, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div, point, px,
};
use gpui_component::text::{TextView, take_last_selected_text};

const WIDTH: f32 = 240.;
const LINE_HEIGHT: f32 = 20.;

/// 表从 (0,0) 起，实测高 88px（`PI_FLASH_TABLE_DIAG=1` 的 `[table-diag] bounds`）。
/// 细条 bottom(2) h(8) → y ∈ [78, 86]；thumb 可点区从细条底再向上 12px。
const TABLE_H: f32 = 88.;
const STRIP_Y: f32 = TABLE_H - 8.;
/// thumb 起点：细条左端、thumb 中线（scroll=0 时 thumb 贴轨道左端，宽 ≥ 48px）
const THUMB: (f32, f32) = (20., STRIP_Y);
/// 首个数据行文字行盒中线
const ROW2_Y: f32 = 44.;

const WIDE_A: &str = "WispSnow-angel2-web-remake-design-remake-gdd-reference-class-stats-reference-generated-04-units-progression-balance";
const WIDE_B: &str = "WispSnow-angel2-web-remake-design-remake-gdd-systems-promotion-05-ai-and-difficulty-reverse-gdd-original-gdd";

fn text(a: &str, b: &str) -> String {
    format!("| # | url | ok |\n|---|---|---|\n| S1 | {a} | y |\n| S2 | {b} | y |\n")
}

struct Probe {
    text: gpui::SharedString,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = TextView::markdown("probe", self.text.clone(), window, cx)
            .selectable()
            .into_any_element();
        div()
            .w(px(WIDTH))
            .text_size(px(14.))
            .line_height(px(LINE_HEIGHT))
            .child(view)
    }
}

/// 测试平台的窗口不会在 notify 后自动重绘，每次状态变化后都要显式重画。
/// TextView 的 paint 依赖「处在某个视图里」，所以探针必须真的当窗口根视图。
fn paint(window: &mut VisualTestContext) {
    window.update(|window, cx| window.draw(cx).clear());
    window.run_until_parked();
}

fn pt(p: (f32, f32)) -> gpui::Point<gpui::Pixels> {
    point(px(p.0), px(p.1))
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

fn mouse_move(window: &mut VisualTestContext, p: (f32, f32)) {
    window.simulate_event(MouseMoveEvent {
        position: pt(p),
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
}

fn mouse_up(window: &mut VisualTestContext, p: (f32, f32)) {
    window.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: pt(p),
        modifiers: Modifiers::default(),
        click_count: 1,
    });
}

/// 在首个数据行从 x=10 划到 x=110。
fn select_10_to_110(window: &mut VisualTestContext) -> Option<String> {
    let (from, to) = ((10., ROW2_Y), (110., ROW2_Y));
    paint(window);
    mouse_down(window, from);
    paint(window);
    mouse_move(window, to);
    mouse_up(window, to);
    paint(window);
    window.update(|_, cx| take_last_selected_text(cx))
}

/// 悬停 thumb、按下、向右拖 120px、松开。Scrollbar 拖拽有 8ms 限速，拖前真
/// 睡一下。
fn drag_thumb(window: &mut VisualTestContext) {
    let (p, q) = (THUMB, (140., THUMB.1));
    window.simulate_mouse_move(pt(p), None, Modifiers::none());
    paint(window);
    std::thread::sleep(Duration::from_millis(12));
    mouse_down(window, p);
    paint(window);
    mouse_move(window, q);
    mouse_up(window, q);
}

fn open<'a>(cx: &'a mut TestAppContext, src: &str) -> &'a mut VisualTestContext {
    // 滚动条模式钉成 Always（与 PF appearance/mod.rs 一致），不受系统设置影响
    cx.update(|cx| {
        gpui_component::init(cx);
        gpui_component::Theme::global_mut(cx).scrollbar_show =
            gpui_component::scroll::ScrollbarShow::Always;
    });
    let text: gpui::SharedString = src.to_string().into();
    let (_, window) = cx.add_window_view(move |_, _| Probe { text });
    paint(window);
    paint(window);
    window
}

/// `p` 处的 hit-test 链：(hitbox 盒, 行为, 是否在 hover 链里)，按绘制顺序。
/// gpui 测试窗口的 `mouse_position()` 恒为原点（TestWindow 不跟踪模拟事件坐标），
/// 事件派发时的 `is_hovered` 按原点算——模拟 mouse-down 走不到「细条挡住起选」
/// 那条分支（真机才会）。所以遮挡关系直接用链断言：细条坐标处细条在 hover 链
/// 里，排在它前面（身后）且盖住该点的 hitbox 都不在。
fn chain_at(
    window: &mut VisualTestContext,
    p: (f32, f32),
) -> Vec<(gpui::Bounds<gpui::Pixels>, gpui::HitboxBehavior, bool)> {
    window.update(|w, _| {
        w.debug_hit_test_chain(pt(p))
            .into_iter()
            .map(|(_, b, _, behavior, hovered)| (b, behavior, hovered))
            .collect()
    })
}

#[gpui::test]
fn thumb_drag_scrolls_table_without_starting_selection(cx: &mut TestAppContext) {
    let window = open(cx, &text(WIDE_A, WIDE_B));

    // ① 细条在 thumb 坐标处挡住身后 hitbox——TextView 起选守卫看的就是 is_hovered
    let chain = chain_at(window, THUMB);
    let strip_ix = chain
        .iter()
        .position(|(b, behavior, _)| {
            *behavior == gpui::HitboxBehavior::BlockMouseExceptScroll && b.contains(&pt(THUMB))
        })
        .unwrap_or_else(|| panic!("细条 hitbox 应挡在 thumb 坐标处: {chain:#?}"));
    assert!(chain[strip_ix].2, "细条自己应在 hover 链里: {chain:#?}");
    for (b, _, hovered) in &chain[..strip_ix] {
        if b.contains(&pt(THUMB)) {
            assert!(!hovered, "细条身后的 hitbox 不得 hovered: {b:?}");
        }
    }

    // ② 拖 thumb 真的滚了表——滚前滚后在同一屏幕位置划选，选到的文字不同
    let before = select_10_to_110(window).expect("表体划选应成功");
    drag_thumb(window);
    let after = select_10_to_110(window).expect("滚后仍可划选");
    assert_ne!(
        before, after,
        "拖 thumb 后表内容应横向移动（before={before:?} after={after:?}）"
    );
}

#[gpui::test]
fn fitting_table_strip_does_not_block_selection(cx: &mut TestAppContext) {
    let window = open(cx, &text("short-a", "short-b"));
    // 细条只在真溢出时才挡鼠标（读上一帧 layout 的 max_offset）：不溢出的表在
    // 同一坐标没有 BlockMouseExceptScroll hitbox，文本区照常 hovered、可划选
    let chain = chain_at(window, THUMB);
    assert!(
        !chain
            .iter()
            .any(|(b, behavior, _)| *behavior != gpui::HitboxBehavior::Normal
                && b.contains(&pt(THUMB))),
        "不溢出的表不该有挡鼠标的细条: {chain:#?}"
    );
    assert!(
        chain.iter().any(|(b, behavior, hovered)| {
            *behavior == gpui::HitboxBehavior::Normal && b.contains(&pt(THUMB)) && *hovered
        }),
        "不溢出的表末行贴底处文本区应照常 hovered: {chain:#?}"
    );
    // 拖细条的手势在这里就是普通划选，表不动
    let before = select_10_to_110(window).expect("窄表表体划选应成功");
    drag_thumb(window);
    let after = select_10_to_110(window).expect("窄表划选照旧");
    assert_eq!(before, after, "不溢出的表拖细条不该滚");
}
