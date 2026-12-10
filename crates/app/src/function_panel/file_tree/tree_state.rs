//! 文件树 Chat 侧状态与命令：reveal/右键菜单（impl Chat #1）+ archive/restore
//! 树状态、rebuild_tree、fs watch（impl Chat #2）。视图渲染在
//! [`super::file_tree`]。自 file_tree.rs 拆出（090 重构）。

use super::*;

impl Chat {
    /// 行内改名前置（Zed project_panel 语义）：沿途展开祖先目录 + 把改名
    /// 行滚进视口。树右键菜单入口行本就可见（幂等）；编辑区右键菜单入口
    /// 可能该行还没展开/滚出视口，不做这些就没有输入框可编辑。
    pub(crate) fn reveal_tree_row(&mut self, path: &Path) {
        let Some(root) = self.ws.tree_root.clone() else {
            return;
        };
        let mut anc = path.parent().map(|p| p.to_path_buf());
        let mut opened = false;
        while let Some(p) = anc {
            if same_path(&p, &root) {
                break;
            }
            opened |= self.ws.expanded_dirs.insert(p.clone());
            anc = p.parent().map(|q| q.to_path_buf());
        }
        if opened {
            self.rebuild_tree();
        }
        // 「只看变更」/Pin 收藏夹视图可能不含目标（变更列表无未变更文件、
        // 收藏视图无未收藏行）：回退树模式
        if (self.ws.changes_only || self.ws.pin_view)
            && !self.ws.tree_rows.iter().any(|r| same_path(&r.path, path))
        {
            self.ws.changes_only = false;
            self.ws.pin_view = false;
            self.rebuild_tree();
            self.persist_ui();
        }
        // 滚动对齐 Zed project_panel 的 autoscroll（reveal 链的真实落点）：
        // scroll_to_item_with_offset 非 strict——目标已可见不动视口，出界才
        // 最小滚动；offset = 深度（sticky 祖先链行数，视口自顶收缩，目标居中
        // 于钉住链之下）。deferred 到下一帧 paint 按真实视口高夹紧执行——
        // gpui 偏移向下滚为负，此前手写正 y 的 set_offset 被夹回 0，长树
        // 永不跳转。
        let Some(ix) = self
            .ws
            .tree_rows
            .iter()
            .position(|r| same_path(&r.path, path))
        else {
            return;
        };
        let depth = self.ws.tree_rows[ix].depth;
        let handle = crate::ui::vlist::scroll_handle(FILE_TREE_LIST_ID);
        handle.scroll_to_item_with_offset(ix, gpui::ScrollStrategy::Center, depth);
    }

    /// 新建虚拟编辑行在 vlist 输出位里的落点（下标, 缩进深度）：Zed new_entry
    /// 虚拟行插在目标目录行下方、子项之前；目标 = 项目根时插列表顶（根下新
    /// 建目录按排序也落最顶）。目录行不在表里（理论不可达：open_file_new 已
    /// 沿途展开）兜底排表尾。渲染落点（tree_list_view edit_slot）与打开编辑
    /// 行时的自动滚动共用本公式，两处永不漂移。
    pub(crate) fn tree_new_edit_slot(&self, dir: &Path) -> (usize, usize) {
        if self
            .ws
            .tree_root
            .as_deref()
            .is_some_and(|cur| same_path(dir, cur))
        {
            return (0, 0);
        }
        self.ws
            .tree_rows
            .iter()
            .position(|r| r.is_dir && same_path(&r.path, dir))
            .map_or((self.ws.tree_rows.len(), 1), |ix| {
                (ix + 1, self.ws.tree_rows[ix].depth + 1)
            })
    }

