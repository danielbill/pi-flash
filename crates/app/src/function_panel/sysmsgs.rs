//! 015 计划任务面板（DockPanel::SystemMsg，原「系统消息面板」改语义，
//! 2026-12 用户令：tab icon mail→calendar-clock、列表上方加唯一「计划任务」
//! 入口钮的操作栏；面板内代码名 SystemMsg/sysmsgs 暂不改）：左列 dock 视图。
//! 消息聚合（渠道订阅者，0.9.6 = 定时任务日志 sche_task_log），行渲染与任务页
//! 日志区同源（run_log_row：「同组件，同内容」），差异 = 汇聚**所有**
//! 任务运行日志、按时间倒序；晚于已阅线的往日消息 dim，今日消息
//! 与晚于已阅线的消息正常样式（2026-12-18 用户令）。
//! tab 红点判据见 status_bar sysmsg_tab；已阅线维护见 services/system_msgs。

use gpui::{MouseButton, div, prelude::*, px, rgb};

use std::collections::HashMap;
use std::path::PathBuf;

use crate::Chat;
use crate::appearance::theme::theme as T;
use crate::appearance::ui_size;
use crate::i18n::tr;
use crate::tasks::view::{is_today, run_log_row};
use crate::ui::WithTip;
use crate::ui::tokens::align;

use super::psp_row_slot::session_live_flags;

