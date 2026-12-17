//! SkillHub 技能市场页（090-5）——`docs/UI设计/技能市场-原型-v2.html` 的移植。
//!
//! 视觉契约 = pi.dev Packages 同一套（`pi_native_market::design` 字面量 +
//! [`crate::market::shell`] 分段外壳）；页面结构：
//!
//! ```text
//! [最近更新 / RECENTLY]  四列小卡（slug + 摘要 + 时间）
//! [数据来源 · skillhub.cn / tencent skillhub · 已验签优先]
//!   ├─ 工具栏（搜索 + 排序 + 来源 + SEARCH + 重试）
//!   ├─ 错误横条（左红条，出现时替代空态位）
//!   ├─ 双列技能卡（预览框 | 名/描述/元信息/徽标/安装盒）
//!   └─ 页码条
//! ```
//!
//! 与原型唯一的动作差异照抄用户定夺：**安装 → 转圈 → ✓ 已装**，不做
//! 卸载/更新/启停。数据面 = [`pi_link::market::skillhub`]；安装 = zip 解压
//! 落全局技能目录（`agent_dir/skills/<slug>/`），zip 根即技能根。
//!
//! 分段虚拟列表、几何/去抖/代际防乱序等全部与 040-1 原生市场页同款。

mod actions;
mod card;
mod controls;
mod package;
mod render;

pub(crate) use render::page;

use std::collections::HashSet;

use pi_link::market::skillhub::Entry;

// 让子模块的 `use super::Chat` 可用（pi_native_market 同款惯例）
use crate::Chat;

/// 「最近更新」条目数（040-1 同款）。
pub(crate) const RECENT_N: usize = 8;
/// 页码上限（数据面 total 有噪声时防页码条爆炸）。
pub(crate) const MAX_PAGES: usize = 20;
/// 打字去抖（040-1 同款 160ms）。
pub(crate) const FILTER_DEBOUNCE_MS: u64 = 160;

/// 排序：Downloads/Updated 走服务端 `sortBy`（保持服务端全序），
/// Score/Name 只能客户端排——**只排当前页**（与 040-1 纯渲染期重排同口径）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkillSort {
    Downloads,
    Updated,
    Score,
    Name,
}

pub(crate) const SORTS: [SkillSort; 4] = [
    SkillSort::Downloads,
    SkillSort::Updated,
    SkillSort::Score,
    SkillSort::Name,
];

impl SkillSort {
    pub(crate) fn label(self) -> &'static str {
        crate::i18n::tr(match self {
            SkillSort::Downloads => "market.skill.sort_dl",
            SkillSort::Updated => "market.skill.sort_recent",
            SkillSort::Score => "market.skill.sort_score",
            SkillSort::Name => "market.skill.sort_name",
        })
    }
    /// 服务端 `sortBy` 参数值（客户端排序返回 None：fetch 不带该参数）。
    pub(crate) fn server_key(self) -> Option<&'static str> {
        match self {
            SkillSort::Downloads => Some("downloads"),
            SkillSort::Updated => Some("updated"),
            SkillSort::Score | SkillSort::Name => None,
        }
    }
}

/// 来源过滤：**客户端过滤当前页**（API 无 source 参数；clawhub 归入社区）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkillSource {
    All,
    Official,
    Enterprise,
    Community,
}

pub(crate) const SOURCES: [SkillSource; 4] = [
    SkillSource::All,
    SkillSource::Official,
    SkillSource::Enterprise,
    SkillSource::Community,
];

impl SkillSource {
    pub(crate) fn label(self) -> &'static str {
        crate::i18n::tr(match self {
            SkillSource::All => "market.skill.src_all",
            SkillSource::Official => "market.skill.src_official",
            SkillSource::Enterprise => "market.skill.src_ent",
            SkillSource::Community => "market.skill.src_com",
        })
    }
    /// 该来源档位是否收纳某条目的 `source` 字段值。
    pub(crate) fn matches(self, src: &str) -> bool {
        match self {
            SkillSource::All => true,
            SkillSource::Official => src == "official",
            SkillSource::Enterprise => src == "enterprise",
            SkillSource::Community => src == "community" || src == "clawhub",
        }
    }
}