    /// 文件标签激活时的树同步（PF 与 Zed 的分歧点：Zed 多 worktree 面板挂
    /// 多根，PF 单根树跟随激活标签）：文件在当前**树根**内只定位选中；属于
    /// 已知其它项目（psp.projects ∪ cwd）则切树根定位（2026-12-02 解绑：
    /// **只换树根 switch_tree_root**，不再完整切项目——旧实现走
    /// switch_project，会把 cwd 重置并把活跃聊天拽到该项目的最近会话；现
    /// 在 cwd 与会话原地不动）。插件面板/搜索/消息路径开文件都经这里。
    /// attachments 等游离文件两处都不沾则树不动。定位复用 reveal_tree_row。
    pub(crate) fn sync_tree_to_file(&mut self, path: &Path, cx: &mut gpui::Context<Self>) {
        let under_root = self
            .ws
            .tree_root
            .as_deref()
            .is_some_and(|root| services::workspace::is_under(path, root));
        if !under_root {
            let mut root = self
                .psp
                .projects
                .iter()
                .filter(|g| services::workspace::is_under(path, &g.path))
                .max_by_key(|g| g.path.components().count())
                .map(|g| g.path.clone());
            // psp.groups 尚未重建时的兑底：文件就在 cwd 里 → 根即 cwd
            if root.is_none()
                && let Some(cwd) = self.ws.cwd.as_deref()
                && services::workspace::is_under(path, cwd)
            {
                root = Some(cwd.to_path_buf());
            }
            let Some(root) = root else {
                return;
            };
            self.switch_tree_root(root, cx);
        }
        self.ws.tree_selected = Some(path.to_path_buf());
        self.reveal_tree_row(path);
    }

    // -----------------------------------------------------------------------
    // 标题项目下拉（树根跨项目快切）
    // -----------------------------------------------------------------------

    /// 标题左键 / 自动化 files.project_menu：开/收项目下拉。打开时键盘
    /// 高亮默认落当前项目（Enter 空转、↓ 即下一个）。
    pub(crate) fn toggle_tree_proj_menu(&mut self, cx: &mut gpui::Context<Self>) {
        if self.dlg.tree_proj_menu.take().is_some() {
            cx.notify();
            return;
        }
        let cur = self.ws.tree_root.clone();
        let sel = self
            .psp
            .projects
            .iter()
            .position(|g| {
                cur.as_deref()
                    .is_some_and(|c| same_ws(&g.path.to_string_lossy(), &c.to_string_lossy()))
            })
            .unwrap_or(0);
        self.dlg.tree_proj_menu = Some(crate::function_panel::TreeProjMenu { sel });
        cx.notify();
    }

    /// ↑/↓ 移动键盘高亮（钳位不回绕，model picker 同款）。
    pub(crate) fn tree_proj_menu_move(&mut self, delta: i32, cx: &mut gpui::Context<Self>) {
        let Some(m) = self.dlg.tree_proj_menu.as_mut() else {
            return;
        };
        let n = self.psp.projects.len();
        if n == 0 {
            return;
        }
        m.sel = ((m.sel as i32) + delta).clamp(0, n as i32 - 1) as usize;
        cx.notify();
    }

    /// Enter：应用当前高亮行。
    pub(crate) fn tree_proj_menu_apply(&mut self, cx: &mut gpui::Context<Self>) {
        let sel = match self.dlg.tree_proj_menu.as_ref() {
            Some(m) => m.sel,
            None => return,
        };
        self.tree_proj_menu_pick(sel, cx);
    }

    /// 点击行 / Enter 共用：切树的项目并收下拉。2026-12-02 用户定夺：树根
    /// 与 cwd 解绑——这里只换树根（switch_tree_root），**不再切 cwd、不再
    /// 恢复该项目最近会话**：「当前项目 ≡ 活跃会话的项目」不变量原样保留
    /// （2026-10-18 发错项目事故保的就是它；当年废除的「只改 cwd 不动会话」
    /// 与本次「只改树根不动 cwd」是镜像方向，事故条件不复存在）。会切 cwd/
    /// 恢复最近会话的真项目切换只剩显式入口：打开项目弹窗 / psp 项目行＋ /
    /// psp 项目菜单「打开文件夹」。旧根的选中条目与 021 多选标记集随切根
    /// 清空（switch_tree_root 内做）。
    pub(crate) fn tree_proj_menu_pick(&mut self, ix: usize, cx: &mut gpui::Context<Self>) {
        self.dlg.tree_proj_menu = None;
        let Some(g) = self.psp.projects.get(ix) else {
            return;
        };
        self.switch_tree_root(g.path.clone(), cx);
        cx.notify();
    }
}

