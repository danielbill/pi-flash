//! 未提交变更 diff 页（039；Zed `Uncommitted Changes` ProjectDiff 同位）。
//!
//! 与 Zed 的路线差异（调研结论 2026-12-29）：Zed 走 multi_buffer excerpt
//! 投影 + BufferDiff 增量（3~4 万行地基），PF 走**快照渲染**——后台一把
//! `git diff HEAD -- .` 拿 unified patch → [`parse::parse_unified`] 单列
//! 模型 → vlist 等高行渲染。无 Anchor/乐观 pending，刷新即整页重算。
//!
//! 语义口径（用户定案）：
//! - 入口唯一 = 点击「只看变更」文件条目（`open_git_diff_tab`）；
//! - 本页 checkbox / Stage All = **真实 git 暂存区**（对齐 Zed）；文件树
//!   「只看变更」勾选同样派生自暂存区（2026-12-30 统一，旧 commit_pick
//!   本地集退役）——两视图勾选/提交天然联动；
//! - Commit = 提交暂存区并推送（2026-12-29 定案：先 commit 再后台
//!   push 所有已提交内容，失败 toast）；
//! - 一期渲染 = 红绿底白字，无语法高亮、无行内折叠 hunk。

mod parse;
mod render;

pub(crate) use render::page;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{Context, prelude::*};

use crate::Chat;
use crate::services::git::{self, GitStatus};
use crate::session::diff::CellKind;

/// diff 行高 = 文件字体一行（Zed 同款；文件头卡更高，list 可变行高）
pub(crate) fn diff_line_h() -> f32 {
    (crate::appearance::file_font().size * 1.5).round()
}

/// 单列 diff 行：双行号（旧/新）+ 文本。渲染只用新行号（2026-12-29
/// 单列化），old_no 保留给解析单测与未来 Split 双栏样式。
#[derive(Debug, Clone)]
pub(crate) struct ULine {
    #[allow(dead_code)]
    pub(crate) old_no: Option<u64>,
    pub(crate) new_no: Option<u64>,
    pub(crate) kind: CellKind,
    pub(crate) text: String,
}

/// 顺序流行：@@ 带保留作导航锚（032 split 解析器刻意丢弃，本页要）。
#[derive(Debug, Clone)]
pub(crate) enum URow {
    Hunk(String),
    Line(ULine),
}

/// 一个文件的 diff 快照。`path` = 仓库相对路径（展示/折叠键/定位键）；
/// `add/del` = 从行直接数（免一次 numstat 子进程）；`staged`/`deleted`
/// 取自 status（Open File 按钮与 checkbox 的依据）。
#[derive(Debug, Clone)]
pub(crate) struct UDiffFile {
    pub(crate) path: String,
    pub(crate) old_path: Option<String>,
    pub(crate) rows: Vec<URow>,
    pub(crate) add: u32,
    pub(crate) del: u32,
    pub(crate) binary: bool,
    pub(crate) staged: bool,
    pub(crate) deleted: bool,
}

/// 展平后的渲染行：vlist 按下标取行。
#[derive(Debug, Clone)]
pub(crate) struct DiffRow {
    pub(crate) file: usize,
    pub(crate) kind: DiffRowKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiffRowKind {
    /// 文件头（折叠 chevron + 路径 + 统计 + 暂存 checkbox + Open File）
    Header,
    /// `rows` 下标（Hunk 带或 diff 行）
    Row(usize),
}

// ---------------------------------------------------------------------------
// 数据面：打开 / 刷新 / 换入 / 展平
// ---------------------------------------------------------------------------

impl Chat {
    /// 打开（或激活）未提交变更 tab，可选定位到某文件。单例（Search 同款）。
    pub(crate) fn open_git_diff_tab(&mut self, target: Option<PathBuf>, cx: &mut Context<Self>) {
        self.ws.diff_target = target;
        let existing = self
            .ws
            .panel_tabs
            .iter()
            .position(|t| matches!(t, crate::PanelTab::GitDiff));
        match existing {
            Some(ix) => {
                self.activate_panel_tab(ix, cx);
                self.set_content_view(crate::ContentView::GitDiff);
            }
            None => {
                self.ws.panel_tabs.push(crate::PanelTab::GitDiff);
                let ix = self.ws.panel_tabs.len() - 1;
                self.activate_panel_tab(ix, cx);
                self.set_content_view(crate::ContentView::GitDiff);
            }
        }
        self.refresh_diff(cx);
        cx.notify();
    }

