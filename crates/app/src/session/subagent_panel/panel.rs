//! 子代理面板（044 / 2026-11-29 用户定夺）：fn bar【子代理】按钮的锚定弹层。
//!
//! 与任务面板同一套壳与行设计（[`crate::session::fn_bar::panel`]）：行两行
//! ——标题 / 「状态 运行时长 … 【停止】」；点标题打开子代理观察窗。
//! 数据面只读当前活跃 runtime 的 [`crate::session::runtime::SubagentLedger`]，
//! 不另存事实源。

use gpui::AnyElement;

use crate::services::format::{fmt_duration_ms, fmt_msg_time, now_ms};
use crate::session::fn_bar::panel::{self, PanelAction, PanelKind, PanelRow, StopTarget};
use crate::session::runtime::ChildStatus;
use crate::tasks::agent::ledger::label_key;
use crate::tasks::registry::subagent_status;

use super::SubagentListRow;

/// 停止按钮走扩展命令（pf-subagents `subagent` 工具 `interrupt` 动作的同一实现）
pub(crate) const STOP_COMMAND: &str = "pf-subagent-stop";

fn row(r: &SubagentListRow, now_ms: i64, can_stop: bool) -> PanelRow {
    let status = subagent_status(r.status);
    let title = r
        .label
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| r.profile.clone().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| r.call_id.clone());
    // 时间行与任务面板同构（2026-12-06 用户令）：`开始于 X · 用时 Y`。
    // 运行中 = now − 派发时刻；结束 = 收尾 − 派发；快照重建的行没有起点
    // （started_at_ms=0）→ 只显「用时」兑底（pi 工具时长，回放已算好，秒），
    // 连时长都没有则留空
    let elapsed = if r.started_at_ms > 0 {
        let end = if matches!(r.status, ChildStatus::Running) {
            now_ms
        } else {
            r.settled_at_ms
        };
        (end >= r.started_at_ms)
            .then(|| fmt_duration_ms(end - r.started_at_ms))
            .unwrap_or_default()
    } else {
        r.duration_s
            .map(|s| fmt_duration_ms(s * 1000))
            .unwrap_or_default()
    };
    let duration = if r.started_at_ms > 0 {
        format!(
            "{} {} · {} {}",
            crate::i18n::tr("agent_task.started_at"),
            fmt_msg_time(r.started_at_ms),
            crate::i18n::tr("stats.duration"),
            elapsed
        )
    } else if !elapsed.is_empty() {
        format!("{} {}", crate::i18n::tr("stats.duration"), elapsed)
    } else {
        String::new()
    };
    let running = matches!(r.status, ChildStatus::Running);
    PanelRow {
        title,
        status,
        status_text: crate::i18n::tr(label_key(status)).to_string(),
        duration,
        // 行自带子会话文件就直接开（child_id 跨进程重号，按它反查会开错）；
        // 没有（ack 未到）才退回按 child_id 反查
        action: match (&r.session_file, &r.child_id) {
            (Some(sf), _) => PanelAction::OpenSubagentFile(sf.clone()),
            (None, Some(child_id)) => PanelAction::OpenSubagent(child_id.clone()),
            (None, None) => PanelAction::None,
        },
        stop: (running && can_stop)
            .then(|| r.child_id.clone().map(StopTarget::Subagent))
            .flatten(),
    }
}

/// 覆盖层入口（overlay_stack 调用）；`None` = 面板没开。
pub(crate) fn overlay(
    chat: &crate::Chat,
    weak: &gpui::WeakEntity<crate::Chat>,
    window: &gpui::Window,
    cx: &gpui::App,
) -> Option<AnyElement> {
    if !chat.subagent_list.open {
        return None;
    }
    let __t = std::time::Instant::now();
    let anchor = chat
        .subagent_list
        .anchor
        .borrow()
        .map(|b| crate::PillAnchor {
            center_x: b.origin.x + b.size.width / 2.,
            top: b.origin.y,
            bottom: b.origin.y + b.size.height,
        });
    let bar = *chat.dlg.fn_bar_rect.borrow();
    let can_stop = chat
        .pool
        .runtimes
        .get(&chat.pool.active_key)
        .is_some_and(|rt| rt.read(cx).commands.iter().any(|c| c.name == STOP_COMMAND));
    let now = now_ms();
    let rows: Vec<PanelRow> = chat
        .subagent_list
        .rows
        .iter()
        .map(|r| row(r, now, can_stop))
        .collect();
    let el = panel::overlay(
        weak,
        window,
        PanelKind::Subagents,
        crate::i18n::tr("subagent.empty"),
        anchor,
        bar,
        &rows,
        // 统计栏（2026-12-06 用户令）：与任务面板同构，总数 icon 用 bot
        Some(crate::tasks::agent::panel::stats_bar(&rows, "bot")),
    );
    // 压测仪器（PI_FLASH_PERF 门控）：打开态每帧一次；关闭态在上面的
    // 早退里，零开销
    crate::perf_span("frame.fnbar.subagents", __t);
    Some(el)
}
