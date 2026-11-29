//! S7：任务台账（`<会话>.tasks.jsonl`）尾部 → 总线（095-1-T2）。
//!
//! 数据链：`pf-taskrunner` 结算写台账（append-only）→ 这里 watcher 读增量行 →
//! `task.started/updated/settled` envelope → 任务视图。**台账即事件流**：扩展与
//! PF 之间零新增 RPC；完成唤醒由扩展发 pi 原生 custom message（`task-completion`，
//! 同 subagent 渠道），S7 只刷视图，不再向用户队列注入 Prompt。
//!
//! 三条约定：
//! - `eventId = s7.task_file:<taskId>:<seq>`——`seq` 由扩展跨进程单调续号，
//!   总线幂等表按它去重（重放/双发都靠这一条）；
//! - `detail = "task:<taskId> …"`——任务视图定位用；S7 不再经 Wake，无注入文本；
//! - `started` / `updated` / `settled` 全是 `Delivery::View`（只喂任务视图 T3）；
//!   完成通知走扩展的 `pi.sendMessage`，不经过总线注入。
//!
//! 首次见到某个台账文件时从**文件尾**开始读：PF 启动前已结算的历史任务不该补一轮
//! 唤醒风暴；历史视图由 T3 直接读台账文件重建，不依赖总线重放。
//!
//! 失败即降级：watcher 起不来只影响「完成唤醒」，视图仍能读文件，总线不成为功能前置。

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::services::eventbus::{self, Delivery, Envelope};
use crate::services::watcher;

/// 源标识（也是 eventId 前缀）
pub(crate) const SOURCE_ID: &str = "s7.task_file";
/// 单次增量读取上限（防御性：台账被外部异常灌大时不至于一口气吃满内存）
const READ_CHUNK_LIMIT: u64 = 4 * 1024 * 1024;
/// 半行缓冲上限：超过就当坏行丢掉（正常行 KB 级）
const CARRY_LIMIT: usize = 1024 * 1024;
/// 视图事件 TTL：started 留久点（等 settled 来配对），updated 只关心近期
const STARTED_TTL: Duration = Duration::from_secs(300);
const UPDATED_TTL: Duration = Duration::from_secs(60);
/// 完成事件 TTL：5 分钟够一次慢 UI 追平（S1 同口径）
const SETTLED_TTL: Duration = Duration::from_secs(300);

/// 挂上 S7。`false` = watcher 起不来（只影响唤醒，视图不受影响）。
pub(crate) fn spawn() -> bool {
    let Some(root) = pi_link::sessions::sessions_root() else {
        return false;
    };
    let (tx, rx) = mpsc::channel::<PathBuf>();
    let Ok(handle) = watcher::watch_paths(&root, tx) else {
        return false;
    };
    std::thread::Builder::new()
        .name("pf-evt-s7".into())
        .spawn(move || run(rx, handle))
        .is_ok()
}

fn run(rx: mpsc::Receiver<PathBuf>, _handle: watcher::FsWatcher) {
    // 每个台账文件一条读游标（首次见到时把 offset 推到文件尾）
    let mut cursors: HashMap<PathBuf, Cursor> = HashMap::new();
    loop {
        let Ok(path) = rx.recv() else { return };
        if !is_task_ledger(&path) {
            continue;
        }
        if !path.exists() {
            // 已删除/改名的台账：游标没用了
            cursors.remove(&path);
            continue;
        }
        if !cursors.contains_key(&path) {
            // 首见：跳过历史，从尾部开始（见模块注释）
            let offset = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            cursors.insert(
                path.clone(),
                Cursor {
                    offset,
                    carry: Vec::new(),
                },
            );
            continue;
        }
        let t0 = Instant::now();
        let mut lines = 0usize;
        if let Some(cur) = cursors.get_mut(&path) {
            let out = read_new_lines(&path, cur);
            lines = out.len();
            for line in out {
                if let Some(env) = envelope_for_line(&path, &line) {
                    eventbus::publish(env);
                }
            }
        }
        if lines > 0 {
            // 唤醒路径计时（095-1 §10：watcher → 注入 p95 < 1.5s；这里是读+解析段）
            crate::perf_span("eventbus.s7", t0);
        }
        // 台账文件被删/轮转后旧游标没用了：清掉，下次重建从尾部开始
        if !path.exists() {
            cursors.remove(&path);
        }
    }
}

