//! 048 P2：进程级共车池（client 1:N 所有权）。
//!
//! zed 对照（048 §1）：进程池键**不是会话**（vendor 形状+扩展清单+env
//! 指纹，不同集不共车＝扩展故障域隔离）；并发首会话单飞建连（合并为
//! 一次 spawn）；per-session demux 通道（事件按 sid 投递，无主事件丢弃
//! 留痕，zed 口径 warn 丢弃）；会话关闭 = close 实例，**进程 N=0 不杀**
//! （留给同键新会话零 spawn 复用；retire 平移在 P3）。PF 退出/崩溃时
//! node 侧 stdin EOF 自然收车（mux.mjs stdin end → shutdownAll），
//! 静态表不产生进程泄漏。
//!
//! ⚠ 陷阱实录（pi-rpc.md）：本文件与 multiplex.rs 的所有等待一律
//! `try_next()`/std 同步原语轮询形态，**禁 block_on(select_biased+Delay)**。

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

/// spawn 失败后的重试退避窗（P3 有界退避）。
const SPAWN_RETRY_BACKOFF: Duration = Duration::from_secs(2);

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;

use crate::multiplex::{MultiplexEvent, MultiplexSession, spawn};
use crate::protocol::EnvelopeIn;

/// 池键：vendor 形状 + 扩展清单指纹 + env 指纹（048 §2.3）。
/// 不同键不共车——扩展故障域与 per-session env 冲突由分车规避。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PoolKey {
    /// vendored pi 形状根（vendor_dir()；换形状 = 换车）
    vendor_root: PathBuf,
    /// multiplex.mjs 入口路径（dev assets / 落盘副本）
    script: PathBuf,
    /// 扩展清单指纹（排序去重后哈希）
    extensions_fp: u64,
    /// PF 相关 env 集合指纹（PI_FLASH_* / PF_* / PI_SUBAGENTS_* 前缀）
    env_fp: u64,
}

fn env_fingerprint() -> u64 {
    let mut pairs: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| {
            k.starts_with("PI_FLASH_") || k.starts_with("PF_") || k.starts_with("PI_SUBAGENTS_")
        })
        .collect();
    pairs.sort();
    let mut h = DefaultHasher::new();
    for (k, v) in &pairs {
        h.write(k.as_bytes());
        h.write(&[0]);
        h.write(v.as_bytes());
    }
    h.finish()
}

/// 池键计算：扩展清单 + per-session env 注入集双指纹。envs 参键是共车
/// 不串数据的一半：PF_TASK_ENDPOINT/PF_SESSION_TYPE 这类注册门 env 不同的
/// 会话（task 车 vs 用户车）不落同一进程（048 P2b）。
fn compute_key(extensions: &[String], envs: &[(String, String)]) -> Result<PoolKey, String> {
    let vendor_root = crate::vendor::vendor_dir().ok_or("vendored pi not found")?;
    let script = crate::multiplex::multiplex_script_path()?;
    let mut exts: Vec<&String> = extensions.iter().collect();
    exts.sort();
    exts.dedup();
    let mut envs: Vec<&(String, String)> = envs.iter().collect();
    envs.sort();
    let mut h = DefaultHasher::new();
    for e in &exts {
        h.write(e.as_bytes());
        h.write(&[1]);
    }
    for (k, v) in &envs {
        h.write(k.as_bytes());
        h.write(&[2]);
        h.write(v.as_bytes());
        h.write(&[3]);
    }
    Ok(PoolKey {
        vendor_root,
        script,
        extensions_fp: h.finish(),
        env_fp: env_fingerprint(),
    })
}

enum PoolState {
    /// 尚未 spawn（可发起建连）
    Idle,
    /// 建连中（单飞占位：并发 session_new 在此等待合并）
    Spawning,
    /// 就绪（进程活着，可复用）
    Ready(Arc<MultiplexSession>),
    /// 上次 spawn 失败（有界退避：2s 内到达的 session_new 直接报错不重试
    /// spawn——node 起不来时连续撞墙只会堆 IO；2s 后下次调用重试）
    Failed {
        err: String,
        failed_at: std::time::Instant,
    },
}

/// 在册会话槽位：事件通道 + 注册代号（防「关闭回执误摘同 sid 新注册」）。
/// 代号只在 register 时前进，demux 见关闭回执时按代号比对再摘。
#[derive(Clone)]
struct SessionSlot {
    tx: UnboundedSender<MultiplexEvent>,
    generation: u64,
}

