//! 046 计划任务工具回调端点（对话内建任务，127.0.0.1 + token）。
//!
//! pi 扩展（`tasks/schedule_tool.ts`）注册的 `task_schedule` 工具经 HTTP
//! 回调到这里落 TaskStore——工具面（模型可见）与数据面（TaskStore）之间
//! 的唯一桥梁，替代「文件方案」的 watcher/旁车/共写三件套：校验当轮闭环
//! （错误随 HTTP 响应回给模型自纠）、相对时长宿主锚定（delay_minutes 在
//! 这里换算，禁止模型自算当前钟）、无 env 无端点（递归硬门）。
//!
//! 线程模型：独立 accept 线程串行处理（低频，连接级 5s 超时防挂死）；
//! 无 gpui 耦合（store 纯函数面），任务面板刷新走泵 tick 的
//! `tasks_refresh`（写点清单见 tasks/mod.rs）。rusqlite 连接自带 Mutex，
//! 与 UI CRUD / 调度泵并发安全。
//!
//! 门控：dev-flag `auto_tasks`（与 `tasks::register` 同源，startup/pumps
//! 同一 if 内拉起）；token 每进程随机（automation::make_token 同构造——
//! 本地回环防误连用，非安全边界）；spawn 经 env `PF_TASK_ENDPOINT` /
//! `PF_TASK_TOKEN` 注入 pi，task 会话不注入（spawn.rs 递归门）。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU16, Ordering};

use chrono::TimeZone as _;
use serde_json::{Value, json};

use pf_context::domain::tasks::{
    AgentSpec, ScheduleUnit, ScriptSpec, TOOLS_PRESETS, TaskKind, TaskSchedule, TaskSpec, TaskStore,
};

use crate::services::format::now_ms;
use crate::services::script_exec;
use crate::tasks::store;

