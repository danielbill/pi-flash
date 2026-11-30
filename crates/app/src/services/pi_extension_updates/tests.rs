//! pi_extension_updates 测试（itlq.9 自 pi_extension_updates.rs 外移，纯结构搬移）。

use super::*;

const DOC: &str = r#"{
    "name": "pi-mcp-adapter",
    "dist-tags": { "latest": "7.0.0", "beta": "8.0.0-beta.1" },
    "versions": { "5.3.2": {}, "6.0.0": {}, "7.0.0": {}, "8.0.0-beta.1": {} }
}"#;

fn doc() -> serde_json::Value {
    serde_json::from_str(DOC).unwrap()
}

fn v(s: &str) -> semver::Version {
    semver::Version::parse(s).unwrap()
}

/// 无范围 → dist-tags.latest（不得被 8.0.0-beta.1 抢先）
#[test]
fn latest_uses_dist_tag_not_max_key() {
    assert_eq!(latest_from_registry(&doc(), None).unwrap(), v("7.0.0"));
}

/// 范围命中 latest → 直接用 latest
#[test]
fn range_hits_latest() {
    assert_eq!(
        latest_from_registry(&doc(), Some("^7.0.0")).unwrap(),
        v("7.0.0")
    );
}

/// 范围不命中 latest → versions 里 maxSatisfying（^5 → 5.3.2）
#[test]
fn range_falls_back_to_max_satisfying() {
    assert_eq!(
        latest_from_registry(&doc(), Some("^5.3.0")).unwrap(),
        v("5.3.2")
    );
}

/// dist-tag 名当 want（npm:pkg@beta）→ 查 dist-tags.beta
#[test]
fn dist_tag_name_resolves() {
    assert_eq!(
        latest_from_registry(&doc(), Some("beta")).unwrap(),
        v("8.0.0-beta.1")
    );
}

/// 缺 latest / 缺该 dist-tag / 范围无解 → error（不静默当已是最新）
#[test]
fn missing_targets_are_errors() {
    let empty: serde_json::Value = serde_json::from_str("{}").unwrap();
    assert!(latest_from_registry(&empty, None).is_err());
    assert!(latest_from_registry(&doc(), Some("next")).is_err());
    assert!(latest_from_registry(&doc(), Some("^9.0.0")).is_err());
}

// ---------------------------------------------------------------------------
// 082 v3：registry base 同源解析（检测 ↔ 执行 npm 对齐，根因：npmmirror 滞后
// 时「提示→更新成功→提示又回来」永动）
// ---------------------------------------------------------------------------

/// PF 显式覆盖 > npm 环境变量 > 项目 .npmrc > 用户 .npmrc
#[test]
fn registry_precedence_order() {
    let r = |pf: Option<&str>, env: Option<&str>, proj: Option<&str>, user: Option<&str>| {
        resolve_registry_from(
            pf.map(str::to_string),
            env.map(str::to_string),
            proj.map(str::to_string),
            user.map(str::to_string),
        )
    };
    let npmjs = "https://registry.npmjs.org";
    let mirror = "https://registry.npmmirror.com";
    // 全缺省 → npmjs
    assert_eq!(r(None, None, None, None), npmjs);
    // 单独存在各归各位
    assert_eq!(r(Some(mirror), None, None, None), mirror);
    assert_eq!(r(None, Some(mirror), None, None), mirror);
    assert_eq!(r(None, None, Some(mirror), None), mirror);
    assert_eq!(r(None, None, None, Some(mirror)), mirror);
    // 同存时高优先级胜
    assert_eq!(
        r(Some(npmjs), Some(mirror), Some(mirror), Some(mirror)),
        npmjs
    );
    assert_eq!(r(None, Some(npmjs), Some(mirror), Some(mirror)), npmjs);
    assert_eq!(r(None, None, Some(npmjs), Some(mirror)), npmjs);
}

/// 非法值（非 http(s) / 空串）不算命中，落下一级
#[test]
fn registry_invalid_values_fall_through() {
    let mirror = "https://registry.npmmirror.com";
    assert_eq!(
        resolve_registry_from(None, Some("".into()), Some(mirror.into()), None),
        mirror
    );
    assert_eq!(
        resolve_registry_from(None, Some("npm".into()), None, Some(mirror.into())),
        mirror
    );
}

/// 末尾 `/` 剪掉（拼接 URL 前统一形状）
#[test]
fn registry_trailing_slash_trimmed() {
    assert_eq!(
        resolve_registry_from(
            Some("https://registry.npmmirror.com/".into()),
            None,
            None,
            None
        ),
        "https://registry.npmmirror.com"
    );
}

