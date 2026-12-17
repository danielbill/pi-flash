//! SkillHub 技能市场——Chat 动作链（090-5）：打开/装载、页内过滤去抖、
//! 服务端搜索、排序/来源/重试、安全扫描补齐、真安装（zip 解压落盘）。
//! 链路形状与 040-1 原生市场页同款（去抖/代际/后台单飞）。

use std::time::Duration;

use gpui::prelude::*;

use pi_link::market::skillhub;

use crate::Chat;
use crate::ContentView;
use crate::PanelTab;
use crate::i18n::tr;
use crate::ui::TextInput;

use super::{FILTER_DEBOUNCE_MS, RECENT_N, SkillSort, SkillSource};

impl Chat {
    /// 打开「Skillhub 技能市场」标准页（菜单项、自动化动作都走这里）。
    /// 不加 dev-flag 闸门（040-1 同一裁决：菜单恒有、恒能打开）。
    pub(crate) fn open_skill_market(&mut self, cx: &mut gpui::Context<Self>) {
        self.dlg.market_menu = None;
        match self
            .ws
            .panel_tabs
            .iter()
            .position(|t| matches!(t, PanelTab::SkillMarket))
        {
            Some(ix) => self.activate_panel_tab(ix, cx),
            None => {
                self.ws.panel_tabs.push(PanelTab::SkillMarket);
                let ix = self.ws.panel_tabs.len() - 1;
                self.activate_panel_tab(ix, cx);
            }
        }
        self.set_content_view(ContentView::SkillMarket);
        self.skill_ensure_input(cx);
        self.skill_ensure_loaded(cx);
        cx.notify();
    }

    /// 搜索框 + 两个下拉的守卫懒创建（都要 `&mut Context`）。
    fn skill_ensure_input(&mut self, cx: &mut gpui::Context<Self>) {
        let st = &mut self.aux.market.skill;
        if st.sort_guard.is_none() {
            st.sort_guard = Some(cx.new(|_| crate::ui::DropdownState::new()));
        }
        if st.source_guard.is_none() {
            st.source_guard = Some(cx.new(|_| crate::ui::DropdownState::new()));
        }
        if st.input.is_some() {
            return;
        }
        let weak = cx.entity().downgrade();
        let input = cx.new(|cx| {
            // 深肤页覆盖主题 token：光标/占位/正文都按页内色板（040-1 同因同果）
            use crate::market::pi_native_market::design;
            let mut ti = TextInput::new(cx)
                .placeholder(tr("market.skill.search_ph"))
                .caret_color(design::TEXT)
                .placeholder_color(design::MUTED)
                .text_color(design::TEXT)
                .flat()
                .form();
            // 打字 = 页内过滤（0 网络，160ms 去抖）；回车 = 服务端搜索。
            // ⚠ 回调里不许回头读输入框实体（重复租 = panic）。
            let w_change = weak.clone();
            ti.set_on_change(Box::new(move |v, cx| {
                let v = v.to_string();
                let _ = w_change.update(cx, |c, cx| c.skill_set_filter(v, cx));
            }));
            let w_submit = weak.clone();
            ti.set_on_submit(Box::new(move |v, cx| {
                let v = v.to_string();
                let _ = w_submit.update(cx, |c, cx| c.skill_search_with(v, cx));
            }));
            ti
        });
        self.aux.market.skill.input = Some(input);
    }

    /// 首次装载（本页不落盘快照，直接拉）。已装载过且空了才补拉。
    pub(crate) fn skill_ensure_loaded(&mut self, cx: &mut gpui::Context<Self>) {
        if self.aux.market.skill.loaded_once {
            if self.aux.market.skill.entries.is_empty() && !self.aux.market.skill.loading {
                self.skill_reload(cx);
            }
            return;
        }
        self.aux.market.skill.loaded_once = true;
        self.aux.market.skill.installed = super::scan_installed(self.ws.cwd.as_deref());
        self.skill_reload(cx);
    }

    /// 回第一页重拉（换词 / 重试共用）。
    pub(crate) fn skill_reload(&mut self, cx: &mut gpui::Context<Self>) {
        self.aux.market.skill.page = 1;
        self.skill_fetch(1, cx);
    }

