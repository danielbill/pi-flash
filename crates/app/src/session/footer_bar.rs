//! 034 会话区底部状态栏（模块代码 sessionStatusBar）：content-col 最底部
//! 30px 状态带（底色 = 会话区背景 t.bg），承载 pi 扩展 `ctx.ui.setStatus(key, text)` 申请的状态项。
//!
//! - 数据面：`SessionRuntime::ext_status`（per-session；pi 换会话/重载会清，
//!   放 Chat 上会串味）。
//! - 可点项点击 = **执行命令**（如 `/usage`），走与 composer 手打完全相同的
//!   发送漏斗（`SessionRuntime::send_command`）——不新写一套发送逻辑。
//! - 动作表在 PF 侧维护（pi 的 RPC `setStatus` 只有 key + text，没有动作字段），
//!   新增动作要改 `action_of` 并回写 `docs/模块设计/034-会话区底部状态栏.md` §4.2。

use gpui::{MouseButton, SharedString, div, prelude::*, px, rgb};

use super::picker_shell::{picker_card, pill_anchor_edges};
use crate::Chat;
use crate::appearance::theme::{Theme, theme as T};
use crate::ui::tokens::{ib, radius};
use crate::ui::{icon, tooltip::WithTip};

/// 状态带高度（034 §3.1：inputpanel 正下方一条；2026-11-25 用户上调 28 → 30）。
/// **胶囊底距（compose.rs）/导航 flyout 底部（nav_panel/gutter.rs）/悬浮让位
/// （chat_list PAD_BOTTOM）全部引用本常量**，调高度只改这里，勿在别处写数值。
pub(crate) const BAR_H: f32 = 30.;

/// 状态项动作（034 §4.2）。当前只有「执行命令」一类；将来若加面板类
/// （如某个扩展设置页），在这里补 variant 并同步 `footer_status_act`。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum StatusAction {
    /// 执行一条斜杠命令（与 composer 手打同一漏斗）
    Command(&'static str),
}

impl StatusAction {
    /// 快照出口用的稳定标签（pif-ui 断言）。
    pub(crate) fn tag(self) -> &'static str {
        match self {
            StatusAction::Command(cmd) => cmd,
        }
    }
}

/// key → 动作的映射（静态 match，渲染期零分配）。
///
/// **只是"可不可点"**，不管准入：状态带默认显示**全部**扩展状态项（Pi 老用户
/// 默认需求），无动作的键 = 灰字纯文本。想藏某一行是个体偏好，走逐键静音
/// （`ui_state.ext_status_muted`，如 `["mcp"]`），不是这里。
pub(crate) fn action_of(key: &str) -> Option<StatusAction> {
    match key {
        // pi-usage 的额度/余额行（点击 = /usage 菜单卡）
        "usage" => Some(StatusAction::Command("/usage")),
        // `mcp`：composer 功能栏已有 MCP 胶囊（server 图标 + `[n]` 已启用数），
        // 这行不做第二入口；嫌吵可在 ext_status_muted 里静音
        _ => None,
    }
}

/// 可点项的悬停提示（与 `action_of` 同表维护）。
fn tip_key_of(key: &str) -> &'static str {
    match key {
        "usage" => "footerbar.tip.usage",
        _ => "",
    }
}

