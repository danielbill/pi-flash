//! 046-S3 执行链：把认领到的作业变成一次真实运行。
//!
//! - **agent 任务**（§2.3）：每次触发经 session/runtime 新建会话（后台
//!   draft 懒 spawn，不抢前台）——project 用任务所选项目；model/tools/
//!   thinking 覆盖或继承；投递 prompt（task.desc）；run 记 session_path，
//!   turn 终态（`SessionEvent::TurnSettled`，唯一可靠轮终）回写 outcome。
//!   **轮终 ≠ 运行终**（2026-12-13 pi-flash-63mk）：会话仍有后台活（044
//!   子代理 / 095-1 异步任务）时首个轮终不结算，等后台活清空后的轮终再
//!   回写——结果点 / 耗时 / 产出行都按真正结束算。模型 run 内一次性冻结
//!   （ZCode fixRunModelSelection 语义）。
//! - **脚本任务**：独立子进程（不经内置终端），cwd = 脚本所在目录，
//!   **30min 超时强杀**；输出尾 + exit code 写 result_json（§1.4 脚本行
//!   620 弹窗消费）。
//! - **立即运行**：[`Chat::task_run_now`]，trigger = manual——manual 派发
//!   不走 claim、不碰周期指针（「manual 不污染 cron 节奏」，ZCode
//!   automationRepo.ts:666-751）；运行中再触发的 schedule 到点由 claim
//!   接力排队（保持到期，结算后补跑，tasks/sched.rs）。
//!
//! 两类执行体都经 oneshot 回报 [`JobOutcome`]，结算统一走 scheduler
//! `spawn_settle` → TasksSource::settle → settle_job（单一路径；只写结果
//! 不碰调度指针——指针在 claim 认领即消费时已前推）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pf_context::domain::tasks::{TaskKind, TaskSpec, Trigger};

use gpui::AppContext as _;

use crate::services::scheduler::{self, JobOutcome};
use crate::session::runtime::SessionRuntime;
use crate::{Chat, services};

use super::store::{open_store, store_changed};
use super::tasks_log;

/// 脚本任务超时（§1.3 说明行：超时 30 分钟自动终止）。
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// 脚本轮询间隔（try_wait + kill 旗标检查）。
const SCRIPT_POLL: Duration = Duration::from_millis(500);
/// 输出尾保留字符数（§1.4 hover / 620 弹窗消费）。
const TAIL_LIMIT: usize = 4000;
/// 产出行文件清单上限（单次运行改动文件数超过即截断——结果载荷与
/// UI 行都是有限尺寸，无界清单会擢烂两者）。
const OUTPUT_FILES_CAP: usize = 20;

// ---------------------------------------------------------------------------
// 在途上下文（按 runtime key 索引；main 线程独占访问，无锁）
// ---------------------------------------------------------------------------

/// 一次派发的在途上下文：把「会话事件」翻译回「run 台账」的桥。
pub(crate) struct RunCtx {
    pub def_id: String,
    pub run_id: i64,
    pub trigger: Trigger,
    /// 派发时冻结的模型（"provider/id"；None = pi 默认）。
    pub model_frozen: Option<String>,
    /// agent 派发：会话实体（删除/行尾 stop 中止走 Abort+ClearQueue；
    /// None = script）。
    pub rt: Option<gpui::Entity<SessionRuntime>>,
    /// script 派发：中止旗标（poll 循环看见即提前 kill；删除/行尾 stop
    /// 接线）。
    pub kill: Option<Arc<AtomicBool>>,
    /// 用户叫停（行尾 stop / InputPanel 停止，见 [`on_stop_requested`]）：
    /// 轮在跑时 abort 的轮终到达后不再因后台活延后，按中止结算。
    pub stop_requested: bool,
    tx: futures::channel::oneshot::Sender<JobOutcome>,
}

impl std::fmt::Debug for RunCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunCtx")
            .field("def_id", &self.def_id)
            .field("run_id", &self.run_id)
            .field("trigger", &self.trigger)
            .field("model_frozen", &self.model_frozen)
            .finish_non_exhaustive()
    }
}

/// 供 mod.rs 的 TasksState.pending 复用的 map 类型。
pub(crate) type PendingMap = HashMap<String, RunCtx>;

/// 按 def id 找在途上下文的 runtime key（S4 删除中止用）。
#[allow(dead_code)] // 046-S4 删除接线
pub(crate) fn pending_key_for(chat: &Chat, def_id: &str) -> Option<String> {
    chat.tasks
        .pending
        .iter()
        .find(|(_, c)| c.def_id == def_id)
        .map(|(k, _)| k.clone())
}

// ---------------------------------------------------------------------------
// 派发入口
// ---------------------------------------------------------------------------

