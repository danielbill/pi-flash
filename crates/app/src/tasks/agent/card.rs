//! 完成卡片（095-1 §8.2「消息流系统卡」）：`[PF 事件|task.settled|…]` 注入
//! 消息在消息流里渲染成一张紧凑卡，而不是一条像用户输入的气泡。
//!
//! 为什么按文本识别而不是新消息类型：注入走的是 090 护栏的普通 `Prompt`
//! 通路（唯一注入通路，不新开特权路径），落到 transcript 里就是一条 user
//! 消息。前缀是 PF 自己写的（用户不可能手打出一致的整行），识别成本最低、
//! 对 pi 零协议改动。**只有整条消息每行都是事件行时才换卡片**——混进用户
//! 文本就按原样渲染，绝不吞内容。

use gpui::prelude::*;
use gpui::{AnyElement, SharedString, div, px, rgb};

use crate::appearance::theme::{self, Theme};
use crate::services::format::fmt_duration_ms;
use crate::ui::kit::SingleLine;
use crate::ui::tokens::space;

/// 注入文本前缀（与 [`crate::services::eventbus::Envelope::wake_text`] 同源）
const PREFIX: &str = "[PF 事件|";

/// 一条事件行（`[PF 事件|kind|event_id] detail`）
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EventLine {
    pub kind: String,
    pub event_id: String,
    pub detail: String,
}

/// 解析整条消息：每行都必须是事件行，否则 `None`（原样渲染）。
pub(crate) fn parse_event_text(text: &str) -> Option<Vec<EventLine>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let rest = line.strip_prefix(PREFIX)?;
        let (kind, rest) = rest.split_once('|')?;
        let (event_id, detail) = rest.split_once(']')?;
        out.push(EventLine {
            kind: kind.to_string(),
            event_id: event_id.to_string(),
            detail: detail.trim().to_string(),
        });
    }
    (!out.is_empty()).then_some(out)
}

/// 一条任务事件摘要（`detail = task:<id> <status> [exit=N] [Xs] [output=path]`）
struct TaskSummary {
    task_id: String,
    status: String,
    duration_ms: Option<i64>,
    output: Option<String>,
}

fn parse_task_detail(detail: &str) -> Option<TaskSummary> {
    let rest = detail.strip_prefix("task:")?;
    let mut it = rest.split_whitespace();
    let task_id = it.next()?.to_string();
    let status = it.next().unwrap_or("").to_string();
    let mut duration_ms = None;
    let mut output = None;
    for tok in it {
        if let Some(secs) = tok.strip_suffix('s').and_then(|s| s.parse::<f64>().ok()) {
            duration_ms = Some((secs * 1000.0) as i64);
        } else if let Some(p) = tok.strip_prefix("output=") {
            output = Some(p.to_string());
        }
    }
    Some(TaskSummary {
        task_id,
        status,
        duration_ms,
        output,
    })
}

/// 卡片标题（按终态分档；不认识的状态按完成处理）
fn title_for(kind: &str, status: &str) -> String {
    if kind != "task.settled" {
        return crate::i18n::tr("agent_task.card.event").to_string();
    }
    let key = match status {
        "failed" => "agent_task.card.failed",
        "killed" => "agent_task.card.killed",
        "lost" => "agent_task.card.lost",
        "cancelled" | "stopped" => "agent_task.card.stopped",
        _ => "agent_task.card.completed",
    };
    crate::i18n::tr(key).to_string()
}

fn status_color(status: &str, t: &Theme) -> u32 {
    match status {
        "completed" => theme::NOTICE,
        "failed" => t.danger,
        "killed" | "lost" => theme::WARN,
        _ => t.text_dim,
    }
}

fn status_icon(status: &str) -> &'static str {
    match status {
        "completed" => "check",
        "failed" | "killed" | "lost" => "x",
        _ => "stop",
    }
}

