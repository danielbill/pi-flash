//! 启动全局态一次性装载（010-启动.md §1-§8）：模型清单 / 命令 / 插件 / mcp /
//! 默认项 / 项目上下文，启动时从硬盘装进内存，渲染路径只读内存（不扫盘、不发
//! RPC）；会话进程答到的 RPC 只做覆盖（并回写 `catalog-cache.json`，§4.1）。

use std::path::Path;

use pi_link::protocol::{ModelInfo, SlashCommand};

// ---------------------------------------------------------------------------
// 全局态（一次装载，渲染只读）：模型清单 / 命令 / 默认项 / 插件 / mcp
// ---------------------------------------------------------------------------

/// 跨项目共享的全局态（010-启动.md §1）。
#[derive(Default)]
pub(crate) struct Globals {
    /// 模型清单 = `catalog-cache.json` ∪ 磁盘（`models.json` + `models-store.json`）。
    /// 会话进程的 `get_available_models` 答到后**合并覆盖**（见 `merge_models`）。
    pub models: Vec<ModelInfo>,
    /// 扩展命令缓存 + pi 内置表（pi 1.0.0 = 空）。skill 命令按项目走 `ProjectCtx`。
    pub commands: Vec<SlashCommand>,
    /// 全局目录技能的 `skill:<name>` 命令（启动一次性装载；未选项目态的
    /// `/` 菜单兜底——2026-11-17 任务页「技能出不来」修）。
    pub global_skill_commands: Vec<SlashCommand>,
    /// `settings.json defaultTools`（会话预设 `configured` 由 pi 按它解析）。
    pub default_tools: Option<Vec<String>>,
    /// 全局插件声明（`settings.json packages`）。
    pub packages: Vec<serde_json::Value>,
}

/// 一个项目的上下文（010-启动.md §5）：启动集合内逐项目装载一次，切项目直接命中。
#[derive(Default, Clone)]
pub(crate) struct ProjectCtx {
    /// 项目 `.pi/settings.json` 覆盖了 enabledModels（设置页只读）。
    pub project_scope: bool,
    pub packages: Vec<serde_json::Value>,
    pub skills: Vec<pi_link::skills::SkillEntry>,
    /// `skill:<name>` 命令（由 `skills` 派生，草稿态 `/` 菜单用）。
    pub skill_commands: Vec<SlashCommand>,
    // 043：MCP 不进 ProjectCtx——mcp.json 会被设置页/勾选菜单随时改盘，
    // 缓存副本只会拿到旧列表；消费方（reload_settings_panel）一律盘上现读
}

/// 缓存 ∪ 磁盘，**同键碰撞磁盘条目胜**（2026-12-10 修复）。
///
/// 此前是「缓存在前 + `dedupe` 保留首次」：缓存里的旧 4 键条目（无
/// reasoning/thinkingLevelMap）把 models-store.json 里同键真值永久遮蔽——
/// 存量缓存永不升级，草稿期思考菜单恒全档（用户实测「打开还是一样」的真因；
/// 只修缓存 round-trip 不够，旧条目不会自己变新）。磁盘（models.json +
/// models-store.json）是模型注册表本体，凡它认得的键以它为准；缓存只补
/// 磁盘拿不到的那部分（包内联 provider、拉取过的内置商目录——2026-11-01
/// 回归的教训，**集合不变**）。序保持缓存序（UI 列表稳定），碰撞就地替换，
/// 磁盘独有条目追加。
pub(crate) fn union_catalog(cache: Vec<ModelInfo>, disk: Vec<ModelInfo>) -> Vec<ModelInfo> {
    use std::collections::{HashMap, HashSet};
    let disk_by_key: HashMap<(String, String), ModelInfo> = disk
        .iter()
        .map(|m| ((m.provider.clone(), m.id.clone()), m.clone()))
        .collect();
    let mut out: Vec<ModelInfo> = Vec::with_capacity(cache.len() + disk.len());
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for m in cache {
        let key = (m.provider.clone(), m.id.clone());
        if !seen.insert(key.clone()) {
            continue; // 缓存内部重复同样去重（原 dedupe 语义）
        }
        out.push(disk_by_key.get(&key).cloned().unwrap_or(m));
    }
    for m in disk {
        if seen.insert((m.provider.clone(), m.id.clone())) {
            out.push(m);
        }
    }
    out
}

