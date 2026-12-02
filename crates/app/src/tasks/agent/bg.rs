//! psp 会话列表的后台任务标记 + topbar 运行总数（095-1 §8.2「psp 会话行
//! 聚合」落地）。
//!
//! 问题：agent 一轮结束（或停在等完成通知的间隙）后转圈就没了，psp 行
//! 只剩终态色点（青 = 完成）——用户不点进会话根本看不出后台任务还在跑
//! （2026-12 用户报障）。解法：状态槽在「无转圈」时补一个 monitor-play
//! 标记（与 fn bar【后台任务】钮同图标，用户 2026-11-30 定），与 spinner
//! 互斥由槽位优先链天然保证（awaiting 橙 > 转圈 > 本标记 > 红 > 黄 > 青）。
//! topbar 总数指示（2026-12 追加）= 全 PF 口径：清单内会话 + 观察集会话
//! 的运行数之和，`total_running()` O(1) 查表。
//!
//! 数据面 = 各会话旁的 `<会话>.tasks.jsonl`（台账真源与 [`super::ledger`]
//! 一致，读尾 64KB 与 registry 扫描同口径）。psp 行每帧渲染，**禁逐行读
//! 盘**（热路径铁律）：[`BgIndex`] 1s 一拍 mtime 门控刷新——签名没变不读
//! 文件；只对「计数 > 0」的会话常驻行做孤儿探活（进程死了台账未必有
//! settled 行，1s 内纠偏，[`super::orphan`] 同一份裁决）。计数变化才
//! notify，静止帧零重绘。与 fn bar 按钮（当前会话实读）互不共用：这里是
//! 全列表的投影索引，那个是单会话台账视图。
//!
//! 双圈口径（2026-12 topbar 总数引入）：psp 清单（`projects` 全部 User
//! 会话，每拍 stat）∪ **观察集**（清单外会话：046 铸的 task 会话、隐藏
//! 会话等）。观察集两个入口——启动扫描基线（[`stash_baseline`]，registry
//! 的 `pf-scan-tasks` 线程顺手上交）与 S7 `task.*` 事件的 target 会话
//! （wake 泵挂钩 [`Chat::bg_note_session`]，实时发现新任务）。观察集条目
//! 「零计数且无动静」连续 [`OBSERVED_TTL_PROBES`] 拍即退休（防只增不减）。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::Chat;

/// 单文件读尾上限：只判「还在跑」，不搬历史（registry 扫描同口径）
const TAIL_BYTES: u64 = 64 * 1024;
/// 探测节拍（mtime 门控，与 `agent_tasks_tick` 同拍）
const PROBE_MS: i64 = 1000;
/// 观察集退休阈值：零计数且无动静连续这么多拍（≈30s）即撤
const OBSERVED_TTL_PROBES: u32 = 30;

/// 启动扫描基线的中转槽：`pf-scan-tasks` 线程写一次，UI 泵取走（与
/// registry 的 take_scan 同款套路）。
static BASELINE: OnceLock<Mutex<Option<Vec<PathBuf>>>> = OnceLock::new();

fn baseline_slot() -> &'static Mutex<Option<Vec<PathBuf>>> {
    BASELINE.get_or_init(|| Mutex::new(None))
}

/// 启动扫描顺手上交「见过的台账 → 会话路径」清单（后台线程调用）。
pub(crate) fn stash_baseline(sessions: Vec<PathBuf>) {
    if sessions.is_empty() {
        return;
    }
    if let Ok(mut slot) = baseline_slot().lock() {
        match slot.take() {
            Some(mut old) => {
                old.extend(sessions);
                *slot = Some(old);
            }
            None => *slot = Some(sessions),
        }
    }
}

