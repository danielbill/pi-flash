//! 095-0-A：事件总线（Envelope 管道 + 幂等/TTL + 合批投递）。
//!
//! 定位：PF 从「轮询宿主」转「事件宿主」的地基。总线只做四件事——
//! 收事件、去重（eventId 幂等）、丢过期（TTL）、按目标合批后交给 UI 侧
//! 的唤醒器（[`crate::session::pool::wake`]）。**不做业务判断**：不知道
//! 任务是什么、会话是什么，只有 `target` 这个字符串。
//!
//! 线程模型（铁律「热路径禁止同步重活」）：
//! - 投递方（结算协程 / 文件 watcher 线程）只做一次 `mpsc::send`，微秒级；
//! - 后台 `pf-eventbus` 线程负责 500ms 合批窗口 + 去重 + 过期（纯内存）；
//! - UI 侧不等待——120ms 泵 `try_recv` 抽干，按批调唤醒器。
//!
//! 为什么合批：一轮里"任务结算 + 会话文件追加 + 子代理结束"常常前后脚到，
//! 逐个注入 = 模型被叫醒若干次，每次都要重建上下文。合批后同一目标只叫一次。
//!
//! 为什么不进 pi-link：本协议不是 pi RPC 线缆（100-管家在 app 侧消费），
//! 将来也不会随 `vendor/pi` 升级而变。

pub(crate) mod envelope;
pub(crate) mod sources;

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

pub(crate) use envelope::{Delivery, Envelope};

/// 合批窗口（100-0 §4 同款 ~500ms）：窗口内的同目标事件合成一批。
pub(crate) const DRAIN_WINDOW: Duration = Duration::from_millis(500);
/// eventId 幂等窗口：同一编号在这段时间内重复进来直接丢。
pub(crate) const EVENT_ID_TTL: Duration = Duration::from_secs(60);
/// 幂等表容量上限（超出即按时间清一轮，正常量级只有个位到几十）。
const SEEN_LIMIT: usize = 4096;
/// UI 每跳最多抽多少批（防一次抽干卡住一帧；正常 0~2 批）。
pub(crate) const PUMP_BATCH_LIMIT: usize = 32;

/// 一批要投给**同一目标**的事件（合批 + 去重 + 过期后的产物）。
#[derive(Debug)]
pub(crate) struct WakeBatch {
    pub(crate) target: Option<String>,
    pub(crate) events: Vec<Envelope>,
}

impl WakeBatch {
    /// 这批的投递语义：一批按**最强**的一条算——同目标里 `task.started`（View）
    /// 与 `task.settled`（Wake）落到同一个 500ms 窗时必须仍然唤醒。
    pub(crate) fn delivery(&self) -> Delivery {
        self.events
            .iter()
            .map(|e| e.delivery)
            .max_by_key(|d| match d {
                Delivery::View => 0,
                Delivery::Refresh => 1,
                Delivery::Wake => 2,
            })
            .unwrap_or(Delivery::Wake)
    }

    /// 注入正文（同一目标的若干事件拼成一条消息，模型一次看完）。
    /// 混有 Wake 时丢掉 View 行：`task.started` 只是视图信号，不该占模型视线。
    pub(crate) fn text(&self) -> String {
        let has_wake = self.events.iter().any(|e| e.delivery != Delivery::View);
        let mut out = String::new();
        for ev in &self.events {
            if has_wake && ev.delivery == Delivery::View {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&ev.wake_text());
        }
        out
    }
}

/// 全局投递端（[`start`] 时装上）。总线未启动前的事件直接丢弃——启动期
/// 没有消费者，留着只会在恢复会话时补一堆过期唤醒。
static TX: OnceLock<Sender<Envelope>> = OnceLock::new();

/// 安装总线：返回 UI 侧的批次接收端，并拉起后台合批线程。`Chat::new` 调用一次。
pub(crate) fn start() -> Receiver<WakeBatch> {
    let (env_tx, env_rx) = std::sync::mpsc::channel::<Envelope>();
    let (batch_tx, batch_rx) = std::sync::mpsc::channel::<WakeBatch>();
    let _ = TX.set(env_tx);
    std::thread::Builder::new()
        .name("pf-eventbus".into())
        .spawn(move || drain_loop(env_rx, batch_tx))
        .ok();
    batch_rx
}

