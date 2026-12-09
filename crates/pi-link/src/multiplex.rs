//! 048 会话共享 node 子进程（P1）：多会话共车的 pi 侧车进程所有权。
//!
//! 设计：`docs/模块设计/048-会话共享node子进程.md`。与 [`crate::client`]
//! （一会话一进程的 legacy 管线）并行存在；P4 全量切换后才删 legacy。
//!
//! - 入口资产 `assets/multiplex.mjs`（嵌入 + 三段式落盘）：信封协议的
//!   pi 侧实现（rpc-mode.js 多会话参数化镜像），镜像关系与升级复核点见
//!   `docs/agents/pi-rpc.md`「共享 node 子进程」节。
//! - 信封编解码：[`crate::protocol::envelope`]。
//! - 本文件管线镜像 `client.rs`（writer/reader/exit-waiter/stderr tail/
//!   rpc log 同构）；差异：writer 发信封行、reader 解信封按 sid 分发、
//!   事件通道载 [`MultiplexEvent`]（含进程退出终态）。

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command as StdCommand, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use serde_json::Value;

use crate::{
    protocol::{Command, EnvelopeIn, EnvelopeOut, decode_line},
    vendor,
};

/// stderr 尾部缓冲上限（与 client.rs 同口径：崩溃原因只需尾部几行）。
const STDERR_TAIL_CAP: usize = 16 * 1024;

/// reader 线程按白名单丢弃的无消费者 WireEvent 计数（与 client.rs 的
/// DROPPED_WIRE 同口径，独立计数便于区分两条管线）。
static DROPPED_WIRE_MX: AtomicU64 = AtomicU64::new(0);

/// 共车进程事件：信封行 或 进程退出终态（通道关闭前的最后一条）。
#[derive(Debug, Clone, PartialEq)]
pub enum MultiplexEvent {
    Envelope(EnvelopeIn),
    Exited { code: Option<i64> },
}

/// 多会话共车进程句柄。方法只投递信封（fire-and-forget）；回执/事件经
/// spawn 返回的接收端按 sid 分发（1:N pump 在 P2 落地）。
pub struct MultiplexSession {
    child: Arc<Mutex<Option<Child>>>,
    cmd_tx: mpsc::Sender<String>,
    cmd_seq: AtomicU64,
    stderr_tail: Arc<Mutex<Vec<u8>>>,
}

/// `assets/multiplex.mjs` 嵌入本体（env 覆盖 → dev 资产 → 落盘三段式的
/// 最终兜底；同 app token_probe 的资产范式）。
pub const MULTIPLEX_SCRIPT: &str = include_str!("../assets/multiplex.mjs");

/// 解析 multiplex.mjs 路径（三段式：env `PI_FLASH_MULTIPLEX` 覆盖 →
/// dev 仓 assets/ → 嵌入落盘 `<数据目录>/multiplex.mjs`，内容失配自动
/// 重写——自校验，见 048 §2.1）。
pub fn multiplex_script_path() -> Result<PathBuf, String> {
    if let Ok(p) = std::env::var("PI_FLASH_MULTIPLEX") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Ok(p);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("multiplex.mjs");
    if dev.is_file() {
        return Ok(dev);
    }
    let dir = crate::paths::ensure_dir().ok_or("pi data dir unavailable")?;
    let path = dir.join("multiplex.mjs");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(MULTIPLEX_SCRIPT) {
        std::fs::write(&path, MULTIPLEX_SCRIPT)
            .map_err(|e| format!("failed to write multiplex.mjs: {e}"))?;
    }
    Ok(path)
}

