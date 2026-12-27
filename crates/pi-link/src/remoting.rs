//! 101 远程 APP 线协议（v0）：手机 APP(guest) ⇄ 自营盲中继 ⇄ PF(host)。
//!
//! 本模块是 wire 契约的**单一事实源**（APP 仓库 `docs/契约.md` 是它的镜像）：
//! - 常量：协议版本 / method 名 / 错误码 / 事件类型 / 上限
//! - 校验：会话码格式、口令恒时比较、超长文本截断
//! - 编解码：客户端帧解析（hello / req / ping / pong）、服务端帧构造
//!   （welcome / auth_fail / res / evt / ping / pong）、relay 控制帧解析
//! - 服务端逻辑在 `crates/app/src/remote`（WS 客户端 + 主线程泵 + handlers）
//!
//! 线格式：relay 二进制帧 = 一条 UTF-8 JSON 对象；一条消息一帧，单帧
//! ≤ [`MAX_FRAME_BYTES`]。relay 文本帧是控制面（`{"type":"paired"}` /
//! `{"type":"peer-lost"}`），不进本层。

use base64::Engine as _;
use serde_json::{Value, json};

/// 线协议版本；不兼容改动 +1。hello.v 必须等于它。
pub const PROTO_VERSION: u32 = 0;
/// 默认中继（自营 CF Worker 自定义域）。
pub const DEFAULT_RELAY: &str = "wss://piflash.dpdns.org/ws";
/// 单帧上限（字节）。
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
/// 会话码：relay 路由键，`[A-Za-z0-9_-]`，16..=128。
pub const CODE_MIN_LEN: usize = 16;
pub const CODE_MAX_LEN: usize = 128;
/// 口令最短长度（生成值 32 字符）。
pub const PASSWORD_MIN_LEN: usize = 16;
/// 会话快照消息尾窗条数上限（v0）。
pub const SNAPSHOT_TAIL_MESSAGES: usize = 60;
/// 单条消息内单个文本字段（text/thinking/args/result/output）的字节上限；
/// 超出按 char 边界截断并追加 [`TRUNCATED_SUFFIX`]（后缀不计入上限）。
pub const FIELD_TEXT_CAP: usize = 16 * 1024;
/// 截断标记（`cap_text` 追加）。
pub const TRUNCATED_SUFFIX: &str = "\n…[truncated]";
/// hello 连续口令错误达到此次数 → 进入节流冷却。
pub const AUTH_MAX_FAILS: u32 = 3;
/// 节流冷却时长（毫秒）。
pub const AUTH_COOLDOWN_MS: u64 = 30_000;
/// 心跳：PF 每 20s 发 ping；65s 无任何入站 → 断开重连。
pub const PING_INTERVAL_MS: u64 = 20_000;
pub const IDLE_TIMEOUT_MS: u64 = 65_000;

/// method 清单（v0）。服务端与 APP 共用，防字符串漂移。
pub mod method {
    pub const SESSIONS_LIST: &str = "sessions.list";
    pub const SESSION_OPEN: &str = "session.open";
    pub const SESSION_HISTORY: &str = "session.history";
    pub const SESSION_SUBSCRIBE: &str = "session.subscribe";
    pub const SESSION_UNSUBSCRIBE: &str = "session.unsubscribe";
    pub const SESSION_PROMPT: &str = "session.prompt";
    pub const SESSION_STEER: &str = "session.steer";
    pub const SESSION_ABORT: &str = "session.abort";
    pub const SESSION_NEW: &str = "session.new";
}

/// 错误码（`res.error.code` / `auth_fail.code`）。
pub mod error_code {
    pub const BAD_REQUEST: &str = "bad_request";
    pub const UNAUTHENTICATED: &str = "unauthenticated";
    pub const BAD_PASSWORD: &str = "bad_password";
    pub const UNSUPPORTED_VERSION: &str = "unsupported_version";
    pub const THROTTLED: &str = "throttled";
    pub const UNKNOWN_METHOD: &str = "unknown_method";
    pub const NOT_FOUND: &str = "not_found";
    pub const NOT_LOADED: &str = "not_loaded";
    pub const INTERNAL: &str = "internal";
}

