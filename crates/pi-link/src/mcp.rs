//! MCP server configuration — `~/.pi/agent/mcp.json` (global) and
//! `<cwd>/.pi/mcp.json` (project) with the shared `mcpServers` shape
//! (vendored pi `extensions/mcp/config` parity). Project entries replace
//! global ones with the same name.
//!
//! ```json
//! { "mcpServers": {
//!     "filesystem": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "."] },
//!     "docs": { "url": "https://example.com/mcp", "headers": { "Authorization": "Bearer ${DOCS_TOKEN}" } }
//! } }
//! ```
//!
//! Every write keeps the rest of the file intact (`enabled: true` and the
//! default exposure are expressed by *removing* the key, like pi does).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::config::read_json;

pub fn global_path() -> PathBuf {
    crate::config::agent_dir().join("mcp.json")
}

pub fn project_path(cwd: &Path) -> PathBuf {
    cwd.join(".pi").join("mcp.json")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Global,
    Project,
}

impl Scope {
    pub fn label(self) -> &'static str {
        match self {
            Scope::Global => "全局",
            Scope::Project => "项目",
        }
    }
}

/// One server as the panel lists it (project shadows global by name).
#[derive(Debug, Clone, PartialEq)]
pub struct ServerEntry {
    pub name: String,
    pub scope: Scope,
    /// File that defines this server (writes go there).
    pub file: PathBuf,
    pub enabled: bool,
    pub exposure: Option<String>,
    pub description: Option<String>,
    /// `stdio` command + args, or `http` url.
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    /// Env / header *names* only — values never reach the UI.
    pub env_names: Vec<String>,
    pub header_names: Vec<String>,
    pub cwd: Option<String>,
}

impl ServerEntry {
    pub fn transport(&self) -> &'static str {
        if self.url.is_some() { "HTTP" } else { "stdio" }
    }
}

fn parse_entry(name: String, config: &Value, scope: Scope, file: PathBuf) -> ServerEntry {
    let str_val = |k: &str| config.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let names = |k: &str| -> Vec<String> {
        config
            .get(k)
            .and_then(|v| v.as_object())
            .map(|obj| obj.keys().cloned().collect())
            .unwrap_or_default()
    };
    let args = config
        .get("args")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    ServerEntry {
        enabled: config
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
        exposure: str_val("exposure"),
        description: str_val("description"),
        command: str_val("command"),
        args,
        url: str_val("url"),
        env_names: names("env"),
        header_names: names("headers"),
        cwd: str_val("cwd"),
        name,
        scope,
        file,
    }
}

/// List global + project servers (read-only; project wins by exact name).
pub fn load(cwd: Option<&Path>) -> (Vec<ServerEntry>, Vec<String>) {
    load_with_paths(&global_path(), cwd.map(project_path).as_deref())
}

/// Same, with explicit files (tests; also lets callers pre-resolve paths).
pub fn load_with_paths(global: &Path, project: Option<&Path>) -> (Vec<ServerEntry>, Vec<String>) {
    let mut errors = Vec::new();
    let mut out: Vec<ServerEntry> = Vec::new();
    for (scope, path) in [
        (Scope::Global, global),
        (Scope::Project, project.unwrap_or(global)),
    ] {
        if scope == Scope::Project && project.is_none() {
            continue;
        }
        if !path.exists() {
            continue;
        }
        match read_json(&path) {
            Ok(value) => {
                if let Some(servers) = value.get("mcpServers").and_then(|s| s.as_object()) {
                    for (name, config) in servers {
                        // project entries replace global ones with the same name
                        out.retain(|e| e.name != *name);
                        out.push(parse_entry(name.clone(), config, scope, path.to_path_buf()));
                    }
                }
            }
            Err(e) => errors.push(format!("{}: {}", path.display(), e)),
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    (out, errors)
}

/// Raw config object of one server as stored in `file` (edit-form backfill;
/// unlike `ServerEntry` this keeps env/header *values* and unknown fields).
pub fn raw_entry(path: &Path, name: &str) -> Result<Option<Value>, String> {
    let value = read_json(path)?;
    Ok(value.get("mcpServers").and_then(|s| s.get(name)).cloned())
}

/// Serialize a server config object back from an entry (add/edit writes).
pub fn config_object(entry: &ServerEntry) -> Value {
    let mut obj = serde_json::Map::new();
    if let Some(cmd) = &entry.command {
        obj.insert("command".into(), Value::String(cmd.clone()));
        if !entry.args.is_empty() {
            obj.insert(
                "args".into(),
                Value::Array(entry.args.iter().cloned().map(Value::String).collect()),
            );
        }
    }
    if let Some(url) = &entry.url {
        obj.insert("url".into(), Value::String(url.clone()));
    }
    if let Some(cwd) = &entry.cwd {
        obj.insert("cwd".into(), Value::String(cwd.clone()));
    }
    if let Some(desc) = &entry.description {
        obj.insert("description".into(), Value::String(desc.clone()));
    }
    if let Some(exposure) = &entry.exposure {
        if exposure != "codemode" {
            obj.insert("exposure".into(), Value::String(exposure.clone()));
        }
    }
    if !entry.enabled {
        obj.insert("enabled".into(), Value::Bool(false));
    }
    Value::Object(obj)
}

fn servers_mut<'a>(value: &'a mut Value) -> &'a mut serde_json::Map<String, Value> {
    let obj = value
        .as_object_mut()
        .expect("mcp.json document is an object");
    obj.entry("mcpServers")
        .or_insert_with(|| Value::Object(Default::default()))
        .as_object_mut()
        .expect("mcpServers is an object")
}

