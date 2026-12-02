//! 跨源任务聚合视图（095-0-B）。
//!
//! **只读不记账**：每类任务的真源仍在各自负责方——
//! - 046 自动任务 → `pf-context` 的 `task_runs`（[`TasksState::runs`] 缓存）
//! - 095-1 会话后台任务 → `<会话>.tasks.jsonl`（[`super::agent::ledger`]）
//! - 子代理 → `SessionRuntime.subagents` 内存账本
//! - 会话运行态 → runtime 池的 `agent_running`
//!
//! 本模块只做两件事：把四源投影成同一 [`TaskStatus`] 口径的行，按
//! 「运行中在前、各自时间倒序」排序裁剪；状态签名变化时报告给调用方
//! （由 Chat 发一条 `registry.changed` 广播事件——视图变迁本身也是事件）。
//!
//! 为什么单独一层：用户问「现在有多少任务在跑」时，答案不该由 UI 各处
//! 自拼；也让 095-1-T4 的子代理按钮与本视图共用同一张映射表。

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use pf_context::domain::tasks::{TaskKind, TaskRun, TaskStatus};

use super::agent::ledger::{self, AgentTaskRow};
use crate::session::runtime::ChildStatus;

/// 历史行保留上限（运行中的行全留，终态只留最近这么多）。
pub(crate) const HISTORY_LIMIT: usize = 50;
/// 跨会话扫描单文件读尾上限：只要「还在跑 / 刚结束」的几行，不搬全史。
const SCAN_TAIL_BYTES: u64 = 64 * 1024;

/// 聚合行的来源（UI 分组 / 排障用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// 会话正在跑一轮（runtime 池 `agent_running`）
    Session,
    /// 046 Agent 任务运行
    AutoAgent,
    /// 046 脚本任务运行
    AutoScript,
    /// 095-1 会话后台任务（shell）
    AgentTask,
    /// 044 子代理
    Subagent,
}

impl Source {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Source::Session => "session",
            Source::AutoAgent => "auto_agent",
            Source::AutoScript => "auto_script",
            Source::AgentTask => "agent_task",
            Source::Subagent => "subagent",
        }
    }
}

/// 聚合视图的一行（纯派生，不持久化）。
#[derive(Clone, Debug)]
pub(crate) struct RegistryRow {
    pub id: String,
    pub source: Source,
    pub title: String,
    pub status: TaskStatus,
    /// Unix ms；子代理账本没有时间戳，记 0（排最后）。
    pub started_at: i64,
    pub ended_at: Option<i64>,
    /// 补充信息（输出路径 / 会话路径 / 子代理 label），UI hover 用。
    pub detail: Option<String>,
}

/// 跨会话扫描结果的中转站：后台线程写一次，UI 泵取走。
static SCAN: OnceLock<Mutex<Option<Vec<RegistryRow>>>> = OnceLock::new();

fn scan_slot() -> &'static Mutex<Option<Vec<RegistryRow>>> {
    SCAN.get_or_init(|| Mutex::new(None))
}

/// 启动一次后台扫描（服务端会话根 → 全部 `*.tasks.jsonl`）。
/// 线程名固定 `pf-scan-tasks`；设备慢/目录大也不挡首帧（铁律）。
pub(crate) fn spawn_scan() {
    let Some(root) = pi_link::sessions::sessions_root() else {
        return;
    };
    std::thread::Builder::new()
        .name("pf-scan-tasks".into())
        .spawn(move || {
            let t0 = std::time::Instant::now();
            let (rows, sessions) = scan_ledgers_with_sessions(&root);
            // 基线上交：topbar 后台任务总数的清单外观察集（bg.rs）
            super::agent::bg::stash_baseline(sessions);
            let n = rows.len();
            if let Ok(mut slot) = scan_slot().lock() {
                *slot = Some(rows);
            }
            crate::perf_span("tasks.registry_scan", t0);
            if n > 0 {
                pf_context::log("tasks", &format!("registry scan: {n} ledger row(s)"));
            }
        })
        .ok();
}

/// 取走扫描结果（没到/已取过 = None）。
pub(crate) fn take_scan() -> Option<Vec<RegistryRow>> {
    scan_slot().lock().ok().and_then(|mut s| s.take())
}