/// .npmrc 解析：注释跳过、末条生效（ini 覆盖）、scoped 专属不取
#[test]
fn npmrc_pick_rules() {
    assert_eq!(
        npmrc_pick("registry=https://registry.npmmirror.com\n"),
        Some("https://registry.npmmirror.com".into())
    );
    // 注释 + 空行 + 首行 BOM
    assert_eq!(
        npmrc_pick("\u{feff}; comment\n# c2\n\nregistry=https://a.example\n"),
        Some("https://a.example".into())
    );
    // 末条生效
    assert_eq!(
        npmrc_pick("registry=https://old.example\nregistry=https://new.example\n"),
        Some("https://new.example".into())
    );
    // scoped 专属 registry 不是默认源；无 registry → None
    assert_eq!(npmrc_pick("@scope:registry=https://scoped.example\n"), None);
    assert_eq!(npmrc_pick("foo=bar\n"), None);
    // 键值带空格
    assert_eq!(
        npmrc_pick("registry = https://spaced.example \n"),
        Some("https://spaced.example".into())
    );
}

/// scoped 来源解析出包名（registry 路径要用）+ 版本范围
#[test]
fn parse_scoped_source_keeps_name() {
    let npm = parse_npm_source("npm:@scope/pkg@^1.2.3").unwrap();
    assert_eq!(npm.name, "@scope/pkg");
    assert_eq!(npm.version.as_deref(), Some("^1.2.3"));
    let bare = parse_npm_source("npm:pi-web-access").unwrap();
    assert_eq!(bare.name, "pi-web-access");
    assert!(bare.version.is_none());
}

/// registry URL 里 scoped 包的 `/` 要编码（name → 路径段）
#[test]
fn scoped_name_encoding() {
    assert_eq!("@scope/pkg".replace('/', "%2F"), "@scope%2Fpkg");
}

// ---------------------------------------------------------------------------
// 082 v2 混排：pf_update_rows 纯推导（台账 × 索引）
// ---------------------------------------------------------------------------

use pi_link::pf_plugins::{LedgerEntry, MarketIndex};

fn ledger(name: &str, version: &str, disabled: bool) -> LedgerEntry {
    LedgerEntry {
        name: name.to_string(),
        version: version.to_string(),
        integrity: String::new(),
        installed_at: String::new(),
        source: "market".to_string(),
        disabled,
    }
}

fn index(json: &str) -> MarketIndex {
    MarketIndex::parse(json).unwrap()
}

const IX: &str = r#"{
    "packages": [
        { "name": "@pi-flash-plugins/sample-ext", "version": "1.3.0", "integrity": "sha512-x",
          "display": { "zh": "示例扩展", "en": "Sample Ext" } },
        { "name": "@pi-flash-plugins/same-ver", "version": "2.0.0", "integrity": "sha512-x",
          "display": { "zh": "同版插件", "en": "" } },
        { "name": "@pi-flash-plugins/older-ix", "version": "0.9.0", "integrity": "sha512-x",
          "display": { "zh": "索引更旧", "en": "" } },
        { "name": "@pi-flash-plugins/no-zh", "version": "3.0.0", "integrity": "sha512-x",
          "display": { "zh": "", "en": "No zh" } }
    ]
}"#;

/// 索引版本更高 → 行；前缀 `Pi-Flash · ` + 索引 zh 名
#[test]
fn pf_rows_updatable_with_prefix() {
    let lg = vec![ledger("@pi-flash-plugins/sample-ext", "1.2.0", false)];
    let rows = pf_update_rows(&lg, &index(IX));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "@pi-flash-plugins/sample-ext");
    assert_eq!(rows[0].display, "Pi-Flash · 示例扩展");
}

/// 同版 / 索引更旧 / 索引缺失（dev 侧载）→ 不出行
#[test]
fn pf_rows_skip_non_updatable() {
    let lg = vec![
        ledger("@pi-flash-plugins/same-ver", "2.0.0", false),
        ledger("@pi-flash-plugins/older-ix", "1.0.0", false),
        ledger("@pi-flash-plugins/unindexed", "1.0.0", false),
    ];
    assert!(pf_update_rows(&lg, &index(IX)).is_empty());
}

/// 停用包照出行（与市场已装页检测口径一致）
#[test]
fn pf_rows_include_disabled() {
    let lg = vec![ledger("@pi-flash-plugins/sample-ext", "1.2.0", true)];
    assert_eq!(pf_update_rows(&lg, &index(IX)).len(), 1);
}

/// 索引 zh 名为空 → 回落包名（仍带前缀）
#[test]
fn pf_rows_display_falls_back_to_name() {
    let lg = vec![ledger("@pi-flash-plugins/no-zh", "2.0.0", false)];
    let rows = pf_update_rows(&lg, &index(IX));
    assert_eq!(rows[0].display, "Pi-Flash · @pi-flash-plugins/no-zh");
}

/// 混排口径：pi 行在前、PF 行恒排末尾——pf_rows 与 pi results 天然分列，
/// 卡片侧顺序拼接即满足；这里固化 pf_rows 与 pi available() 独立（n = 和）
#[test]
fn pf_rows_independent_of_pi_count() {
    let st = UpdatesState::default();
    assert_eq!(st.available(), 0);
    assert!(st.pf_rows.is_empty());
}

