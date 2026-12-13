//! psp 会话列表切换下拉（2026-12-13 用户令）：右三的列表切换钮改下拉菜单，
//! 三项 = 项目分组 / 最近会话 / 标记会话（bookmark 图标，当前项 check）。
//! ↑/↓ 高亮 + Enter 切换、鼠标点击直切。定位走统一 [`PopupEdges`] 算法
//!（锚点 = 控制栏列表切换钮 paint 期 bounds 右下角）；卡座/行样式 =
//! ui::menu 原语（menu_card + menu_item，与文件树右键菜单同形制，§4）。

use gpui::{prelude::*, rgba};

use crate::Chat;
use crate::appearance::theme::Theme;
use crate::i18n::tr;
use crate::shell::types::ListMode;
use crate::ui::menu::{menu_card, menu_item, menu_layer};
use crate::ui::popup::PopupEdges;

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
        return gpui::div().into_any_element();
    };
    // (图标, 文案)：三项与 ListMode 三态一一对应（0 = Grouped 项目分组 =
    // 菜单默认第一项）；当前模式行尾 check（menu_item 内置）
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
    let layer = menu_layer(Some(&chat.dlg.dialog_focus), &weak, |c, _cx| {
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
    // 锚点 = 钮盒右下角；统一算法：上半 → 向下弹、否则向上弹（gap 4 贴钮）
    let edges = PopupEdges::around((tb.0 + tb.2, tb.1 + tb.3), vp, 0., 4.);
    let sel_bg = rgba((t.text << 8) | 0x1a);
    let mut card = menu_card(edges, t);
    for (ix, (icon_name, label)) in items.into_iter().enumerate() {
        let row_weak = weak.clone();
        let selected = menu.sel == ix;
        let is_cur = cur == ix;
        card = card.child(
            menu_item(format!("plm-{ix}"), icon_name, &label, false, is_cur)
                // 键盘高亮 = 10% 前景薄纱常驻（tree_proj_menu 同色系）：
                // 静态底色叠加，menu_item 自带 hover 仍在
                .when(selected, |d| d.bg(sel_bg))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = row_weak.update(cx, |c, cx| c.psp_list_menu_pick(ix, cx));
                }),
        );
    }
    layer.child(card).into_any_element()
}
