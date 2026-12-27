//! 101 远程 APP：PF 侧 WS 工作线程。
//!
//! 拓扑：PF(host) 出站连 relay（`wss://<relay>?code=…&role=host`），挂在
//! Durable Object 上等手机 APP(guest) 配对；配对后二进制帧原样互转。
//!
//! 单线程阻塞循环（`std::thread`）：
//! 连接（TCP 6s / TLS 8s 超时）→ 读帧（25ms 读超时轮询出站队列）→
//! 断线退避重连（1s→30s，±20% 抖动）。所有入站事件经 unbounded channel
//! 送回主线程（[`GatewayEvent`]），本模块不触碰任何 Chat 状态。
//! 回调通道（relay 控制面、二进制帧）由主线程 `remote::mod` 消费。

use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::channel::mpsc::UnboundedSender;
use pi_link::remoting::{self, MAX_FRAME_BYTES, RelayControl};
use tungstenite::Message;
use tungstenite::protocol::WebSocket;
use tungstenite::stream::MaybeTlsStream;

/// 主线程 → 工作线程。
#[derive(Debug)]
pub(super) enum Outbound {
    /// 一条待发送的 JSON 文本帧
    Frame(String),
}

/// 工作线程 → 主线程。
#[derive(Debug)]
pub(super) enum GatewayEvent {
    /// WS 握手成功（relay 已接收 host 注册）
    Connected,
    /// 连接断开（工作线程会自动退避重连）
    Disconnected(String),
    /// relay 文本控制帧（paired / peer-lost）
    Relay(RelayControl),
    /// guest → host 的二进制帧（一条 JSON 对象）
    Frame(Vec<u8>),
}

const DIAL_TIMEOUT: Duration = Duration::from_secs(6);
const TLS_TIMEOUT: Duration = Duration::from_secs(12);
const READ_POLL: Duration = Duration::from_millis(25);

/// 启动工作线程（`start` 时调用一次）。
pub(super) fn spawn(
    relay: String,
    code: String,
    out_rx: Receiver<Outbound>,
    ev_tx: UnboundedSender<GatewayEvent>,
) {
    let res = std::thread::Builder::new()
        .name("pf-remote-ws".into())
        .spawn(move || worker_loop(relay, code, out_rx, ev_tx));
    if let Err(e) = res {
        pi_link::client::ext_trace(&format!("remote: 工作线程启动失败: {e}"));
    }
}

fn worker_loop(
    relay: String,
    code: String,
    out_rx: Receiver<Outbound>,
    ev_tx: UnboundedSender<GatewayEvent>,
) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let started = Instant::now();
        let reason = match run_session(&relay, &code, &out_rx, &ev_tx) {
            Ok(r) => r,
            Err(e) => e,
        };
        let _ = ev_tx.unbounded_send(GatewayEvent::Disconnected(reason.clone()));
        if started.elapsed() >= Duration::from_secs(10) {
            backoff = Duration::from_secs(1);
        }
        pi_link::client::ext_trace(&format!("remote: WS 断开（{reason}），{backoff:?} 后重连"));
        std::thread::sleep(backoff + jitter(backoff));
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

/// ±20% 抖动（用时钟纳秒做廉价随机源，不引 rand）。
fn jitter(d: Duration) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.subsec_nanos())
        .unwrap_or(0);
    let span = (d.as_millis() as u64 * 40 / 100).max(1);
    Duration::from_millis(nanos as u64 % span)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct ParsedUrl {
    tls: bool,
    host: String,
    port: u16,
}

fn build_url(relay: &str, code: &str) -> String {
    let sep = if relay.contains('?') { '&' } else { '?' };
    format!("{relay}{sep}code={code}&role=host")
}

fn parse_ws_url(url: &str) -> Result<ParsedUrl, String> {
    let (tls, rest) = if let Some(r) = url.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("ws://") {
        (false, r)
    } else {
        return Err("relay 地址必须以 wss:// 或 ws:// 开头".into());
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    if authority.is_empty() {
        return Err("relay 地址缺少主机".into());
    }
    // 支持 [::1]:port / host:port / host
    let (host, port_str) = if let Some(rest) = authority.strip_prefix('[') {
        match rest.split_once(']') {
            Some((h, tail)) => (h.to_string(), tail.strip_prefix(':')),
            None => return Err("relay 地址 IPv6 括号不完整".into()),
        }
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (authority.to_string(), None),
        }
    };
    let port = match port_str {
        Some(p) => p.parse::<u16>().map_err(|_| "relay 端口非法".to_string())?,
        None => {
            if tls {
                443
            } else {
                80
            }
        }
    };
    Ok(ParsedUrl { tls, host, port })
}