// ---------------------------------------------------------------------------
// 文件树与 fs 监听方法（P3 自 main.rs impl Chat 拆入）
// ---------------------------------------------------------------------------

impl Chat {
    /// 归档当前项目的文件树状态（展开集合 + Pin 视图）→ 内存表 + 落盘
    /// （`__tree`）。调用点：切项目（remount 开头）、保存 UI 状态（关窗/退出）、
    /// Pin 视图开关。展开/折叠本身不即时落盘（高频动作，靠这些时机兜住）。
    pub(crate) fn archive_tree_state(&mut self) {
        let Some((key, cwd)) = self.ws.tree_owner.clone() else {
            return;
        };
        let mem = crate::TreeMemory {
            expanded: self.ws.expanded_dirs.clone(),
            pin: self.ws.pin_view,
        };
        crate::services::workspace::save_tree_state(
            &cwd.to_string_lossy(),
            &crate::services::workspace::TreeState {
                expanded: crate::services::workspace::tree_rel_paths(&cwd, &mem.expanded),
                pin: mem.pin,
            },
        );
        self.ws.tree_memory.insert(key, mem);
    }

    /// 恢复一个项目的文件树状态：内存表（本次会话切回过）→ 磁盘 `__tree`
    /// → 默认「只展开根」（对齐 Zed：打开项目默认展开 cwd）。失效条目在
    /// `tree_abs_paths` 里 prune（目录已删 / 项目外），恒含根。
    pub(crate) fn restore_tree_state(&mut self, cwd: &Path) {
        use crate::services::workspace as ws_store;
        let key = ws_store::same_ws_key(&cwd.to_string_lossy());
        let (expanded, pin) = match self.ws.tree_memory.get(&key) {
            Some(mem) => (mem.expanded.clone(), mem.pin),
            None => match ws_store::tree_state_for(&cwd.to_string_lossy()) {
                Some(st) => (ws_store::tree_abs_paths(cwd, &st.expanded), st.pin),
                // 无记录 = 默认态：只展开根（flatten 从这里 walk 出第一层）
                None => (std::collections::HashSet::from([cwd.to_path_buf()]), false),
            },
        };
        self.ws.expanded_dirs = expanded;
        self.ws.expanded_dirs.insert(cwd.to_path_buf());
        self.ws.tree_owner = Some((key, cwd.to_path_buf()));
        // Pin 视图按项目恢复；收藏清单为空时无意义（行为与 021 一致：退回树）
        self.ws.pin_view = pin && !self.ws.pinned.is_empty();
        if self.ws.pin_view {
            self.ws.changes_only = false;
        }
    }

    /// 文件树展平缓存重建（services::file_tree::flatten：每展开目录读一次
    /// 盘 + gitignore 过滤 + Zed 语义排序 + git 徽标回填）。展开/折叠、
    /// git 刷新、fs 事件、切项目后都走这里。三种视图各吃各的展平：
    /// pin_view → flatten_pins（收藏森林）/ changes_only → flatten_changes
    /// （git status 直出）/ 树 → flatten。
    pub(crate) fn rebuild_tree(&mut self) {
        // 无项目态：树恒空（占位 runtime 不挂任何工作区）
        let Some(root) = self.ws.tree_root.clone() else {
            self.ws.tree_rows = std::sync::Arc::new(Vec::new());
            return;
        };
        self.ws.tree_rows = std::sync::Arc::new(if self.ws.pin_view {
            services::file_tree::flatten_pins(
                &root,
                &self.ws.pinned,
                &self.ws.expanded_dirs,
                &self.ws.git_files,
            )
        } else if self.ws.changes_only {
            // 「只看变更」：git status 直出（不扫盘）。形态二分（onu1）：
            // Tree = 目录聚合树（默认，展开集复用 expanded_dirs）/
            // List = 021 二改的扁平表
            if self.ws.git_changes_tree {
                services::file_tree::flatten_changes_tree(
                    &root,
                    &self.ws.git_files,
                    &self.ws.expanded_dirs,
                )
            } else {
                services::file_tree::flatten_changes(&root, &self.ws.git_files)
            }
        } else {
            services::file_tree::flatten(&root, &self.ws.expanded_dirs, &self.ws.git_files)
        });
        // 021 多选标记集随树收口：外部删除的行出集（Zed worktree 事件
        // 同步 marked_entries 同语义；活动条目不在此清——行存在性在使用点
        // 复核是既有约定）
        let rows = self.ws.tree_rows.as_ref();
        self.ws
            .tree_marked
            .retain(|p| rows.iter().any(|r| same_path(&r.path, p)));
    }

