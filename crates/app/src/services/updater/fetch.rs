//! GitHub release 抓取与 last_seen 记账（081）：release API / 候选下载源
//! 装配 / 更新日志按 tag 现拉 / last_seen 记账 / 包内 CHANGELOG 本地优先。
//! 自 updater.rs 拆出（090 重构）。itlq.9 超规拆分后下载引擎与进度通道在
//! `download`、落位管线在 `stage`。

use super::*;
use std::time::Duration;

// ---------------------------------------------------------------------------
// release 拉取
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(crate) struct ReleaseInfo {
    pub version: String,
    pub body: String,
}

pub(crate) fn api_base() -> String {
    std::env::var("PI_FLASH_RELEASES_API")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| RELEASES_API_BASE.to_string())
}

/// 候选下载源：`PI_FLASH_MIRROR` 指定唯一源（跳过测速切换）；否则直连优先 +
/// `PI_FLASH_MIRRORS` 追加 + 默认镜像（与 npm/bin/lib.js downloadBases 同规则）。
pub(crate) fn download_bases() -> Vec<String> {
    if let Ok(m) = std::env::var("PI_FLASH_MIRROR") {
        let m = m.trim().trim_end_matches('/').to_string();
        if !m.is_empty() {
            return vec![m];
        }
    }
    let extra = std::env::var("PI_FLASH_MIRRORS")
        .map(|s| {
            s.split([',', ' ', ';'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.trim_end_matches('/').to_string())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut bases = vec![RELEASES_DOWNLOAD_BASE.to_string()];
    bases.extend(extra);
    bases.extend(DEFAULT_MIRRORS.iter().map(|s| s.to_string()));
    bases
}

pub(crate) fn check_agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(CHECK_TIMEOUT).build()
}

/// latest release（含 body = 更新日志 markdown）。tag 形如 v1.2.3。timeout
/// 由调用方定：更新检查走设计文档的 30s，更新日志现拉走 15s。
pub(crate) fn fetch_release(url: &str, timeout: Duration) -> Result<ReleaseInfo, String> {
    let resp = ureq::AgentBuilder::new()
        .timeout(timeout)
        .build()
        .get(url)
        .set("User-Agent", UA)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("{e}"))?;
    // 注意：ureq 2 的 into_string 返回 io::Result（与 call 的 ureq::Error 不同型）
    let text = resp.into_string().map_err(|e| format!("{e}"))?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{e}"))?;
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("release 缺 tag_name")?;
    Ok(ReleaseInfo {
        version: version_key_string(tag),
        body: json
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
    })
}

pub(crate) fn fetch_latest() -> Result<ReleaseInfo, String> {
    fetch_release(&format!("{}/latest", api_base()), CHECK_TIMEOUT)
}

/// 按 tag 拉更新日志（更新日志页缓存缺失时的现拉通道）。15s 超时：被墙/
/// 断网时尽快落「暂时无法连接 GitHub」提示，不让用户对着转圈干等。
pub(crate) fn fetch_release_body(version: &str) -> Result<String, String> {
    let url = format!("{}/tags/v{}", api_base(), version_key_string(version));
    fetch_release(&url, CHANGELOG_TIMEOUT).map(|r| r.body)
}

// ---------------------------------------------------------------------------
// manifest（080-模块化载荷更新 §4）
// ---------------------------------------------------------------------------

/// 拉 release 的 `manifest.json`。**直连优先钉定**：候选源里直连在前时，直连的 404
/// 是权威结论（该版没有 manifest——迁移期老版本；镜像至多缓存，不会无中生有），直接
/// Err 不问镜像；直连不可达（连不上，非 404）才按序问镜像。`PI_FLASH_MIRROR` 指定
/// 唯一源时只问它（用户钉的源就是信任的源，本地假源 e2e 也靠它）。Err 的任何一种
/// ——404 / format 不识别 / 形状不合规——都由调用方回落整包，绝不猜。
pub(crate) fn fetch_manifest(ver: &str) -> Result<ModuleManifest, String> {
    fetch_manifest_cfg(ver, &download_bases())
}

pub(crate) fn fetch_manifest_cfg(ver: &str, bases: &[String]) -> Result<ModuleManifest, String> {
    let Some((_, rest)) = bases.split_first() else {
        return Err("无候选下载源".to_string());
    };
    let direct_authoritative = bases[0] == RELEASES_DOWNLOAD_BASE && !rest.is_empty();
    let mut last = String::from("无候选下载源");
    for (i, base) in bases.iter().enumerate() {
        let url = format!("{base}/v{ver}/manifest.json");
        match fetch_text_status(&url) {
            Ok(text) => {
                return parse_manifest(&text)
                    .ok_or_else(|| format!("{url}：格式不识别（format 须为 1、四模块齐全）"));
            }
            Err(FetchFail::Status(404)) if direct_authoritative && i == 0 => {
                return Err(format!("{url}：404（该版本没有 manifest）"));
            }
            Err(e) => {
                last = format!("{url}：{e}");
                eprintln!("[updater] manifest 源不可用（{last}），换下一个");
            }
        }
    }
    Err(format!("manifest.json 取不到（{last}）"))
}

/// 文本抓取的两种失败：有响应（状态码）/ 没响应（网络层）。manifest 的选源要区分
/// 「404」和「连不上」。
enum FetchFail {
    Status(u16),
    Net(String),
}

impl std::fmt::Display for FetchFail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchFail::Status(code) => write!(f, "HTTP {code}"),
            FetchFail::Net(e) => write!(f, "{e}"),
        }
    }
}

