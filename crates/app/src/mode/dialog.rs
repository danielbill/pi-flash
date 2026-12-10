//! 031-1 P3 计划审批弹窗（2026-11-22 重设计定稿，原型 =
//! docs/UI设计/计划弹窗-重设计-原型.html 的 gpui 直译）。骨架仍是
//! overlay::layer 遮罩 + 居中卡片，卡宽 = 聊天内容区宽、高 = 94%；区别：
//! - 头部：黄徽章「计划」（WARN 底 + 墨字 + 圆点）+ 计划大标题（取正文
//!   首个 markdown 标题行，正文随之去重）+ 标准 × 控件；
//! - 正文：100% 卡宽 markdown（editor::markdown::render 复用，独立滚动）；
//! - 脚部：三行意见框（Enter = /plan-feedback 发回 Agent 重排，Esc = 否决）
//!   + 键帽提示行（enter 批准 · esc 否决 · tab 切换焦点）+ 两钮等宽
//!   120×28（批准执行 accent 实底在左 / 否决取消描边在右）。
//! 键盘模型（Enter = 确认焦点所在组件）：意见框 on_submit 自理（打字态
//! 卡级监听器让位防双发，ask 卡同款教训）；批准/否决钮与 dialog_focus 由
//! 卡级监听器确认（无焦点 = 默认批准）。tab 循环走 "PlanCard" 上下文
//! 绑定（Root tab→Tab 吞浮层监听器，gpui.md keymap 节）；意见框内件在
//! Input 上下文里 tab 出 ComposerTab（后注册压过 IndentInline），由卡层
//! on_action 转发到同一循环。Esc/点外/× = 否决路径（计划模式保持）。

use gpui::{Context, FocusHandle, FontWeight, MouseButton, div, prelude::*, px, relative, rgb};

use crate::appearance::theme::Theme;
use crate::i18n::tr;
use crate::ui::tokens::{btn, checkbox, dialog, radius, space};
use crate::*;

/// 徽章墨字/圆点色（WARN 黄底上的定稿墨色，原型 #221d0e）
const BADGE_INK: u32 = 0x221d0e;

/// 弹窗 UI 态（挂 `DlgUi.plan`；动作在 state.rs，渲染在本文件）。
pub(crate) struct PlanUi {
    /// Some(plan 正文) = 审批弹窗在屏。present_plan 工具事件触发（Session
    /// Event::PlanPresent）；同一时刻仅一份挂起裁决，开着时后来的丢弃。
    pub approval: Option<String>,
    /// 计划正文滚动句柄（info 区独立滚动）
    pub scroll: gpui::ScrollHandle,
    /// 意见框（重设计常驻件）：Enter = /plan-feedback 发回 Agent 重排 /
    /// Esc = 否决；on_submit/on_escape 在 boot 装配（要 root weak）。
    pub feedback: gpui::Entity<crate::ui::TextInput>,
    /// 批准/否决钮焦点句柄（tab 循环 + Enter 确认焦点组件的锚点）
    pub focus_approve: FocusHandle,
    pub focus_reject: FocusHandle,
    /// pi-flash patch: 计划正文表格行宽缓存（blocks::MdTableWidths）——
    /// 与 Chat.ws 预览缓存分开（计划弹窗与文件预览可同屏，宽度不同，
    /// 共用缓存会逐帧互踩）
    pub md_table_widths: crate::editor::markdown::MdTableWidths,
}

impl PlanUi {
    pub(crate) fn new(cx: &mut Context<Chat>) -> Self {
        Self {
            approval: None,
            scroll: gpui::ScrollHandle::new(),
            feedback: cx.new(|cx| {
                crate::ui::TextInput::new(cx)
                    .flat()
                    .lines(4)
                    .submit_on_enter()
                    .shift_enter_newline()
                    .placeholder(tr("plan.feedback_ph"))
            }),
            focus_approve: cx.focus_handle(),
            focus_reject: cx.focus_handle(),
            md_table_widths: Default::default(),
        }
    }
}

/// 计划正文首个非空行是 markdown 标题（#…）→ 提为头部大标题并从正文
/// 去掉该行（重设计：标题只出现一次）；否则标题回落「计划」、正文原样。
fn split_plan_title(plan: &str) -> (String, String) {
    let mut lines = plan.lines();
    if let Some(first) = lines.next() {
        let t = first.trim_start();
        if let Some(rest) = t.strip_prefix('#') {
            let rest = rest.trim_start_matches('#').trim();
            if !rest.is_empty() {
                let body = lines.collect::<Vec<_>>().join("\n");
                return (rest.to_string(), body.trim_start_matches('\n').to_string());
            }
        }
    }
    (tr("plan.title").to_string(), plan.to_string())
}