    /// 变更树「自动展开」：把当前变更文件的全部祖先目录收进 expanded_dirs
    /// （不 rebuild，调用方自接）。调用点只有两类：
    /// ① refresh_git 首个**有数据**的回执（启动即有变更 → 开机展开；启动
    ///    时干净树、变更中途才出现 → 首次出现的那笔刷新补播种——种子若
    ///    空数据即烧掉，之后出现的变更目录永远折叠且树形态点目录是折叠
    ///    语义，实测 npm/bin 复现）；
    /// ② 进「只看变更」树形态 / List→Tree 切换（进视图 = 全展开，可预期）。
    /// 常规刷新（fs 事件连发）不再调：用户手动折叠跨刷新持久。
    pub(crate) fn seed_changes_tree_expand(&mut self) {
        let Some(root) = self.ws.tree_root.clone() else {
            return;
        };
        for f in &self.ws.git_files {
            let Ok(rel) = f.path.strip_prefix(&root) else {
                continue;
            };
            let mut dir = rel.parent();
            while let Some(d) = dir {
                if d.as_os_str().is_empty() {
                    break;
                }
                self.ws.expanded_dirs.insert(root.join(d));
                dir = d.parent();
            }
        }
    }

    /// 挂上 fs watcher（递归 watch **树根**；旧句柄 drop 即解除）。切树根/
    /// 切项目时重挂。事件由 startup::spawn_fs_watch_pump 合批后驱动
    /// refresh_git。
    pub(crate) fn attach_fs_watch(&mut self) {
        // 无项目态：无工作区监听
        let Some(root) = self.ws.tree_root.clone() else {
            self.ws.fs_watch = None;
            return;
        };
        self.ws.fs_watch = services::watcher::watch(&root, self.ws.fs_watch_tx.clone()).ok();
    }

    /// 023 外部改动检测的监听面维护（对齐 Zed 的 worktree 监听面）：
    /// - cwd 内文件：cwd 的**递归** watch 已覆盖；
    /// - cwd 外文件（Obsidian 库 / pick_open_files / 远程 FILE_OPEN）：此前
    ///   完全没监听——磁盘怎么改都没有信号，编辑器不跟随。现按**所在目录**
    ///   挂非递归 watch（Zed single-file worktree 同款），事件与 cwd 事件
    ///   走同一条通道合批，`check_external_file_changes` 按 disk_sig 复查。
    ///
    /// 打开/关闭文件 tab、切树根/切项目后调用；不再被任何打开文件需要的目录卸掉
    /// （句柄 drop = 停止监听），避免长期持有无关目录的监听。
    pub(crate) fn retain_file_watches(&mut self) {
        let mut wanted: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
        for t in &self.ws.panel_tabs {
            if let PanelTab::File(p) = t
                && let Some(dir) = p.parent()
                && !self
                    .ws
                    .tree_root
                    .as_deref()
                    .is_some_and(|root| services::workspace::is_under(dir, root))
            {
                wanted.insert(dir.to_path_buf());
            }
        }
        self.ws.file_watches.retain(|dir, _| wanted.contains(dir));
        for dir in wanted {
            if self.ws.file_watches.contains_key(&dir) {
                continue;
            }
            if let Ok(w) = services::watcher::watch_dir(&dir, self.ws.fs_watch_tx.clone()) {
                self.ws.file_watches.insert(dir, w);
            }
        }
    }

    // -----------------------------------------------------------------------
    // built-in terminal (pi-web TerminalPanel parity)
    // -----------------------------------------------------------------------

    pub(crate) fn load_project_files(&mut self) {
        // 无项目态：项目文件索引恒空
        let Some(cwd) = self.ws.cwd.clone() else {
            self.ws.project_files = Vec::new();
            return;
        };
        self.ws.project_files = walk_files(&cwd, 3, 400);
    }
}
