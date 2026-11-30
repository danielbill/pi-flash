//! npm 侧探测原语（pi-web npm-source.ts / plugin-updates.ts 手写版，不用
//! 正则 crate）：来源串解析 / 实装版本读取 / registry 直连（替代 `npm view`
//! 子进程）。自 pi_extension_updates.rs 切出（itlq.9 超规拆分，纯结构搬移）。

use std::path::Path;
use std::time::Duration;

/// registry 直连超时（一个 GET，比子进程宽松没意义）。
pub(crate) const REGISTRY_TIMEOUT: Duration = Duration::from_secs(8);
const REGISTRY_DEFAULT: &str = "https://registry.npmjs.org";
const UA: &str = "pi-flash-updater";

pub(crate) struct NpmSource {
    /// 包名（registry 路径用；scoped 形如 `@scope/pkg`）
    pub(crate) name: String,
    pub(crate) version: Option<String>,
}

/// `npm:@scope/pkg@1.2.3` → spec=`@scope/pkg@1.2.3`，version=`1.2.3`。
/// pi-web parseNpmSource 正则 `^(@?[^@]+(?:\/[^@]+)?)(?:@(.+))?$` 的手写版。
pub(crate) fn parse_npm_source(source: &str) -> Option<NpmSource> {
    let spec = source.strip_prefix("npm:")?.trim();
    let name_end = match spec.strip_prefix('@') {
        // scoped：跳过 `@scope/`，版本 @ 从包名段之后找
        Some(rest) => match rest.find('/') {
            Some(i) => i + 2,
            None => spec.len(),
        },
        None => 0,
    };
    let (name, version) = match spec[name_end.min(spec.len())..].find('@') {
        Some(i) => (
            &spec[..name_end + i],
            Some(spec[name_end + i + 1..].to_string()),
        ),
        None => (spec, None),
    };
    (!name.is_empty()).then(|| NpmSource {
        name: name.to_string(),
        version,
    })
}

pub(crate) fn read_installed_version(dir: &Path) -> Result<semver::Version, String> {
    let text = std::fs::read_to_string(dir.join("package.json"))
        .map_err(|_| "not installed".to_string())?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("invalid package.json: {e}"))?;
    let raw = v
        .get("version")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "installed package has no version".to_string())?;
    semver::Version::parse(raw).map_err(|_| format!("invalid installed version {raw:?}"))
}

/// `.npmrc` 文本里挑裸 `registry=`（ini 形：`#`/`;` 整行注释、**末条生效**
/// 同 ini 覆盖语义；`@scope:registry=` 是 scoped 专属，不取）。纯文本、可测。
pub(crate) fn npmrc_pick(text: &str) -> Option<String> {
    let mut found = None;
    for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "registry" {
            found = Some(value.trim().to_string());
        }
    }
    found
}

/// 读单个 `.npmrc` 文件的裸 `registry=`。
fn npmrc_registry(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| npmrc_pick(&t))
}

/// registry base 解析（纯排序核心，可测）：顺序对齐执行侧 npm 的取源
/// ——PF 显式覆盖最优先，其次 npm 环境变量约定，再项目 `.npmrc`（npm 里
/// 项目级优先于用户级），最后用户 `~/.npmrc`；全缺省落 npmjs。非法值
/// （非 http(s)）不算命中，落下一级。
pub(crate) fn resolve_registry_from(
    pf_override: Option<String>,
    env_val: Option<String>,
    project: Option<String>,
    user: Option<String>,
) -> String {
    let valid = |s: Option<String>| -> Option<String> {
        let s = s?.trim().to_string();
        if !s.starts_with("https://") && !s.starts_with("http://") {
            return None;
        }
        Some(s.trim_end_matches('/').to_string()).filter(|s| !s.is_empty())
    };
    valid(pf_override)
        .or_else(|| valid(env_val))
        .or_else(|| valid(project))
        .or_else(|| valid(user))
        .unwrap_or_else(|| REGISTRY_DEFAULT.to_string())
}

/// 解析检测用的 registry base——**与执行侧（`pi update` → npm）取源同源**。
/// 082 v3（2026-11-29）：v2 检测恒打 npmjs、执行走用户 npm 配置源，两者
/// 分叉时（npmmirror 同步滞后）形成「提示 → 更新成功 → 提示又回来」永动。
/// 优先级：`PI_FLASH_NPM_REGISTRY` > `npm_config_registry`/`NPM_CONFIG_REGISTRY`
/// > `<cwd>/.npmrc` > `~/.npmrc` > 默认 npmjs。鉴权仍不解析（私有源 401 →
/// error → 不进 UI）。
pub(crate) fn resolve_registry_base(cwd: Option<&Path>) -> String {
    let env_val = std::env::var("npm_config_registry")
        .or_else(|_| std::env::var("NPM_CONFIG_REGISTRY"))
        .ok();
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .map(std::path::PathBuf::from);
    resolve_registry_from(
        std::env::var("PI_FLASH_NPM_REGISTRY").ok(),
        env_val,
        cwd.and_then(npmrc_registry),
        home.as_deref()
            .and_then(|h| npmrc_registry(&h.join(".npmrc"))),
    )
}