/// Spawn the vendored pi in shared-multiplex mode.
///
/// 进程级 argv 只有入口脚本与 pi dist 路径；一切会话差异（cwd/扩展/模型/
/// 工具面/MCP 快照/env）都在控制面 `session_new` params 里（048 §2.3）。
/// `cwd` 是进程工作目录（会话 cwd 不依赖它），传 PF 数据目录或应用 cwd。
pub fn spawn(cwd: &Path) -> Result<(MultiplexSession, UnboundedReceiver<MultiplexEvent>), String> {
    let script = multiplex_script_path()?;
    let pi_dist_owned: PathBuf = {
        let cli = vendor::cli_path().ok_or_else(|| {
            "vendored pi not found — run `npm ci` inside vendor/pi (see PORT_PLAN.md)".to_string()
        })?;
        // pi_dist = cli 的上上级（cli = <pkg>/dist/bundle/cli.js）
        cli.parent()
            .and_then(|p| p.parent())
            .ok_or_else(|| "vendored pi dist not found".to_string())?
            .to_path_buf()
    };
    let pi_dist = pi_dist_owned.as_path();

    let node: String = vendor::node_bin();
    let node_heap_mb = client_node_heap_mb();
    let rpc_log: Option<Arc<Mutex<std::fs::File>>> = std::env::var("PI_FLASH_RPC_LOG")
        .ok()
        .filter(|p| !p.is_empty())
        .and_then(|p| {
            if let Some(parent) = Path::new(&p).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&p)
                .ok()
                .map(|f| Arc::new(Mutex::new(f)))
        });
    if let Some(log) = &rpc_log {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut f = log.lock().unwrap();
        let _ = writeln!(
            f,
            "=== spawn multiplex ts={ts} node={node} cwd={} script={} dist={} heap={node_heap_mb}",
            cwd.display(),
            script.display(),
            pi_dist.display()
        );
    }

    let mut cmd = StdCommand::new(node);
    if node_heap_mb > 0 {
        cmd.arg(format!("--max-old-space-size={node_heap_mb}"));
    }
    cmd.arg(&script).arg(pi_dist);
    // 进程 cwd：会话 cwd 在 session_new params；这里落 "." 兜底空 cwd
    // （client.rs 同款：current_dir("") Windows os error 123）。
    let cwd: &Path = if cwd.as_os_str().is_empty() {
        Path::new(".")
    } else {
        cwd
    };
    cmd.current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn multiplex pi ({}): {e}", script.display()))?;

    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take();

    // stderr drainer：尾部环形缓冲 + 可选落日志（client.rs 同构）。
    let stderr_tail: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    if let Some(mut err) = stderr {
        let tail = stderr_tail.clone();
        let log_err = rpc_log.clone();
        let pi_stderr_passthrough = std::env::var("PI_FLASH_PI_STDERR").as_deref() == Ok("1");
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            use std::io::Read as _;
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                {
                    let mut t = tail.lock().unwrap();
                    t.extend_from_slice(&buf[..n]);
                    let over = t.len().saturating_sub(STDERR_TAIL_CAP);
                    if over > 0 {
                        t.drain(..over);
                    }
                }
                if let Some(log) = &log_err {
                    let text = String::from_utf8_lossy(&buf[..n]);
                    let mut f = log.lock().unwrap();
                    let _ = write!(f, "[stderr] {text}");
                }
                if pi_stderr_passthrough {
                    let text = String::from_utf8_lossy(&buf[..n]);
                    eprint!("[pi-stderr] {text}");
                }
            }
        });
    }

    // writer thread: owns stdin（信封行已由调用方编码完成）
    let (cmd_tx, cmd_rx) = mpsc::channel::<String>();
    let log_out = rpc_log.clone();
    thread::spawn(move || {
        let mut stdin = stdin;
        for line in cmd_rx {
            if let Some(log) = &log_out {
                let mut f = log.lock().unwrap();
                let _ = writeln!(f, ">> {line}");
            }
            if stdin.write_all(line.as_bytes()).is_err() || stdin.write_all(b"\n").is_err() {
                break;
            }
            let _ = stdin.flush();
        }
    });

    // reader thread: 信封解码 → (sid, typed Event) 通道。
    // 16MB 栈：get_tree 等深嵌套行析构递归（client.rs 同坑）。
    let (event_tx, event_rx) = unbounded::<MultiplexEvent>();
    let waiter_tx = event_tx.clone();
    thread::Builder::new()
        .name("pi-multiplex-reader".into())
        .stack_size(16 << 20)
        .spawn(move || {
            for line in BufReader::new(stdout).lines() {
                // NOT `break`：一行非 UTF-8/过深 JSON 不许吞掉后续所有事件
                //（client.rs 同注释：否则表现为「按钮点了没反应」零痕迹）。
                let Ok(line) = line else {
                    if let Some(log) = &rpc_log {
                        let mut f = log.lock().unwrap();
                        let _ = writeln!(f, "=== stdout line decode error (skipped)");
                    }
                    continue;
                };
                if let Some(log) = &rpc_log {
                    let mut f = log.lock().unwrap();
                    let _ = writeln!(f, "< {line}");
                }
                match decode_line(&line) {
                    Ok(env) => {
                        // 047-P1-2 白名单同口径：无消费者 WireEvent 掐在
                        // reader，不进无界通道积压（丢弃留痕同 client.rs）。
                        if let EnvelopeIn::Ev {
                            event: crate::protocol::Event::WireEvent { kind, .. },
                            ..
                        } = &env
                        {
                            if !crate::protocol::wire_event_allowed(kind) {
                                let n = DROPPED_WIRE_MX.fetch_add(1, Ordering::Relaxed);
                                if n == 0 || n % 1000 == 0 {
                                    client_ext_trace(&format!(
                                        "multiplex wire 无消费者丢弃 kind={kind}（累计 {}）",
                                        n + 1
                                    ));
                                }
                                continue;
                            }
                        }
                        if event_tx
                            .unbounded_send(MultiplexEvent::Envelope(env))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(crate::protocol::EnvelopeError::NotJson) => {
                        // 噪声（ANSI 标题序列等）有意丢弃——wire log 已留原始行
                    }
                    Err(crate::protocol::EnvelopeError::BadShape(v)) => {
                        if let Some(log) = &rpc_log {
                            let text = v.to_string();
                            let mut f = log.lock().unwrap();
                            let _ = writeln!(
                                f,
                                "=== bad envelope shape ({} bytes): {}",
                                text.len(),
                                &text[..text.len().min(200)]
                            );
                        }
                    }
                }
            }
            if let Some(log) = &rpc_log {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let mut f = log.lock().unwrap();
                let _ = writeln!(f, "=== stdout EOF ts={ts} (reader thread end)");
            }
        })
        .expect("spawn pi multiplex reader thread");

    // exit-waiter：合成退出终态（client.rs 同构；Drop 接管后 waiter 退出
    // 不发事件——主动关闭不冒泡）。
    let child_shared: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(Some(child)));
    let waiter_child = child_shared.clone();
    thread::Builder::new()
        .name("pi-multiplex-exit-waiter".into())
        .spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(300));
                let status = {
                    let mut guard = waiter_child.lock().unwrap();
                    match guard.as_mut() {
                        Some(child) => child.try_wait().ok().flatten(),
                        None => break,
                    }
                };
                if let Some(status) = status {
                    let _ = waiter_tx.unbounded_send(MultiplexEvent::Exited {
                        code: status.code().map(i64::from),
                    });
                    break;
                }
            }
        })
        .expect("spawn pi multiplex exit waiter");

    Ok((
        MultiplexSession {
            child: child_shared,
            cmd_tx,
            cmd_seq: AtomicU64::new(0),
            stderr_tail,
        },
        event_rx,
    ))
}