/// 事件类型（`evt.event.type`）。
pub mod event_type {
    pub const SESSION_UPDATE: &str = "session.update";
    pub const SESSION_CLOSED: &str = "session.closed";
}

/// relay 文本控制帧。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayControl {
    /// 两端已配对（host 收到 = 有 guest 接入；guest 收到 = host 已在）
    Paired,
    /// 对端断开
    PeerLost,
}

pub fn parse_relay_control(text: &str) -> Option<RelayControl> {
    let v: Value = serde_json::from_str(text).ok()?;
    match v.get("type").and_then(Value::as_str)? {
        "paired" => Some(RelayControl::Paired),
        "peer-lost" => Some(RelayControl::PeerLost),
        _ => None,
    }
}

/// 客户端（APP）→ PF 帧。
#[derive(Debug, Clone, PartialEq)]
pub enum ClientFrame {
    Hello {
        version: u32,
        password: String,
        device_name: Option<String>,
        platform: Option<String>,
    },
    Request {
        id: String,
        method: String,
        params: Value,
    },
    Ping {
        ts: Option<u64>,
    },
    Pong {
        ts: Option<u64>,
    },
}

/// 解析一条客户端二进制帧。错误串只用于服务端内部留痕，不回给客户端。
pub fn parse_client_frame(bytes: &[u8]) -> Result<ClientFrame, String> {
    if bytes.len() > MAX_FRAME_BYTES {
        return Err("frame too large".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "frame is not utf-8".to_string())?;
    let v: Value = serde_json::from_str(text).map_err(|e| format!("bad json: {e}"))?;
    let obj = v
        .as_object()
        .ok_or_else(|| "frame must be a json object".to_string())?;
    let t = obj
        .get("t")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing t".to_string())?;
    match t {
        "hello" => {
            let version = obj
                .get("v")
                .and_then(Value::as_u64)
                .ok_or_else(|| "missing v".to_string())? as u32;
            let password = obj
                .get("password")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing password".to_string())?
                .to_string();
            let device = obj.get("device");
            let device_name = device
                .and_then(|d| d.get("name"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let platform = device
                .and_then(|d| d.get("platform"))
                .and_then(Value::as_str)
                .map(str::to_string);
            Ok(ClientFrame::Hello {
                version,
                password,
                device_name,
                platform,
            })
        }
        "req" => {
            let id = obj
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing id".to_string())?
                .to_string();
            if id.is_empty() || id.len() > 128 {
                return Err("bad id".into());
            }
            let method = obj
                .get("method")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing method".to_string())?
                .to_string();
            let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
            if !params.is_object() {
                return Err("params must be an object".into());
            }
            Ok(ClientFrame::Request { id, method, params })
        }
        "ping" => Ok(ClientFrame::Ping {
            ts: obj.get("ts").and_then(Value::as_u64),
        }),
        "pong" => Ok(ClientFrame::Pong {
            ts: obj.get("ts").and_then(Value::as_u64),
        }),
        other => Err(format!("unknown frame type: {other}")),
    }
}

// ---------------------------------------------------------------------------
// 服务端（PF）→ 客户端 帧构造
// ---------------------------------------------------------------------------

pub fn hello_json(password: &str, device_name: Option<&str>, platform: Option<&str>) -> Value {
    let mut v = json!({"t": "hello", "v": PROTO_VERSION, "password": password});
    if device_name.is_some() || platform.is_some() {
        let mut dev = serde_json::Map::new();
        if let Some(n) = device_name {
            dev.insert("name".into(), json!(n));
        }
        if let Some(p) = platform {
            dev.insert("platform".into(), json!(p));
        }
        v["device"] = Value::Object(dev);
    }
    v
}

pub fn welcome_json(server_name: &str, version: &str, hostname: &str) -> Value {
    json!({
        "t": "welcome",
        "v": PROTO_VERSION,
        "server": {"name": server_name, "version": version, "hostname": hostname},
    })
}

pub fn auth_fail_json(code: &str, message: &str, retry_after_ms: Option<u64>) -> Value {
    let mut v = json!({"t": "auth_fail", "code": code, "message": message});
    if let Some(ms) = retry_after_ms {
        v["retryAfterMs"] = json!(ms);
    }
    v
}

pub fn response_ok_json(id: &str, result: Value) -> Value {
    json!({"t": "res", "id": id, "ok": true, "result": result})
}

pub fn response_error_json(id: &str, code: &str, message: &str) -> Value {
    json!({"t": "res", "id": id, "ok": false, "error": {"code": code, "message": message}})
}

pub fn event_json(seq: u64, event: Value) -> Value {
    json!({"t": "evt", "seq": seq, "event": event})
}

pub fn ping_json(ts_ms: u64) -> Value {
    json!({"t": "ping", "ts": ts_ms})
}

pub fn pong_json(ts: Option<u64>) -> Value {
    match ts {
        Some(ts) => json!({"t": "pong", "ts": ts}),
        None => json!({"t": "pong"}),
    }
}

// ---------------------------------------------------------------------------
// 校验 / 截断
// ---------------------------------------------------------------------------

/// 会话码合法性（对齐 relay-worker：`^[a-zA-Z0-9_-]{16,128}$`）。
pub fn valid_code(code: &str) -> bool {
    (CODE_MIN_LEN..=CODE_MAX_LEN).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 生成 URL-safe 无填充随机 token（`byte_len` 字节；18 → 24 字符、24 → 32 字符），
/// 字符集 `[A-Za-z0-9_-]` 天然满足会话码语法。
pub fn random_token(byte_len: usize) -> Result<String, String> {
    let mut buf = vec![0u8; byte_len];
    getrandom::fill(&mut buf).map_err(|e| format!("OS 随机源失败: {e}"))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf))
}

/// 口令恒时比较：长度不同直接 false；相同长度逐字节 XOR 累积。
pub fn password_matches(expected: &str, given: &str) -> bool {
    let a = expected.as_bytes();
    let b = given.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 截断超长文本（按 UTF-8 字符边界，最多 `max` 字节），返回 `(结果, 是否截断)`；
/// 截断时追加 [`TRUNCATED_SUFFIX`]（后缀不计入上限）。
pub fn cap_text(s: &str, max: usize) -> (String, bool) {
    if s.len() <= max {
        return (s.to_string(), false);
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (format!("{}{}", &s[..end], TRUNCATED_SUFFIX), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_validation_matches_relay() {
        assert!(valid_code("abcdefghijklmnop")); // 16
        assert!(valid_code(
            "Ab_9-aZ09_-abcdefghijklmnopqrstuvwxyz0123456789"
        ));
        assert!(!valid_code("short"));
        assert!(!valid_code("abcdefghijklmnop "));
        assert!(!valid_code("abcdefghijklmnop!"));
        assert!(!valid_code(&"a".repeat(CODE_MAX_LEN + 1)));
        assert!(valid_code(&"a".repeat(CODE_MAX_LEN)));
    }

    #[test]
    fn password_compare_constant_time_shape() {
        assert!(password_matches("abcdefghijklmnop", "abcdefghijklmnop"));
        assert!(!password_matches("abcdefghijklmnop", "abcdefghijklmnoq"));
        assert!(!password_matches("abcdefghijklmnop", "short"));
        assert!(!password_matches("abcdefghijklmnop", "abcdefghijklmnopx"));
    }

    #[test]
    fn cap_text_keeps_char_boundary() {
        let (s, t) = cap_text("hello", 16);
        assert_eq!(s, "hello");
        assert!(!t);
        let (s, t) = cap_text("你好世界", 6); // 6 bytes = 2 chars
        assert!(t);
        assert_eq!(s, format!("你好{}", TRUNCATED_SUFFIX));
        // 4 字节字符 + 1 字节拉丁：max=5 正好落在 'a' 后的字符边界 → 保留到该处
        let (s, t) = cap_text("😀abc", 5);
        assert!(t);
        assert_eq!(s, format!("😀a{}", TRUNCATED_SUFFIX));
        // max=3 落在 4 字节字符中间 → 回退到起点，整字符丢弃（不切坏 UTF-8）
        let (s, t) = cap_text("😀abc", 3);
        assert!(t);
        assert_eq!(s, TRUNCATED_SUFFIX.to_string());
    }

    #[test]
    fn parse_hello_roundtrip() {
        let v = hello_json(
            "secret-password-0123456789",
            Some("Pixel 9"),
            Some("android"),
        );
        let bytes = serde_json::to_vec(&v).unwrap();
        let f = parse_client_frame(&bytes).unwrap();
        assert_eq!(
            f,
            ClientFrame::Hello {
                version: 0,
                password: "secret-password-0123456789".into(),
                device_name: Some("Pixel 9".into()),
                platform: Some("android".into()),
            }
        );
    }

    #[test]
    fn parse_hello_without_device() {
        let f = parse_client_frame(br#"{"t":"hello","v":0,"password":"x"}"#).unwrap();
        assert_eq!(
            f,
            ClientFrame::Hello {
                version: 0,
                password: "x".into(),
                device_name: None,
                platform: None,
            }
        );
    }

    #[test]
    fn parse_req_defaults_params() {
        let f = parse_client_frame(br#"{"t":"req","id":"1","method":"sessions.list"}"#).unwrap();
        assert_eq!(
            f,
            ClientFrame::Request {
                id: "1".into(),
                method: "sessions.list".into(),
                params: json!({}),
            }
        );
    }

    #[test]
    fn parse_rejects_malformed() {
        assert!(parse_client_frame(b"not json").is_err());
        assert!(parse_client_frame(br#"[1,2]"#).is_err());
        assert!(parse_client_frame(br#"{"t":"wat"}"#).is_err());
        assert!(parse_client_frame(br#"{"t":"req","id":"","method":"x"}"#).is_err());
        assert!(parse_client_frame(br#"{"t":"req","id":"1","method":"x","params":[]}"#).is_err());
        assert!(parse_client_frame(br#"{"t":"hello","v":0}"#).is_err());
        let big = vec![b' '; MAX_FRAME_BYTES + 1];
        assert!(parse_client_frame(&big).is_err());
        assert!(parse_client_frame(&[0xff, 0xfe]).is_err());
    }

    #[test]
    fn relay_control_parsing() {
        assert_eq!(
            parse_relay_control(r#"{"type":"paired"}"#),
            Some(RelayControl::Paired)
        );
        assert_eq!(
            parse_relay_control(r#"{"type":"peer-lost"}"#),
            Some(RelayControl::PeerLost)
        );
        assert_eq!(parse_relay_control(r#"{"type":"other"}"#), None);
        assert_eq!(parse_relay_control("junk"), None);
    }

    #[test]
    fn server_frames_shape() {
        assert_eq!(
            response_ok_json("a", json!({"x": 1})),
            json!({"t":"res","id":"a","ok":true,"result":{"x":1}})
        );
        assert_eq!(
            response_error_json("a", error_code::NOT_FOUND, "nope"),
            json!({"t":"res","id":"a","ok":false,"error":{"code":"not_found","message":"nope"}})
        );
        assert_eq!(
            event_json(7, json!({"type":"x"})),
            json!({"t":"evt","seq":7,"event":{"type":"x"}})
        );
        assert_eq!(
            auth_fail_json("throttled", "slow", Some(500)),
            json!({"t":"auth_fail","code":"throttled","message":"slow","retryAfterMs":500})
        );
        assert_eq!(
            auth_fail_json("bad_password", "no", None),
            json!({"t":"auth_fail","code":"bad_password","message":"no"})
        );
        assert_eq!(welcome_json("PF", "0.11.1", "pc")["t"], "welcome");
        assert_eq!(ping_json(5), json!({"t":"ping","ts":5}));
        assert_eq!(pong_json(Some(5)), json!({"t":"pong","ts":5}));
        assert_eq!(pong_json(None), json!({"t":"pong"}));
    }
}
