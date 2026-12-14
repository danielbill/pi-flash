//! 015 系统消息面板（DockPanel::SystemMsg）：左列 dock 视图。消息聚合
//! （渠道订阅者，0.9.6 = 定时任务日志 sche_task_log），行渲染与任务页
//! 日志区同源（run_log_row：「同组件，同内容」），差异 = 汇聚**所有**
//! 任务运行日志、按时间倒序；晚于已阅线的往日消息 dim，今日消息
//! 与晚于已阅线的消息正常样式（2026-12-18 用户令）。
//! tab 红点判据见 status_bar sysmsg_tab；已阅线维护见 services/system_msgs。

use gpui::{div, prelude::*, px, rgb};

use std::collections::HashMap;
use std::path::PathBuf;

use crate::Chat;
use crate::appearance::theme::theme as T;
use crate::appearance::ui_size;
use crate::i18n::tr;
use crate::tasks::view::{is_today, run_log_row};

use super::psp_row_slot::session_live_flags;

pub(crate) fn sysmsg_view(
    chat: &mut Chat,
    weak: gpui::WeakEntity<Chat>,
    cx: &gpui::Context<Chat>,
) -> gpui::AnyElement {
    let t = T();
    let last_close = chat.sys_msgs.last_close;
    // 行数据预解析（run_log_panel 同款：结果点/开话路径/产出文件全预解析，
    // 列表闭包不借 chat）
    let rows: Vec<(pf_context::domain::tasks::TaskRun, String, bool)> = chat
        .sys_msgs
        .items
        .iter()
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
        // 空态（任务日志区空壳同款：44px；本面板 border=0，2026-12-17
        // 用户令）
        div()
            .h(px(44.))
            .flex()
            .items_center()
            .px(px(12.))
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
