//! 095-0-A 唤醒器：总线批次 → 三分支投递。
//!
//! **Wake 是唯一的模型唤醒通路**（宪法级：任何后台事件都不许绕过这里裸发
//! Prompt）。三条分支（095-0 §4-A）：
//!
//! | 目标状态 | 动作 | 理由 |
//! |---|---|---|
//! | 在池 · 有进程 · 非 observer | 摘要进 090 本地队列（`inject_event_message`） | 与用户输入同一条护栏：忙时排队、空闲即发 |
//! | 在池 · 但事件只是视图信号（`Delivery::View`） | 只记账（T3 面板自己读台账投影） | 任务 started/updated 不该占模型视线 |
//! | 不在池但**曾是本池成员**（tab 快照还在） | `open_session` 秒开重开，摘要进待投队列 | 047 空闲退役的对称面：退役是省内存，不是断线 |
//! | 从没见过（或只有广播） | 只记台账 | 事件不能凭空造进程（外部写手可能塞任意路径） |
//!
//! observer（044-0 子代理观察窗）永不注入：它没有输入通道，注入 = 第二驱动。
//!
//! 退役豁免闸（095-0 §4-A）：待投/已投未兑现的会话在 [`WAKE_EXEMPT_TTL`]
//! 内不退役。否则「唤醒 → 30s 任务快窗又退役 → 再唤醒」会打成循环，且
//! 刚注入的消息跟着 runtime 一起被丢。
//!
//! gen fencing 的判定（[`gen_allows`]）在这里就位：S7 的 `task.started` 入总线时
//! 记下这一代（`started_gen`），`task.settled` 到达时拿**开场那一代**与当前分支
//! 代号比——fork 后旧代的完成只进历史视图，不注入新分支。A 期两者恒 0 全放行；
//! 095-0-C 把真 gen 放进 `SessionRuntime` 后，过期批次自动降级。

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant, SystemTime};

use super::Chat;
use crate::services::eventbus::{Delivery, PUMP_BATCH_LIMIT, WakeBatch};

/// 待投/已投未兑现的会话保持「有用」的时长：覆盖一轮 pi 处理 + 一次合批，
/// 超过它就认为这条唤醒已经没人兑现（会话被关、pi 崩了），放行退役。
pub(crate) const WAKE_EXEMPT_TTL: Duration = Duration::from_secs(120);
/// 台账保留条数（只排障用，不是事实源——事实源在会话文件/任务台账里）
const LEDGER_LIMIT: usize = 100;
/// started→settled 的 gen 台账上限（超了就清空，丢精度不丢唤醒）
const STARTED_GEN_LIMIT: usize = 512;

/// 批次该走哪条分支（纯函数，单测钉死）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WakeAction {
    /// 注入：目标在池有进程，摘要进本地队列
    Inject,
    /// 刷新：只让目标重读磁盘尾部（S2）
    Refresh,
    /// 重开：曾是本池成员、已退役
    Reopen,
    /// 视图：只记录 gen 台账，不惊动会话（task.started / task.updated）
    View,
    /// 静默：在池但无输入通道（observer 观察窗 / 无进程）
    Silent,
    /// 不认识的目标：只记账
    Missing,
}

pub(crate) fn wake_action(
    in_pool: bool,
    has_process: bool,
    observer: bool,
    known: bool,
    delivery: Delivery,
) -> WakeAction {
    // 视图信号到哪都只是视图：不注入、不重读、不 spawn
    if delivery == Delivery::View {
        return WakeAction::View;
    }
    if in_pool {
        if observer || !has_process {
            return WakeAction::Silent;
        }
        return match delivery {
            Delivery::Wake => WakeAction::Inject,
            Delivery::Refresh => WakeAction::Refresh,
            // 上面已提前返回；这里只是让 match 完整（新增语义必须显式处理）
            Delivery::View => WakeAction::View,
        };
    }
    // 只有「唤醒」值得开进程；刷新一个不在池的会话 = 白付一次 spawn
    match (delivery, known) {
        (Delivery::Wake, true) => WakeAction::Reopen,
        _ => WakeAction::Missing,
    }
}

