//! 101 远程 APP：PF 侧远程服务外壳（出站 WS 客户端 + 主线程事件泵）。
//!
//! 拓扑：APP(guest) ⇄ 自研盲中继（relay-worker，`wss://piflash.dpdns.org/ws`）
//! ⇄ PF(host)。PF 主动出站常驻，无公网 IP / 端口映射 / DDNS 需求。
//!
//! 模块：
//! - `config`：配对凭据（`<PF数据目录>/remote.json`）与开关（`PI_FLASH_REMOTE=1`）
//! - `client`：WS 工作线程（连接超时/重连退避/心跳/读写）
//! - `handlers`：method 分发（主线程 `&mut Chat`）
//! - `snapshot`：会话 → wire 快照
//!
//! 纪律：启动/建连全在后台线程（首帧零阻塞）；主线程只在 120ms 统一节拍里
//! 调 [`tick`]（订阅推送），网关事件经独立异步任务送回主线程。
//! 网关运行态（连接/认证/订阅/seq）是服务内部状态，不进 Chat 状态树。

mod client;
mod config;
mod handlers;
mod snapshot;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::{Context, EntityId};
use pi_link::remoting::{self, ClientFrame, RelayControl, error_code, event_type};
use serde_json::{Value, json};

use crate::Chat;
use crate::session::runtime::SessionRuntime;

use client::{GatewayEvent, Outbound};

struct Subscription {
    /// runtime 的 EntityId：draft→文件 池键迁移后 identity 不变，用它找回。
    entity_id: EntityId,
    last_key: String,
    last_fp: u64,
    last_snapshot_json: String,
}

struct Gateway {
    connected: bool,
    authed: bool,
    fail_streak: u32,
    cooldown_until: Option<Instant>,
    seq: u64,
    sub: Option<Subscription>,
}

impl Default for Gateway {
    fn default() -> Self {
        Self {
            connected: false,
            authed: false,
            fail_streak: 0,
            cooldown_until: None,
            seq: 0,
            sub: None,
        }
    }
}

static STATE: OnceLock<std::sync::Mutex<Gateway>> = OnceLock::new();
static PAIRING: OnceLock<config::Pairing> = OnceLock::new();
static OUT_TX: OnceLock<Sender<Outbound>> = OnceLock::new();
static TICKS: AtomicU64 = AtomicU64::new(0);

fn state() -> &'static std::sync::Mutex<Gateway> {
    STATE.get_or_init(|| std::sync::Mutex::new(Gateway::default()))
}

fn send_frame(v: &Value) {
    let Some(tx) = OUT_TX.get() else { return };
    let _ = tx.send(Outbound::Frame(v.to_string()));
}

/// 启动远程服务（在 `startup::pumps::spawn_boot_tasks` 里调一次；未启用时
/// 直接返回，零开销）。
pub(crate) fn start(cx: &mut Context<Chat>) {
    if !config::enabled() {
        return;
    }
    let pairing = match config::load_or_create() {
        Ok(p) => p,
        Err(e) => {
            pi_link::client::ext_trace(&format!("remote: 配置加载失败: {e}"));
            return;
        }
    };
    let (out_tx, out_rx) = std::sync::mpsc::channel::<Outbound>();
    if OUT_TX.set(out_tx).is_err() {
        return; // 已启动过
    }
    let (ev_tx, mut ev_rx) = futures::channel::mpsc::unbounded::<GatewayEvent>();
    let relay = pairing.relay.clone();
    let code = pairing.code.clone();
    let _ = PAIRING.set(pairing);
    client::spawn(relay, code, out_rx, ev_tx);
    // 网关事件 → 主线程（独立异步任务等 rx，不是 timer）
    cx.spawn(async move |this, cx| {
        while let Some(ev) = ev_rx.next().await {
            let ok = this
                .update(cx, |chat, cx| handle_event(chat, cx, ev))
                .is_ok();
            if !ok {
                break;
            }
        }
    })
    .detach();
}