/// 渲染事件卡；`None` = 不是 PF 事件消息，调用方走常规用户气泡。
pub(crate) fn event_card(text: &str, weak: &gpui::WeakEntity<crate::Chat>) -> Option<AnyElement> {
    let t: &'static Theme = theme::theme();
    let lines = parse_event_text(text)?;
    // 只接管任务事件；其它源（如 S1 广播）保持原样，等有专属卡片再说
    if !lines.iter().any(|l| l.kind.starts_with("task.")) {
        return None;
    }
    let first = lines[0].clone();
    let task = parse_task_detail(&first.detail);
    let status = task.as_ref().map(|s| s.status.as_str()).unwrap_or("");
    let color = status_color(status, t);

    let header = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(crate::ui::icon(status_icon(status), 13., color))
        .child(
            div()
                .text_size(crate::appearance::ui_size(11.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(t.text))
                .child(SharedString::from(title_for(&first.kind, status))),
        )
        .children(task.as_ref().map(|s| {
            div()
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(format!("#{}", s.task_id)))
        }))
        .children(task.as_ref().and_then(|s| s.duration_ms).map(|ms| {
            div()
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(fmt_duration_ms(ms)))
        }));

    let output_row = task.as_ref().and_then(|s| s.output.clone()).map(|path| {
        let weak = weak.clone();
        let shown = path.clone();
        div()
            .id(SharedString::from(format!(
                "agent-task-out-{}",
                first.event_id
            )))
            .mt(px(space::SP2))
            .flex()
            .items_center()
            .gap(px(space::SP2))
            .cursor_pointer()
            .text_size(crate::appearance::ui_size(10.5))
            .text_color(rgb(t.text_dim))
            .hover(|s| s.text_color(rgb(t.accent)))
            .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                let p = std::path::PathBuf::from(&path);
                let _ = weak.update(cx, |_c, _cx| {
                    crate::services::shell_open::reveal_in_explorer(&p);
                });
            })
            .child(crate::ui::icon("folder-input", 11., t.text_dim))
            .child(
                div()
                    .min_w_0()
                    .single_line()
                    .child(SharedString::from(shown)),
            )
    });

    let more = (lines.len() > 1).then(|| {
        div()
            .mt(px(3.))
            .text_size(crate::appearance::ui_size(10.5))
            .text_color(rgb(t.text_dim))
            .child(SharedString::from(crate::i18n::tf(
                "agent_task.card.more",
                &[("n", (lines.len() - 1).to_string())],
            )))
    });

    Some(
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .px(px(10.))
                    .py(px(7.))
                    .min_w(px(220.))
                    .max_w(px(520.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(t.border))
                    .bg(rgb(t.bg_panel))
                    .child(header)
                    .children(output_row)
                    .children(more),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_and_batched_event_lines() {
        let one = parse_event_text(
            "[PF 事件|task.settled|s7.task_file:t1:3] task:t1 completed exit=0 12.0s output=/o/t1.out",
        )
        .unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].kind, "task.settled");
        assert_eq!(one[0].event_id, "s7.task_file:t1:3");

        let two = parse_event_text(concat!(
            "[PF 事件|task.started|s7.task_file:t1:1] task:t1\n",
            "[PF 事件|task.settled|s7.task_file:t1:3] task:t1 completed 3.0s\n",
        ))
        .unwrap();
        assert_eq!(two.len(), 2);
    }

    #[test]
    fn mixed_user_text_is_never_swallowed() {
        assert!(parse_event_text("你好\n[PF 事件|task.settled|e] task:t1 completed").is_none());
        assert!(parse_event_text("普通消息").is_none());
        assert!(parse_event_text("").is_none());
    }

    #[test]
    fn detail_parses_status_duration_output() {
        let s = parse_task_detail("task:t1 completed exit=0 12.5s output=D:/x/t1.out").unwrap();
        assert_eq!(s.task_id, "t1");
        assert_eq!(s.status, "completed");
        assert_eq!(s.duration_ms, Some(12_500));
        assert_eq!(s.output.as_deref(), Some("D:/x/t1.out"));
        // started 行只有 id
        let s = parse_task_detail("task:t2").unwrap();
        assert_eq!(s.task_id, "t2");
        assert_eq!(s.status, "");
        assert!(s.duration_ms.is_none());
    }

    #[test]
    fn titles_follow_the_terminal_status() {
        assert_eq!(title_for("task.settled", "completed"), "后台任务完成");
        assert_eq!(title_for("task.settled", "failed"), "后台任务失败");
        assert_eq!(title_for("task.settled", "killed"), "后台任务被终止");
        assert_eq!(title_for("task.settled", "weird"), "后台任务完成");
        assert_eq!(title_for("task.updated", "running"), "任务事件");
    }
}
