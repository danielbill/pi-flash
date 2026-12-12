//! 定制消息面板（095-2，2026-12-12 用户令）：系统提示词面板的第二页 tab。
//!
//! 「定制消息」= transcript 里所有 `role:"custom"` 条目（pi.sendMessage /
//! before_agent_start message 落盘形态 + compaction 信封），含被 transcript
//! 三路径滤出不渲染的 agent-only 消息（task-completion / pf-plan-context…）
//! ——本面板是它们唯一的人的可见面。
//!
//! **pf-running-tasks 不入列（2026-12-12 用户裁决「这是状态区，不是消息区，
//! 不要添油加醋」）**：任务状态快照消息已整体下线（095-2 决策 #16），历史
//! 会话残留的条目在此同样滤除；任务生命周期由事件链承载（派发回执 +
//! task-completion 终态必达通知），面板只收真消息。
//!
//! 数据面 = `pi_link::sessions::read_custom_messages` 后台扫盘（打开 tab /
//! 会话文件变化时），120ms 泵 mtime 门控重扫（tasks/agent/index.rs）。

use gpui::{SharedString, div, prelude::*, px, relative, rgb};

use super::empty_state;
use crate::Chat;
use crate::appearance::theme::Theme;
use crate::i18n::tr;

pub(super) fn custom_msgs_panel(chat: &Chat, t: &Theme) -> gpui::AnyElement {
    let scanning = chat.aux.custom_msgs_scanning;
    // pf-running-tasks 状态快照不入列（决策 #16：状态区内容不混消息区；
    // 历史会话残留同样滤除）
    let msgs: Vec<_> = chat
        .aux
        .custom_msgs
        .iter()
        .filter(|m| m.custom_type != crate::session::messages::RUNNING_TASKS_CUSTOM)
        .collect();
    let empty = msgs.is_empty();
    // psp 同款外层：flex_1 + min_w_0 撑满 body 弹性区（缺 flex_1 = 收缩到
    // 内容宽，2026-12-12 用户指出「消息面板不是全宽」的根因）
    let mut col = div().flex_1().min_w_0().min_h_0().flex().flex_col();

    // —— 定制消息倒序列表（最新在最上）——
    let mut list = div().flex().flex_col();
    if empty {
        let empty_text = if scanning {
            "…".to_string()
        } else {
            tr("session.custom_msgs_empty").to_string()
        };
        list = list.child(empty_state(&empty_text, t, true));
    } else {
        for rec in msgs.iter().rev() {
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
fn msg_row(rec: &pi_link::sessions::CustomMsgEntry, t: &Theme) -> gpui::AnyElement {
    let stamp = rec
        .timestamp
        .as_deref()
        // ISO 8601 前 19 位 = "YYYY-MM-DDTHH:MM:SS"，T 换空格；其余原样
        .map(|s| {
            if s.len() >= 19 && s.as_bytes()[10] == b'T' {
                format!("{} {}", &s[..10], &s[11..19])
            } else {
                s.chars().take(24).collect()
            }
        })
        .unwrap_or_else(|| "—".to_string());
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
