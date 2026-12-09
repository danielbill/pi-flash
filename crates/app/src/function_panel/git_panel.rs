//! git 提交域（038-2 重设计：git 面板废除，能力收敛进文件树「只看变更」
//! 视图——该视图进来即可勾选提交，见 file_tree.rs）。本文件只剩：
//! 统计行 + 底部提交区组件（git_stat_line / commit_section / error_line）
//! + Chat 上的 git 动作（refresh_git 9rk0 后台化 / git_push_branch /
//! git_commit_staged）。

use std::path::PathBuf;

use gpui::{MouseButton, SharedString, div, prelude::*, px, rgb};

use crate::Chat;
use crate::appearance::theme::Theme;
use crate::i18n::tr;

/// git 统计行（`⎇ branch | n 个文件 +a −b`）：文件树「只看变更」头行与
/// 039 diff 页 topbar 左侧共用同一组件（2026-12-30 用户定稿复用，禁另画）。
/// 无变更返回 None。布局边距（px/py/flex_shrink）由调用方自加。
pub(crate) fn git_stat_line(chat: &Chat, t: &'static Theme) -> Option<gpui::Div> {
    let n = chat.ws.git_files.len();
    if n == 0 {
        return None;
    }
    let (add, del) = chat.ws.git_add_del;
    let mut head = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(crate::appearance::ui_size(11.))
        .text_color(rgb(t.text_dim));
    if !chat.ws.branch.is_empty() {
        head = head
            .child(crate::ui::icon(
                "git-branch",
                f32::from(crate::appearance::ui_size(11.)),
                t.text_muted,
            ))
            .child(SharedString::from(chat.ws.branch.clone()))
            // 分隔符对齐 fn_bar（footer_bar.rs 同款）：两侧 4px、
            // 字号面板-1、面板字体、text_faint
            .child(
                div()
                    .mx(px(crate::ui::tokens::space::SP2))
                    .text_size(crate::appearance::ui_size(10.))
                    .font_family(crate::appearance::panel_font().family)
                    .text_color(rgb(t.text_faint))
                    .child(SharedString::from("|")),
            );
    }
    head = head.child(SharedString::from(crate::i18n::tf(
        "file_tree.files",
        &[("n", n.to_string())],
    )));
    if add > 0 {
        head = head.child(
            div()
                .text_color(rgb(crate::services::git::GitStatus::Added.color()))
                .child(SharedString::from(format!("+{add}"))),
        );
    }
    if del > 0 {
        head = head.child(
            div()
                .text_color(rgb(crate::services::git::GitStatus::Deleted.color()))
                .child(SharedString::from(format!("-{del}"))),
        );
    }
    Some(head)
}
use crate::services::git;
use crate::*;

// ---------------------------------------------------------------------------
// Chat actions
// ---------------------------------------------------------------------------

