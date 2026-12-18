//! 浮层（overlay）公共基座 —— **所有**弹窗/弹层的唯一外壳。
//!
//! 全局规则（用户口径，任何新浮层都必须走这里）：
//! 1. 铺满父容器 + `occlude()`：鼠标**永不穿透**到下层（点击/滚轮/悬停都停在
//!    这一层）——裸挂 `absolute` 而不 occlude 的浮层会让事件漏进底下的消息
//!    列表/终端（`input.rs` 胶囊、`psp_overlays` 都踩过）；
//! 2. 点浮层外任意处关闭；
//! 3. ESC 关闭（layer 自己 `track_focus`，调用方传 `chat.dlg.dialog_focus`）；
//! 4. 点卡片本身**不**关闭 —— 卡片套一层 [`stop_click`]；
//! 5. 有可见内容的卡片再挂一个 × 关闭钮（[`close_btn`] / [`panel_header`]）。
//!
//! 定位由调用方决定：layer 是 `absolute inset_0` 的空壳，卡片既可以居中
//! （`.flex().items_center().justify_center()`），也可以锚在别处（topbar 正
//! 下方、鼠标坐标、胶囊上方……）。
//!
//! 两处**故意例外**（不是浮层，各有更贴切的语义）：
//! - `/` `@` 补全菜单：它是 composer 的补全 UI，跟着输入框一起排布，ESC 由
//!   输入框自己解释成「取消补全」（`input.rs` escape 分支），点外收起用
//!   capture 阶段的 `on_mouse_down_out` 且**故意**让这次点击继续落到下层
//!   （用户直接点发送仍然发送）。
//! - 悬停提示（tooltip / hover 详情卡）：跟随鼠标出现，收起由 hover 状态机
//!   决定，没有「外点关闭」的概念。

use gpui::{
    AnyElement, App, ElementId, FocusHandle, MouseButton, SharedString, Window, div, prelude::*,
    px, rgb, rgba,
};

use crate::appearance::theme::Theme;

/// 浮层外壳：遮挡 + 外点关闭 + ESC 关闭。
///
/// `dismiss` 会同时挂在「外点」和「ESC」两个 handler 上，所以要求 `Clone`
/// （捕获 `WeakEntity` 的闭包天然满足）。
pub fn layer(
    dim: bool,
    focus: Option<&FocusHandle>,
    dismiss: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> gpui::Div {
    let outside = dismiss.clone();
    let mut el = div()
        .absolute()
        .inset_0()
        // 规则 1：这一层就是鼠标的终点（子元素后绘制不受影响）
        .occlude()
        // 规则 2：点在卡片外 = 关（卡片自己 stop_propagation）。
        // dismiss 后立刻 stop_propagation：**硬禁穿透**——即便 hitbox 链因
        // 任何实现细节放行（真实硬件点击曾观察到设置面板点击落到下层会话
        // 链接上，2026-11-07 用户报告），事件也到不了浮层之下的表面。
        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
            outside(w, cx);
            cx.stop_propagation();
        });
    if dim {
        el = el.bg(gpui::hsla(0., 0., 0., 0.35));
    }
    if let Some(focus) = focus {
        // 规则 3：ESC 关。焦点挂在浮层上（点浮层/卡片内即获得焦点）
        el = el
            .track_focus(focus)
            .on_key_down(move |ev: &gpui::KeyDownEvent, w, cx| {
                if ev.keystroke.key == "escape" {
                    dismiss(w, cx);
                }
            });
    }
    el
}

