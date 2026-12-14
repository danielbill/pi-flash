//! pi config-file access for the Models panel (pi-web parity).
//!
//! pi-web's ModelsConfig talks to the SDK in-process: `settings.json`
//! (enabledModels whitelist), `auth.json` (per-provider credentials) and
//! `models.json` (custom providers), all under `getAgentDir()` —
//! `PI_CODING_AGENT_DIR` env or `~/.pi/agent`. Reads tolerate BOM / `//`
//! comments / trailing commas (mirrors pi's loader); writes preserve every
//! unrelated key.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// `getAgentDir()` parity: `PI_CODING_AGENT_DIR` else `~/.pi/agent`.
pub fn agent_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("PI_CODING_AGENT_DIR") {
        return PathBuf::from(shelonix::expand_tilde(&dir));
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".into());
    Path::new(&home).join(".pi").join("agent")
}

pub fn settings_path() -> PathBuf {
    agent_dir().join("settings.json")
}

pub fn auth_path() -> PathBuf {
    agent_dir().join("auth.json")
}

/// `<cwd>/.pi/settings.json` — project scope; read-only from the panel
/// (pi-web: project settings shadow the global value).
pub fn project_settings_path(cwd: &Path) -> PathBuf {
    cwd.join(".pi").join("settings.json")
}

/// Parse JSON the way pi does: tolerate a BOM, `//` line comments and
/// trailing commas so a file pi accepts never reads as broken here.
pub fn parse_lenient(text: &str) -> Result<Value, String> {
    let text = text.trim_start_matches('\u{feff}');
    let stripped = sanitize(text);
    let value: Value = serde_json::from_str(&stripped).map_err(|e| e.to_string())?;
    Ok(value)
}

/// Strip `//` comments and commas before closing braces/brackets.
fn sanitize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                for rest in chars.by_ref() {
                    if rest == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '}' | ']' => {
                // drop a trailing comma (with the whitespace around it)
                let trimmed = out.trim_end().to_string();
                if trimmed.ends_with(',') {
                    out = trimmed[..trimmed.len() - 1].to_string();
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Read a JSON file (lenient), empty object when missing.
pub fn read_json(path: &Path) -> Result<Value, String> {
    let text = match std::fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Value::Object(Default::default()));
        }
        Err(e) => return Err(e.to_string()),
    };
    parse_lenient(&text)
}

/// Atomic write (tmp + rename), parent dirs created.
pub fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    write_json_mode(path, value, false)
}

/// `write_json` for credential-bearing files (auth.json, models.json):
/// lands 0600 on Unix, matching pi's auth-storage (`mode: 0o600`, parent
/// dir 0o700 on creation). No-op on Windows — NTFS ACLs come from the
/// user-profile directory.
pub fn write_json_private(path: &Path, value: &Value) -> Result<(), String> {
    write_json_mode(path, value, true)
}