/// 解析一行台账 → 一条 envelope（`None` = 坏行/未知类型，静默跳过）。
///
/// 纯函数：单测钉住「settled 才 Wake」「started/updated 只 View」「eventId 带 seq」。
fn envelope_for_line(ledger: &Path, line: &str) -> Option<Envelope> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let kind = v.get("type")?.as_str()?;
    let task_id = v.get("taskId")?.as_str()?;
    let seq = v.get("seq")?.as_u64()?;
    // 唤醒目标 = 台账对应的会话文件（Wake 负责映射回池键/重开）
    let session = pi_link::paths::session_file_from_agent_task_ledger(ledger)?;
    let target = session.to_string_lossy().into_owned();
    let event_id = format!("{SOURCE_ID}:{task_id}:{seq}");

    match kind {
        "started" => Some(
            Envelope::new("task.started", Some(target), event_id)
                .with_detail(format!("task:{task_id}"))
                .with_delivery(Delivery::View)
                .with_ttl(STARTED_TTL),
        ),
        "updated" => {
            let bytes = v.get("outputBytes").and_then(|x| x.as_u64()).unwrap_or(0);
            Some(
                Envelope::new("task.updated", Some(target), event_id)
                    .with_detail(format!("task:{task_id} {bytes}B"))
                    .with_delivery(Delivery::View)
                    .with_ttl(UPDATED_TTL),
            )
        }
        "settled" => {
            let status = v.get("status").and_then(|x| x.as_str()).unwrap_or("lost");
            let exit = v
                .get("exitCode")
                .and_then(|x| x.as_i64())
                .map(|c| format!(" exit={c}"))
                .unwrap_or_default();
            let dur = v
                .get("durationMs")
                .and_then(|x| x.as_u64())
                .map(|ms| format!(" {:.1}s", ms as f64 / 1000.0))
                .unwrap_or_default();
            let out = v
                .get("outputPath")
                .and_then(|x| x.as_str())
                .map(|p| format!(" output={p}"))
                .unwrap_or_default();
            Some(
                Envelope::new("task.settled", Some(target), event_id)
                    .with_detail(format!("task:{task_id} {status}{exit}{dur}{out}"))
                    .with_delivery(Delivery::View)
                    .with_ttl(SETTLED_TTL),
            )
        }
        _ => None,
    }
}

/// 台账文件过滤：`<主名>.tasks.jsonl`（大小写不敏感；临时/输出文件天然不匹配）。
fn is_task_ledger(path: &Path) -> bool {
    pi_link::paths::session_file_from_agent_task_ledger(path).is_some()
}

struct Cursor {
    offset: u64,
    /// 半行缓冲（按字节存：块边界不许劈 UTF-8）
    carry: Vec<u8>,
}

