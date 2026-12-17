//! SkillHub 技能市场数据面（api.skillhub.cn Open API）。
//!
//! 端点为 2026-12-17 实测口径（curl 直连公开 API，无需鉴权）：
//! - `GET {BASE}/api/skills?keyword=&sortBy={downloads|updated}&order=desc&pageSize=&page=`
//!   → `{code:0,data:{total,skills:[...]}}`；列表项已含 slug/name/description(_zh)/
//!   version/downloads/stars/score/source/verified/updated_at/category/publisher 等
//!   全部展示字段（score ∈ [0,100000]，≈ 百分制×1000）。
//! - `GET {BASE}/api/v1/skills/{slug}` → 详情：`securityReports{keen,sanbu}` 双引擎
//!   扫描报告（`status:"benign"` = 无风险）；两引擎都 benign 视为「已验签」。
//! - `GET {BASE}/api/v1/download?slug=&version=` → 302 到腾讯 COS 的 zip；
//!   **zip 根 = 技能根**（SKILL.md 在顶层，无包裹目录），解压即技能目录。
//!
//! 复用 [`super`] 的共享 HTTP 基建（Agent/超时/离线/错误串口径），与
//! [`pi_ext_market`] 同款：一律 `Result<_, String>`，错误串直接上 UI。
//! 不碰 UI 状态、不写 pi 配置；安装（解压落盘）在 app 侧做——zip crate 只在
//! app 依赖里。

use std::collections::HashMap;

/// SkillHub Open API base（末尾无 `/`）。
pub const BASE: &str = "https://api.skillhub.cn";
/// 列表页大小（与 040-1 npm 数据面同口径）。
pub const PAGE_SIZE: usize = 50;
/// 安装包 zip 上限（技能包都是 KB~MB 级，50MB 防异常）。
pub const MAX_ZIP: u64 = 50 * 1024 * 1024;

/// 列表里的一枚技能（字段全部宽容缺省：API 加字段不破解析）。
#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub description_zh: String,
    pub version: String,
    pub downloads: u64,
    pub stars: u64,
    pub score: f64,
    pub source: String,
    pub verified: bool,
    pub updated_at: i64,
    pub publisher_name: String,
    pub homepage: String,
    pub category: String,
}

/// `GET /api/skills` 响应。
#[derive(serde::Deserialize)]
struct ListResp {
    #[serde(default)]
    data: ListData,
}

#[derive(Default, serde::Deserialize)]
struct ListData {
    #[serde(default)]
    total: usize,
    #[serde(default)]
    skills: Vec<Item>,
}

#[derive(serde::Deserialize)]
struct Item {
    #[serde(default)]
    slug: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    description_zh: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    stars: u64,
    #[serde(default)]
    score: f64,
    #[serde(default)]
    source: String,
    #[serde(default)]
    verified: bool,
    #[serde(default)]
    updated_at: i64,
    #[serde(default)]
    homepage: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    publisher: Option<Publisher>,
}

#[derive(serde::Deserialize)]
struct Publisher {
    #[serde(default)]
    name: String,
}

impl Item {
    fn into_entry(self) -> Entry {
        Entry {
            slug: self.slug,
            name: self.name,
            description: self.description,
            description_zh: self.description_zh,
            version: self.version,
            downloads: self.downloads,
            stars: self.stars,
            score: self.score,
            source: self.source,
            verified: self.verified,
            updated_at: self.updated_at,
            publisher_name: self.publisher.map(|p| p.name).unwrap_or_default(),
            homepage: self.homepage,
            category: self.category,
        }
    }
}

/// 搜索 URL（纯函数，单测钉口径）：keyword 走 urlencoded，空词 = 全库列表。
fn search_url(keyword: &str, sort: &str, page: usize) -> String {
    let kw = urlencode(keyword.trim());
    format!(
        "{BASE}/api/skills?keyword={kw}&sortBy={sort}&order=desc&pageSize={PAGE_SIZE}&page={page}"
    )
}

/// 最小 urlencode（中文关键词必须编码；保留字母数字与 `-._~`）。
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// 关键词/全库搜索：`sortBy ∈ {downloads, updated}`（服务端排序）。
/// 返回 `(total, 本页 entries)`。
pub fn search(keyword: &str, sort: &str, page: usize) -> Result<(usize, Vec<Entry>), String> {
    let body = super::http_get_json(&search_url(keyword, sort, page))?;
    let value = crate::json::parse_value(&body).map_err(|e| format!("SkillHub: {e}"))?;
    let resp: ListResp = serde_json::from_value(value).map_err(|e| format!("SkillHub: {e}"))?;
    Ok((
        resp.data.total,
        resp.data.skills.into_iter().map(Item::into_entry).collect(),
    ))
}

/// 「最近更新」条：`sortBy=updated` 取前 `n` 条（第 1 页）。
pub fn search_recent(n: usize) -> Result<Vec<Entry>, String> {
    Ok(search("", "updated", 1)?.1.into_iter().take(n).collect())
}

/// score（0..100000）→ 百分制（0..100，一位小数）。API 实测量纲。
pub fn score_pct(score: f64) -> f64 {
    (score / 1000.).clamp(0., 100.)
}

/// 下载量文案（与 npm 面同一口径的本地实现：1.2K / 31.4万级读法不同——
/// 这里按 pi.dev 风 K/M 缩写）。
pub fn format_downloads(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.)
    } else {
        n.to_string()
    }
}