/// 派发一次运行：start_run 落台账（running）→ 按类型起执行体 → oneshot。
/// 起执行体失败（目录/脚本不存在等）直接 Err——scheduler/run_now 的统一
/// 失败路径会结算该 run（running 行在，settle_job 收口；周期已由 claim
/// 认领即消费前推，此处不再管调度）。
pub(crate) fn dispatch(
    chat: &mut Chat,
    def_id: &str,
    trigger: Trigger,
    cx: &mut gpui::Context<Chat>,
) -> Result<scheduler::JobRx, String> {
    let store = open_store()?;
    let def = store
        .get_def(def_id)?
        .ok_or_else(|| format!("任务不存在: {def_id}"))?;
    let spec = TaskSpec::from_json(&def.spec_json)?;
    let run_id = store.start_run(def_id, trigger, scheduler::now_ms(), None)?;
    store_changed();
    let (tx, rx) = futures::channel::oneshot::channel();
    let spawned = match &spec.kind {
        TaskKind::Agent => spawn_agent_turn(chat, def_id, run_id, trigger, &spec, tx, cx),
        TaskKind::Script => spawn_script_run(&spec, tx),
    };
    match spawned {
        Ok(()) => {
            tasks_log(&format!(
                "派发: task={def_id} trigger={} title={}",
                trigger.as_str(),
                def.title
            ));
            Ok(rx)
        }
        Err(e) => {
            // run 行已落（running）——执行体没起来，先标记派发失败再交回
            // 统一失败路径（settle_job 找不到 running 行 → 只重排周期）
            let _ = store.settle_run(
                run_id,
                pf_context::domain::tasks::Outcome::Failed,
                scheduler::now_ms(),
                Some(&error_json(&format!("派发失败: {}", e.replace('"', "'")))),
            );
            store_changed();
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------
// agent 任务：新建会话 + 投递 prompt
// ---------------------------------------------------------------------------

fn spawn_agent_turn(
    chat: &mut Chat,
    def_id: &str,
    run_id: i64,
    trigger: Trigger,
    spec: &TaskSpec,
    tx: futures::channel::oneshot::Sender<JobOutcome>,
    cx: &mut gpui::Context<Chat>,
) -> Result<(), String> {
    let a = spec
        .agent
        .as_ref()
        .ok_or_else(|| "agent 任务缺少 agent 字段".to_string())?;
    let cwd = PathBuf::from(&a.project);
    if !cwd.is_dir() {
        return Err(format!("项目目录不存在: {}", a.project));
    }

    // 模型冻结：派发时刻解析（任务覆盖 > 新会话默认 > pi 默认）——ZCode
    // fixRunModelSelection「回看不重读默认」
    let frozen_pair = a
        .model
        .clone()
        .or_else(|| services::workspace::default_model_pref());

    // 后台铸 draft（不 switch_to 不抢前台）。task_owned 防两处误伤：
    // 新会话复用逻辑捡走任务 draft；FileBound 清掉用户同 cwd 草稿
    let key = format!("draft-{}", chat.pool.draft_seq);
    chat.pool.draft_seq += 1;
    // 扩展清单先于 runtime 定稿（含台账 draft 键对齐，见 dispatch_ext_sources）
    let ext_sources = dispatch_ext_sources(a.extensions.as_deref(), &key);
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new(key.clone(), cwd.clone(), None);
        r.task_owned = true;
        // 会话 type（2026-11-22 拍板）：spawn env → session_type.ts 扩展落
        // pf/session-type entry 进会话文件——任务会话不进用户会话口径的
        // 事实源。置位点唯一（SessionRuntime.session_type 注释）。
        r.session_type = Some("task");
        if let Some((p, m)) = &frozen_pair {
            r.pending_model = Some((p.clone(), m.clone()));
        }
        // thinking：auto = 继承 pi 默认（不落 override）；其余档 spawn 带
        // --thinking（§1.3 与 PillMenu::Thinking 同清单）
        if a.thinking != "auto" {
            r.thinking_override = Some(a.thinking.clone());
        }
        // tools 档位：spawn 期 CLI flags 生效（034 档位键）。full+（custom）
        // 档的扩展集 = 任务 spec 的 extensions（每任务配方，2026-11-23；
        // 此前「沿用会话级配方」= fresh runtime 回落全局启用集，任务页勾的
        // 清单从来到不了这里——beads pi-flash-jt44）。
        // 2026-12-01 用户令：任务工具档固定 full+ 单档（其余档 agent 运行
        // 卡死，表单已无换档入口）——存量台账旧档位在 spawn 侧钳到 custom 兜底
        r.tools_preset = "custom".to_string();
        // 会话级 MCP 显式集（2026-12-01 二段式 + 快照）：Some = spawn 时名单外
        // server 工具被 --exclude-tools 排除 + 写完整开关表快照传 --mcp-config；
        // None 不干预（跟随全局默认）（spawn.rs 通用段）
        r.session_mcp_servers = a.mcp.clone();
        r.ext_sources = ext_sources;
        r.status = "任务运行中".into();
        r
    });
    chat.pool.runtimes.insert(key.clone(), rt.clone());
    chat.subscribe_runtime(&rt, cx);
    pi_link::projects::register_project(&cwd);

    // 模型冻结写台账 + 在途上下文（TurnSettled 钩子消费）
    let model_str = frozen_pair.as_ref().map(|(p, m)| format!("{p}/{m}"));
    let _ = open_store()?.bind_run(run_id, None, model_str.as_deref());
    chat.tasks.pending.insert(
        key,
        RunCtx {
            def_id: def_id.to_string(),
            run_id,
            trigger,
            model_frozen: model_str,
            rt: Some(rt.clone()),
            kill: None,
            stop_requested: false,
            tx,
        },
    );

    // 投递 prompt（懒 spawn：首个 send 起进程；file 随首个 prompt 落盘后
    // FileBound 事件回填 session_path）
    rt.update(cx, |r, cx| {
        r.input = a.prompt.clone();
        r.send_input(cx);
    });
    Ok(())
}

/// 派发入口：按任务 spec 定稿本次运行的扩展清单（full+ 档 `-e` 源）。
fn dispatch_ext_sources(extensions: Option<&[String]>, key: &str) -> Vec<String> {
    dispatch_ext_sources_in(
        extensions,
        key,
        pi_link::session_ext::store_path().as_deref(),
        pi_link::skills::enabled_package_sources,
    )
}

/// 派发时刻定稿任务的扩展清单，返回值落 `SessionRuntime::ext_sources`：
///
/// - `Some(list)` = 任务专属配方：原样用，并写入台账 draft 键——会话绑
///   文件后 `on_file_bound` 把条目迁到会话文件键，任务会话日后再打开仍按
///   当时配方挂载（否则回落全局集，与 jt44 同类的「配置不跟身」）；
/// - `None` = 沿用全局启用集（`inherit`），与新会话创建同一条回落。
///
/// 两种情况都**清掉 draft 键上的残留**：fresh runtime 的 key 是 `draft-N`，
/// 序号跨实例复用，台账里可能留着上一实例同名草稿的自选清单——
/// `SessionRuntime::new` 会把它当本任务的初始清单读进来（任务扩展集
/// 串味）。键是本实例刚铸的，名下不可能有本实例写的合法挂载条目，整条
/// 覆写/删除即可。空表落台账 = 无条目（台账表达的固有限制）：运行期以
/// 返回值为准（一个扩展都不挂）。
///
/// 纯内核（`store` / `inherit` 显式注入，便于断言）。
fn dispatch_ext_sources_in(
    extensions: Option<&[String]>,
    key: &str,
    store: Option<&Path>,
    inherit: impl FnOnce() -> Vec<String>,
) -> Vec<String> {
    match extensions {
        Some(list) => {
            if let Some(store) = store {
                let _ = pi_link::session_ext::write_for(store, key, list);
            }
            list.to_vec()
        }
        None => {
            if let Some(store) = store {
                let _ = pi_link::session_ext::remove_for(store, key);
            }
            inherit()
        }
    }
}

// ---------------------------------------------------------------------------
// 脚本任务：子进程 + 30min 超时强杀
// ---------------------------------------------------------------------------

fn spawn_script_run(
    spec: &TaskSpec,
    tx: futures::channel::oneshot::Sender<JobOutcome>,
) -> Result<(), String> {
    let sc = spec
        .script
        .as_ref()
        .ok_or_else(|| "script 任务缺少 script 字段".to_string())?;
    let path = PathBuf::from(&sc.path);
    if !path.is_file() {
        return Err(format!("脚本文件不存在: {}", sc.path));
    }
    // 配方解析（扩展名支持集/探测链与文件树【执行】同源）；ws_cwd 传 None
    // ——脚本任务的 py 解释器探测不走「当前项目 venv」（运行目录=脚本目录）
    let (program, args) = services::script_exec::spawn_plan(&path, None).ok_or_else(|| {
        format!(
            "不支持的脚本类型: {}",
            path.extension().unwrap_or_default().to_string_lossy()
        )
    })?;
    let cwd = path
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "脚本路径无父目录".to_string())?;
    let kill = Arc::new(AtomicBool::new(false));

    std::thread::spawn(move || {
        let outcome = run_script_block(&program, &args, &cwd, &kill, SCRIPT_TIMEOUT);
        let _ = tx.send(outcome);
    });
    Ok(())
}