pub(crate) fn sysmsg_view(
    chat: &mut Chat,
    weak: gpui::WeakEntity<Chat>,
    cx: &gpui::Context<Chat>,
) -> gpui::AnyElement {
    let t = T();
    let last_close = chat.sys_msgs.last_close;
    let weak_tasks = weak.clone();
    let weak_filter = weak.clone();
    // 右组筛选钮（2026-12 用户令）：只看当日 / 所有日志两态直切，图标随
    // 当前态换（当日 = calendar-1、全部 = calendar-days），tip 同步当前态
    // （2026-12-31 用户令：原反着写）；切换即落盘（UiState.sysmsg_today_only，跨重启记住，
    // 默认所有日志）。自动隐藏同 psp 控制栏右组（autohide_icons 总开关）
    let autohide = |b: gpui::Stateful<gpui::Div>| {
        if crate::services::workspace::autohide_icons() {
            b.opacity(0.)
                .group_hover("sm-bar-reveal", |s| s.opacity(1.))
        } else {
            b
        }
    };
    let filter_btn = autohide(
        div()
            .id("sysmsg-filter")
            .h(px(crate::ui::tokens::panel_ctrl::BTN_H))
            .w(px(crate::ui::tokens::panel_ctrl::BTN_W))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::ui::tokens::radius::CARD))
            .cursor_pointer()
            .group("sm-btn")
            .text_color(rgb(t.text_dim))
            .hover(|s| s.bg(rgb(t.bg_hover)).text_color(rgb(t.text)))
            .with_tip(if chat.sys_msgs.today_only {
                "sysmsg.filter_today"
            } else {
                "sysmsg.filter_all"
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = weak_filter.update(cx, |c, cx| {
                    c.sys_msgs.today_only = !c.sys_msgs.today_only;
                    crate::services::workspace::set_sysmsg_today_only(c.sys_msgs.today_only);
                    cx.notify();
                });
            })
            .child(
                gpui::svg()
                    .path(if chat.sys_msgs.today_only {
                        "icons/calendar-1.svg"
                    } else {
                        "icons/calendar-days.svg"
                    })
                    .text_color(rgb(t.text_dim))
                    .group_hover("sm-btn", |s| s.text_color(rgb(t.text)))
                    .size(px(crate::ui::tokens::icon::MD)),
            ),
    );
    // 行数据预解析（run_log_panel 同款：结果点/开话路径/产出文件全预解析，
    // 列表闭包不借 chat）；右组筛选在预解析前过滤（只看当日 = is_today）
    let rows: Vec<(pf_context::domain::tasks::TaskRun, String, bool)> = chat
        .sys_msgs
        .items
        .iter()
        .filter(|m| !chat.sys_msgs.today_only || is_today(m.ts))
        .map(|m| {
            (
                m.run.clone(),
                m.title.clone(),
                // 已阅旧消息 → dim（015 文档口径）；今日不 dim（2026-12-18
                // 用户令：今日消息即使已阅也正常色，配合只显 hh:mm 更易辨认）
                m.ts <= last_close && !is_today(m.ts),
            )
        })
        .collect();
    let empty = rows.is_empty();

    let list: gpui::AnyElement = if empty {
        // 空态整面板居中（2026-12-31 用户令）；本面板 border=0（2026-12-17
        // 用户令）
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_size(ui_size(11.))
            .text_color(rgb(t.text_dim))
            .child(tr("sysmsg.empty"))
            .into_any_element()
    } else {
        let mut children: Vec<gpui::AnyElement> = Vec::with_capacity(rows.len());
        for (gi, (r, title, dim)) in rows.iter().enumerate() {
            let files = r
                .result_json
                .as_deref()
                .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
                .and_then(|v| v.get("files").cloned())
                .and_then(|f| f.as_array().cloned())
                .map(|arr| {
                    arr.into_iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect::<Vec<String>>()
                })
                .unwrap_or_default();
            // agent 任务行（有会话）现算活态四旗（轮在飞/押请求/后台任务/
            // 子代理），喂给 run_log_row 走会话列表状态链；脚本任务行无会
            // 话，live = None 维持结果点（2026-12 用户令：仅限 agent 任务）
            let live = r
                .session_path
                .as_deref()
                .map(|sp| session_live_flags(chat, std::path::Path::new(sp), cx));
            children.push(run_log_row(
                gi,
                "sysmsg",
                chat,
                r,
                title,
                r.session_path.as_deref().map(PathBuf::from).as_ref(),
                &files,
                *dim,
                live,
                &weak,
                t,
            ));
        }
        // 面板全高滚动（右缘常显滚动条，psp-scroll-wrap 镜像：relative
        // 包裹 + 兄弟节点）；border=0（本面板无框，2026-12-17 用户令）
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                div()
                    .id("sysmsg-scroll")
                    .w_full()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&chat.sys_msgs.scroll)
                    .children(children),
            )
            .child(crate::ui::psp_scrollbar::menu_scrollbar(
                &chat.sys_msgs.scroll,
            ))
            .into_any_element()
    };

    div()
        .id("sysmsg-panel")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(rgb(t.bg))
        // 操作栏（2026-12 用户令：psp 顶栏任务入口迁入本面板，唯一一颗
        // 「计划任务」= 打开任务页；dev-flag `auto_tasks` 关 = 不渲染，
        // §1.0 与按钮/弹窗/source 注册三处同源）。样式对齐 psp 控制栏：
        // 38px、无下 border、左缘 ICON_LINE（4+钮内边距 8）、钮盒 h30、
        // Semibold 12.5 text_soft→hover text
        .child(
            div()
                .id("sysmsg-ctrl")
                // 右组低频钮的显影组（autohide 同 psp 控制栏右组）
                .group("sm-bar-reveal")
                .w_full()
                .flex_shrink_0()
                .h(px(crate::ui::tokens::panel_ctrl::BAR_H))
                .flex()
                .items_center()
                .gap(px(crate::ui::tokens::space::SP1))
                .pl(px(crate::ui::tokens::space::SP2))
                .pr(px(align::LIST_PX))
                .when(crate::services::workspace::auto_tasks_enabled(), |d| {
                    d.child(
                        div()
                            .id("sysmsg-open-tasks")
                            .h(px(crate::ui::tokens::panel_ctrl::BTN_H))
                            .px(px(crate::ui::tokens::space::SP4))
                            .flex()
                            .items_center()
                            .gap(px(crate::ui::tokens::space::SP3))
                            .rounded(px(crate::ui::tokens::radius::CARD))
                            .cursor_pointer()
                            .group("sm-btn")
                            .text_size(ui_size(12.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_soft))
                            .hover(|s| s.bg(rgb(t.bg_hover)).text_color(rgb(t.text)))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let _ = weak_tasks.update(cx, |c, cx| c.open_tasks_page(cx));
                            })
                            .child(
                                gpui::svg()
                                    .path("icons/calendar-clock.svg")
                                    .text_color(rgb(t.text_soft))
                                    .group_hover("sm-btn", |s| s.text_color(rgb(t.text)))
                                    .size(px(crate::ui::tokens::icon::LG)),
                            )
                            .child(tr("task.entry")),
                    )
                })
                // 右组：筛选钮（弹栏同款右缘对齐，flex_1 撑开后贴 LIST_PX）
                .child(div().flex_1())
                .child(filter_btn),
        )
        // 无标题行（2026-12-17 用户令：面板名不占行，列表即面板）；左右
        // 两侧 padding 缩至 5px
        .child(
            div()
                .mx(px(5.))
                .mb(px(12.))
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(list),
        )
        .into_any_element()
}

/// 渠道载荷标题表（tasks_refresh 对账喂给聚合盒；def 已删回落 def_id）。
pub(crate) fn task_titles(defs: &[crate::tasks::DefRow]) -> HashMap<String, String> {
    defs.iter()
        .map(|d| (d.def.id.clone(), d.def.title.clone()))
        .collect()
}
