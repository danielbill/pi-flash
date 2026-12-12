//! 015 系统消息面板（DockPanel::SystemMsg）：左列 dock 视图。消息聚合
//! （渠道订阅者，0.9.6 = 定时任务日志 sche_task_log），行渲染与任务页
//! 日志区同源（run_log_row：「同组件，同内容」），差异 = 汇聚**所有**
//! 任务运行日志、按时间倒序；晚于已阅线的消息正常样式，旧消息 dim。
//! tab 红点判据见 status_bar sysmsg_tab；已阅线维护见 services/system_msgs。

use gpui::{SharedString, div, prelude::*, px, rgb};

use std::collections::HashMap;
use std::path::PathBuf;

use crate::Chat;
use crate::appearance::theme::theme as T;
use crate::appearance::ui_size;
use crate::i18n::tr;
use crate::tasks::view::run_log_row;

pub(crate) fn sysmsg_view(chat: &mut Chat, weak: gpui::WeakEntity<Chat>) -> gpui::AnyElement {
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
                m.ts <= last_close, // 已阅旧消息 → dim（015 文档口径）
            )
        })
        .collect();
    let count = rows.len().to_string();
    let empty = rows.is_empty();

    let list: gpui::AnyElement = if empty {
        // 空态（任务日志区空壳同款：44px + 壳样式）
        div()
            .h(px(44.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(t.border))
            .overflow_hidden()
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
            children.push(run_log_row(
                gi,
                "sysmsg",
                r,
                title,
                r.session_path.as_deref().map(PathBuf::from).as_ref(),
                &files,
                *dim,
                &weak,
                t,
            ));
        }
        // 壳同款（rounded 6 + 1px 边框）+ 面板全高滚动（右缘常显滚动条，
        // psp-scroll-wrap 镜像：relative 包裹 + 兄弟节点）
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(t.border))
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
        // 标题：系统消息 + 数量（任务日志标题同形制：不加粗不变色分区标题，
        // 两 child 同色）
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(crate::ui::tokens::space::SP2))
                .px(px(15.))
                .pt(px(10.))
                .pb(px(6.))
                .child(
                    div()
                        .text_size(ui_size(12.))
                        .text_color(rgb(t.text))
                        .child(tr("sysmsg.title").to_string()),
                )
                .child(
                    div()
                        .text_size(ui_size(12.))
                        .text_color(rgb(t.text))
                        .child(SharedString::from(count)),
                ),
        )
        .child(
            div()
                .mx(px(15.))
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