/// gen fencing（095-0-C）：事件代号与当前分支代号**相等**才放行。
/// 小于 = 父分支遗留（fork 后不得进子分支语境）；大于 = 别的分支先跑到了
/// 下一代（本会话还没跟上，同样不可信）。
pub(crate) fn gen_allows(event_gen: u64, current_gen: u64) -> bool {
    event_gen == current_gen
}

/// 待投（`text = Some`）或已投未兑现（`text = None`）的唤醒。
pub(crate) struct PendingWake {
    pub(crate) text: Option<String>,
    pub(crate) at: Instant,
}

/// 一条台账（只读排障面：pif-ui / 日志看得到「事件来过、走的哪条、迟了多久」）。
pub(crate) struct LedgerEntry {
    pub(crate) at_ms: u64,
    pub(crate) action: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) target: Option<String>,
    pub(crate) events: usize,
    pub(crate) event_id: String,
    /// 入总线 → 投递的延迟（095-1 §10 唤醒预算 p95 < 1.5s 的现场证据）
    pub(crate) latency_ms: u64,
}

/// 唤醒器状态（`Chat` 直属字段；总线接收端 + 待投 + gen 台账 + 台账记录）。
pub(crate) struct WakeState {
    pub(crate) rx: std::sync::mpsc::Receiver<WakeBatch>,
    pending: HashMap<String, PendingWake>,
    /// taskId → 开始那一代（`task.started` 盖章；settled 时比对后删）
    started_gen: HashMap<String, u64>,
    pub(crate) ledger: VecDeque<LedgerEntry>,
    pub(crate) stats: WakeStats,
}

#[derive(Default)]
pub(crate) struct WakeStats {
    pub(crate) batches: u64,
    pub(crate) injected: u64,
    pub(crate) refreshed: u64,
    pub(crate) reopened: u64,
    pub(crate) viewed: u64,
    pub(crate) silent: u64,
    pub(crate) missing: u64,
    pub(crate) dropped_gen: u64,
}

impl WakeState {
    pub(crate) fn start() -> Self {
        Self {
            rx: crate::services::eventbus::start(),
            pending: HashMap::new(),
            started_gen: HashMap::new(),
            ledger: VecDeque::new(),
            stats: WakeStats::default(),
        }
    }

    /// `task.started` 入账：记下「这个任务出生在哪一代」，settled 时据此判 fork。
    /// 给 `task.started` 盖章：事件没带代号（S7 的常态——watcher 线程不知道
    /// 会话代数）时用**到达时**目标会话的当前代号。到达时刻即 PF 首次观测
    /// 到「这个任务开始了」，此后 fork 出的新分支不该再收到它。
    fn note_started_gens(&mut self, batch: &WakeBatch, current: u64) {
        for ev in &batch.events {
            if ev.kind != "task.started" {
                continue;
            }
            if let Some(id) = task_id_of(ev) {
                let stamp = if ev.branch_gen > 0 {
                    ev.branch_gen
                } else {
                    current
                };
                self.started_gen.insert(id.to_string(), stamp);
            }
        }
        // 队列超容（大量 started 而没 settled：进程被杀/台账被外部截断）：
        // 整表清空比 O(n) 摘最老更便宜，丢的是 fencing 精度不是唤醒
        if self.started_gen.len() > STARTED_GEN_LIMIT {
            self.started_gen.clear();
        }
    }

    /// 整批是否放行：每条的代号取「开始那一代」（有记录）否则取事件自带。
    fn batch_gen_allows(&self, batch: &WakeBatch, current: u64) -> bool {
        batch_allows(&batch.events, &self.started_gen, current)
    }

    /// settled 之后这条任务结束，gen 台账不必再留着。
    fn forget_settled(&mut self, batch: &WakeBatch) {
        for ev in &batch.events {
            if ev.kind != "task.settled" {
                continue;
            }
            if let Some(id) = task_id_of(ev) {
                self.started_gen.remove(id);
            }
        }
    }