/// 阻塞跑脚本（独立线程）：输出双管道并发抽干（防 pipe 满死锁）+
/// 轮询 try_wait，超时/中止即 kill。exit code + 输出尾写 result_json。
fn run_script_block(
    program: &Path,
    args: &[String],
    cwd: &Path,
    kill: &AtomicBool,
    timeout: Duration,
) -> JobOutcome {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdin(std::process::Stdio::null());
    // GUI 宿主裸 spawn 控制台程序会闪黑窗（services/git.rs 同款治理）
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return JobOutcome::failed("failed", Some(error_json(&format!("起进程失败: {e}"))));
        }
    };

    // 双 reader：从 spawn 起抽干管道，kill/退出后管道闭合自然 EOF
    let mut pipes: Vec<Box<dyn std::io::Read + Send>> = Vec::new();
    if let Some(p) = child.stdout.take() {
        pipes.push(Box::new(p));
    }
    if let Some(p) = child.stderr.take() {
        pipes.push(Box::new(p));
    }
    let readers: Vec<_> = pipes
        .into_iter()
        .map(|mut pipe| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = std::io::Read::read_to_end(&mut pipe, &mut buf);
                buf
            })
        })
        .collect();

    let started = Instant::now();
    let mut timed_out = false;
    let mut exit_status: Option<ExitStatus> = None;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_status = Some(status);
                break;
            }
            Ok(None) => {}
            Err(e) => {
                return JobOutcome::failed("failed", Some(error_json(&format!("wait 失败: {e}"))));
            }
        }
        if started.elapsed() >= timeout || kill.load(Ordering::Relaxed) {
            let aborted = kill.load(Ordering::Relaxed);
            let _ = child.kill();
            let _ = child.wait();
            if aborted {
                return JobOutcome::failed("failed", Some(error_json("运行被中止")));
            }
            timed_out = true;
            break;
        }
        std::thread::sleep(SCRIPT_POLL);
    }

    let mut out = Vec::new();
    for h in readers {
        if let Ok(part) = h.join() {
            out.extend_from_slice(&part);
        }
    }
    let tail: String = String::from_utf8_lossy(&out)
        .chars()
        .rev()
        .take(TAIL_LIMIT)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    // 046 产出行：脚本侧检测已删（2026-12-12 三次拍板——静态摘取多语言
    // 养不起/常量表只兜一跳，待更优方案再落）；agent 侧走会话 JSONL 摘取。
    let result = serde_json::json!({
        "exit": exit_status.and_then(|s| s.code()),
        "timeout": timed_out,
        "tail": tail.trim_end(),
    });
    if timed_out {
        JobOutcome::failed("timeout", Some(result.to_string()))
    } else if exit_status.and_then(|s| s.code()) == Some(0) {
        JobOutcome::ok(Some(result.to_string()))
    } else {
        JobOutcome::failed("failed", Some(result.to_string()))
    }
}

