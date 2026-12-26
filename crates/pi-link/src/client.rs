//! Owns the pi sidecar process and its JSONL plumbing.

use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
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

use crate::protocol::{Command, Event, parse_line};
use crate::vendor;

/// stderr 尾部缓冲上限：崩溃原因（node OOM / unhandled rejection / 扩展
/// fatal）只需尾部几行，整段留存反而吃内存
const STDERR_TAIL_CAP: usize = 16 * 1024;

/// node 侧车 V8 堆缺省上限（MB）（047-内存削减 P2-1）。上限≠分配：正常
/// 运行占用不变，只在 pi 失控时把 OOM 限制在侧车进程内（stderr 尾 16KB
/// 留痕 + ensure_spawned 重启兜底），宿主不陪葬。node 缺省按机器总内存
/// 放宽（大内存 Windows 机器可到 4GB+），这里收口到 3GB——pi RPC 常态
/// 远低于此。（pub(crate)：multiplex.rs 共车进程同值，048 P1。）
pub(crate) const DEFAULT_NODE_HEAP_MB: u64 = 3072;

/// reader 线程按白名单丢弃的无消费者 WireEvent 计数（047-内存削减 P1-2）
static DROPPED_WIRE: AtomicU64 = AtomicU64::new(0);

/// ext-ui 全链路留痕（#问题卡不弹，2026-11-04 真机两次复现）：wire 送达锚点 /
/// pool 路由与 parked 队列 / bind 迁移碰撞 / ask_card 分支统一走这里。
/// release 无控制台 stderr 不可见——必须落盘 `<PF dir>/logs/ext-ui.log`，
/// 追加写、全局互斥防多线程交错；路径不可得时退 stderr。
/// 滚动为 log 类内部默认设定：单文件 1 MiB 上限、至多 2 份（base.log + base.log.1），
/// 写满即滚动；历史遗留的超大旧文件滚动时直接丢弃，不带入 .1。
const TRACE_LOG_MAX_BYTES: u64 = 1024 * 1024;

/// 滚动追加：`base.log` 达到 `max_bytes` 前移入 `base.log.1`（旧 .1 让位），
/// 磁盘占用封顶 ≈ 2×max；历史遗留超限 2 倍的旧文件直接删除。
fn append_rolling(logs_dir: &Path, base: &str, line: &str, max_bytes: u64) -> std::io::Result<()> {
    let cur = logs_dir.join(format!("{base}.log"));
    let old = logs_dir.join(format!("{base}.log.1"));
    let cur_len = std::fs::metadata(&cur).map(|m| m.len()).unwrap_or(0);
    if cur_len + line.len() as u64 > max_bytes {
        let _ = std::fs::remove_file(&old);
        if cur_len > 2 * max_bytes {
            // 历史遗留超大文件（滚动上线前的 76M/42M）不带入 .1，直接丢弃
            let _ = std::fs::remove_file(&cur);
        } else {
            std::fs::rename(&cur, &old)?;
        }
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&cur)?;
    f.write_all(line.as_bytes())
}

pub fn ext_trace(msg: &str) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _g = LOCK.lock();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let line = format!("[ext-ui] ts={ts} {msg}\n");
    if let Some(dir) = crate::paths::dir() {
        let logs = dir.join("logs");
        if std::fs::create_dir_all(&logs).is_ok()
            && append_rolling(&logs, "ext-ui", &line, TRACE_LOG_MAX_BYTES).is_ok()
        {
            return;
        }
    }
    eprint!("{line}");
}

pub struct PiSession {
    transport: SessionTransport,
    seq: AtomicU64,
}

/// 会话传输层（048 P2b）：单会话独占进程（历史形状）或共车池会话。
/// 对消费方（app 泵/send 链）同 API 同形状；stderr_tail/pid 语义一致。
enum SessionTransport {
    Solo {
        child: Arc<Mutex<Option<Child>>>,
        cmd_tx: mpsc::Sender<String>,
        stderr_tail: Arc<Mutex<Vec<u8>>>,
    },
    Pooled {
        pool: crate::multiplex_pool::PoolHandle,
        sid: String,
    },
}

