//! 046-S2 定时调度服务（共有，不属 046 专属；046-0「定时调度服务」节）。
//!
//! 调度只懂时间不懂任务：唯一 timer 20s 一 tick，[`ScheduleSource`] 注册表 +
//! in-flight 集合；**无存储、无业务语义、无 dev-flag**——空注册表时泵空转
//! 成本 ≈ 0（20s 查一次）。后续闲时队列等周期类需求同泵注册，不另起 timer。
//!
//! - 唤醒源 = 20s timer ∪ 库写信号（tasks/store.rs [`store_changed`]——
//!   唯一「写 → UI」通道：UI / endpoint / 结算写点一律不自刷，信号到 →
//!   立即 tick；tick 进行中到来的信号由 channel 缓冲，不丢弃）；
//! - 启动时序：[`spawn`] 先跑全部 source 的 recover（source 自清上个实例
//!   残留）再进等待循环；
//! - UI 刷新唯一出口 = tick 末尾 tasks_refresh + cx.notify()（状态驱动，
//!   不自建轮询）；
//! - misfire 宽限等通用判定以纯函数 helper 提供在消费侧（tasks/sched.rs）。
//!
//! log 约定 `[scheduler]`：source 注册/移除、recover 清理条数、tick 认领/
//! 派发条数（仅变化时记，防刷屏）。一律经 [`sched_log`] 落 pfctx.log
//! （debug 构建另回显终端）——release 不得 eprintln 直打（烟测零输出门禁）。

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::StreamExt;

use crate::Chat;

/// tick 周期：最小档周期是分钟级，20s 轮询足以按时命中且开销低（ZCode 同值）。
const TICK_SECS: u64 = 20;

/// 一个到期作业（source 自描述：`key` = in-flight 身份，tasks = def id）。
#[derive(Debug, Clone)]
pub(crate) struct DueJob {
    pub key: String,
    /// 本轮理论触发时刻（runId / 台账语义用；misfire 判定已在 claim 内完成）。
    #[allow(dead_code)]
    pub scheduled_at: i64,
    /// 手动派发标记（run_now 走 [`dispatch_manual`] 置 true）：落台账 trigger
    /// 与结算语义（manual 不重排周期）。2026-11-22 修：此前 execute 不分来源
    /// 恒记 Schedule——手动运行被误标 schedule 且结算污染 next_run。
    pub manual: bool,
}

/// 作业执行结果（oneshot 送回；source 在 settle 里解释成自己的账）。
#[derive(Debug, Clone)]
pub(crate) struct JobOutcome {
    /// 终态细分键（tasks 解释为 ok / failed / timeout）。
    pub kind: &'static str,
    pub success: bool,
    /// 结果载荷（tasks → result_json；JSON 文本，None = 无）。
    pub detail: Option<String>,
}

impl JobOutcome {
    /// 046-S3 执行链回报成功用。
    #[allow(dead_code)]
    pub fn ok(detail: Option<String>) -> Self {
        Self {
            kind: "ok",
            success: true,
            detail,
        }
    }

    pub fn failed(kind: &'static str, detail: Option<String>) -> Self {
        Self {
            kind,
            success: false,
            detail,
        }
    }

    /// 派发失败（execute 返回 Err）的统一载荷新闻。
    pub(crate) fn dispatch_failed(err: &str) -> Self {
        Self::failed(
            "failed",
            Some(format!(
                "{{\"error\":\"派发失败: {}\"}}",
                err.replace('"', "'")
            )),
        )
    }

    /// oneshot 送回通道断开（执行方 drop 未回报）——按失败结算。
    fn lost() -> Self {
        Self::failed("failed", Some("{\"error\":\"执行链 oneshot 丢失\"}".into()))
    }
}

/// 派发回报通道（execute spawn 的执行体持有 Sender，泵 spawn 的结算协程
/// 持有 Receiver）。
pub(crate) type JobRx = futures::channel::oneshot::Receiver<JobOutcome>;

/// 调度源契约（实现方经 [`register`] 注册；main 线程调用）。
pub(crate) trait ScheduleSource: Send + Sync {
    /// source 标识（log 用）。
    fn id(&self) -> &'static str;
    /// 启动时自清上个实例残留 → 清理条数（log 用）。
    fn recover(&self, now: i64) -> Result<usize, String>;
    /// 认领到期作业。`in_flight` = 已派发未结算 key（防重复派发）；
    /// 运行中再触发 = 接力（保持到期不返回，结算后补跑）；misfire 超窗
    /// 类作业由 source 自行静默丢弃后**不返回**（不落账）。
    fn claim(&self, now: i64, in_flight: &HashSet<String>) -> Vec<DueJob>;
    /// 派发（spawn 执行体，oneshot 回报）。Err = 派发失败——v1 不自动重试，
    /// 直接结算 failed，下轮按周期继续。
    fn execute(
        &self,
        job: &DueJob,
        chat: &mut Chat,
        cx: &mut gpui::Context<Chat>,
    ) -> Result<JobRx, String>;
    /// 结算：写结果账（调度指针已由 claim 认领时消费前推，结算不碰）。
    fn settle(&self, job: DueJob, outcome: JobOutcome, now: i64);
}

