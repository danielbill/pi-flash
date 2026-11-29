//! 046 任务管理大卡的自动化 op：open/close（snapshot 走 dialogs 面的
//! `tasks` 键——卡状态随弹窗面一起上报，UI 测试据此轮询断言）。

use gpui::Context;
use serde_json::Value;

use crate::Chat;

use super::{OpResult, ok};
use pi_link::automation::method;

pub(super) fn dispatch(
    chat: &mut Chat,
    cx: &mut Context<Chat>,
    m: &str,
    _params: &Value,
) -> OpResult {
    match m {
        method::TASKS_OPEN => {
            // 二级 tab 已废（2026-11-22 用户令：单页三段式），TASKS_OPEN 不再读 params.tab
            chat.open_tasks_page(cx);
            cx.notify();
            ok()
        }
        method::TASKS_CLOSE => {
            // 关页签：摘 PanelTab::Tasks（回退链路走 close_panel_tab 既有逻辑）
            if let Some(ix) = chat
                .ws
                .panel_tabs
                .iter()
                .position(|t| matches!(t, crate::PanelTab::Tasks))
            {
                chat.close_panel_tab(ix, cx);
            }
            cx.notify();
            ok()
        }
        // 095-1-T3：会话后台任务面板（open/close 幂等；snapshot 断言面见
        // snapshot::settings_dialogs 的 agent_tasks 键）
        method::AGENT_TASKS_OPEN => {
            if !chat.agent_tasks.open {
                chat.agent_tasks_toggle(cx);
            } else {
                chat.agent_tasks_sync(cx);
                cx.notify();
            }
            ok()
        }
        method::AGENT_TASKS_CLOSE => {
            if chat.agent_tasks.open {
                chat.agent_tasks_toggle(cx);
            }
            cx.notify();
            ok()
        }
        // 044：子代理列表面板（与任务面板同款 op；snapshot 断言面见
        // settings_dialogs 的 subagents 键）
        method::SUBAGENTS_OPEN => {
            if !chat.subagent_list.open {
                chat.subagent_list_toggle(cx);
            } else {
                chat.subagent_list_sync(cx);
                cx.notify();
            }
            ok()
        }
        method::SUBAGENTS_CLOSE => {
            if chat.subagent_list.open {
                chat.subagent_list_toggle(cx);
            }
            cx.notify();
            ok()
        }
        _ => Err((
            "unknown_method".into(),
            format!("未知 method: {m}（清单见 pi_link::automation::method）"),
        )),
    }
}