impl Chat {
    /// 后台 push 当前分支全部已提交内容（网络活不占帧路径）。失败除了
    /// 错误条保留 git 原始 stderr 外，另发固定口径 toast（提交&推送钮的
    /// 失败反馈）。
    pub(crate) fn git_push_branch(&mut self, cx: &mut Context<Self>) {
        // 推送过程不再写提示条（2026-12-30 用户拍板：推送中/推送完成都
        // 是多余提示行）；git_error 只承载真正的错误，成功时清残留
        // 提交区操作随树根走（2026-12-02 解绑）：变更面展示的是树根的 git
        // 状态，推/提也必须落在同一根上，否则跨项目浏览时提交的是另一个
        // 仓库（cwd），与所见不符
        let Some(root) = self.ws.tree_root.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            // push is network-bound: keep it off the frame path
            let r = cx
                .background_spawn(async move { git::git_push(&root) })
                .await;
            let _ = this.update(cx, |chat, cx| {
                match r {
                    Ok(_) => chat.ws.git_error = None,
                    Err(e) => {
                        // 错误条留原始 stderr 供排查；toast 发固定口径文案
                        chat.ws.git_error = Some(e);
                        chat.set_status(tr("git.push_failed").to_string(), cx);
                    }
                }
                // 推完重刷变更面（错误条短暂显示推送结果）
                chat.refresh_git(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 提交&推送（2026-12-29 定稿）：commit 暂存区，成功后自动 push 当前
    /// 分支全部已提交内容（见 git_push_branch）。返回 commit 是否成功
    ///（automation GIT_COMMIT 按此报 ok；push 是异步后续，不计入）。
    /// 2026-12-30 勾选模型统一：勾选 = 真实暂存区（与 diff 页同源），
    /// 直接提交暂存区即可；038-4 的「reset+重 stage 勾选集」防护随旧
    /// commit_pick 本地集一并退役（暂存区即勾选集，无陈旧混入面）。
    pub(crate) fn git_commit_staged(&mut self, msg: &str, cx: &mut Context<Self>) -> bool {
        // 提交随树根走（2026-12-02 解绑），理由同 git_push_branch
        let Some(root) = self.ws.tree_root.clone() else {
            return false;
        };
        // msg 由调用方传入（gpui.md:183 双租约范式第三次）：Enter 回调路径
        // 此刻仍在 TextInput 自己的 on_submit 栈内，这里 read 它 = 崩溃
        //（crash-1796195833 实测：勾选+录信息+回车即崩）
        let has_staged = self.ws.git_files.iter().any(|f| f.staged);
        // guard 不静默（2026-12-30）：没勾选/没信息时给 toast，否则按钮
        // 点了像坏了
        if msg.trim().is_empty() {
            self.set_status(tr("git_diff.commit_empty").to_string(), cx);
            return false;
        }
        if !has_staged {
            self.set_status(tr("git.no_staged").to_string(), cx);
            return false;
        }
        let msg = msg.trim().to_string();
        // 串行锁：主线程提交等待后台 stage/unstage 写完再动手，防并发
        // 撞 index.lock（Zed 唯一 keyed job 写 index 同语义）
        let write_lock = self.ws.git_write_lock.clone();
        let _write_g = write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let ok = match git::git_commit(&root, &msg) {
            Ok(()) => {
                self.ws.git_error = None;
                // 清空输入框必须 defer：Enter 路径同步 update 自己同样双租
                let input = self.ws.git_commit_input.clone();
                cx.defer(move |app| {
                    input.update(app, |ti, cx| ti.set_value(String::new(), cx));
                });
                // 已入库：git_files/diff_files 双刷新后暂存区自然清空，
                // 勾选态与 diff 页统计行同步消失（与 diff 页勾选口径对齐）
                self.refresh_git(cx);
                self.refresh_diff(cx);
                // 提交即推：commit 落库后后台 push 所有已提交内容，失败
                // 由 git_push_branch toast 提示
                self.git_push_branch(cx);
                true
            }
            Err(e) => {
                self.ws.git_error = Some(e);
                false
            }
        };
        cx.notify();
        ok
    }

    /// 冻结的主体——后台跑完换入，数据晚 ~150ms 无感。请求序号 + 树根
    /// 双守卫：换树根/换项目或 fs watch 合批泵又发了一次刷新时，这次的
    /// 陈旧结果直接作废（最后一次说了算）。换根瞬间先清旧根的 git 面，
    /// 数据换入前不留上一个项目的痕迹。
    /// 刷新 git 状态（后台 9rk0）：数据随 **树根** ws.tree_root 走（038-2
    /// 废除独立 git 面板后 git 数据唯一消费方是文件树；2026-12-02 起树根
    /// 与 cwd 解绑，纯浏览别的项目也能看到它的变更/徽章）。换入守卫比对
    /// git_files_root + tree_root，防串根。
    pub(crate) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        // 在途合并（Zed keyed-job skip 同款）：已有后台刷新在跑时只标
        // dirty，落地回调里补一轮——连发信号/泵空烧不再叠加子进程
        if self.ws.git_refresh_inflight {
            self.ws.git_refresh_dirty = true;
            return;
        }
        // 无树根：清空 git 面（无工作区即无状态），照常走换入守卫。
        // 在途标志**只在真正起后台任务之前置位**（与 gen 同批）：曾经在这条
        // return 之前就置了 true，而摘标志的只有落地回调（没起任务就永不再
        // 来）→ 之后每次刷新都走进途合并被丢弃，开项目后 git 状态到重启都
        // 不再更新（2026-12-09 同款 refresh_diff 一起改）
        let Some(root) = self.ws.tree_root.clone() else {
            if !self.ws.git_files.is_empty() || self.ws.git_add_del != (0, 0) {
                self.ws.git_files.clear();
                self.ws.git_add_del = (0, 0);
                self.ws.git_files_root = PathBuf::new();
                cx.notify();
            }
            return;
        };
        if self.ws.git_files_root != root {
            self.ws.git_files_root = root.clone();
            self.ws.git_files.clear();
            self.ws.git_add_del = (0, 0);
        }
        self.ws.git_refresh_inflight = true;
        self.ws.git_refresh_gen += 1;
        let seq = self.ws.git_refresh_gen;
        let root_bg = root.clone();
        cx.spawn(async move |this, cx| {
            // 先探仓库：无仓库直接短路，不跑 status/numstat（省两个子进程）
            let (files, add_del, has_repo) = cx
                .background_spawn(async move {
                    if !git::git_has_repo(&root_bg) {
                        (Vec::new(), (0u64, 0u64), false)
                    } else {
                        let f = git_status_files(&root_bg);
                        let n = git_numstat(&root_bg);
                        (f, n, true)
                    }
                })
                .await;
            let _ = this.update(cx, |chat, cx| {
                // 无论过期与否先摘在途标志；期间有信号排队则补一轮
                chat.ws.git_refresh_inflight = false;
                let dirty = std::mem::take(&mut chat.ws.git_refresh_dirty);
                if chat.ws.git_refresh_gen != seq
                    || chat.ws.tree_root.as_deref() != Some(root.as_path())
                {
                    if dirty {
                        chat.refresh_git(cx);
                    }
                    return;
                }
                chat.ws.git_files = files;
                chat.ws.git_add_del = add_del;
                chat.ws.has_git_repo = has_repo;
                // 038-4 Zed 同款初始展开：每个项目首次换入把压缩链目录
                //（A/B/C）全部展开，变更文件直接可见；与主树展开习惯解耦
                //（expanded_dirs 常非空，不能作守卫——曾致进项目不展开）。
                // 分叉目录仍折叠；之后刷新不再动，用户折叠/展开跨刷新持久
                if chat.ws.git_tree_seeded.insert(root.clone()) {
                    for f in &chat.ws.git_files {
                        let Ok(rel) = f.path.strip_prefix(root.as_path()) else {
                            continue;
                        };
                        let mut dir = rel.parent();
                        while let Some(d) = dir {
                            if d.as_os_str().is_empty() {
                                break;
                            }
                            chat.ws.expanded_dirs.insert(root.join(d));
                            dir = d.parent();
                        }
                    }
                }
                // 038-3：变更集变化后勾选集与现存文件取交集——被提交/删除/
                // 改名的文件不留在勾选里（幽灵路径会让 stage_many 报错）。
                // 2026-12-30 勾选改派生自暂存区，无本地集可积累，块退役
                chat.rebuild_tree();
                cx.notify();
                // 在途期间的信号合并为补刷一轮（Zed coalesce 同语义）
                if dirty {
                    chat.refresh_git(cx);
                }
            });
        })
        .detach();
    }
}

// ---------------------------------------------------------------------------
// 提交区组件（文件树「只看变更」视图底部常驻）
// ---------------------------------------------------------------------------

/// 底部提交区（Zed message 录入区同构，038-3）：一个描边圆角框出 chrome
/// （聚焦换 accent 边框），内装 flat 输入框（4 行，Enter = 提交&推送，
/// 构建见 boot）+ 框内底部右对齐提交&推送钮（定宽 80，2026-12-29 定稿）。
pub(crate) fn commit_section(
    chat: &mut Chat,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<Chat>,
    t: &'static Theme,
) -> gpui::AnyElement {
    use crate::ui::tokens::{radius, space};
    // 聚焦态直读（plan 意见框 2026-11-22 验收口径）：gpui 的 in_focus 钩子
    // 方向是「本元素在焦点元素祖先链上」，框容器是内件祖先永不命中——改
    // 渲染期直读内件焦点句柄换色；window.focus() 变化自带 refresh，每帧跟手
    let focused = chat
        .ws
        .git_commit_input
        .read(cx)
        .has_inner()
        .then(|| chat.ws.git_commit_input.read(cx).focus_handle_in(cx))
        .is_some_and(|h| h.is_focused(window));
    div()
        .flex_shrink_0()
        .mx(px(space::SP5))
        // 上沿 6 = 统计行/列表容器同一节奏（原 SP4 叠加列表底 6 后 14px 偏厚）
        .mt(px(space::SP3))
        .mb(px(space::SP4))
        .border_1()
        .border_color(rgb(if focused { t.accent } else { t.border }))
        .rounded(px(radius::CTRL))
        .bg(rgb(t.bg_panel))
        .flex()
        .flex_col()
        // 框内 padding 统一 10（038-4 验收：文字/按钮四周同距，原顶 6 偏近）
        .px(px(space::SP5))
        .pt(px(space::SP5))
        .child(chat.ws.git_commit_input.clone())
        .child(
            div()
                .flex()
                .items_center()
                .pt(px(space::SP3))
                // 按钮距框底 10（038-3 验收：与右侧统一）
                .pb(px(space::SP5))
                .child(
                    crate::ui::button_base(
                        "git-commit-btn",
                        crate::ui::BtnSize::Md,
                        crate::ui::BtnVariant::Secondary,
                    )
                    // 文本字号 = 面板字号 - 1（Md 默认 ui_size(12) 覆盖到 10）
                    .text_size(crate::appearance::ui_size(10.))
                    // 定宽 80px（提交&推送定稿）；Md 默认左右 12px 内距会
                    // 挤压 5 字标签，收窄到 SP3(6) 保证不折行
                    // 最小宽 80px（2026-12-29 定稿），带 (n) 时按需拓宽
                    .min_w(px(80.))
                    .px(px(space::SP3))
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(space::SP3))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &gpui::MouseDownEvent, _w, cx| {
                            // 按钮路径不在输入框 update 栈内，read 安全
                            let msg = this.ws.git_commit_input.read(cx).value().to_string();
                            this.git_commit_staged(&msg, cx);
                        }),
                    )
                    .child({
                        // 提交&推送(n)：暂存计数与 topbar/diff 页同款（2026-12-30）
                        let n = chat.ws.git_files.iter().filter(|f| f.staged).count();
                        SharedString::from(if n > 0 {
                            format!("{}({n})", tr("git.commit"))
                        } else {
                            tr("git.commit").to_string()
                        })
                    }),
                ),
        )
        .into_any_element()
}

/// git_error 状态/错误条：提交区下方常驻检查点（两视图互斥渲染的旧约束
/// 已随 git 面板废除消失，只看变更视图独占）。
pub(crate) fn error_line(chat: &Chat, t: &'static Theme) -> Option<gpui::AnyElement> {
    chat.ws.git_error.as_ref().map(|err| {
        div()
            .flex_shrink_0()
            .px_3()
            .py_1()
            .text_size(crate::appearance::ui_size(11.))
            .text_color(rgb(t.danger))
            .child(SharedString::from(err.clone()))
            .into_any_element()
    })
}