/// PI_FLASH_NODE_HEAP_MB 口径（047-P2-1）：None = 未设或非法（回落
/// [`DEFAULT_NODE_HEAP_MB`]）；`Some(0)` = 显式禁用（用户显式接管堆策略）；
/// `Some(n)` = n MB。非法值不静默禁用——笔误回落缺省比裸奔安全。
fn parse_heap_mb(raw: Option<&str>) -> Option<u64> {
    raw.and_then(|v| v.trim().parse::<u64>().ok())
}

/// spawn 时读一次堆上限 env（PI_FLASH_PI_STDERR 同口径：env 只读一次）。
/// （multiplex.rs 同口径复用，048 P1。）
pub(crate) fn node_heap_mb_from_env() -> Option<u64> {
    parse_heap_mb(std::env::var("PI_FLASH_NODE_HEAP_MB").ok().as_deref())
}

/// Spawn the vendored pi in RPC mode bound to `cwd`.
///
/// Only the vendored pi is ever used (never PATH); see [`crate::vendor`].
///
/// 扩展装载归 spawn 参数（工具预设档）管：full/full+ 档自带 `-ne` + 显式
/// `-e` 精确集；default/read-only/chat-only 档不发 `-ne`（加载
/// `~/.pi/agent` 扩展与 npm 包，pi-web parity，v70.3 拍板）。全局开关已删
/// ：它在默认档路径（自定义/full）上本就无效，
/// 逃生口语义由档位系统承担。历史背景：曾恒定 `-ne` 防宿主扩展崩钉版
/// pi（系统 pi 1.0 的 auto-router.ts fatal 0.87.1 RPC），v70.3 改默认
/// 加载并把隔离降级为设置页开关。
///
/// `mount_subagents` = 宿主是否允许挂载 045 子代理扩展。工具面是 **spawn
/// 参数**（RPC 没有运行时切换）：设置-子代理页模块开关关闭时宿主传 false，
/// 扩展不挂载 ⇒ `subagent` 工具压根不注册（真机 2026-11-08：
/// 关了开关工具还在，因为旧实现在这里只看开发旗标）。开发旗标仍是兜底
/// 与门（[`crate::subagents::mount_target`]）。
///
/// `mount_taskrunner` = 宿主是否允许挂载 095-1 异步任务扩展。同款两层：
/// 宿主意愿 ∧ [`crate::taskrunner::dev_enabled`]（0.8.0 起默认开，env /
/// dev-flags.json 可显式关停）。
/// 宿主托管扩展的挂载清单（**两条 spawn 路径唯一来源**）。
///
/// 048 P2b 踩坑：这三项原先直接写在 [`spawn`] 的命令装配里，池化路径
/// （`multiplex_pool` → mux session_new params）绕过了它，导致共车会话
/// 静默丢掉 `subagent`、`pfctx_*`、`schedule_task` 工具面。
/// 挂载决策与「宿主意愿 ∧ 开发旗标」语义完全不变，只是收口成可复用函数：
/// solo 路径拼 `-e` argv，池化路径拼 `params.extensions`。
pub fn host_mount_extensions(
    mount_subagents: bool,
    mount_pfctx_manager: bool,
    mount_taskrunner: bool,
) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Some(ext) = crate::subagents::mount_target(mount_subagents) {
        out.push(ext);
    }
    // 001-4：pfctx_manager 设置工具。宿主意愿 = 设置-更多【自我调试】
    // （hub `agent.self_debug`，默认开），关掉即不挂（工具清单是 spawn 参数，
    // 切换由 app 侧仿 apply_subagent_switch 重绑生效）。
    if let Some(ext) = crate::pfctx_manager::mount_target(mount_pfctx_manager) {
        out.push(ext);
    }
    if let Some(ext) = crate::taskrunner::mount_target(mount_taskrunner) {
        out.push(ext);
    }
    // 42wm：失控刹车——保险丝而非功能，没有设置页开关，只看开发旗标；
    // 放在 taskrunner 之后，两条 spawn 路径（solo / 池化）自动都挂上。
    if let Some(ext) = crate::runaway_guard::mount_target() {
        out.push(ext);
    }
    out
}