fn error_json(msg: &str) -> String {
    serde_json::json!({ "error": msg }).to_string()
}

// ---------------------------------------------------------------------------
// 产出行后处理（046：执行记录摘出改动文件，UI 日志行下增产出行）
// ---------------------------------------------------------------------------

/// agent 运行产出的文件清单：会话 JSONL 内成功的写文件工具调用（pi-link
/// 叶链摘取），相对路径已按会话 cwd 解析，分隔符归一 + 去重保序 + 截断。
fn agent_run_files(session: &Path) -> Vec<String> {
    let w = pi_link::sessions::session_written_files(session);
    let mut out = Vec::new();
    for raw in w.files {
        let r = crate::services::workspace::normalize_seps(&raw);
        if !out.contains(&r) {
            out.push(r);
        }
        if out.len() >= OUTPUT_FILES_CAP {
            break;
        }
    }
    out
}

/// files 非空时并进结果 JSON（`"files": [...]`）；空清单原样返回。
/// 已有 detail（失败原因）直接打补丁，没有则新铸对象。
fn with_files(detail: Option<String>, files: Vec<String>) -> Option<String> {
    if files.is_empty() {
        return detail;
    }
    let mut v = detail
        .as_deref()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    if let Some(arr) = v["files"].as_array_mut() {
        // 已有数组（重复合并）：再补一次帽截断保险
        for f in files {
            if arr.len() >= OUTPUT_FILES_CAP {
                break;
            }
            arr.push(serde_json::Value::String(f));
        }
    } else {
        // 帽截断
        v["files"] = serde_json::Value::Array(
            files
                .into_iter()
                .take(OUTPUT_FILES_CAP)
                .map(serde_json::Value::String)
                .collect(),
        );
    }
    Some(v.to_string())
}

// ---------------------------------------------------------------------------
// 会话事件钩子（pool/runtime_link.rs / session_ops.rs 调用）
// ---------------------------------------------------------------------------

/// `SessionEvent::TurnSettled`（唯一可靠轮终）：在途 agent 上下文 →
/// session_path 回填 + outcome 经 oneshot 送回统一结算路径。
/// 非任务会话（pending 无条目）零成本直接返回。
///
/// **轮终 ≠ 运行终**（2026-12-13 用户报障，pi-flash-63mk）：后台派发的
/// 子代理 / 异步任务活着时，主 agent 派完即收轮——首个轮终到达时会话
/// 里可能一个文件都没写；后台活完成后扩展以 triggerTurn 唤醒续跑轮，
/// 产出全落在续跑轮。故会话仍有后台活（统一口径
/// [`Chat::session_has_background_work`]）、进程在世、用户未叫停时**不结
/// 算**，上下文留在 pending 等后续轮终；结果点 / 耗时 / 产出行都按真正
/// 结束算。进程已不在（不会再有轮终）或用户叫停则当场结算；等待期进程
/// 被杀的兜底见 [`sweep_lost_sessions`]。
pub(crate) fn on_turn_settled(
    chat: &mut Chat,
    rt: &gpui::Entity<SessionRuntime>,
    cx: &mut gpui::Context<Chat>,
) {
    let (key, turn_error, turn_interrupted, file, process_alive) = {
        let r = rt.read(cx);
        (
            r.key.clone(),
            r.turn_error,
            r.turn_interrupted,
            r.file.clone(),
            r.agent.session.is_some(),
        )
    };
    let (def_id, run_id, stopped) = match chat.tasks.pending.get(&key) {
        Some(held) => (held.def_id.clone(), held.run_id, held.stop_requested),
        None => return,
    };
    if !turn_end_is_run_end(
        stopped,
        process_alive,
        chat.session_has_background_work(&key, cx),
    ) {
        tasks_log(&format!(
            "轮终延后: task={def_id} run={run_id} 后台仍有活，等后续轮终结算"
        ));
        return;
    }
    let ctx = chat.tasks.pending.remove(&key).expect("上方 get 到过");
    if let Some(f) = &file {
        if let Ok(store) = open_store() {
            let _ = store.bind_run(ctx.run_id, Some(&f.to_string_lossy()), None);
        }
        // 任务会话不进用户会话口径（2026-11-22 拍板）：事实源 = 会话文件里的
        // pf/session-type custom entry（spawn env + session_type.ts 扩展落盘，
        // 见 spawn_agent_turn）；session_names 前缀方案已废弃——显示层过滤
        // 统一走 SessionInfo.kind。
    }
    let outcome = turn_outcome(turn_error, turn_interrupted, stopped);
    tasks_log(&format!(
        "turn 终态: task={def_id} run={run_id} outcome={} session={}",
        outcome.kind,
        file.as_ref()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default()
    ));
    deliver(ctx, outcome, file);
}

