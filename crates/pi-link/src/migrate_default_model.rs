//! 042-3 一次性迁移：默认模型双账本合一。
//!
//! | 旧（PF 自有账本） | 新（pi 原生，唯一真相源） |
//! |---|---|
//! | `~/.pi-flash/app-settings.json` 的 `models.default_provider/default_model`（v2 section）与同名 v1 平铺键 | `~/.pi/agent/settings.json` 的 `defaultProvider/defaultModel` |
//!
//! 优先级：**PF 星标恒胜**——pi settings.json 已有默认时也以星标覆盖（042
//! 口径里星标 = 全局唯一默认，是 PF 侧更明确的意图；settings.json 旧值多来
//! 自 pi-web 时代）。星标只齐一键 = 未设置默认，不迁移（同 042 口径）。
//!
//! 幂等：迁完即从 app-settings.json 剥离 `models` section + v1 平铺键，之后
//! 本函数恒空跑。settings.json 写失败则不剥离（下次启动重试）；无星标时只
//! 剥离残键。启动顺序保证无竞态：`startup::boot()` 在 pf-context hub 接管
//! app-settings.json 之前调用（001-S2 单写者随后以盘面为准重读）。

use serde_json::Value;

use crate::config;
use crate::paths;

/// 跑一遍迁移，返回可展示的摘要行（空 = 什么都没做）。
pub fn run() -> Vec<String> {
    match paths::dir() {
        Some(dir) => run_at(&dir.join("app-settings.json"), &config::settings_path()),
        None => Vec::new(),
    }
}

/// 可注入路径的迁移本体（测试用）。
pub fn run_at(pf_settings: &std::path::Path, pi_settings: &std::path::Path) -> Vec<String> {
    let mut log = Vec::new();
    let Ok(text) = std::fs::read_to_string(pf_settings) else {
        return log;
    };
    let Ok(mut doc) = config::parse_lenient(&text) else {
        return log;
    };
    let Some(obj) = doc.as_object_mut() else {
        return log;
    };

    // 星标读取：v2 section 优先，v1 平铺键兜底（两键齐才生效）
    let two_str_keys = |m: &serde_json::Map<String, Value>, k1: &str, k2: &str| {
        let a = m.get(k1).and_then(Value::as_str);
        let b = m.get(k2).and_then(Value::as_str);
        match (a, b) {
            (Some(a), Some(b)) => Some((a.to_string(), b.to_string())),
            _ => None,
        }
    };
    let star = obj
        .get("models")
        .and_then(Value::as_object)
        .and_then(|m| two_str_keys(m, "default_provider", "default_model"))
        .or_else(|| two_str_keys(obj, "default_provider", "default_model"));

    if let Some((p, d)) = star {
        match config::write_default_model(pi_settings, Some((&p, &d))) {
            Ok(()) => log.push(format!("default model → {p}/{d} (pi settings.json)")),
            // 写失败不剥离，下次启动重试（星标留在 app-settings 兜底）
            Err(e) => {
                log.push(format!("default model migration deferred: {e}"));
                return log;
            }
        }
    }

    // 剥离旧存放（models section + v1 平铺键）；无星标时也清残键
    if obj.contains_key("models")
        || obj.contains_key("default_provider")
        || obj.contains_key("default_model")
    {
        obj.remove("models");
        obj.remove("default_provider");
        obj.remove("default_model");
        match config::write_json(pf_settings, &doc) {
            Ok(()) => log.push("app-settings.json models 键已剥离".into()),
            Err(e) => log.push(format!("app-settings.json 剥离失败（下次重试）: {e}")),
        }
    }
    log
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pf-mig-dm-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &std::path::Path, v: &Value) {
        std::fs::write(path, serde_json::to_string_pretty(v).unwrap()).unwrap();
    }

    fn read_file(path: &std::path::Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn v2_section_migrates_and_strips() {
        let dir = tmp("v2");
        let pf = dir.join("app-settings.json");
        let pi = dir.join("settings.json");
        write_file(
            &pf,
            &json!({
                "version": 2,
                "theme": "mist",
                "models": { "default_provider": "deepseek", "default_model": "deepseek-chat" },
            }),
        );
        write_file(&pi, &json!({ "enabledModels": ["deepseek/*"] }));
        let log = run_at(&pf, &pi);
        assert!(log.len() >= 2, "迁移动作要留痕: {log:?}");
        let settings = read_file(&pi);
        assert_eq!(settings["defaultProvider"], "deepseek");
        assert_eq!(settings["defaultModel"], "deepseek-chat");
        assert_eq!(
            settings["enabledModels"],
            json!(["deepseek/*"]),
            "其余键不动"
        );
        let doc = read_file(&pf);
        assert!(!doc.as_object().unwrap().contains_key("models"));
        assert_eq!(doc["theme"], "mist", "其余键不动");
        // 幂等：二次运行零动作
        assert!(run_at(&pf, &pi).is_empty());
    }

    #[test]
    fn v1_flat_keys_migrate_too() {
        let dir = tmp("v1");
        let pf = dir.join("app-settings.json");
        let pi = dir.join("settings.json");
        write_file(
            &pf,
            &json!({ "default_provider": "zai", "default_model": "glm-5.3-flash" }),
        );
        let log = run_at(&pf, &pi);
        assert_eq!(log.len(), 2, "写 settings + 剥离: {log:?}");
        let settings = read_file(&pi);
        assert_eq!(settings["defaultProvider"], "zai");
        assert_eq!(settings["defaultModel"], "glm-5.3-flash");
        assert!(run_at(&pf, &pi).is_empty());
    }

    #[test]
    fn star_wins_over_existing_pi_default() {
        let dir = tmp("star-win");
        let pf = dir.join("app-settings.json");
        let pi = dir.join("settings.json");
        write_file(
            &pf,
            &json!({ "models": { "default_provider": "openai", "default_model": "gpt-5" } }),
        );
        write_file(
            &pi,
            &json!({ "defaultProvider": "anthropic", "defaultModel": "claude-x" }),
        );
        run_at(&pf, &pi);
        let settings = read_file(&pi);
        assert_eq!(settings["defaultProvider"], "openai", "星标恒胜");
        assert_eq!(settings["defaultModel"], "gpt-5");
    }

    #[test]
    fn half_set_star_is_ignored_but_stripped() {
        let dir = tmp("half");
        let pf = dir.join("app-settings.json");
        let pi = dir.join("settings.json");
        write_file(
            &pf,
            &json!({ "models": { "default_provider": "deepseek" }, "sound": true }),
        );
        let log = run_at(&pf, &pi);
        assert_eq!(log.len(), 1, "只剥离不迁移: {log:?}");
        // pi settings.json 未存在 = 不创建（无迁移就无写入）
        assert!(
            !pi.exists()
                || !read_file(&pi)
                    .as_object()
                    .unwrap()
                    .contains_key("defaultProvider"),
            "一键不齐 = 未设置默认，不迁移"
        );
        assert!(!read_file(&pf).as_object().unwrap().contains_key("models"));
    }

    #[test]
    fn no_star_no_residue_is_noop() {
        let dir = tmp("noop");
        let pf = dir.join("app-settings.json");
        let pi = dir.join("settings.json");
        write_file(&pf, &json!({ "theme": "rose" }));
        write_file(
            &pi,
            &json!({ "defaultProvider": "keep", "defaultModel": "me" }),
        );
        assert!(run_at(&pf, &pi).is_empty(), "无星标无残键 = 空跑");
        assert_eq!(read_file(&pi)["defaultProvider"], "keep", "pi 已有默认不动");
    }
}