/// 页状态（挂 `Chat.aux.market.skill`；`SkillSort`/`SkillSource`/`ListState`
/// 无 `Default`，照 040-1 手写——`page` 起步为 1、`list` 同款初始化）。
pub(crate) struct SkillState {
    /// 搜索框实体（懒创建，见 [`actions`]）。
    pub(crate) input: Option<gpui::Entity<crate::ui::TextInput>>,
    /// 回车/搜索钮提交的词（服务端搜索用）。
    pub(crate) query: String,
    /// 打字中的过滤词（去抖后客户端过滤当前页）。
    pub(crate) filter: String,
    pub(crate) sort: SkillSort,
    pub(crate) source: SkillSource,
    /// 下拉守卫 + 开合态（040-1 同款：守卫懒创建）。
    pub(crate) sort_guard: Option<gpui::Entity<crate::ui::DropdownState>>,
    pub(crate) source_guard: Option<gpui::Entity<crate::ui::DropdownState>>,
    pub(crate) sort_open: bool,
    pub(crate) source_open: bool,
    pub(crate) entries: Vec<Entry>,
    pub(crate) recent: Vec<Entry>,
    pub(crate) total: usize,
    pub(crate) page: usize,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    /// 请求代际：乱序回包只认最新一代。
    pub(crate) gen_ix: u64,
    pub(crate) loaded_once: bool,
    /// 安装中的 slug（按钮转圈；全局单飞）。
    pub(crate) pending: Option<String>,
    /// 去抖代际（与 gen_ix 独立）。
    pub(crate) filter_gen: u64,
    /// 安全扫描表：slug → 双引擎都 benign；缺失 = 未校验（不挂徽标）。
    pub(crate) sec: std::collections::HashMap<String, bool>,
    pub(crate) sec_pending: bool,
    /// 本机已装（全局技能目录的目录名 = slug）。
    pub(crate) installed: HashSet<String>,
    /// 变高虚拟列表 + 滚动条（040-1 同款挂法）。
    pub(crate) list: gpui::ListState,
    pub(crate) sb: gpui_component::scroll::ScrollbarState,
}

impl Default for SkillState {
    fn default() -> Self {
        Self {
            input: None,
            query: String::new(),
            filter: String::new(),
            sort: SkillSort::Downloads,
            source: SkillSource::All,
            sort_guard: None,
            source_guard: None,
            sort_open: false,
            source_open: false,
            entries: Vec::new(),
            recent: Vec::new(),
            total: 0,
            page: 1,
            loading: false,
            error: None,
            gen_ix: 0,
            loaded_once: false,
            pending: None,
            filter_gen: 0,
            sec: std::collections::HashMap::new(),
            sec_pending: false,
            installed: HashSet::new(),
            list: gpui::ListState::new(0, gpui::ListAlignment::Top, gpui::px(2000.)),
            sb: gpui_component::scroll::ScrollbarState::default(),
        }
    }
}

impl SkillState {
    /// 可见条目（过滤 + 排序的唯一口径）。来源过滤与词过滤都是**客户端**
    /// （当前页内）；服务端排序档位保持回包顺序不重排。
    pub(crate) fn visible(&self) -> Vec<&Entry> {
        let needle = self.filter.trim().to_lowercase();
        let mut v: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| self.source.matches(&e.source))
            .filter(|e| {
                needle.is_empty()
                    || e.slug.to_lowercase().contains(&needle)
                    || e.name.to_lowercase().contains(&needle)
                    || e.description.to_lowercase().contains(&needle)
                    || e.description_zh.to_lowercase().contains(&needle)
            })
            .collect();
        match self.sort {
            SkillSort::Score => v.sort_by(|a, b| b.score.total_cmp(&a.score)),
            SkillSort::Name => v.sort_by(|a, b| a.slug.to_lowercase().cmp(&b.slug.to_lowercase())),
            _ => {}
        }
        v
    }

    pub(crate) fn total_pages(&self) -> usize {
        ((self.total + pi_link::market::skillhub::PAGE_SIZE - 1)
            / pi_link::market::skillhub::PAGE_SIZE)
            .min(MAX_PAGES)
            .max(1)
    }
}

/// 时间戳文案：ms → 「10m ago / 3h ago / 2d ago」（040-1 同口径，秒级粒度
/// 不够新鲜感的场景这里是目录页，够用）。
pub(crate) fn ago_label(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let mins = ((now - ms) / 60_000).max(0);
    if mins < 60 {
        format!("{mins}m ago")
    } else if mins < 60 * 24 {
        format!("{}h ago", mins / 60)
    } else {
        format!("{}d ago", mins / (60 * 24))
    }
}

/// 描述按界面语言取（zh-CN/zh-TW 用中文摘要，en 用英文）。
pub(crate) fn desc_of(e: &Entry) -> String {
    let zh = crate::i18n::lang_ix() < 2;
    let d = if zh && !e.description_zh.is_empty() {
        &e.description_zh
    } else if !e.description.is_empty() {
        &e.description
    } else {
        &e.description_zh
    };
    d.clone()
}

/// 安装目标：全局技能目录下的 `<slug>/`（pi 发现全局技能的目录之一，
/// zip 根即技能根）。返回 `(skills 根目录, 目标目录)`。
pub(crate) fn install_target(slug: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let root = pi_link::config::agent_dir().join("skills");
    (root.clone(), root.join(slug))
}