struct PoolInner {
    state: Mutex<PoolState>,
    cv: Condvar,
    /// sid → per-session 事件通道（demux 目标表）
    sessions: Mutex<HashMap<String, SessionSlot>>,
    /// sid → 已发 close 的那代注册代号（见 [`SessionSlot::generation`]）：
    /// 关闭回执回来时只摘「发出 close 的那一代」，同 sid 新注册不受误伤。
    closing: Mutex<HashMap<String, u64>>,
    /// 注册代号源（见 [`SessionSlot::generation`]）
    next_generation: AtomicU64,
    /// 无主事件丢弃计数（sid 不在表；zed 口径 warn 丢弃的 PF 版）
    dropped: AtomicU64,
    /// 深度预热回执通道（[`PoolHandle::prewarm_deep`] 安装，demux 收
    /// `prewarm_done` 时投递给每个在册等待方）。2026-12-13 改多等待方：
    /// 旧版 `Option` 后到者覆盖前一个 → 启动预热与首开会话各发一次时，
    /// 先发的那个永远等不到（真机 30.8s ack timeout），而 mux 侧已按
    /// 单飞合流（同清单不重复装载），回执必须能同时喂给多位等待方。
    prewarm_ack: Mutex<Vec<oneshot::Sender<Result<u64, String>>>>,
}

impl PoolInner {
    /// 安装深度预热回执通道（多位等待方各自一条，同时收同一回执）。
    fn install_prewarm_ack(&self) -> oneshot::Receiver<Result<u64, String>> {
        let (tx, rx) = oneshot::channel();
        self.prewarm_ack.lock().unwrap().push(tx);
        rx
    }

    /// demux 收到 `prewarm_done`：`[perf]` 留痕 + 投递给所有等待方（无等待方
    /// = 只留痕；发送端已被丢 = no-op）。
    fn on_prewarm_done(&self, result: Result<u64, String>) {
        match &result {
            Ok(ms) => crate::client::ext_trace(&format!("[perf] pool prewarm deep ok mux_ms={ms}")),
            Err(e) => crate::client::ext_trace(&format!("[perf] pool prewarm deep failed: {e}")),
        }
        let waiters: Vec<_> = std::mem::take(&mut *self.prewarm_ack.lock().unwrap());
        for tx in waiters {
            let _ = tx.send(result.clone());
        }
    }

    /// 单飞建连：并发调用合并为一次 spawn。返回就绪的进程句柄。
    fn ensure_ready(self: &Arc<Self>) -> Result<Arc<MultiplexSession>, String> {
        let mut st = self.state.lock().unwrap();
        loop {
            // 前置判定：就绪直接复用；退避窗内的 Failed 直接报错；Spawning 等翻转。
            // 余下（Idle / 过窗 Failed）落「占位建连」。
            match &*st {
                PoolState::Ready(s) => return Ok(s.clone()),
                PoolState::Idle => {}
                PoolState::Failed { err, failed_at } => {
                    // 有界退避（P3）：2s 内不重试 spawn（node 起不来时连续
                    // 撞墙只会堆 IO），直接把上次错误报给调用方；过窗重试。
                    if failed_at.elapsed() < SPAWN_RETRY_BACKOFF {
                        return Err(err.clone());
                    }
                }
                PoolState::Spawning => {
                    // 其他线程在建：等待状态翻转（std 同步原语，无陷阱）
                    st = self
                        .cv
                        .wait_timeout(st, Duration::from_millis(500))
                        .unwrap()
                        .0;
                    continue;
                }
            }
            // 占位成 Spawning（单飞：后到者在上面的 Spawning 分支等）
            *st = PoolState::Spawning;
            drop(st);
            let result = spawn(std::path::Path::new("."));
            let mut st = self.state.lock().unwrap();
            match result {
                Ok((session, rx)) => {
                    let session = Arc::new(session);
                    // ⚠ start_demux 失败态在本处同锁内置（它内部不能再锁 state，
                    // 否则持锁回调＝std Mutex 自死锁）。
                    if !self.start_demux(rx) {
                        let e = "failed to spawn demux thread".to_string();
                        *st = PoolState::Failed {
                            err: e.clone(),
                            failed_at: std::time::Instant::now(),
                        };
                        self.cv.notify_all();
                        return Err(e);
                    }
                    *st = PoolState::Ready(session.clone());
                    self.cv.notify_all();
                    return Ok(session);
                }
                Err(e) => {
                    *st = PoolState::Failed {
                        err: e.clone(),
                        failed_at: std::time::Instant::now(),
                    };
                    self.cv.notify_all();
                    return Err(e);
                }
            }
        }
    }