    /// 刷新 diff 数据（后台换入，gen+root 双守卫同 refresh_git）。tab 未开
    /// 且无定位目标时跳过——fs watch 泵每 150ms 都会喊一次，别空烧子进程。
    pub(crate) fn refresh_diff(&mut self, cx: &mut Context<Self>) {
        // 换根/根消失的清空**必须在早退之前**：tab 关着的时候切树根（点另一个
        // 项目）原本一走早退就什么都不清，旧根的行与路径口径全留在内存；
        // 重新打开 diff 页时要是赶在后台刷新落地前点了勾选，路径按旧根算、
        // cwd 按新根，树根又是仓库子目录就多一层前缀 → pathspec 不匹配
        // （2026-12 观宏知微实测：mynotes + 树根 mynotes/20观宏知微）。
        let cur_root = self.ws.tree_root.clone().unwrap_or_default();
        if self.ws.diff_files_root != cur_root {
            // 行表 diff_rows / 列表 diff_list_state **不在这里清**：二者只由
            // 紧随其后的 rebuild_diff_rows 从文件集重建并整体换入（2026-12-09
            // 切项目开 diff 内存 4G 事故：这里单独把 diff_rows 换成空表，
            // 重建时 old 取了 diff_rows.len()=0 → splice(0..0, n) 变前插，
            // 旧项目 46 万行永久残留在 ListState 里，见 rebuild_diff_rows）
            self.ws.diff_files = Arc::new(Vec::new());
            self.ws.diff_add_del = (0, 0);
            self.ws.diff_collapsed.clear();
            self.ws.diff_files_root = cur_root;
            self.ws.diff_loading = false;
            cx.notify();
        }
        let tab_open = self
            .ws
            .panel_tabs
            .iter()
            .any(|t| matches!(t, crate::PanelTab::GitDiff));
        if !tab_open && self.ws.diff_target.is_none() {
            return;
        }
        // 在途合并（同 refresh_git）：连发信号/定位点击只标 dirty，
        // 落地后补一轮，不叠加全量重跑
        if self.ws.diff_refresh_inflight {
            self.ws.diff_refresh_dirty = true;
            return;
        }
        let Some(root) = self.ws.tree_root.clone() else {
            // 无项目态：上面已清空。在途标志只在真正起后台任务之前置位——
            // 早退前就置 true 而落地回调永不再来 = 之后刷新全部被在途合并
            // 吞掉（refresh_git 同款，2026-12-09 一起改）
            return;
        };
        self.ws.diff_refresh_inflight = true;
        self.ws.diff_refresh_gen += 1;
        let seq = self.ws.diff_refresh_gen;
        self.ws.diff_loading = true;
        cx.spawn(async move |this, cx| {
            let (files, _) = {
                let root_bg = root.clone();
                cx.background_spawn(async move { fetch_diff(&root_bg) })
                    .await
            };
            let _ = this.update(cx, |chat, cx| {
                // 无论过期与否先摘在途标志；期间有信号排队则补一轮
                chat.ws.diff_refresh_inflight = false;
                let dirty = std::mem::take(&mut chat.ws.diff_refresh_dirty);
                if chat.ws.diff_refresh_gen != seq
                    || chat.ws.tree_root.as_deref() != Some(root.as_path())
                {
                    if dirty {
                        chat.refresh_diff(cx);
                    }
                    return;
                }
                chat.ws.diff_loading = false;
                // 行号 gutter 只在此处算一次（渲染帧只读 ws.diff_gutter_widest）
                chat.ws.diff_gutter_widest = files
                    .iter()
                    .map(|f| {
                        f.rows
                            .iter()
                            .filter_map(|r| match r {
                                URow::Line(l) => l.new_no,
                                _ => None,
                            })
                            .max()
                            .unwrap_or(0)
                    })
                    .max()
                    .unwrap_or(0);
                let total_add = files.iter().map(|f| f.add as u64).sum();
                let total_del = files.iter().map(|f| f.del as u64).sum();
                chat.ws.diff_files = Arc::new(files);
                chat.ws.diff_add_del = (total_add, total_del);
                chat.rebuild_diff_rows();
                // 一次性定位：滚到目标文件头并清旗标（target 也可以是
                // 目录——文件树点目录条目时定位到目录内首个变更文件）
                if let Some(target) = chat.ws.diff_target.take() {
                    let ix = chat.ws.diff_rows.iter().position(|r| {
                        r.kind == DiffRowKind::Header
                            && chat
                                .ws
                                .diff_files
                                .get(r.file)
                                .is_some_and(|f| root.join(&f.path).starts_with(&target))
                    });
                    if let Some(ix) = ix {
                        chat.ws.diff_list_state.scroll_to(gpui::ListOffset {
                            item_ix: ix,
                            offset_in_item: gpui::px(0.),
                        });
                    }
                }
                cx.notify();
                // 在途期间的信号合并为补刷一轮
                if dirty {
                    chat.refresh_diff(cx);
                }
            });
        })
        .detach();
    }