/// body 上限（列表/创建请求都很小；防误连灌大包）。
const MAX_BODY: usize = 64 * 1024;
/// 相对时长上界：30 天（防手滑 delay_minutes=100000 静默排到明年）。
const MAX_DELAY_MINUTES: i64 = 60 * 24 * 30;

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
/// 扩展名白名单前置校验）。once 相对时长 delay_minutes 在此用宿主时钟
/// 换算成 at（工具描述明令模型禁止自算）。
pub(crate) fn add_via(store: &TaskStore<'_>, v: &Value, now: i64) -> Result<Value, String> {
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
    let (prompt, project, tools, thinking) = if kind == TaskKind::Agent {
        let prompt = str_field(v, "prompt")?;
        if prompt.trim().is_empty() {
            return Err("prompt 不能为空".into());
        }
        let project = str_field(v, "project")?;
        if project.trim().is_empty() {
            return Err("project 不能为空".into());
        }
        let tools = opt_str(v, "tools").unwrap_or_else(|| "full".into());
        if !TOOLS_PRESETS.contains(&tools.as_str()) {
            return Err(format!(
                "tools 档位非法: {tools}（合法: {}）",
                TOOLS_PRESETS.join("/")
            ));
        }
        let thinking = opt_str(v, "thinking").unwrap_or_else(|| "auto".into());
        (prompt, project, tools, thinking)
    } else {
        (String::new(), String::new(), String::new(), String::new())
    };

    let unit = match opt_str(v, "unit").as_deref() {
        None | Some("once") => ScheduleUnit::Once,
        Some("minute") => ScheduleUnit::Minute,
        Some("hourly") => ScheduleUnit::Hourly,
        Some("daily") => ScheduleUnit::Daily,
        Some("weekly") => ScheduleUnit::Weekly,
        Some("monthly") => ScheduleUnit::Monthly,
        Some(other) => {
            return Err(format!(
                "unit 非法: {other}（once/minute/hourly/daily/weekly/monthly）"
            ));
        }
    };
    let at = if unit == ScheduleUnit::Once {
        // 相对优先（模型最常用）；两者都给以 delay 为准
        if let Some(d) = opt_i64(v, "delay_minutes") {
            if d <= 0 || d > MAX_DELAY_MINUTES {
                return Err(format!("delay_minutes 必须在 1..={MAX_DELAY_MINUTES} 分钟"));
            }
            now + d * 60_000
        } else if let Some(s) = opt_str(v, "at") {
            let naive = chrono::NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M")
                .map_err(|_| format!("at 格式应为 YYYY-MM-DD HH:MM（本地时间），得到: {s}"))?;
            let t = chrono::Local
                .from_local_datetime(&naive)
                .single()
                .ok_or("at 落在时钟空档（夏令时切换），请换一个时刻")?;
            t.timestamp_millis()
        } else {
            return Err("once 任务需要 delay_minutes（相对分钟）或 at（YYYY-MM-DD HH:MM）".into());
        }
    } else {
        0
    };
    if unit == ScheduleUnit::Once && at <= now {
        return Err("触发时刻已过去，请调整 delay_minutes 或 at".into());
    }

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
        at,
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
    Ok(json!({ "ok": true, "id": id, "next_run_at": next }))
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
        other => Err(format!("action 非法: {other}（add/list）")),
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
    fn add_once_by_delay_anchors_to_host_clock() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        let out = add_via(&s, &base(json!({ "delay_minutes": 10 })), now).unwrap();
        assert_eq!(out["ok"], json!(true));
        let id = out["id"].as_str().unwrap().to_string();
        let def = s
            .list_defs()
            .unwrap()
            .into_iter()
            .find(|d| d.id == id)
            .unwrap();
        let spec = TaskSpec::from_json(&def.spec_json).unwrap();
        assert_eq!(spec.schedule.unit, ScheduleUnit::Once);
        assert_eq!(spec.schedule.at, now + 10 * 60_000);
        assert_eq!(def.next_run_at, Some(now + 10 * 60_000));
    }

    #[test]
    fn add_rejects_past_once_and_bad_fields() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        let e = add_via(&s, &base(json!({ "delay_minutes": 0 })), now).unwrap_err();
        assert!(e.contains("delay_minutes"));
        let e = add_via(&s, &base(json!({ "at": "2020-01-01 09:00" })), now).unwrap_err();
        assert!(e.contains("已过去"));
        let e = add_via(
            &s,
            &base(json!({ "delay_minutes": 10, "tools": "yolo" })),
            now,
        )
        .unwrap_err();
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
        // 非 once 档 at 恒 0
        assert_eq!(spec.schedule.at, 0);
        let list = list_via(&s);
        assert_eq!(list["ok"], json!(true));
        assert_eq!(list["tasks"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn add_script_kind_roundtrip_and_rejects() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        // happy path：script + delay 宿主锚定同 agent
        let out = add_via(
            &s,
            &json!({
                "action": "add",
                "title": "清理",
                "kind": "script",
                "script_path": "C:\\tools\\cleanup.ps1",
                "delay_minutes": 30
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
        assert_eq!(def.next_run_at, Some(now + 30 * 60_000));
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
                "delay_minutes": 5
            }),
            now,
        )
        .unwrap_err();
        assert!(e.contains("扩展名不受支持"));
        // 缺 script_path
        let e = add_via(
            &s,
            &json!({ "action": "add", "title": "x", "kind": "script", "delay_minutes": 5 }),
            now,
        )
        .unwrap_err();
        assert!(e.contains("script_path"));
        // kind 非法
        let e = add_via(
            &s,
            &base(json!({ "delay_minutes": 5, "kind": "cron" })),
            now,
        )
        .unwrap_err();
        assert!(e.contains("kind 非法"));
    }

    #[test]
    fn add_respects_cap_twenty() {
        let (_dir, db) = db();
        let s = TaskStore::new(&db);
        let now = 1_799_999_000_000i64;
        for i in 0..20 {
            let v = base(json!({ "delay_minutes": 10, "title": format!("t{i}") }));
            assert!(add_via(&s, &v, now).is_ok(), "第 {} 条应可建", i + 1);
        }
        let e = add_via(&s, &base(json!({ "delay_minutes": 10 })), now).unwrap_err();
        assert!(e.contains("上限"), "第 21 条应拒: {e}");
    }
}