/// 渲染审批弹窗（调用方保证 `chat.dlg.plan.approval.is_some()`；未挂起时
/// 返回空元素，挂载点无需再判）。
pub(crate) fn render_plan_approval(
    chat: &mut Chat,
    weak: &gpui::WeakEntity<Chat>,
    window: &gpui::Window,
    cx: &gpui::App,
    t: &'static Theme,
) -> gpui::AnyElement {
    let Some(plan) = chat.dlg.plan.approval.clone() else {
        return div().into_any_element();
    };
    let scroll = chat.dlg.plan.scroll.clone();
    let (title, body) = split_plan_title(&plan);
    // 聚焦态直读（2026-11-22 验收改）：gpui 的 in_focus 样式钩子方向是
    // 「本元素在焦点元素祖先链上」，意见框容器是内件的祖先永不命中——
    // 改渲染期直读焦点句柄换色；window.focus() 变化自带 refresh，每帧跟手
    let fb_focused = chat
        .dlg
        .plan
        .feedback
        .read(cx)
        .focus_handle_in(cx)
        .is_focused(window);
    let ap_focused = chat.dlg.plan.focus_approve.is_focused(window);
    let rj_focused = chat.dlg.plan.focus_reject.is_focused(window);
    let weak_close = weak.clone();
    // Esc / 点外 / × = 否决路径（需求：否决/取消（Esc）——计划模式
    // 保持，agent 随 abort 停止，用户在 composer 自行输入新想法）
    let weak_dismiss = weak_close.clone();
    let dismiss = move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak_dismiss.update(cx, |c, cx| c.mc_plan_reject(cx));
    };
    // Enter = 确认焦点所在组件。监听器挂在 layer 外壳（dialog_focus 与
    // 卡内输入框/按钮两条焦点路径的共同祖先）；打字态让位见 state.rs。
    let weak_enter = weak.clone();
    let on_enter = move |ev: &gpui::KeyDownEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
        if ev.keystroke.key == "enter" {
            let _ = weak_enter.update(cx, |c, cx| c.plan_enter_confirm(window, cx));
        }
    };
    // tab 循环：PlanCard 上下文绑定（Root tab→Tab 吞键，监听器必死） +
    // ComposerTab 兜底（意见框内件的 Input 上下文更深，PlanCard 绑定够
    // 不到；tab 在内件里出 ComposerTab，冒泡到卡层转发同一循环）。
    // 再挂 on_key_down(tab) 双保险：绑定命中时 action 路先行且自动拦停
    // （gpui：action 监听器 Bubble 后 propagate_event=false，不进
    // finish_dispatch），监听器不会双发；绑定层失手（context 未进栈、
    // Root 焦点遍历误胜）时监听器兜底。
    let weak_tab = weak.clone();
    let on_tab = move |_: &crate::PlanFocusNext, window: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak_tab.update(cx, |c, cx| c.plan_cycle_focus(window, cx));
    };
    let weak_tab2 = weak.clone();
    let on_composer_tab =
        move |_: &crate::ComposerTab, window: &mut gpui::Window, cx: &mut gpui::App| {
            let _ = weak_tab2.update(cx, |c, cx| c.plan_cycle_focus(window, cx));
        };
    let weak_tab3 = weak.clone();
    let on_tab_fallback =
        move |ev: &gpui::KeyDownEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
            if ev.keystroke.key == "tab" && !ev.keystroke.modifiers.shift {
                let _ = weak_tab3.update(cx, |c, cx| c.plan_cycle_focus(window, cx));
                cx.stop_propagation();
            }
        };
    crate::ui::overlay::layer(true, Some(&chat.dlg.dialog_focus), dismiss)
        .key_context("PlanCard")
        .on_action(on_tab)
        .on_action(on_composer_tab)
        .on_key_down(on_tab_fallback)
        .on_key_down(on_enter)
        .flex()
        .items_center()
        .justify_center()
        .child(crate::ui::overlay::stop_click(
            div()
                // 卡宽 = 聊天内容区宽（composer 胶囊/消息列同一真源），
                // 高 = 94% 上下居中；上限防小窗溢出
                .w(px(crate::services::workspace::chat_content_width()))
                .max_w(relative(0.96))
                .h(relative(0.94))
                .bg(rgb(t.bg_panel))
                .border_1()
                .border_color(rgb(t.border))
                .rounded(px(dialog::RADIUS))
                .overflow_hidden()
                .flex()
                .flex_col()
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // ── 头部：黄徽章 + 大标题 + ×（nav 层底与脚部同面板层，
                //    与内容区区分；2026-11-22 验收改） ──
                .child(
                    div()
                        .flex_shrink_0()
                        .bg(rgb(t.nav))
                        .flex()
                        .items_center()
                        .gap(px(space::SP6))
                        .pt(px(space::SP6))
                        .pb(px(space::SP4))
                        .px(px(dialog::PAD))
                        .border_b_1()
                        .border_color(rgb(t.border))
                        .child(plan_badge())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(crate::appearance::panel_font().family)
                                .text_size(crate::appearance::ui_size(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(t.text))
                                .child(title),
                        )
                        .child(crate::ui::overlay::close_btn(
                            "plan-close",
                            t,
                            move |_, cx| {
                                let _ = weak_close.update(cx, |c, cx| c.mc_plan_reject(cx));
                            },
                        )),
                )
                // ── 计划正文（100% 卡宽，独立滚动，markdown 复用件；
                //    标题行已上头部，正文去重） ──
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .child(
                            div()
                                .id("plan-body")
                                .absolute()
                                .top(px(0.))
                                .left(px(0.))
                                .w_full()
                                .h_full()
                                .px(px(dialog::PAD))
                                .py(px(space::SP6))
                                .overflow_y_scroll()
                                .track_scroll(&scroll)
                                .child(crate::editor::markdown::render(
                                    &body,
                                    t,
                                    false,
                                    &chat.dlg.plan.md_table_widths,
                                )),
                        )
                        .child(crate::ui::psp_scrollbar::menu_scrollbar(&scroll)),
                )
                // ── 脚部：意见框 + 提示/按钮行（nav 层底，面板字体族整体
                //    覆盖——input/hint/按钮继承，kbd 自带 mono 不受影响） ──
                .child(
                    div()
                        .flex_shrink_0()
                        .bg(rgb(t.nav))
                        .font_family(crate::appearance::panel_font().family)
                        .flex()
                        .flex_col()
                        .gap(px(space::SP8))
                        .px(px(space::SP8))
                        .pt(px(space::SP8))
                        .pb(px(space::SP8))
                        .border_t_1()
                        .border_color(rgb(t.border))
                        // 意见框：四行高 flat 输入；内容区底色（bg_panel）
                        // + 恒 2px 边框，聚焦换 accent 色（渲染期直读内件
                        // 焦点句柄，见函数头注释）；容器 padding 让文字
                        // 离开边框呼吸
                        .child(
                            div()
                                .relative()
                                .px(px(10.))
                                .py(px(10.))
                                .border_2()
                                .border_color(rgb(if fb_focused { t.accent } else { t.border }))
                                .rounded(px(radius::INLINE))
                                .bg(rgb(t.bg_panel))
                                .child(chat.dlg.plan.feedback.clone().into_any_element()),
                        )
                        .child(plan_footer(chat, weak, t, ap_focused, rj_focused)),
                ),
        ))
        .into_any_element()
}