/// 轮终是否即运行终（纯判定，单测钉死）：后台还有活、进程在世、用户没叫
/// 停 → 只是主 agent 这一轮收了，运行没完。
fn turn_end_is_run_end(stopped: bool, process_alive: bool, has_background_work: bool) -> bool {
    stopped || !process_alive || !has_background_work
}

/// 轮结局 → 回报载荷（纯函数）：结局口径与三色点同源
/// （turn_outcome_tests.rs）——error → failed、length/aborted → failed（黄档
/// 语义在台账里归 failed 带原因；成功行的模型已有独立列，result_json 保持
/// 干净）；用户叫停恒按中止（abort 可能落在工具执行间隙，最后一条助手
/// 消息不带 aborted，不能靠 turn_interrupted 判）。
fn turn_outcome(turn_error: bool, turn_interrupted: bool, stopped: bool) -> JobOutcome {
    let reason = if stopped {
        "输出中断（用户停止）"
    } else if turn_error {
        "turn error（模型/接口层错误）"
    } else if turn_interrupted {
        "输出中断（length/aborted）"
    } else {
        return JobOutcome::ok(None);
    };
    JobOutcome::failed("failed", Some(error_json(reason)))
}

/// 结局送达统一结算路径。046 产出行后处理：摘出本次运行改动的文件（会话
/// JSONL 内成功的写文件工具调用）并进结果载荷。会话文件可能过 MB 级（read
/// 结果全量入会话），禁主线程解析——甩后台线程，结算被摘取时间顺延
///（oneshot 迟到几百 ms 无害）；无 session（未绑/未落盘）原样回报。
fn deliver(ctx: RunCtx, mut outcome: JobOutcome, file: Option<PathBuf>) {
    let RunCtx { tx, .. } = ctx;
    if let Some(f) = file {
        std::thread::spawn(move || {
            let files = agent_run_files(&f);
            outcome.detail = with_files(outcome.detail, files);
            let _ = tx.send(outcome);
        });
    } else {
        let _ = tx.send(outcome);
    }
}

/// 用户叫停落到在途任务会话（行尾 stop / InputPanel 停止 / 自动化 abort）。
/// `agent_was_running` = abort **之前**主 agent 是否在跑（abort_stream 会就地
/// 复位 agent_running，事后读不到）：
/// - 轮在跑：abort → 轮终照常到账，届时不再因后台活延后，按中止结算；
/// - 主 agent 空闲、只剩后台活：abort 无轮可掐，不会再有轮终——就地结算。
///   后台子代理 / 异步任务随会话自行收尾（本次运行不再等它们）。InputPanel
///   的停止键 / Esc 以轮在跑为前提（空闲态是「发送」），这一臂实际只有行
///   尾 stop 会走到。
pub(crate) fn on_stop_requested(
    chat: &mut Chat,
    key: &str,
    agent_was_running: bool,
    cx: &mut gpui::Context<Chat>,
) {
    if agent_was_running {
        if let Some(ctx) = chat.tasks.pending.get_mut(key) {
            ctx.stop_requested = true;
        }
        return;
    }
    let Some(ctx) = chat.tasks.pending.remove(key) else {
        return;
    };
    let file = ctx.rt.as_ref().and_then(|rt| rt.read(cx).file.clone());
    tasks_log(&format!(
        "就地结算（用户停止，主 agent 空闲）: task={} run={}",
        ctx.def_id, ctx.run_id
    ));
    deliver(ctx, turn_outcome(false, false, true), file);
}

/// 唤醒丢失兜底宽限：后台已空、主 agent 空闲之后这么久还没有任何事件，
/// 收尾轮终就不会再来了（正常链路里后台活结算 → 唤醒续跑轮是毫秒级；
/// 派发到首轮开跑的启动期也远小于此）。
const WAKEUP_LOST_GRACE: Duration = Duration::from_secs(60);

/// 在途上下文不会再有轮终的两种情形（纯判定 [`lost_kind`] 的输出）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lost {
    /// pi 进程已不在（崩溃 / 会话被关 / 空闲重启挂载）：后台活陪葬。
    ProcessGone,
    /// 进程在、后台已空、主 agent 空闲，却迟迟没有收尾轮终——后台活结算
    /// 的唤醒丢了（例：父会话恰在收轮，completion 被 steer 进已结束的轮）。
    WakeupLost,
}

/// 在途上下文是否已等不到轮终（纯判定，单测钉死；后台活查询惰性求值——
/// 只有轮不在跑、进程在世、空闲过宽限时才需要问）。`busy` = 主 agent 在跑
/// 或前台 bash 在跑（`!` 开头的任务指令走 rpc bash，没有轮终事件）。
fn lost_kind(
    busy: bool,
    process_alive: bool,
    idle_for: Duration,
    has_background_work: impl FnOnce() -> bool,
) -> Option<Lost> {
    if busy {
        return None;
    }
    if !process_alive {
        return Some(Lost::ProcessGone);
    }
    (idle_for >= WAKEUP_LOST_GRACE && !has_background_work()).then_some(Lost::WakeupLost)
}