fn dial_tcp(p: &ParsedUrl) -> Result<TcpStream, String> {
    let addrs: Vec<_> = (p.host.as_str(), p.port)
        .to_socket_addrs()
        .map_err(|e| format!("解析域名 {} 失败: {e}", p.host))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("{} 无可用地址", p.host));
    }
    let mut last = String::from("未知错误");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, DIAL_TIMEOUT) {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => last = format!("{addr} {e}"),
        }
    }
    Err(format!("TCP 连接失败（{last}）"))
}

fn set_read_timeout(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, d: Duration) {
    #[allow(unreachable_patterns)]
    match ws.get_mut() {
        MaybeTlsStream::Plain(s) => {
            let _ = s.set_read_timeout(Some(d));
        }
        MaybeTlsStream::Rustls(tls) => {
            let _ = tls.get_mut().set_read_timeout(Some(d));
        }
        _ => {}
    }
}

struct Conn {
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
}

fn connect(relay: &str, code: &str) -> Result<Conn, String> {
    let url = build_url(relay, code);
    let parsed = parse_ws_url(&url)?;
    let stream = dial_tcp(&parsed)?;
    let _ = stream.set_read_timeout(Some(TLS_TIMEOUT));
    let _ = stream.set_write_timeout(Some(TLS_TIMEOUT));
    let (mut ws, _resp) = if parsed.tls {
        tungstenite::client_tls_with_config(url, stream, None, None)
            .map_err(|e| format!("TLS/WS 握手失败: {e}"))?
    } else {
        tungstenite::client::client(url, MaybeTlsStream::Plain(stream))
            .map_err(|e| format!("WS 握手失败: {e}"))?
    };
    set_read_timeout(&mut ws, READ_POLL);
    Ok(Conn { ws })
}

/// 一次连接会话；返回断开原因（`Ok(reason)` 也走重连）。
fn run_session(
    relay: &str,
    code: &str,
    out_rx: &Receiver<Outbound>,
    ev_tx: &UnboundedSender<GatewayEvent>,
) -> Result<String, String> {
    let mut conn = connect(relay, code)?;
    let _ = ev_tx.unbounded_send(GatewayEvent::Connected);
    let mut last_inbound = Instant::now();
    let mut last_ping = Instant::now();
    loop {
        // 1) 发主线程排队的出站帧
        loop {
            match out_rx.try_recv() {
                Ok(Outbound::Frame(text)) => {
                    // 数据面必须走二进制帧：relay 只把二进制原样转对端，
                    // 文本帧仅放行 WebRTC candidate
                    conn.ws
                        .send(Message::binary(text.into_bytes()))
                        .map_err(|e| format!("写帧失败: {e}"))?;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok("出站队列已关闭".into()),
            }
        }
        // 2) 心跳
        if last_ping.elapsed() >= Duration::from_millis(remoting::PING_INTERVAL_MS) {
            last_ping = Instant::now();
            let ping = remoting::ping_json(now_ms()).to_string();
            conn.ws
                .send(Message::binary(ping.into_bytes()))
                .map_err(|e| format!("心跳发送失败: {e}"))?;
        }
        // 3) 读（25ms 超时 = 轮询节拍）
        match conn.ws.read() {
            Ok(msg) => {
                last_inbound = Instant::now();
                match msg {
                    Message::Text(text) => {
                        if let Some(ctl) = remoting::parse_relay_control(text.as_str()) {
                            let _ = ev_tx.unbounded_send(GatewayEvent::Relay(ctl));
                        }
                    }
                    Message::Binary(bytes) => {
                        if bytes.len() > MAX_FRAME_BYTES {
                            return Err("入站帧超限".into());
                        }
                        let _ = ev_tx.unbounded_send(GatewayEvent::Frame(bytes.to_vec()));
                    }
                    Message::Ping(payload) => {
                        conn.ws
                            .send(Message::Pong(payload))
                            .map_err(|e| format!("Pong 发送失败: {e}"))?;
                    }
                    Message::Pong(_) => {}
                    Message::Close(_) => return Err("relay 关闭连接".into()),
                    Message::Frame(_) => {}
                }
            }
            Err(tungstenite::Error::Io(e))
                if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut =>
            {
                if last_inbound.elapsed() >= Duration::from_millis(remoting::IDLE_TIMEOUT_MS) {
                    return Err("心跳超时（65s 无入站）".into());
                }
            }
            Err(e) => return Err(format!("读失败: {e}")),
        }
    }
}