/// 黄徽章「计划」（WARN 底 + 墨字圆点 + 墨字；h24 = BTN_SM、r5，原型定稿）
fn plan_badge() -> gpui::Div {
    div()
        .h(px(btn::SM_H))
        .px(px(space::SP5))
        .rounded(px(radius::INLINE))
        .bg(rgb(crate::appearance::theme::WARN))
        .flex()
        .items_center()
        .gap(px(space::SP3))
        .child(
            div()
                .size(px(checkbox::RADIO_DOT))
                .rounded_full()
                .bg(rgb(BADGE_INK)),
        )
        .child(
            div()
                .text_size(crate::appearance::ui_size(11.))
                .font_family(crate::appearance::panel_font().family)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(BADGE_INK))
                .child(tr("plan.title").to_string()),
        )
}

/// 脚部行：键帽提示居左 + 两钮居右（批准 accent 实底在左、否决描边在右，
/// 等宽 120×28 —— 原型定稿）
fn plan_footer(
    chat: &Chat,
    weak: &gpui::WeakEntity<Chat>,
    t: &Theme,
    ap_focused: bool,
    rj_focused: bool,
) -> gpui::Div {
    let hints = div()
        .flex()
        .items_center()
        .gap(px(space::SP3))
        .child(kbd_chip(t, "enter"))
        .child(hint_label(t, &tr("plan.hint_approve")))
        .child(hint_sep(t))
        .child(kbd_chip(t, "esc"))
        .child(hint_label(t, &tr("plan.hint_reject")))
        .child(hint_sep(t))
        .child(kbd_chip(t, "tab"))
        .child(hint_label(t, &tr("plan.hint_tab")));
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(hints)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(20.))
                .child(plan_btn(
                    "plan-approve",
                    &chat.dlg.plan.focus_approve,
                    ap_focused,
                    weak.clone(),
                    tr("plan.approve").to_string(),
                    t,
                    true,
                    |c, cx| c.mc_plan_approve(cx),
                ))
                .child(plan_btn(
                    "plan-reject",
                    &chat.dlg.plan.focus_reject,
                    rj_focused,
                    weak.clone(),
                    tr("plan.reject").to_string(),
                    t,
                    false,
                    |c, cx| c.mc_plan_reject(cx),
                )),
        )
}

