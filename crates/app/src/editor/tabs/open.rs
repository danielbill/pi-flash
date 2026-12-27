//! 文件 tab 打开路由（自 tabs.rs 外移）：路径 → 编辑器 kind 判定 →
//! file_cache 装载/复用。

use super::*;

/// 047-P2-2：文件 tab soft cap。达到即从最旧起逐出一个非脏 tab（全脏
/// 放行）；`TABS_SAVE_CAP=32` 恢复带与此无关，不动。
const FILE_TAB_CAP: usize = 64;

/// 逐出对象选择（纯函数，tests 锁口径）：有序表头起第一个非脏
/// File tab 的路径——脏/冲突跳过（谓词即 [`Chat::file_tab_dirty`]，
/// 口径同 close），非 File tab 不参与也不拦路；全脏/无 File → None
/// （放行）。**序取 panel_tabs 视觉序（= 打开序），与 file_cache
/// HashMap 无关**——HashMap 无序，不可作逐出序。模块级自由函数（非
/// impl 关联函数）：tests 经 `super::open::` 导入。
pub(super) fn eviction_victim<'a>(
    tabs: &'a [PanelTab],
    dirty: &dyn Fn(&Path) -> bool,
) -> Option<&'a Path> {
    tabs.iter().find_map(|t| match t {
        PanelTab::File(p) if !dirty(p) => Some(p.as_path()),
        _ => None,
    })
}