/// 规则 4：卡片外壳。点卡片本身不触发「外点关闭」。
pub fn stop_click(el: gpui::Div) -> gpui::Div {
    el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// 统一确认弹层（040 定稿）：**自动居中**、标准【取消/确认】两键、内容
/// 可设。取消 = 点外/ESC 同语义（都走 `on_cancel`），Enter = 确认（zed
/// window.prompt 同款：弹窗键盘可操作），调用方把「真正要做的事」放进
/// `on_confirm`。返回整层，调用方挂 root 即可。
pub fn confirm(
    focus: &FocusHandle,
    message: impl Into<SharedString>,
    on_cancel: impl Fn(&mut Window, &mut App) + Clone + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    // 两键走 ui::button（§5.1）；点击不冒泡由外层 stop_click 的卡片兜住
    let cancel_btn = {
        let on = on_cancel.clone();
        crate::ui::button(
            "confirm-cancel",
            crate::i18n::tr("action.cancel"),
            crate::ui::BtnSize::Md,
            crate::ui::BtnVariant::Secondary,
            false,
            move |_, w, cx| on(w, cx),
        )
    };
    let confirm_btn = {
        let on = on_confirm.clone();
        crate::ui::button(
            "confirm-ok",
            crate::i18n::tr("action.confirm"),
            crate::ui::BtnSize::Md,
            crate::ui::BtnVariant::Danger,
            false,
            move |_, w, cx| on(w, cx),
        )
    };
    let t = crate::appearance::theme::theme();
    layer(false, Some(focus), on_cancel)
        .on_key_down(move |ev: &gpui::KeyDownEvent, w, cx| {
            if ev.keystroke.key == "enter" {
                on_confirm(w, cx);
            }
        })
        .flex()
        .items_center()
        .justify_center()
        .child(stop_click(
            div()
                .min_w(px(300.))
                .p(px(14.))
                .bg(rgb(t.bg))
                .border_1()
                .border_color(rgba(crate::appearance::theme::danger_alpha(t, 0x73)))
                .rounded(px(10.))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(crate::appearance::ui_size(12.5))
                        .text_color(rgb(t.text))
                        .child(message.into()),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(cancel_btn)
                        .child(confirm_btn),
                ),
        ))
        .into_any_element()
}

/// 锚定鼠标的确认弹层（危险高频动作专用，文件树/编辑区「删除」在用）:
/// 文字在上、【取消】【确认】钮行贴卡底（视觉与居中版同序），**取消钮
/// 中心正对鼠标**（2026-12 用户令：下意识连点必落取消，确认必须挪鼠
/// 标）；卡体其余任意处按下 = 取消，卡外按下 = 层 dismiss = 取消；贴
/// 近视口边缘时整卡夹回界内，任何落点都安全。Enter 同取消（删除确认
/// 的键盘安全默认；居中版 [`confirm`] 仍 Enter=确认）。`anchor = None`
/// （自动化等无真实鼠标路径）退化居中走 [`confirm`]。两钮不走
/// `ui::button`（其 on_mouse_down 不拦冒泡）——改用 `ui::button_base`
/// 自挂 stop_propagation（不依赖父子派发序）。钮行左对齐是对规范
/// §153「弹窗按钮右对齐」的故意偏离：取消必须在光标落点上。
pub fn confirm_anchored(
    anchor: Option<(f32, f32)>,
    vp: (f32, f32),
    focus: &FocusHandle,
    message: impl Into<SharedString>,
    on_cancel: impl Fn(&mut Window, &mut App) + Clone + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let Some((ax, ay)) = anchor else {
        return confirm(focus, message, on_cancel, on_confirm);
    };
    // 取消钮中心：距卡左 ≈ 40（p14 + 半钮宽）；距卡底 = 28（p14 + 半钮
    // 高 h28）**固定**——文字区高度可变，锚定卡底才免估高：用 bottom 定
    // 位让卡向上展开，卡底边 = ay + 28，钮位与卡高无关、精确对鼠标。
    const OFF_X: f32 = 40.;
    const OFF_Y: f32 = 28.;
    const EST_W: f32 = 396.;
    // 贴顶夹回用的估高上界（文字 ≤3 行：p28 + 钮行 28 + gap12 + 行高17×3 ≈ 121）
    const EST_H: f32 = 150.;
    let left = (ax - OFF_X).clamp(8., (vp.0 - 8. - EST_W).max(8.));
    let bottom = (vp.1 - ay - OFF_Y).clamp(8., (vp.1 - 8. - EST_H).max(8.));
    let t = crate::appearance::theme::theme();
    let cancel_click = on_cancel.clone();
    let confirm_click = on_confirm.clone();
    let card_cancel = on_cancel.clone();
    let enter_cancel = on_cancel.clone();
    let cancel_btn = crate::ui::button_base(
        "confirm-cancel",
        crate::ui::BtnSize::Md,
        crate::ui::BtnVariant::Secondary,
    )
    .child(crate::i18n::tr("action.cancel"))
    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
        cx.stop_propagation();
        cancel_click(w, cx);
    });
    let confirm_btn = crate::ui::button_base(
        "confirm-ok",
        crate::ui::BtnSize::Md,
        crate::ui::BtnVariant::Danger,
    )
    .child(crate::i18n::tr("action.confirm"))
    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
        cx.stop_propagation();
        confirm_click(w, cx);
    });
    layer(false, Some(focus), on_cancel)
        .on_key_down(move |ev: &gpui::KeyDownEvent, w, cx| {
            if ev.keystroke.key == "enter" {
                enter_cancel(w, cx);
            }
        })
        .child(
            div()
                .absolute()
                .left(px(left))
                .bottom(px(bottom))
                .min_w(px(300.))
                .max_w(px(380.))
                .p(px(14.))
                .bg(rgb(t.bg))
                .border_1()
                .border_color(rgba(crate::appearance::theme::danger_alpha(t, 0x73)))
                .rounded(px(10.))
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(px(12.))
                // 卡体按下 = 取消（两钮自拦冒泡不受影响）——不套
                // stop_click：「下意识连点」落卡内任何非钮处都是取消
                .on_mouse_down(MouseButton::Left, move |_, w, cx| card_cancel(w, cx))
                .child(
                    div()
                        .text_size(crate::appearance::ui_size(12.5))
                        .text_color(rgb(t.text))
                        .child(message.into()),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(cancel_btn)
                        .child(confirm_btn),
                ),
        )
        .into_any_element()
}