pub fn spawn(
    cwd: &Path,
    extra_args: &[&str],
    envs: &[(String, String)],
    mount_subagents: bool,
    mount_pfctx_manager: bool,
    mount_taskrunner: bool,
) -> Result<(PiSession, UnboundedReceiver<Event>), String> {
    let cli = vendor::cli_path().ok_or_else(|| {
        "vendored pi not found — run `npm ci` inside vendor/pi (see PORT_PLAN.md)".to_string()
    })?;

    let node: String = vendor::node_bin();
    // 047-P2-1：V8 堆上限（MB）。spawn 时读一次（PI_FLASH_PI_STDERR 同口径
    // ——env 只读一次）；缺省 3072、0=显式禁用、非法值回落缺省。解析提前到
    // 日志行之前：=== spawn 行带 heap=…，验收自动化可直接断言生效值。
    let node_heap_mb = node_heap_mb_from_env().unwrap_or(DEFAULT_NODE_HEAP_MB);
    // Optional wire log (PI_FLASH_RPC_LOG=<path>): every spawn records its
    // full command line, then ">> " outgoing / "< " incoming lines and the
    // child's stderr — diagnosis for "RPC works in probes, dead in the app".
    // Off by default; scripts/dev.sh turns it on per launch.
    let rpc_log: Option<std::sync::Arc<std::sync::Mutex<std::fs::File>>> =
        std::env::var("PI_FLASH_RPC_LOG")
            .ok()
            .filter(|p| !p.is_empty())
            .and_then(|p| {
                // create(true) doesn't make parent dirs; the path may be
                // relative to the OPENED PROJECT's cwd, so make sure it exists
                if let Some(parent) = std::path::Path::new(&p).parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&p)
                    .ok()
                    .map(|f| std::sync::Arc::new(std::sync::Mutex::new(f)))
            });
    if let Some(log) = &rpc_log {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut f = log.lock().unwrap();
        let _ = writeln!(
            f,
            "=== spawn ts={ts} node={node} cwd={} args={extra_args:?} cli={} heap={node_heap_mb}",
            cwd.display(),
            cli.display()
        );
    }
    let mut cmd = StdCommand::new(node);
    // cwd 兜底：无项目/草稿会话的 cwd 可能为空——`current_dir("")` 在
    // Windows 直接 os error 123（文件名语法不正确），pi 一次都起不来
    // （L3 隔离实例实测 2026-11-03：全部 spawn 静默失败，ext/工具面全哑）。
    // 落到进程当前目录（boot 侧已重定向数据目录，无 projects 语境）。
    let cwd: &Path = if cwd.as_os_str().is_empty() {
        &Path::new(".")
    } else {
        cwd
    };
    // no baked-in --no-session: fresh spawns persist by default (pi-web
    // parity: sessions are resumable); pass ["--session", <path>] to resume
    // 047-P2-1：node 自己的 flag 必须在脚本路径之前——cli.js
    // 之后的 argv 全归 pi。0=禁用（不插旗）。
    if node_heap_mb > 0 {
        cmd.arg(format!("--max-old-space-size={node_heap_mb}"));
    }
    cmd.arg(&cli);
    cmd.args(["--mode", "rpc"])
        .args(extra_args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    // stderr 恒 piped + 尾部缓冲：pi fatal（扩展崩溃 / node OOM /
    // unhandled rejection）只出现在这里——之前 Stdio::null()（仅
    // PI_FLASH_RPC_LOG 时才接）时进程死亡完全无迹可寻。
    cmd.stderr(Stdio::piped());
    // 042-1：**不再注入 env、不再挂 pf-providers 扩展**。凭据由 pi 自己从
    // auth.json 的标记条目执行 `pif-secret` 取回（钥匙库），模型定义由 pi
    // 自己读 models.json。spawn 只负责起进程。
    // 045 M1：subagent 扩展。宿主意愿（PF 设置-子代理页模块开关）与开发
    // 旗标都开着、且文件存在才挂（`-ne` 下显式 `-e` 仍生效），模型因此多出
    // `subagent` 工具；不挂只是没有该工具，不影响启动。工具清单是 spawn 参数，
    // 关掉开关要重绑进程才消失（app 侧 `Chat::apply_subagent_switch`）。
    for ext in host_mount_extensions(mount_subagents, mount_pfctx_manager, mount_taskrunner) {
        cmd.arg("-e").arg(ext);
    }
    // 执行域（90-6）唯一例外：PF_SVC_CONFIG = 宿主自带 shim 的配置指针（无凭据）
    if !envs.is_empty() {
        cmd.envs(envs.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn vendored pi ({}): {e}", cli.display()))?;

    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take();

    // stderr drainer：常驻（而非仅 wire log 时），写尾部环形缓冲 + 可选落日志
    let stderr_tail: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    if let Some(mut err) = stderr {
        let tail = stderr_tail.clone();
        let log_err = rpc_log.clone();
        // PI_FLASH_PI_STDERR=1：pi 侧 stderr（扩展 console.error 等）直通
        // 宿主 stderr——插件通信排障用（[wxbridge] 等）。env 门控，
        // 缺省关闭：release 零输出烟测门禁不变。（env 只读一次——drainer
        // 是 4KB 块的热循环，逐块 env::var 白付系统调用，047-内存削减 P0-7）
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

    // writer thread: owns pi's stdin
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

    // reader thread: parse JSONL into typed events
    let (event_tx, event_rx) = unbounded::<Event>();
    // waiter 的 sender 克隆要在 reader spawn 前取（reader 会 move 走原值）
    let waiter_tx = event_tx.clone();
    // 16MB stack: get_tree 的会话树是深层嵌套（每条 entry 一层），而
    // serde_json::Value 的析构是递归的——3000 条 entry 的会话在默认
    // 2MiB 线程栈上会溢出。std::thread::spawn 默认就是 2MiB。
    thread::Builder::new()
        .name("pi-rpc-reader".into())
        .stack_size(16 << 20)
        .spawn(move || {
            for line in BufReader::new(stdout).lines() {
                // NOT `break`: one non-UTF-8 line (or a JSON value too deep for
                // the parser) would silently kill every LATER event — that is
                // how a missing get_tree / fork response becomes "the button
                // does nothing" with no trace anywhere.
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
                match parse_line(&line) {
                    Some(event) => {
                        // 047-P1-2 kind 白名单：无消费者 WireEvent 掐在 reader
                        //（白名单依据见 wire::wire_event_allowed），不进无界
                        // 通道积压。丢弃走 ext_trace 文件留痕（首条 + 每
                        // 1000 条），wire log 不受影响（原始行在解析前已落）。
                        if let Event::WireEvent { kind, .. } = &event {
                            if !crate::protocol::wire_event_allowed(kind) {
                                let n = DROPPED_WIRE.fetch_add(1, Ordering::Relaxed);
                                if n == 0 || n % 1000 == 0 {
                                    ext_trace(&format!(
                                        "wire 无消费者丢弃 kind={kind}（累计 {}）",
                                        n + 1
                                    ));
                                }
                                continue;
                            }
                        }
                        // ext-ui 链路留痕（2026-11-04 #问题卡不弹）：阻塞类
                        // extension_ui_request 一旦在宿主侧被吞，pi 永久挂起且
                        // 界面零痕迹——本行是链路最上游的「确已送达」锚点，
                        // 与 pool/ask_card 的下游 trace 用同一前缀可对账。
                        if let Event::ExtensionUi(req) = &event {
                            use crate::protocol::ExtUiMethod;
                            let m = match &req.method {
                                ExtUiMethod::Select { .. } => "select",
                                ExtUiMethod::Confirm { .. } => "confirm",
                                ExtUiMethod::Input { .. } => "input",
                                ExtUiMethod::Editor { .. } => "editor",
                                _ => "fire-and-forget",
                            };
                            ext_trace(&format!("wire: id={} method={m}", req.id));
                        }
                        if event_tx.unbounded_send(event).is_err() {
                            break;
                        }
                    }
                    None => {
                        // pi-web parity 依赖的响应（get_tree/fork/get_messages）
                        // 走到这里就是被解析器丢掉了——wire log 留痕，否则
                        // 「按钮点了没反应」在界面上完全无迹可寻
                        if let Some(log) = &rpc_log {
                            let mut f = log.lock().unwrap();
                            let _ = writeln!(
                                f,
                                "=== unparsed ({} bytes): {}",
                                line.len(),
                                &line[..line.len().min(200)]
                            );
                        }
                    }
                }
                // non-JSON noise (ANSI title sequences etc.) is intentionally dropped
            }
            if let Some(log) = &rpc_log {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let mut f = log.lock().unwrap();
                let _ = writeln!(f, "=== stdout EOF ts={ts}");
            }
        })
        .expect("spawn pi rpc reader thread");

    // 进程句柄挂到共享锁后：exit-waiter 跨线程 reap 退出码（std 无法在
    // 别的线程 wait()），Drop 时 take() 接管击杀——waiter 见 None 即退出，
    // 主动关闭不发死亡事件
    let child_shared: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(Some(child)));
    let waiter_child = child_shared.clone();
    thread::Builder::new()
        .name("pi-rpc-exit-waiter".into())
        .spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(300));
                let status = {
                    let mut guard = waiter_child.lock().unwrap();
                    match guard.as_mut() {
                        Some(child) => child.try_wait().ok().flatten(),
                        None => break, // Drop 已接管（主动关闭）：不发死亡事件
                    }
                };
                if let Some(status) = status {
                    // 合成事件：进程死亡不再只是 stdout 静默关闭。发完后本线程
                    // 掉落 sender——通道在 reader 也收尾后才关闭，app 侧 pump
                    // 尾部先拿到退出码再走轮终收尾。
                    let _ = waiter_tx.unbounded_send(Event::ProcessExited {
                        code: status.code().map(i64::from),
                    });
                    break;
                }
            }
        })
        .expect("spawn pi rpc exit waiter");

    Ok((
        PiSession {
            transport: SessionTransport::Solo {
                child: child_shared,
                cmd_tx,
                stderr_tail,
            },
            seq: AtomicU64::new(0),
        },
        event_rx,
    ))
}