/// 状态带本体。None = 整条不渲染（不占 BAR_H，也不建 element）。
///
/// 显隐四档（034 §3.4）：开关关 / 无项 / 全部文本空 / 新会话页（调用方不挂）。
pub(crate) fn bar(chat: &mut Chat, cx: &mut gpui::Context<Chat>) -> Option<gpui::AnyElement> {
    if !crate::services::workspace::session_status_bar_on() {
        return None;
    }
    let t = T();
    // 读一次运行态：全部非空状态项（key 字母序）+ agent 是否在跑（命令类禁用
    // 判定）。准入 = 呈现时限窗内（034：到点直接消失）− 用户静音键
    // （`ext_status_muted`）；动作表只决定可点性，不决定显示。
    let muted = crate::services::workspace::ext_status_muted_keys();
    let (items, running) = {
        let r = chat.rt().read(cx);
        let mut items: Vec<(String, String, Option<StatusAction>)> = r
            .visible_ext_status()
            .into_iter()
            .filter(|(key, _)| !muted.iter().any(|m| m == key))
            .map(|(key, text)| (key.clone(), text, action_of(&key)))
            .collect();
        // pi footer 同口径：按 key 字母序（同一组项跨会话顺序稳定）
        items.sort_by(|a, b| a.0.cmp(&b.0));
        (items, r.agent_running)
    };
    // 全部被静音时仍出条：只剩 [...] 图标 = 唯一的找回入口（勾选即恢复）
    if items.is_empty() && muted.is_empty() {
        return None;
    }

    let mut row = div().flex().items_center();
    let mut first = true;
    for (key, text, action) in items {
        // 多条信息用 `|` 分隔（用户定夺，2026-11-04）：项间 gap 由分隔符 +
        // 两侧 SP2 = 4 构成，不再用 ITEM_GAP
        if !first {
            row = row.child(
                div()
                    .mx(px(4.))
                    .text_size(crate::appearance::ui_size(10.))
                    .font_family(crate::appearance::panel_font().family)
                    .text_color(rgb(t.text_faint))
                    .child("|"),
            );
        }
        first = false;

        let blocked = running && matches!(action, Some(StatusAction::Command(_)));
        // 色档：正常 = text_muted（2026-11-28 用户令：无动作项原 text_faint 太暗，
        // 扩展状态文本看不清）；运行中动作被禁 = text_faint（可点性降档保留）。
        let color = if blocked { t.text_faint } else { t.text_muted };
        let mut el = div()
            .id(SharedString::from(format!("ext-status-{key}")))
            .flex()
            .items_center()
            .min_w_0() // 允许被 flex 挤压（过载前提）
            .px(px(6.))
            .py(px(2.))
            .rounded(px(5.)) // R_INLINE：被塞进行里的散件
            // 034：字体族与左侧面板同族（psp 行同源 panel_font），字号 = 面板 −2
            .font_family(crate::appearance::panel_font().family)
            .text_size(crate::appearance::ui_size(10.))
            .text_color(rgb(color))
            // 过载处理（用户定夺 2026-11-04）：超长截断、禁止折行——单行 +
            // 尾部省略，flex 挤压到多少都保持一行，绝不折行撑破状态条
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(SharedString::from(text));
        match action {
            Some(_) if blocked => {
                // 禁用：opacity 0.5 + 无 pointer / 无 hover（§8），提示为什么
                el = el.opacity(0.5).with_tip("footerbar.tip.busy");
            }
            Some(act) => {
                let key_tip = tip_key_of(&key);
                if !key_tip.is_empty() {
                    el = el.with_tip(key_tip);
                }
                el = el
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.bg_hover)).text_color(rgb(t.text_muted)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &gpui::MouseDownEvent, _w, cx| {
                            this.footer_status_act(act, cx);
                        }),
                    );
            }
            // 纯文本：无 pointer、无 hover（不可点语义）
            None => {}
        }
        row = row.child(el);
    }

    // 条 = chat-wrap 底缘的 absolute 覆盖层（不参与 flex 流）：显隐都不推挤
    // Inputpanel（composer 底距恒为 BAR_H，开闭之间不动）。PAD_BOTTOM 已把
    // 这 BAR_H 算进让位，消息不会被压在带子底下。
    // 不画上沿线：左邻是 dock 的 tab 栏，横线一拉就对不齐（用户定夺）。
    // 内容行与消息列/composer 同心：px15 + 内容列宽封顶，项在列内**居中**
    //（用户口径：右侧已有模型信息，项再右对齐会形成两条贴右竖排文字，碍眼）。
    let content_w = crate::services::workspace::chat_content_width();
    Some(
        div()
            .id("session-status-bar")
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            // 高 +1（2026-11-28 用户定夺）：条顶上探 1px 盖住与 composer 胶囊
            // 底缘之间的细缝（非整数缩放下两处独立 absolute 定位可差 1 物理
            // px，缝里透出身后消息）。BAR_H 常量不动——composer 底距等消费方
            // 仍按 30 让位，只本条多画 1px 向上叠。
            .h(px(BAR_H + 1.))
            // 整条自挡穿透（scroll_to_bottom_button 同款问题）：absolute 覆盖
            // 层压在消息列上，条身无 BlockMouse hitbox 时点击会漏进身后的
            // 消息链接/文本选区（TextView 起选监听按 hitbox 判遮挡）。条内
            // 子件（状态项/...钮）绘制在后不受影响，只截断先绘制的下层。
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            // 底色 = 会话区背景 90% 不透明（t.bg，2026-11-28 用户定夺，原
            // 0.75）：absolute 覆盖层压在消息列表之上，无底色时滚到带子底下
            // 的消息/工具卡会透出来；半透底让底下内容隐约可见又不喧宾
            .bg(gpui::rgba(crate::appearance::theme::rgba_a(t.bg, 0.9)))
            .child(
                div()
                    .w_full()
                    .px(px(15.))
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(content_w))
                            .min_w_0()
                            .relative()
                            // 撑满条高：这是 mgr_button 等绝对定位子件的包含块，
                            // 高度若只有文字行高（行在条内居中），按 BAR_H 算的
                            // 顶距会整体下坠、底部被 overflow_hidden 裁掉——
                            // 满条高后 (BAR_H − ib::SM)/2 顶距才是真居中
                            .h(px(BAR_H))
                            .flex()
                            .items_center()
                            .justify_center()
                            // 内容管理 §1：可用宽 = 内容区宽度 − 20px（两侧 px10），
                            // 超长截断禁止折行（项上三连已实现）
                            .child(
                                div()
                                    .w_full()
                                    .px(px(10.))
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(row),
                            )
                            // 内容管理 §2：[...] 管理入口，贴内容列右缘（约对齐
                            // Inputpanel 发送钮），点开插件勾选菜单（200×≥200）
                            .child(mgr_button(chat, cx)),
                    ),
            )
            .into_any_element(),
    )
}

