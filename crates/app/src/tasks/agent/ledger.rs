//! 任务台账解析（095-1 §5/§6）：`<会话>.tasks.jsonl` → 视图行。
//!
//! 台账是**扩展写的 append-only 事件流**，PF 只读不写（扩展是唯一写者）。
//! 三种行：`started`（建行，带 pid/命令/输出路径）、`updated`（只补输出
//! 大小/尾巴）、`settled`（收口终态）。重放规则与扩展侧 `replay()` 对齐：
//! settled 之后不回升、updated 不覆盖终态。
//!
//! 读盘自限：台账恒 KB 级（updated 2s 节流），异常灌大时只读尾部 4MB 并从
//! 第一个完整行开始——宁可少几行历史，也不能让打开面板卡住。

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 历史行保留上限（面板只展示最近这么多条；台账本身不动）
pub(crate) const HISTORY_LIMIT: usize = 30;
/// 单次读盘上限（超出读尾段）
const MAX_READ_BYTES: u64 = 4 * 1024 * 1024;

/// 统一六态（095-0-B）：与 046 `Outcome`、子代理账本共用
/// `pf_context::domain::tasks::TaskStatus`，本模块不再自持枚举
/// （`from_wire` 未知字面 → `lost`；`is_running`/`as_str` 同源）。
pub(crate) use pf_context::domain::tasks::TaskStatus as AgentStatus;

/// 载体（095-1 决策 #22）：同一张台账流水，`carrier` 缺省 = shell，
/// 向后兼容旧文件；子代理行由 pf-subagents 写，格式见扩展侧 ledger.ts。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentCarrier {
    Shell,
    Subagent,
}

impl AgentCarrier {
    /// `carrier` 字段解析；缺省/未知字面归 shell（旧文件兼容）。
    fn from_wire(s: Option<&str>) -> Self {
        match s {
            Some("subagent") => Self::Subagent,
            _ => Self::Shell,
        }
    }
}

/// i18n 键（`agent_task.status.*`；纯 UI 口径，不进 domain）。
pub(crate) fn label_key(s: AgentStatus) -> &'static str {
    match s {
        AgentStatus::Running => "agent_task.status.running",
        AgentStatus::Completed => "agent_task.status.completed",
        AgentStatus::Failed => "agent_task.status.failed",
        AgentStatus::Cancelled => "agent_task.status.cancelled",
        AgentStatus::Killed => "agent_task.status.killed",
        AgentStatus::Stopped => "agent_task.status.stopped",
        AgentStatus::Lost => "agent_task.status.lost",
    }
}

/// 一行任务视图（面板/完成卡片共用；只读派生，不是持久化格式）。
#[derive(Clone, Debug)]
pub(crate) struct AgentTaskRow {
    pub task_id: String,
    /// 决策 #22：同一张流水两种载体；psp/topbar/面板/聚合全按载体分流
    pub carrier: AgentCarrier,
    pub command: String,
    pub description: Option<String>,
    pub status: AgentStatus,
    pub pid: Option<u32>,
    /// Unix ms
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub duration_ms: Option<u64>,
    pub exit_code: Option<i64>,
    pub output_path: Option<String>,
    pub output_bytes: u64,
    /// 探活连续失败计数（纯内存容错窗，2026-12-07 事故：活任务探活瞬时假→
    /// 真→假振荡，单拍失败即翻 Lost 会误标「失联」；连续
    /// `PROBE_FAIL_GRACE` 拍假才翻，真死任务只延迟 ~3s）
    pub probe_fails: u32,
    /// 身份锚点：首见探活时读到的进程内核创建时间（纯内存）。内核快照进程
    /// 终生不变、不受时钟步进影响，之后每拍只做内核对内核的相等比对；
    /// wall clock 的 startedAt 只管显示（「开始于 xx:xx」/耗时），不参与判定
    pub first_seen_creation: Option<i64>,
    // 子代理行的 childId/childSessionFile/label/profile/depth 落盘但不建模
    //（v1 只统一统计，面板/卡片不消费；要读时再加字段，不留死字段）
}