/// Add (or replace) a server in one mcp.json, creating the file when missing.
/// Returns true when an entry was replaced.
pub fn add(path: &Path, name: &str, config: Value) -> Result<bool, String> {
    let mut value = read_json(path)?;
    let servers = servers_mut(&mut value);
    let replaced = servers.insert(name.to_string(), config).is_some();
    crate::config::write_json(path, &value)?;
    Ok(replaced)
}

/// Remove a server from the mcp.json that defines it.
pub fn remove(path: &Path, name: &str) -> Result<bool, String> {
    let mut value = read_json(path)?;
    let removed = servers_mut(&mut value).remove(name).is_some();
    if removed {
        crate::config::write_json(path, &value)?;
    }
    Ok(removed)
}

/// Flip one server's `enabled` key (`true` removes the key — pi stores only
/// deviations from the default).
pub fn set_enabled(path: &Path, name: &str, enabled: bool) -> Result<(), String> {
    patch(path, name, |cfg| {
        if enabled {
            cfg.as_object_mut()
                .ok_or("server entry is not an object")?
                .remove("enabled");
        } else {
            cfg.as_object_mut()
                .ok_or("server entry is not an object")?
                .insert("enabled".into(), Value::Bool(false));
        }
        Ok(())
    })
}

/// Set the tool exposure (`codemode` removes the key — it is the default).
pub fn set_exposure(path: &Path, name: &str, exposure: &str) -> Result<(), String> {
    patch(path, name, |cfg| {
        let obj = cfg.as_object_mut().ok_or("server entry is not an object")?;
        if exposure == "codemode" {
            obj.remove("exposure");
        } else {
            obj.insert("exposure".into(), Value::String(exposure.to_string()));
        }
        Ok(())
    })
}

/// 会话级 MCP 开关快照（写给 pi-mcp-adapter 的 `--mcp-config <file>`）。
///
/// 该开关把「Pi 全局 mcp.json」这一**读取源**替换成给定文件（pi 本体把未知
/// 长选项存进 `unknownFlags`，不报错），其余源照旧合并且**按字段后写者胜**：
/// 真正的 `~/.pi/agent/mcp.json` 仍作定义导入，项目 `.pi/mcp.json` 仍生效。
/// 所以快照里只写开关位就能把全局 `enabled:false`（adapter 导入时译作
/// `disabled:true`）的 server 顶开、把没选的关掉——一份文件 = 一个会话的
/// MCP 开关面，不落用户项目、不改全局配置。
///
/// 实测陷阱（2026-12-01，adapter `dist/config.js` `loadMcpConfigWithSources`）：
/// 快照写 `enabled:true` **无效**（adapter 只认自己的 `disabled`），必须写
/// `disabled` 字段。
pub fn write_session_mcp_config(
    path: &Path,
    enable: &[String],
    disable: &[String],
) -> Result<(), String> {
    let mut servers = serde_json::Map::new();
    for name in disable {
        servers.insert(name.clone(), json!({ "disabled": true }));
    }
    for name in enable {
        servers.insert(name.clone(), json!({ "disabled": false }));
    }
    crate::config::write_json(path, &json!({ "mcpServers": servers }))
}

