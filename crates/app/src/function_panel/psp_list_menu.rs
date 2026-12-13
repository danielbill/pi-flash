//! psp 会话列表切换下拉（2026-12-13 用户令）：右三的列表切换钮改下拉菜单，
//! 三项 = 项目分组 / 最近会话 / 标记会话（bookmark 图标）。↑/↓ 高亮 +
//! Enter 切换、鼠标点击直切。锚点 = 控制栏列表切换钮 paint 期 bounds
//!（chat.layout.psp_toggle_bounds）：贴钮下缘左对齐，下方放不下向上弹。
//! 结构 = psp_tree_proj_menu 同款（menu_layer + canvas 锚点 + 键盘导航）。

use gpui::{MouseButton, SharedString, div, prelude::*, px, rgb};

use crate::Chat;
use crate::appearance::theme::Theme;
use crate::i18n::tr;
use crate::shell::types::ListMode;
use crate::ui::icon;

/// 列表切换下拉浮层（psp_overlays 根分发器挂载；`checked by caller` =
/// dlg.psp_list_menu 非空才进来）。
pub(crate) fn psp_list_menu_layer(
    chat: &mut Chat,
    vp: (f32, f32),
    t: &'static Theme,
    cx: &mut gpui::Context<Chat>,
) -> gpui::AnyElement {
    let weak = cx.entity().downgrade();
    let menu = chat.dlg.psp_list_menu.clone().expect("checked by caller");
    // 锚点 bounds 未量到（首帧 / 面板刚好收起）→ 收槽位不挂（防挂到空气
    // 里，tree_proj_menu 同款守卫）
    let Some(tb) = chat.layout.psp_toggle_bounds.borrow().as_ref().map(|b| {
        (
            f32::from(b.origin.x),
            f32::from(b.origin.y),
            f32::from(b.size.width),
            f32::from(b.size.height),
        )
    }) else {
        chat.dlg.psp_list_menu = None;
        return div().into_any_element();
    };
    // (图标, 文案)：当前态渲染期判定一次，行闭包只吃快照。三项与 ListMode
    // 三态一一对应（0 = Grouped 项目分组 = 菜单默认第一项）
    let items: Vec<(&'static str, String)> = vec![
        ("icon-folder-list", tr("psp.project_groups").to_string()),
        ("icon-flat", tr("psp.recent_sessions").to_string()),
        ("bookmark", tr("psp.marked_sessions").to_string()),
    ];
    let cur = match chat.psp.list_mode {
        ListMode::Grouped => 0,
        ListMode::Flat => 1,
        ListMode::Marked => 2,
    };
    let weak_nav = weak.clone();
    let layer = crate::ui::menu::menu_layer(Some(&chat.dlg.dialog_focus), &weak, |c, _cx| {
        c.dlg.psp_list_menu = None;
    })
    // ↑/↓ 移高亮、Enter 切换（裸修饰键才接管；ESC 落到 layer 自己的
    // escape 分支）。无输入实体参与派发，apply 不需要 defer 出派发周期
    .on_key_down(move |ev: &gpui::KeyDownEvent, _w, cx| {
        let k = &ev.keystroke;
        let delta = match k.key.as_str() {
            "up" if !k.modifiers.modified() => Some(-1i32),
            "down" if !k.modifiers.modified() => Some(1),
            _ => None,
        };
        if let Some(delta) = delta {
            cx.stop_propagation();
            let _ = weak_nav.update(cx, |c, cx| c.psp_list_menu_move(delta, cx));
            return;
        }
        if k.key == "enter" && !k.modifiers.modified() {
            cx.stop_propagation();
            let _ = weak_nav.update(cx, |c, cx| c.psp_list_menu_apply(cx));
        }
    });
    let row_h = 28.;
    let max_h = 320.;
    // 估算高度（行数 × 行高 + 上下 p4）判下方放不放得下；超高滚动兜底
    let est_h = ((items.len() as f32) * row_h + 8.).min(max_h);
    let below = tb.1 + tb.3 + 4.;
    let fits_below = below + est_h <= vp.1 - 8.;
    let sel_bg = gpui::rgba((t.text << 8) | 0x1a);
    let mut card = div()
        .id("plm-card")
        .absolute()
        .left(px(tb.0))
        .w(px(200.))
        .max_h(px(max_h))
        .overflow_y_scroll()
        .p(px(4.))
        .bg(rgb(t.bg))
        .border_1()
        .border_color(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x8c)))
        .rounded(px(8.))
        .shadow_lg()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        });
    card = if fits_below {
        card.top(px(below))
    } else {
        card.bottom(px(vp.1 - tb.1 + 4.))
    };
    for (ix, (icon_name, label)) in items.into_iter().enumerate() {
        let row_weak = weak.clone();
        let selected = menu.sel == ix;
        let is_cur = cur == ix;
        card = card.child(
            div()
                .id(SharedString::from(format!("plm-{ix}")))
                .h(px(row_h))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .rounded(px(6.))
                .overflow_hidden()
                .text_size(crate::appearance::ui_size(11.5))
                // 键盘高亮 = 10% 前景薄纱常驻（tree_proj_menu 同色系）
                .when(selected, |d| d.bg(sel_bg).hover(move |s| s.bg(sel_bg)))
                .when(!selected, |d| d.hover(|s| s.bg(rgb(t.bg_hover))))
                .child(icon(icon_name, 14., t.text_dim))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(rgb(if is_cur { t.accent } else { t.text }))
                        .child(SharedString::from(label)),
                )
                .children(is_cur.then(|| icon("check", 12., t.accent)))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = row_weak.update(cx, |c, cx| {
                        c.psp_list_menu_pick(ix, cx);
                    });
                }),
        );
    }
    layer.child(card).into_any_element()
}