/// 装载全局态：模型清单（缓存 ∪ 磁盘）、命令（内置 + 扩展缓存）、默认项、插件、全局 mcp。
pub(crate) fn load_globals() -> Globals {
    // 模型清单 = 自有缓存 ∪ 磁盘（010-启动.md §4.1，2026-11-01 回归：缓存含
    // 包内联 provider 与拉取过的内置商目录，磁盘拿不到的那部分）；包内联
    // provider 与扩展命令等会话进程答到后经 `merge_models` / `merge_commands`
    // 并进本进程内存并回写缓存。
    let mut cache = read_cache();
    // pi 1.11.0：缓存条目不带 type，拿磁盘非 chat 名单对一遍——早期 PF 直探
    // 各商 /models 写进缓存的 classifier（如 typesafe/jev-latest）才不会永久残留
    let non_chat = pi_link::catalog::disk_non_chat_keys();
    if !non_chat.is_empty() {
        cache
            .models
            .retain(|m| !non_chat.contains(&(m.provider.clone(), m.id.clone())));
    }
    let models = union_catalog(cache.models, pi_link::catalog::disk_models());

    let mut commands = pi_link::catalog::builtin_commands();
    commands.extend(cache.commands);
    let commands = dedupe_commands(commands);

    let settings_path = pi_link::config::settings_path();
    // 全局目录技能（cwd 无关；无项目态 / 草稿态 `/` 菜单兜底——2026-11-17
    // 任务页「技能出不来」修）。home 推导同 load_skills。
    let agent_dir = pi_link::config::agent_dir();
    let home_agents = agent_dir
        .parent()
        .map(|p| p.join("..").join(".agents").join("skills"))
        .map(|p| dunce::canonicalize(&p).unwrap_or(p))
        .unwrap_or_else(|| agent_dir.clone());
    let global_skills = pi_link::skills::discover_global_skills(&agent_dir, &home_agents);
    let global_skill_commands = pi_link::catalog::skill_commands(&global_skills);
    Globals {
        models,
        commands,
        global_skill_commands,
        default_tools: pi_link::config::read_default_tools(&settings_path).unwrap_or(None),
        packages: pi_link::config::read_packages(&settings_path).unwrap_or_default(),
    }
}

// ---------------------------------------------------------------------------
// 自有缓存 `~/.pi-flash/catalog-cache.json`（010-启动.md §4.1；042-1 曾删除、
// 2026-11-01 回归——表外内置商拉取结果没有它就是进程死即失）
// ---------------------------------------------------------------------------

/// 缓存内容：模型目录 + 扩展命令（磁盘上拿不到的那部分）。
#[derive(Default, Clone)]
pub(crate) struct CatalogCache {
    pub models: Vec<ModelInfo>,
    pub commands: Vec<SlashCommand>,
}