static SOURCES: Mutex<Vec<Arc<dyn ScheduleSource>>> = Mutex::new(Vec::new());
/// 已派发未结算的作业 key（单飞集合；claim 时传给 source 防重复派发）。
/// 内部 Vec（`HashSet::new` 非 const 不能进 static；条目 ≤ 并发作业数）。
static IN_FLIGHT: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// tick 进行中（重入保护；合并去重由信号 channel 缓冲天然承担）。
static TICKING: AtomicBool = AtomicBool::new(false);
/// 仅变化时记 log：上次 (认领, 派发) 条数。
static LAST_TICK_LOG: Mutex<(usize, usize)> = Mutex::new((0, 0));

/// Unix ms（泵与业务侧共用的时间源；测试注入由纯函数参数承担）。
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// `[scheduler]` 诊断日志：落 pfctx.log（宿主模块留痕入口，pfctx_ops 的
/// `[agent]` 行同款），debug 构建另回显终端（cargo run 排障习惯不变）。
/// 不 eprintln 直打——发版烟测要求启动 stdout/stderr 零输出：2026-11-23 0.6.1
/// 重跑实录：source 注册 / recover 两行无条件直打，实例走到调度泵即卡门禁
/// （0.6.0 起就在，此前烟测是实例没走到这步才侥幸放行）。
fn sched_log(msg: impl std::fmt::Display) {
    let msg = msg.to_string();
    #[cfg(debug_assertions)]
    eprintln!("[scheduler] {msg}");
    pf_context::log("scheduler", &msg);
}

/// 注册调度源（幂等不查重——启动期一次调用；S4 dev-flag 门住注册点）。
pub(crate) fn register(source: Arc<dyn ScheduleSource>) {
    let id = source.id();
    SOURCES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(source);
    sched_log(format!("source 注册: {id}"));
}

/// in-flight 快照（任务状态面 running 读点；已排序）。
pub(crate) fn in_flight_keys() -> Vec<String> {
    let mut v: Vec<String> = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).clone();
    v.sort();
    v
}

/// in-flight 快照（claim 的防重复派发集合）。
fn in_flight_set() -> HashSet<String> {
    IN_FLIGHT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect()
}

fn add_in_flight(key: &str) {
    let mut v = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
    if !v.iter().any(|k| k == key) {
        v.push(key.to_string());
    }
}

fn remove_in_flight(key: &str) {
    IN_FLIGHT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|k| k != key);
}

/// 手动清除在途标记（046-S4 删除中止：run 已随任务删除，结算不会再发生）。
pub(crate) fn clear_in_flight(key: &str) {
    remove_in_flight(key);
}

/// 作业在途查询（run_now 手动派发的运行中守卫，§1.5 ⋯菜单置灰双保险）。
#[allow(dead_code)] // 046-S4 菜单/删除接线
pub(crate) fn is_in_flight(key: &str) -> bool {
    IN_FLIGHT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|k| k == key)
}

/// 按 id 取 source（run_now 手动派发复用 tasks source 的 execute/settle 管线）。
#[allow(dead_code)] // 046-S4 接线
pub(crate) fn source_by_id(id: &str) -> Option<Arc<dyn ScheduleSource>> {
    sources().into_iter().find(|s| s.id() == id)
}

/// 启动泵（startup/pumps.rs 拉起）：recover 编排 → 首轮 tick 即刻 →
/// 等待循环（20s timer ∪ 库写信号任一到来即 tick）。
pub(crate) fn spawn(cx: &mut gpui::Context<Chat>) {
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
    crate::tasks::store::set_signal_sender(tx);
    cx.spawn(async move |this, cx| {
        // 启动时序：先跑全部 source 的 recover，再进等待循环
        let ok = this.update(cx, |_, _| recover_all()).is_ok();
        if !ok {
            return; // 实体已亡（窗口秒关）
        }
        // 首轮 tick 不等 timer 即刻跑（2026-11-22 修：原来任务状态面要等
        // 满 20s 第一 tick 才有数据——任务页开屏「全部任务 0」十几秒的根
        // 因）。tick 本身 µs 级（缓存 ≤20 行），claim/派发语义与首轮 timer
        // 完全一致，无额外成本。
        if !tick_round(&this, cx).await {
            return;
        }
        loop {
            // 等待源 = timer ∪ store_changed 信号：写点（UI CRUD / endpoint
            // 工具 / 结算）成功即发信号 → 这里立即醒来刷状态面，不再等 20s
            // 兑底。timer 每轮重建（语义不变：距上次 tick ≤ 20s）。
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_secs(TICK_SECS));
            let _ = futures::future::select(Box::pin(timer), rx.next()).await;
            // 合并同刻多信号：一次 tick 全量重读
            while rx.try_recv().is_ok() {}
            if !tick_round(&this, cx).await {
                return;
            }
        }
    })
    .detach();
}