impl AgentTaskRow {
    /// 运行中 = now - startedAt；已结算 = durationMs（缺就 0）。
    pub(crate) fn elapsed_ms(&self, now_ms: i64) -> i64 {
        match self.duration_ms {
            Some(d) => d as i64,
            None if self.status.is_running() => (now_ms - self.started_at).max(0),
            None => self
                .ended_at
                .map(|e| e - self.started_at)
                .unwrap_or(0)
                .max(0),
        }
    }
}

/// 读台账 → 视图行（运行中在前、各自按时间倒序，历史裁到 [`HISTORY_LIMIT`]）。
pub(super) fn load(path: &Path) -> Vec<AgentTaskRow> {
    let Some(text) = read_capped(path) else {
        return Vec::new();
    };
    shape(parse(&text))
}

/// 排序 + 裁剪（纯函数，单测直接喂行）。
pub(super) fn shape(mut rows: Vec<AgentTaskRow>) -> Vec<AgentTaskRow> {
    rows.sort_by(|a, b| {
        b.status
            .is_running()
            .cmp(&a.status.is_running())
            .then_with(|| key_ms(b).cmp(&key_ms(a)))
    });
    let mut seen_terminal = 0usize;
    rows.retain(|r| {
        if r.status.is_running() {
            return true;
        }
        seen_terminal += 1;
        seen_terminal <= HISTORY_LIMIT
    });
    rows
}

fn key_ms(r: &AgentTaskRow) -> i64 {
    r.ended_at.unwrap_or(r.started_at)
}

/// 事件流 → 行（坏行跳过；settled 无 started 时用最小史实补一行）。
fn parse(text: &str) -> Vec<AgentTaskRow> {
    let mut rows: Vec<AgentTaskRow> = Vec::new();
    let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(task_id) = v.get("taskId").and_then(|x| x.as_str()) else {
            continue;
        };
        let Some(kind) = v.get("type").and_then(|x| x.as_str()) else {
            continue;
        };
        let ts = v.get("ts").and_then(|x| x.as_i64()).unwrap_or(0);
        // 决策 #22：同一张流水两种载体；缺省 = shell（旧文件兼容）。子代理
        // 行的 childId/sessionFile/label 等字段落盘但不建模（v1 只统一统计）
        let carrier = AgentCarrier::from_wire(v.get("carrier").and_then(|x| x.as_str()));
        match kind {
            "started" => {
                let row = AgentTaskRow {
                    task_id: task_id.to_string(),
                    carrier,
                    command: v
                        .get("command")
                        .and_then(|x| x.as_str())
                        .unwrap_or_default()
                        .to_string(),
                    description: v
                        .get("description")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    status: AgentStatus::Running,
                    pid: v
                        .get("pid")
                        .and_then(|x| x.as_u64())
                        .and_then(|p| u32::try_from(p).ok()),
                    started_at: v.get("startedAt").and_then(|x| x.as_i64()).unwrap_or(ts),
                    ended_at: None,
                    duration_ms: None,
                    exit_code: None,
                    output_path: v
                        .get("outputPath")
                        .and_then(|x| x.as_str())
                        .map(str::to_string),
                    output_bytes: 0,
                    probe_fails: 0,
                    first_seen_creation: None,
                };
                match index.get(task_id) {
                    Some(&ix) => rows[ix] = row,
                    None => {
                        index.insert(task_id.to_string(), rows.len());
                        rows.push(row);
                    }
                }
            }
            "updated" => {
                if let Some(&ix) = index.get(task_id) {
                    if rows[ix].status.is_running() {
                        rows[ix].output_bytes = v
                            .get("outputBytes")
                            .and_then(|x| x.as_u64())
                            .unwrap_or(rows[ix].output_bytes);
                    }
                }
            }
            "settled" => {
                let status =
                    AgentStatus::from_wire(v.get("status").and_then(|x| x.as_str()).unwrap_or(""));
                let exit_code = v.get("exitCode").and_then(|x| x.as_i64());
                let duration_ms = v.get("durationMs").and_then(|x| x.as_u64());
                let bytes = v.get("outputBytes").and_then(|x| x.as_u64());
                let ix = match index.get(task_id) {
                    Some(&ix) => ix,
                    // settled 无 started（台账轮转/半行丢失）：造最小史实，
                    // 让历史里仍有这条完成记录（命令未知）
                    None => {
                        index.insert(task_id.to_string(), rows.len());
                        rows.push(AgentTaskRow {
                            task_id: task_id.to_string(),
                            carrier,
                            command: String::new(),
                            description: None,
                            status: AgentStatus::Running,
                            pid: None,
                            started_at: duration_ms.map(|d| ts - d as i64).unwrap_or(ts),
                            ended_at: None,
                            duration_ms: None,
                            exit_code: None,
                            output_path: None,
                            output_bytes: 0,
                            probe_fails: 0,
                            first_seen_creation: None,
                        });
                        rows.len() - 1
                    }
                };
                let row = &mut rows[ix];
                row.status = status;
                row.exit_code = exit_code.or(row.exit_code);
                row.duration_ms = duration_ms.or(row.duration_ms);
                row.output_bytes = bytes.unwrap_or(row.output_bytes);
                row.ended_at = Some(ts);
                row.pid = None;
            }
            _ => {}
        }
    }
    rows
}

