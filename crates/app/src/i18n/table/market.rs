//! 扩展市场（040 设置-扩展 / 040-1 pi.dev / 090-4 PF 插件）。
//! 列格式 / 空译回落 / audit 解析口径等约定见同目录 mod.rs。

/// (key, zh-CN, zh-TW, en)
#[rustfmt::skip]
pub(super) const TABLE: &[(&str, &str, &str, &str)] = &[
    ("market.btn.install", "安装", "安裝", "Install"),
    ("market.btn.update", "更新", "更新", "Update"),
    // 090-5 SkillHub 技能市场（页签 + 页内文案；安装盒里的命令串是设计稿英文原样不入 i18n）
    ("market.skillhub.tab", "Skillhub 技能市场", "Skillhub 技能市場", "Skillhub Skills"),
    ("market.skill.recent", "最近更新", "最近更新", "Recently updated"),
    ("market.skill.src_title", "数据来源 · skillhub.cn / tencent skillhub · 已验签优先", "資料來源 · skillhub.cn / tencent skillhub · 已驗簽優先", "Source · skillhub.cn / tencent skillhub · verified first"),
    ("market.skill.src_sub", "全部技能", "全部技能", "All skills"),
    ("market.skill.search_ph", "搜索技能…", "搜尋技能…", "Search skills…"),
    ("market.skill.retry", "重试", "重試", "Retry"),
    ("market.skill.prev", "上一页", "上一頁", "Prev"),
    ("market.skill.next", "下一页", "下一頁", "Next"),
    ("market.skill.loading", "加载中…", "加載中…", "Loading…"),
    ("market.skill.empty", "没有匹配的技能。", "沒有符合的技能。", "No skills match this filter."),
    ("market.skill.retry_hint", "加载失败，点重试再来一次。", "加載失敗，點重試再來一次。", "Failed to load. Hit Retry."),
    ("market.skill.chip_skill", "skill", "skill", "skill"),
    ("market.skill.src_all", "全部来源", "全部來源", "All sources"),
    ("market.skill.src_official", "官方", "官方", "Official"),
    ("market.skill.src_ent", "企业", "企業", "Enterprise"),
    ("market.skill.src_com", "社区", "社區", "Community"),
    ("market.skill.signed_ok", "已验签", "已驗簽", "Verified"),
    ("market.skill.signed_warn", "未验签", "未驗簽", "Unverified"),
    ("market.skill.sort_dl", "最多安装", "最多安裝", "Most installs"),
    ("market.skill.sort_recent", "最近更新", "最近更新", "Recently updated"),
    ("market.skill.sort_score", "评分最高", "評分最高", "Top rated"),
    ("market.skill.sort_name", "名称", "名稱", "Name"),
    ("market.skill.no_skill_md", "包里没有 SKILL.md，已拒绝安装", "包裡沒有 SKILL.md，已拒絕安裝", "No SKILL.md in package; install rejected"),
    // 040-1 Pi 原生扩展市场（pi.dev Package Catalog 移植；页面文案照抄设计稿英文，只收需跟随界面的词）
    ("market.native_tab", "Pi Dev 扩展社区", "Pi Dev 擴展社区", "Pi Dev Packages"),
    ("market.pf.tab", "Pi-Flash 插件", "Pi-Flash 外掛", "Pi-Flash Plugins"),
    ("market.pf.empty", "无可用PF插件", "無可用PF外掛", "No PF plugins available"),
    ("market.pf.scanning", "扫描 Pi-Flash 插件……", "掃描 Pi-Flash 外掛……", "Scanning Pi-Flash plugins…"),
    ("market.pf.updating", "更新中…", "更新中…", "Updating…"),
    ("market.pf.need_newer_pf", "该插件需要 PF {min}，当前 {cur}", "該插件需要 PF {min}，當前 {cur}", "This plugin requires PF {min}, current {cur}"),
    // 090-4 v3：布局对齐 pi market 页后的页内文案（三语齐全）
    ("market.pf.head", "所有插件", "所有外掛", "All plugins"),
    // 090-4 v4：【已安装】页签（管理视图，版式对齐 settings-扩展）
    ("market.pf.tab_installed", "已安装", "已安裝", "Installed"),
    ("market.pf.uninstall_confirm", "卸载插件 {name}？", "卸載外掛 {name}？", "Uninstall plugin {name}?"),
    ("market.pf.enable_failed", "启用失败：未找到插件清单（{name}）", "啟用失敗：未找到外掛清單（{name}）", "Enable failed: manifest not found ({name})"),
    // 090-10 迁移体验：台账启用却被本版 PF 拒载的失效包（旧 schema 等）
    ("market.pf.stale_toast", "{n} 个插件与本版 PF 不兼容，请到「PF 插件市场」更新：{list}", "{n} 個外掛與本版 PF 不相容，請到「PF 外掛市場」更新：{list}", "{n} plugin(s) are incompatible with this PF; update them in PF Plugin Market: {list}"),
    ("market.pf.stale_head", "{n} 个已安装插件与本版 PF 不兼容，需更新：{list}", "{n} 個已安裝外掛與本版 PF 不相容，需更新：{list}", "{n} installed plugin(s) are incompatible with this PF and need an update: {list}"),
    ("market.pf.stale_tag", "需更新", "需更新", "Update needed"),
    ("market.pf.stale_state", "与本版 PF 不兼容（清单 schema {got}），请更新", "與本版 PF 不相容（清單 schema {got}），請更新", "Incompatible with this PF (manifest schema {got}); please update"),
    ("market.pf.stale_invalid", "清单无效，无法装载：{reason}", "清單無效，無法載入：{reason}", "Invalid manifest, cannot load: {reason}"),
    // 契约 v6 统一插件设置（003-1，2026-11-28）：已安装页·插件说明下方设置区
    ("market.pf.settings_head", "设置", "設置", "Settings"),
    ("market.pf.use_session", "使用会话模型", "使用會話模型", "Use session model"),
    ("market.pf.save", "保存", "保存", "Save"),
    ("market.pf.settings_save_failed", "保存设置失败：{reason}", "保存設置失敗：{reason}", "Failed to save settings: {reason}"),
    // 插件包内 pi 扩展挂载：忙时会话延迟重启的提示（name = 插件 id）
    ("plugin.ext_wait_idle", "插件 {name} 的扩展将在当前任务完成后生效", "外掛 {name} 的擴充將在當前任務完成後生效", "Extension of plugin {name} will take effect after the current task finishes"),
    // 040-1 页内按钮走英文原串（照设计稿那套 chrome 的语言）
    ("market.install", "install", "install", "install"),
    ("market.prev", "← 上一页", "← 上一頁", "← Previous"),
    ("market.next", "下一页 →", "下一頁 →", "Next →"),
    ("pi_extensions.copy_install", "复制安装命令，做全局安装", "複製安裝命令，做全域安裝", "Copy install command for global installation"),
    ("pi_extensions.from", "从", "從", "From"),
    ("pi_extensions.state", "状态", "狀態", "State"),
];