/// 投递一条事件（任何线程可调，微秒级；总线未启动时静默丢弃）。
pub(crate) fn publish(env: Envelope) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(env);
    }
}

/// 后台合批循环：收到第一条后开 500ms 窗口，窗口结束做 过期 → 去重 → 分组。
fn drain_loop(rx: Receiver<Envelope>, tx: Sender<WakeBatch>) {
    let mut seen: HashMap<String, Instant> = HashMap::new();
    loop {
        let Ok(first) = rx.recv() else { return };
        let mut raw = vec![first];
        let deadline = Instant::now() + DRAIN_WINDOW;
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match rx.recv_timeout(deadline - now) {
                Ok(ev) => raw.push(ev),
                Err(_) => break, // 超时或发送端全灭：两种情况都以当前批收尾
            }
        }
        let now = Instant::now();
        let (raw, expired) = expire(raw, now);
        let (fresh, dup) = dedupe(raw, &mut seen, now);
        gc_seen(&mut seen, now);
        if expired > 0 || dup > 0 {
            log(&format!("合批丢弃 expired={expired} dup={dup}"));
        }
        for batch in group(fresh) {
            if tx.send(batch).is_err() {
                return; // UI 侧已亡
            }
        }
    }
}

/// 过期过滤（TTL 只判意义：过期即丢，不投递不记账）。
pub(crate) fn expire(events: Vec<Envelope>, now: Instant) -> (Vec<Envelope>, usize) {
    let before = events.len();
    let kept: Vec<Envelope> = events.into_iter().filter(|e| !e.expired(now)).collect();
    let dropped = before - kept.len();
    (kept, dropped)
}

/// eventId 幂等：`EVENT_ID_TTL` 内同编号只放行第一次（保留首发位置）。
pub(crate) fn dedupe(
    events: Vec<Envelope>,
    seen: &mut HashMap<String, Instant>,
    now: Instant,
) -> (Vec<Envelope>, usize) {
    let before = events.len();
    let kept: Vec<Envelope> = events
        .into_iter()
        .filter(|e| match seen.get(&e.event_id) {
            Some(at) if now.duration_since(*at) < EVENT_ID_TTL => false,
            _ => {
                seen.insert(e.event_id.clone(), now);
                true
            }
        })
        .collect();
    let dropped = before - kept.len();
    (kept, dropped)
}

/// 幂等表清理：超过 `EVENT_ID_TTL` 的条目与超容量的最老条目一起清。
pub(crate) fn gc_seen(seen: &mut HashMap<String, Instant>, now: Instant) {
    seen.retain(|_, at| now.duration_since(*at) < EVENT_ID_TTL);
    if seen.len() > SEEN_LIMIT
        && let Some(oldest) = seen
            .iter()
            .min_by_key(|(_, at)| **at)
            .map(|(k, _)| k.clone())
    {
        seen.remove(&oldest);
    }
}

/// 按目标分组（保持首次出现顺序；`None` = 广播，本来就该合成一条）。
pub(crate) fn group(events: Vec<Envelope>) -> Vec<WakeBatch> {
    let mut out: Vec<WakeBatch> = Vec::new();
    let mut ix: HashMap<Option<String>, usize> = HashMap::new();
    for ev in events {
        match ix.get(&ev.target) {
            Some(i) => out[*i].events.push(ev),
            None => {
                ix.insert(ev.target.clone(), out.len());
                out.push(WakeBatch {
                    target: ev.target.clone(),
                    events: vec![ev],
                });
            }
        }
    }
    out
}