impl PiSession {
    /// Send a command; returns the correlation id used for its response.
    pub fn send(&self, command: &Command) -> Result<String, String> {
        match &self.transport {
            SessionTransport::Solo { cmd_tx, .. } => {
                let id = format!("cmd-{}", self.seq.fetch_add(1, Ordering::Relaxed));
                let record = command.to_record(&id);
                cmd_tx
                    .send(record.to_string())
                    .map_err(|_| "pi stdin closed".to_string())?;
                Ok(id)
            }
            SessionTransport::Pooled { pool, sid } => pool.send_cmd(sid, command),
        }
    }

    pub fn id(&self) -> Option<u32> {
        match &self.transport {
            SessionTransport::Solo { child, .. } => child.lock().unwrap().as_ref().map(Child::id),
            SessionTransport::Pooled { pool, .. } => pool.pid(),
        }
    }

    /// stderr 尾部（崩溃原因：node OOM / unhandled rejection / 扩展 fatal
    /// 只出现在这里）。进程死亡轮终时由 app 侧留痕。共车路径 = 池进程级
    /// 尾部（同车会话共享同一段）。
    pub fn stderr_tail(&self) -> String {
        match &self.transport {
            SessionTransport::Solo { stderr_tail, .. } => {
                let buf = stderr_tail.lock().unwrap();
                String::from_utf8_lossy(&buf).into_owned()
            }
            SessionTransport::Pooled { pool, .. } => pool.stderr_tail(),
        }
    }

