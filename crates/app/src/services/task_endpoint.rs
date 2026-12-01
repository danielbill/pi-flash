//! 046 计划任务工具回调端点（对话内建任务，127.0.0.1 + token）。
//!
//! pi 扩展（`tasks/schedule_tool.ts`）注册的 `task_schedule` 工具经 HTTP
//! 回调到这里落 TaskStore——工具面（模型可见）与数据面（TaskStore）之间
//! 的唯一桥梁，替代「文件方案」的 watcher/旁车/共写三件套：校验当轮闭环
//! （错误随 HTTP 响应回给模型自纠）、无 env 无端点（递归硬门）。仅周期
//! 档——once 档已随 2026-11-30 用户决策整体移除（工具面/UI/域层同删）。
//!
//! 线程模型：独立 accept 线程串行处理（低频，连接级 5s 超时防挂死）；
//! 无 gpui 耦合（store 纯函数面）；写成功即经 store 层 store_changed 信号
//! 唤醒调度泵——面板与 UI 写后同款即时刷新（唯一「写 → UI」通道，
//! 2026-12-01 由「等泵 20s 兑底」改造）。rusqlite 连接自带 Mutex，
//! 与 UI CRUD / 调度泵并发安全。
//!
//! 门控：dev-flag `auto_tasks`（与 `tasks::register` 同源，startup/pumps
//! 同一 if 内拉起）；token 每进程随机（automation::make_token 同构造——
//! 本地回环防误连用，非安全边界）；spawn 经 env `PF_TASK_ENDPOINT` /
//! `PF_TASK_TOKEN` 注入 pi，task 会话不注入（spawn.rs 递归门）。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU16, Ordering};

use serde_json::{Value, json};

use pf_context::domain::tasks::{
    AgentSpec, ScheduleUnit, ScriptSpec, TaskKind, TaskSchedule, TaskSpec, TaskStore,
};

use crate::services::format::now_ms;
use crate::services::script_exec;
use crate::tasks::store;

/// body 上限（列表/创建请求都很小；防误连灌大包）。
const MAX_BODY: usize = 64 * 1024;

static TOKEN: OnceLock<String> = OnceLock::new();
static PORT: AtomicU16 = AtomicU16::new(0);

/// token：时间 + pid + 栈地址熵的两次 DefaultHasher（automation::make_token
/// 同构造——本地回环防误连，非安全边界）。
fn make_token() -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::time::SystemTime::now().hash(&mut h);
    std::process::id().hash(&mut h);
    let a = h.finish();
    let mut h2 = std::collections::hash_map::DefaultHasher::new();
    a.hash(&mut h2);
    (&a as *const u64 as usize).hash(&mut h2);
    format!("{a:016x}{:016x}", h2.finish())
}