/// 会话路径键快照的孤儿窗（活进程引用窗远小于此，超窗必无人引用）。
pub const SNAPSHOT_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(7 * 86_400);

/// draft 键快照的孤儿窗：活草稿通常只活几分钟，但草稿态/长会话可能挂多天
/// （实测同一会话跨 2 天以上使用）；超 120h 还叫 `draft-*.json` 的必是孤儿
/// （进程引用早已消失）。启动一次扫描时用双窗，避免这类文件躺满 7 天。
pub const DRAFT_SNAPSHOT_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(5 * 86_400);

/// 启动清扫（pumps 揭幕后一次）：会话路径键窗 [`SNAPSHOT_MAX_AGE`]，
/// draft 键窗 [`DRAFT_SNAPSHOT_MAX_AGE`]。
pub fn sweep_session_mcp_configs() -> usize {
    let Some(dir) = crate::paths::session_mcp_config_dir() else {
        return 0;
    };
    sweep_stale_session_mcp_configs(&dir, SNAPSHOT_MAX_AGE, DRAFT_SNAPSHOT_MAX_AGE)
}

/// [`sweep_session_mcp_configs`] 的目录版（纯函数，测试注入目录）。
/// 双窗口：`draft-*.json` 用 `draft_max_age`（活草稿只活几分钟，超窗必孤儿），
/// 其余（会话路径键）用 `max_age`；只删 `*.json`，单项失败跳过。
pub fn sweep_stale_session_mcp_configs(
    dir: &Path,
    max_age: std::time::Duration,
    draft_max_age: std::time::Duration,
) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(max_age)
        .unwrap_or(std::time::UNIX_EPOCH);
    let draft_cutoff = std::time::SystemTime::now()
        .checked_sub(draft_max_age)
        .unwrap_or(std::time::UNIX_EPOCH);
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(mtime) = meta.modified() else {
            continue;
        };
        let is_draft = path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("draft-"));
        let due = if is_draft {
            mtime < draft_cutoff
        } else {
            mtime < cutoff
        };
        if due && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 读会话级 MCP 快照的开关表：`name -> enabled`（`disabled:true` 即 false）。