/// 扫已装技能（目录名 = slug；目录不存在 = 空集）：全局 agent-dir skills
/// + 当前项目与全部注册项目的 `.agents/skills`（安装落点口径）与
/// `.pi/skills`（旧版 pi 项目技能目录，兼容识别）——装到任一已知项目
/// 都算已装，不在当前会话也打勾。
fn scan_installed(cwd: Option<&std::path::Path>) -> HashSet<String> {
    let mut roots = vec![pi_link::config::agent_dir().join("skills")];
    let mut projs: Vec<std::path::PathBuf> = Vec::new();
    if let Some(cwd) = cwd {
        projs.push(cwd.to_path_buf());
    }
    for r in pi_link::projects::project_records() {
        if r.path.is_dir() && !projs.contains(&r.path) {
            projs.push(r.path);
        }
    }
    for p in projs {
        roots.push(p.join(".agents").join("skills"));
        roots.push(p.join(".pi").join("skills"));
    }
    let mut out = HashSet::new();
    for root in roots {
        if let Ok(rd) = std::fs::read_dir(&root) {
            for p in rd.flatten() {
                if p.path().join("SKILL.md").is_file()
                    && let Some(n) = p.file_name().to_str()
                {
                    out.insert(n.to_string());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(slug: &str, source: &str, score: f64, updated: i64) -> Entry {
        Entry {
            slug: slug.into(),
            source: source.into(),
            score,
            updated_at: updated,
            ..Default::default()
        }
    }

    #[test]
    fn source_filter_maps_clawhub_to_community() {
        assert!(SkillSource::All.matches("enterprise"));
        assert!(SkillSource::All.matches("clawhub"));
        assert!(!SkillSource::Official.matches("enterprise"));
        assert!(SkillSource::Official.matches("official"));
        assert!(SkillSource::Enterprise.matches("enterprise"));
        assert!(SkillSource::Community.matches("community"));
        assert!(SkillSource::Community.matches("clawhub"));
        assert!(!SkillSource::Community.matches("enterprise"));
    }

    #[test]
    fn server_key_only_for_server_sorts() {
        assert_eq!(SkillSort::Downloads.server_key(), Some("downloads"));
        assert_eq!(SkillSort::Updated.server_key(), Some("updated"));
        assert_eq!(SkillSort::Score.server_key(), None);
        assert_eq!(SkillSort::Name.server_key(), None);
    }

    #[test]
    fn visible_filters_needle_and_source() {
        let mut st = SkillState::default();
        st.entries = vec![
            entry("tencent-docs", "enterprise", 100_000., 1),
            entry("excel-pro", "community", 50_000., 2),
            entry("claw-auditor", "clawhub", 10_000., 3),
        ];
        // 全部
        assert_eq!(st.visible().len(), 3);
        // 社区 = community + clawhub
        st.source = SkillSource::Community;
        assert_eq!(st.visible().len(), 2);
        // 词过滤命中描述与 slug
        st.source = SkillSource::All;
        st.filter = "EXCEL".into();
        assert_eq!(st.visible().len(), 1);
        assert_eq!(st.visible()[0].slug, "excel-pro");
    }

    #[test]
    fn visible_client_sorts_current_page() {
        let mut st = SkillState::default();
        st.entries = vec![
            entry("b", "community", 20_000., 1),
            entry("a", "community", 90_000., 2),
        ];
        st.sort = SkillSort::Score;
        let v = st.visible();
        assert_eq!(v[0].slug, "a");
        st.sort = SkillSort::Name;
        let v = st.visible();
        assert_eq!(v[0].slug, "a");
        // 服务端档位不重排（保持回包序）
        st.sort = SkillSort::Downloads;
        let v = st.visible();
        assert_eq!(v[0].slug, "b");
    }

    #[test]
    fn total_pages_caps_and_floors() {
        let mut st = SkillState::default();
        st.total = 0;
        assert_eq!(st.total_pages(), 1);
        st.total = 51;
        assert_eq!(st.total_pages(), 2);
        st.total = usize::MAX / 2;
        assert_eq!(st.total_pages(), MAX_PAGES);
    }

    #[test]
    fn ago_label_buckets() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert_eq!(ago_label(now - 5 * 60_000), "5m ago");
        assert_eq!(ago_label(now - 3 * 3_600_000), "3h ago");
        assert_eq!(ago_label(now - 2 * 86_400_000), "2d ago");
        assert_eq!(ago_label(0), "");
        assert_eq!(ago_label(-1), "");
        // 未来时间戳不炸（钳 0）
        assert_eq!(ago_label(now + 60_000), "0m ago");
    }
}
