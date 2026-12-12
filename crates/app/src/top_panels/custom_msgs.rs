//! 定制消息面板（095-2，2026-12-12 用户令）：系统提示词面板的第二页 tab。
//!
//! **只显示 agent 看到的信息**（决策 #17，2026-12-12 用户令「面板上不是 agent
//! 看到的信息都去掉」）：数据面 = pf-taskrunner `context_with_system` 钩子
//! dump 的模型上下文（`pi_link::sessions::ContextView`）——runner.js 请求期
//! 变换的最后一步，`context` 处理器 keep-latest 滤旧已跑完，这里的消息集合
//! 就是发给 provider 的最终集合。面板列出其中全部 `role:"custom"` 条目
//! （pf-running-tasks / task-completion / pf-plan-context…），每条带在最终
//! 集合里的下标；模型没收到的旧快照不会出现（会话落盘流水口径已废除——
//! 那是「曾经存在过什么」，不是「模型收到什么」）。
//!
//! dump 每次请求原子覆盖（永远只有最新一份），文件几 KB，面板打开即读；
//! 120ms 泵 mtime 门控重读（tasks/agent/index.rs）。

use gpui::{SharedString, div, prelude::*, px, relative, rgb};

use super::empty_state;
use crate::Chat;
use crate::appearance::theme::Theme;
use crate::i18n::tr;

pub(super) fn custom_msgs_panel(chat: &Chat, t: &Theme) -> gpui::AnyElement {
    let scanning = chat.aux.custom_msgs_scanning;
    let view = chat.aux.custom_msgs.as_ref();
    let empty = view.map(|v| v.entries.is_empty()).unwrap_or(true);
    // psp 同款外层：flex_1 + min_w_0 撑满 body 弹性区（缺 flex_1 = 收缩到内容宽）
    let col = div().flex_1().min_w_0().min_h_0().flex().flex_col();

    let mut list = div().flex().flex_col();
    if empty {
        let empty_text = if scanning {
            "…".to_string()
        } else if view.is_none() {
            tr("session.custom_msgs_no_request").to_string()
        } else {
            tr("session.custom_msgs_empty").to_string()
        };
        list = list.child(empty_state(&empty_text, t, true));
    } else {
        let v = view.unwrap_or_else(|| unreachable!("empty=false 蕴含 view=Some"));
        // 帧头：最近请求时刻 + 模型消息总数（定位用：下面每条的下标以它为分母）
        list = list.child(frame_head(&v.ts, v.total, v.entries.len(), t));
        for rec in v.entries.iter().rev() {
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

/// 帧头：`最近请求 HH:MM:SS · 模型消息 N 条 · 定制 M 条`（小字一行）。
fn frame_head(ts: &Option<String>, total: usize, custom: usize, t: &Theme) -> gpui::AnyElement {
    let stamp = ts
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
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .mb(px(8.))
        .child(
            div()
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(
                    tr("session.custom_msgs_head").to_string(),
                )),
        )
        .child(
            div()
                .text_size(crate::appearance::ui_size(11.))
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(format!("{stamp} · {total} / {custom}"))),
        )
        .into_any_element()
}

/// 单条消息：头行（最终集合下标 + customType + 仅模型徽标）+ 正文全文。
fn msg_row(rec: &pi_link::sessions::ContextViewEntry, t: &Theme) -> gpui::AnyElement {
    let color = crate::appearance::theme::bucket_color(pi_link::transcript::SystemBucket::Plugins);
    let mut head = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .text_size(crate::appearance::ui_size(11.))
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(format!("#{}", rec.idx))),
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