    /// 退役豁免：该会话有未兑现的唤醒。
    pub(crate) fn exempt(&self, key: &str) -> bool {
        self.pending
            .get(key)
            .is_some_and(|p| p.at.elapsed() < WAKE_EXEMPT_TTL)
    }

    fn note(&mut self, key: String, text: Option<String>) {
        self.pending.insert(
            key,
            PendingWake {
                text,
                at: Instant::now(),
            },
        );
    }

    fn push_ledger(&mut self, action: &'static str, batch: &WakeBatch) {
        let first = batch.events.first();
        let entry = LedgerEntry {
            at_ms: now_ms(),
            action,
            kind: first.map(|e| e.kind).unwrap_or("-"),
            target: batch.target.clone(),
            events: batch.events.len(),
            event_id: first.map(|e| e.event_id.clone()).unwrap_or_default(),
            latency_ms: first.map(|e| e.age().as_millis() as u64).unwrap_or(0),
        };
        // 台账同时进日志：唤醒是低频事件（每次投递一次），量可控；出问题
        // 时日志能直接回答「事件到没到、走的哪条分支、迟了多久」
        let msg = format!(
            "t={} {} kind={} target={:?} events={} first={} latency_ms={}",
            entry.at_ms,
            entry.action,
            entry.kind,
            entry.target,
            entry.events,
            entry.event_id,
            entry.latency_ms
        );
        #[cfg(debug_assertions)]
        eprintln!("[wake] {msg}");
        pf_context::log("wake", &msg);
        self.ledger.push_back(entry);
        while self.ledger.len() > LEDGER_LIMIT {
            self.ledger.pop_front();
        }
    }
}

impl Chat {
    /// 120ms 泵每跳调用：抽干批次 → 投递 → 追投重开会话 → 清过期。
    pub(crate) fn bus_pump(&mut self, cx: &mut gpui::Context<Chat>) {
        let t0 = Instant::now();
        let mut n = 0usize;
        while n < PUMP_BATCH_LIMIT {
            let Some(batch) = self.bus.rx.try_recv().ok() else {
                break;
            };
            n += 1;
            self.bus.stats.batches += 1;
            // 095-1-T3：任务事件到达 → 重读当前会话台账（KB 级）。面板关着
            // 也要刷，否则 fn bar 的运行数要等用户点开面板才出现。
            if batch.events.iter().any(|e| e.kind.starts_with("task.")) {
                self.agent_tasks_sync(cx);
                cx.notify();
            }
            self.wake_batch(batch, cx);
        }
        if n > 0 {
            self.wake_flush_pending(cx);
            crate::perf_span("eventbus.wake", t0);
        }
        self.wake_gc();
        // 095-0-B：聚合视图自限 1s 刷新（046 runs / 运行中会话 / 子代理 / 台账）
        self.registry_refresh(cx);
        // 任务面板：1s mtime 兜底 + 开着时刷 elapsed；子代理面板：账本
        // 修订号变了就重建（两个按钮的运行数都不依赖用户点开）
        let now = crate::services::format::now_ms();
        self.agent_tasks_tick(now, cx);
        // psp 会话行后台任务标记（095-1）：全列表投影，1s mtime 门控，
        // 计数变化才 notify
        self.bg_tasks_tick(now, cx);
        self.subagent_list_tick(now, cx);
    }