fn handle_event(chat: &mut Chat, cx: &mut Context<Chat>, ev: GatewayEvent) {
    match ev {
        GatewayEvent::Connected => {
            let mut g = state().lock().unwrap();
            g.connected = true;
            g.authed = false;
            g.seq = 0;
            g.sub = None;
        }
        GatewayEvent::Disconnected(reason) => {
            if !reason.is_empty() && reason != "relay 关闭连接" {
                pi_link::client::ext_trace(&format!("remote: {reason}"));
            }
            let mut g = state().lock().unwrap();
            g.connected = false;
            g.authed = false;
            g.seq = 0;
            g.sub = None;
        }
        GatewayEvent::Relay(RelayControl::Paired) => {
            // 新手机配对（或重连后的新 guest）：回到等待 hello 状态
            let mut g = state().lock().unwrap();
            g.authed = false;
            g.seq = 0;
            g.sub = None;
        }
        GatewayEvent::Relay(RelayControl::PeerLost) => {
            let mut g = state().lock().unwrap();
            g.authed = false;
            g.seq = 0;
            g.sub = None;
        }
        GatewayEvent::Frame(bytes) => handle_frame(chat, cx, &bytes),
    }
}

fn handle_frame(chat: &mut Chat, cx: &mut Context<Chat>, bytes: &[u8]) {
    let frame = match remoting::parse_client_frame(bytes) {
        Ok(f) => f,
        Err(e) => {
            pi_link::client::ext_trace(&format!("remote: 坏帧忽略: {e}"));
            return;
        }
    };
    match frame {
        ClientFrame::Hello {
            version,
            password,
            device_name,
            platform,
        } => {
            let Some(pairing) = PAIRING.get() else { return };
            let now = Instant::now();
            // 节流冷却窗内：直接回 throttled（带剩余毫秒）
            let retry_ms = {
                let g = state().lock().unwrap();
                g.cooldown_until
                    .and_then(|t| t.checked_duration_since(now))
                    .map(|d| d.as_millis() as u64)
            };
            if let Some(ms) = retry_ms {
                send_frame(&remoting::auth_fail_json(
                    error_code::THROTTLED,
                    "口令错误次数过多，稍后再试",
                    Some(ms.max(1)),
                ));
                return;
            }
            if version != remoting::PROTO_VERSION {
                send_frame(&remoting::auth_fail_json(
                    error_code::UNSUPPORTED_VERSION,
                    "协议版本不匹配",
                    None,
                ));
                return;
            }
            if !remoting::password_matches(&pairing.password, &password) {
                let mut g = state().lock().unwrap();
                g.authed = false;
                g.sub = None;
                g.fail_streak += 1;
                if g.fail_streak >= remoting::AUTH_MAX_FAILS {
                    g.fail_streak = 0;
                    g.cooldown_until = Some(
                        Instant::now() + Duration::from_millis(remoting::AUTH_COOLDOWN_MS),
                    );
                    drop(g);
                    send_frame(&remoting::auth_fail_json(
                        error_code::THROTTLED,
                        "口令错误次数过多，稍后再试",
                        Some(remoting::AUTH_COOLDOWN_MS),
                    ));
                } else {
                    drop(g);
                    send_frame(&remoting::auth_fail_json(
                        error_code::BAD_PASSWORD,
                        "口令错误",
                        None,
                    ));
                }
                return;
            }
            let hostname = std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .unwrap_or_else(|_| "PC".into());
            let welcome =
                remoting::welcome_json("Pi-Flash", env!("CARGO_PKG_VERSION"), &hostname);
            {
                let mut g = state().lock().unwrap();
                g.authed = true;
                g.fail_streak = 0;
                g.cooldown_until = None;
                g.seq = 0;
                g.sub = None;
            }
            pi_link::client::ext_trace(&format!(
                "remote: 手机已认证 {} / {}",
                device_name.as_deref().unwrap_or("-"),
                platform.as_deref().unwrap_or("-")
            ));
            send_frame(&welcome);
        }
        ClientFrame::Request { id, method, params } => {
            let authed = state().lock().unwrap().authed;
            if !authed {
                send_frame(&remoting::response_error_json(
                    &id,
                    error_code::UNAUTHENTICATED,
                    "需先 hello 认证",
                ));
                return;
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                handlers::dispatch(chat, cx, &method, &params)
            }));
            match result {
                Ok(Ok(v)) => send_frame(&remoting::response_ok_json(&id, v)),
                Ok(Err((code, msg))) => send_frame(&remoting::response_error_json(&id, code, &msg)),
                Err(_) => send_frame(&remoting::response_error_json(
                    &id,
                    error_code::INTERNAL,
                    "内部错误",
                )),
            }
        }
        ClientFrame::Ping { ts } => send_frame(&remoting::pong_json(ts)),
        ClientFrame::Pong { .. } => {}
    }
}