    /// 折叠/展开一个文件头（键 = 相对路径）。
    pub(crate) fn diff_toggle_collapse(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.ws.diff_collapsed.remove(path) {
            self.ws.diff_collapsed.insert(path.to_string());
        }
        self.rebuild_diff_rows();
        cx.notify();
    }

    /// Stage / Unstage 一个文件（真实暂存区；后台跑完 git 面与本页一起刷）。
    /// 乐观翻转（Zed GitStore 乐观 pending 的快照版等价物）：勾选/全选
    /// 点击瞬间先改内存 staged 并重绘（checkbox/统计 (n)/全部勾选文案
    /// 立即变），git 子进程后台跑，完成后 refresh_git+refresh_diff 用
    /// 真实结果对账——失败时刷新自动回滚成真相。git diff HEAD 内容与
    /// index 无关（+a−b 不变），乐观期唯一会变的只有 staged 布尔，
    /// 渲染必然正确。paths 空 = 全量（Stage All 链）。
    fn optimistic_flip(&mut self, paths: &[PathBuf], stage: bool, cx: &mut Context<Self>) {
        let all = paths.is_empty();
        let mut diff_v = (*self.ws.diff_files).clone();
        let mut hit = false;
        for f in diff_v.iter_mut() {
            // diff 页存仓库相对路径，调用方传绝对路径：后缀匹配兑容
            let matched = all
                || paths.iter().any(|p| {
                    let (ps, fs) = (p.to_string_lossy(), f.path.as_str());
                    ps.eq_ignore_ascii_case(fs) || ps.to_lowercase().ends_with(&fs.to_lowercase())
                });
            if matched && f.staged != stage {
                f.staged = stage;
                hit = true;
            }
        }
        if hit {
            self.ws.diff_files = Arc::new(diff_v);
        }
        // 文件树镜像（GitFile.path = 绝对路径）：同步翻，勾选列/(n) 同帧变
        let mut ghit = false;
        for g in self.ws.git_files.iter_mut() {
            let matched = all
                || paths.iter().any(|p| {
                    let (ps, gs) = (
                        p.to_string_lossy().to_lowercase(),
                        g.path.to_string_lossy().to_lowercase(),
                    );
                    ps == gs || ps.ends_with(&gs) || gs.ends_with(&ps)
                });
            if matched && g.staged != stage {
                g.staged = stage;
                ghit = true;
            }
        }
        if hit || ghit {
            cx.notify();
        }
    }