fn write_json_mode(path: &Path, value: &Value, private: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        #[cfg(unix)]
        {
            // Tighten only dirs we create ourselves; leave existing
            // (admin-managed) modes untouched, like pi does.
            let absent = !parent.exists();
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            if private && absent {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        #[cfg(not(unix))]
        {
            let _ = private;
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(value).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        // rename replaces the whole file and the new file inherits the
        // tmp's mode: without this, a default-mode tmp silently widens a
        // 0600 auth.json pi created. Always chmod'ing also self-heals
        // files widened by earlier non-private writes.
        if private {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// enabledModels (settings.json)
// ---------------------------------------------------------------------------

/// `settingsManager.getEnabledModels()`: `None` = unset (every model enabled).
pub fn read_enabled_models(path: &Path) -> Result<Option<Vec<String>>, String> {
    let value = read_json(path)?;
    Ok(value
        .get("enabledModels")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        }))
}

/// `settingsManager.setEnabledModels(patterns)`: `None` removes the key.
pub fn write_enabled_models(path: &Path, patterns: Option<Vec<String>>) -> Result<(), String> {
    let mut value = read_json(path)?;
    let obj = value
        .as_object_mut()
        .ok_or_else(|| "settings.json is not an object".to_string())?;
    match patterns {
        Some(list) => {
            obj.insert(
                "enabledModels".into(),
                Value::Array(list.into_iter().map(Value::String).collect()),
            );
        }
        None => {
            obj.remove("enabledModels");
        }
    }
    write_json(path, &value)
}

// ---------------------------------------------------------------------------
// auth.json (per-provider credentials)
// ---------------------------------------------------------------------------

/// 凭据类型（042-1：清单来自 `auth_json::kinds`，即 pi 的 auth.json 视角）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialKind {
    ApiKey,
    OAuth,
}

/// Credential types per provider (`CredentialInfo[]` parity, no secrets).
pub fn read_credential_kinds(path: &Path) -> Result<Vec<(String, CredentialKind)>, String> {
    let value = read_json(path)?;
    let mut out = Vec::new();
    if let Some(obj) = value.as_object() {
        for (provider, cred) in obj {
            let kind = if cred.get("type").and_then(|t| t.as_str()) == Some("oauth") {
                CredentialKind::OAuth
            } else {
                CredentialKind::ApiKey
            };
            out.push((provider.clone(), kind));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// tilde expansion (no external crate)
// ---------------------------------------------------------------------------

mod shelonix {
    /// Expand a leading `~` / `~/` to the user's home directory.
    pub fn expand_tilde(path: &str) -> String {
        if path == "~" || path.starts_with("~/") || path.starts_with("~\\") {
            let home = std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".into());
            return format!("{home}{}", &path[1..]);
        }
        path.to_string()
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// packages + defaultTools (settings.json; plugins/tools panels)
// ---------------------------------------------------------------------------

/// `settingsManager.getGlobalSettings().packages` (string | object entries).
pub fn read_packages(path: &Path) -> Result<Vec<Value>, String> {
    let value = read_json(path)?;
    Ok(value
        .get("packages")
        .and_then(|v| v.as_array())
        .map(|a| a.clone())
        .unwrap_or_default())
}

/// Replace the `packages` array in one scope's settings.json.
pub fn write_packages(path: &Path, packages: Vec<Value>) -> Result<(), String> {
    let mut value = read_json(path)?;
    let obj = value
        .as_object_mut()
        .ok_or_else(|| "settings.json is not an object".to_string())?;
    obj.insert("packages".into(), Value::Array(packages));
    write_json(path, &value)
}

/// `settings.defaultTools` — the tool allowlist (None = unset, pi default).
pub fn read_default_tools(path: &Path) -> Result<Option<Vec<String>>, String> {
    let value = read_json(path)?;
    Ok(value
        .get("defaultTools")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        }))
}

// ---------------------------------------------------------------------------
// builtin extensions (settings.json `extensions`; full+plugins spawn recipe)
// ---------------------------------------------------------------------------

/// pi 的内置扩展（settings.md「The built-in extensions are named
/// `builtin:mcp`, `builtin:llama.cpp`, `builtin:codemode`, and
/// `builtin:tool-search` … They load by default; `-builtin:mcp` disables one」）。
pub const BUILTIN_EXTENSIONS: [&str; 4] = [
    "builtin:mcp",
    "builtin:llama.cpp",
    "builtin:codemode",
    "builtin:tool-search",
];

/// 生效的内置扩展清单（稳定按 [`BUILTIN_EXTENSIONS`] 顺序）。
///
/// full+plugins 档必须发 `-ne`（精确插件集），而 `-ne` 会连内置扩展一起关，
/// 只能逐条 `-e builtin:<name>` 加回来 —— 清单必须跟着 settings 走：用户
/// 用 `-builtin:mcp` 关掉的（本项目用户就用 pi-mcp-adapter 顶替内置 MCP）
/// 不能被他档的配方强行打开，codemode/tool-search 也不能丢。
///
/// 规则同 pi：默认四个全开；`extensions` 数组里 `builtin:x` / `+builtin:x`
/// 开、`-builtin:x` 关；项目 settings 的条目覆盖用户 settings。
pub fn enabled_builtin_extensions(cwd: &Path) -> Vec<String> {
    let user = read_json(&settings_path()).ok();
    let project = read_json(&project_settings_path(cwd)).ok();
    enabled_builtin_extensions_from(user.as_ref(), project.as_ref())
}

/// [`enabled_builtin_extensions`] 的纯函数内核（显式注入两侧 settings，
/// 便于测试且不碰进程环境）。
pub fn enabled_builtin_extensions_from(
    user: Option<&Value>,
    project: Option<&Value>,
) -> Vec<String> {
    let mut on: Vec<String> = BUILTIN_EXTENSIONS.iter().map(|s| s.to_string()).collect();
    for value in [user, project].into_iter().flatten() {
        let Some(entries) = value.get("extensions").and_then(Value::as_array) else {
            continue;
        };
        for raw in entries.iter().filter_map(Value::as_str) {
            let (enable, name) = match raw.strip_prefix('-') {
                Some(rest) => (false, rest),
                None => (true, raw.strip_prefix('+').unwrap_or(raw)),
            };
            if !BUILTIN_EXTENSIONS.contains(&name) {
                continue;
            }
            if enable {
                if !on.iter().any(|x| x == name) {
                    on.push(name.to_string());
                }
            } else {
                on.retain(|x| x != name);
            }
        }
    }
    BUILTIN_EXTENSIONS
        .iter()
        .filter(|b| on.iter().any(|x| x == *b))
        .map(|b| b.to_string())
        .collect()
}

/// `settings.defaultProvider` + `settings.defaultModel` — the model a new
/// session starts with (pi `findInitialModel` 第 2 步). 042-3 起与 PF 星标
/// 同源（唯一真相源）；两键齐才算设置了默认。
pub fn read_default_model(path: &Path) -> Option<(String, String)> {
    let value = read_json(path).ok()?;
    let provider = value.get("defaultProvider")?.as_str()?.to_string();
    let model = value.get("defaultModel")?.as_str()?.to_string();
    Some((provider, model))
}

/// `settingsManager.setDefaultModel(provider, modelId)` parity — 042-3 默认
/// 模型统一后的唯一写入口（PF 星标 / pfctx 工具都走这里）。`None` = 清除
/// 两键（取消星标）。读-改-写保其余键不动；settings.json 缺失按空对象起。
pub fn write_default_model(path: &Path, pref: Option<(&str, &str)>) -> Result<(), String> {
    let mut value = read_json(path)?;
    let obj = value
        .as_object_mut()
        .ok_or_else(|| "settings.json is not an object".to_string())?;
    match pref {
        Some((provider, model)) => {
            obj.insert("defaultProvider".into(), Value::String(provider.into()));
            obj.insert("defaultModel".into(), Value::String(model.into()));
        }
        None => {
            obj.remove("defaultProvider");
            obj.remove("defaultModel");
        }
    }
    write_json(path, &value)
}

/// pi 侧全局思考档缺省值（pi `core/defaults.ts` 的
/// `DEFAULT_THINKING_LEVEL`）。settings.json 没写 defaultThinkingLevel、
/// 当前模型也没有 per-model 记录时，pi 就用它——「思考强度 → 使用 pi 默认
/// 设置」要下发的就是这一档。
pub const PI_DEFAULT_THINKING_LEVEL: &str = "medium";

/// `settings.defaultThinkingLevel` — global fallback thinking level for new
/// sessions (pi SettingsManager.getDefaultThinkingLevel).
pub fn read_default_thinking_level(path: &Path) -> Option<String> {
    read_json(path)
        .ok()?
        .get("defaultThinkingLevel")?
        .as_str()
        .map(str::to_string)
}

/// `settings.modelThinkingLevels` — per-`provider/modelId` thinking level pi
/// records when the user picks one (SettingsManager.getModelThinkingLevel).
pub fn read_model_thinking_levels(path: &Path) -> Vec<(String, String)> {
    read_json(path)
        .ok()
        .and_then(|v| v.get("modelThinkingLevels")?.as_object().cloned())
        .map(|obj| {
            obj.into_iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod builtin_extension_tests;
#[cfg(test)]
mod tests;
#[cfg(all(test, unix))]
mod write_mode_tests;
