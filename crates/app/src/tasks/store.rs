//! 046 TaskStore 封装：hub → context.db → pf-context TaskStore 的业务面。
//!
//! CRUD 入口（S4 UI 消费）+ 状态面缓存来源（[`list_cached`]）+ 锚点/next_run
//! 业务规则（创建即锚、编辑 schedule 才重锚——ZCode automationService 同款）。
//! 存储行形状与校验在 pf-context（S1），本层不重复。
//!
//! 写后通知单通道：所有写点成功后统一发 [`store_changed`] 信号，调度泵
//! select 唤醒立即重读（services/scheduler.rs）——UI / endpoint / 结算
//! 写后均不自刷（2026-12-01 用户令：禁止第二条 update 通道）。

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::channel::mpsc::UnboundedSender;

use pf_context::domain::tasks::{TaskDef, TaskRun, TaskSpec, TaskStore};

use super::sched;
use super::{DefRow, tasks_err, tasks_log};

/// 进程内 id 序号（时间戳已保唯一，序号防同 ms 内撞）。
#[allow(dead_code)] // 046-S4 创建任务接线
static ID_SEQ: AtomicU64 = AtomicU64::new(0);

/// 库写变更信号端（唯一「写 → UI」通道）：[`set_signal_sender`] 由调度泵
/// 启动时注册；写点经 [`store_changed`] 发一记，泵 select 即到即刷。
/// endpoint 线程无 gpui 也能发——纯 handle，unbounded 不阻塞不 panic。
static STORE_TX: OnceLock<UnboundedSender<()>> = OnceLock::new();

/// 泵启动时注册信号端（services/scheduler.rs spawn；重复注册保留首个）。
pub(crate) fn set_signal_sender(tx: UnboundedSender<()>) {
    let _ = STORE_TX.set(tx);
}

/// 写点统一出口：库已变更 → 唤醒调度泵（泵 = 唯一「库 → UI」刷新者）。
/// 泵未起（单测/裸跑）时静默丢弃。
pub(crate) fn store_changed() {
    if let Some(tx) = STORE_TX.get() {
        let _ = tx.unbounded_send(());
    }
}

/// 打开任务存储（hub 懒开 context.db；&'static 直接喂 TaskStore）。
pub(crate) fn open_store() -> Result<TaskStore<'static>, String> {
    let db = pf_context::hub().domain.db()?;
    Ok(TaskStore::new(db))
}

/// 任务定义缓存（状态面刷新源）：spec 解析失败的行跳过（单测可手工注入
/// 脏行；正常路径写前已校验）。
pub(crate) fn list_cached() -> Vec<DefRow> {
    let store = match open_store() {
        Ok(s) => s,
        Err(e) => {
            tasks_err(&format!("任务列表读取失败: {e}"));
            return Vec::new();
        }
    };
    match store.list_defs() {
        Ok(defs) => defs
            .into_iter()
            .filter_map(|def| match TaskSpec::from_json(&def.spec_json) {
                Ok(spec) => Some(DefRow { def, spec }),
                Err(e) => {
                    tasks_err(&format!("spec 解析失败（行跳过）: id={} {e}", def.id));
                    None
                }
            })
            .collect(),
        Err(e) => {
            tasks_err(&format!("任务列表查询失败: {e}"));
            Vec::new()
        }
    }
}

