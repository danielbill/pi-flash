//! 101 远程 APP：method 分发（主线程 `&mut Chat` 上下文；由 `remote::mod`
//! 的网关事件处理调用）。每个 handler 返回 `Result<Value, (code, message)>`。

use std::path::PathBuf;

use gpui::{Context, Entity};
use pi_link::remoting::{error_code, method};
use serde_json::{Value, json};

use crate::Chat;
use crate::session::runtime::SessionRuntime;

pub(crate) type HandlerResult = Result<Value, (&'static str, String)>;

fn bad_request(msg: impl Into<String>) -> (&'static str, String) {
    (error_code::BAD_REQUEST, msg.into())
}

fn param_key(params: &Value) -> Result<String, (&'static str, String)> {
    params
        .get("key")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| bad_request("缺少参数 key"))
}

/// 已加载会话 key = 池键。找不到返回 `None`（handler 决定 not_found 还是 not_loaded）。
fn find_rt(chat: &Chat, key: &str) -> Option<Entity<SessionRuntime>> {
    chat.pool.runtimes.get(key).cloned()
}

/// 确保 `key` 对应 runtime 存在并成为活跃会话（prompt/steer/abort 的目标）。
/// 未加载但磁盘上有 → open_session（加载并切换活跃）；不存在 → not_found。
fn ensure_active(
    chat: &mut Chat,
    cx: &mut Context<Chat>,
    key: &str,
) -> Result<Entity<SessionRuntime>, (&'static str, String)> {
    if let Some(rt) = find_rt(chat, key) {
        if chat.pool.active_key != key {
            chat.switch_pool_rt(rt.clone(), cx);
        }
        return Ok(rt);
    }
    let path = PathBuf::from(key);
    if !path.is_file() {
        return Err((error_code::NOT_FOUND, "会话不存在（且未加载）".into()));
    }
    let canonical = pi_link::sessions::canonical_session_path(&path);
    let canonical_key = canonical.to_string_lossy().to_string();
    chat.open_session(canonical, false, cx);
    find_rt(chat, &canonical_key).ok_or((error_code::NOT_LOADED, "会话打开失败".into()))
}

/// `session.open`：池命中直接切换活跃；未加载则 open_session。
fn session_open(chat: &mut Chat, cx: &mut Context<Chat>, params: &Value) -> HandlerResult {
    let key = param_key(params)?;
    let rt = ensure_active(chat, cx, &key)?;
    let r = rt.read(cx);
    Ok(super::snapshot::session_snapshot(&r))
}

enum SendKind {
    Prompt,
    Steer,
}

fn send_text(
    chat: &mut Chat,
    cx: &mut Context<Chat>,
    params: &Value,
    kind: SendKind,
) -> HandlerResult {
    let key = param_key(params)?;
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if text.trim().is_empty() {
        return Err(bad_request("缺少参数 text"));
    }
    let rt = ensure_active(chat, cx, &key)?;
    let _ = rt;
    match kind {
        SendKind::Prompt => {
            chat.set_input(text, cx);
            chat.send_input(cx);
        }
        SendKind::Steer => {
            chat.set_input(text, cx);
            chat.steer_input(cx);
        }
    }
    Ok(json!({"accepted": true, "key": chat.pool.active_key}))
}

pub(crate) fn dispatch(
    chat: &mut Chat,
    cx: &mut Context<Chat>,
    method_name: &str,
    params: &Value,
) -> HandlerResult {
    match method_name {
        method::SESSIONS_LIST => Ok(super::snapshot::sessions_list(chat, cx)),
        method::SESSION_OPEN => session_open(chat, cx, params),
        method::SESSION_HISTORY => {
            let key = param_key(params)?;
            let rt = find_rt(chat, &key).ok_or((
                error_code::NOT_LOADED,
                "会话未加载（先 session.open）".into(),
            ))?;
            let r = rt.read(cx);
            Ok(super::snapshot::session_snapshot(&r))
        }
        method::SESSION_SUBSCRIBE => super::subscribe(chat, cx, params),
        method::SESSION_UNSUBSCRIBE => {
            super::unsubscribe();
            Ok(json!({"ok": true}))
        }
        method::SESSION_NEW => {
            chat.new_session(cx);
            Ok(json!({"key": chat.pool.active_key}))
        }
        method::SESSION_PROMPT => send_text(chat, cx, params, SendKind::Prompt),
        method::SESSION_STEER => send_text(chat, cx, params, SendKind::Steer),
        method::SESSION_ABORT => {
            let key = param_key(params)?;
            let _ = ensure_active(chat, cx, &key)?;
            chat.abort_stream(cx);
            Ok(json!({"aborted": true, "key": key}))
        }
        other => Err((error_code::UNKNOWN_METHOD, format!("未知 method: {other}"))),
    }
}