    /// 池会话退役（048 P3 retire 平移）：发 session_close 让 mux dispose
    /// 会话实例（进程留给同车其他会话，N=0 不杀）。Solo 路径 no-op——
    /// 进程生命周期归 Drop（kill）。
    pub fn session_close_pooled(&self) -> Result<(), String> {
        match &self.transport {
            SessionTransport::Solo { .. } => Ok(()),
            SessionTransport::Pooled { pool, sid } => pool.session_close(sid),
        }
    }
}

/// 共车路径 spawn（048 P2b）：在 MultiplexPool 上建会话，返回与 [`spawn`]
/// 同形状的 `(PiSession, Event rx)`，app 消费方无感切换。
///
/// `params` 形状同 mux 信封 session_new（cwd 必填；extensions/tools/
/// excludeTools/model/thinking/env…）；扩展清单从 `params.extensions` 读出
/// 参与池键。控制面（Ready/Pong/SessionNewDone/SessionClosed/Crashed）在
/// 适配线程吞掉；`Exited` → 掉落 tx = app 泵看到 EOF——与单会话进程退出
/// 同形状，死亡轮终/重绑逻辑天然兼容（P3 崩溃重连语义在池内做）。
pub fn spawn_pooled(
    sid: &str,
    params: &serde_json::Value,
    envs: &[(String, String)],
) -> Result<(PiSession, UnboundedReceiver<Event>), String> {
    let extensions: Vec<String> = params
        .get("extensions")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let pool = crate::multiplex_pool::pool_for(&extensions, envs)?;
    let mut mux_rx = pool.session_new(sid, params)?;
    let session = PiSession {
        transport: SessionTransport::Pooled {
            pool,
            sid: sid.to_string(),
        },
        seq: AtomicU64::new(0),
    };
    let (event_tx, event_rx) = unbounded::<Event>();
    thread::Builder::new()
        .name("pi-mux-adapter".into())
        .spawn(move || {
            // 陷阱实录（048 P1）：futures-channel 的 try_recv 返回
            // Result<T, TryRecvError>（无 Option 包装），轮询 50ms。
            let mut first_ev = true;
            loop {
                // app 侧 rx 已弃（会话关/退役）：立即退场，不等下一条事件——
                // 无事件时 unbounded_send 永远不执行，会让本线程 50ms 空转常驻。
                if event_tx.is_closed() {
                    break;
                }
                match mux_rx.try_recv() {
                    Ok(crate::multiplex::MultiplexEvent::Envelope(
                        crate::protocol::EnvelopeIn::Ev { event, .. },
                    )) => {
                        // 048-P2c 诊断：footer 真机 setStatus 全灭（ext-ui.log
                        // 新实例窗口零 PARKED/route），两行定位断点——首条事件
                        // 到达 = 适配线程在收；ExtensionUi 到达 = 扩展在发。
                        // 两行都没有 = 事件没出 mux/池 demux。
                        if first_ev {
                            first_ev = false;
                            ext_trace(&format!(
                                "pool-ev: first event {:?}",
                                std::mem::discriminant(&event)
                            ));
                        }
                        if let crate::protocol::Event::ExtensionUi(req) = &event {
                            ext_trace(&format!("pool-ev: ui method={:?}", req.method));
                        }
                        if event_tx.unbounded_send(event).is_err() {
                            break; // app 泵已弃（会话关闭）：停止转发
                        }
                    }
                    // 048-P2c ③ 探针：multiplex.mjs 发 ctrl=diag（扩展装载/ ui 调用点），
                    // 控制面默认吞掉，这里顺手落 ext-ui.log。
                    Ok(crate::multiplex::MultiplexEvent::Envelope(
                        crate::protocol::EnvelopeIn::CtrlOther(v),
                    )) => {
                        if v.get("ctrl").and_then(|c| c.as_str()) == Some("diag") {
                            ext_trace(&format!("pool-diag: {v}"));
                        }
                    }
                    Ok(crate::multiplex::MultiplexEvent::Envelope(_)) => {} // 控制面吞
                    Ok(crate::multiplex::MultiplexEvent::Exited { .. }) => break, // EOF
                    Err(futures::channel::mpsc::TryRecvError::Empty) => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(futures::channel::mpsc::TryRecvError::Closed) => break,
                }
            }
        })
        .map_err(|e| format!("spawn mux adapter thread: {e}"))?;
    Ok((session, event_rx))
}

impl Drop for PiSession {
    fn drop(&mut self) {
        match &mut self.transport {
            SessionTransport::Solo { child, .. } => {
                // take() 先把 child 从 waiter 手里拿走（它见 None 即退出）；
                // closing stdin requests orderly shutdown; kill is the hard
                // fallback
                if let Some(mut child) = child.lock().unwrap().take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
            // 共车会话：进程归池（同车其他会话在用），Drop 不碰进程；
            // 主动退役走 retire 的 session_close（P3 平移），异常 Drop 留
            // 实例在册 → 下次同 sid session_new 走幂等重建。
            SessionTransport::Pooled { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests;