/// node 堆上限 env 口径（复用 client.rs 的常量与解析，单一定义）。
fn client_node_heap_mb() -> u64 {
    crate::client::node_heap_mb_from_env().unwrap_or(crate::client::DEFAULT_NODE_HEAP_MB)
}

/// ext-ui / multiplex 链路留痕（复用 client.rs 的落盘设施）。
fn client_ext_trace(msg: &str) {
    crate::client::ext_trace(msg);
}

impl MultiplexSession {
    /// 投递任意信封行（fire-and-forget）。
    pub fn send_envelope(&self, out: &EnvelopeOut) -> Result<(), String> {
        self.cmd_tx
            .send(out.encode())
            .map_err(|_| "multiplex stdin closed".to_string())
    }

    /// 发送会话命令；返回内层关联 id（响应按它配对）。
    pub fn send_cmd(&self, sid: &str, command: &Command) -> Result<String, String> {
        let id = format!("cmd-{}", self.cmd_seq.fetch_add(1, Ordering::Relaxed));
        let record = command.to_record(&id);
        self.send_envelope(&EnvelopeOut::Cmd {
            sid: sid.to_string(),
            record,
        })?;
        Ok(id)
    }

    /// 建会话实例（完成回执 = `EnvelopeIn::SessionNewDone`；done 前该 sid
    /// 的一切 ev 不可信）。params 形状见 assets/multiplex.mjs 头注释。
    pub fn session_new(&self, sid: &str, params: &Value) -> Result<(), String> {
        self.send_envelope(&EnvelopeOut::SessionNew {
            sid: sid.to_string(),
            params: params.clone(),
        })
    }

    /// 关会话实例（完成回执 = `EnvelopeIn::SessionClosed`；进程留给同车
    /// 其他会话）。未知 sid 回 `ok:false`。
    pub fn session_close(&self, sid: &str) -> Result<(), String> {
        self.send_envelope(&EnvelopeOut::SessionClose {
            sid: sid.to_string(),
        })
    }

    /// 探活；返回 ping id（回执 = `EnvelopeIn::Pong`）。
    pub fn ping(&self) -> Result<String, String> {
        let id = format!("ping-{}", self.cmd_seq.fetch_add(1, Ordering::Relaxed));
        self.send_envelope(&EnvelopeOut::Ping { id: id.clone() })?;
        Ok(id)
    }

    /// 深度预热（回执 = `EnvelopeIn::PrewarmDone`）：只付进程内一次性
    /// 装载成本，不建会话。params 形状见 [`EnvelopeOut::Prewarm`]。
    pub fn prewarm(&self, params: &Value) -> Result<(), String> {
        self.send_envelope(&EnvelopeOut::Prewarm {
            params: params.clone(),
        })
    }

    /// 优雅退出整进程（逐会话 dispose 后 exit 0）；Drop 兜底强杀。
    pub fn shutdown(&self) -> Result<(), String> {
        self.send_envelope(&EnvelopeOut::Shutdown)
    }

    pub fn id(&self) -> Option<u32> {
        self.child.lock().unwrap().as_ref().map(Child::id)
    }

    /// stderr 尾部（崩溃原因：node OOM / unhandled rejection / 扩展 fatal）。
    pub fn stderr_tail(&self) -> String {
        let buf = self.stderr_tail.lock().unwrap();
        String::from_utf8_lossy(&buf).into_owned()
    }
}

impl Drop for MultiplexSession {
    fn drop(&mut self) {
        // take() 先把 child 从 waiter 手里拿走（它见 None 即退出）；然后
        // kill 是硬兜底——优雅路径走 shutdown()（stdin EOF 同样触发排空）。
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests;
