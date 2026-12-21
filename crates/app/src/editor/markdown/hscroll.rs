//! 横向滚动句柄表：代码块 / Markdown 表格共用（v54 首落代码块，2026-12-21
//! 抽出给表格复用）。
//!
//! Zed Markdown::code_block_scroll_handles 的无状态等价物：渲染函数没有实体
//! 可挂句柄，仿 ui::vlist SCROLL_HANDLES 建线程局部表，按内容哈希键控（同
//! 内容块共享句柄 = 镜像滚动，罕见且无害）。Scrollbar 拖拽写句柄偏移，
//! track_scroll 的滚动容器每帧读同一偏移。哈希键无法枚举回收，超容量整表清空。

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, ParentElement, Pixels, Styled, div,
    prelude::FluentBuilder as _, px,
};

/// 一块可横滚内容的句柄对：`handle` 交给滚动容器 `track_scroll`，
/// `bar_state` 给 gpui-component `Scrollbar::horizontal`（hover/拖拽/渐隐态）。
pub(crate) struct HScroll {
    pub(crate) handle: gpui::ScrollHandle,
    pub(crate) bar_state: gpui_component::scroll::ScrollbarState,
}

thread_local! {
    static H_SCROLLS: std::cell::RefCell<
        std::collections::HashMap<u64, std::rc::Rc<HScroll>>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// 按内容哈希取（或建）句柄。
pub(crate) fn h_scroll(hash: u64) -> std::rc::Rc<HScroll> {
    H_SCROLLS.with(|cell| {
        let mut map = cell.borrow_mut();
        if map.len() > 256 {
            map.clear();
        }
        map.entry(hash)
            .or_insert_with(|| {
                std::rc::Rc::new(HScroll {
                    handle: gpui::ScrollHandle::new(),
                    bar_state: gpui_component::scroll::ScrollbarState::default(),
                })
            })
            .clone()
    })
}

/// 横向滑块细条——**Scrollbar 必须套显式 absolute 细条**（用户气泡/导航
/// 浮层的既有配方）：直接挂滚动容器用其自带 Absolute+100% 布局，在 gpui
/// 0.2.2 下测不出可见 thumb。宿主须是 `relative` 容器，细条画在滚动容器
/// **之后**（gpui 命中测试取最后绘制者，先画的会被后画的滚动容器吞掉
/// 点击）。内容不超宽时 Scrollbar 自隐藏（prepaint 不溢出即零痕迹）。
///
/// 可见 thumb 贴细条顶端（8px 条高），`bottom` 是细条到宿主底缘的距离：
/// 代码块落在自身内边距里（3）。注意 Scrollbar 判「溢不溢出」比的是**细条宽**
/// 与内容宽：代码块内容比表框窄一圈（px 14 内边距），细条左右内缩 3 也比
/// 内容宽，不溢出即隐藏；表格没有内边距，细条必须与表框同宽（见
/// [`h_scrollbar_guarded`]），否则放得下的表也会画出一根满宽 thumb。
pub(crate) fn h_scrollbar(scroll: &HScroll, bottom: Pixels) -> AnyElement {
    strip(scroll, bottom, px(3.), None).into_any_element()
}

/// 表格用：同 [`h_scrollbar`]，但**只在真溢出时**让细条挡鼠标
/// （`block_mouse_except_scroll`）——挡的是身后 hitbox 的 is_hovered（细条下按
/// 下不算点到表格/气泡），滚轮照旧放行给表框/外层列表。溢出与否读上一帧
/// layout 写进句柄的 `max_offset`（只在改宽/换内容后的首帧未知，那时
/// Scrollbar 也还没算出来）；放得下的表末行贴底处照常可划选。`id` 只给
/// 元素身份，同页多表各自传不同值（同父同 id 串状态）。
///
/// 细条与表框同宽（左右内缩 0）——Scrollbar 自带的溢出判断拿细条宽比内容宽，
/// 表格行宽 = 表框宽 − 边框，内缩任何一点都会把「放得下」误判成溢出、画出
/// 满宽 thumb；同宽才有 2px 余量。轨道是方角，套表框圆角 + 裁剪，底角不
/// 戳出表框圆角外。`radius` = 表框圆角。
pub(crate) fn h_scrollbar_guarded(
    scroll: &HScroll,
    bottom: Pixels,
    radius: Pixels,
    id: impl Into<gpui::ElementId>,
) -> AnyElement {
    if scroll.handle.max_offset().width > px(0.) {
        strip(scroll, bottom, px(0.), Some(radius))
            .id(id)
            .block_mouse_except_scroll()
            .into_any_element()
    } else {
        strip(scroll, bottom, px(0.), Some(radius)).into_any_element()
    }
}

/// `side` = 细条到宿主左右缘的内缩；`radius` 有值时按它裁剪轨道圆角。
fn strip(scroll: &HScroll, bottom: Pixels, side: Pixels, radius: Option<Pixels>) -> gpui::Div {
    div()
        .absolute()
        .left(side)
        .right(side)
        .bottom(bottom)
        .h(px(8.))
        .when_some(radius, |this, radius| {
            this.rounded(radius).overflow_hidden()
        })
        .child(gpui_component::scroll::Scrollbar::horizontal(
            &scroll.bar_state,
            &scroll.handle,
        ))
}