/// 聚合状态（Chat 直属字段）。
#[derive(Default)]
pub(crate) struct TaskRegistry {
    pub rows: Vec<RegistryRow>,
    pub running: usize,
    /// 跨会话扫描行（启动时一次；取走后常驻，不反复扫盘）
    pub scanned: Vec<RegistryRow>,
    /// 运行中的子代理数（T4 按钮/状态栏聚合的 O(1) 读点）
    pub subagents_running: u32,
    /// 上次发布时的状态签名（变迁检测）
    sig: u64,
}

impl TaskRegistry {
    /// 用一批输入刷新视图；返回**状态是否变了**（签名含 id+status，
    /// 标题/详情变化不触发广播，避免时钟类抖动叫醒别人）。
    pub(crate) fn refresh(&mut self, inputs: Vec<RegistryRow>) -> bool {
        let mut rows = shape(inputs);
        let running = rows.iter().filter(|r| r.status.is_running()).count();
        let sig = signature(&rows);
        let changed = sig != self.sig;
        self.sig = sig;
        self.running = running;
        self.rows = std::mem::take(&mut rows);
        changed
    }
}

/// 排序 + 裁剪：运行中在前（按开始时间倒序），历史随后（同序），裁到
/// [`HISTORY_LIMIT`]——与 095-1 面板 [`super::agent::ledger::shape`] 同口径。
pub(crate) fn shape(mut rows: Vec<RegistryRow>) -> Vec<RegistryRow> {
    // 同一 id 可能来自「当前会话实读」与「启动扫描」两路：运行态优先，
    // 其余保留先到（扫描是旧快照，实读更新）
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut deduped: Vec<RegistryRow> = Vec::with_capacity(rows.len());
    for row in rows {
        match seen.get(&row.id).copied() {
            None => {
                seen.insert(row.id.clone(), deduped.len());
                deduped.push(row);
            }
            Some(ix) => {
                if row.status.is_running() && !deduped[ix].status.is_running() {
                    deduped[ix] = row;
                }
            }
        }
    }
    rows = deduped;
    rows.sort_by(|a, b| {
        b.status
            .is_running()
            .cmp(&a.status.is_running())
            .then(b.started_at.cmp(&a.started_at))
    });
    if rows.len() > HISTORY_LIMIT {
        // 运行中的行无论多老都留；终态只留最近（运行数超上限时允许超长）
        let mut out: Vec<RegistryRow> = rows
            .iter()
            .filter(|r| r.status.is_running())
            .cloned()
            .collect();
        let room = HISTORY_LIMIT.saturating_sub(out.len());
        out.extend(
            rows.iter()
                .filter(|r| r.status.is_terminal())
                .take(room)
                .cloned(),
        );
        return out;
    }
    rows
}

fn signature(rows: &[RegistryRow]) -> u64 {
    let mut h = DefaultHasher::new();
    for r in rows {
        r.id.hash(&mut h);
        r.status.as_str().hash(&mut h);
    }
    h.finish()
}

// ---- 各源 → 行（纯函数，单测直接喂） ----

/// 046 运行 → 行（`title` 由调用方从 defs 查出；脚本/Agent 分源）。
pub(crate) fn from_auto_run(run: &TaskRun, title: &str, script: bool) -> RegistryRow {
    RegistryRow {
        id: format!("auto:{}:{}", run.def_id, run.id),
        source: if script {
            Source::AutoScript
        } else {
            Source::AutoAgent
        },
        title: title.to_string(),
        status: TaskStatus::from(run.outcome),
        started_at: run.started_at,
        ended_at: run.finished_at,
        detail: run.session_path.clone(),
    }
}

/// 095-1 台账行 → 行（台账里的 `started`/`settled` 已是线缆六态）。
pub(crate) fn from_agent_row(row: &AgentTaskRow) -> RegistryRow {
    RegistryRow {
        id: format!("task:{}", row.task_id),
        source: Source::AgentTask,
        title: row
            .description
            .clone()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| row.command.clone()),
        status: row.status,
        started_at: row.started_at,
        ended_at: row.ended_at,
        detail: row.output_path.clone(),
    }
}

