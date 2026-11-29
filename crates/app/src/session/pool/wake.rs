//! 095-0-A 唤醒器：总线批次 → 三分支投递。
//!
//! **Wake 是唯一的模型唤醒通路**（宪法级：任何后台事件都不许绕过这里裸发
//! Prompt）。三条分支（095-0 §4-A）：
//!
//! | 目标状态 | 动作 | 理由 |
//! |---|---|---|
//! | 在池 · 有进程 · 非 observer | 摘要进 090 本地队列（`inject_event_message`） | 与用户输入同一条护栏：忙时排队、空闲即发 |
//! | 不在池但**曾是本池成员**（tab 快照还在） | `open_session` 秒开重开，摘要进待投队列 | 047 空闲退役的对称面：退役是省内存，不是断线 |
//! | 从没见过（或只有广播） | 只记台账 | 事件不能凭空造进程（外部写手可能塞任意路径） |
//!
//! observer（044-0 子代理观察窗）永不注入：它没有输入通道，注入 = 第二驱动。
//!
//! 退役豁免闸（095-0 §4-A）：待投/已投未兑现的会话在 [`WAKE_EXEMPT_TTL`]
//! 内不退役。否则「唤醒 → 30s 任务快窗又退役 → 再唤醒」会打成循环，且
//! 刚注入的消息跟着 runtime 一起被丢。
//!
//! gen fencing 的判定（[`gen_allows`]）在这里就位，A 期恒 0 全放行；
//! 095-0-C 把真 gen 放进 `SessionRuntime` 后，过期批次自动降级为只记账。

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant, SystemTime};

use super::Chat;
use crate::services::eventbus::{Delivery, PUMP_BATCH_LIMIT, WakeBatch};

/// 待投/已投未兑现的会话保持「有用」的时长：覆盖一轮 pi 处理 + 一次合批，
/// 超过它就认为这条唤醒已经没人兑现（会话被关、pi 崩了），放行退役。
pub(crate) const WAKE_EXEMPT_TTL: Duration = Duration::from_secs(120);
/// 台账保留条数（只排障用，不是事实源——事实源在会话文件/任务台账里）
const LEDGER_LIMIT: usize = 100;

/// 批次该走哪条分支（纯函数，单测钉死）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WakeAction {
    /// 注入：目标在池有进程，摘要进本地队列
    Inject,
    /// 刷新：只让目标重读磁盘尾部（S2）
    Refresh,
    /// 重开：曾是本池成员、已退役
    Reopen,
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
    if in_pool {
        if observer || !has_process {
            return WakeAction::Silent;
        }
        return match delivery {
            Delivery::Wake => WakeAction::Inject,
            Delivery::Refresh => WakeAction::Refresh,
        };
    }
    // 只有「唤醒」值得开进程；刷新一个不在池的会话 = 白付一次 spawn
    match (delivery, known) {
        (Delivery::Wake, true) => WakeAction::Reopen,
        _ => WakeAction::Missing,
    }
}

/// gen fencing：事件代号不新于当前分支代号即放行（A 期两者恒 0）。
pub(crate) fn gen_allows(event_gen: u64, current_gen: u64) -> bool {
    event_gen <= current_gen
}

/// 待投（`text = Some`）或已投未兑现（`text = None`）的唤醒。
pub(crate) struct PendingWake {
    pub(crate) text: Option<String>,
    pub(crate) at: Instant,
}

/// 一条台账（只读排障面：pif-ui / 日志看得到「事件来过、走的哪条」）。
pub(crate) struct LedgerEntry {
    pub(crate) at_ms: u64,
    pub(crate) action: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) target: Option<String>,
    pub(crate) events: usize,
    pub(crate) event_id: String,
}

/// 唤醒器状态（`Chat` 直属字段；总线接收端 + 待投 + 台账 + 计数）。
pub(crate) struct WakeState {
    pub(crate) rx: std::sync::mpsc::Receiver<WakeBatch>,
    pending: HashMap<String, PendingWake>,
    pub(crate) ledger: VecDeque<LedgerEntry>,
    pub(crate) stats: WakeStats,
}

#[derive(Default)]
pub(crate) struct WakeStats {
    pub(crate) batches: u64,
    pub(crate) injected: u64,
    pub(crate) refreshed: u64,
    pub(crate) reopened: u64,
    pub(crate) silent: u64,
    pub(crate) missing: u64,
    pub(crate) dropped_gen: u64,
}

impl WakeState {
    pub(crate) fn start() -> Self {
        Self {
            rx: crate::services::eventbus::start(),
            pending: HashMap::new(),
            ledger: VecDeque::new(),
            stats: WakeStats::default(),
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
        };
        // 台账同时进日志：唤醒是低频事件（每次投递一次），量可控；出问题
        // 时日志能直接回答「事件到没到、走的哪条分支」
        let msg = format!(
            "t={} {} kind={} target={:?} events={} first={}",
            entry.at_ms, entry.action, entry.kind, entry.target, entry.events, entry.event_id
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
            self.wake_batch(batch, cx);
        }
        if n > 0 {
            self.wake_flush_pending(cx);
            crate::perf_span("eventbus.wake", t0);
        }
        self.wake_gc();
    }

    fn wake_batch(&mut self, batch: WakeBatch, cx: &mut gpui::Context<Chat>) {
        // gen fencing：过期批次只记账不投递（A 期恒 0，永不触发）
        if !batch
            .events
            .iter()
            .all(|e| gen_allows(e.branch_gen, self.wake_current_gen(&batch.target, cx)))
        {
            self.bus.stats.dropped_gen += 1;
            self.bus.push_ledger("dropped_gen", &batch);
            return;
        }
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

    /// 目标解析：先当池键，再按会话文件路径反查（S2 只给路径）。
    fn wake_target(&self, target: &str, cx: &gpui::Context<Chat>) -> WakeTarget {
        let key = if self.pool.runtimes.contains_key(target) {
            target.to_string()
        } else {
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
        };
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

    /// 当前分支代号（095-0-C 填真值；A 期恒 0 = 全放行）。
    fn wake_current_gen(&self, _target: &Option<String>, _cx: &gpui::Context<Chat>) -> u64 {
        0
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
    fn gen_fencing_is_monotonic() {
        assert!(gen_allows(0, 0));
        assert!(gen_allows(0, 3));
        assert!(!gen_allows(4, 3));
    }
}
