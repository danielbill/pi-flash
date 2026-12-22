//! Startup catalogs read straight from disk — no pi process involved.
//!
//! 为什么需要这层：模型清单与命令清单过去只能来自活着的 pi 进程（RPC
//! `get_available_models` / `get_commands`），于是「新会话页」这种 lazy draft
//! （不 spawn 进程）拿到的是空清单 —— 模型 pill 回落「选择模型」、弹窗
//! 「no models match」、`/` 菜单没有命令。启动阶段改为从磁盘装配（见
//! `startup::load_globals`），进程答到之后只做**覆盖**。
//!
//! 磁盘源：
//! - `~/.pi/agent/models.json`       — 用户自定义 provider + 模型（name/contextWindow）
//! - `~/.pi/agent/models-store.json` — pi 缓存的远端 provider 目录（etag/TTL 由 pi 刷）
//! - `SKILL.md` 目录                  — `skill:<name>` 命令（`skill_commands`）
//!
//! 磁盘上**拿不到**的两类，由 app 侧自己的缓存补（crates/app/src/startup.rs）：
//! 包内注册的 provider 模型（pi-freeflow 的清单在 `src/models.ts` 里，是代码
//! 不是数据）与包内注册的扩展命令（同为 TS 代码）。
//!
//! pi 内置斜杠命令：pi 的 RPC `get_commands` 只返回扩展命令 + skill 命令
//! （1.0.0 实测 45 条 = 20 扩展 + 25 skill；1.1.0 复测 21 条 = 11 扩展 +
//! 10 skill；1.3.0 复测仍无内置），所以内置表是空常量；
//! **vendor/pi 升级时复核这一行**（PROBE: `get_commands`）。

use std::path::PathBuf;

use serde_json::Value;

use crate::protocol::{ModelInfo, SlashCommand};
use crate::skills::SkillEntry;

/// pi 内置斜杠命令表 (name, description)。pi 的 RPC `get_commands` 不返回
/// 内置命令（1.0.0/1.1.0/1.3.0 实测均为空），**vendor/pi 升级时复核**
/// （PROBE: `get_commands`）。本表 = zi2s.5 客户端内置命令：PF 侧拦截执行
/// （app session/input/mod.rs `builtin_slash_dispatch`），不发 prompt——
/// pi-web handleBuiltinSlashCommand parity。扩展/skill 定义了同名的让位。
pub const BUILTIN_COMMANDS: &[(&str, &str)] = &[
    ("compact", "Compact context (manual)"),
    ("auto-compact", "Toggle auto-compaction"),
    ("reload", "Reload session resources (extensions/MCP)"),
    ("name", "Rename session — /name <name>"),
    ("session", "Open session info panel"),
    ("mcp", "Open MCP settings"),
    ("copy", "Copy last assistant message"),
    ("clone", "Clone current session branch"),
];

/// 内置表 → `SlashCommand`。
pub fn builtin_commands() -> Vec<SlashCommand> {
    BUILTIN_COMMANDS
        .iter()
        .map(|(name, description)| SlashCommand {
            name: (*name).to_string(),
            description: (*description).to_string(),
        })
        .collect()
}

/** models-store.json 条目序（含非 chat，要不要由调用方定）：
 * `(provider, 条目)`，provider 取条目自带 `provider` 字段，缺则取 map 键。 */
fn store_entries(value: &Value) -> Vec<(String, &Value)> {
    let Some(map) = value.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (provider, entry) in map {
        // models-store 形状 {"models":[...]}；provider-catalog 042 期的
        // 数组形状兼容（老文件自愈，免迁移）
        let Some(models) = entry
            .get("models")
            .and_then(Value::as_array)
            .or_else(|| entry.as_array())
        else {
            continue;
        };
        for m in models {
            let p = m
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or(provider);
            out.push((p.to_string(), m));
        }
    }
    out
}