/// 044 子代理记录 → 行。
pub(crate) fn from_subagent(
    call_id: &str,
    label: Option<&str>,
    status: ChildStatus,
) -> RegistryRow {
    RegistryRow {
        id: format!("sub:{call_id}"),
        source: Source::Subagent,
        title: label.unwrap_or("subagent").to_string(),
        status: subagent_status(status),
        // 子代理账本没有时间戳（只有轮序）：0 = 排在同刻历史里
        started_at: 0,
        ended_at: None,
        detail: None,
    }
}

/// 会话运行态 → 行（一轮对话就是一件任务）。
pub(crate) fn from_running_session(key: &str, title: &str) -> RegistryRow {
    RegistryRow {
        id: format!("session:{key}"),
        source: Source::Session,
        title: title.to_string(),
        status: TaskStatus::Running,
        started_at: 0,
        ended_at: None,
        detail: None,
    }
}

/// 子代理六态 → 统一六态（T4 子代理按钮与本表共用，不另立枚举）。
pub(crate) fn subagent_status(s: ChildStatus) -> TaskStatus {
    match s {
        ChildStatus::Running => TaskStatus::Running,
        ChildStatus::Completed => TaskStatus::Completed,
        // 被预算打断 / 主动中止：执行方自己停下
        ChildStatus::Aborted | ChildStatus::MaxTurns => TaskStatus::Stopped,
        ChildStatus::Error => TaskStatus::Failed,
        // 并发/配额拒绝：没真正跑起来
        ChildStatus::Rejected => TaskStatus::Cancelled,
    }
}

/// 状态 → 语义色：**全仓唯一实现**（2026-11-30 用户定规「颜色太多记不住」）。
///
/// 四桶，对所有任务一视同仁（子代理 / 会话后台脚本 / 046 自动任务 / 会话轮）：
/// - 成功 → [`theme::NOTICE`](crate::appearance::theme::NOTICE) 青
/// - 错误 → [`Theme::danger`](crate::appearance::theme::Theme::danger) 红
/// - 叫停、意外中止（stopped / killed / lost）→
///   [`theme::WARN`](crate::appearance::theme::WARN) 黄
/// - 取消（cancelled，含并发被拒）→
///   [`Theme::text_dim`](crate::appearance::theme::Theme::text_dim) 灰
///
/// 运行中不属终态语义，用 [`Theme::accent`](crate::appearance::theme::Theme::accent)
/// 表示「在动」；只有会话内子代理点例外走中性灰（[`ChildStatus::tone`]，避免
/// 已收尾的轮看起来仍在活动）。
pub(crate) fn status_color(status: TaskStatus, t: &crate::appearance::theme::Theme) -> u32 {
    match status {
        TaskStatus::Running => t.accent,
        TaskStatus::Completed => crate::appearance::theme::NOTICE,
        TaskStatus::Failed => t.danger,
        TaskStatus::Stopped | TaskStatus::Killed | TaskStatus::Lost => {
            crate::appearance::theme::WARN
        }
        TaskStatus::Cancelled => t.text_dim,
    }
}

/// 扫会话根下所有 `*.tasks.jsonl`（跨会话历史/孤儿任务）。
///
/// 每次只读文件尾 [`SCAN_TAIL_BYTES`]：目的是发现**还在跑 / 刚结束**的任务，
/// 不是搬全部历史。调用方应在后台线程里跑（启动一次 + 新项目切换时）。
pub(crate) fn scan_ledgers(root: &Path) -> Vec<RegistryRow> {
    scan_ledgers_with_sessions(root).0
}

/// 同 [`scan_ledgers`]，但顺带返回见过的台账对应会话路径（topbar 后台
/// 任务总数的观察集基线，bg.rs）。
pub(crate) fn scan_ledgers_with_sessions(root: &Path) -> (Vec<RegistryRow>, Vec<PathBuf>) {
    let mut out = Vec::new();
    let mut sessions = Vec::new();
    let Ok(dirs) = std::fs::read_dir(root) else {
        return (out, sessions);
    };
    for dir in dirs.flatten() {
        let Ok(ft) = dir.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let Ok(files) = std::fs::read_dir(dir.path()) else {
            continue;
        };
        for f in files.flatten() {
            let p = f.path();
            if !super::agent::ledger::is_task_ledger(&p) {
                continue;
            }
            if let Some(s) = pi_link::paths::session_file_from_agent_task_ledger(&p) {
                sessions.push(s);
            }
            for row in ledger::load_tail(&p, SCAN_TAIL_BYTES) {
                out.push(from_agent_row(&row));
            }
        }
    }
    (out, sessions)
}