fn log(msg: &str) {
    #[cfg(debug_assertions)]
    eprintln!("[eventbus] {msg}");
    pf_context::log("eventbus", msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, target: Option<&str>, ttl: Option<Duration>) -> Envelope {
        let mut e = Envelope::new("test", target.map(|s| s.to_string()), id.to_string());
        if let Some(t) = ttl {
            e = e.with_ttl(t);
        }
        e
    }

    #[test]
    fn expire_drops_ttl_expired_only() {
        let now = Instant::now();
        let events = vec![
            ev("a", None, None),
            ev("b", None, Some(Duration::from_millis(1))),
        ];
        std::thread::sleep(Duration::from_millis(5));
        let (kept, dropped) = expire(events, Instant::now());
        assert_eq!((kept.len(), dropped), (1, 1));
        assert_eq!(kept[0].event_id, "a");
        // 传旧 now 时不该丢（TTL 从 created 算，不因调用时刻抖动）
        let fresh = vec![ev("c", None, Some(Duration::from_secs(60)))];
        assert_eq!(expire(fresh, now).0.len(), 1);
    }

    #[test]
    fn dedupe_is_idempotent_within_ttl_and_reopens_after() {
        let mut seen = HashMap::new();
        let now = Instant::now();
        let (kept, dup) = dedupe(
            vec![
                ev("e1", None, None),
                ev("e1", None, None),
                ev("e2", None, None),
            ],
            &mut seen,
            now,
        );
        assert_eq!((kept.len(), dup), (2, 1));
        assert_eq!(kept[0].event_id, "e1");
        assert_eq!(kept[1].event_id, "e2");

        // 窗口外同编号重新放行（TTL 过期的编号不再占位）
        let later = now + EVENT_ID_TTL + Duration::from_secs(1);
        let (kept2, dup2) = dedupe(vec![ev("e1", None, None)], &mut seen, later);
        assert_eq!((kept2.len(), dup2), (1, 0));
    }

    #[test]
    fn group_merges_same_target_keeping_order() {
        let batches = group(vec![
            ev("a", Some("s1"), None),
            ev("b", Some("s2"), None),
            ev("c", Some("s1"), None),
            ev("d", None, None),
            ev("e", None, None),
        ]);
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[0].target.as_deref(), Some("s1"));
        assert_eq!(batches[0].events.len(), 2);
        assert_eq!(batches[1].target.as_deref(), Some("s2"));
        assert_eq!(batches[2].target, None);
        assert_eq!(batches[2].events.len(), 2);
        assert_eq!(batches[0].text().lines().count(), 2);
    }

    #[test]
    fn batch_delivery_picks_the_strongest_and_text_skips_views() {
        let started = Envelope::new("task.started", Some("s".into()), "a".into())
            .with_detail("task:t1")
            .with_delivery(Delivery::View);
        let settled = Envelope::new("task.settled", Some("s".into()), "b".into())
            .with_detail("task:t1 completed")
            .with_delivery(Delivery::Wake);
        let mixed = WakeBatch {
            target: Some("s".into()),
            events: vec![started.clone(), settled],
        };
        assert_eq!(mixed.delivery(), Delivery::Wake);
        let text = mixed.text();
        assert!(text.contains("task.settled"));
        assert!(!text.contains("task.started"));

        let view_only = WakeBatch {
            target: Some("s".into()),
            events: vec![started],
        };
        assert_eq!(view_only.delivery(), Delivery::View);
        assert_eq!(view_only.text().lines().count(), 1);
    }

    /// 端到端：投递 → 500ms 窗口 → 去重/过期/分组 → 批次出队。
    /// 窗口用真实时间，故整条用例 ~0.5s。
    #[test]
    fn pipeline_batches_dedupes_and_expires() {
        let (env_tx, env_rx) = std::sync::mpsc::channel::<Envelope>();
        let (batch_tx, batch_rx) = std::sync::mpsc::channel::<WakeBatch>();
        let t = std::thread::spawn(move || drain_loop(env_rx, batch_tx));

        env_tx.send(ev("x1", Some("k"), None)).unwrap();
        env_tx.send(ev("x1", Some("k"), None)).unwrap(); // 幂等丢弃
        env_tx
            .send(ev("x2", Some("k"), Some(Duration::from_millis(1))))
            .unwrap(); // TTL 过期
        env_tx.send(ev("x3", Some("k"), None)).unwrap();

        let batch = batch_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(batch.target.as_deref(), Some("k"));
        let ids: Vec<&str> = batch.events.iter().map(|e| e.event_id.as_str()).collect();
        assert_eq!(ids, vec!["x1", "x3"]);

        drop(env_tx);
        let _ = t.join();
    }
}