/// `models.json` 条目序（含非 chat）：provider = `providers` 下的键。
fn models_json_entries(value: &Value) -> Vec<(String, &Value)> {
    let Some(map) = value.get("providers").and_then(Value::as_object) else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(provider, entry)| {
            let models = entry.get("models")?.as_array()?;
            Some(models.iter().map(move |m| (provider.clone(), m)))
        })
        .flatten()
        .collect()
}

/// 一条磁盘条目 → [`ModelInfo`]（id 空的跳过）。
fn model_info(provider: &str, m: &Value) -> Option<ModelInfo> {
    let id = m
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    Some(ModelInfo {
        id: id.to_string(),
        name: m
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        provider: provider.to_string(),
        context_window: m.get("contextWindow").and_then(Value::as_u64),
        max_tokens: m.get("maxTokens").and_then(Value::as_u64),
        reasoning: m.get("reasoning").and_then(Value::as_bool),
        thinking_level_map: crate::protocol::parse_thinking_level_map(m.get("thinkingLevelMap")),
        input: m.get("input").and_then(Value::as_array).map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        }),
        cost: m.get("cost").and_then(crate::protocol::CostInfo::parse),
    })
}

/// `models-store.json`（`provider → { models: [...] }`）→ 模型列表。
/// 字段与 `get_available_models` 同形（id/name/provider/contextWindow）——
/// 也同语义：**只收聊天模型**（pi 1.11.0 起 models.json / models-store 条目
/// 可标 `type: image|classifier`，pi 的 `ModelRegistry.getModels()` 本就不给
/// 它们；见 [`models_json::is_chat_model_entry`]）。
pub fn parse_store(value: &Value) -> Vec<ModelInfo> {
    store_entries(value)
        .into_iter()
        .filter(|(_, m)| crate::models_json::is_chat_model_entry(m))
        .filter_map(|(p, m)| model_info(&p, m))
        .collect()
}

/// `models.json`（`providers → { name, models: [...] }`）→ 模型列表（只收聊天模型，
/// 同 [`parse_store`]）。
pub fn parse_models_json(value: &Value) -> Vec<ModelInfo> {
    models_json_entries(value)
        .into_iter()
        .filter(|(_, m)| crate::models_json::is_chat_model_entry(m))
        .filter_map(|(p, m)| model_info(&p, m))
        .collect()
}

/// 磁盘上**非聊天**模型的键集（`(provider, id)`）：两个磁盘文件里 `type` ≠
/// chat 的条目。给**没带 type 的来源**对名单用——`ModelInfo` 不携带 type，
/// catalog-cache 里的旧缓存条目（早期 PF 直探各商 `/models` 接口写入）、
/// HTTP 拉取的列表都分不出聊天/分类，拿这份名单剔一遍。启动读一次，不入
/// 热路径。
pub fn disk_non_chat_keys() -> std::collections::HashSet<(String, String)> {
    let mut out = std::collections::HashSet::new();
    let mut add = |entries: Vec<(String, &Value)>| {
        for (p, m) in entries {
            if let Some(id) = m.get("id").and_then(Value::as_str) {
                if !crate::models_json::is_chat_model_entry(m) {
                    out.insert((p, id.to_string()));
                }
            }
        }
    };
    if let Ok(v) = crate::models_json::read() {
        add(models_json_entries(&v));
    }
    if let Ok(text) = std::fs::read_to_string(store_path()) {
        if let Ok(v) = crate::config::parse_lenient(&text) {
            add(store_entries(&v));
        }
    }
    out
}

/// `~/.pi/agent/models-store.json`（pi 的远端目录缓存）。
pub fn store_path() -> PathBuf {
    crate::config::agent_dir().join("models-store.json")
}

/// 从 pi 的 `models-store.json` 摘掉若干商的远端目录缓存条目（幽灵商清场：
/// 插件卸载后 pi 不会自己删已消失的商，而 PF 启动时磁盘源会把它捞回目录）。
/// 条目只是缓存，商重新出现时 pi 会再拉回来，删了无损。文件缺失/坏掉报 Err，
/// 没命中返回 `Ok(false)` 零写盘。
pub fn store_remove_provider(providers: &[String]) -> Result<bool, String> {
    store_remove_provider_from(&store_path(), providers)
}