/// 兜底清扫（调度 tick 每轮调）：在途任务上下文等不到轮终
/// （[`Lost`] 两种情形）时就地结算——留着就是永久 running（in-flight 不
/// 出、任务再不被调度）。进程已退出按失败（产出文件照摘，退出前写了什么
/// 仍可见）；唤醒丢失按末轮结局。pending 为空（常态）零成本。
pub(crate) fn sweep_lost_sessions(chat: &mut Chat, cx: &mut gpui::Context<Chat>) -> usize {
    if chat.tasks.pending.is_empty() {
        return 0;
    }
    let mut lost: Vec<(String, Lost)> = Vec::new();
    for (key, ctx) in chat.tasks.pending.iter() {
        let Some(rt) = ctx.rt.as_ref() else {
            continue; // script 派发无 runtime
        };
        let (running, alive, idle_for) = {
            let r = rt.read(cx);
            (
                r.agent_running || r.bash_running,
                r.agent.session.is_some(),
                r.last_activity.elapsed(),
            )
        };
        let kind = lost_kind(running, alive, idle_for, || {
            chat.session_has_background_work(key, cx)
        });
        if let Some(kind) = kind {
            lost.push((key.clone(), kind));
        }
    }
    for (key, kind) in &lost {
        let Some(ctx) = chat.tasks.pending.remove(key) else {
            continue;
        };
        let (file, turn_error, turn_interrupted) = match ctx.rt.as_ref() {
            Some(rt) => {
                let r = rt.read(cx);
                (r.file.clone(), r.turn_error, r.turn_interrupted)
            }
            None => (None, false, false),
        };
        let outcome = match kind {
            Lost::ProcessGone => JobOutcome::failed(
                "failed",
                Some(error_json("任务会话进程已退出（后台任务未完成）")),
            ),
            Lost::WakeupLost => turn_outcome(turn_error, turn_interrupted, ctx.stop_requested),
        };
        let why = match kind {
            Lost::ProcessGone => "任务会话进程已退出",
            Lost::WakeupLost => "后台已空但收尾轮终未到（唤醒丢失）",
        };
        tasks_log(&format!(
            "兜底结算（{why}）: task={} run={}",
            ctx.def_id, ctx.run_id
        ));
        deliver(ctx, outcome, file);
    }
    lost.len()
}

/// `Chat::on_file_bound`（draft 晋级）：任务会话绑到真实文件 → 迁移在途
/// 上下文的 key + session_path **即知即写**（2026-11-22 用户报障：运行中
/// 日志行点击开不了会话——此前只在 TurnSettled 回填，运行中 run 行
/// path 为空、行名不可点）。TurnSettled 还会再绑一次（幂等，兜住无
/// FileBound 的路径）。
pub(crate) fn on_session_bound(
    chat: &mut Chat,
    old_key: &str,
    path: &Path,
    cx: &mut gpui::Context<Chat>,
) {
    let Some(mut ctx) = chat.tasks.pending.remove(old_key) else {
        return;
    };
    let new_key = path.to_string_lossy().to_string();
    ctx.rt = chat.pool.runtimes.get(&new_key).cloned();
    if let Ok(store) = open_store() {
        let _ = store.bind_run(ctx.run_id, Some(&new_key), None);
        store_changed();
    }
    chat.tasks.pending.insert(new_key, ctx);
    // 台账缓存即刻对齐：bind_run → store_changed 信号 → 泵即刷（单通道），
    // 日志行名当场可点
    cx.notify();
}