/// 一个会话的投影：台账签名 + 运行中行（计数归零即弃行，内存只随「有活
/// 在跑」的会话走）。行保留的唯一目的是孤儿探活：签名没变也要重跑裁决。
/// `stable` = 观察集退休计数（清单外条目连续无动静拍数）。
#[derive(Default)]
struct Entry {
    sig: Option<(u64, i64)>,
    rows: Vec<super::ledger::AgentTaskRow>,
    stable: u32,
}

impl Entry {
    fn running(&self) -> usize {
        self.rows.iter().filter(|r| r.status.is_running()).count()
    }
}

/// 会话路径 → 后台任务运行数（psp 状态槽与 topbar 总数的 O(1) 读点，
/// 渲染层零 IO）
#[derive(Default)]
pub(crate) struct BgIndex {
    map: HashMap<PathBuf, Entry>,
    /// 清单外观察集（046 task 会话 / 隐藏会话等；psp 清单会话不需要——
    /// 每拍都探）
    observed: HashSet<PathBuf>,
    last_probe_ms: i64,
}

impl BgIndex {
    /// 渲染层查表：没有投影 = 0
    pub(crate) fn count(&self, session: &Path) -> usize {
        self.map.get(session).map_or(0, |e| e.running())
    }

    /// topbar 总数（全 PF 口径 = 清单 ∪ 观察集的运行数之和）
    pub(crate) fn total_running(&self) -> usize {
        self.map.values().map(|e| e.running()).sum()
    }

    /// S7 `task.*` 事件的 target 会话进观察集 + 强制下拍重读（事件到达
    /// 早于 mtime/清单变化也能立刻反映）。幂等：已在观察集/清单内则只置脏。
    pub(crate) fn note_session(&mut self, session: &Path) {
        self.observed.insert(session.to_path_buf());
        if let Some(e) = self.map.get_mut(session) {
            e.sig = None;
            e.stable = 0;
        }
    }

    /// 1s 一拍：对齐 psp 会话清单 + 观察集刷新投影。返回 true = 有计数
    /// 变化（上层才 notify）。
    pub(crate) fn tick(&mut self, sessions: &[PathBuf], now_ms: i64) -> bool {
        if now_ms - self.last_probe_ms < PROBE_MS {
            return false;
        }
        self.last_probe_ms = now_ms;
        self.absorb_baseline();
        // GC：不在清单也不在观察集的条目作废（map 键 = psp 侧
        // SessionInfo.path 本体，与渲染层查表键逐字相同）
        self.map
            .retain(|p, _| sessions.iter().any(|s| s == p) || self.observed.contains(p));
        let mut changed = false;
        for path in sessions {
            changed |= self.probe_entry(path);
        }
        // 观察集：逐个探 + 退休计数（mem::take 自持，防迭代中改集合）
        for path in std::mem::take(&mut self.observed) {
            if sessions.contains(&path) {
                // 清单内会话由上面那轮管养，观察保护不需要了
                continue;
            }
            let changed_now = self.probe_entry(&path);
            changed |= changed_now;
            let entry = self.map.entry(path.clone()).or_default();
            if entry.running() > 0 || changed_now {
                entry.stable = 0;
            } else {
                entry.stable += 1;
            }
            if entry.stable >= OBSERVED_TTL_PROBES && entry.running() == 0 {
                // 清单外 + 没活 + 长期无动静：撤投影撤观察（有新事件会再进）
                self.map.remove(&path);
            } else {
                self.observed.insert(path);
            }
        }
        changed
    }

    /// 吸收启动扫描基线（有就并进观察集；首拍即生效）
    fn absorb_baseline(&mut self) {
        let Ok(mut slot) = baseline_slot().lock() else {
            return;
        };
        if let Some(list) = slot.take() {
            for p in list {
                // 首见即探：Entry 默认 sig=None，下轮 probe_entry 必读
                self.observed.insert(p);
            }
        }
    }