impl Chat {
    /// v54.4：文件打开路由——统一打开为内容区 tab，主体渲染与编辑器配置
    /// 由 kind handler 决定（未注册类型走默认文本 kind）。html/htm 直接
    /// 开源码（2026-10-12 二改拍板，不再旁路系统浏览器；浏览器入口保留在
    /// 右键菜单首位文件动作）。
    ///
    /// 023 改版：编辑器实体懒创建（InputState::new 要 window，本调用链
    /// 没有——渲染帧在 content.rs 里补），二进制/超限文件提示不打开。
    pub(crate) fn open_file_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // 消息文本/远程插件可能传来相对路径：统一按 cwd 绝对化（已开复用
        // 的 same_path 比较与磁盘读取都基于绝对形态）
        // 分隔符先归一（2026-11-15 报障，pi-flash-8db3）：chips/markdown/
        // 插件常传来 `文章/7 前沿论文\x.md`、`D:/x/y.md` 这类形态，相对
        // join 与绝对直传都会把混写带进 tab 身份、状态条与资源管理器
        // ——统一到平台分隔符再走。挂载式路径（git-bash `/d/x`、WSL
        // `/mnt/d/x`）先转盘符再归一：`is_absolute()` 与下面相对 join
        // 都在转换后的形态上判定（2026-12-27 报障，点击文件「读取失败
        // D:\d\...」os error 3）
        let raw = crate::services::workspace::msys_to_win(&path.to_string_lossy());
        let path = std::path::PathBuf::from(crate::services::workspace::normalize_seps(&raw));
        let path = if path.is_absolute() {
            path
        } else {
            // 相对路径按当前项目绝对化；无项目态无从解析，拒绝打开
            let Some(cwd) = self.ws.cwd.clone() else {
                return;
            };
            cwd.join(path)
        };
        const MAX: u64 = 10 * 1024 * 1024;
        if let Ok(md) = std::fs::metadata(&path) {
            // 目录不是编辑器对象：资源管理器打开（zed 路径链接同型）。
            // 消息里的项目根/目录路径、插件误传都落这里——Windows 上
            // fs::read 目录 = ERROR_ACCESS_DENIED (5)，不再冒出误导性的
            // 「读取失败：拒绝访问」（2026-11-04 pf_test 项目根路径实案）
            if md.is_dir() {
                crate::services::shell_open::open_in_explorer(&path);
                return;
            }
            if md.len() > MAX {
                self.set_status(
                    format!(
                        "{}：{}",
                        crate::i18n::tr("file_view.too_large"),
                        path.display()
                    ),
                    cx,
                );
                return;
            }
        }
        // 已打开则直接切过去（Zed 行为）：不重读磁盘、不整文重灌——那会
        // 复位滚动/光标，并在大文件上冻结数百毫秒。外部改动由 fs watcher
        // 负责：cwd 内文件走 cwd 的递归 watch，cwd 外文件由
        // retain_file_watches 按所在目录单挂监听，两边信号都经
        // check_external_file_changes 按 disk_sig 复查后自动重载/标冲突。
        if let Some(ix) = self
            .ws
            .panel_tabs
            .iter()
            .position(|t| matches!(t, PanelTab::File(p) if same_path(p, &path)))
        {
            self.activate_panel_tab(ix, cx);
            self.set_content_view(ContentView::File);
            self.ws.pending_focus_file = Some(path.clone());
            cx.notify();
            return;
        }
        // 047-P2-2：soft cap——先逐旧再开新。已开的走上面的复用路（不
        // 计数不触发）；启动恢复路直调 load_file_tab_core 不经过这里，
        // 其上限由 TABS_SAVE_CAP 管。
        if let Some(name) = self.evict_oldest_file_tab_if_full(cx) {
            self.set_status(
                crate::i18n::tf("mem.editor_tab_evicted", &[("name", name)]),
                cx,
            );
        }
        // 装载 + 挂带（读盘/解码/入缓存/单文件监听），不激活不切视图
        // ——与启动 tab 恢复共用同一条装载路（pi-flash-weia）
        if !self.load_file_tab_core(path.clone(), cx) {
            return;
        }
        let ix = self.ws.panel_tabs.len() - 1;
        self.activate_panel_tab(ix, cx);
        self.set_content_view(ContentView::File);
        cx.notify();
    }

    /// soft cap 逐出：File tab 达 [`FILE_TAB_CAP`] 时按 tabs 域有序表丢
    /// 最旧非脏 tab（`discard_file_tab` 无提示丢弃）；全脏返回 None 放行
    /// ——soft cap 不硬拒。返回被逐 tab 的文件名供 toast。一次至多逐
    /// 一个：File tab 唯一 push 点是 [`Self::load_file_tab_core`]，每次
    /// 调用计数恰 +1，逐一个即回落 cap-1，新 tab 开完正好顶回 cap。
    fn evict_oldest_file_tab_if_full(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let file_tabs = self
            .ws
            .panel_tabs
            .iter()
            .filter(|t| matches!(t, PanelTab::File(_)))
            .count();
        if file_tabs < FILE_TAB_CAP {
            return None;
        }
        let victim =
            eviction_victim(&self.ws.panel_tabs, &|p| self.file_tab_dirty(p))?.to_path_buf();
        let name = victim
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| victim.display().to_string());
        self.discard_file_tab(&victim, cx);
        Some(name)
    }

    /// 文件 tab 装载核心：读盘 + kind 认领/文本解码 + 入 file_cache +
    /// cwd 外单文件监听重算 + tab 带挂尾。**不激活、不切视图、不落盘**
    ///（open_file_tab 与启动恢复共用；激活语义两路不同：用户点开要
    /// 前台+焦点，恢复路最后按存档统一复位）。读失败落状态条返回 false。
    pub(super) fn load_file_tab_core(&mut self, path: PathBuf, cx: &mut Context<Self>) -> bool {
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                // 带上完整路径：消息里的路径点击失败（相对解析/拼写/盘符），
                // 没有路径无法定位是哪个文件没打开。
                // 目录漏进来（open_file_tab 守卫与读取间的竞态/恢复路）：
                // Windows fs::read 目录报「拒绝访问 (os error 5)」，直译会
                // 误导排障——换目录提示（2026-11-04 pf_test 实案）
                let detail = if path.is_dir() {
                    crate::i18n::tr("file_view.is_dir").to_string()
                } else {
                    e.to_string()
                };
                self.set_status(
                    format!(
                        "{} {}: {}",
                        crate::i18n::tr("file_view.read_failed"),
                        path.display(),
                        detail
                    ),
                    cx,
                );
                return false;
            }
        };
        // 打开路由对齐 zed ProjectItemRegistry 逆序尝试：图片类 kind 先认领
        // （ImageItem::try_open 先于 editor），认领失败/文本类 kind 落文本
        // 管线（decode_text），Binary → 无法打开灰屏（InvalidItemView 同构）
        // ——不再「含 NUL 一律灰屏」，png/bmp 等真图片由此可开。
        let kind = crate::editor::kind::kind_of(&path);
        let mut ft = FileTab::from_disk(String::new());
        if let Some(format) = kind.try_binary(&bytes) {
            // 图片查看 tab（zed ImageView）：无缓冲，保存/冲突检测按 binary 位跳过
            ft.binary = true;
            ft.image = Some(format);
            // 数据一次持有（zed ImageItem.image 同构）：渲染帧克隆 Arc 零 IO；
            // 旧实现每帧 fs::read + 全量内容 hash，gif 播帧期间每帧重读重散列
            let image = std::sync::Arc::new(gpui::Image::from_bytes(format, bytes));
            // 同步头解析（µs 级）：占位棋盘格即刻有真实宽高
            ft.image_meta = crate::editor::image_meta::ImageMeta::header(&image.bytes);
            // 后台单帧解码补色型（zed load_image_metadata 异步同构）——大图
            // 不拦开屏；完成后回填 file_cache，状态栏补「N channels」段
            let image_for_meta = image.clone();
            let meta_path = path.clone();
            cx.spawn(async move |this, cx| {
                let colors = cx
                    .background_executor()
                    .spawn(async move {
                        crate::editor::image_meta::ImageMeta::colors_of(&image_for_meta.bytes)
                    })
                    .await;
                this.update(cx, |c, cx| {
                    if let Some(ft) = c.ws.file_cache.get_mut(&meta_path) {
                        ft.image_meta = ft.image_meta.map(|mut m| {
                            m.colors = colors;
                            m
                        });
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            ft.image_data = Some(image);
        } else {
            // 文本管线：zed decode_text 同款——BOM/UTF-16/chardetng 嗅探；
            // 二进制判败 → 灰屏 tab 照开让用户看见是哪个文件，主体渲染
            // 「无法打开 {ext} 类型文件」（view.rs unsupported_body）
            match crate::editor::file_content::decode_text(bytes) {
                Ok(decoded) => {
                    ft = FileTab::from_disk(decoded.text);
                    ft.encoding = decoded.encoding;
                    ft.has_bom = decoded.has_bom;
                    // 026：双态类默认视图由 kind 决定（md 源码 / 表格=表格视图）
                    ft.md_source = kind.default_source_mode();
                }
                Err(_) => {
                    ft.binary = true;
                }
            }
        }
        let binary = ft.binary;
        if binary {
            // 二进制（图片/无法打开）没有行可跳：搜索结果里点到它时清掉
            // 待跳请求，免得滞留在同路径的下一次文本打开上
            self.ws.pending_jump = None;
        } else {
            ft.disk_sig = file_sig(&path);
        }
        self.ws.file_cache.insert(path.clone(), ft);
        if !binary {
            self.ws.pending_focus_file = Some(path.clone());
        }
        self.ws.panel_tabs.push(PanelTab::File(path));
        // cwd 外文件：按所在目录补一条单文件监听（否则磁盘改了不同步）
        self.retain_file_watches();
        true
    }
}
