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

use pf_context::domain::tasks::{TaskKind, TaskRun, TaskStatus};

use super::agent::ledger::AgentTaskRow;
use crate::session::runtime::ChildStatus;

/// 历史行保留上限（运行中的行全留，终态只留最近这么多）。
pub(crate) const HISTORY_LIMIT: usize = 50;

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

/// 启动一次后台扫描（服务端会话根 → 全部 `*.tasks.jsonl`）。
/// 线程名固定 `pf-scan-tasks`；设备慢/目录大也不挡首帧（铁律）。
///
/// 扫描只产**会话清单**：把「哪些会话有台账」交给 `agent_tasks` 的唯一
/// 投影（[`super::agent::index::stash_baseline`]）做观察圈基线——行数据
/// 由投影统一读取，本模块不再持第二份。
pub(crate) fn spawn_scan() {
    let Some(root) = pi_link::sessions::sessions_root() else {
        return;
    };
    std::thread::Builder::new()
        .name("pf-scan-tasks".into())
        .spawn(move || {
            let t0 = std::time::Instant::now();
            let sessions = scan_task_ledger_sessions(&root);
            super::agent::index::stash_baseline(sessions);
            crate::perf_span("tasks.registry_scan", t0);
        })
        .ok();
}

/// 聚合状态（Chat 直属字段）。
#[derive(Default)]
pub(crate) struct TaskRegistry {
    pub rows: Vec<RegistryRow>,
    pub running: usize,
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

    /// 046 自动任务（Agent+脚本）运行数（2026-12-04 用户令：topbar 第三
    /// 指示口径）。跨源聚合里只取本源——不与后台任务/子代理重复计数。
    pub(crate) fn running_auto(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| {
                r.status.is_running() && matches!(r.source, Source::AutoAgent | Source::AutoScript)
            })
            .count()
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

/// 扫会话根下所有 `*.tasks.jsonl`，返回对应会话文件路径（跨会话基线）。
///
/// 只要会话清单——台账行由 `agent_tasks` 的唯一投影统一读取（行数据不经
/// 本模块）。调用方应在后台线程里跑（启动一次）。
pub(crate) fn scan_task_ledger_sessions(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(root) else {
        return out;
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
            let Some(s) = pi_link::paths::session_file_from_agent_task_ledger(&f.path()) else {
                continue;
            };
            out.push(s);
        }
    }
    out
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
        // 子代理面板行（044-3）：内存账本（轮次/用量富字段）；全局计数已
        // 改走台账投影（决策 #22），池求和口径退役
        for (_key, rt) in &self.pool.runtimes {
            let rt = rt.read(cx);
            for (call_id, rec) in rt.subagents.records() {
                inputs.push(from_subagent(call_id, rec.label.as_deref(), rec.status));
            }
        }

        // 095-1 会话后台任务：从唯一投影派生（不读盘——index 自己的节拍
        // 负责读；本模块只做跨源聚合）。只派 shell 载体：子代理活性行不进
        // 聚合视图（决策 #22，与 095-1 面板同口径）
        for (session, rows) in self.agent_tasks.index.entries() {
            let _ = session;
            for row in rows.iter().filter(|r| {
                r.carrier == crate::tasks::agent::ledger::AgentCarrier::Shell
                    && !matches!(r.status, TaskStatus::Lost)
            }) {
                inputs.push(from_agent_row(row));
            }
        }

        let changed = self.registry.refresh(inputs);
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

    /// 统一口径：某会话是否仍有后台任务在跑（044 子代理 + 095-1 异步任务）。
    /// 「这个会话还有没有活没干完」的唯一定义处，轮终提示音分流等结算时刻
    /// 判定从这里取，不许各处自拼。两源：
    /// - 044 子代理：内存账本（决策 #22 的实时真源）；runtime 不在池 = 无
    ///   活性行（退役前提是空闲，账本不会带着 Running 行被丢）
    /// - 095-1 异步任务：唯一台账投影（不读盘，index 自己的节拍负责读），
    ///   只数 shell 载体运行数——子代理载体行走上一条
    /// key = 池键（会话文件路径；draft 键无台账，查无 = 无）。
    /// 046 自动任务是独立会话，不挂在用户会话名下，不在本查询范围。
    pub(crate) fn session_has_background_work(&self, key: &str, cx: &gpui::App) -> bool {
        if self
            .pool
            .runtimes
            .get(key)
            .is_some_and(|rt| rt.read(cx).subagents.running_count() > 0)
        {
            return true;
        }
        self.agent_tasks.index.count_by(
            std::path::Path::new(key),
            crate::tasks::agent::ledger::AgentCarrier::Shell,
        ) > 0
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
            carrier: crate::tasks::agent::ledger::AgentCarrier::Shell,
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
            probe_fails: 0,
            first_seen_creation: None,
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
    fn scan_collects_session_paths_only() {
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
        std::fs::write(sub.join("s.jsonl"), "{}").unwrap();
        std::fs::write(
            sub.join("s.tasks.jsonl"),
            "{\"ts\":1,\"seq\":1,\"type\":\"started\",\"taskId\":\"t1\",\"command\":\"sleep 1\",\"startedAt\":1000}
",
        )
        .unwrap();
        std::fs::write(sub.join("other.txt"), "x").unwrap();
        let sessions = scan_task_ledger_sessions(&dir);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0], sub.join("s.jsonl"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
