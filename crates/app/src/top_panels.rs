//! 系统提示词 / 工具定义 两个面板 —— **直接复用设置弹窗那套窗体**
//! （`ui::overlay::big_card`：0.7×0.98 大卡片 + chrome 顶条 + ×；外面那层
//! 遮挡/外点/ESC 由 `ui::overlay::layer` 保证）。
//!
//! 内容逐条对齐 pi-web 组件：
//! - [`system_prompt_panel`] ← components/SystemPromptPanel.tsx
//! - [`tool_definitions_panel`] ← components/ToolDefinitionsPanel.tsx
//!   （左侧工具列表走大卡片的 nav 位，与设置弹窗左导航同款）
//!
//! 数据同源：pi 0.86+ 把系统提示词与工具声明写进 transcript 的 system 消息，
//! runtime 在 get_messages 时用 `pi_link::transcript::transcript_system` replay
//! （pi-ai transcript.js 的读法，pi-web 的 `state.systemPrompt` 也是这份重放）。
//!
//! 历史上这里曾是一幅「topbar 下方半屏面板」（pi-web activeTopPanel 的位置），
//! 用户口径改为复用设置弹窗窗体后删除——不要再自造窗体。

use gpui::{App, SharedString, div, prelude::*, px, rgb};

use crate::Chat;
use crate::TopPanel;
use crate::appearance::theme::Theme;
use crate::i18n::tr;

/// ⋯ 菜单入口：把两个面画进设置弹窗同款窗体（遮挡/外点/ESC = 浮层基座）。
pub(crate) fn session_info_dialog(
    kind: TopPanel,
    chat: &Chat,
    weak: &gpui::WeakEntity<Chat>,
    t: &Theme,
    cx: &App,
) -> gpui::AnyElement {
    // 031-1 面板口径（2026-12-05）：present_plan 只在计划模式开时出现。
    // sys.tools 是 transcript 重放的声明态——历史会话在计划态运行过会留
    // toolsAdded 残留；transcript 不改写（磁盘是事实），展示侧过滤
    // （mode::hide_plan_tool_when_off，计划开 = 无操作）。
    let (mut sys, plan_on) = {
        let rt = chat.rt();
        (rt.read(cx).sys.clone(), rt.read(cx).plan_enabled)
    };
    crate::mode::hide_plan_tool_when_off(&mut sys, plan_on);
    let title = match kind {
        TopPanel::System => tr("session.system_prompt"),
        TopPanel::Tools => tr("system_prompt.tool_definitions"),
    };
    // 左导航位：工具面板放工具名列表；系统提示词面板放两页 tab（2026-12-12
    // 用户令：定制消息从系统提示词视图分离——两类消息不混一页）
    let nav = match kind {
        TopPanel::System => Some(sysprompt_nav(chat, weak, t)),
        TopPanel::Tools => Some(tool_list(
            chat,
            weak,
            sys.as_ref().map(|s| s.tools.as_slice()),
            t,
        )),
    };
    let body = match kind {
        TopPanel::System => match chat.aux.sysprompt_tab {
            1 => custom_msgs_panel(chat, t, cx),
            _ => system_prompt_panel(sys.as_ref(), chat, weak, &chat.aux.sysprompt_scroll, t),
        },
        TopPanel::Tools => tool_detail(
            selected_tool(chat, sys.as_ref().map(|s| s.tools.as_slice())),
            sys.as_ref().map(|s| s.tools.as_slice()),
            t,
        ),
    };

    let weak_dismiss = weak.clone();
    let dismiss = move |_w: &mut gpui::Window, cx: &mut gpui::App| {
        let _ = weak_dismiss.update(cx, |c, cx| {
            c.dlg.dialog = None;
            cx.notify();
        });
    };
    crate::ui::overlay::layer(true, Some(&chat.dlg.dialog_focus), dismiss.clone())
        .flex()
        .items_center()
        .justify_center()
        .child(crate::ui::overlay::big_card(&title, nav, body, t, dismiss))
        .into_any_element()
}