/// 一轮 tick（信号经 channel 缓冲合并，无需补跑循环——旧 tick_requested
/// 两变量方案随信号通道化退役）。返回 false = 实体已亡。
async fn tick_round(this: &gpui::WeakEntity<Chat>, cx: &mut gpui::AsyncApp) -> bool {
    this.update(cx, |chat, cx| tick(chat, cx)).is_ok()
}

/// 启动 recover：逐 source 自清上个实例残留。
fn recover_all() {
    for source in sources() {
        match source.recover(now_ms()) {
            Ok(n) => sched_log(format!("recover {} 清理 {n} 条", source.id())),
            Err(e) => sched_log(format!("recover {} 失败: {e}", source.id())),
        }
    }
}

/// 一轮 tick：逐 source 认领 → 派发（spawn 结算协程）→ 统一刷新。
fn tick(chat: &mut Chat, cx: &mut gpui::Context<Chat>) {
    if TICKING.swap(true, Ordering::SeqCst) {
        return; // 重入保护（主线程串行下理论不可达）
    }
    let now = now_ms();
    let mut claimed = 0usize;
    let mut dispatched = 0usize;
    for source in sources() {
        for job in source.claim(now, &in_flight_set()) {
            claimed += 1;
            match source.execute(&job, chat, cx) {
                Ok(rx) => {
                    dispatched += 1;
                    add_in_flight(&job.key);
                    spawn_settle(Arc::clone(&source), job, rx, cx);
                }
                Err(e) => {
                    // 派发失败：v1 不自动重试，直接结算 failed，下轮按周期继续
                    // （ZCode automationRepo 退避重试列为 v2）
                    sched_log(format!("派发失败 {} task={}: {e}", source.id(), job.key));
                    source.settle(job, JobOutcome::dispatch_failed(&e), now_ms());
                }
            }
        }
    }
    // 046 兜底：在途任务上下文等不到轮终的就地结算（进程已退出 / 唤醒
    // 丢失；轮终永不到 → in-flight 永不出 → 任务再不被调度）；pending 为
    // 空时零成本。先于 claim：本轮放不出的 in-flight 由结算写台账的
    // store_changed 信号唤醒下一轮 tick
    crate::tasks::run::sweep_lost_sessions(chat, cx);
    // tick 级状态面刷新 + 重绘（claim 里可能落了 skipped run；缓存 ≤20 行 µs 级）
    chat.tasks_refresh();
    cx.notify();
    log_tick_counts(claimed, dispatched);
    TICKING.store(false, Ordering::SeqCst);
}

/// 结算协程（tick 定时派发与 run_now 手动派发共用）：等 oneshot → settle →
/// 出 in-flight → 刷任务状态面 + 统一 cx.notify()（状态驱动 UI，§1.5）。
pub(crate) fn spawn_settle(
    source: Arc<dyn ScheduleSource>,
    job: DueJob,
    rx: JobRx,
    cx: &mut gpui::Context<Chat>,
) {
    cx.spawn(async move |_this, _cx| {
        let outcome = rx.await.unwrap_or_else(|_| JobOutcome::lost());
        let kind = outcome.kind;
        source.settle(job.clone(), outcome, now_ms());
        remove_in_flight(&job.key);
        // 095-0-A S1：结算即事件（总线广播，A 期无注入对象——B/046 订阅）
        // 面板刷新不在此处：settle 写台账 → store_changed 信号 → 泵即到即刷
        // （单通道；同步段无 await，泵只能在本段让出后才可能 tick，in_flight
        // 已先清，running 快照不会出鬼影）。
        crate::services::eventbus::sources::task_settle::publish(source.id(), &job.key, kind);
    })
    .detach();
}

/// 手动派发（046-S3 run_now / §1.5「立即运行」）：进 in-flight → execute →
/// 结算协程；派发失败直接结算 failed（manual 不动周期，settle_job 保证）。
/// 运行中再触发被守卫挡下（静默返回——菜单已置灰，这里是双保险）。
pub(crate) fn dispatch_manual(
    source: Arc<dyn ScheduleSource>,
    job: DueJob,
    chat: &mut Chat,
    cx: &mut gpui::Context<Chat>,
) {
    if is_in_flight(&job.key) {
        return;
    }
    match source.execute(&job, chat, cx) {
        Ok(rx) => {
            add_in_flight(&job.key);
            spawn_settle(source, job, rx, cx);
        }
        Err(e) => {
            sched_log(format!("手动派发失败 {}: {e}", job.key));
            // 派发失败落台账（run.rs 派发失败路径）→ store_changed 信号 → 泵刷新
            source.settle(job, JobOutcome::dispatch_failed(&e), now_ms());
        }
    }
}

fn sources() -> Vec<Arc<dyn ScheduleSource>> {
    SOURCES.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// tick 条数 log（仅变化时记，防刷屏——046-0 log 约定）。
fn log_tick_counts(claimed: usize, dispatched: usize) {
    let mut last = LAST_TICK_LOG.lock().unwrap_or_else(|e| e.into_inner());
    if *last != (claimed, dispatched) {
        sched_log(format!("tick 认领 {claimed} 派发 {dispatched}"));
        *last = (claimed, dispatched);
    }
}