/// [`store_remove_provider`] 的路径参数版（测试用同一实现，不碰进程环境）。
pub fn store_remove_provider_from(
    path: &std::path::Path,
    providers: &[String],
) -> Result<bool, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut value = crate::config::parse_lenient(&text)?;
    let Some(obj) = value.as_object_mut() else {
        return Ok(false);
    };
    let mut removed = false;
    for p in providers {
        removed |= obj.remove(p).is_some();
    }
    if removed {
        crate::config::write_json(path, &value)?;
    }
    Ok(removed)
}

/// 磁盘模型目录 = `models.json`（用户/pi-web/PF 共同维护）+ `models-store.json`
///（pi 的远端目录缓存），按 `provider/id` 去重、保持 provider 出现顺序。
/// 任一文件缺失/坏掉都只是少一份。
pub fn disk_models() -> Vec<ModelInfo> {
    let mut out = Vec::new();
    // 042-1：PF 私有账本退役——自定义商就在 models.json（pi 的文件）
    if let Ok(v) = crate::models_json::read() {
        out.extend(parse_models_json(&v));
    }
    if let Ok(text) = std::fs::read_to_string(store_path()) {
        if let Ok(v) = crate::config::parse_lenient(&text) {
            out.extend(parse_store(&v));
        }
    }
    dedupe(out)
}

/// 按 `provider/id` 去重，保留首次出现（磁盘源优先级 = 调用顺序）。
pub fn dedupe(models: Vec<ModelInfo>) -> Vec<ModelInfo> {
    let mut seen = std::collections::HashSet::new();
    models
        .into_iter()
        .filter(|m| seen.insert(format!("{}/{}", m.provider, m.id)))
        .collect()
}