/// 启动监听（startup/pumps 在 auto_tasks 门内调用；绑定失败仅留痕不 panic
/// ——端点缺席 = 工具回调失败，主功能不受影响）。
pub(crate) fn start() {
    if TOKEN.get().is_some() {
        return;
    }
    let token = TOKEN.get_or_init(make_token).clone();
    let listener = match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(l) => l,
        Err(e) => {
            pf_context::log("tasks", &format!("task-endpoint 绑定失败: {e}"));
            return;
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    PORT.store(port, Ordering::Relaxed);
    pf_context::log("tasks", &format!("task-endpoint: 127.0.0.1:{port}"));
    std::thread::Builder::new()
        .name("task-endpoint".into())
        .spawn(move || {
            for conn in listener.incoming() {
                match conn {
                    Ok(s) => handle_conn(s, &token),
                    Err(_) => break,
                }
            }
        })
        .ok();
}

/// spawn env 注入值（未启动 = None → spawn.rs 不注入 → 扩展不注册工具）。
pub(crate) fn spawn_env() -> Option<(String, String)> {
    let port = PORT.load(Ordering::Relaxed);
    if port == 0 {
        return None;
    }
    let token = TOKEN.get()?;
    Some((
        format!("http://127.0.0.1:{port}/task-schedule"),
        token.clone(),
    ))
}

// ---------------------------------------------------------------------------
// 请求处理（纯函数面，测试直跑临时库）
// ---------------------------------------------------------------------------

/// add：参数 → TaskSpec → create_task。kind=agent（缺省）：字段缺省
/// tools=full（UI 表单同默认）、thinking=auto、model=继承新会话默认；
/// kind=script：script_path 必需（绝对路径，运行目录=脚本所在目录，
/// 扩展名白名单前置校验）。仅周期档（once 档已删：对话内一次性用
/// 「跑完即弃」的周期不可靠，低价值高危，UI 侧同删）。
pub(crate) fn add_via(store: &TaskStore<'_>, v: &Value, now: i64) -> Result<Value, String> {
    // 未知/已废弃字段一律拒绝，绝不静默忽略（2026-11-30 真机错误链复盘：
    // 模型持旧参数形状复放，传已删的 at 被吞——调用在协议层「成功」，失败
    // 被推迟到语义层，错误链 4 连才断；硬报错第一轮就闭环）
    const ALLOWED: &[&str] = &[
        "action",
        "title",
        "kind",
        "script_path",
        "prompt",
        "unit",
        "interval",
        "hour",
        "minute",
        "weekdays",
        "month_day",
        "project",
        "tools",
        "thinking",
    ];
    if let Some(obj) = v.as_object() {
        let unknown: Vec<&String> = obj
            .keys()
            .filter(|k| !ALLOWED.contains(&k.as_str()))
            .collect();
        if !unknown.is_empty() {
            return Err(format!(
                "未知/已废弃字段: {}（合法字段: {}）",
                unknown
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                ALLOWED.join("/")
            ));
        }
    }
    let title = str_field(v, "title")?;
    if title.trim().is_empty() {
        return Err("title 不能为空".into());
    }
    let kind = match opt_str(v, "kind").as_deref() {
        None | Some("agent") => TaskKind::Agent,
        Some("script") => TaskKind::Script,
        Some(other) => return Err(format!("kind 非法: {other}（agent/script）")),
    };
    // agent 专属字段（script 分支不适用——脚本没有会话，无 prompt/project/tools）
    // kind 互斥字段：对方分支的字段出现即拒（同静默吞盲区——script 带
    // prompt/tools、agent 带 script_path 都曾是「传了但没人读」）
    let other_kind_keys: &[&str] = if kind == TaskKind::Agent {
        &["script_path"]
    } else {
        &["prompt", "project", "tools", "thinking"]
    };
    let clash: Vec<&String> = v
        .as_object()
        .map(|o| {
            o.keys()
                .filter(|k| other_kind_keys.contains(&k.as_str()))
                .collect()
        })
        .unwrap_or_default();
    if !clash.is_empty() {
        return Err(format!(
            "kind={} 任务不应携带字段: {}（该字段只属于另一类型）",
            if kind == TaskKind::Agent {
                "agent"
            } else {
                "script"
            },
            clash
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let (prompt, project, tools, thinking) = if kind == TaskKind::Agent {
        let prompt = str_field(v, "prompt")?;
        if prompt.trim().is_empty() {
            return Err("prompt 不能为空".into());
        }
        let project = str_field(v, "project")?;
        if project.trim().is_empty() {
            return Err("project 不能为空".into());
        }
        // 2026-12-01 二段式收窄：工具面只发 full+ 档（外部键 full+ → spec
        // 内部键 custom）。full 档的 --tools 注册级 allowlist 只点名内置件、
        // 扩展工具（如 web_search）连注册都进不去，agent 建任务承诺的工具
        // 能力必落空（真机复盘）；面板 UI 五档不动（人自己选）。ext/MCP
        // 清单不在 add 收——add 结果 select 回显候选，update 二次选择。
        let tools = match opt_str(v, "tools") {
            None => "custom".into(),
            Some(t) if t == "full+" || t == "custom" => "custom".into(),
            Some(t) => {
                return Err(format!(
                    "tools 档位非法: {t}（任务工具面只发 full+；ext/MCP 用 update 二次选择）"
                ));
            }
        };
        let thinking = opt_str(v, "thinking").unwrap_or_else(|| "auto".into());
        (prompt, project, tools, thinking)
    } else {
        (String::new(), String::new(), String::new(), String::new())
    };

    let unit = match opt_str(v, "unit").as_deref() {
        None => return Err("缺少字段 unit（minute/hourly/daily/weekly/monthly）".into()),
        Some("minute") => ScheduleUnit::Minute,
        Some("hourly") => ScheduleUnit::Hourly,
        Some("daily") => ScheduleUnit::Daily,
        Some("weekly") => ScheduleUnit::Weekly,
        Some("monthly") => ScheduleUnit::Monthly,
        Some(other) => {
            return Err(format!(
                "unit 非法: {other}（minute/hourly/daily/weekly/monthly）"
            ));
        }
    };
    let schedule = TaskSchedule {
        unit,
        interval: match unit {
            ScheduleUnit::Minute => opt_i64(v, "interval").unwrap_or(1).max(1) as u32,
            _ => 1,
        },
        hour: opt_i64(v, "hour").map(|h| h as u8).unwrap_or(9),
        minute: opt_i64(v, "minute").map(|m| m as u8).unwrap_or(0),
        weekdays: v
            .get("weekdays")
            .and_then(|w| w.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_i64())
                    .filter(|w| (1..=7).contains(w))
                    .map(|w| w as u8)
                    .collect::<Vec<u8>>()
            })
            .unwrap_or_default(),
        month_day: opt_i64(v, "month_day").unwrap_or(1).clamp(1, 31) as u8,
    };
    let spec = match kind {
        TaskKind::Agent => TaskSpec {
            kind,
            schedule,
            agent: Some(AgentSpec {
                prompt,
                project,
                tools,
                model: None,
                thinking,
                extensions: None,
                mcp: None,
            }),
            script: None,
        },
        TaskKind::Script => {
            let path = str_field(v, "script_path")?;
            if script_exec::exec_kind(std::path::Path::new(&path)).is_none() {
                return Err(format!(
                    "script_path 扩展名不受支持: {path}（支持 exe/com/bat/cmd/ps1/js/py/sh）"
                ));
            }
            TaskSpec {
                kind,
                schedule,
                agent: None,
                script: Some(ScriptSpec { path }),
            }
        }
    };
    // 上限 20 / 领域校验都在存储层（非法值拒写），这里透传错误原文
    let id = store::create_via(store, &title, &spec, now)?;
    let next = store
        .list_defs()?
        .iter()
        .find(|d| d.id == id)
        .and_then(|d| d.next_run_at);
    // 二段式回显（2026-12-01）：add 只定 full+ 档，ext/MCP 候选随结果返回，
    // 模型按需 update 二次选择。**全清单**（用户令）：候选 = 全部已装包 /
    // 全部已配置 server，`enabled` 标全局开关态（任务配方只能收窄、不能强开）。
    // script 任务无会话无工具面，不带 select。
    let select = if kind == TaskKind::Agent {
        let cwd = std::path::Path::new(&spec.agent.as_ref().unwrap().project);
        let (entries, _) = pi_link::mcp::load(Some(cwd));
        let mcp_names: Vec<Value> = entries
            .iter()
            .map(|e| {
                let mut o = json!({ "name": e.name, "enabled": e.enabled });
                if let Some(d) = e.description.as_deref().filter(|d| !d.trim().is_empty()) {
                    o["desc"] = json!(d);
                }
                o
            })
            .collect();
        let mut exts: Vec<Value> = Vec::new();
        for e in pi_link::config::read_packages(&pi_link::config::settings_path())
            .unwrap_or_default()
            .iter()
        {
            let s = pi_link::skills::entry_source_str(e);
            if s.is_empty() || exts.iter().any(|x| x["source"] == s) {
                continue;
            }
            let mut o = json!({ "source": s, "enabled": !pi_link::skills::entry_disabled(e) });
            if let Some(d) = npm_desc(s, cwd) {
                o["desc"] = json!(d);
            }
            exts.push(o);
        }
        Some(json!({
            "extensions": exts,
            "mcp": mcp_names,
        }))
    } else {
        None
    };
    Ok(json!({
        "ok": true,
        "id": id,
        "kind": if kind == TaskKind::Agent { "agent" } else { "script" },
        "next_run_at": next,
        "select": select,
    }))
}

/// update：部分补丁合并（传了才覆盖，未传保持原值）。kind 不允许改
/// （agent⇄script 字段组互斥，切换请删除重建——工具描述明示）；schedule
/// 改动经 save_edit 自动重锚重排。校验当轮闭环（同 add）。
pub(crate) fn update_via(store: &TaskStore<'_>, v: &Value, now: i64) -> Result<Value, String> {
    const ALLOWED: &[&str] = &[
        "action",
        "id",
        "title",
        "enabled",
        "prompt",
        "project",
        "tools",
        "thinking",
        "extensions",
        "mcp",
        "script_path",
        "unit",
        "interval",
        "hour",
        "minute",
        "weekdays",
        "month_day",
    ];
    if let Some(obj) = v.as_object() {
        let unknown: Vec<&String> = obj
            .keys()
            .filter(|k| !ALLOWED.contains(&k.as_str()))
            .collect();
        if !unknown.is_empty() {
            return Err(format!(
                "未知/已废弃字段: {}（合法字段: {}）",
                unknown
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                ALLOWED.join("/")
            ));
        }
    }
    let id = str_field(v, "id")?;
    let def = store
        .get_def(&id)?
        .ok_or_else(|| format!("任务不存在: {id}"))?;
    let mut spec = TaskSpec::from_json(&def.spec_json)
        .map_err(|e| format!("任务 spec 解析失败（id={id}）: {e}"))?;

    // ---- 补丁合并（未传字段保持原值）
    let title = match opt_str(v, "title") {
        Some(t) if !t.trim().is_empty() => t,
        Some(_) => return Err("title 不能为空".into()),
        None => def.title.clone(),
    };
    let enabled = match v.get("enabled") {
        Some(b) => b.as_bool().ok_or("enabled 应为布尔 true/false")?,
        None => def.enabled,
    };
    if let Some(u) = opt_str(v, "unit") {
        spec.schedule.unit = match u.as_str() {
            "minute" => ScheduleUnit::Minute,
            "hourly" => ScheduleUnit::Hourly,
            "daily" => ScheduleUnit::Daily,
            "weekly" => ScheduleUnit::Weekly,
            "monthly" => ScheduleUnit::Monthly,
            other => {
                return Err(format!(
                    "unit 非法: {other}（minute/hourly/daily/weekly/monthly）"
                ));
            }
        };
    }
    if let Some(n) = opt_i64(v, "interval") {
        if n < 1 {
            return Err("interval 必须 ≥ 1".into());
        }
        spec.schedule.interval = n as u32;
    }
    if let Some(n) = opt_i64(v, "hour") {
        if !(0..=23).contains(&n) {
            return Err("hour 必须在 0..=23".into());
        }
        spec.schedule.hour = n as u8;
    }
    if let Some(n) = opt_i64(v, "minute") {
        if !(0..=59).contains(&n) {
            return Err("minute 必须在 0..=59".into());
        }
        spec.schedule.minute = n as u8;
    }
    if let Some(w) = v.get("weekdays") {
        let arr = w.as_array().ok_or("weekdays 应为数组（1-7，周一=1）")?;
        let days: Vec<u8> = arr
            .iter()
            .filter_map(|x| x.as_i64())
            .map(|x| x as u8)
            .collect();
        let days: Vec<u8> = days.into_iter().filter(|d| (1..=7).contains(d)).collect();
        if days.is_empty() {
            return Err("weekdays 必须包含 1-7 的有效值（周一=1）".into());
        }
        spec.schedule.weekdays = days;
    }
    if let Some(n) = opt_i64(v, "month_day") {
        if !(1..=31).contains(&n) {
            return Err("month_day 必须在 1..=31".into());
        }
        spec.schedule.month_day = n as u8;
    }
    match &mut spec.kind {
        TaskKind::Agent => {
            if let Some(p) = opt_str(v, "prompt") {
                if p.trim().is_empty() {
                    return Err("prompt 不能为空".into());
                }
                let a = spec.agent.as_mut().ok_or("任务 spec 缺 agent 字段")?;
                a.prompt = p;
            }
            if let Some(p) = opt_str(v, "project") {
                if p.trim().is_empty() {
                    return Err("project 不能为空".into());
                }
                spec.agent
                    .as_mut()
                    .ok_or("任务 spec 缺 agent 字段")?
                    .project = p;
            }
            if let Some(t) = opt_str(v, "tools") {
                // 二段式收窄（2026-12-01）：同 add 口径——只收 full+/custom，
                // 都映射内部键 custom；其余档报错引到面板 UI。
                match t.as_str() {
                    "full+" | "custom" => {
                        spec.agent.as_mut().ok_or("任务 spec 缺 agent 字段")?.tools =
                            "custom".into();
                    }
                    other => {
                        return Err(format!(
                            "tools 档位非法: {other}（任务工具面只发 full+；ext/MCP 用 update 二次选择）"
                        ));
                    }
                }
            }
            if let Some(t) = opt_str(v, "thinking") {
                spec.agent
                    .as_mut()
                    .ok_or("任务 spec 缺 agent 字段")?
                    .thinking = t;
            }
            // 二次选择字段（2026-12-01）：ext/MCP 显式配方。传数组即覆盖
            // （[] = 空配方），不传 = 保持原值。mcp 名单校验用合并后的
            // project（本轮可能已改）。
            if let Some(e) = v.get("extensions") {
                let arr = e.as_array().ok_or("extensions 应为源串数组")?;
                let mut list: Vec<String> = Vec::new();
                for x in arr {
                    let s = x
                        .as_str()
                        .ok_or("extensions 应为字符串数组")?
                        .trim()
                        .to_string();
                    if s.is_empty() {
                        return Err("extensions 含空项".into());
                    }
                    if !list.contains(&s) {
                        list.push(s);
                    }
                }
                spec.agent
                    .as_mut()
                    .ok_or("任务 spec 缺 agent 字段")?
                    .extensions = Some(list);
            }
            if let Some(m) = v.get("mcp") {
                let arr = m.as_array().ok_or("mcp 应为 server 名数组")?;
                let mut list: Vec<String> = Vec::new();
                for x in arr {
                    let s = x.as_str().ok_or("mcp 应为字符串数组")?.trim().to_string();
                    if s.is_empty() {
                        return Err("mcp 含空名".into());
                    }
                    if !list.contains(&s) {
                        list.push(s);
                    }
                }
                let a = spec.agent.as_mut().ok_or("任务 spec 缺 agent 字段")?;
                let (entries, _) = pi_link::mcp::load(Some(std::path::Path::new(&a.project)));
                let known: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
                for n in &list {
                    if !known.contains(&n.as_str()) {
                        return Err(format!(
                            "mcp server 不存在: {n}（可选: {}）",
                            known.join(", ")
                        ));
                    }
                }
                a.mcp = Some(list);
            }
        }
        TaskKind::Script => {
            if let Some(p) = opt_str(v, "script_path") {
                if script_exec::exec_kind(std::path::Path::new(&p)).is_none() {
                    return Err(format!(
                        "script_path 扩展名不受支持: {p}（支持 exe/com/bat/cmd/ps1/js/py/sh）"
                    ));
                }
                spec.script.as_mut().ok_or("任务 spec 缺 script 字段")?.path = p;
            }
        }
    }
    spec.validate()?;
    store::save_edit_via(store, &id, &title, &spec, enabled, now)?;
    let next = store
        .list_defs()?
        .iter()
        .find(|d| d.id == id)
        .and_then(|d| d.next_run_at);
    let kind_str = if matches!(spec.kind, TaskKind::Agent) {
        "agent"
    } else {
        "script"
    };
    Ok(json!({
        "ok": true, "id": id, "kind": kind_str, "enabled": enabled, "next_run_at": next
    }))
}

/// delete：按 id 删除（连带运行历史；domain 层不存在即报错）。
pub(crate) fn delete_via(store: &TaskStore<'_>, v: &Value) -> Result<Value, String> {
    if let Some(obj) = v.as_object() {
        let unknown: Vec<&String> = obj
            .keys()
            .filter(|k| k.as_str() != "action" && k.as_str() != "id")
            .collect();
        if !unknown.is_empty() {
            return Err(format!(
                "未知/已废弃字段: {}（delete 只接受 action/id）",
                unknown
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    let id = str_field(v, "id")?;
    let runs = store::delete_task_via(store, &id)?;
    Ok(json!({ "ok": true, "id": id, "deleted_runs": runs }))
}

/// list：定义全量 + 每任务最近一次运行摘要（面板同一读点 store::list_cached）。
pub(crate) fn list_via(store: &TaskStore<'_>) -> Value {
    let defs = match store.list_defs() {
        Ok(d) => d,
        Err(e) => return json!({ "ok": false, "error": format!("任务列表读取失败: {e}") }),
    };
    let runs = store.list_runs(None, 100).unwrap_or_default();
    let items: Vec<Value> = defs
        .iter()
        .map(|d| {
            let last = runs.iter().find(|r| r.def_id == d.id);
            // spec 解析成对象下发（原 spec_json 字符串 TS 端还得二次 parse）
            let parsed = TaskSpec::from_json(&d.spec_json).ok();
            let sched = parsed
                .as_ref()
                .and_then(|s| serde_json::to_value(&s.schedule).ok())
                .unwrap_or(Value::Null);
            // kind + 业务摘要（agent=prompt / script=path），模型能区分两类任务
            let (kind, detail) = parsed
                .as_ref()
                .map(|s| match s.kind {
                    TaskKind::Agent => (
                        "agent",
                        s.agent
                            .as_ref()
                            .map(|a| a.prompt.as_str())
                            .unwrap_or_default(),
                    ),
                    TaskKind::Script => (
                        "script",
                        s.script
                            .as_ref()
                            .map(|c| c.path.as_str())
                            .unwrap_or_default(),
                    ),
                })
                .map(|(k, d)| (k.to_string(), d.to_string()))
                .unwrap_or_default();
            json!({
                "id": d.id,
                "title": d.title,
                "kind": kind,
                "detail": detail,
                "enabled": d.enabled,
                "schedule": sched,
                "next_run_at": d.next_run_at,
                "last_run": last.map(|r| json!({
                    "outcome": r.outcome.as_str(),
                    "finished_at": r.finished_at,
                })),
            })
        })
        .collect();
    json!({ "ok": true, "tasks": items })
}

fn str_field(v: &Value, key: &str) -> Result<String, String> {
    opt_str(v, key).ok_or_else(|| format!("缺少字段 {key}"))
}

fn opt_str(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 二段式候选描述（2026-12-01）：npm 源串 → 包 package.json 的
/// description（截 96 字符）；非 npm 源 / 未装 / 无描述 → None。让模型看
/// add 结果 select 时能对「源串 ↔ 能力」对上号（如 pi-web-access =
/// web_search），而不是只拿到一串不可读的包名。
fn npm_desc(source: &str, cwd: &Path) -> Option<String> {
    let agent_dir = pi_link::config::agent_dir();
    let pkg = pi_link::extensions::managed_npm_source_path(source, &agent_dir, cwd)?;
    let raw = std::fs::read_to_string(pkg.join("package.json")).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let d = v.get("description")?.as_str()?.trim();
    if d.is_empty() {
        return None;
    }
    let mut s: String = d.chars().take(96).collect();
    if d.chars().count() > 96 {
        s.push('…');
    }
    Some(s)
}

fn opt_i64(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(|x| x.as_i64())
}

// ---------------------------------------------------------------------------
// HTTP 外壳（极简：单路径 POST /task-schedule；token 走 Authorization）
// ---------------------------------------------------------------------------

fn handle_conn(stream: TcpStream, token: &str) {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let respond = |status: &str, body: &str| -> std::io::Result<()> {
        let mut w = stream;
        write!(
            w,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };

    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 2 || parts[0] != "POST" || parts[1] != "/task-schedule" {
        let _ = respond("404 Not Found", r#"{"ok":false,"error":"not found"}"#);
        return;
    }
    let mut auth_ok = false;
    let mut content_length = 0usize;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).is_err() {
            return;
        }
        let t = h.trim();
        if t.is_empty() {
            break;
        }
        let lower = t.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("authorization:") {
            auth_ok |= v.trim().eq_ignore_ascii_case(&format!("bearer {token}"));
        }
        if let Some(v) = lower.strip_prefix("x-pf-token:") {
            auth_ok |= v.trim() == token;
        }
        if let Some(v) = lower.strip_prefix("content-length:") {
            content_length = v.trim().parse().unwrap_or(0);
        }
    }
    if !auth_ok {
        let _ = respond("401 Unauthorized", r#"{"ok":false,"error":"unauthorized"}"#);
        return;
    }
    if content_length == 0 || content_length > MAX_BODY {
        let _ = respond("400 Bad Request", r#"{"ok":false,"error":"bad body"}"#);
        return;
    }
    let mut body = vec![0u8; content_length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let out = match serde_json::from_slice::<Value>(&body) {
        Ok(v) => dispatch(&v),
        Err(e) => Err(format!("JSON 解析失败: {e}")),
    };
    let text = match out {
        Ok(v) => v.to_string(),
        Err(e) => json!({ "ok": false, "error": e }).to_string(),
    };
    let _ = respond("200 OK", &text);
}

/// 分发（store 打不开 = 明确错误回给模型，不留静默）。
fn dispatch(v: &Value) -> Result<Value, String> {
    let action = str_field(v, "action")?;
    let s = store::open_store()?;
    match action.as_str() {
        "add" => {
            let now = now_ms();
            add_via(&s, v, now)
        }
        "list" => Ok(list_via(&s)),
        "update" => {
            let now = now_ms();
            update_via(&s, v, now)
        }
        "delete" => delete_via(&s, v),
        other => Err(format!("action 非法: {other}（add/list/update/delete）")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> (tempfile::TempDir, pf_context::domain::DbSource) {
        let dir = tempfile::tempdir().unwrap();
        let db = pf_context::domain::DbSource::open(dir.path()).unwrap();
        (dir, db)
    }

    fn base(mut v: Value) -> Value {
        let obj = v.as_object_mut().unwrap();
        obj.entry("action").or_insert(json!("add"));
        obj.entry("title").or_insert(json!("日报"));
        obj.entry("prompt").or_insert(json!("写日报"));
        obj.entry("project").or_insert(json!("D:\\work"));
        v
    }

    #[test]
    fn add_rejects_unknown_and_cross_kind_fields() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        // 已废弃字段（once 时代的 at/delay_minutes）硬拒不静默吞
        let e = add_via(
            &s,
            &base(json!({ "unit": "daily", "at": "2020-01-01 09:00" })),
            now,
        )
        .unwrap_err();
        assert!(e.contains("未知/已废弃"), "at 应拒: {e}");
        let e = add_via(
            &s,
            &base(json!({ "unit": "daily", "delay_minutes": 5 })),
            now,
        )
        .unwrap_err();
        assert!(e.contains("未知/已废弃"));
        // kind 互斥：script 带 prompt / agent 带 script_path
        let e = add_via(
            &s,
            &json!({
                "action": "add", "title": "x", "kind": "script",
                "script_path": "C:\\x\\d.ps1", "unit": "daily",
                "prompt": "多余"
            }),
            now,
        )
        .unwrap_err();
        assert!(e.contains("不应携带字段"), "script+prompt 应拒: {e}");
        let e = add_via(
            &s,
            &base(json!({ "unit": "daily", "script_path": "C:\\x\\d.ps1" })),
            now,
        )
        .unwrap_err();
        assert!(e.contains("不应携带字段"));
        // create 返回显式 kind（模型可当字段校验，不藏中文句子里）
        let out = add_via(&s, &base(json!({ "unit": "daily" })), now).unwrap();
        assert_eq!(out["kind"], json!("agent"));
    }

    #[test]
    fn add_rejects_bad_fields() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        // once 档已删：unit 缺席/once 值都拒
        let e = add_via(&s, &base(json!({})), now).unwrap_err();
        assert!(e.contains("unit"));
        let e = add_via(&s, &base(json!({ "unit": "once" })), now).unwrap_err();
        assert!(e.contains("unit 非法"));
        let e = add_via(&s, &base(json!({ "unit": "daily", "tools": "yolo" })), now).unwrap_err();
        assert!(e.contains("tools"));
        let e = add_via(&s, &json!({ "action": "add" }), now).unwrap_err();
        assert!(e.contains("title"));
    }

    #[test]
    fn add_periodic_maps_fields_and_list_reports() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        add_via(
            &s,
            &base(json!({ "unit": "weekly", "weekdays": [1, 3], "hour": 9, "minute": 30 })),
            now,
        )
        .unwrap();
        let defs = s.list_defs().unwrap();
        assert_eq!(defs.len(), 1);
        let spec = TaskSpec::from_json(&defs[0].spec_json).unwrap();
        assert_eq!(spec.schedule.unit, ScheduleUnit::Weekly);
        assert_eq!(spec.schedule.weekdays, vec![1, 3]);
        assert_eq!(spec.schedule.hour, 9);
        let list = list_via(&s);
        assert_eq!(list["ok"], json!(true));
        assert_eq!(list["tasks"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn add_script_kind_roundtrip_and_rejects() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        // happy path：script + daily 周期
        let out = add_via(
            &s,
            &json!({
                "action": "add",
                "title": "清理",
                "kind": "script",
                "script_path": "C:\\tools\\cleanup.ps1",
                "unit": "daily",
                "hour": 9,
                "minute": 30
            }),
            now,
        )
        .unwrap();
        let id = out["id"].as_str().unwrap().to_string();
        let def = s
            .list_defs()
            .unwrap()
            .into_iter()
            .find(|d| d.id == id)
            .unwrap();
        let spec = TaskSpec::from_json(&def.spec_json).unwrap();
        assert_eq!(spec.kind, TaskKind::Script);
        assert_eq!(spec.script.as_ref().unwrap().path, "C:\\tools\\cleanup.ps1");
        assert!(spec.agent.is_none());
        assert_eq!(spec.schedule.unit, ScheduleUnit::Daily);
        assert_eq!(spec.schedule.hour, 9);
        // list 带 kind/detail
        let list = list_via(&s);
        assert_eq!(list["tasks"][0]["kind"], json!("script"));
        assert_eq!(list["tasks"][0]["detail"], json!("C:\\tools\\cleanup.ps1"));
        // 扩展名白名单前置拒绝
        let e = add_via(
            &s,
            &json!({
                "action": "add",
                "title": "x",
                "kind": "script",
                "script_path": "C:\\x.txt",
                "unit": "daily"
            }),
            now,
        )
        .unwrap_err();
        assert!(e.contains("扩展名不受支持"));
        // 缺 script_path
        let e = add_via(
            &s,
            &json!({ "action": "add", "title": "x", "kind": "script", "unit": "daily" }),
            now,
        )
        .unwrap_err();
        assert!(e.contains("script_path"));
        // kind 非法
        let e = add_via(&s, &base(json!({ "unit": "daily", "kind": "cron" })), now).unwrap_err();
        assert!(e.contains("kind 非法"));
    }

    #[test]
    fn update_patches_merge_and_reschedule() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        let out = add_via(&s, &base(json!({ "unit": "daily", "hour": 9 })), now).unwrap();
        let id = out["id"].as_str().unwrap().to_string();

        // 补丁：只改 hour（其余保持），改 schedule → next_run 重排
        let up = update_via(
            &s,
            &json!({ "action": "update", "id": id, "hour": 10 }),
            now,
        )
        .unwrap();
        assert_eq!(up["ok"], json!(true));
        assert_eq!(up["kind"], json!("agent"));
        assert_eq!(up["enabled"], json!(true));
        let def = s.list_defs().unwrap().into_iter().next().unwrap();
        let spec = TaskSpec::from_json(&def.spec_json).unwrap();
        assert_eq!(spec.schedule.hour, 10);
        assert_eq!(spec.schedule.minute, 0); // 未传保持原值
        assert_ne!(def.next_run_at, None);
        // agent prompt 补丁 + tools 非法拒
        update_via(
            &s,
            &json!({ "action": "update", "id": id, "prompt": "新指令" }),
            now,
        )
        .unwrap();
        let spec = TaskSpec::from_json(&s.list_defs().unwrap()[0].spec_json).unwrap();
        assert_eq!(spec.agent.unwrap().prompt, "新指令");
        let e = update_via(
            &s,
            &json!({ "action": "update", "id": id, "tools": "yolo" }),
            now,
        )
        .unwrap_err();
        assert!(e.contains("tools 档位非法"));
        // 改 kind 字段在 update 键清单外 → 未知字段拒
        let e = update_via(
            &s,
            &json!({ "action": "update", "id": id, "kind": "script" }),
            now,
        )
        .unwrap_err();
        assert!(e.contains("未知/已废弃"));
        // enabled 停用补丁
        let up = update_via(
            &s,
            &json!({ "action": "update", "id": id, "enabled": false }),
            now,
        )
        .unwrap();
        assert_eq!(up["enabled"], json!(false));
        let def = s.list_defs().unwrap().into_iter().next().unwrap();
        assert!(!def.enabled);
        // 不存在 id / 缺 id
        let e = update_via(&s, &json!({ "action": "update", "id": "nope" }), now).unwrap_err();
        assert!(e.contains("任务不存在"));
        let e = update_via(&s, &json!({ "action": "update" }), now).unwrap_err();
        assert!(e.contains("id"));
    }

    #[test]
    fn update_script_path_patch() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        let out = add_via(
            &s,
            &json!({
                "action": "add", "title": "清理", "kind": "script",
                "script_path": "C:\\tools\\a.ps1", "unit": "daily"
            }),
            now,
        )
        .unwrap();
        let id = out["id"].as_str().unwrap().to_string();
        update_via(
            &s,
            &json!({ "action": "update", "id": id, "script_path": "C:\\tools\\b.py" }),
            now,
        )
        .unwrap();
        let spec = TaskSpec::from_json(&s.list_defs().unwrap()[0].spec_json).unwrap();
        assert_eq!(spec.script.unwrap().path, "C:\\tools\\b.py");
        // 白名单外路径拒
        let e = update_via(
            &s,
            &json!({ "action": "update", "id": id, "script_path": "C:\\x.txt" }),
            now,
        )
        .unwrap_err();
        assert!(e.contains("扩展名不受支持"));
    }

    #[test]
    fn delete_roundtrip() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        let out = add_via(&s, &base(json!({ "unit": "daily" })), now).unwrap();
        let id = out["id"].as_str().unwrap().to_string();
        let del = delete_via(&s, &json!({ "action": "delete", "id": id })).unwrap();
        assert_eq!(del["ok"], json!(true));
        assert!(s.list_defs().unwrap().is_empty());
        // 二次删不存在 → 报错
        let e = delete_via(&s, &json!({ "action": "delete", "id": id })).unwrap_err();
        assert!(e.contains("任务不存在"));
        // 多余字段拒
        let e =
            delete_via(&s, &json!({ "action": "delete", "id": "x", "prompt": "y" })).unwrap_err();
        assert!(e.contains("delete 只接受"));
    }

    #[test]
    fn add_respects_cap_twenty() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        for i in 0..20 {
            let v = base(json!({ "unit": "daily", "hour": 9, "title": format!("t{i}") }));
            assert!(add_via(&s, &v, now).is_ok(), "第 {} 条应可建", i + 1);
        }
        let e = add_via(&s, &base(json!({ "unit": "daily" })), now).unwrap_err();
        assert!(e.contains("上限"), "第 21 条应拒: {e}");
    }
}