/// 文件不存在/损坏 = 空表（调用方退回全局态）。会话区 MCP 菜单据此显示
/// 「本会话实际生效」的勾选态（而不是全局 enabled）。
pub fn read_session_switches(path: &Path) -> std::collections::HashMap<String, bool> {
    let mut out = std::collections::HashMap::new();
    let Ok(value) = crate::config::read_json(path) else {
        return out;
    };
    let Some(servers) = value.get("mcpServers").and_then(|v| v.as_object()) else {
        return out;
    };
    for (name, cfg) in servers {
        let disabled = cfg
            .get("disabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        out.insert(name.clone(), !disabled);
    }
    out
}

/// Read-modify-write one server entry in place.
fn patch(
    path: &Path,
    name: &str,
    f: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<(), String> {
    let mut value = read_json(path)?;
    let mut cfg = servers_mut(&mut value)
        .get_mut(name)
        .cloned()
        .ok_or_else(|| format!("no server named {name}"))?;
    f(&mut cfg)?;
    servers_mut(&mut value).insert(name.to_string(), cfg);
    crate::config::write_json(path, &value)
}

/// Valid server name (pi: letters, digits, `_`, `-`).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

// ---------------------------------------------------------------------------
// paste parsing (pi-web mcp-add-helpers subset)
// ---------------------------------------------------------------------------

/// Split a command line respecting single/double quotes.
fn shellwords(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            None => match c {
                '\'' | '"' => quote = Some(c),
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            },
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Suggested server name from a URL host or command tail.
fn suggest_name(text: &str) -> String {
    if let Ok(url) = url_host(text) {
        let host = url.trim_start_matches("www.");
        let name: String = host
            .split('.')
            .next()
            .unwrap_or(host)
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        if valid_name(&name) {
            return name;
        }
    }
    "my-server".into()
}

fn url_host(text: &str) -> Result<String, ()> {
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .ok_or(())?;
    Ok(rest
        .split(['/', '?', ':'])
        .next()
        .unwrap_or_default()
        .to_string())
}

/// What the paste box was recognized as (shown in the add panel preview).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParsedSource {
    Json,
    Url,
    CommandLine,
}

/// Parse pasted content into `(suggested name, config, source)`.
///
/// Accepts: a `mcpServers` JSON document (first server), a single server JSON
/// object (`command` or `url` key), a bare http(s) URL, or a command line —
/// optionally prefixed with `pi|claude|codex|gemini mcp add`.
pub fn parse_server_input(text: &str) -> Result<(String, Value, ParsedSource), String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("内容为空".into());
    }
    if let Some(cfg) = parse_json_blob(text)? {
        return Ok(cfg);
    }
    if text.starts_with("http://") || text.starts_with("https://") {
        return Ok((
            suggest_name(text),
            serde_json::json!({ "url": text }),
            ParsedSource::Url,
        ));
    }
    // command line — strip the `<cli> mcp add` prefixes other clients use
    let mut words = shellwords(text);
    for prefix in [("pi", 3), ("claude", 3), ("codex", 3), ("gemini", 3)] {
        if words.len() > prefix.1
            && words[0].eq_ignore_ascii_case(prefix.0)
            && words[1] == "mcp"
            && words[2] == "add"
        {
            words.drain(0..3);
            break;
        }
    }
    // flags: -s/--scope <v>, -e/--env KEY=VAL (claude); other flags dropped.
    // Only flags *before* the command are stripped — after it, everything is
    // an argument (`npx -y @x/server` must keep `-y`).
    let mut command: Option<String> = None;
    let mut args: Vec<String> = Vec::new();
    let mut env: serde_json::Map<String, Value> = Default::default();
    let mut ix = 0;
    while ix < words.len() {
        if command.is_some() {
            args.extend(words[ix..].iter().cloned());
            break;
        }
        let w = words[ix].clone();
        match w.as_str() {
            "-s" | "--scope" => ix += 2,
            "-e" | "--env" => {
                if let Some(kv) = words.get(ix + 1) {
                    if let Some((k, v)) = kv.split_once('=') {
                        env.insert(k.to_string(), Value::String(v.to_string()));
                    }
                }
                ix += 2;
            }
            f if f.starts_with('-') => ix += 1,
            _ => {
                command = Some(w);
                ix += 1;
            }
        }
    }
    let Some(command) = command else {
        return Err("无法识别：粘贴 JSON、http(s) URL 或命令行".into());
    };
    let mut cfg = serde_json::json!({ "command": command });
    if !args.is_empty() {
        cfg["args"] = Value::Array(args.into_iter().map(Value::String).collect());
    }
    if !env.is_empty() {
        cfg["env"] = Value::Object(env);
    }
    let name = std::path::Path::new(&command)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "my-server".into());
    let name = if valid_name(&name) {
        name
    } else {
        "my-server".into()
    };
    Ok((name, cfg, ParsedSource::CommandLine))
}

/// JSON paste: `{"mcpServers": {...}}` (first server) or one server object.
fn parse_json_blob(text: &str) -> Result<Option<(String, Value, ParsedSource)>, String> {
    if !text.starts_with('{') {
        return Ok(None);
    }
    let value = crate::config::parse_lenient(text).map_err(|e| format!("JSON 解析失败: {e}"))?;
    if let Some(servers) = value.get("mcpServers").and_then(|s| s.as_object()) {
        if servers.is_empty() {
            return Err("mcpServers 里没有服务器".into());
        }
        let servers: Vec<(&String, &Value)> = servers.iter().collect();
        // Multi-server pastes add one at a time (pi-web asks to pick; the
        // panel shows the first and the user re-pastes for the rest).
        let (name, cfg) = servers[0];
        return Ok(Some((name.clone(), cfg.clone(), ParsedSource::Json)));
    }
    if value.get("command").is_some() || value.get("url").is_some() {
        let name = value
            .get("command")
            .and_then(|c| c.as_str())
            .and_then(|c| {
                std::path::Path::new(c)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
            })
            .filter(|n| valid_name(n))
            .unwrap_or_else(|| "my-server".into());
        return Ok(Some((name, value, ParsedSource::Json)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