// ---- Chat 接线 ----

impl crate::Chat {
    /// 汇总四源（+ 启动扫描）刷新聚合视图；状态变迁时发一条广播事件。
    ///
    /// 频率自限：`bus_pump` 每跳都调，但内部 1s 去抖 + 台账 mtime 未变不重读。
    pub(crate) fn registry_refresh(&mut self, cx: &mut gpui::Context<Self>) {
        const MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1000);
        if self.registry_last_tick.elapsed() < MIN_INTERVAL {
            return;
        }
        self.registry_last_tick = std::time::Instant::now();

        if let Some(rows) = take_scan() {
            self.registry.scanned = rows;
            self.registry_force_next = true;
        }

        let mut inputs: Vec<RegistryRow> = Vec::new();

        // 046 自动任务：def 标题与 kind 从缓存查（runs 已按 started_at 倒序）
        let defs: HashMap<&str, (&str, bool)> = self
            .tasks
            .defs
            .iter()
            .map(|d| {
                (
                    d.def.id.as_str(),
                    (
                        d.def.title.as_str(),
                        matches!(d.spec.kind, TaskKind::Script),
                    ),
                )
            })
            .collect();
        for run in &self.tasks.runs {
            let (title, script) = defs
                .get(run.def_id.as_str())
                .copied()
                .unwrap_or((run.def_id.as_str(), false));
            inputs.push(from_auto_run(run, title, script));
        }

        // 运行中的会话 + 各自子代理账本
        let keys: Vec<String> = self
            .pool
            .runtimes
            .iter()
            .filter(|(_, rt)| rt.read(cx).agent_running)
            .map(|(k, _)| k.clone())
            .collect();
        for key in &keys {
            let title = self.session_title_of(key, cx);
            inputs.push(from_running_session(key, &title));
        }
        let mut subagents_running = 0;
        for (_key, rt) in &self.pool.runtimes {
            let rt = rt.read(cx);
            subagents_running += rt.subagents.running_count();
            for (call_id, rec) in rt.subagents.records() {
                inputs.push(from_subagent(call_id, rec.label.as_deref(), rec.status));
            }
        }
        self.registry.subagents_running = subagents_running;