/// 拉取 registry 元数据（裁剪文档）：`GET <base>/<name>`，scoped 包把 `/`
/// 编成 `%2F`。base 由 [`resolve_registry_base`] 解析（与执行侧 npm 同源）。
pub(crate) fn registry_doc(
    base: &str,
    name: &str,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    let url = format!("{base}/{}", name.replace('/', "%2F"));
    // Accept 取 install-v1 裁剪文档（实测 pi-mcp-adapter 全文 115 KB，够用）
    let resp = ureq::AgentBuilder::new()
        .timeout(timeout)
        .build()
        .get(&url)
        .set("User-Agent", UA)
        .set("Accept", "application/vnd.npm.install-v1+json")
        .call()
        .map_err(|e| format!("{e}"))?;
    // ureq 2 的 into_string 返回 io::Result（与 call 的 ureq::Error 不同型）
    let text = resp.into_string().map_err(|e| format!("{e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("unexpected registry response: {e}"))
}

/// registry 文档 → 目标版本。`want` 的三种语义（对齐 `npm view <spec> version`）：
/// - `None`：`dist-tags.latest`（不拿全量 keys 取最大，否则预发布版会误报）；
/// - semver 范围（`^1.2.3`）：`dist-tags.latest` 命中则用，否则在 `versions`
///   里取满足范围的最大值（maxSatisfying）；
/// - 其它（`beta`/`next` 等 dist-tag）：直查 `dist-tags.<want>`。
/// 钉死精确版本已在 `check_one` 归 unsupported，不会走到这。
pub(crate) fn latest_from_registry(
    doc: &serde_json::Value,
    want: Option<&str>,
) -> Result<semver::Version, String> {
    let tag = |name: &str| -> Option<semver::Version> {
        doc.get("dist-tags")
            .and_then(|t| t.get(name))
            .and_then(|v| v.as_str())
            .and_then(|s| semver::Version::parse(s).ok())
    };
    let Some(want) = want else {
        return tag("latest").ok_or_else(|| "registry has no dist-tags.latest".to_string());
    };
    match semver::VersionReq::parse(want) {
        Ok(req) => {
            if let Some(v) = tag("latest") {
                if req.matches(&v) {
                    return Ok(v);
                }
            }
            let mut best: Option<semver::Version> = None;
            if let Some(map) = doc.get("versions").and_then(|v| v.as_object()) {
                for key in map.keys() {
                    if let Ok(v) = semver::Version::parse(key) {
                        if req.matches(&v) && best.as_ref().map_or(true, |b| v > *b) {
                            best = Some(v);
                        }
                    }
                }
            }
            best.ok_or_else(|| format!("no published version matches {want}"))
        }
        // 不是范围 → 当 dist-tag 查（`npm:pkg@beta`）
        Err(_) => tag(want).ok_or_else(|| format!("registry has no dist-tag {want:?}")),
    }
}

// ---------------------------------------------------------------------------
// 平台过滤（082 v4.1）：latest 平台不符 → 装不上的更新不提示
// ---------------------------------------------------------------------------

/// npm 平台名（process.platform 口径，registry manifest `os` 字段同集）。
pub(crate) fn npm_platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other, // linux / android / freebsd … npm 同名
    }
}

/// manifest `os` 数组是否兼容当前平台（npm-install-checks check-platform
/// 手写版，语义逐条对齐实测 EBADPLATFORM 样本）：无字段/空数组 → 兼容；
/// 条目 `any` → 兼容；正名条目命中当前平台 → 兼容；`!x` 条目在当前平台
/// ≠ x 时兼容；**任一条目赞成即兼容**（如 `[darwin,linux,android]` 在
/// win32 无赞成 → 不兼容，npm 执行侧会 EBADPLATFORM）。
pub(crate) fn os_compatible(os: Option<&serde_json::Value>, platform: &str) -> bool {
    let Some(list) = os.and_then(|v| v.as_array()) else {
        return true;
    };
    if list.is_empty() {
        return true;
    }
    list.iter().any(|e| match e.as_str() {
        Some("any") => true,
        Some(s) => match s.strip_prefix('!') {
            Some(neg) => neg != platform,
            None => s == platform,
        },
        None => false,
    })
}