/// 运行台账缓存（状态面 runs 源；limit ≤ 0 = 全量，started_at 倒序）。
pub(crate) fn list_runs_cached() -> Vec<TaskRun> {
    match open_store() {
        Ok(s) => s.list_runs(None, -1).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// 创建任务：id 生成、创建即锚（anchor_at = now）、next_run 从锚点起算。
/// 返回 id。上限 20 与 spec 校验在存储层（非法值拒写）。
/// 046-S4 创建表单接线 + 对话内建任务（schedule_tool → task_endpoint）。
pub(crate) fn create_task(title: &str, spec: &TaskSpec, now: i64) -> Result<String, String> {
    create_via(&open_store()?, title, spec, now)
}

/// 注入 store 的创建核心（task_endpoint 测试直跑临时库用）。
pub(crate) fn create_via(
    store: &TaskStore<'_>,
    title: &str,
    spec: &TaskSpec,
    now: i64,
) -> Result<String, String> {
    let id = format!(
        "task-{:x}-{:x}",
        now,
        ID_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let next = sched::next_run_at(spec, now, now);
    let def = TaskDef {
        id: id.clone(),
        title: title.trim().to_string(),
        spec_json: serde_json::to_string(spec).map_err(|e| format!("spec 序列化失败: {e}"))?,
        enabled: true,
        next_run_at: next,
        anchor_at: Some(now),
        created_at: now,
        updated_at: now,
    };
    store.create(&def)?;
    store_changed();
    tasks_log(&format!("创建任务: id={id} title={}", def.title));
    Ok(id)
}

/// 保存编辑：schedule 内容变化 → 重锚 now + next_run 重算；未变（只改名称/
/// 描述等）→ 保留原锚与原 next_run（ZCode automationService.ts:279-285）。
/// 046-S4 编辑表单接线；schedule_task update 走 save_edit_via。
pub(crate) fn save_edit(
    def_id: &str,
    title: &str,
    spec: &TaskSpec,
    enabled: bool,
    now: i64,
) -> Result<(), String> {
    save_edit_via(&open_store()?, def_id, title, spec, enabled, now)
}

/// store 注入版（测试直跑临时库 / 端点复用同一连接；生产包装开全局库）。
pub(crate) fn save_edit_via(
    store: &TaskStore<'_>,
    def_id: &str,
    title: &str,
    spec: &TaskSpec,
    enabled: bool,
    now: i64,
) -> Result<(), String> {
    let old = store
        .get_def(def_id)?
        .ok_or_else(|| format!("任务不存在: {def_id}"))?;
    let old_schedule = TaskSpec::from_json(&old.spec_json).ok().map(|s| s.schedule);
    let (anchor, next) = if old_schedule.as_ref() == Some(&spec.schedule) {
        (old.anchor_at.unwrap_or(now), old.next_run_at)
    } else {
        // 改周期即重锚：anchor=now，next_run 按新规则从 now 重算
        (now, sched::next_run_at(spec, now, now))
    };
    let def = TaskDef {
        id: def_id.to_string(),
        title: title.trim().to_string(),
        spec_json: serde_json::to_string(spec).map_err(|e| format!("spec 序列化失败: {e}"))?,
        enabled,
        next_run_at: next,
        anchor_at: Some(anchor),
        created_at: old.created_at,
        updated_at: now,
    };
    store.update_def(&def)?;
    store_changed();
    tasks_log(&format!("编辑任务: id={def_id} title={}", def.title));
    Ok(())
}

/// 启用⇄停用：启用时 next_run 缺失或已过期 → 从 now 重排（锚点保留，防
/// 漂移）；未来仍有排期则原样放行。
/// 046-S4 行菜单启停接线。
#[allow(dead_code)]
pub(crate) fn set_enabled_task(def_id: &str, enabled: bool, now: i64) -> Result<(), String> {
    let store = open_store()?;
    if enabled {
        if let Some(def) = store.get_def(def_id)? {
            let due = def.next_run_at.map_or(true, |t| t <= now);
            if due {
                let spec = TaskSpec::from_json(&def.spec_json)?;
                let anchor = def.anchor_at.unwrap_or(now);
                let next = sched::next_run_at(&spec, anchor, now);
                store.reschedule(def_id, next, Some(anchor))?;
            }
        }
    }
    store.set_enabled(def_id, enabled)?;
    store_changed();
    tasks_log(&format!(
        "{}: id={def_id}",
        if enabled { "启用" } else { "停用" }
    ));
    Ok(())
}

/// 删除任务（同事务连带删 runs；删除量进 log）。运行中删除先中止再删的
/// abort 归 046-S3 执行链；本层直删后结算路径对已删任务记 error（不复活）。
/// 046-S4 删除接线。
pub(crate) fn delete_task(def_id: &str) -> Result<usize, String> {
    delete_task_via(&open_store()?, def_id)
}

/// store 注入版（同 save_edit_via）。
pub(crate) fn delete_task_via(store: &TaskStore<'_>, def_id: &str) -> Result<usize, String> {
    let n = store.delete(def_id)?;
    store_changed();
    tasks_log(&format!("删除任务: id={def_id} 连带 run {n} 条"));
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::task_endpoint::add_via;
    use futures::StreamExt;
    use futures::channel::mpsc;

    /// 单通道不变量：写点成功必发信号（泵据此即时刷新面板）。
    #[test]
    fn write_emits_store_changed_signal() {
        let (tx, mut rx) = mpsc::unbounded::<()>();
        set_signal_sender(tx);
        let dir = tempfile::tempdir().unwrap();
        let db = pf_context::domain::DbSource::open(dir.path()).unwrap();
        let s = TaskStore::new(&db);
        add_via(
            &s,
            &serde_json::json!({
                "action": "add", "title": "x", "kind": "script",
                "script_path": "C:\\t.py", "unit": "daily"
            }),
            1_799_999_000_000i64,
        )
        .unwrap();
        assert!(matches!(futures::executor::block_on(rx.next()), Some(())));
    }
}
