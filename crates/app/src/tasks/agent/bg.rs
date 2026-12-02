//! psp 会话列表的后台任务标记（095-1 §8.2「psp 会话行聚合」落地）。
//!
//! 问题：agent 一轮结束（或停在等完成通知的间隙）后转圈就没了，psp 行
//! 只剩终态色点（青 = 完成）——用户不点进会话根本看不出后台任务还在跑
//! （2026-12 用户报障）。解法：状态槽在「无转圈」时补一个 monitor-play
//! 标记（与 fn bar【后台任务】钮同图标，用户 2026-11-30 定），与 spinner
//! 互斥由槽位优先链天然保证（awaiting 橙 > 转圈 > 本标记 > 红 > 黄 > 青）。
//!
//! 数据面 = 各会话旁的 `<会话>.tasks.jsonl`（台账真源与 [`super::ledger`]
//! 一致，读尾 64KB 与 registry 扫描同口径）。psp 行每帧渲染，**禁逐行读
//! 盘**（热路径铁律）：[`BgIndex`] 1s 一拍 mtime 门控刷新——签名没变不读
//! 文件；只对「计数 > 0」的会话常驻行做孤儿探活（进程死了台账未必有
//! settled 行，1s 内纠偏，[`super::orphan`] 同一份裁决）。计数变化才
//! notify，静止帧零重绘。与 fn bar 按钮（当前会话实读）互不共用：这里是
//! 全列表的投影索引，那个是单会话台账视图。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::Chat;

/// 单文件读尾上限：只判「还在跑」，不搬历史（registry 扫描同口径）
const TAIL_BYTES: u64 = 64 * 1024;
/// 探测节拍（mtime 门控，与 `agent_tasks_tick` 同拍）
const PROBE_MS: i64 = 1000;

/// 一个会话的投影：台账签名 + 运行中行（计数归零即弃行，内存只随「有活
/// 在跑」的会话走）。行保留的唯一目的是孤儿探活：签名没变也要重跑裁决。
#[derive(Default)]
struct Entry {
    sig: Option<(u64, i64)>,
    rows: Vec<super::ledger::AgentTaskRow>,
}

impl Entry {
    fn running(&self) -> usize {
        self.rows.iter().filter(|r| r.status.is_running()).count()
    }
}

/// 会话路径 → 后台任务运行数（psp 状态槽的 O(1) 读点，渲染层零 IO）
#[derive(Default)]
pub(crate) struct BgIndex {
    map: HashMap<PathBuf, Entry>,
    last_probe_ms: i64,
}

impl BgIndex {
    /// 渲染层查表：没有投影 = 0
    pub(crate) fn count(&self, session: &Path) -> usize {
        self.map.get(session).map_or(0, |e| e.running())
    }

    /// 1s 一拍：对齐 psp 会话清单刷新投影。返回 true = 有计数变化（上层
    /// 才 notify）。
    pub(crate) fn tick(&mut self, sessions: &[PathBuf], now_ms: i64) -> bool {
        if now_ms - self.last_probe_ms < PROBE_MS {
            return false;
        }
        self.last_probe_ms = now_ms;
        // GC：列表重建后不在清单里的会话条目作废（map 键 = psp 侧
        // SessionInfo.path 本体，与渲染层查表键逐字相同）
        self.map.retain(|p, _| sessions.iter().any(|s| s == p));
        let mut changed = false;
        for path in sessions {
            let sig = super::ledger_sig(&pi_link::paths::agent_task_ledger_path(path));
            let entry = self.map.entry(path.clone()).or_default();
            if entry.sig == sig && entry.rows.is_empty() {
                continue; // 没任务也没动静（含台账尚不存在的会话）
            }
            if entry.sig == sig {
                // 签名没变但还有活：孤儿探活（pid 死了台账未必补 settled）
                let lost = super::orphan::apply(&mut entry.rows);
                if lost > 0 {
                    changed = true;
                    if entry.running() == 0 {
                        entry.rows.clear();
                    }
                }
                continue;
            }
            // 签名变了（或首见有台账）：读尾重投影
            entry.sig = sig;
            let mut rows = match sig {
                Some(_) => super::ledger::load_tail(
                    &pi_link::paths::agent_task_ledger_path(path),
                    TAIL_BYTES,
                ),
                None => Vec::new(),
            };
            super::orphan::apply(&mut rows);
            let was = entry.running();
            if rows.iter().any(|r| r.status.is_running()) {
                entry.rows = rows;
            } else {
                entry.rows.clear();
            }
            if entry.running() != was {
                changed = true;
            }
        }
        changed
    }
}

impl Chat {
    /// 泵（pool/wake.rs 120ms 一拍）调用：psp 清单投影刷新，计数变化才
    /// notify。清单 = `chat.psp.projects` 全部会话文件（含置顶组副本——
    /// 同一 path，同一投影）。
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
}