    fn wake_batch(&mut self, batch: WakeBatch, cx: &mut gpui::Context<Chat>) {
        // 095-1 topbar 总数的增量入口：task.* 事件的 target 会话进后台
        // 标记观察集（046 铸的 task 会话、隐藏会话等清单外会话全靠它；
        // psp 清单会话本来每拍 stat，这里只是事件驱动加速）。放在 action
        // 分派之前：settled（Wake）与 started/updated（View）都覆盖
        if batch.events.iter().any(|e| e.kind.starts_with("task.")) {
            if let Some(target) = batch.target.as_deref() {
                self.bg_note_session(target);
            }
        }
        // gen fencing：拿「开始那一代」与当前分支代号比；过期批次只记账不投递。
        // 先算当前代号，再给本批的 task.started 盖章（未带代号 → 用当前代）。
        let current = self.wake_current_gen(&batch.target, cx);
        self.bus.note_started_gens(&batch, current);
        if !self.bus.batch_gen_allows(&batch, current) {
            self.bus.forget_settled(&batch);
            self.bus.stats.dropped_gen += 1;
            self.bus.push_ledger("dropped_gen", &batch);
            return;
        }
        self.bus.forget_settled(&batch);
        let Some(target) = batch.target.clone() else {
            // 广播（S1）：A 期没有注入对象，进台账等 B/046 订阅
            self.bus.push_ledger("broadcast", &batch);
            return;
        };
        let t = self.wake_target(&target, cx);
        let known = t.in_pool
            || self.pool.tab_labels.contains_key(&t.key)
            || self.pool.primary_key == t.key;
        let action = wake_action(
            t.in_pool,
            t.has_process,
            t.observer,
            known,
            batch.delivery(),
        );
        match action {
            WakeAction::Inject => {
                let text = batch.text();
                if let Some(rt) = self.pool.runtimes.get(&t.key).cloned() {
                    rt.update(cx, |r, cx| r.inject_event_message(text, cx));
                }
                self.bus.note(t.key, None);
                self.bus.stats.injected += 1;
                self.bus.push_ledger("inject", &batch);
            }
            WakeAction::Refresh => {
                if let Some(rt) = self.pool.runtimes.get(&t.key).cloned() {
                    rt.update(cx, |r, cx| r.check_external_append(cx));
                }
                self.bus.stats.refreshed += 1;
                self.bus.push_ledger("refresh", &batch);
            }
            WakeAction::Reopen => {
                let path = std::path::PathBuf::from(&target);
                if path.exists() {
                    // 秒开重开（047 的对称面）：open_session 自带 spawn + 读盘，
                    // 消息先挂待投，等进程起来后由 `wake_flush_pending` 追投
                    self.open_session(path, false, cx);
                    self.bus.note(t.key, Some(batch.text()));
                    self.bus.stats.reopened += 1;
                    self.bus.push_ledger("reopen", &batch);
                } else {
                    self.bus.stats.missing += 1;
                    self.bus.push_ledger("missing_file", &batch);
                }
            }
            WakeAction::View => {
                self.bus.stats.viewed += 1;
                self.bus.push_ledger("view", &batch);
            }
            WakeAction::Silent => {
                self.bus.stats.silent += 1;
                self.bus.push_ledger("silent", &batch);
            }
            WakeAction::Missing => {
                self.bus.stats.missing += 1;
                self.bus.push_ledger("missing", &batch);
            }
        }
    }