/// 设置弹窗左导航容器壳（tools.rs tool_list / sysprompt_nav 共用）：
/// 宽 200、nav 底色、左下角倒角（贴弹窗左下角，同自己倒角）。
/// ui-raw: ok —— 弹窗左导航槽位规格（tools.rs 存量同款链抽出），
/// 尺寸已在 UI 组件规范 §10 登记（w200/nav 底/rounded_bl 10/p8）。
fn dialog_nav_shell(t: &Theme) -> gpui::Div {
    div()
        .w(px(200.))
        .flex_shrink_0()
        .bg(rgb(t.nav))
        .rounded_bl(px(10.))
        .border_r_1()
        .border_color(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x66)))
        .flex()
        .flex_col()
        .p(px(8.))
}

/// 系统提示词面板左导航 = 两页 tab（工具面板左列表同款行样式：
/// border_l_2 accent 高亮 + bg_selected；点击切 aux.sysprompt_tab，
/// 切到「定制消息」页触发一次后台扫盘）。
fn sysprompt_nav(chat: &Chat, weak: &gpui::WeakEntity<Chat>, t: &Theme) -> gpui::AnyElement {
    let active_tab = chat.aux.sysprompt_tab;
    let mut col = dialog_nav_shell(t);
    for (ix, label) in [
        (0u8, tr("session.system_prompt")),
        (1, tr("session.tab_custom_msgs")),
    ] {
        let active = active_tab == ix;
        let weak = weak.clone();
        col = col.child(
            div()
                .id(SharedString::from(format!("sysprompt-tab-{ix}")))
                .flex()
                .items_center()
                .px(px(crate::ui::tokens::space::SP5))
                .mb(px(crate::ui::tokens::dialog::NAV_ROW_MB))
                .py(px(crate::ui::tokens::dialog::NAV_ROW_PY))
                .border_l_2()
                .border_color(if active {
                    rgb(t.accent)
                } else {
                    gpui::rgba(0x00000000)
                })
                .rounded(px(crate::ui::tokens::radius::CARD))
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(if active { t.text } else { t.text_muted }))
                .when(active, |d| {
                    d.bg(rgb(t.bg_selected))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .cursor_pointer()
                .hover(|s| s.bg(rgb(t.bg_hover)).text_color(rgb(t.text)))
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    let _ = weak.update(cx, |c, cx| {
                        c.sysprompt_set_tab(ix, cx);
                    });
                })
                .child(SharedString::from(label.to_string())),
        );
    }
    col.into_any_element()
}

/// 当前选中的工具：`tool_sel` 命中就用它，否则回落分组排序后的全局首项
/// （= 列表展示首行，pi-web ToolDefinitionsPanel 的 selectedToolName ??
/// activeTools[0] 同义；排序口径同 `grouped_tools`）。
fn selected_tool<'a>(
    chat: &Chat,
    tools: Option<&'a [pi_link::transcript::ToolDecl]>,
) -> Option<&'a pi_link::transcript::ToolDecl> {
    chat.aux
        .tool_sel
        .as_deref()
        .and_then(|name| tools.and_then(|list| list.iter().find(|t| t.name == name)))
        .or_else(|| tools.and_then(pi_link::transcript::grouped_first))
}

/// 空态/未加载态文案（pi-web `.system-prompt-empty` / `.tool-definitions-empty`：
/// 12px、斜体、muted；`padded` = 列表里的 14px/12px 内边距）。
fn empty_state(text: &str, t: &Theme, padded: bool) -> gpui::AnyElement {
    let mut el = div()
        .text_size(crate::appearance::ui_size(12.))
        .text_color(rgb(t.text_muted))
        .italic()
        .child(SharedString::from(text.to_string()));
    el = if padded {
        el.px(px(12.)).py(px(14.))
    } else {
        el.py(px(10.))
    };
    el.into_any_element()
}

mod custom_msgs;
mod system_prompt;
mod tools;

use self::custom_msgs::custom_msgs_panel;
use self::system_prompt::system_prompt_panel;
use self::tools::{tool_detail, tool_list};

pub(crate) use system_prompt::bucket_label;
