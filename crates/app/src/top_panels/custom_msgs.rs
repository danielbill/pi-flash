//! 定制消息面板（095-2，2026-12-12 用户令）：系统提示词面板的第二页 tab。
//!
//! 「定制消息」= transcript 里所有 `role:"custom"` 条目（pi.sendMessage /
//! before_agent_start message 落盘形态 + compaction 信封），含被 transcript
//! 三路径滤出不渲染的 agent-only 消息（pf-running-tasks / task-completion /
//! pf-plan-context…）——本面板是它们唯一的人的可见面。
//!
//! 结构：顶部「运行中任务（实况）」块（2026-12-10 用户拍板的实况语义，
//! 从 system_prompt.rs 的 running_tasks 桶迁入——那是模型通道的投影，与本
//! 面板的消息流是两类东西，不混系统提示词视图）+ 下方倒序消息列表。
//! 数据面 = `pi_link::sessions::read_custom_messages` 后台扫盘（打开 tab /
//! 会话文件变化时），120ms 泵 mtime 门控重扫（tasks/agent/index.rs）。

use gpui::{SharedString, div, prelude::*, px, relative, rgb};

use super::empty_state;
use crate::Chat;
use crate::appearance::theme::Theme;
use crate::i18n::tr;

pub(super) fn custom_msgs_panel(chat: &Chat, t: &Theme, cx: &gpui::App) -> gpui::AnyElement {
    let scanning = chat.aux.custom_msgs_scanning;
    let empty = chat.aux.custom_msgs.is_empty();
    let mut col = div().flex().flex_col();

    // —— 顶部：运行中任务实况（tool call 频率刷新，120ms 泵行变化 notify）——
    let live = running_tasks_live_text(chat, cx);
    let live_color =
        crate::appearance::theme::bucket_color(pi_link::transcript::SystemBucket::Plugins);
    col = col
        .child(
            div().px(px(30.)).pt(px(14.)).child(
                div()
                    .text_size(crate::appearance::ui_size(11.))
                    .text_color(rgb(t.text_muted))
                    .child(SharedString::from(
                        tr("session.custom_msgs_live").to_string(),
                    )),
            ),
        )
        .child(
            div()
                .mx(px(30.))
                .mt(px(4.))
                .rounded(px(4.))
                .bg(gpui::rgba((live_color << 8) | 0x26))
                .px(px(8.))
                .py(px(5.))
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_size(crate::appearance::ui_size(12.))
                .line_height(relative(1.6))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(live)),
        );

    // —— 下方：定制消息倒序列表（最新在最上，与实况块呼应）——
    let mut list = div().flex().flex_col();
    if empty {
        let empty_text = if scanning {
            "…".to_string()
        } else {
            tr("session.custom_msgs_empty").to_string()
        };
        list = list.child(empty_state(&empty_text, t, true));
    } else {
        for rec in chat.aux.custom_msgs.iter().rev() {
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

// ---------------------------------------------------------------------------
// 运行中任务实况（自 system_prompt.rs 迁入；函数本体与注释不动，只换落点）
// ---------------------------------------------------------------------------

/// `<running_tasks>` 的实况投影（2026-12-10 用户令）：bash 组 = 095-1 台账
/// 投影（`AgentTaskIndex`，程序派生属主），subagent 组 = 活跃 runtime 内存
/// 账本。格式与状态消息 `renderRunningTasksMessage` 同构：组 tag 2 空格缩进、
/// 行 4 空格、单空格分隔、组内 startedAt 升序、空组整体省略、全空 `(none)`。
/// startedAt 注入暂时不用（2026-12-10 用户拍板）：新格式 taskId 自带
/// yymmddhhmmss 开始时刻，子代理行无时间决策场景；恢复点见下方注释行。
/// **注意语义差**：状态消息是模型视角（变更驱动：集合变化才注入，轮首
/// 快照），本块是实况（tool call 频率）——run 中途派/收的任务面板先见、
/// 模型下一轮轮首才见。
fn running_tasks_live_text(chat: &Chat, cx: &gpui::App) -> String {
    // bash 组：只取运行中（台账投影含历史，实况口径只要 running）
    let mut bash_rows: Vec<(String, i64, String)> = chat
        .agent_tasks
        .rows()
        .into_iter()
        .filter(|r| r.status.is_running())
        .map(|r| (r.task_id, r.started_at, r.command))
        .collect();
    bash_rows.sort_by_key(|(_, started, _)| *started);
    // subagent 组：活跃 runtime 内存账本（childId 缺省回退 callId——未 ack
    // 的在途派发也有行，与「实况」语义一致）
    let mut sub_rows: Vec<(String, i64, String)> = chat
        .rt()
        .read(cx)
        .subagents
        .records()
        .filter(|(_, rec)| matches!(rec.status, crate::session::runtime::ChildStatus::Running))
        .map(|(call_id, rec)| {
            let head = match (
                rec.label.as_deref().map(str::trim),
                rec.profile.as_deref().map(str::trim),
            ) {
                (Some(l), Some(p)) if !l.is_empty() && !p.is_empty() => format!("[{l}] {p}"),
                (Some(l), _) if !l.is_empty() => format!("[{l}]"),
                (None, Some(p)) if !p.is_empty() => p.to_string(),
                _ => "subagent".to_string(),
            };
            (
                rec.child_id.clone().unwrap_or_else(|| call_id.to_string()),
                rec.started_at_ms,
                head,
            )
        })
        .collect();
    sub_rows.sort_by_key(|(_, started, _)| *started);

    if bash_rows.is_empty() && sub_rows.is_empty() {
        return "<running_tasks>\n(none)\n</running_tasks>".to_string();
    }
    let mut out = String::from("<running_tasks>");
    if !bash_rows.is_empty() {
        out.push_str("\n  <bash>");
        for (id, _started, cmd) in bash_rows {
            // startedAt 注入暂时不用（2026-12-10 用户拍板，恢复时取消注释）：
            // out.push_str(&format!("\n    {} {} {}", id, stamp_mmdd_hm(_started), clip_cmd(&cmd)));
            out.push_str(&format!("\n    {} {}", id, clip_cmd(&cmd)));
        }
        out.push_str("\n  </bash>");
    }
    if !sub_rows.is_empty() {
        out.push_str("\n  <subagent>");
        for (child, _started, head) in sub_rows {
            // startedAt 注入暂时不用（2026-12-10 用户拍板，恢复时取消注释）：
            // out.push_str(&format!("\n    {} {} {}", child, stamp_mmdd_hm(_started), head));
            out.push_str(&format!("\n    {} {}", child, head));
        }
        out.push_str("\n  </subagent>");
    }
    out.push_str("\n</running_tasks>");
    out
}

/// 命令摘要：连续空白折一空格，>50 字取前 47 + `…`（与节 `clipSummary` 同口径）
fn clip_cmd(text: &str) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 50 {
        let head: String = one.chars().take(47).collect();
        format!("{head}…")
    } else {
        one
    }
}
