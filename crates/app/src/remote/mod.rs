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
    last_snapshot_json: String,
}

struct Gateway {
    connected: bool,
    authed: bool,
    fail_streak: u32,
    cooldown_until: Option<Instant>,
    seq: u64,
    sub: Option<Subscription>,
    /// runtime 事件（`SessionEvent::Changed/TurnSettled`）标脏：只推有变化的会话。
    dirty: bool,
    /// 上次推送快照时刻：流式高频事件按 ~200ms 合并，避免刷爆免费额度。
    last_push: Option<Instant>,
}

/// 流式事件合并下限（ms）：流式消息事件远比界面刷新密，按此节流推全量快照。
const MIN_PUSH_INTERVAL_MS: u64 = 200;
/// 兜底全量比对周期（拍数）：120ms 节拍下约 5s；正常靠事件标脏即时推送。
const FALLBACK_EVERY_TICKS: u64 = 42;

impl Default for Gateway {
    fn default() -> Self {
        Self {
            connected: false,
            authed: false,
            fail_streak: 0,
            cooldown_until: None,
            seq: 0,
            sub: None,
            dirty: false,
            last_push: None,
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
                    g.cooldown_until =
                        Some(Instant::now() + Duration::from_millis(remoting::AUTH_COOLDOWN_MS));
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
            let welcome = remoting::welcome_json("Pi-Flash", env!("CARGO_PKG_VERSION"), &hostname);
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
    let rt = chat.pool.runtimes.get(&key).cloned().ok_or((
        error_code::NOT_LOADED,
        "会话未加载（先 session.open）".to_string(),
    ))?;
    let snap = {
        let r = rt.read(cx);
        snapshot::session_snapshot(&r)
    };
    let snap_json = serde_json::to_string(&snap).unwrap_or_default();
    g.sub = Some(Subscription {
        entity_id: rt.entity_id(),
        last_key: key,
        last_snapshot_json: snap_json,
    });
    g.dirty = false;
    g.last_push = Some(Instant::now());
    Ok(snap)
}

pub(super) fn unsubscribe() {
    if let Some(st) = STATE.get() {
        if let Ok(mut g) = st.lock() {
            g.sub = None;
            g.dirty = false;
        }
    }
}

/// 订阅的 runtime 发生状态变化（`SessionEvent::Changed/TurnSettled`）时标脏；
/// 由 [`tick`] 合并推送（事件驱动，非轮询）。
pub(crate) fn note_runtime_changed(entity_id: EntityId) {
    let Some(st) = STATE.get() else { return };
    let Ok(mut g) = st.lock() else { return };
    if g.sub.as_ref().is_some_and(|s| s.entity_id == entity_id) {
        g.dirty = true;
    }
}

/// 统一 120ms 节拍调用（廉价：无 dirty 无到期时只读两个字段就返回）：
/// - 订阅 runtime 被事件标脏（`note_runtime_changed`）或兜底周期到期 → 生成
///   全量快照，与上次序列化结果比对，有变化才推 `session.update`；
/// - 脏标记合并节流：[`MIN_PUSH_INTERVAL_MS`] 内最多推一次（流式高频事件
///   被合并，既保实时又不耗流量/免费额度）；
/// - runtime 消失（空闲退役/关闭）→ 推 `session.closed` 并清订阅。
pub(crate) fn tick(chat: &mut Chat, cx: &mut Context<Chat>) {
    let Some(st) = STATE.get() else { return };
    let n = TICKS.fetch_add(1, Ordering::Relaxed);
    let fallback_due = n % FALLBACK_EVERY_TICKS == 0;
    let entity_id = {
        let Ok(g) = st.lock() else { return };
        if !g.connected || !g.authed {
            return;
        }
        let Some(sub) = g.sub.as_ref() else { return };
        if !g.dirty && !fallback_due {
            return;
        }
        if g.dirty && !fallback_due {
            if let Some(last) = g.last_push {
                if last.elapsed() < Duration::from_millis(MIN_PUSH_INTERVAL_MS) {
                    return;
                }
            }
        }
        sub.entity_id
    };
    let rt: Option<gpui::Entity<SessionRuntime>> = chat
        .pool
        .runtimes
        .values()
        .find(|e| e.entity_id() == entity_id)
        .cloned();
    let Some(rt) = rt else {
        let Ok(mut g) = st.lock() else { return };
        let Some(sub) = g.sub.take() else { return };
        g.dirty = false;
        g.seq += 1;
        let seq = g.seq;
        drop(g);
        send_frame(&remoting::event_json(
            seq,
            json!({"type": event_type::SESSION_CLOSED, "key": sub.last_key}),
        ));
        return;
    };
    let snap = {
        let r = rt.read(cx);
        snapshot::session_snapshot(&r)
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
        g.dirty = false;
        return;
    }
    sub.last_snapshot_json = snap_json;
    sub.last_key = key.clone();
    g.dirty = false;
    g.last_push = Some(Instant::now());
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