    pub(crate) fn diff_stage_file(&mut self, path: &str, stage: bool, cx: &mut Context<Self>) {
        let Some(root) = self.ws.tree_root.clone() else {
            return;
        };
        let rel = PathBuf::from(path);
        // 乐观先行：点击同帧翻转 UI，git 后台跑完再对账（2026-12-30）
        self.optimistic_flip(&[rel.clone()], stage, cx);
        let cwd_err = root.clone();
        // 串行锁（Zed 唯一 keyed job 写 index）：连点 stage→unstage 排队
        // 跑，不并发撞 index.lock
        let write_lock = self.ws.git_write_lock.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let _g = write_lock.lock().unwrap_or_else(|e| e.into_inner());
                    if stage {
                        git::git_stage(&cwd_err, &rel)
                    } else {
                        git::git_unstage(&cwd_err, &rel)
                    }
                })
                .await;
            let _ = this.update(cx, |chat, cx| match res {
                Ok(()) => {
                    chat.refresh_git(cx);
                    chat.refresh_diff(cx);
                    cx.notify();
                }
                Err(e) => {
                    chat.set_status(e, cx);
                }
            });
        })
        .detach();
    }

    /// 批量勾选（文件树目录三态/子树勾选）：一次子进程 stage/unstage
    /// 整组，完成后双刷新（git 面板 git_files + diff 页快照）——勾选即
    /// 暂存模型下两视图共用同一真实暂存区。
    pub(crate) fn diff_stage_paths(
        &mut self,
        paths: Vec<PathBuf>,
        stage: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.ws.tree_root.clone() else {
            return;
        };
        if paths.is_empty() {
            return;
        }
        // 乐观先行（同 diff_stage_file）
        self.optimistic_flip(&paths, stage, cx);
        // 串行锁（同 diff_stage_file）
        let write_lock = self.ws.git_write_lock.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let _g = write_lock.lock().unwrap_or_else(|e| e.into_inner());
                    if stage {
                        git::git_stage_many(&root, &paths)
                    } else {
                        git::git_unstage_many(&root, &paths)
                    }
                })
                .await;
            let _ = this.update(cx, |chat, cx| match res {
                Ok(()) => {
                    chat.refresh_git(cx);
                    chat.refresh_diff(cx);
                    cx.notify();
                }
                Err(e) => {
                    chat.set_status(e, cx);
                }
            });
        })
        .detach();
    }

    /// Stage All（`git add -A`）/ Unstage All（`git reset -q`）。
    pub(crate) fn diff_stage_all(&mut self, stage: bool, cx: &mut Context<Self>) {
        let Some(root) = self.ws.tree_root.clone() else {
            return;
        };
        // 乐观先行（同 diff_stage_file）：全选钮点击零迟滞
        self.optimistic_flip(&[], stage, cx);
        // 串行锁（同 diff_stage_file）
        let write_lock = self.ws.git_write_lock.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let _g = write_lock.lock().unwrap_or_else(|e| e.into_inner());
                    if stage {
                        git::git_stage_all(&root)
                    } else {
                        git::git_reset_all(&root)
                    }
                })
                .await;
            let _ = this.update(cx, |chat, cx| match res {
                Ok(()) => {
                    chat.refresh_git(cx);
                    chat.refresh_diff(cx);
                    cx.notify();
                }
                Err(e) => {
                    chat.set_status(e, cx);
                }
            });
        })
        .detach();
    }

    /// 折叠/展开全部文件头（工具条「折叠全部」钮：全部已折叠时变展开）。
    pub(crate) fn diff_collapse_all(&mut self, cx: &mut Context<Self>) {
        let all_folded = !self.ws.diff_files.is_empty()
            && self
                .ws
                .diff_files
                .iter()
                .all(|f| self.ws.diff_collapsed.contains(&f.path));
        self.ws.diff_collapsed.clear();
        if !all_folded {
            for f in self.ws.diff_files.iter() {
                self.ws.diff_collapsed.insert(f.path.clone());
            }
        }
        self.rebuild_diff_rows();
        cx.notify();
    }

    /// 数据/折叠集变化后重建展平行表（行数变，同步 splice 重测）。行表与
    /// ListState 的**唯一写点**，见 [`flatten_rows`]。
    fn rebuild_diff_rows(&mut self) {
        self.ws.diff_rows = flatten_rows(
            &self.ws.diff_files,
            &self.ws.diff_collapsed,
            &self.ws.diff_list_state,
        );
    }
}