/// 从显式路径读缓存（测试用同一实现，不碰进程环境）。
///
/// 模型条目走 [`ModelInfo`] 的完整 serde 形状（2026-12-10 修复：此前手写
/// 只认 4 键、`reasoning` 硬置 None、回写也丢 `thinkingLevelMap`——缓存里
/// 的模型永远「无元数据」，草稿期思考菜单据此不裁剪 = 全档位，而默认模型
/// 名却已从同一份缓存解出：模型名对、档位错的不合理现象即此）。与
/// models-store.json 同形，旧版 4 键条目照常反序列化（缺键 = None）。
fn cache_load_from(path: &Path) -> CatalogCache {
    let Ok(value) = pi_link::config::read_json(path) else {
        return CatalogCache::default();
    };
    let models = value
        .get("models")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| serde_json::from_value::<ModelInfo>(m.clone()).ok())
                .filter(|m| !m.id.is_empty() && !m.provider.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let commands = value
        .get("commands")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    Some(SlashCommand {
                        name: c.get("name")?.as_str()?.to_string(),
                        description: c
                            .get("description")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    CatalogCache { models, commands }
}

/// 写缓存（原子写）；返回是否写入。
fn cache_save_to(path: &Path, cache: &CatalogCache) -> bool {
    // 完整 serde 形状落盘（reasoning / thinkingLevelMap / maxTokens / input /
    // cost 全带）——与 cache_load_from 的反序列化对称，缓存条目保真
    let models: Vec<serde_json::Value> = cache
        .models
        .iter()
        .map(|m| serde_json::to_value(m).unwrap_or(serde_json::Value::Null))
        .filter(|v| !v.is_null())
        .collect();
    let commands: Vec<serde_json::Value> = cache
        .commands
        .iter()
        .map(|c| serde_json::json!({ "name": c.name, "description": c.description }))
        .collect();
    let value = serde_json::json!({
        "version": 1,
        "fetchedAt": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        "models": models,
        "commands": commands,
    });
    let _ = pi_link::paths::ensure_dir();
    pi_link::config::write_json(path, &value).is_ok()
}

/// 读自有缓存（无文件/坏文件 → 空）。
pub(crate) fn read_cache() -> CatalogCache {
    match pi_link::paths::catalog_cache_file() {
        Some(p) => cache_load_from(&p),
        None => CatalogCache::default(),
    }
}

/// 回写自有缓存（会话进程的 RPC 答复 / 启动 sweep 拉取到位时调用）。
pub(crate) fn write_cache(models: &[ModelInfo], commands: &[SlashCommand]) -> bool {
    let Some(path) = pi_link::paths::catalog_cache_file() else {
        return false;
    };
    cache_save_to(
        &path,
        &CatalogCache {
            models: models.to_vec(),
            commands: commands.to_vec(),
        },
    )
}

/// 装载一个项目的技能表（纯磁盘读）。设置页开关写盘后也要现读一遍——
/// `ProjectCtx` 是启动缓存，拿它当写后回读源就是「开关点了没反应」。
pub(crate) fn load_skills(cwd: &Path) -> Vec<pi_link::skills::SkillEntry> {
    let agent_dir = pi_link::config::agent_dir();
    let settings_value = pi_link::config::read_json(&pi_link::config::settings_path())
        .unwrap_or(serde_json::json!({}));
    let home_agents = agent_dir
        .parent()
        .map(|p| p.join("..").join(".agents").join("skills"))
        // dunce：剥掉 std canonicalize 在 Windows 必带的 \\?\ verbatim 前缀，
        // 否则会顺着 SkillEntry.path 漏进技能面板显示（Zed 同款处理）。
        .map(|p| dunce::canonicalize(&p).unwrap_or(p))
        .unwrap_or_else(|| agent_dir.clone());
    pi_link::skills::discover_skills(cwd, &agent_dir, &home_agents, &settings_value)
}

/// 装载一个项目的上下文（纯磁盘读；启动集合内逐项目跑，切项目未命中时现算）。
pub(crate) fn load_project(cwd: &Path) -> ProjectCtx {
    let project_settings = pi_link::config::project_settings_path(cwd);
    let skills = load_skills(cwd);
    let skill_commands = pi_link::catalog::skill_commands(&skills);
    ProjectCtx {
        project_scope: pi_link::config::read_enabled_models(&project_settings)
            .unwrap_or_else(|_| None)
            .is_some(),
        packages: pi_link::config::read_packages(&project_settings).unwrap_or_default(),
        skills,
        skill_commands,
    }
}

/// 把 RPC 答到的清单并进全局态（进程答案只做覆盖）：返回是否有变化。
pub(crate) fn merge_models(globals: &mut Globals, rpc: &[ModelInfo]) -> bool {
    let mut merged = rpc.to_vec();
    merged.extend(globals.models.iter().cloned());
    let deduped = pi_link::catalog::dedupe(merged);
    let changed = deduped.len() != globals.models.len()
        || deduped.iter().zip(globals.models.iter()).any(|(a, b)| {
            a.provider != b.provider
                || a.id != b.id
                || a.name != b.name
                || a.context_window != b.context_window
        });
    globals.models = deduped;
    changed
}

/// sweep 收敛会**整商摘掉**的商（扩展商桶里有条目、答复一条没带、无内置表/
/// 账本佐证）。调用方据此清它们的磁盘残留——pi `models-store.json` 的远端
/// 目录缓存：pi 不会自己删已消失的商，磁盘源每次启动又把它捞回内存，再被
/// 任意一次回写塞回缓存（幽灵商复活循环，2026-12-22 llm7 实测）。
/// **先于 [`replace_ext_provider_entries`] 调用**（那之后条目已没了）。
pub(crate) fn ext_ghost_providers(
    globals: &Globals,
    sweep: &[ModelInfo],
    registry_providers: &std::collections::HashSet<String>,
    models_json_providers: &std::collections::HashSet<String>,
) -> Vec<String> {
    let backed = |p: &str| registry_providers.contains(p) || models_json_providers.contains(p);
    let sweep_providers: std::collections::HashSet<&str> =
        sweep.iter().map(|m| m.provider.as_str()).collect();
    let mut out: Vec<String> = globals
        .models
        .iter()
        .map(|m| m.provider.clone())
        .filter(|p| !backed(p) && !sweep_providers.contains(p.as_str()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// 启动期扩展目录 sweep 的替换语义（替代 2026-12-10 废除的 `purge_ghosts`）。
///
/// sweep 进程（挂全部启用全局包的隐藏 pi 进程）的答复是扩展商条目的**全量
/// 真值**——它装载了全部启用包，是唯一有资格说"哪些扩展商该存在"的目击者：
/// 「不在静态注册表 ∧ 不在 models.json」的商（= 扩展商桶，含已停用/卸载
/// 包的残留、已从 models.json 删除的幽灵测试商）按答复快照收敛，答复没
/// 带来的删除；有磁盘/注册表佐证的商（自定义商、内置商）sweep 无权动。
/// 答复条目再经 [`merge_models`] 并入（值优先语义同 RPC 答复）。
/// 返回是否有变化。失败安全由调用方保证：sweep 进程起不来/超时时不调本函数
/// （宁旧勿误删）。
pub(crate) fn replace_ext_provider_entries(
    globals: &mut Globals,
    sweep: &[ModelInfo],
    registry_providers: &std::collections::HashSet<String>,
    models_json_providers: &std::collections::HashSet<String>,
) -> bool {
    let backed = |p: &str| registry_providers.contains(p) || models_json_providers.contains(p);
    // 扩展商收敛到条目级（provider+id）：答复快照就是该商在 pi 处的目录全量，
    // 同商内答复没带来的旧条目（下架模型）同轮删除；保留的条目由
    // merge_models 以 sweep 值覆盖更新（同键答案优先）
    let sweep_keys: std::collections::HashSet<(&str, &str)> = sweep
        .iter()
        .map(|m| (m.provider.as_str(), m.id.as_str()))
        .collect();
    let before = globals.models.len();
    globals.models.retain(|m| {
        backed(&m.provider) || sweep_keys.contains(&(m.provider.as_str(), m.id.as_str()))
    });
    let purged = globals.models.len() != before;
    let merged = merge_models(globals, sweep);
    purged || merged
}

/// 把 RPC 答到的扩展命令并进全局命令清单（`skill:` 前缀不入全局，skill 走磁盘
/// 派生）：返回是否有变化。
pub(crate) fn merge_commands(globals: &mut Globals, rpc: &[SlashCommand]) -> bool {
    let mut changed = false;
    for c in rpc.iter().filter(|c| !c.name.starts_with("skill:")) {
        if !globals.commands.iter().any(|g| g.name == c.name) {
            globals.commands.push(c.clone());
            changed = true;
        }
    }
    changed
}

/// 缓存装载按 name 收敛，保留首个出现者、不打乱顺序。旧版回写曾无去重，
/// 把基础命令刷成百余份同名条目并随装载/回写永久固化；已卸载扩展的命令
/// 条目也会这样僵尸常驻（真机 2026-12-06：pi-notify.ts 已删，`/` 菜单仍
/// 出 notify）。
fn dedupe_commands(commands: Vec<SlashCommand>) -> Vec<SlashCommand> {
    let mut seen = std::collections::HashSet::new();
    let mut out = commands;
    out.retain(|c| seen.insert(c.name.clone()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_models_keeps_union_with_priority_to_rpc() {
        let mut g = Globals {
            models: vec![ModelInfo {
                id: "x".into(),
                name: "disk".into(),
                provider: "p".into(),
                context_window: None,
                max_tokens: None,
                reasoning: None,
                thinking_level_map: None,
                input: None,
                cost: None,
            }],
            ..Default::default()
        };
        let rpc = vec![
            ModelInfo {
                id: "x".into(),
                name: "rpc".into(),
                provider: "p".into(),
                context_window: Some(9),
                max_tokens: None,
                reasoning: None,
                thinking_level_map: None,
                input: None,
                cost: None,
            },
            ModelInfo {
                id: "y".into(),
                name: "rpc2".into(),
                provider: "p".into(),
                context_window: None,
                max_tokens: None,
                reasoning: None,
                thinking_level_map: None,
                input: None,
                cost: None,
            },
        ];
        assert!(merge_models(&mut g, &rpc));
        assert_eq!(g.models.len(), 2);
        assert_eq!(g.models[0].name, "rpc", "RPC 答案优先");
        assert_eq!(g.models[1].id, "y");
    }

    #[test]
    fn replace_ext_entries_sweep_reply_is_whole_truth() {
        let mk = |provider: &str, id: &str| ModelInfo {
            id: id.into(),
            name: id.into(),
            provider: provider.into(),
            context_window: None,
            max_tokens: None,
            reasoning: None,
            thinking_level_map: None,
            input: None,
            cost: None,
        };
        let registry: std::collections::HashSet<String> =
            ["deepseek".to_string()].into_iter().collect();
        let models_json: std::collections::HashSet<String> =
            ["dds".to_string()].into_iter().collect();
        // 缓存种子：ds/glm = 已从 models.json 删掉的测试商（幽灵，0.3.2 回归
        // 场景）；freeflow = 扩展商（旧快照，含已下架模型）；dds/deepseek 有
        // 磁盘/注册表佐证，sweep 无权动
        let mut g = Globals {
            models: vec![
                mk("ds", "deepseek-flash"),
                mk("glm", "glm-5.3"),
                mk("dds", "glm-5.3-flash"),
                mk("deepseek", "deepseek-chat"),
                mk("freeflow", "free-pro"),
                mk("freeflow", "free-stale"),
            ],
            ..Default::default()
        };
        // sweep 进程（挂全部启用包）答复：freeflow 只剩 free-pro，另带新商 mimo
        let sweep = vec![mk("freeflow", "free-pro"), mk("mimo", "mimo-flash")];

        assert!(replace_ext_provider_entries(
            &mut g,
            &sweep,
            &registry,
            &models_json
        ));
        let mut keys: Vec<String> = g
            .models
            .iter()
            .map(|m| format!("{}/{}", m.provider, m.id))
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "dds/glm-5.3-flash",      // models.json 商原样
                "deepseek/deepseek-chat", // 注册表商原样
                "freeflow/free-pro",      // 答复保留
                "mimo/mimo-flash",        // 答复新增
            ],
            "幽灵 + 停用残留清除，答复快照收敛，佐证商不动"
        );
        // 收敛后再跑一次无变化
        assert!(!replace_ext_provider_entries(
            &mut g,
            &sweep,
            &registry,
            &models_json
        ));
    }

    /// 幽灵商名单：只收「扩展商桶里有、答复一条没带」的商；答复还带着的
    /// （同商只是下架了几个模型）与有佐证的不算。空答复把整个扩展商桶都算上。
    #[test]
    fn ext_ghost_providers_lists_only_unbacked_fully_dropped() {
        let mk = |provider: &str, id: &str| ModelInfo {
            id: id.into(),
            name: id.into(),
            provider: provider.into(),
            context_window: None,
            max_tokens: None,
            reasoning: None,
            thinking_level_map: None,
            input: None,
            cost: None,
        };
        let registry: std::collections::HashSet<String> =
            ["deepseek".to_string()].into_iter().collect();
        let models_json: std::collections::HashSet<String> =
            ["dds".to_string()].into_iter().collect();
        let mut g = Globals {
            models: vec![
                mk("llm7", "default"),
                mk("llm7", "fast"),
                mk("freeflow", "free-pro"),
                mk("freeflow", "free-stale"),
                mk("dds", "glm-5.3-flash"),
                mk("deepseek", "deepseek-chat"),
            ],
            ..Default::default()
        };
        let sweep = vec![mk("freeflow", "free-pro")];
        assert_eq!(
            ext_ghost_providers(&g, &sweep, &registry, &models_json),
            vec!["llm7".to_string()]
        );
        assert_eq!(
            ext_ghost_providers(&g, &[], &registry, &models_json),
            vec!["freeflow".to_string(), "llm7".to_string()]
        );
    }

    #[test]
    fn replace_ext_entries_empty_reply_purges_ext_bucket() {
        let mk = |provider: &str, id: &str| ModelInfo {
            id: id.into(),
            name: id.into(),
            provider: provider.into(),
            context_window: None,
            max_tokens: None,
            reasoning: None,
            thinking_level_map: None,
            input: None,
            cost: None,
        };
        let registry: std::collections::HashSet<String> =
            ["anthropic".to_string()].into_iter().collect();
        // 全部扩展包停用后 sweep 答复为空：扩展商桶清空，注册表商不动
        let mut g = Globals {
            models: vec![mk("freeflow", "free-pro"), mk("anthropic", "claude-x")],
            ..Default::default()
        };
        assert!(replace_ext_provider_entries(
            &mut g,
            &[],
            &registry,
            &std::collections::HashSet::new()
        ));
        assert_eq!(g.models.len(), 1);
        assert_eq!(g.models[0].provider, "anthropic");
    }

    #[test]
    fn merge_commands_skips_skill_prefix() {
        let mut g = Globals::default();
        let rpc = vec![
            SlashCommand {
                name: "skill:image-gen".into(),
                description: "s".into(),
            },
            SlashCommand {
                name: "notify".into(),
                description: "n".into(),
            },
        ];
        assert!(merge_commands(&mut g, &rpc));
        assert_eq!(g.commands.len(), 1);
        assert_eq!(g.commands[0].name, "notify");
        // 幂等
        assert!(!merge_commands(&mut g, &rpc));
    }

    fn tmp_cache_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!(
                "pi-flash-cache-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .subsec_nanos()
            ))
            .join("catalog-cache.json")
    }

    #[test]
    fn dedupe_commands_keeps_first_and_order() {
        let mk = |name: &str| SlashCommand {
            name: name.into(),
            description: "d".into(),
        };
        let out = dedupe_commands(vec![
            mk("mcp"),
            mk("compact"),
            mk("mcp"),
            mk("usage"),
            mk("compact"),
        ]);
        let names: Vec<_> = out.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            ["mcp", "compact", "usage"],
            "同名保留首个、相对顺序不变"
        );
    }

    #[test]
    fn cache_roundtrip_keeps_models_and_commands() {
        let path = tmp_cache_path("roundtrip");
        let cache = CatalogCache {
            models: vec![ModelInfo {
                id: "m1".into(),
                name: "Model One".into(),
                provider: "p".into(),
                context_window: Some(1234),
                max_tokens: None,
                reasoning: None,
                thinking_level_map: None,
                input: None,
                // 042-2：ModelInfo 增带价格四键（Option，测试用 None）
                cost: None,
            }],
            commands: vec![SlashCommand {
                name: "notify".into(),
                description: "d".into(),
            }],
        };
        assert!(cache_save_to(&path, &cache));
        let back = cache_load_from(&path);
        assert_eq!(back.models.len(), 1);
        assert_eq!(back.models[0].name, "Model One");
        assert_eq!(back.models[0].context_window, Some(1234));
        assert_eq!(back.commands.len(), 1);
        assert_eq!(back.commands[0].name, "notify");
        // 缺文件 → 空缓存（不 panic）
        let missing = cache_load_from(&path.with_file_name("nope.json"));
        assert!(missing.models.is_empty() && missing.commands.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// 2026-12-10（用户实测「打开还是一样」）：缓存里的旧 4 键条目不得遮蔽
    /// 磁盘同键真值——此前 `cache.models` 在前 + `dedupe` 保留首次，存量缓存
    /// 永不升级，草稿期思考菜单恒全档。
    #[test]
    fn union_catalog_lets_disk_win_on_key_collision() {
        let key = |m: &ModelInfo| format!("{}/{}", m.provider, m.id);
        let cache: Vec<ModelInfo> = serde_json::from_value(serde_json::json!([
            {"provider":"zai","id":"glm-5.3-flash","name":"GLM-5.3-Flash","contextWindow":1000000},
            {"provider":"inline-x","id":"only-in-cache","name":"Inline","contextWindow":200000},
            {"provider":"inline-x","id":"only-in-cache","name":"Inline","contextWindow":200000},
        ]))
        .unwrap();
        let disk: Vec<ModelInfo> = serde_json::from_value(serde_json::json!([
            {"provider":"zai","id":"glm-5.3-flash","name":"GLM-5.3-Flash","contextWindow":1000000,
             "reasoning":true,
             "thinkingLevelMap":{"off":null,"minimal":null,"low":"low","medium":null,"high":"high","xhigh":null,"max":"max"}},
            {"provider":"disk-only","id":"d1","name":"Disk","contextWindow":1000},
        ]))
        .unwrap();

        let out = union_catalog(cache, disk);

        // 序：缓存序保持（去重）+ 磁盘独有追加；集合与旧实现一致
        let keys: Vec<String> = out.iter().map(key).collect();
        assert_eq!(
            keys,
            [
                "zai/glm-5.3-flash",
                "inline-x/only-in-cache",
                "disk-only/d1"
            ]
        );
        // 碰撞条目换成磁盘真值：思考档按真值裁剪（而非缓存旧条目的全档）
        let allowed = pi_link::protocol::supported_thinking_levels(Some(&out[0]));
        assert_eq!(allowed, vec!["low", "high", "max"]);
        assert_eq!(out[0].reasoning, Some(true));
        // 缓存独有条目原样保留（包内联 provider 不丢）
        assert_eq!(out[1].context_window, Some(200_000));
        assert_eq!(out[1].reasoning, None);
    }

    /// 2026-12-10：缓存 round-trip 必须保真 reasoning / thinkingLevelMap——
    /// 丢字段的后果是草稿期思考菜单按「无元数据」不裁剪（全档位）。
    #[test]
    fn cache_roundtrip_keeps_thinking_metadata() {
        let path = tmp_cache_path("thinking-meta");
        let mut map = std::collections::BTreeMap::new();
        map.insert("minimal".to_string(), None);
        map.insert("high".to_string(), Some("high".to_string()));
        map.insert("max".to_string(), Some("max".to_string()));
        let cache = CatalogCache {
            models: vec![ModelInfo {
                id: "ds-flash".into(),
                name: "DeepSeek Flash".into(),
                provider: "deepseek".into(),
                context_window: Some(1_000_000),
                max_tokens: Some(384_000),
                reasoning: Some(true),
                thinking_level_map: Some(map),
                input: Some(vec!["text".into(), "image".into()]),
                cost: Some(pi_link::protocol::CostInfo {
                    input: Some(0.3),
                    output: Some(1.2),
                    cache_read: None,
                    cache_write: None,
                }),
            }],
            commands: vec![],
        };
        assert!(cache_save_to(&path, &cache));
        let back = cache_load_from(&path);
        assert_eq!(back.models.len(), 1);
        let m = &back.models[0];
        assert_eq!(m.reasoning, Some(true), "reasoning 必须保真");
        assert_eq!(m.max_tokens, Some(384_000));
        assert_eq!(
            m.input.as_deref(),
            Some(&["text".to_string(), "image".to_string()][..])
        );
        assert!(m.cost.is_some(), "价格四键必须保真");
        assert_eq!(m.thinking_level_map.as_ref().map(|x| x.len()), Some(3));
        // 消费端口径：裁剪结果与磁盘源一致（minimal 隐藏、xhigh 需显式映射）
        let allowed = pi_link::protocol::supported_thinking_levels(Some(m));
        assert_eq!(allowed, vec!["off", "low", "medium", "high", "max"]);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// 旧版 4 键条目（无 reasoning/thinkingLevelMap）照常读入，缺键 = None
    /// = 全档位不裁剪，升级不破存量缓存。
    #[test]
    fn cache_load_accepts_legacy_four_key_entries() {
        let path = tmp_cache_path("legacy-keys");
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        std::fs::write(
            &path,
            r#"{"version":1,"models":[{"provider":"openai","id":"gpt-4.1","name":"GPT-4.1","contextWindow":1047576}],"commands":[]}"#,
        )
        .unwrap();
        let back = cache_load_from(&path);
        assert_eq!(back.models.len(), 1);
        assert_eq!(back.models[0].reasoning, None);
        assert_eq!(back.models[0].thinking_level_map, None);
        assert_eq!(back.models[0].context_window, Some(1047576));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