    /// 单会话探测：stat 签名 → 变了读尾重投影；没变但有常驻行则孤儿探活。
    /// 返回计数是否变化。
    fn probe_entry(&mut self, path: &Path) -> bool {
        let sig = super::ledger_sig(&pi_link::paths::agent_task_ledger_path(path));
        let entry = self.map.entry(path.to_path_buf()).or_default();
        if entry.sig == sig && entry.rows.is_empty() {
            return false; // 没任务也没动静（含台账尚不存在的会话）
        }
        if entry.sig == sig {
            // 签名没变但还有活：孤儿探活（pid 死了台账未必补 settled）
            let lost = super::orphan::apply(&mut entry.rows);
            if lost > 0 {
                if entry.running() == 0 {
                    entry.rows.clear();
                }
                return true;
            }
            return false;
        }
        // 签名变了（或首见有台账 / note 强制置脏）：读尾重投影
        entry.sig = sig;
        let mut rows = match sig {
            Some(_) => {
                super::ledger::load_tail(&pi_link::paths::agent_task_ledger_path(path), TAIL_BYTES)
            }
            None => Vec::new(),
        };
        super::orphan::apply(&mut rows);
        let was = entry.running();
        if rows.iter().any(|r| r.status.is_running()) {
            entry.rows = rows;
        } else {
            entry.rows.clear();
        }
        entry.running() != was
    }
}

impl Chat {
    /// 泵（pool/wake.rs 120ms 一拍）调用：psp 清单 + 观察集投影刷新，
    /// 计数变化才 notify。清单 = `chat.psp.projects` 全部会话文件（含
    /// 置顶组副本——同一 path，同一投影）。
    pub(crate) fn bg_tasks_tick(&mut self, now_ms: i64, cx: &mut gpui::Context<Self>) {
        let sessions: Vec<PathBuf> = self
            .psp
            .projects
            .iter()
            .flat_map(|g| g.sessions.iter().map(|s| s.path.clone()))
            .collect();
        if self.agent_tasks.bg.tick(&sessions, now_ms) {
            cx.notify();
        }
    }