/// 只读文件尾 `max_bytes`（跨会话扫描：只找还在跑/刚结束的行）。
pub(super) fn load_tail(path: &Path, max_bytes: u64) -> Vec<AgentTaskRow> {
    let Some(text) = read_tail(path, max_bytes) else {
        return Vec::new();
    };
    shape(parse(&text))
}

/// 读盘（超限读尾段；只保留完整行——半行可能劈在多字节字符中间）。
fn read_capped(path: &Path) -> Option<String> {
    read_tail(path, MAX_READ_BYTES)
}

fn read_tail(path: &Path, max_bytes: u64) -> Option<String> {
    let md = std::fs::metadata(path).ok()?;
    let len = md.len();
    let mut f = std::fs::File::open(path).ok()?;
    let mut tail_only = false;
    if len > max_bytes {
        f.seek(SeekFrom::Start(len - max_bytes)).ok()?;
        tail_only = true;
    }
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    if tail_only {
        // 丢掉被截断的首行（可能劈 UTF-8）；没有换行就整段不要
        match bytes.iter().position(|b| *b == b'\n') {
            Some(ix) => {
                bytes.drain(..=ix);
            }
            None => return None,
        }
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// 裁决即标记（2026-12-10 用户令，二次修订：标记优于删除）：孤儿翻 lost
/// 后补写 `settled(status=lost)` 行收口僵尸组——append-only 单行追加，与
/// 扩展同写法（无重写竞态窗口，原行字节保真）。`"lost"` 是两侧一致的终态
/// 字面量（扩展 `TERMINAL_STATUSES` 含 lost，重放即收口、轮转预算照常；
/// PF `from_wire("lost")` → Lost，被标记行不进显示）。并发边界：调用方
/// 保证属主会话无活 runtime（活会话等扩展 quit stopAll 自愈）。标记行占用
/// 扩展轮转的 settled 预算 → 会话再活跃时最老的组自然轮出，台账自洁。
pub(super) fn append_lost_markers(
    path: &Path,
    tasks: &[(String, AgentCarrier)],
) -> std::io::Result<usize> {
    if tasks.is_empty() {
        return Ok(0);
    }
    // seq 续号：扫现有最大 seq。台账被扩展轮转封顶（KB 级），超限视为
    // 病态跳过（护 UI 线程；尾读窗里也看不见那批行）
    const SCAN_MAX_BYTES: u64 = 16 * 1024 * 1024;
    if std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) > SCAN_MAX_BYTES {
        return Ok(0);
    }
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut max_seq = 0u64;
    for line in text.lines() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            if let Some(s) = v.get("seq").and_then(|x| x.as_u64()) {
                max_seq = max_seq.max(s);
            }
        }
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let mut buf = String::new();
    for (i, (task_id, carrier)) in tasks.iter().enumerate() {
        let carrier = match carrier {
            AgentCarrier::Shell => "shell",
            AgentCarrier::Subagent => "subagent",
        };
        let line = serde_json::json!({
            "ts": ts,
            "seq": max_seq + 1 + i as u64,
            "type": "settled",
            "taskId": task_id,
            "carrier": carrier,
            "status": "lost",
            "stopReason": "orphan-adjudicated",
        });
        buf.push_str(&line.to_string());
        buf.push('\n');
    }
    use std::io::Write as _;
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)?
        .write_all(buf.as_bytes())?;
    Ok(tasks.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replays_started_updated_settled() {
        let text = concat!(
            r#"{"ts":1000,"seq":1,"type":"started","taskId":"t1","command":"cargo build","description":"release","pid":42,"startedAt":1000,"outputPath":"/o/t1.out"}"#,
            "\n",
            r#"{"ts":2000,"seq":2,"type":"updated","taskId":"t1","outputBytes":48211}"#,
            "\n",
            r#"{"ts":4000,"seq":3,"type":"settled","taskId":"t1","status":"completed","exitCode":0,"durationMs":3000,"outputBytes":510244}"#,
            "\n"
        );
        let rows = parse(text);
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(r.status, AgentStatus::Completed);
        assert_eq!(r.exit_code, Some(0));
        assert_eq!(r.duration_ms, Some(3000));
        assert_eq!(r.output_bytes, 510244);
        assert_eq!(r.output_path.as_deref(), Some("/o/t1.out"));
        assert_eq!(r.ended_at, Some(4000));
    }

    #[test]
    fn terminal_is_frozen_against_late_updates() {
        let text = concat!(
            r#"{"ts":1,"seq":1,"type":"started","taskId":"t1","command":"x","startedAt":1}"#,
            "\n",
            r#"{"ts":2,"seq":2,"type":"settled","taskId":"t1","status":"failed","exitCode":2,"durationMs":1}"#,
            "\n",
            r#"{"ts":3,"seq":3,"type":"updated","taskId":"t1","outputBytes":99}"#,
            "\n"
        );
        let rows = parse(text);
        assert_eq!(rows[0].status, AgentStatus::Failed);
        assert_eq!(rows[0].output_bytes, 0, "updated 不得覆盖终态");
    }

    #[test]
    fn settled_without_started_still_shows_up() {
        let rows = parse(
            r#"{"ts":5000,"seq":9,"type":"settled","taskId":"gone","status":"killed","durationMs":2000,"outputBytes":7}"#,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].task_id, "gone");
        assert_eq!(rows[0].started_at, 3000);
        assert_eq!(rows[0].duration_ms, Some(2000));
    }

    #[test]
    fn bad_lines_are_skipped_and_history_is_capped() {
        let rows = parse("not json\n{\"type\":\"started\"}\n");
        assert!(rows.is_empty());

        let mut all = Vec::new();
        for i in 0..(HISTORY_LIMIT + 5) {
            all.push(AgentTaskRow {
                task_id: format!("t{i}"),
                carrier: AgentCarrier::Shell,
                command: "x".into(),
                description: None,
                status: AgentStatus::Completed,
                pid: None,
                started_at: i as i64,
                ended_at: Some(i as i64),
                duration_ms: Some(0),
                exit_code: Some(0),
                output_path: None,
                output_bytes: 0,
                probe_fails: 0,
                first_seen_creation: None,
            });
        }
        all.push(AgentTaskRow {
            task_id: "live".into(),
            carrier: AgentCarrier::Shell,
            command: "y".into(),
            description: None,
            status: AgentStatus::Running,
            pid: Some(1),
            started_at: 0,
            ended_at: None,
            duration_ms: None,
            exit_code: None,
            output_path: None,
            output_bytes: 0,
            probe_fails: 0,
            first_seen_creation: None,
        });
        let shaped = shape(all);
        assert_eq!(shaped.len(), HISTORY_LIMIT + 1);
        assert!(shaped[0].status.is_running(), "运行中永远排最前");
    }

    #[test]
    fn unknown_terminal_maps_to_lost() {
        assert_eq!(AgentStatus::from_wire("weird"), AgentStatus::Lost);
        assert!(AgentStatus::from_wire("running").is_running());
    }

    #[test]
    fn append_lost_markers_appends_terminal_rows() {
        let dir = std::env::temp_dir().join(format!("pf-ledger-mark-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.jsonl");
        let shell = r#"{"ts":1,"type":"started","taskId":"t1","command":"x","pid":1,"startedAt":1,"seq":1}"#;
        let sub = r#"{"ts":2,"type":"started","taskId":"sub:c1.jsonl","carrier":"subagent","command":"","pid":2,"startedAt":2,"seq":2}"#;
        let done = r#"{"ts":3,"type":"settled","taskId":"t2","status":"completed","seq":9}"#;
        std::fs::write(&p, format!("{shell}\n{sub}\n{done}\n")).unwrap();
        let n = append_lost_markers(
            &p,
            &[
                ("t1".to_string(), AgentCarrier::Shell),
                ("sub:c1.jsonl".to_string(), AgentCarrier::Subagent),
            ],
        )
        .unwrap();
        assert_eq!(n, 2);
        let text = std::fs::read_to_string(&p).unwrap();
        // 原行字节保真（append-only，不重写）
        assert!(text.starts_with(&format!("{shell}\n{sub}\n{done}\n")));
        // 追加两行 settled(lost)，seq 续号（max=9 → 10,11）
        let extras: Vec<_> = text
            .lines()
            .skip(3)
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .collect();
        assert_eq!(extras.len(), 2);
        assert_eq!(extras[0]["taskId"], "t1");
        assert_eq!(extras[0]["status"], "lost");
        assert_eq!(extras[0]["carrier"], "shell");
        assert_eq!(extras[0]["seq"], 10);
        assert_eq!(extras[1]["taskId"], "sub:c1.jsonl");
        assert_eq!(extras[1]["carrier"], "subagent");
        // 重投影：僵尸行收口为 Lost，载体不被标记行改写
        let rows = parse(&text);
        let t1 = rows.iter().find(|r| r.task_id == "t1").unwrap();
        assert!(matches!(t1.status, AgentStatus::Lost));
        assert_eq!(t1.carrier, AgentCarrier::Shell);
        let c1 = rows.iter().find(|r| r.task_id == "sub:c1.jsonl").unwrap();
        assert!(matches!(c1.status, AgentStatus::Lost));
        assert_eq!(c1.carrier, AgentCarrier::Subagent);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_lost_markers_missing_or_empty_tasks_is_ok() {
        let dir = std::env::temp_dir().join(format!("pf-ledger-mark2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let miss = dir.join("missing.jsonl");
        let _ = std::fs::remove_file(&miss);
        assert_eq!(
            append_lost_markers(&miss, &[("t".into(), AgentCarrier::Shell)]).unwrap(),
            0
        );
        let empty = dir.join("empty.jsonl");
        std::fs::write(&empty, "").unwrap();
        assert_eq!(append_lost_markers(&empty, &[]).unwrap(), 0);
        assert_eq!(std::fs::read_to_string(&empty).unwrap(), "");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