        // 当前会话的 095-1 台账（文件未变不重读）
        if let Some(path) = self.agent_tasks_session(cx) {
            let ledger = pi_link::paths::agent_task_ledger_path(&path);
            let sig = std::fs::metadata(&ledger).ok().map(|m| {
                (
                    m.len(),
                    m.modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0),
                )
            });
            if sig != self.registry_ledger_sig {
                self.registry_ledger_sig = sig;
                for row in super::agent::ledger::load(&ledger) {
                    inputs.push(from_agent_row(&row));
                }
            }
        }

        inputs.extend(self.registry.scanned.iter().cloned());

        let force = std::mem::take(&mut self.registry_force_next);
        let changed = self.registry.refresh(inputs) || force;
        if changed {
            let running = self.registry.running;
            let done = self.registry.rows.len().saturating_sub(running);
            crate::services::eventbus::publish(
                crate::services::eventbus::Envelope::new(
                    "registry.changed",
                    None,
                    format!("registry:{running}:{done}"),
                )
                .with_detail(format!("running={running} done={done}"))
                .with_delivery(crate::services::eventbus::Delivery::View),
            );
            pf_context::log(
                "tasks",
                &format!("registry changed: running={running} done={done}"),
            );
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::agent::ledger::AgentTaskRow;
    use pf_context::domain::tasks::Outcome;

    fn agent_row(id: &str, status: TaskStatus, started_at: i64) -> AgentTaskRow {
        AgentTaskRow {
            task_id: id.into(),
            command: format!("cmd {id}"),
            description: None,
            status,
            pid: None,
            started_at,
            ended_at: None,
            duration_ms: None,
            exit_code: None,
            output_path: None,
            output_bytes: 0,
        }
    }

    #[test]
    fn merge_puts_running_first_then_recent() {
        let mut reg = TaskRegistry::default();
        let changed = reg.refresh(vec![
            from_agent_row(&agent_row("done", TaskStatus::Completed, 300)),
            from_agent_row(&agent_row("run", TaskStatus::Running, 100)),
        ]);
        assert!(changed);
        assert_eq!(reg.rows.len(), 2);
        assert_eq!(reg.rows[0].id, "task:run");
        assert_eq!(reg.running, 1);
        // 同样的状态再刷 = 无变迁（不重复广播）
        assert!(!reg.refresh(vec![
            from_agent_row(&agent_row("done", TaskStatus::Completed, 300)),
            from_agent_row(&agent_row("run", TaskStatus::Running, 100)),
        ]));
        // 终态翻转 = 变迁
        assert!(reg.refresh(vec![from_agent_row(&agent_row(
            "run",
            TaskStatus::Completed,
            100
        ))]));
        assert_eq!(reg.running, 0);
    }

    #[test]
    fn auto_run_maps_outcome_and_source() {
        let run = TaskRun {
            id: 7,
            def_id: "job".into(),
            trigger: pf_context::domain::tasks::Trigger::Schedule,
            started_at: 10,
            finished_at: Some(20),
            outcome: Outcome::Timeout,
            session_path: Some("s.jsonl".into()),
            model: None,
            result_json: None,
        };
        let row = from_auto_run(&run, "每日汇总", false);
        assert_eq!(row.source, Source::AutoAgent);
        assert_eq!(row.status, TaskStatus::Killed);
        assert_eq!(row.id, "auto:job:7");
        assert_eq!(from_auto_run(&run, "脚本", true).source, Source::AutoScript);
    }

    #[test]
    fn subagent_status_matches_button_mapping() {
        assert_eq!(subagent_status(ChildStatus::Running), TaskStatus::Running);
        assert_eq!(subagent_status(ChildStatus::MaxTurns), TaskStatus::Stopped);
        assert_eq!(
            subagent_status(ChildStatus::Rejected),
            TaskStatus::Cancelled
        );
    }

    /// 四桶定规（2026-11-30）：成功青 / 错误红 / 叫停与意外中止黄 / 取消灰。
    #[test]
    fn status_color_is_four_buckets() {
        use crate::appearance::theme::{NOTICE, WARN, theme};
        let t = theme();
        assert_eq!(status_color(TaskStatus::Completed, t), NOTICE);
        assert_eq!(status_color(TaskStatus::Failed, t), t.danger);
        for s in [TaskStatus::Stopped, TaskStatus::Killed, TaskStatus::Lost] {
            assert_eq!(status_color(s, t), WARN, "{s:?}");
        }
        assert_eq!(status_color(TaskStatus::Cancelled, t), t.text_dim);
        // 叫停与取消必须分家（旧映射把 stopped 归了灰）
        assert_ne!(
            status_color(TaskStatus::Stopped, t),
            status_color(TaskStatus::Cancelled, t)
        );
    }

    #[test]
    fn shape_keeps_running_and_caps_history() {
        let mut rows: Vec<RegistryRow> = (0..HISTORY_LIMIT + 10)
            .map(|i| RegistryRow {
                id: format!("t{i}"),
                source: Source::AgentTask,
                title: "x".into(),
                status: TaskStatus::Completed,
                started_at: i as i64,
                ended_at: None,
                detail: None,
            })
            .collect();
        rows.push(RegistryRow {
            id: "live".into(),
            source: Source::AgentTask,
            title: "跑着的".into(),
            status: TaskStatus::Running,
            started_at: 0,
            ended_at: None,
            detail: None,
        });
        let shaped = shape(rows);
        assert_eq!(shaped.len(), HISTORY_LIMIT);
        assert_eq!(shaped[0].id, "live");
    }

    #[test]
    fn scan_reads_task_ledgers_only() {
        let dir = std::env::temp_dir().join(format!(
            "pf-registry-scan-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let sub = dir.join("--proj--");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(
            sub.join("s.tasks.jsonl"),
            "{\"ts\":1,\"seq\":1,\"type\":\"started\",\"taskId\":\"t1\",\"command\":\"sleep 1\",\"startedAt\":1000}\n\
             {\"ts\":2,\"seq\":2,\"type\":\"settled\",\"taskId\":\"t1\",\"status\":\"completed\"}\n",
        )
        .unwrap();
        std::fs::write(sub.join("s.jsonl"), "{}").unwrap();
        let rows = scan_ledgers(&dir);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, TaskStatus::Completed);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
