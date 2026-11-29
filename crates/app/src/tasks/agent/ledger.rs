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

/// 六态终态 + running（095-0-B 会与 046 `Outcome` 收敛，这里先按线缆字符串映射）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
    Killed,
    Stopped,
    Lost,
}

impl AgentStatus {
    /// 线缆字符串 → 状态；未知终态按 `lost` 处理（不认识 = 不可信）
    pub(crate) fn from_wire(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "killed" => Self::Killed,
            "stopped" => Self::Stopped,
            _ => Self::Lost,
        }
    }

    pub(crate) fn is_running(self) -> bool {
        self == Self::Running
    }

    /// 线缆字符串（与扩展 `TerminalStatus` 同字面；snapshot/测试断言用）
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Killed => "killed",
            Self::Stopped => "stopped",
            Self::Lost => "lost",
        }
    }

    /// i18n 键（`agent_task.status.*`）
    pub(crate) fn label_key(self) -> &'static str {
        match self {
            Self::Running => "agent_task.status.running",
            Self::Completed => "agent_task.status.completed",
            Self::Failed => "agent_task.status.failed",
            Self::Cancelled => "agent_task.status.cancelled",
            Self::Killed => "agent_task.status.killed",
            Self::Stopped => "agent_task.status.stopped",
            Self::Lost => "agent_task.status.lost",
        }
    }
}

/// 一行任务视图（面板/完成卡片共用；只读派生，不是持久化格式）。
#[derive(Clone, Debug)]
pub(crate) struct AgentTaskRow {
    pub task_id: String,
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
pub(crate) fn load(path: &Path) -> Vec<AgentTaskRow> {
    let Some(text) = read_capped(path) else {
        return Vec::new();
    };
    shape(parse(&text))
}

/// 排序 + 裁剪（纯函数，单测直接喂行）。
pub(crate) fn shape(mut rows: Vec<AgentTaskRow>) -> Vec<AgentTaskRow> {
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
        match kind {
            "started" => {
                let row = AgentTaskRow {
                    task_id: task_id.to_string(),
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

/// 读盘（超限读尾段；只保留完整行——半行可能劈在多字节字符中间）。
fn read_capped(path: &Path) -> Option<String> {
    let md = std::fs::metadata(path).ok()?;
    let len = md.len();
    let mut f = std::fs::File::open(path).ok()?;
    let mut tail_only = false;
    if len > MAX_READ_BYTES {
        f.seek(SeekFrom::Start(len - MAX_READ_BYTES)).ok()?;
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
            });
        }
        all.push(AgentTaskRow {
            task_id: "live".into(),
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
}