// ---------------------------------------------------------------------------
// 单测（脚本 runner 矩阵；agent 链走 S5 pif-ui 验收）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn write_script(dir: &Path, name: &str, content: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn bat_exit_zero_is_ok_with_tail() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_script(dir.path(), "ok.bat", "@echo off\r\necho pf-task-ok\r\n");
        let (program, args) = services::script_exec::spawn_plan(&p, None).unwrap();
        let outcome = run_script_block(
            &program,
            &args,
            dir.path(),
            &AtomicBool::new(false),
            SCRIPT_TIMEOUT,
        );
        assert!(outcome.success, "{outcome:?}");
        let detail = outcome.detail.unwrap();
        assert!(detail.contains("\"exit\":0"), "{detail}");
        assert!(detail.contains("pf-task-ok"), "{detail}");
        assert!(detail.contains("\"timeout\":false"), "{detail}");
    }

    #[test]
    fn bat_nonzero_exit_is_failed_with_code() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_script(dir.path(), "bad.bat", "@echo off\r\nexit /b 3\r\n");
        let (program, args) = services::script_exec::spawn_plan(&p, None).unwrap();
        let outcome = run_script_block(
            &program,
            &args,
            dir.path(),
            &AtomicBool::new(false),
            SCRIPT_TIMEOUT,
        );
        assert_eq!(outcome.kind, "failed");
        assert!(outcome.detail.unwrap().contains("\"exit\":3"));
    }

    #[test]
    fn script_timeout_kills_and_reports() {
        let dir = tempfile::tempdir().unwrap();
        // ping -n 挂住 ~10s；700ms 超时即强杀。ping 用绝对路径（SystemRoot
        // 进程级总有）：测试环境 PATH 可能缺 System32，AutoRun/外部命令全灭
        let p = write_script(
            dir.path(),
            "slow.bat",
            "@echo off\r\n%SystemRoot%\\System32\\ping.exe -n 10 127.0.0.1 >nul\r\n",
        );
        let (program, args) = services::script_exec::spawn_plan(&p, None).unwrap();
        let outcome = run_script_block(
            &program,
            &args,
            dir.path(),
            &AtomicBool::new(false),
            Duration::from_millis(700),
        );
        assert_eq!(outcome.kind, "timeout");
        assert!(outcome.detail.unwrap().contains("\"timeout\":true"));
    }

    #[test]
    fn kill_flag_aborts_before_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_script(
            dir.path(),
            "slow2.bat",
            "@echo off\r\n%SystemRoot%\\System32\\ping.exe -n 10 127.0.0.1 >nul\r\n",
        );
        let (program, args) = services::script_exec::spawn_plan(&p, None).unwrap();
        let kill = AtomicBool::new(true);
        let outcome = run_script_block(&program, &args, dir.path(), &kill, SCRIPT_TIMEOUT);
        assert_eq!(outcome.kind, "failed");
        assert!(outcome.detail.unwrap().contains("中止"));
    }

    #[test]
    fn unsupported_ext_has_no_plan() {
        assert!(services::script_exec::spawn_plan(Path::new("readme.txt"), None).is_none());
        assert!(services::script_exec::spawn_plan(Path::new("noext"), None).is_none());
    }

    /// 046 产出行：files 并进结果 JSON —— 已有对象（失败原因）
    /// 打补丁；空清单原样；重复调用不超帽。
    #[test]
    fn with_files_merges_into_result_payload() {
        // 空清单：原样透传（成功行保持干净 = 不增产出行）
        assert_eq!(with_files(None, Vec::new()), None);
        assert_eq!(
            with_files(Some(error_json("boom")), Vec::new()),
            Some(error_json("boom"))
        );
        // 失败原因 + 文件共存（失败行也能看产出了什么）
        let merged = with_files(Some(error_json("boom")), vec!["a.rs".into()]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(v["error"], "boom");
        assert_eq!(v["files"][0], "a.rs");
        // 无 detail：新铸对象
        let solo = with_files(None, vec!["b.py".into()]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&solo).unwrap();
        assert_eq!(v["files"], serde_json::json!(["b.py"]));
        // 超帽清单：不再追加
        let full: Vec<String> = (0..OUTPUT_FILES_CAP)
            .map(|i| format!("f{i}").to_string())
            .collect();
        let capped = with_files(Some("{}".into()), full).unwrap();
        let v: serde_json::Value = serde_json::from_str(&capped).unwrap();
        assert_eq!(v["files"].as_array().unwrap().len(), OUTPUT_FILES_CAP);
    }

    /// 轮终 ≠ 运行终（pi-flash-63mk）：后台还有活且进程在世、用户没叫停
    /// → 首个轮终不结算；叫停 / 进程已不在 / 后台已空 → 即运行终。
    #[test]
    fn turn_end_is_run_end_only_when_nothing_left() {
        // 后台子代理还在跑：轮终只是主 agent 收了一轮（2026-12-13 真机：
        // 派完 3 个后台子代理 11s 后首轮结束，归档文件 10 分钟后才写）
        assert!(!turn_end_is_run_end(false, true, true));
        // 后台已空 = 真正收工
        assert!(turn_end_is_run_end(false, true, false));
        // 进程已不在：不会再有轮终，等下去就是永久 running → 当场结算
        assert!(turn_end_is_run_end(false, false, true));
        // 用户叫停：不等后台活
        assert!(turn_end_is_run_end(true, true, true));
    }

    /// 轮结局载荷：与三色点同源 + 用户叫停恒按中止
    #[test]
    fn turn_outcome_maps_flags_and_stop() {
        assert!(turn_outcome(false, false, false).success);
        let err = turn_outcome(true, false, false);
        assert!(!err.success);
        assert!(err.detail.unwrap().contains("turn error"));
        assert!(
            turn_outcome(false, true, false)
                .detail
                .unwrap()
                .contains("length/aborted")
        );
        // 叫停优先：abort 落在工具执行间隙时 turn_interrupted 不置位
        let stop = turn_outcome(false, false, true);
        assert!(!stop.success);
        assert!(stop.detail.unwrap().contains("用户停止"));
    }

    /// 兜底清扫判定：轮在跑 / 后台还有活 → 不动；进程已退 → ProcessGone；
    /// 后台已空且空闲过宽限 → WakeupLost
    #[test]
    fn lost_kind_only_when_no_turn_will_come() {
        let fresh = Duration::from_secs(5);
        let stale = WAKEUP_LOST_GRACE;
        // 轮在跑（含前台 bash）：等轮终
        assert_eq!(lost_kind(true, true, stale, || false), None);
        // 进程已退出（哪怕账上还有后台活）
        assert_eq!(
            lost_kind(false, false, fresh, || true),
            Some(Lost::ProcessGone)
        );
        // 等待期常态：后台有子代理在跑，再久也不动
        assert_eq!(lost_kind(false, true, stale, || true), None);
        // 后台刚空、还在宽限内：给唤醒续跑轮留时间
        assert_eq!(lost_kind(false, true, fresh, || false), None);
        // 后台已空且过了宽限仍无轮终：唤醒丢失
        assert_eq!(
            lost_kind(false, true, stale, || false),
            Some(Lost::WakeupLost)
        );
    }

    /// 046 产出行：agent 会话文件摘取（pi-link 摘取 + cwd 解析 + 归一去重）
    #[test]
    fn agent_run_files_resolves_and_dedupes() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().join("proj");
        std::fs::create_dir_all(&cwd).unwrap();
        let line = |v: serde_json::Value| format!("{}\n", serde_json::to_string(&v).unwrap());
        let mut s = String::new();
        s.push_str(&line(serde_json::json!({
            "type": "session", "id": "s0", "cwd": cwd.to_string_lossy(), "version": 1
        })));
        let call = |id: &str, parent: &str, name: &str, path: &str| {
            serde_json::json!({
                "type": "message", "id": format!("m{id}"), "parentId": parent,
                "timestamp": "t", "message": {"role": "assistant", "content": [
                    {"type": "toolCall", "id": id, "name": name,
                     "arguments": {"path": path, "content": "x"}}]}
            })
        };
        let ok = |id: &str| {
            serde_json::json!({
                "type": "message", "id": format!("r{id}"), "parentId": format!("m{id}"),
                "timestamp": "t", "message": {"role": "toolResult", "toolCallId": id,
                    "toolName": "write", "isError": false, "content": "ok"}
            })
        };
        let err = |id: &str| {
            serde_json::json!({
                "type": "message", "id": format!("r{id}"), "parentId": format!("m{id}"),
                "timestamp": "t", "message": {"role": "toolResult", "toolCallId": id,
                    "toolName": "edit", "isError": true, "content": "boom"}
            })
        };
        // 线性叶链：成功 write（相对）→ 报错 edit → 绝对路径 → 同文件
        // 重复（归一后应去重）
        s.push_str(&line(call("c1", "", "write", "a.txt")));
        s.push_str(&line(ok("c1")));
        s.push_str(&line(call("c2", "rc1", "edit", "b.txt")));
        s.push_str(&line(err("c2")));
        let abs = cwd.join("b.txt");
        s.push_str(&line(call("c3", "rc2", "write", &abs.to_string_lossy())));
        s.push_str(&line(ok("c3")));
        s.push_str(&line(call("c4", "rc3", "write", "a.txt")));
        s.push_str(&line(ok("c4")));
        let session = dir.path().join("task-session.jsonl");
        std::fs::write(&session, s).unwrap();

        let files = agent_run_files(&session);
        let names: Vec<&str> = files
            .iter()
            .map(|f| f.rsplit(['\\', '/']).next().unwrap())
            .collect();
        assert_eq!(
            names,
            vec!["a.txt", "b.txt"],
            "报错/重复不进清单: {files:?}"
        );
        assert!(
            files[0].starts_with(&cwd.to_string_lossy().to_string()),
            "{files:?}"
        );
    }

    /// 派发扩展清单：任务专属配方原样返回 + 落台账 draft 键；None = 沿用
    /// 全局启用集。两种情况都清掉 draft 键残留——上一实例同名草稿的自选
    /// 清单不得串进本任务（pi-flash-jt44）
    #[test]
    fn dispatch_ext_sources_pins_task_list_and_clears_stale_draft() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("session-ext.json");
        let key = "draft-3";
        let inherit = || vec!["npm:global".to_string()];

        // 上一实例留下的同名草稿自选清单（残留）
        pi_link::session_ext::write_for(&store, key, &["npm:stale".to_string()]).unwrap();
        assert_eq!(
            dispatch_ext_sources_in(None, key, Some(&store), inherit),
            vec!["npm:global".to_string()],
            "None = 全局启用集，不读残留"
        );
        assert!(
            pi_link::session_ext::read_for(&store, key).is_empty(),
            "残留已清"
        );

        // 任务专属配方：原样 + 落台账（bind 时随身份迁到会话文件键）
        let list = vec!["npm:pi-web-access".to_string()];
        assert_eq!(
            dispatch_ext_sources_in(Some(&list), key, Some(&store), inherit),
            list
        );
        assert_eq!(pi_link::session_ext::read_for(&store, key), list);

        // 残留再落一次：任务配方整条覆写，不与残留合并
        pi_link::session_ext::write_for(&store, key, &["npm:stale".to_string()]).unwrap();
        dispatch_ext_sources_in(Some(&list), key, Some(&store), inherit);
        assert_eq!(pi_link::session_ext::read_for(&store, key), list);

        // 空表 = 一个扩展都不挂（返回值为准；台账无条目是台账的固有表达）
        assert!(dispatch_ext_sources_in(Some(&[]), key, Some(&store), inherit).is_empty());
        assert!(pi_link::session_ext::read_for(&store, key).is_empty());

        // 无台账（数据目录不可用）：清单仍以任务 spec / 全局集为准
        assert_eq!(
            dispatch_ext_sources_in(Some(&list), key, None, inherit),
            list
        );
        assert_eq!(
            dispatch_ext_sources_in(None, key, None, inherit),
            vec!["npm:global".to_string()]
        );
    }
}