/// 读自上个游标以来的完整行。文件变短（轮转/重建）则从头来。
fn read_new_lines(path: &Path, cur: &mut Cursor) -> Vec<String> {
    let Ok(md) = std::fs::metadata(path) else {
        return Vec::new();
    };
    let len = md.len();
    if len < cur.offset {
        cur.offset = 0;
        cur.carry.clear();
    }
    if len == cur.offset {
        return Vec::new();
    }
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    if f.seek(SeekFrom::Start(cur.offset)).is_err() {
        return Vec::new();
    }
    let take = (len - cur.offset).min(READ_CHUNK_LIMIT);
    let mut bytes = vec![0u8; take as usize];
    let Ok(n) = f.read(&mut bytes) else {
        return Vec::new();
    };
    bytes.truncate(n);
    cur.offset += n as u64;
    cur.carry.extend_from_slice(&bytes);
    let mut out = Vec::new();
    while let Some(pos) = cur.carry.iter().position(|b| *b == b'\n') {
        let line: Vec<u8> = cur.carry.drain(..=pos).collect();
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches('\n').trim_end_matches('\r');
        if !text.trim().is_empty() {
            out.push(text.to_string());
        }
    }
    if cur.carry.len() > CARRY_LIMIT {
        cur.carry.clear(); // 半行异常超长：丢掉，等下一个换行重新对齐
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("piflash-s7-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn only_task_ledgers_are_interesting() {
        assert!(is_task_ledger(Path::new("/s/a.tasks.jsonl")));
        assert!(is_task_ledger(Path::new("/s/A.TASKS.JSONL")));
        assert!(!is_task_ledger(Path::new("/s/a.jsonl")));
        assert!(!is_task_ledger(Path::new("/s/a.tasks.jsonl~")));
        assert!(!is_task_ledger(Path::new("/s/a.tasks")));
        assert!(!is_task_ledger(Path::new("/s")));
    }

    #[test]
    fn all_task_rows_are_view_only() {
        let ledger = Path::new("D:/sessions/proj/s1.tasks.jsonl");
        let started = envelope_for_line(
            ledger,
            r#"{"ts":1,"seq":1,"type":"started","taskId":"task_a","pid":42}"#,
        )
        .unwrap();
        assert_eq!(started.kind, "task.started");
        assert_eq!(started.delivery, Delivery::View);
        assert_eq!(started.event_id, "s7.task_file:task_a:1");
        assert_eq!(started.detail.as_deref(), Some("task:task_a"));
        // 目标 = 台账反解出的会话文件（分隔符随平台，判文件名更稳）
        let target = PathBuf::from(started.target.as_deref().unwrap());
        assert_eq!(target.file_name().unwrap(), "s1.jsonl");
        assert_eq!(target.parent().unwrap().file_name().unwrap(), "proj");

        let updated = envelope_for_line(
            ledger,
            r#"{"ts":2,"seq":2,"type":"updated","taskId":"task_a","outputBytes":48211}"#,
        )
        .unwrap();
        assert_eq!(updated.delivery, Delivery::View);
        assert_eq!(updated.detail.as_deref(), Some("task:task_a 48211B"));

        let settled = envelope_for_line(
            ledger,
            r#"{"ts":3,"seq":3,"type":"settled","taskId":"task_a","status":"completed","exitCode":0,"durationMs":128000,"outputPath":"D:/sessions/proj/s1.tasks/task_a.out"}"#,
        )
        .unwrap();
        assert_eq!(settled.kind, "task.settled");
        assert_eq!(settled.delivery, Delivery::View);
        assert_eq!(settled.event_id, "s7.task_file:task_a:3");
        assert_eq!(
            settled.detail.as_deref(),
            Some("task:task_a completed exit=0 128.0s output=D:/sessions/proj/s1.tasks/task_a.out")
        );
    }

    #[test]
    fn bad_lines_and_non_ledgers_are_skipped() {
        let ledger = Path::new("D:/sessions/proj/s1.tasks.jsonl");
        assert!(envelope_for_line(ledger, "not json").is_none());
        assert!(envelope_for_line(ledger, r#"{"seq":1,"type":"started"}"#).is_none());
        assert!(envelope_for_line(ledger, r#"{"seq":1,"type":"noise","taskId":"t"}"#).is_none());
        // 台账路径不合法 → 没有唤醒目标，宁可丢也不投给错会话
        assert!(envelope_for_line(Path::new("D:/sessions/proj/s1.jsonl"), "{}").is_none());
    }

    #[test]
    fn tail_reads_only_complete_new_lines_and_survives_split_utf8() {
        let dir = tmp("tail");
        let f = dir.join("s1.tasks.jsonl");
        std::fs::write(&f, "one\npart").unwrap();
        let mut cur = Cursor {
            offset: 0,
            carry: Vec::new(),
        };
        assert_eq!(read_new_lines(&f, &mut cur), vec!["one"]);
        // 补齐半行 + 再写一整行；中文被拆在两个字节块之间也不能劈
        std::fs::write(&f, "one\npart二\nthree\n").unwrap();
        assert_eq!(read_new_lines(&f, &mut cur), vec!["part二", "three"]);
        // 无新内容不重复吐
        assert!(read_new_lines(&f, &mut cur).is_empty());
        // 轮转（文件变短）从头再读
        std::fs::write(&f, "fresh\n").unwrap();
        assert_eq!(read_new_lines(&f, &mut cur), vec!["fresh"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
