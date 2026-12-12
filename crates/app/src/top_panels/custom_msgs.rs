//! 定制消息面板（095-2，2026-12-12 用户令）：系统提示词面板的第二页 tab。
//!
//! 「定制消息」= **agent 实际看到的上下文快照** —— leaf 链上会被
//! `convertToLlm`（pi messages.js）送进 LLM 请求的三类非标消息：
//! `custom`（pi.sendMessage / before_agent_start，含被 transcript 三路径
//! 滤出不渲染的 internal/agent-only：pf-plan-context / pf-running-tasks /
//! task-completion…）/ `compactionSummary` / `branchSummary`。本面板是
//! agent-only 消息唯一的人的可见面。
//!
//! 数据面 = **拦截器**（2026-12-12 用户令：不做扫盘流水）：三臂在各自
//! 滤除点之前铸 `CustomMsgRec` 进 `rt.custom_msgs` ——
//! - live：`stream.rs on_message_start` 事件到达即收
//! - 快照：`get_messages` 响应整表重建（`ingest.rs ingest_message` 入口，
//!   compaction/分支切换自动折叠跟随，与模型上下文严格一致）
//! - 回灌：磁盘链重建（leaf-repair / 观察窗 / tail 预渲染）
//! 列表倒序（最新在上），每条 = 时间 + customType + 仅模型徽标 + 正文全文。
//!
//! 顶部不设「实况」块（2026-12-12 用户令：常驻 `(none)` 浪费注意力，且与
//! 列表里的快照重复）。

use gpui::{App, SharedString, div, prelude::*, px, relative, rgb};

use super::empty_state;
use crate::Chat;
use crate::appearance::theme::Theme;
use crate::i18n::tr;

pub(super) fn custom_msgs_panel(chat: &Chat, t: &Theme, cx: &App) -> gpui::AnyElement {
    let recs = chat.rt().read(cx).custom_msgs.clone();
    let empty = recs.is_empty();
    // psp 同款外层：flex_1 + min_w_0 撑满 body 弹性区（缺 flex_1 = 收缩到
    // 内容宽，2026-12-12 用户指出「消息面板不是全宽」的根因）
    let col = div().flex_1().min_w_0().min_h_0().flex().flex_col();

    let mut list = div().flex().flex_col();
    if empty {
        list = list.child(empty_state(
            &tr("session.custom_msgs_empty").to_string(),
            t,
            true,
        ));
    } else {
        for rec in recs.iter().rev() {
            list = list.child(msg_row(rec, t));
        }
    }

    // 滚动条只属于滚动区（psp 同款结构：relative 包裹 + 滚动条绝对贴右缘）
    col.child(
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("custom-msgs-scroll")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&chat.aux.custom_msgs_scroll)
                    .pt(px(10.))
                    .pb(px(30.))
                    .px(px(30.))
                    .child(list),
            )
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .bottom(px(2.))
                    .right(px(0.))
                    .w(px(10.))
                    .child(crate::ui::psp_scrollbar::menu_scrollbar(
                        &chat.aux.custom_msgs_scroll,
                    )),
            ),
    )
    .into_any_element()
}

/// 单条消息：头行（时间 + customType + 仅模型徽标）+ 正文全文。
fn msg_row(rec: &crate::session::messages::CustomMsgRec, t: &Theme) -> gpui::AnyElement {
    let stamp = rec.ts.map(fmt_stamp).unwrap_or_else(|| "—".to_string());
    let color = crate::appearance::theme::bucket_color(pi_link::transcript::SystemBucket::Plugins);
    let mut head = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(stamp)),
        )
        .child(
            div()
                .text_size(crate::appearance::ui_size(11.))
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_color(rgb(t.accent))
                .child(SharedString::from(rec.custom_type.clone())),
        );
    if !rec.display {
        head = head.child(
            div()
                .rounded(px(3.))
                .px(px(4.))
                .py(px(1.))
                .text_size(crate::appearance::ui_size(10.))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(
                    tr("session.custom_msgs_hidden").to_string(),
                )),
        );
    }
    div()
        .w_full()
        .rounded(px(4.))
        .bg(gpui::rgba((color << 8) | 0x26))
        .px(px(8.))
        .py(px(5.))
        .mb(px(10.))
        .child(head)
        .child(
            div()
                .mt(px(2.))
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_size(crate::appearance::ui_size(12.))
                .line_height(relative(1.6))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(rec.content.clone())),
        )
        .into_any_element()
}

/// epoch ms → 本地 "MM-dd HH:mm:ss"（跨年补年份；None 由调用方给 "—"）。
fn fmt_stamp(ms: i64) -> String {
    use chrono::{Datelike, TimeZone};
    match chrono::Local.timestamp_millis_opt(ms) {
        chrono::LocalResult::Single(t) => {
            if t.year() == chrono::Local::now().year() {
                t.format("%m-%d %H:%M:%S").to_string()
            } else {
                t.format("%Y-%m-%d %H:%M:%S").to_string()
            }
        }
        _ => "—".to_string(),
    }
}