    /// 翻到指定页。
    pub(crate) fn skill_goto(&mut self, page: usize, cx: &mut gpui::Context<Self>) {
        let page = page.clamp(1, self.aux.market.skill.total_pages());
        if page == self.aux.market.skill.page {
            return;
        }
        // 翻页回顶（新页从标题处看起）
        self.aux.market.skill.list.scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: gpui::px(0.),
        });
        self.skill_fetch(page, cx);
    }

    /// 页内过滤（打字）：0 网络，去抖 160ms 后重排。
    pub(crate) fn skill_set_filter(&mut self, v: String, cx: &mut gpui::Context<Self>) {
        if self.aux.market.skill.filter == v {
            return;
        }
        self.aux.market.skill.filter = v;
        self.aux.market.skill.filter_gen += 1;
        let want = self.aux.market.skill.filter_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(FILTER_DEBOUNCE_MS))
                .await;
            let _ = this.update(cx, |c, cx| {
                if c.aux.market.skill.filter_gen == want {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 回车/搜索钮 = 服务端搜索（回第一页）。
    pub(crate) fn skill_search_with(&mut self, v: String, cx: &mut gpui::Context<Self>) {
        self.aux.market.skill.query = v;
        self.skill_reload(cx);
    }

    /// 重试（错误横条提示的动作；也是「重置」）：清词/来源，回第一页。
    pub(crate) fn skill_retry(&mut self, cx: &mut gpui::Context<Self>) {
        let st = &mut self.aux.market.skill;
        st.query.clear();
        st.filter.clear();
        st.source = SkillSource::All;
        st.sort = SkillSort::Downloads;
        st.sort_open = false;
        st.source_open = false;
        if let Some(ix) = st.input.as_ref() {
            ix.update(cx, |ti, cx| ti.set_value(String::new(), cx));
        }
        self.skill_reload(cx);
    }

    /// 排序（下拉）：服务端档位 = 重查第一页（换 `sortBy` 参数）；
    /// 客户端档位 = 纯渲染期重排（0 网络）。
    pub(crate) fn skill_set_sort(&mut self, s: SkillSort, cx: &mut gpui::Context<Self>) {
        self.aux.market.skill.sort = s;
        self.aux.market.skill.sort_open = false;
        if s.server_key().is_some() {
            self.skill_reload(cx);
        } else {
            cx.notify();
        }
    }

    /// 来源过滤（下拉）：客户端过滤当前页，0 网络。
    pub(crate) fn skill_set_source(&mut self, s: SkillSource, cx: &mut gpui::Context<Self>) {
        self.aux.market.skill.source = s;
        self.aux.market.skill.source_open = false;
        cx.notify();
    }

    /// 「安装」入口：先弹安装目标菜单（【全局】默认选中，可选项目，底部
    /// 确认栏——用户定稿）；确认后才真装（`skill_install_to`）。全局单飞。
    pub(crate) fn skill_install(&mut self, slug: String, cx: &mut gpui::Context<Self>) {
        if self.aux.market.skill.pending.is_some() {
            return;
        }
        self.open_skill_install_picker(slug, cx);
    }

    /// 确认安装目标后真装：下载 zip → 解压到 `target_root/<slug>/`。
    /// 全局单飞（`pending` 占位）；成功重扫已装集，失败挂错误横条。
    pub(crate) fn skill_install_to(
        &mut self,
        slug: String,
        target_root: std::path::PathBuf,
        cx: &mut gpui::Context<Self>,
    ) {
        self.aux.market.skill.pending = Some(slug.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let slug_bg = slug.clone();
            let done = cx
                .background_executor()
                .spawn(async move { skill_install_blocking(&slug_bg, &target_root) })
                .await;
            let _ = this.update(cx, |c, cx| c.skill_install_land(done, cx));
        })
        .detach();
    }

    fn skill_install_land(&mut self, result: Result<(), String>, cx: &mut gpui::Context<Self>) {
        self.aux.market.skill.pending = None;
        match result {
            Ok(()) => {
                self.aux.market.skill.error = None;
                // 全量重扫（全局 + 当前项目 .pi/.agents skills）：项目安装
                // 也可能落在当前项目，insert 单条会误标装到别项目的技能
                self.aux.market.skill.installed = super::scan_installed(self.ws.cwd.as_deref());
            }
            Err(e) => {
                self.aux.market.skill.error = Some(e);
            }
        }
        cx.notify();
    }

    /// 拉一页 + 第一页带「最近更新」；落地后后台补双引擎安全扫描
    /// （50 条 ≈ 3-6s，整批到齐刷一次——等高卡逐批上屏会跳版）。
    fn skill_fetch(&mut self, page: usize, cx: &mut gpui::Context<Self>) {
        let st = &mut self.aux.market.skill;
        st.page = page;
        st.gen_ix += 1;
        st.loading = true;
        st.error = None;
        st.sec_pending = true;
        let gen_ix = st.gen_ix;
        let query = st.query.clone();
        let sort = st.sort.server_key().map(|s| s.to_string());
        let want_recent = page == 1;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let fetched = cx
                .background_executor()
                .spawn(async move {
                    let (total, page) =
                        skillhub::search(&query, sort.as_deref().unwrap_or("downloads"), page)?;
                    let recent = if want_recent {
                        skillhub::search_recent(RECENT_N).unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    Ok::<_, String>((total, page, recent))
                })
                .await;
            let (total, entries, recent) = match fetched {
                Ok(v) => v,
                Err(e) => {
                    let _ = this.update(cx, |c, cx| c.skill_fail(gen_ix, e, cx));
                    return;
                }
            };
            let ok = this
                .update(cx, |c, cx| c.skill_land(gen_ix, total, entries, recent, cx))
                .is_ok();
            if !ok {
                return;
            }
            let slugs = this
                .update(cx, |c, _| {
                    if c.aux.market.skill.gen_ix != gen_ix {
                        return Vec::new();
                    }
                    c.aux
                        .market
                        .skill
                        .entries
                        .iter()
                        .filter(|e| !c.aux.market.skill.sec.contains_key(&e.slug))
                        .map(|e| e.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if slugs.is_empty() {
                return;
            }
            let filled = cx
                .background_executor()
                .spawn(async move { skillhub::fill_security(&slugs) })
                .await;
            let _ = this.update(cx, |c, cx| c.skill_sec_land(gen_ix, filled, cx));
        })
        .detach();
    }

    fn skill_fail(&mut self, gen_ix: u64, err: String, cx: &mut gpui::Context<Self>) {
        if gen_ix != self.aux.market.skill.gen_ix {
            return;
        }
        self.aux.market.skill.loading = false;
        self.aux.market.skill.sec_pending = false;
        self.aux.market.skill.error = Some(err);
        cx.notify();
    }

    fn skill_land(
        &mut self,
        gen_ix: u64,
        total: usize,
        entries: Vec<skillhub::Entry>,
        recent: Vec<skillhub::Entry>,
        cx: &mut gpui::Context<Self>,
    ) {
        if gen_ix != self.aux.market.skill.gen_ix {
            return;
        }
        let st = &mut self.aux.market.skill;
        st.loading = false;
        st.error = None;
        st.total = total;
        st.entries = entries;
        if !recent.is_empty() {
            st.recent = recent;
        }
        cx.notify();
    }

    fn skill_sec_land(
        &mut self,
        gen_ix: u64,
        table: std::collections::HashMap<String, bool>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.aux.market.skill.sec_pending = false;
        if gen_ix != self.aux.market.skill.gen_ix {
            return;
        }
        self.aux.market.skill.sec.extend(table);
        cx.notify();
    }
}

/// 安装阻塞段（后台线程跑）：下载 zip → 解压到 `agent_dir/skills/<slug>/`。
/// zip 根 = 技能根（SKILL.md 在顶层）；重装 = 先清目标再解。
/// 解压后校验 SKILL.md 存在，防把杂物目录当技能。
fn skill_install_blocking(slug: &str, target_root: &std::path::Path) -> Result<(), String> {
    let bytes = skillhub::download_zip(slug)?;
    unzip_skill(&bytes, &target_root.join(slug))
}

/// zip 解压（zip crate 的 `extract` 自带路径清洗防 zip-slip）。
fn unzip_skill(bytes: &[u8], target: &std::path::Path) -> Result<(), String> {
    let mut ar =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("zip: {e}"))?;
    if target.exists() {
        std::fs::remove_dir_all(target).map_err(|e| format!("清理旧目录失败: {e}"))?;
    }
    std::fs::create_dir_all(target).map_err(|e| format!("建目录失败: {e}"))?;
    ar.extract(target).map_err(|e| format!("解压失败: {e}"))?;
    if !target.join("SKILL.md").is_file() {
        return Err(tr("market.skill.no_skill_md").to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个内存 zip（root: SKILL.md + a.txt）。
    fn make_zip(files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opt: zip::write::FileOptions<'_, ()> = zip::write::FileOptions::default();
            for (name, body) in files {
                w.start_file(*name, opt.clone()).unwrap();
                std::io::Write::write_all(&mut w, body.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn unzip_lays_files_flat_and_requires_skill_md() {
        let dir = std::env::temp_dir().join(format!("pf-skill-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bytes = make_zip(&[("SKILL.md", "---\nname: t\n---\nhi"), ("refs/api.md", "x")]);
        unzip_skill(&bytes, &dir).unwrap();
        assert!(dir.join("SKILL.md").is_file());
        assert!(dir.join("refs").join("api.md").is_file());
        // 重装覆盖：再解一次不炸
        unzip_skill(&bytes, &dir).unwrap();
        // 缺 SKILL.md 的包拒收
        let dir2 = std::env::temp_dir().join(format!("pf-skill-test2-{}", std::process::id()));
        let bad = make_zip(&[("only.txt", "x")]);
        assert!(unzip_skill(&bad, &dir2).is_err());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn install_target_under_agent_skills() {
        let (root, target) = super::super::install_target("tencent-docs");
        assert!(root.ends_with("skills"));
        assert!(target.ends_with("tencent-docs"));
        assert!(target.starts_with(&root));
    }
}