    /// wake 泵挂钩：S7 `task.*` 事件的 target 会话进观察集（全 PF 总数
    /// 口径的增量入口；psp 清单会话也顺带受益——事件驱动早于 1s 兜底）。
    pub(crate) fn bg_note_session(&mut self, target: &str) {
        self.agent_tasks
            .bg
            .note_session(std::path::Path::new(target));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 独立临时目录（测试间互不串扰；进程退出后残留可忍）
    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "pf-bg-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 造「会话文件 + 台账」；body = 台账 JSONL 行
    fn session_with_ledger(dir: &Path, tag: &str, body: &str) -> PathBuf {
        let s = dir.join(format!("{tag}.jsonl"));
        std::fs::write(&s, "{}").unwrap();
        std::fs::write(pi_link::paths::agent_task_ledger_path(&s), body).unwrap();
        s
    }

    fn started_line(id: &str, pid: u32) -> String {
        format!(
            r#"{{"type":"started","taskId":"{id}","seq":1,"command":"cargo build","pid":{pid},"startedAt":1}}"#
        )
    }

    fn settled_line(id: &str, status: &str) -> String {
        format!(
            r#"{{"type":"settled","taskId":"{id}","seq":2,"status":"{status}","endedAt":2,"exitCode":0}}"#
        )
    }

    #[test]
    fn flags_running_then_clears_on_settle() {
        let dir = tmpdir("settle");
        let s = session_with_ledger(&dir, "a", &started_line("t1", std::process::id()));
        let mut idx = BgIndex::default();
        // 首拍（now_ms 须 ≥ PROBE_MS）：运行中点亮
        assert!(idx.tick(std::slice::from_ref(&s), PROBE_MS));
        assert_eq!(idx.count(&s), 1);
        assert_eq!(idx.total_running(), 1);
        // 台账没变再拍：不变化（不 notify）
        assert!(!idx.tick(std::slice::from_ref(&s), PROBE_MS * 2));
        // settled 落盘（len+mtime 变）：计数归零并通知
        let ledger = pi_link::paths::agent_task_ledger_path(&s);
        let mut body = std::fs::read_to_string(&ledger).unwrap();
        body.push('\n');
        body.push_str(&settled_line("t1", "completed"));
        std::fs::write(&ledger, body).unwrap();
        assert!(idx.tick(std::slice::from_ref(&s), PROBE_MS * 3));
        assert_eq!(idx.count(&s), 0);
        assert_eq!(idx.total_running(), 0);
    }

    #[test]
    fn orphan_decay_without_ledger_change() {
        let dir = tmpdir("orphan");
        let s = session_with_ledger(&dir, "b", &started_line("t1", std::process::id()));
        let mut idx = BgIndex::default();
        assert!(idx.tick(std::slice::from_ref(&s), PROBE_MS));
        assert_eq!(idx.count(&s), 1);
        // 模拟「进程死了但台账没写 settled」：直接把缓存行 pid 换成死号
        // （4_000_000，orphan.rs 同款死值）。签名未变，靠常驻行探活纠偏。
        let e = idx.map.get_mut(&s).unwrap();
        e.rows[0].pid = Some(4_000_000);
        assert!(idx.tick(std::slice::from_ref(&s), PROBE_MS * 2));
        assert_eq!(idx.count(&s), 0);
        // 归零后行已弃：同签名继续拍不再变化
        assert!(!idx.tick(std::slice::from_ref(&s), PROBE_MS * 3));
    }

    #[test]
    fn missing_ledger_and_gc() {
        let dir = tmpdir("gc");
        let bare = dir.join("c.jsonl");
        std::fs::write(&bare, "{}").unwrap();
        let s = session_with_ledger(&dir, "d", &started_line("t1", std::process::id()));
        let mut idx = BgIndex::default();
        let list = vec![bare.clone(), s.clone()];
        assert!(idx.tick(&list, PROBE_MS));
        assert_eq!(idx.count(&bare), 0); // 无台账 = 恒 0
        assert_eq!(idx.count(&s), 1);
        // 清单收缩：条目被 GC，老键查表落空
        assert!(!idx.tick(std::slice::from_ref(&bare), PROBE_MS * 2));
        assert!(idx.map.get(&s).is_none());
    }

    #[test]
    fn probe_gate_blocks_rapid_ticks() {
        let dir = tmpdir("gate");
        let s = session_with_ledger(&dir, "e", &started_line("t1", std::process::id()));
        let mut idx = BgIndex::default();
        // 同拍窗口内的第二次 tick 直接短路（哪怕台账已变）
        assert!(idx.tick(std::slice::from_ref(&s), PROBE_MS));
        let ledger = pi_link::paths::agent_task_ledger_path(&s);
        std::fs::write(&ledger, settled_line("t1", "failed")).unwrap();
        assert!(!idx.tick(std::slice::from_ref(&s), PROBE_MS + 100));
        assert_eq!(idx.count(&s), 1); // 仍是旧投影
        assert!(idx.tick(std::slice::from_ref(&s), PROBE_MS * 2));
        assert_eq!(idx.count(&s), 0);
    }

    /// 死 pid 的 started 行首拍即被裁决（load 路径就过 orphan::apply）
    #[test]
    fn dead_pid_never_flags() {
        let dir = tmpdir("dead");
        let s = session_with_ledger(&dir, "f", &started_line("t1", 4_000_000));
        let mut idx = BgIndex::default();
        assert!(!idx.tick(std::slice::from_ref(&s), PROBE_MS));
        assert_eq!(idx.count(&s), 0);
        // 首拍即裁决、不点亮 → 行直接弃置（不占内存）
        let e = idx.map.get(&s).unwrap();
        assert!(e.rows.is_empty());
    }

    /// 观察集：清单外会话经 note 进圈，总数与清单内会话求和；事件置脏
    /// 可跨过「签名未变」短路
    #[test]
    fn observed_session_counts_and_total() {
        let dir = tmpdir("obs");
        let listed = session_with_ledger(&dir, "g", &started_line("t1", std::process::id()));
        let hidden = session_with_ledger(&dir, "h", &started_line("t2", std::process::id()));
        let mut idx = BgIndex::default();
        // 隐藏会话不在清单：只 tick 清单时看不见它
        assert!(idx.tick(std::slice::from_ref(&listed), PROBE_MS));
        assert_eq!(idx.count(&hidden), 0);
        assert_eq!(idx.total_running(), 1);
        // S7 事件到达：note 进观察集 → 下拍即点亮（0→1 是变化），总数求和
        idx.note_session(&hidden);
        assert!(idx.tick(std::slice::from_ref(&listed), PROBE_MS * 2));
        assert_eq!(idx.count(&hidden), 1);
        assert_eq!(idx.total_running(), 2);
        // note 置脏跨过短路：台账追加 settled（len 变）后一拍归零
        let ledger = pi_link::paths::agent_task_ledger_path(&hidden);
        std::fs::write(&ledger, settled_line("t2", "completed")).unwrap();
        idx.note_session(&hidden);
        assert!(idx.tick(std::slice::from_ref(&listed), PROBE_MS * 3));
        assert_eq!(idx.count(&hidden), 0);
        assert_eq!(idx.total_running(), 1);
    }

    /// 观察集退休：零计数且无动静连续 OBSERVED_TTL_PROBES 拍即撤投影撤观察
    #[test]
    fn observed_retires_after_quiet_probes() {
        let dir = tmpdir("retire");
        let listed = session_with_ledger(&dir, "i", &started_line("t1", std::process::id()));
        let quiet = session_with_ledger(&dir, "j", &settled_line("t9", "completed"));
        let mut idx = BgIndex::default();
        idx.note_session(&quiet);
        let mut now = PROBE_MS;
        // 前 OBSERVED_TTL_PROBES-1 拍：条目还在（观察保护）
        for _ in 1..OBSERVED_TTL_PROBES {
            now += PROBE_MS;
            idx.tick(std::slice::from_ref(&listed), now);
            assert!(idx.observed.contains(&quiet), "拍 {now} 不该撤");
        }
        // 第 OBSERVED_TTL_PROBES 拍：退休
        now += PROBE_MS;
        idx.tick(std::slice::from_ref(&listed), now);
        assert!(!idx.observed.contains(&quiet));
        assert!(idx.map.get(&quiet).is_none());
        // 有活的观察条目不退休
        idx.note_session(&listed); // 清单内，进圈也会被清单管养跳过
        let hidden_live = session_with_ledger(&dir, "k", &started_line("t3", std::process::id()));
        idx.note_session(&hidden_live);
        for _ in 0..(OBSERVED_TTL_PROBES + 5) {
            now += PROBE_MS;
            idx.tick(std::slice::from_ref(&listed), now);
        }
        assert!(idx.observed.contains(&hidden_live));
        assert_eq!(idx.count(&hidden_live), 1);
    }

    /// 启动基线：stash 后首拍吸收进观察集（首见必读）
    #[test]
    fn baseline_absorbed_into_observed() {
        let dir = tmpdir("baseline");
        let listed = session_with_ledger(&dir, "l", &started_line("t1", std::process::id()));
        let stale = session_with_ledger(&dir, "m", &started_line("t4", 4_000_000));
        stash_baseline(vec![stale.clone()]);
        let mut idx = BgIndex::default();
        assert!(idx.tick(std::slice::from_ref(&listed), PROBE_MS));
        assert_eq!(idx.count(&stale), 0); // 死 pid 裁决，不点亮
        assert!(idx.observed.contains(&stale)); // 但进了观察集
        stash_baseline(vec![]); // 空基线不炸不覆盖
        idx.tick(std::slice::from_ref(&listed), PROBE_MS * 2);
    }
}