/// 发送钮中心距内容列右缘 = 胶囊边框 1 + 操作栏 px10 + 发送 mr2 + 36/2 = 31
/// （input/bar/toggle.rs 发送钮几何；⋯ 钮水平对齐基准）。
const SEND_CENTER_INSET: f32 = 31.;

/// 内容管理 §2：[...] 图标钮（全库唯一「更多」= lucide ellipsis 裸三点）。
/// 形制 = 规范 §5.2 IB_SM 行内 ⋯ 触发钮：22 槽 / icon 14 / 圆角 INLINE /
/// hover bg_hover（ui::kit icon_btn 同款；因菜单定位需要点击坐标，无法
/// 直接走 kit 入口，样式逐项对齐——槽位全取 token 勿手写）。
/// 垂直 = (BAR_H − ib::SM)/2 顶距居中，不贴 app 底缘（2026-11-25 用户令）；
/// 水平 = 钮中心对齐发送钮中心（right = SEND_CENTER_INSET − 11 = 20）。
/// 菜单锚定 = inputpanel 统一 pill 管线：tracker 抓 bounds、点击时
/// `PillBtns::anchor` 写 `dlg.pill_anchor`（与 composer 胶囊菜单同源）。
fn mgr_button(chat: &Chat, cx: &mut gpui::Context<Chat>) -> gpui::AnyElement {
    let t = T();
    div()
        .id("ext-status-mgr")
        .absolute()
        .right(px(SEND_CENTER_INSET - ib::SM / 2.))
        .top(px((BAR_H - ib::SM) / 2.))
        .size(px(ib::SM))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius::INLINE))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(t.bg_hover)))
        .with_tip("footerbar.tip.mgr")
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &gpui::MouseDownEvent, _w, cx| {
                // 复用 inputpanel 弹窗统一定位：开菜单时从槽位取锚点
                // （未就绪退回点击坐标，首帧竞态兜底同 composer）
                this.dlg.pill_anchor = Some(crate::PillBtns::anchor(
                    &this.dlg.pill_btn.status_mgr,
                    ev.position,
                ));
                this.dlg.status_mgr_menu =
                    Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                cx.notify();
            }),
        )
        // 统一定位测量端：抓钮 bounds（paint 期，每帧覆盖）
        .child(crate::PillBtns::tracker(&chat.dlg.pill_btn.status_mgr))
        .child(icon("ellipsis", crate::ui::tokens::icon::SM, t.text_faint))
        .into_any_element()
}