    /// 重开会话的追投：进程起来且空闲才投（忙时下跳再来，120s 未兑现即弃）。
    fn wake_flush_pending(&mut self, cx: &mut gpui::Context<Chat>) {
        let keys: Vec<String> = self
            .bus
            .pending
            .iter()
            .filter(|(_, p)| p.text.is_some())
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            let Some(rt) = self.pool.runtimes.get(&key).cloned() else {
                continue;
            };
            let ready = {
                let r = rt.read(cx);
                !r.observer && r.agent.session.is_some() && !r.agent_running
            };
            if !ready {
                continue;
            }
            let Some(text) = self.bus.pending.get_mut(&key).and_then(|p| p.text.take()) else {
                continue;
            };
            if let Some(p) = self.bus.pending.get_mut(&key) {
                p.at = Instant::now(); // 兑现后重新起算豁免窗（队列里那条要被 pi 吃完）
            }
            rt.update(cx, |r, cx| r.inject_event_message(text, cx));
        }
    }

    fn wake_gc(&mut self) {
        let expired: Vec<String> = self
            .bus
            .pending
            .iter()
            .filter(|(_, p)| p.at.elapsed() >= WAKE_EXEMPT_TTL)
            .map(|(k, _)| k.clone())
            .collect();
        for key in expired {
            self.bus.pending.remove(&key);
        }
    }

    /// 事件目标 → runtime 池键：先当池键，再按会话文件路径反查（S2 只给路径）。
    fn wake_key_for(&self, target: &str, cx: &gpui::Context<Chat>) -> String {
        if self.pool.runtimes.contains_key(target) {
            return target.to_string();
        }
        self.pool
            .runtimes
            .iter()
            .find(|(_, rt)| {
                rt.read(cx)
                    .file
                    .as_deref()
                    .map(|p| p.as_os_str() == target)
                    .unwrap_or(false)
            })
            .map(|(k, _)| k.clone())
            .unwrap_or_else(|| target.to_string())
    }

    /// 目标解析：先当池键，再按会话文件路径反查（S2 只给路径）。
    fn wake_target(&self, target: &str, cx: &gpui::Context<Chat>) -> WakeTarget {
        let key = self.wake_key_for(target, cx);
        let rt = self.pool.runtimes.get(&key);
        WakeTarget {
            key,
            in_pool: rt.is_some(),
            has_process: rt
                .map(|r| r.read(cx).agent.session.is_some())
                .unwrap_or(false),
            observer: rt.map(|r| r.read(cx).observer).unwrap_or(false),
        }
    }

    /// 当前分支代号（095-0-C）：目标会话 runtime 的 `branch_gen`。
    /// 广播（`target=None`）恒 0 = 全放行；目标不在池里也放行（没进程可注入，
    /// 分支判定交给重开路径的会话身份）。
    fn wake_current_gen(&self, target: &Option<String>, cx: &gpui::Context<Chat>) -> u64 {
        let Some(t) = target else { return 0 };
        let key = self.wake_key_for(t, cx);
        self.pool
            .runtimes
            .get(&key)
            .map(|r| r.read(cx).branch_gen)
            .unwrap_or(0)
    }

    /// 退役泵用的豁免查询（只读，供 `retire_due` 的 live 闸）。
    pub(crate) fn wake_exempt(&self, key: &str) -> bool {
        self.bus.exempt(key)
    }
}

struct WakeTarget {
    key: String,
    in_pool: bool,
    has_process: bool,
    observer: bool,
}

/// 任务事件的 `detail` 形态是 `task:<taskId> …`（S7 约定）；取第一个词。
fn task_id_of(env: &crate::services::eventbus::Envelope) -> Option<&str> {
    env.detail
        .as_deref()?
        .strip_prefix("task:")?
        .split_whitespace()
        .next()
}

/// 一条事件的代数：任务事件取「开始那一代」（started 盖章），其它事件用
/// 事件自带值；`None` = **未盖章**（S1/S2 这类没有分支语义的事件，放行）。
///
/// 关键：任务在 gen 0 开始时盖章 `Some(0)`，与「没盖章」不是一回事——
/// fork 到 gen 1 后，父分支开跑的任务结算必须被挡下（`Some(0) != 1`）。
fn gen_of(
    env: &crate::services::eventbus::Envelope,
    started: &HashMap<String, u64>,
) -> Option<u64> {
    if let Some(id) = task_id_of(env) {
        return Some(started.get(id).copied().unwrap_or(env.branch_gen));
    }
    (env.branch_gen > 0).then_some(env.branch_gen)
}