/// skill 列表 → `skill:<name>` 命令（pi 侧同款命名）。
pub fn skill_commands(skills: &[SkillEntry]) -> Vec<SlashCommand> {
    let mut out: Vec<SlashCommand> = Vec::new();
    for s in skills {
        let name = format!("skill:{}", s.name);
        if out.iter().any(|c| c.name == name) {
            continue;
        }
        out.push(SlashCommand {
            name,
            description: s.description.clone(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_store_accepts_store_and_legacy_array_shapes() {
        // models-store 同形（save_catalog 现行写入）
        let store = json!({"ds": {"models": [{"id": "a", "provider": "ds", "name": "A"}]}});
        let got = parse_store(&store);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "a");
        // provider-catalog 042 期数组形状（写读不一致期的落盘，老文件自愈）
        let legacy = json!({"ds": [{"id": "b", "provider": "ds"}]});
        let got = parse_store(&legacy);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "b");
        assert_eq!(got[0].provider, "ds");
        // 非数组非对象条目跳过
        assert!(parse_store(&json!({"ds": "junk"})).is_empty());
    }

    #[test]
    fn store_parses_providers_and_context() {
        let v = json!({
            "openrouter": {
                "checkedAt": 1,
                "models": [
                    {"id": "nvidia/x:free", "name": "NVIDIA: X (free)", "provider": "openrouter",
                     "contextWindow": 256000},
                    {"name": "no id"},
                ]
            },
            "broken": {"models": "not an array"},
            "also-broken": 7
        });
        let ms = parse_store(&v);
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].provider, "openrouter");
        assert_eq!(ms[0].name, "NVIDIA: X (free)");
        assert_eq!(ms[0].context_window, Some(256000));
        // provider 缺省时回落 map key
        let v2 = json!({"glm": {"models": [{"id": "glm-5", "name": "GLM 5"}]}});
        assert_eq!(parse_store(&v2)[0].provider, "glm");
    }

    #[test]
    fn models_json_parses_provider_keys() {
        let v = json!({
            "providers": {
                "glm": {"name": "GLM", "models": [{"id": "glm-5.3", "name": "GLM 5.3",
                                                    "contextWindow": 200000}]},
                "empty": {}
            }
        });
        let ms = parse_models_json(&v);
        assert_eq!(ms.len(), 1);
        assert_eq!(ms[0].provider, "glm");
        assert_eq!(ms[0].id, "glm-5.3");
        assert_eq!(ms[0].context_window, Some(200000));
    }

    #[test]
    fn dedupe_keeps_first_and_order() {
        let mk = |p: &str, id: &str, name: &str| ModelInfo {
            id: id.into(),
            name: name.into(),
            provider: p.into(),
            context_window: None,
            max_tokens: None,
            reasoning: None,
            thinking_level_map: None,
            input: None,
            cost: None,
        };
        let ms = dedupe(vec![
            mk("a", "1", "first"),
            mk("a", "1", "second"),
            mk("b", "1", "other provider"),
        ]);
        assert_eq!(ms.len(), 2);
        assert_eq!(ms[0].name, "first");
        assert_eq!(ms[1].provider, "b");
    }

    /// pi 1.11.0：两个磁盘源里 `type` 非 chat 的条目不进目录（与 pi
    /// `ModelRegistry.getModels()` 只给 chat 同语义）；缺省 = chat。
    #[test]
    fn parse_skips_non_chat_entries() {
        let store = serde_json::json!({
            "typesafe": { "models": [
                { "id": "jev-latest", "name": "Jev", "type": "classifier" },
                { "id": "chat-a", "type": "chat" },
                { "id": "chat-b" }
            ] },
            "p2": { "models": [
                { "id": "img", "type": "image" }, { "id": "c" }
            ] }
        });
        let ids: Vec<_> = parse_store(&store).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["chat-a", "chat-b", "c"]);
        let mj = serde_json::json!({ "providers": { "p": { "models": [
            { "id": "img", "type": "image" }, { "id": "c" }, { "id": "bad-type", "type": 1 }
        ] } } });
        let ids: Vec<_> = parse_models_json(&mj).into_iter().map(|m| m.id).collect();
        // 非字符串 type 按缺省 chat（pi 自己会拒整份文件，不替它校验）
        assert_eq!(ids, ["c", "bad-type"]);
    }

    /// 幽灵商清场：只摘点名的商，其余键原样；没命中零写盘（返回 false）。
    #[test]
    fn store_remove_provider_drops_only_named_keys() {
        let dir = std::env::temp_dir().join(format!("pf-store-rm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("models-store.json");
        std::fs::write(
            &p,
            r#"{"llm7":{"models":[{"id":"default"}]},"zai":{"models":[]},"other":1}"#,
        )
        .unwrap();
        assert!(store_remove_provider_from(&p, &["llm7".into(), "nope".into()]).unwrap());
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert!(after.get("llm7").is_none());
        assert_eq!(
            after.get("zai").unwrap(),
            &serde_json::json!({ "models": [] })
        );
        assert_eq!(after.get("other").unwrap(), 1);
        assert!(!store_remove_provider_from(&p, &["llm7".into()]).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skill_commands_use_pi_naming_and_dedupe() {
        let s = |name: &str| SkillEntry {
            name: name.into(),
            description: "d".into(),
            path: PathBuf::from("x/SKILL.md"),
            scope: crate::skills::SkillScope::Global,
            disable_invocation: false,
        };
        let cs = skill_commands(&[s("image-gen"), s("image-gen"), s("jev")]);
        assert_eq!(cs.len(), 2);
        assert_eq!(cs[0].name, "skill:image-gen");
        assert_eq!(cs[1].name, "skill:jev");
    }

    /// 内置表 = zi2s.5 客户端 8 条（pi-web handleBuiltinSlashCommand parity）。
    /// vendor 升级时另行复核 PROBE: get_commands（pi 的 RPC 不返回内置命令，
    /// 见模块头注）——本表是 PF 自己的拦截表，与 vendor 无关。
    #[test]
    fn builtin_table_is_zi2s5_set() {
        let names: Vec<&str> = BUILTIN_COMMANDS.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            [
                "compact",
                "auto-compact",
                "reload",
                "name",
                "session",
                "mcp",
                "copy",
                "clone"
            ]
        );
        assert_eq!(builtin_commands().len(), 8);
    }
}