/// 内容管理 §2：[...] 菜单——200px 宽、最小高 200px，内容 = 申请常驻
/// 状态栏的插件键清单（当前会话键 ∪ 已静音键），勾选 = 上屏，取消勾选 =
/// 隐藏（写 ext_status_muted）。菜单保持打开，勾选实时生效。
pub(crate) fn mgr_menu_layer(
    chat: &mut Chat,
    vp: (f32, f32),
    t: &'static Theme,
    cx: &mut gpui::Context<Chat>,
) -> gpui::AnyElement {
    let weak = cx.entity().downgrade();
    // 复用 inputpanel 弹窗统一居中机制（唯一落点 pill_anchor_edges）：
    // 钮水平居中 + 半屏定向（状态带贴屏底 → 恒向上弹）、距钮 5px，
    // 不再 PopupEdges::around 点击点手搓（2026-11-25 用户令）
    let anchor = chat
        .dlg
        .pill_anchor
        .expect("checked by caller: menu open implies anchor stored");
    let pos = pill_anchor_edges(Some(anchor), gpui::size(px(vp.0), px(vp.1)), px(200.));
    let layer = crate::ui::menu::menu_layer(None, &weak, |c, _cx| c.dlg.status_mgr_menu = None);

    // 键清单 = 当前会话状态键（呈现时限窗内，034）∪ 静音键（字母序、去重）；
    // 过期条目已从条上消失，不再进管理菜单
    let muted = crate::services::workspace::ext_status_muted_keys();
    let keys = manager_keys(
        &chat
            .rt()
            .read(cx)
            .visible_ext_status()
            .into_iter()
            .map(|(k, _)| k)
            .collect::<Vec<_>>(),
        &muted,
    );

    let rows: Vec<gpui::AnyElement> = keys
        .iter()
        .map(|k| {
            let checked = !muted.iter().any(|m| m == k);
            crate::ui::menu::menu_item(
                SharedString::from(format!("ext-mgr-{k}")),
                if k == "mcp" { "server" } else { "plug" },
                k,
                false,
                checked,
            )
            .on_mouse_down(MouseButton::Left, {
                let weak = weak.clone();
                let k = k.clone();
                move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = weak.update(cx, |c, cx| c.toggle_ext_status_muted(k.clone(), cx));
                }
            })
            // 右键 = 移除这一条（静音名单 + 本会话状态数据面双删）。
            // 扩展已卸载但静音名单里残留的“僵尸键”只靠勾选永远删不掉
            // （取消勾选 = 静音 = 菜单无条件并回来，2026-12-06 真机：
            // pi-notify 插件已删，菜单仍常驻 notify），必须有显式移除。
            .on_mouse_down(MouseButton::Right, {
                let weak = weak.clone();
                let k = k.clone();
                move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = weak.update(cx, |c, cx| c.remove_ext_status_key(k.clone(), cx));
                }
            })
            .into_any_element()
        })
        .collect();

    let mut card = picker_card(pos, px(200.), t).p(px(4.)).min_h(px(200.));
    if rows.is_empty() {
        card = card.child(
            div()
                .px(px(10.))
                .py(px(12.))
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(crate::i18n::tr("footerbar.mgr.empty"))),
        );
    } else {
        card = card.children(rows).child(
            div()
                .px(px(10.))
                .py(px(6.))
                .text_size(crate::appearance::ui_size(10.))
                .text_color(rgb(t.text_faint))
                .child(SharedString::from(crate::i18n::tr("footerbar.mgr.hint"))),
        );
    }
    layer
        .child(crate::ui::overlay::stop_click(card))
        .into_any_element()
}