/// 整批放行判定（纯函数：单测不用造 `WakeState`/gpui 上下文）。
fn batch_allows(
    events: &[crate::services::eventbus::Envelope],
    started: &HashMap<String, u64>,
    current: u64,
) -> bool {
    events.iter().all(|ev| match gen_of(ev, started) {
        None => true,
        Some(g) => gen_allows(g, current),
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_pool_with_process_injects() {
        assert_eq!(
            wake_action(true, true, false, true, Delivery::Wake),
            WakeAction::Inject
        );
    }

    #[test]
    fn observer_and_processless_are_silent() {
        assert_eq!(
            wake_action(true, true, true, true, Delivery::Wake),
            WakeAction::Silent
        );
        assert_eq!(
            wake_action(true, false, false, true, Delivery::Wake),
            WakeAction::Silent
        );
    }

    #[test]
    fn retired_member_reopens_but_stranger_does_not() {
        assert_eq!(
            wake_action(false, false, false, true, Delivery::Wake),
            WakeAction::Reopen
        );
        assert_eq!(
            wake_action(false, false, false, false, Delivery::Wake),
            WakeAction::Missing
        );
    }

    #[test]
    fn refresh_never_spawns_a_process() {
        assert_eq!(
            wake_action(false, false, false, true, Delivery::Refresh),
            WakeAction::Missing
        );
        assert_eq!(
            wake_action(true, true, false, true, Delivery::Refresh),
            WakeAction::Refresh
        );
    }

    #[test]
    fn gen_fencing_requires_same_generation() {
        assert!(gen_allows(0, 0));
        assert!(gen_allows(3, 3));
        assert!(!gen_allows(0, 3), "父分支遗留不得放行");
        assert!(!gen_allows(4, 3), "超前代号不可信");
    }

    /// 095-0-C：fork 出子分支（current=1）后，父分支盖章的事件（gen=0）
    /// 整批放行判定必须为 false —— 只记账不注入。
    #[test]
    fn parent_branch_events_do_not_enter_forked_branch() {
        // started 盖章 = 任务开跑那一代；fork 后 current=1，父代任务不得注入
        let mut started = HashMap::new();
        started.insert("t1".to_string(), 0u64);
        let env = || {
            crate::services::eventbus::Envelope::new(
                "task.settled",
                Some("t".into()),
                "e".to_string(),
            )
            .with_detail("task:t1 completed")
        };
        assert!(batch_allows(&[env()], &started, 0));
        assert!(!batch_allows(&[env()], &started, 1));
        // 未盖章事件（S2 之类）恒放行：没分支语义
        let plain = crate::services::eventbus::Envelope::new(
            "external_append",
            Some("t".into()),
            "e2".to_string(),
        );
        assert!(batch_allows(&[plain], &started, 7));
    }

    #[test]
    fn view_events_never_touch_the_session() {
        for in_pool in [true, false] {
            for has_process in [true, false] {
                assert_eq!(
                    wake_action(in_pool, has_process, false, true, Delivery::View),
                    WakeAction::View
                );
            }
        }
    }

    #[test]
    fn task_id_comes_from_the_locator_detail() {
        let started = crate::services::eventbus::Envelope::new("task.started", None, "e".into())
            .with_detail("task:task_abc");
        assert_eq!(task_id_of(&started), Some("task_abc"));
        let settled = crate::services::eventbus::Envelope::new("task.settled", None, "e".into())
            .with_detail("task:task_abc completed exit=0 12.3s output=/o/task_abc.out");
        assert_eq!(task_id_of(&settled), Some("task_abc"));
        let other =
            crate::services::eventbus::Envelope::new("s1", None, "e".into()).with_detail("046/job");
        assert_eq!(task_id_of(&other), None);
    }

    /// fencing 的核心用例：任务开场在 gen 2，当前分支 gen 1（fork 后的新分支）→
    /// 旧代 settled 只进历史；回到 gen 2+ 才放行。
    #[test]
    fn started_gen_wins_over_settled_gen() {
        let started = crate::services::eventbus::Envelope::new("task.started", None, "s".into())
            .with_detail("task:t1");
        let settled = crate::services::eventbus::Envelope::new("task.settled", None, "e".into())
            .with_detail("task:t1 completed");
        let mut book = HashMap::new();
        book.insert("t1".to_string(), 2u64);
        assert!(batch_allows(&[started.clone()], &book, 2));
        assert!(!batch_allows(&[settled.clone()], &book, 1));
        assert!(batch_allows(&[settled], &book, 2));

        // 没有 started 记录（PF 接管前开的任务）：退回事件自带代号
        let unknown = crate::services::eventbus::Envelope::new("task.settled", None, "e".into())
            .with_detail("task:t2 completed");
        assert!(batch_allows(&[unknown.clone()], &book, 0));
        let mut newer = unknown;
        newer.branch_gen = 3;
        assert!(!batch_allows(&[newer], &book, 2));
    }
}