/// 展平 + 换入：每文件 1 个 Header，未折叠则每行 1 个 Row；返回新行表，
/// 并把 `state` 的条目**整体**换成新行表——splice 的 old 段取列表侧计数
/// `item_count()`，不取「上一份行表的长度」。虚拟列表的槽位只认列表侧
/// 结构（gpui.md 同名节）：只要 old 与列表实际条目数对不上，差额就是永久
/// 残留——2026-12-09 事故形态：换根清空后 old=0，`splice(0..0, n)` 成了
/// 前插，story-factory 的 46 万行残留在列表尾部；下一个项目首次开 diff
/// 那一帧，render_row 对越界残留返回 0 高度占位，gpui::list 前向循环靠
/// 累计高度终止、在 0 高度区永不满足 → 几十万残留项全渲染一遍，全局
/// 元素 arena 撑到 GB 级且不回收（arena chunk 只 reset 不释放），切一轮
/// 涨一轮，5 轮 10G OOM。
fn flatten_rows(
    files: &[UDiffFile],
    collapsed: &std::collections::HashSet<String>,
    state: &gpui::ListState,
) -> Arc<Vec<DiffRow>> {
    let mut v = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        v.push(DiffRow {
            file: fi,
            kind: DiffRowKind::Header,
        });
        if collapsed.contains(&f.path) {
            continue;
        }
        for (ri, _) in f.rows.iter().enumerate() {
            v.push(DiffRow {
                file: fi,
                kind: DiffRowKind::Row(ri),
            });
        }
    }
    let rows = Arc::new(v);
    state.splice(0..state.item_count(), rows.len());
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn file(path: &str, lines: usize) -> UDiffFile {
        parse::synth_untracked(path, Path::new(""), Some(&"a\n".repeat(lines)))
    }

    fn state() -> gpui::ListState {
        gpui::ListState::new(0, gpui::ListAlignment::Top, gpui::px(0.))
    }

    /// 行表与列表只经 flatten_rows 换入：条目数恒等于展平行数（含折叠）
    #[test]
    fn flatten_rows_keeps_list_in_sync() {
        let st = state();
        let files = vec![file("a.txt", 3), file("b.txt", 2)];
        let rows = flatten_rows(&files, &HashSet::new(), &st);
        assert_eq!(rows.len(), 1 + 3 + 1 + 2);
        assert_eq!(st.item_count(), rows.len());
        let collapsed: HashSet<String> = ["b.txt".into()].into();
        let rows = flatten_rows(&files, &collapsed, &st);
        assert_eq!(rows.len(), 5); // a 头 + 3 行 + b 头（折叠只去行，头保留）
        assert_eq!(st.item_count(), rows.len());
    }

    /// 回归（切项目开 diff 内存 4G）：换根清空后重建不得残留旧条目——
    /// 旧实现 old 取 diff_rows.len()，清空后 old=0 成前插，46 万行留在列表里
    #[test]
    fn flatten_rows_after_root_clear_drops_stale_items() {
        let st = state();
        let big = vec![file("big.txt", 50)];
        assert_eq!(flatten_rows(&big, &HashSet::new(), &st).len(), 51);
        assert_eq!(st.item_count(), 51);
        // 换根：文件集清空 → 行表 0、列表 0（不是 51 条残留）
        assert!(flatten_rows(&[], &HashSet::new(), &st).is_empty());
        assert_eq!(st.item_count(), 0);
        // 新项目行表换入后列表 = 新行数
        let small = vec![file("s.txt", 2)];
        let rows = flatten_rows(&small, &HashSet::new(), &st);
        assert_eq!(rows.len(), 3);
        assert_eq!(st.item_count(), rows.len());
    }
}

// ---------------------------------------------------------------------------
// 后台取数
// ---------------------------------------------------------------------------

/// 一次后台任务拿全 diff：patch 文本（HEAD 失败回退无 HEAD 仓库的双段）+
/// status（staged/deleted/untracked 标记）+ untracked 全+行合成。按路径
/// 排序保证条目序稳定（点条目定位/导航都依赖稳定序）。
fn fetch_diff(root: &Path) -> (Vec<UDiffFile>, (u64, u64)) {
    let patch = match git::git_diff_patch(root) {
        Ok(p) => p,
        Err(_) => String::new(),
    };
    let status = git::git_status_files(root);
    let mut files = parse::parse_unified(&patch);
    // patch 路径是仓库根相对，本页一律要树根相对（stage/unstage 拿它当
    // cwd 相对路径传）：树根是仓库子目录时必须重定基，与下面 status 侧
    // 的 strip_prefix(root) 同口径。
    parse::rebase_to_cwd(&mut files, git::git_cwd_prefix(root).as_deref());

    // status 对账：staged / deleted 标记 + 收集 untracked
    let mut staged_set: Vec<String> = Vec::new();
    let mut untracked: Vec<String> = Vec::new();
    for gf in &status {
        let Ok(rel) = gf.path.strip_prefix(root) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if gf.staged {
            staged_set.push(rel.clone());
        }
        if gf.status == GitStatus::Untracked && !gf.staged {
            untracked.push(rel);
        }
    }
    for f in &mut files {
        f.staged = staged_set.iter().any(|s| *s == f.path);
        // 删除文件：只有旧路径（--- 侧），无任何 + 行
        f.deleted = f.old_path.is_some()
            && f.add == 0
            && f.del > 0
            && f.rows
                .iter()
                .all(|r| matches!(r, URow::Line(l) if l.kind != CellKind::Added));
    }
    // untracked 合成（git diff 天然不含）；已暂存的新文件走 diff 正常出现
    for rel in untracked {
        if files.iter().any(|f| f.path == rel) {
            continue;
        }
        let content = std::fs::read_to_string(root.join(&rel)).ok();
        files.push(parse::synth_untracked(&rel, root, content.as_deref()));
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let add = files.iter().map(|f| f.add as u64).sum();
    let del = files.iter().map(|f| f.del as u64).sum();
    (files, (add, del))
}