impl Chat {
    /// 内容管理 §2：彻底移除一条状态键——静音名单与本会话数据面双删。
    /// 勾选只管“上不上屏”，僵尸键（扩展已卸载）靠它清不出去；右键走这里。
    pub(crate) fn remove_ext_status_key(&mut self, key: String, cx: &mut gpui::Context<Chat>) {
        let mut muted = crate::services::workspace::ext_status_muted_keys();
        let before = muted.len();
        muted.retain(|m| *m != key);
        if muted.len() != before {
            crate::services::workspace::set_ext_status_muted_keys(muted);
        }
        self.rt()
            .update(cx, |r, _| r.ext_status.retain(|(k, _, _)| *k != key));
        cx.notify();
    }

    /// 内容管理 §2：切换某插件键的常驻显示（勾选互斥表 = ext_status_muted），
    /// 落盘 ui_state；菜单保持打开（勾选实时生效）。
    pub(crate) fn toggle_ext_status_muted(&mut self, key: String, cx: &mut gpui::Context<Chat>) {
        let mut muted = crate::services::workspace::ext_status_muted_keys();
        if let Some(ix) = muted.iter().position(|m| *m == key) {
            muted.remove(ix);
        } else {
            muted.push(key);
        }
        crate::services::workspace::set_ext_status_muted_keys(muted);
        cx.notify();
    }

    /// 状态项点击（034 §5.1）：命令类走与 composer 同一条发送漏斗；
    /// 设置类走既有设置页打开链路（纯 UI 跳转，不动会话状态）。
    pub(crate) fn footer_status_act(&mut self, action: StatusAction, cx: &mut gpui::Context<Chat>) {
        match action {
            StatusAction::Command(cmd) => {
                self.rt().update(cx, |r, cx| r.send_command(cmd, cx));
            }
        }
    }
}

/// 管理菜单键清单 = 当前会话活键 ∪ 静音键（字母序、去重）。
/// 静音键无条件并回是有意的：取消勾选 = 静音 = 必须仍能在菜单里重新勾上；
/// 代价是扩展卸载后静音键成僵尸常驻，靠行内右键移除（`remove_ext_status_key`）。
fn manager_keys(live: &[String], muted: &[String]) -> Vec<String> {
    let mut keys: Vec<String> = live.to_vec();
    for m in muted {
        if !keys.contains(m) {
            keys.push(m.clone());
        }
    }
    keys.sort();
    keys.dedup();
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 动作表只管可点性，不管准入：usage 可点，其余键 None（但仍会上屏）。
    #[test]
    fn action_table_is_not_admission() {
        assert!(matches!(
            action_of("usage"),
            Some(StatusAction::Command("/usage"))
        ));
        // mcp / mcp-auth / freeflow… = None = 纯文本（显示，但不可点）
        for key in ["mcp", "mcp-auth", "freeflow", "goal", ""] {
            assert_eq!(action_of(key), None, "{key} 无动作但不应被隐藏");
        }
    }

    /// 管理菜单 = 活键 ∪ 静音键：静音键必须仍可列出（否则取消勾选后再也
    /// 勾不回来），扩展卸载后的残留键同样能被右键移除。
    #[test]
    fn manager_keys_unions_live_and_muted_sorted() {
        let live = vec!["usage".to_string(), "mcp".to_string()];
        let muted = vec!["notify".to_string(), "mcp".to_string()];
        assert_eq!(manager_keys(&live, &muted), ["mcp", "notify", "usage"]);
        // 去重且不重复出现
        let dup = vec!["a".to_string()];
        assert_eq!(manager_keys(&dup, &dup), ["a"]);
    }
}