/// `session.subscribe`：把订阅指向 `key` 对应 runtime（须已加载），立即
/// 返回当前快照；之后由 [`tick`] 推送 `session.update`。每连接至多一个订阅。
pub(super) fn subscribe(
    chat: &mut Chat,
    cx: &mut Context<Chat>,
    params: &Value,
) -> handlers::HandlerResult {
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or((error_code::BAD_REQUEST, "缺少参数 key".to_string()))?
        .to_string();
    let mut g = state().lock().unwrap();
    if !g.authed {
        return Err((error_code::UNAUTHENTICATED, "未认证".into()));
    }
    let rt = chat
        .pool
        .runtimes
        .get(&key)
        .cloned()
        .ok_or((error_code::NOT_LOADED, "会话未加载（先 session.open）".to_string()))?;
    let (snap, fp) = {
        let r = rt.read(cx);
        (snapshot::session_snapshot(&r), snapshot::fingerprint(&r))
    };
    let snap_json = serde_json::to_string(&snap).unwrap_or_default();
    g.sub = Some(Subscription {
        entity_id: rt.entity_id(),
        last_key: key,
        last_fp: fp,
        last_snapshot_json: snap_json,
    });
    Ok(snap)
}

pub(super) fn unsubscribe() {
    if let Some(st) = STATE.get() {
        if let Ok(mut g) = st.lock() {
            g.sub = None;
        }
    }
}

/// 统一 120ms 节拍调用：订阅的会话有变化 → 推 `session.update`（全量快照）；
/// runtime 消失（空闲退役/关闭）→ 推 `session.closed` 并清订阅。
/// 指纹没变就跳过序列化；每 10 拍（~1.2s）强制全量比对一次兜底。
pub(crate) fn tick(chat: &mut Chat, cx: &mut Context<Chat>) {
    let Some(st) = STATE.get() else { return };
    let n = TICKS.fetch_add(1, Ordering::Relaxed);
    let force = n % 10 == 0;
    let target = {
        let Ok(g) = st.lock() else { return };
        if !g.connected || !g.authed {
            return;
        }
        g.sub.as_ref().map(|s| (s.entity_id, s.last_fp))
    };
    let Some((entity_id, last_fp)) = target else { return };
    let rt: Option<gpui::Entity<SessionRuntime>> = chat
        .pool
        .runtimes
        .values()
        .find(|e| e.entity_id() == entity_id)
        .cloned();
    let Some(rt) = rt else {
        let Ok(mut g) = st.lock() else { return };
        let Some(sub) = g.sub.take() else { return };
        g.seq += 1;
        let seq = g.seq;
        drop(g);
        send_frame(&remoting::event_json(
            seq,
            json!({"type": event_type::SESSION_CLOSED, "key": sub.last_key}),
        ));
        return;
    };
    let (fp, snap) = {
        let r = rt.read(cx);
        let fp = snapshot::fingerprint(&r);
        if fp == last_fp && !force {
            return;
        }
        (fp, snapshot::session_snapshot(&r))
    };
    let snap_json = serde_json::to_string(&snap).unwrap_or_default();
    let key = snap
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let Ok(mut g) = st.lock() else { return };
    let Some(sub) = g.sub.as_mut() else { return };
    if sub.entity_id != entity_id {
        return;
    }
    if sub.last_snapshot_json == snap_json {
        sub.last_fp = fp;
        return;
    }
    sub.last_fp = fp;
    sub.last_snapshot_json = snap_json;
    sub.last_key = key.clone();
    g.seq += 1;
    let seq = g.seq;
    drop(g);
    send_frame(&remoting::event_json(
        seq,
        json!({
            "type": event_type::SESSION_UPDATE,
            "key": key,
            "snapshot": snap,
        }),
    ));
}