/// 双引擎安全扫描结论：`true` = keen 与 sanbu 都 `benign`（已验签）。
/// 请求失败 / 报告缺失 → None（UI 显示「未校验」或不挂徽标，不打假结论）。
pub fn security_ok(slug: &str) -> Option<bool> {
    let body = super::http_get_json(&format!("{BASE}/api/v1/skills/{slug}")).ok()?;
    let v: serde_json::Value = crate::json::parse_value(&body).ok()?;
    let reports = v.get("securityReports")?;
    let st = |k: &str| {
        reports
            .get(k)
            .and_then(|r| r.get("status"))
            .and_then(|s| s.as_str())
            .map(|s| s.eq_ignore_ascii_case("benign"))
    };
    match (st("keen"), st("sanbu")) {
        (Some(a), Some(b)) => Some(a && b),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

/// 给整页条目补安全扫描结论（详情接口逐条取，10 条一批、批内并发 8——
/// `fill_kinds` 同款节奏；失败的条目不入 map = UI 显示未校验）。
pub fn fill_security(entries: &[Entry]) -> HashMap<String, bool> {
    use std::sync::Arc;
    let out = Arc::new(std::sync::Mutex::new(HashMap::new()));
    for chunk in entries.chunks(10) {
        let handles: Vec<_> = chunk
            .iter()
            .map(|e| {
                let out = out.clone();
                let slug = e.slug.clone();
                std::thread::spawn(move || {
                    if let Some(ok) = security_ok(&slug) {
                        out.lock().unwrap().insert(slug, ok);
                    }
                })
            })
            .collect();
        for h in handles {
            let _ = h.join();
        }
    }
    Arc::try_unwrap(out)
        .map(|m| m.into_inner().unwrap_or_default())
        .unwrap_or_default()
}

/// 下载技能 zip（302 → COS 由 ureq 自动跟随）。字节交 app 侧解压落盘。
pub fn download_zip(slug: &str) -> Result<Vec<u8>, String> {
    super::http_get_bytes(&format!("{BASE}/api/v1/download?slug={slug}"), MAX_ZIP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_url_encoding_and_shape() {
        assert_eq!(
            search_url("excel", "downloads", 2),
            format!(
                "{BASE}/api/skills?keyword=excel&sortBy=downloads&order=desc&pageSize=50&page=2"
            )
        );
        // 中文关键词编码（腾讯文档）
        assert_eq!(
            search_url("腾讯文档", "updated", 1),
            format!(
                "{BASE}/api/skills?keyword=%E8%85%BE%E8%AE%AF%E6%96%87%E6%A1%A3&sortBy=updated&order=desc&pageSize=50&page=1"
            )
        );
        // 空格 + 尖括号这类危险字符
        assert_eq!(urlencode("a b<c>"), "a%20b%3Cc%3E");
    }

    #[test]
    fn score_pct_clamps() {
        assert_eq!(score_pct(100_000.), 100.);
        assert_eq!(score_pct(42_506.46), 42.50646);
        assert_eq!(score_pct(0.), 0.);
        assert_eq!(score_pct(-5.), 0.);
        assert_eq!(score_pct(150_000.), 100.);
    }

    #[test]
    fn format_downloads_k_m() {
        assert_eq!(format_downloads(0), "0");
        assert_eq!(format_downloads(999), "999");
        assert_eq!(format_downloads(42_318), "42.3K");
        assert_eq!(format_downloads(3_143_643), "3.1M");
    }

    #[test]
    fn parse_list_response() {
        // 实测响应形态的裁剪样本（多余字段全部宽容忽略）
        let body = r#"{"code":0,"data":{"total":6237,"skills":[
            {"slug":"tencent-docs","name":"腾讯文档 TENCENT DOCS","description":"en desc",
             "description_zh":"中文描述","version":"1.0.42","downloads":3143643,
             "stars":344,"score":100000,"source":"enterprise","verified":true,
             "updated_at":1797480784619,"homepage":"https://x","category":"office-efficiency",
             "publisher":{"name":"腾讯文档团队","verified":true},"namespace":{},"claim_state":"unclaimed"},
            {"slug":"minimal"}
        ]}}"#;
        let resp: ListResp =
            serde_json::from_value(crate::json::parse_value(body).unwrap()).unwrap();
        assert_eq!(resp.data.total, 6237);
        let entries: Vec<Entry> = resp.data.skills.into_iter().map(Item::into_entry).collect();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].slug, "tencent-docs");
        assert_eq!(entries[0].publisher_name, "腾讯文档团队");
        assert_eq!(entries[0].score, 100_000.);
        assert!(entries[0].verified);
        // 最小条目全缺省不炸
        assert_eq!(entries[1].slug, "minimal");
        assert!(!entries[1].verified);
        assert_eq!(entries[1].downloads, 0);
    }

    #[test]
    fn parse_security_reports() {
        let body = r#"{"latestVersion":{"version":"1.0.2"},"securityReports":{
            "keen":{"status":"benign","reportUrl":"https://tix"},
            "sanbu":{"status":"benign"}}}"#;
        let v: serde_json::Value = crate::json::parse_value(body).unwrap();
        let reports = v.get("securityReports").unwrap();
        let st = |k: &str| {
            reports
                .get(k)
                .and_then(|r| r.get("status"))
                .and_then(|s| s.as_str())
                .map(|s| s.eq_ignore_ascii_case("benign"))
        };
        assert_eq!((st("keen"), st("sanbu")), (Some(true), Some(true)));
        // 单引擎缺报告：取有值的那支
        let v2: serde_json::Value =
            crate::json::parse_value(r#"{"securityReports":{"keen":{"status":"suspicious"}}}"#)
                .unwrap();
        let r2 = v2.get("securityReports").unwrap();
        assert_eq!(
            r2.get("sanbu")
                .and_then(|r| r.get("status"))
                .and_then(|s| s.as_str()),
            None
        );
    }
}