    /// demux 线程：池级事件按 sid 投递到 per-session 通道。
    /// 轮询形态（陷阱实录）；Exited 广播全部并清表、池回 Idle（下次重建）。
    /// 返回是否成功起线程（**不在内部锁 state**：调用方持锁，回调再锁即自死锁）。
    fn start_demux(self: &Arc<Self>, mut rx: UnboundedReceiver<MultiplexEvent>) -> bool {
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("pi-multiplex-pool-demux".into())
            .stack_size(16 << 20) // 深嵌套行析构递归（client.rs 同坑）
            .spawn(move || {
                loop {
                    match rx.try_recv() {
                        Ok(MultiplexEvent::Envelope(env)) => {
                            // 深度预热回执（2026-12-10）：池级、无 sid，定向给
                            // prewarm_deep 的等待方 + [perf] 留痕，不广播
                            // （同车会话无需知道）。
                            if let EnvelopeIn::PrewarmDone { ok, error, ms } = &env {
                                me.on_prewarm_done(if *ok {
                                    Ok(ms.unwrap_or(0))
                                } else {
                                    Err(error.clone().unwrap_or_else(|| "prewarm failed".into()))
                                });
                                continue;
                            }
                            // sid 归属：Ev/SessionNewDone/SessionClosed 定向投递；
                            // mux 侧 ctrl=diag 自带 sid（048-P2c ③ 诊断线）也定向，
                            // 否则广播到同车每个会话（一辆车几条重复行）；
                            // 其余无 sid 控制面（ready/pong/fatal）广播全部在册。
                            let sid = match &env {
                                EnvelopeIn::Ev { sid, .. }
                                | EnvelopeIn::SessionNewDone { sid, .. }
                                | EnvelopeIn::SessionClosed { sid, .. } => sid.clone(),
                                EnvelopeIn::CtrlOther(v) => {
                                    match v.get("sid").and_then(|s| s.as_str()) {
                                        Some(sid) => sid.to_string(),
                                        None => {
                                            let table = me.sessions.lock().unwrap();
                                            for slot in table.values() {
                                                let _ = slot.tx.unbounded_send(
                                                    MultiplexEvent::Envelope(env.clone()),
                                                );
                                            }
                                            continue;
                                        }
                                    }
                                }
                                _ => {
                                    let table = me.sessions.lock().unwrap();
                                    for slot in table.values() {
                                        let _ = slot
                                            .tx
                                            .unbounded_send(MultiplexEvent::Envelope(env.clone()));
                                    }
                                    continue;
                                }
                            };
                            // 关闭回执 = mux 侧实例已摘（closeSession 先
                            // `sessions.delete` 再 dispose，回执必在摘后）。
                            // 见回执即摘表：`session_new` 的同 sid 重绑就是等
                            // 这张表清空——此前只在消费端弃连时才摘，重绑
                            // 每次撞满 2s 超时（2026-12-07 实测 2005ms×5，
                            // 切工具档/换模型卡顿真因）。代号比对：回执只摘
                            // 自己那代注册，不误伤同 sid 的新会话。
                            let close_ack = matches!(&env, EnvelopeIn::SessionClosed { .. });
                            let target = me.sessions.lock().unwrap().get(&sid).cloned();
                            match target {
                                Some(slot) => {
                                    if slot
                                        .tx
                                        .unbounded_send(MultiplexEvent::Envelope(env))
                                        .is_err()
                                    {
                                        // 消费端已弃（会话关了）：从表摘除，防积压
                                        me.sessions.lock().unwrap().remove(&sid);
                                    }
                                }
                                None => {
                                    let n = me.dropped.fetch_add(1, Ordering::Relaxed);
                                    if n == 0 || n % 1000 == 0 {
                                        crate::client::ext_trace(&format!(
                                            "multiplex pool 无主事件丢弃 sid={sid}（累计 {}）",
                                            n + 1
                                        ));
                                    }
                                }
                            }
                            if close_ack {
                                let closing_gen = me.closing.lock().unwrap().remove(&sid);
                                let mut table = me.sessions.lock().unwrap();
                                if closing_gen.is_some()
                                    && closing_gen == table.get(&sid).map(|slot| slot.generation)
                                {
                                    table.remove(&sid);
                                }
                            }
                        }
                        Ok(MultiplexEvent::Exited { code }) => {
                            // 进程退出：广播所有在册会话，清表，池回 Idle。
                            let mut table = me.sessions.lock().unwrap();
                            for slot in table.values() {
                                let _ = slot.tx.unbounded_send(MultiplexEvent::Exited { code });
                            }
                            table.clear();
                            drop(table);
                            let mut st = me.state.lock().unwrap();
                            if matches!(&*st, PoolState::Ready(_)) {
                                *st = PoolState::Idle;
                            }
                            me.cv.notify_all();
                            return; // demux 线程退场（下次 ensure_ready 起新的）
                        }
                        Err(e) => {
                            // Empty：空轮询等事件；Disconnected：池 rx 关（spawn 侧
                            // Drop / 进程退收尾）→ demux 退场。Exited 分支是正常
                            // 退出路径；这里兜底防孤儿线程空转。
                            if matches!(e, futures::channel::mpsc::TryRecvError::Closed) {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
            });
        spawned.is_ok()
    }

    /// 注册会话通道（同 sid 冒名拒绝，zed 口径）。
    fn register(&self, sid: &str) -> Result<UnboundedReceiver<MultiplexEvent>, String> {
        let mut table = self.sessions.lock().unwrap();
        if table.contains_key(sid) {
            return Err(format!("multiplex pool: sid `{sid}` already registered"));
        }
        let (tx, rx) = unbounded::<MultiplexEvent>();
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        table.insert(sid.to_string(), SessionSlot { tx, generation });
        Ok(rx)
    }

    fn unregister(&self, sid: &str) {
        self.sessions.lock().unwrap().remove(sid);
    }
}

/// 进程级池表（键分车）。PF 退出时静态表不 Drop——node 因 stdin EOF
/// 自然收车（见模块头），无进程泄漏。
static POOLS: OnceLock<Mutex<HashMap<PoolKey, Arc<PoolInner>>>> = OnceLock::new();

fn pools_table() -> &'static Mutex<HashMap<PoolKey, Arc<PoolInner>>> {
    POOLS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 每键句柄：app 侧共车会话的建连/关闭入口。
#[derive(Clone)]
pub struct PoolHandle {
    inner: Arc<PoolInner>,
    #[allow(dead_code)] // P2b app 接线用于日志/诊断
    key: PoolKey,
}

/// 取（必要时创建）指定扩展清单 + env 注入集对应的共车池。
/// `envs` = app 侧 spawn 时给会话注入的键值对。**池键只吃白名单**：
/// 进程级语义键（注册门/档位设置）参与分车；PF_SESSION_KEY、PF_SVC_CONFIG
/// 这类每会话唯一的身份/配置键不入键（否则永不共车）——它们仍全量透传
/// `params.env` 给 mux（process.env 覆盖），只是不影响池选择。
pub fn pool_for(extensions: &[String], envs: &[(String, String)]) -> Result<PoolHandle, String> {
    const POOL_ENV_KEYS: &[&str] = &[
        "PF_TASK_ENDPOINT",
        "PF_TASK_TOKEN",
        "PF_SESSION_TYPE",
        "PI_FLASH_DIR",
    ];
    let key_envs: Vec<(String, String)> = envs
        .iter()
        .filter(|(k, _)| POOL_ENV_KEYS.contains(&k.as_str()) || k.starts_with("PI_FLASH_SUBAGENTS"))
        .cloned()
        .collect();
    let key = compute_key(extensions, &key_envs)?;
    let mut table = pools_table().lock().unwrap();
    let inner = table
        .entry(key.clone())
        .or_insert_with(|| {
            Arc::new(PoolInner {
                state: Mutex::new(PoolState::Idle),
                cv: Condvar::new(),
                sessions: Mutex::new(HashMap::new()),
                closing: Mutex::new(HashMap::new()),
                next_generation: AtomicU64::new(1),
                dropped: AtomicU64::new(0),
                prewarm_ack: Mutex::new(Vec::new()),
            })
        })
        .clone();
    Ok(PoolHandle { inner, key })
}

impl PoolHandle {
    /// 在池上建会话（单飞 spawn + per-session 事件通道）。
    /// `params` 形状同 [`crate::multiplex`] 信封 session_new（cwd 必填）。
    pub fn session_new(
        &self,
        sid: &str,
        params: &serde_json::Value,
    ) -> Result<UnboundedReceiver<MultiplexEvent>, String> {
        // respawn 幂等（P2b）：app 重绑进程复用同 sid——旧实例还在册就先关
        // 再建（mux 侧同 sid 直接报 already exists）。等表摘除 = demux 已
        // 收到 SessionClosed 回执（mux dispose 完成）——摘表由 demux 在回执
        // 分支按代号完成（见 demux 注释），这里只等。超时强摘防挂死，残余
        // 风险（mux 侧 dispose 未完）由 session_new 报错走 Failed 重试。
        if self.inner.sessions.lock().unwrap().contains_key(sid) {
            let t0 = std::time::Instant::now();
            let acked = match self.session_close(sid) {
                Ok(()) => {
                    let deadline = t0 + std::time::Duration::from_secs(2);
                    while self.inner.sessions.lock().unwrap().contains_key(sid) {
                        if std::time::Instant::now() >= deadline {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    !self.inner.sessions.lock().unwrap().contains_key(sid)
                }
                // 池未就绪/无进程：mux 侧无实例可关，没有回执可等。
                Err(_) => false,
            };
            self.inner.unregister(sid);
            // 重绑温（切工具档/换模型的热路径）：正常应 ≤ dispose 时延；
            // 撞满 2s 说明回执没回来（mux 卡死/摘表回归），用户能感知到卡。
            crate::client::ext_trace(&format!(
                "[perf] pool session_new sid={} close-wait {:?} acked={}",
                sid.rsplit(['/', '\\']).next().unwrap_or(sid),
                t0.elapsed(),
                acked
            ));
        }
        let rx = self.inner.register(sid)?;
        let session = match self.inner.ensure_ready() {
            Ok(s) => s,
            Err(e) => {
                self.inner.unregister(sid);
                return Err(e);
            }
        };
        // 两段提交兜底：注册成功但建会话失败 → 摘表不留半挂（dsh 口径）
        if let Err(e) = session.session_new(sid, params) {
            self.inner.unregister(sid);
            return Err(e);
        }
        Ok(rx)
    }

    /// 关闭会话实例（进程留给同车其他会话；N=0 不杀——P3 retire 平移）。
    pub fn session_close(&self, sid: &str) -> Result<(), String> {
        // 先记「这代该被摘」再发 close：回执可能先于本地状态翻转到达。
        if let Some(generation) = self
            .inner
            .sessions
            .lock()
            .unwrap()
            .get(sid)
            .map(|slot| slot.generation)
        {
            self.inner
                .closing
                .lock()
                .unwrap()
                .insert(sid.to_string(), generation);
        }
        match &*self.inner.state.lock().unwrap() {
            PoolState::Ready(s) => s.session_close(sid),
            _ => Err("multiplex pool: process not ready".into()),
        }
    }

    /// 进程探活（attach 校验用）。
    pub fn ping(&self) -> Result<String, String> {
        match &*self.inner.state.lock().unwrap() {
            PoolState::Ready(s) => s.ping(),
            _ => Err("multiplex pool: process not ready".into()),
        }
    }

    /// 池上在册会话数。
    pub fn session_count(&self) -> usize {
        self.inner.sessions.lock().unwrap().len()
    }

    /// 池进程 pid（诊断/验收：多会话同 pid = 共车铁证）；未就绪 = None。
    pub fn pid(&self) -> Option<u32> {
        match &*self.inner.state.lock().unwrap() {
            PoolState::Ready(s) => s.id(),
            _ => None,
        }
    }

    /// 池进程 stderr 尾部（node OOM / 扩展 fatal 只出现在这里；进程级共享）。
    pub fn stderr_tail(&self) -> String {
        match &*self.inner.state.lock().unwrap() {
            PoolState::Ready(s) => s.stderr_tail(),
            _ => String::new(),
        }
    }

    /// 进程是否就绪。
    pub fn is_ready(&self) -> bool {
        matches!(&*self.inner.state.lock().unwrap(), PoolState::Ready(_))
    }

    /// 进程级预热：只把池进程拉到就绪（[`PoolInner::ensure_ready`] 单飞），
    /// **不建会话、不装载扩展**。已就绪 = 立即返回（幂等）；失败走 Failed
    /// 退避，不影响后续真实 spawn 的重试语义。返回 pid。
    ///
    /// ⚠ 只做这一步不够（2026-12-10 实测）：node 起来 45s 后首个
    /// session_new 仍要 3.3s——贵的是进程内**首次扩展装载**（转译 +
    /// 模块图求值，2.5~2.8s，进程级一次性），不是 node 启动。要暖到那
    /// 一层用 [`Self::prewarm_deep`]。
    pub fn prewarm(&self) -> Result<u32, String> {
        let s = self.inner.ensure_ready()?;
        Ok(s.id().unwrap_or(0))
    }

    /// 深度预热：进程拉起（单飞）后投递 `prewarm` 控制消息——mux 侧跑一次
    /// ModelRuntime 首建 + 扩展清单首装，**不建会话**（不跑 session_start、
    /// 不连 MCP、不读会话文件），产物即弃、模块图/转译缓存留在进程里。
    /// 实测（vendored pi，真实 11 路径扩展）：首次 reload 2.46~2.83s，同清单
    /// 第二次 0.08s——首个真实 session_new 因此落稳态（热池 +0.25~0.86s）。
    /// `params` 必须与真实会话同 `cwd`/`extensions`/`noExtensions`（同清单
    /// 才暖到同一批模块）。返回 (pid, 回执接收端)：回执 = `Ok(mux 侧毫秒)`
    /// / `Err`；被更晚的 prewarm 覆盖时前一个接收端被取消（等不到）。
    pub fn prewarm_deep(
        &self,
        params: &serde_json::Value,
    ) -> Result<(u32, oneshot::Receiver<Result<u64, String>>), String> {
        let s = self.inner.ensure_ready()?;
        let rx = self.inner.install_prewarm_ack();
        s.prewarm(params)?;
        Ok((s.id().unwrap_or(0), rx))
    }

    /// [`Self::prewarm_deep`] 的阻塞版（后台线程用）：轮询等回执到超时
    /// （不 block_on——pi-rpc.md 陷阱实录）。`Ok((pid, Ok(mux_ms)))` = 暖好；
    /// `Ok((pid, Err(原因)))` = mux 报错 / 回执被覆盖 / 超时；`Err` = 进程
    /// 拉不起来（走 Failed 退避，不影响后续真实 spawn 的重试语义）。
    pub fn prewarm_deep_wait(
        &self,
        params: &serde_json::Value,
        timeout: Duration,
    ) -> Result<(u32, Result<u64, String>), String> {
        let (pid, mut rx) = self.prewarm_deep(params)?;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match rx.try_recv() {
                // 本仓 futures 版 oneshot：Ok(Some(r)) = 回执到；Ok(None) =
                // 还没到；Err(Canceled) = 发送端被丢（被更晚的预热覆盖，
                // 或进程换代）
                Ok(Some(result)) => return Ok((pid, result)),
                Err(_) => {
                    return Ok((
                        pid,
                        Err("prewarm ack cancelled（被更晚的预热覆盖或进程换代）".into()),
                    ));
                }
                Ok(None) => {}
            }
            if std::time::Instant::now() >= deadline {
                return Ok((pid, Err("prewarm ack timeout".into())));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// 在池进程上给指定会话发命令（信封封装在 MultiplexSession 内）。
    pub fn send_cmd(
        &self,
        sid: &str,
        command: &crate::protocol::Command,
    ) -> Result<String, String> {
        match &*self.inner.state.lock().unwrap() {
            PoolState::Ready(s) => s.send_cmd(sid, command),
            _ => Err("multiplex pool: process not ready".into()),
        }
    }

    /// 关闭本池进程（P2b app 退出路径显式调用；正常 PF 退出靠 stdin EOF 兜底）。
    pub fn shutdown(&self) {
        if let PoolState::Ready(s) = &*self.inner.state.lock().unwrap() {
            let _ = s.shutdown();
        }
    }

    /// 全局：关闭所有池进程（退出钩子）。
    pub fn shutdown_all() {
        let table = pools_table().lock().unwrap();
        for pool in table.values() {
            if let PoolState::Ready(s) = &*pool.state.lock().unwrap() {
                let _ = s.shutdown();
            }
        }
    }
}

#[cfg(test)]
mod tests;