const IX_MINPF: &str = r#"{
    "packages": [
        { "name": "@pi-flash-plugins/needs-newer-pf", "version": "9.0.0", "integrity": "sha512-x",
          "min_pf": ">=99.0.0", "display": { "zh": "要新版PF", "en": "" } },
        { "name": "@pi-flash-plugins/ok-minpf", "version": "9.0.0", "integrity": "sha512-x",
          "min_pf": ">=0.2", "display": { "zh": "兼容本版", "en": "" } }
    ]
}"#;

/// 082 v2 定稿（2026-11-28）：新版 min_pf 不满足（要求的 PF 版本 > 当前
/// PF）不出提示行——提示了也装不上；min_pf 满足的同版照常出
#[test]
fn pf_rows_require_min_pf_satisfied() {
    let lg = vec![
        ledger("@pi-flash-plugins/needs-newer-pf", "1.0.0", false),
        ledger("@pi-flash-plugins/ok-minpf", "1.0.0", false),
    ];
    let rows = pf_update_rows(&lg, &index(IX_MINPF));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "@pi-flash-plugins/ok-minpf");
}

// ---------------------------------------------------------------------------
// compact_cli_err（082 v4：真因在 npm error 行，非末行）
// ---------------------------------------------------------------------------

/// EBADPLATFORM 实测样本（pi-agent-browser-native 0.9.49 弃 win32）：取
/// code 行 + notsup 行拼合，丢掉「A complete log」尾巴与 pi 末行总结
#[test]
fn compact_err_picks_npm_error_lines() {
    let e = "Updating user npm packages...\n\
             npm warn EBADENGINE Unsupported engine {\n\
             npm error code EBADPLATFORM\n\
             npm error notsup Unsupported platform for pi-agent-browser-native@0.9.49: \
             wanted {\"os\":\"darwin,linux,android\"} (current: {\"os\":\"win32\"})\n\
             npm error notsup Valid os: darwin,linux,android\n\
             npm error A complete log of this run can be found in: C:\\log\n\
             Error: npm install pi-agent-browser-native@latest --prefix X failed with code 1";
    let s = compact_cli_err(e);
    assert!(s.contains("EBADPLATFORM"), "got: {s}");
    assert!(s.contains("win32"), "got: {s}");
    assert!(!s.contains("complete log"), "got: {s}");
    assert!(!s.starts_with("Error: npm install"), "got: {s}");
}

/// 非 npm 输出（如 vendored pi not found）→ 最后一个非空行
#[test]
fn compact_err_falls_back_to_last_line() {
    assert_eq!(
        compact_cli_err("hint line\nvendored pi not found"),
        "vendored pi not found"
    );
    assert_eq!(compact_cli_err("   \n  "), "");
}

/// 超 240 字符截断（防状态栏撑爆）
#[test]
fn compact_err_truncates() {
    let long = "x".repeat(500);
    assert_eq!(compact_cli_err(&long).chars().count(), 240);
}

// ---------------------------------------------------------------------------
// os_compatible（082 v4.1：latest 平台不符 → 装不上的更新不提示）
// ---------------------------------------------------------------------------

/// 无字段 / 空数组 → 兼容（0.9.47 无 os 限制照常提示）
#[test]
fn os_compatible_when_unrestricted() {
    let platform = npm::npm_platform();
    assert!(npm::os_compatible(None, platform));
    let empty = serde_json::from_str::<serde_json::Value>("[]").unwrap();
    assert!(npm::os_compatible(Some(&empty), platform));
}

/// 实测样本：[darwin,linux,android] 在 win32 不兼容（EBADPLATFORM），在
/// darwin/linux/android 兼容
#[test]
fn os_compatible_matches_npm_ebadplatform() {
    let os = serde_json::json!(["darwin", "linux", "android"]);
    assert!(!npm::os_compatible(Some(&os), "win32"));
    assert!(npm::os_compatible(Some(&os), "darwin"));
    assert!(npm::os_compatible(Some(&os), "linux"));
    assert!(npm::os_compatible(Some(&os), "android"));
}

/// any / 否定条目（npm-install-checks 语义）：任一条目赞成即兼容
#[test]
fn os_compatible_any_and_negation() {
    let any = serde_json::json!(["any"]);
    assert!(npm::os_compatible(Some(&any), "win32"));
    let neg = serde_json::json!(["!win32"]);
    assert!(!npm::os_compatible(Some(&neg), "win32"));
    assert!(npm::os_compatible(Some(&neg), "darwin"));
    // 混合：正名赞成即兼容，全不赞成才不兼容
    let mixed = serde_json::json!(["darwin", "!win32"]);
    assert!(!npm::os_compatible(Some(&mixed), "win32"));
    assert!(npm::os_compatible(Some(&mixed), "darwin"));
    // 非字符串条目不投赞成票
    let junk = serde_json::json!([1, null]);
    assert!(!npm::os_compatible(Some(&junk), "win32"));
}

/// npm 平台名映射：与编译目标 OS 对应（win32/darwin 直映，其余同名）
#[test]
fn npm_platform_names_map() {
    let p = npm::npm_platform();
    match std::env::consts::OS {
        "windows" => assert_eq!(p, "win32"),
        "macos" => assert_eq!(p, "darwin"),
        other => assert_eq!(p, other),
    }
}