fn fetch_text_status(url: &str) -> Result<String, FetchFail> {
    let resp = check_agent()
        .get(url)
        .set("User-Agent", UA)
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => FetchFail::Status(code),
            e => FetchFail::Net(e.to_string()),
        })?;
    resp.into_string()
        .map_err(|e| FetchFail::Net(e.to_string()))
}

// ---------------------------------------------------------------------------
// last_seen（新版本首启判定）
// ---------------------------------------------------------------------------

pub(crate) fn read_last_seen() -> Option<String> {
    let raw = std::fs::read_to_string(pi_link::paths::update_state_file()?).ok()?;
    let v: serde_json::Value = serde_json::from_str(&raw).ok()?;
    v.get("last_seen_version")
        .and_then(|x| x.as_str())
        .map(str::to_string)
}

pub(crate) fn write_last_seen(version: &str) {
    let Some(p) = pi_link::paths::update_state_file() else {
        return;
    };
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = pi_link::config::write_json(&p, &serde_json::json!({ "last_seen_version": version }));
}

/// 包内 CHANGELOG（080：release.sh 把双语说明拷进载荷根，与 exe 同目录）。
/// 当前版本的日志本地就有且与 Release 正文同源——更新日志页本地优先，
/// 读不到（debug 构建 exe 在 target\\debug 旁无包内文件、异版请求/段缺失）
/// 才回落现拉。只抽当前版本段（对齐 Release body 的形状与量级，避免全史
/// 大文件触发聊天渲染器的超大退纯文本阈值）；双语同页：中文段 + `<!-- EN -->`
/// 分隔行 + 英文段（英文版存在且非空才拼，与 release.sh 打包条件一致）。
pub(crate) fn read_packaged_changelog(version: &str) -> Option<String> {
    if version != current_version() {
        return None; // 包内文件只对应本版，异版请求仍走网络
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    read_packaged_changelog_in(&dir, version)
}

/// 抽取指定目录包内 CHANGELOG 的本版段（`read_packaged_changelog` 可测内核）。
pub(super) fn read_packaged_changelog_in(dir: &std::path::Path, version: &str) -> Option<String> {
    let zh = extract_changelog_section(
        &std::fs::read_to_string(dir.join("CHANGELOG.md")).ok()?,
        version,
    )?;
    match std::fs::read_to_string(dir.join("CHANGELOG_EN.md")) {
        Ok(en) => match extract_changelog_section(&en, version) {
            Some(en_sec) => Some(format!("{zh}\n<!-- EN -->\n\n{en_sec}")),
            None => Some(zh),
        },
        _ => Some(zh),
    }
}

/// 抽取某版本的说明段：`## [<ver>]` 段头起，至下一个 `## [` 段头或 EOF。
/// CHANGELOG 是新版在前的时间倒序文件，release.sh `upsert_section` 保证每版
/// 恰一段（幂等重跑不重出）；段头带 `]` 防前缀撞（`[0.9.4]` 不吃 `[0.9.45]`）。
/// 段缺失或空段 → None（调用方回落网络）。
fn extract_changelog_section(full: &str, version: &str) -> Option<String> {
    let header = format!("## [{}]", version.trim_start_matches('v'));
    let mut buf: Option<String> = None;
    for line in full.lines() {
        match &mut buf {
            None => {
                if line.starts_with(&header) {
                    buf = Some(String::from(line));
                }
            }
            Some(b) if line.starts_with("## [") => break,
            Some(b) => {
                b.push('\n');
                b.push_str(line);
            }
        }
    }
    buf.filter(|s| !s.trim().is_empty())
}
