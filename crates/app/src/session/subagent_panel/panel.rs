//! 子代理面板（044 / 2026-11-29 用户定夺）：fn bar【子代理】按钮的锚定弹层。
//!
//! 与任务面板同一套壳与行设计（[`crate::session::fn_bar::panel`]）：状态点 +
//! 标题 + meta + 右侧轮次；点行打开子代理观察窗。数据面只读当前活跃
//! runtime 的 [`crate::session::runtime::SubagentLedger`]，不另存事实源。

use gpui::AnyElement;

use crate::session::fn_bar::panel::{self, PanelAction, PanelKind, PanelRow};
use crate::tasks::agent::ledger::label_key;
use crate::tasks::registry::subagent_status;

use super::SubagentListRow;

fn row(r: &SubagentListRow) -> PanelRow {
    let status = subagent_status(r.status);
    let title = r
        .label
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| r.profile.clone().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| r.call_id.clone());
    let mut meta = vec![crate::i18n::tr(label_key(status)).to_string()];
    if let Some(profile) = r.profile.as_deref().filter(|s| !s.is_empty()) {
        if r.label.as_deref() != Some(profile) {
            meta.push(profile.to_string());
        }
    }
    meta.push(format!("#{}", super::short_id(&r.call_id)));
    PanelRow {
        title,
        status,
        meta: meta.join(" · "),
        right: crate::i18n::tf("subagent.row.turn", &[("n", (r.turn + 1).to_string())]),
        action: r
            .child_id
            .clone()
            .map(PanelAction::OpenSubagent)
            .unwrap_or(PanelAction::None),
    }
}

/// 覆盖层入口（overlay_stack 调用）；`None` = 面板没开。
pub(crate) fn overlay(
    chat: &crate::Chat,
    weak: &gpui::WeakEntity<crate::Chat>,
    window: &gpui::Window,
) -> Option<AnyElement> {
    if !chat.subagent_list.open {
        return None;
    }
    let anchor = chat
        .subagent_list
        .anchor
        .borrow()
        .map(|b| crate::PillAnchor {
            center_x: b.center().x,
            top: b.origin.y,
            bottom: b.origin.y + b.size.height,
        });
    let rows: Vec<PanelRow> = chat.subagent_list.rows.iter().map(row).collect();
    Some(panel::overlay(
        weak,
        window,
        PanelKind::Subagents,
        crate::i18n::tr("subagent.panel"),
        chat.subagent_list.running_count(),
        chat.subagent_list.done_count(),
        crate::i18n::tr("subagent.empty"),
        anchor,
        &chat.subagent_list.scroll,
        &rows,
    ))
}