/// 规则 5：× 关闭钮。2026-12 用户令：几何同标题栏窗口控制钮标准
/// （28×28、r CTRL(6)、icon LG 18，见 titlebar.rs WC_BTN），但 hover
/// 不加红——中性 bg_hover + 提亮，供各弹窗右上角用。
pub fn close_btn(
    id: impl Into<ElementId>,
    t: &Theme,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::AnyElement {
    div()
        .id(id.into())
        .size(px(crate::titlebar::WC_BTN))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::ui::tokens::radius::CTRL))
        .text_color(rgb(t.text_muted))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(t.bg_hover)).text_color(rgb(t.text)))
        .on_mouse_down(MouseButton::Left, move |_, w, cx| dismiss(w, cx))
        .child(crate::ui::icon_hover(
            "x",
            crate::ui::tokens::icon::LG,
            t.text_muted,
        ))
        .into_any_element()
}
/// 大卡片窗框 —— **设置弹窗的原始窗体**（0.7×0.98、chrome 36px 顶条 + ×、
/// 可选左导航列），抽出来给「系统提示词 / 工具定义」两个面板直接复用，不再
/// 自造窗体。调用方负责外面那层 [`layer`] 与居中：
///
/// ```ignore
/// overlay::layer(true, Some(&chat.dlg.dialog_focus), dismiss)
///     .flex().items_center().justify_center()
///     .child(overlay::big_card("标题", Some(nav), body, t, close))
/// ```
///
/// `title` 为空串 = 无标题（设置弹窗用左导航当身份）。
pub fn big_card(
    title: &str,
    nav: Option<gpui::AnyElement>,
    body: gpui::AnyElement,
    t: &Theme,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let mut head = div()
        .h(px(36.))
        .flex_shrink_0()
        .flex()
        .items_center()
        // 标题与 body 左 padding（mc-body pl30）对齐：标题文字和下方内容
        // 共用一条左基线，不再各自缩进（用户定稿）
        .pl(px(30.))
        .bg(rgb(t.chrome))
        // overflow_hidden 的裁剪是纯矩形（无圆角），顶条不自己倒角的话方形角
        // 会从弹窗圆角外露出来（四角尖尖角）；R_SHEET 12 = 大卡语义
        .rounded_t(px(12.))
        .border_b_1()
        .border_color(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x73)));
    if !title.is_empty() {
        head = head.child(
            div()
                .text_size(crate::appearance::ui_size(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(t.text))
                .child(SharedString::from(title.to_string())),
        );
    }
    head = head.child(div().flex_1()).child(
        div()
            .id("big-card-close")
            .mr(px(8.))
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.))
            .text_color(rgb(t.text_muted))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(0xd8626a)).text_color(rgb(0xffffff)))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| dismiss(w, cx))
            // 大卡片顶条 ×：设计稿 .settings-topbar .x = 13
            .child(crate::ui::icon_hover("x", 13., t.text_muted)),
    );

    let mut row = div().flex_1().min_h_0().flex();
    if let Some(nav) = nav {
        row = row.child(nav);
    }
    div()
        .w(gpui::relative(0.8))
        .h(gpui::relative(0.98))
        .bg(rgb(t.bg))
        .border_1()
        .border_color(rgb(t.border))
        .rounded(px(12.))
        .shadow_lg()
        .flex()
        .flex_col()
        .overflow_hidden()
        // 卡片内点击不冒泡到遮罩（否则点卡片任意处都会关）
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(head)
        .child(row.child(body))
}
