//! 101 远程 APP：会话/消息 → wire 快照（v0，形状见 `pi_link::remoting` 与
//! APP 仓库 `docs/契约.md`）。
//!
//! 所有文本字段按 [`FIELD_TEXT_CAP`] 截断（`cap_text` 追加标记），图片
//! 不内联 b64（`data:""` + `omitted:true`，v1 走分块/附件端点）。

use std::time::UNIX_EPOCH;

use gpui::Context;
use pi_link::protocol::Block;
use pi_link::remoting::{FIELD_TEXT_CAP, SNAPSHOT_TAIL_MESSAGES, cap_text};
use serde_json::{Value, json};

use crate::Chat;
use crate::session::messages::{Msg, Role};
use crate::session::runtime::SessionRuntime;

fn capped(s: &str) -> String {
    cap_text(s, FIELD_TEXT_CAP).0
}

fn role_str(role: &Role) -> &'static str {
    match role {
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Custom => "custom",
        Role::Bash => "bash",
    }
}

/// `sessions.list` 结果：会话清单（侧栏口径，含运行态/置顶/未读）。
pub(crate) fn sessions_list(chat: &Chat, cx: &Context<Chat>) -> Value {
    let sessions: Vec<Value> = chat
        .pool
        .sessions
        .iter()
        .map(|s| {
            let key = s.path.display().to_string();
            let running = chat
                .pool
                .runtimes
                .get(&key)
                .map(|rt| {
                    let r = rt.read(cx);
                    r.agent_running || r.streaming_content
                })
                .unwrap_or(false);
            json!({
                "key": key,
                "id": s.id,
                "cwd": s.cwd,
                "name": s.name,
                "preview": s.preview.chars().take(120).collect::<String>(),
                "messageCount": s.message_count,
                "modifiedMs": s
                    .modified
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0),
                "running": running,
                "loaded": chat.pool.runtimes.contains_key(&key),
                "pinned": chat
                    .psp
                    .session_pins
                    .iter()
                    .any(|p| crate::services::workspace::same_path(p, &s.path)),
                "unread": chat.psp.unread.contains(&s.path),
            })
        })
        .collect();
    json!({ "activeKey": chat.pool.active_key, "sessions": sessions })
}

fn block_json(b: &Block) -> Value {
    match b {
        Block::Text { text, .. } => json!({"type": "text", "text": capped(text)}),
        Block::Thinking { text, .. } => json!({"type": "thinking", "text": capped(text)}),
        Block::ToolCall {
            id,
            name,
            args,
            result,
            is_error,
            args_partial,
            result_arrived,
            ..
        } => json!({
            "type": "toolCall",
            "id": id,
            "name": name,
            "args": capped(args),
            "result": capped(result),
            "isError": is_error,
            "argsPartial": args_partial,
            "resultArrived": result_arrived,
        }),
        Block::Image { mime, .. } => {
            json!({"type": "image", "mime": mime, "data": "", "omitted": true})
        }
    }
}

fn message_json(m: &Msg) -> Value {
    let mut v = json!({
        "role": role_str(&m.role),
        "ts": m.ts,
        "endTs": m.end_ts,
        "blocks": m.blocks.iter().map(block_json).collect::<Vec<_>>(),
    });
    if let Some(b) = &m.bash {
        v["bash"] = json!({
            "command": capped(&b.command),
            "output": capped(&b.output),
            "exitCode": b.exit_code,
            "cancelled": b.cancelled,
            "running": b.running,
            "excluded": b.excluded,
        });
    }
    if let Some(s) = &m.stop_reason {
        v["stopReason"] = json!(s);
    }
    if let Some(s) = &m.error_message {
        v["errorMessage"] = json!(capped(s));
    }
    if let Some(s) = &m.custom_type {
        v["customType"] = json!(s);
    }
    if let Some(s) = &m.stall_notice {
        v["stallNotice"] = json!(capped(s));
    }
    v
}

/// 单个会话的全量快照（`session.history` 结果 / `session.update` 的 snapshot）。
/// 取消息尾窗（≤ [`SNAPSHOT_TAIL_MESSAGES`] 条；超出置 `messagesTruncated`）。
pub(crate) fn session_snapshot(r: &SessionRuntime) -> Value {
    let total = r.messages.len();
    let start = total.saturating_sub(SNAPSHOT_TAIL_MESSAGES);
    let model = r.state.as_ref().and_then(|s| s.model.as_ref()).map(|m| {
        json!({
            "id": m.id,
            "name": m.name,
            "provider": m.provider,
            "contextWindow": m.context_window,
        })
    });
    let title = r
        .state
        .as_ref()
        .and_then(|s| s.session_name.clone())
        .filter(|n| !n.trim().is_empty());
    json!({
        "key": r.key,
        "file": r.file.as_ref().map(|p| p.display().to_string()),
        "cwd": r.cwd.display().to_string(),
        "running": r.agent_running,
        "streaming": r.streaming_content,
        "waiting": r.phase_waiting,
        "bashRunning": r.bash_running,
        "phase": r.phase_label(),
        "status": cap_text(&r.status, 400).0,
        "model": model,
        "title": title,
        "toolsPreset": r.tools_preset,
        "planEnabled": r.plan_enabled,
        "messagesLoaded": r.messages_loaded,
        "messageCount": total,
        "messagesTruncated": start > 0,
        "messages": r.messages[start..].iter().map(message_json).collect::<Vec<_>>(),
    })
}

/// 便宜变化指纹（避免 120ms 每拍全量序列化）：运行态元数据 + 消息条数 +
/// 末条消息各字段长度/标记。约每 1.2s 仍会强制全量序列化比对一次兜底。
pub(crate) fn fingerprint(r: &SessionRuntime) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    r.key.hash(&mut h);
    r.messages.len().hash(&mut h);
    r.agent_running.hash(&mut h);
    r.streaming_content.hash(&mut h);
    r.phase_waiting.hash(&mut h);
    r.bash_running.hash(&mut h);
    r.messages_loaded.hash(&mut h);
    r.status.hash(&mut h);
    r.tools_preset.hash(&mut h);
    r.plan_enabled.hash(&mut h);
    if let Some(s) = &r.state {
        s.model
            .as_ref()
            .map(|m| (&m.id, &m.name, &m.provider))
            .hash(&mut h);
        s.session_name.hash(&mut h);
    }
    if let Some(m) = r.messages.last() {
        role_str(&m.role).hash(&mut h);
        m.ts.hash(&mut h);
        m.end_ts.hash(&mut h);
        m.stop_reason.hash(&mut h);
        m.error_message.as_ref().map(|s| s.len()).hash(&mut h);
        m.stall_notice.as_ref().map(|s| s.len()).hash(&mut h);
        m.blocks.len().hash(&mut h);
        for b in &m.blocks {
            match b {
                Block::Text { text, .. } => (0u8, text.len()).hash(&mut h),
                Block::Thinking { text, .. } => (1u8, text.len()).hash(&mut h),
                Block::ToolCall {
                    name,
                    args,
                    result,
                    is_error,
                    args_partial,
                    result_arrived,
                    ..
                } => (
                    2u8,
                    name,
                    args.len(),
                    result.len(),
                    *is_error,
                    *args_partial,
                    *result_arrived,
                )
                    .hash(&mut h),
                Block::Image { mime, .. } => (3u8, mime).hash(&mut h),
            }
        }
        if let Some(b) = &m.bash {
            (
                b.command.len(),
                b.output.len(),
                b.exit_code,
                b.cancelled,
                b.running,
                b.excluded,
            )
                .hash(&mut h);
        }
    }
    h.finish()
}