/// 键帽（规范键帽 r5：mono 小字 + border 圆角盒；高 16 为原型定稿一次性
/// 值——规范无键帽高 token）
fn kbd_chip(t: &Theme, label: &'static str) -> gpui::Div {
    div()
        .h(px(16.))
        .px(px(space::SP2))
        .rounded(px(radius::INLINE))
        .border_1()
        .border_color(rgb(t.border))
        .flex()
        .items_center()
        .font_family(crate::editor::markdown::MONO_FAMILY)
        // 键帽字号 = 中文提示字号（11px 同大——大小不一最难看）
        .text_size(crate::appearance::ui_size(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(t.text_dim))
        .child(label)
}

fn hint_label(t: &Theme, label: &str) -> gpui::Div {
    div()
        .text_size(crate::appearance::ui_size(11.))
        .text_color(rgb(t.text_dim))
        .child(label.to_string())
}

fn hint_sep(t: &Theme) -> gpui::Div {
    div()
        .text_size(crate::appearance::ui_size(11.))
        .text_color(rgb(t.text_faint))
        .child("·")
}

/// 弹窗按钮（原型定稿：120×28 等宽、文字居中；primary = accent 实底）。
/// 恒 2px 边框占位（聚焦只换色不跳布局），聚焦态由渲染期直读传入
/// （focused 参数，同意见框）：primary 聚焦 = 底色+边框同提亮
/// （accent_hover）；secondary 聚焦换 accent。点击 stop_propagation
/// 不触发浮层外点关闭；track_focus = tab 循环与 Enter 确认焦点组件的
/// 锚点。
fn plan_btn(
    id: &'static str,
    focus: &FocusHandle,
    focused: bool,
    weak: gpui::WeakEntity<Chat>,
    label: String,
    t: &Theme,
    primary: bool,
    on: impl Fn(&mut Chat, &mut Context<Chat>) + 'static,
) -> gpui::AnyElement {
    let base = div()
        .id(id)
        .track_focus(focus)
        .w(px(136.))
        .h(px(34.))
        .rounded(px(radius::CTRL))
        .border_2()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        // 字号 = 面板基准（与提示行同级，不再放大）
        .text_size(crate::appearance::ui_size(12.))
        .font_weight(FontWeight::SEMIBOLD);
    let base = if primary {
        base.bg(rgb(if focused { t.accent_hover } else { t.accent }))
            .border_color(rgb(if focused { t.accent_hover } else { t.accent }))
            .text_color(rgb(t.accent_contrast))
            .hover(|s| s.bg(rgb(t.accent_hover)))
    } else {
        base.border_color(rgb(if focused { t.accent } else { t.border }))
            .text_color(rgb(t.text))
            .hover(|s| s.bg(rgb(t.bg_hover)))
    };
    base.on_mouse_down(MouseButton::Left, move |_, _, cx| {
        cx.stop_propagation();
        let _ = weak.update(cx, |c, cx| on(c, cx));
    })
    .child(label)
    .into_any_element()
}
