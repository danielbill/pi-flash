//! git 提交域（038-2 重设计：git 面板废除，能力收敛进文件树「只看变更」
//! 视图——该视图进来即可勾选提交，见 file_tree.rs）。本文件只剩：
//! 底部提交区组件（commit_section / error_line）+ Chat 上的 git 动作
//! （refresh_git 9rk0 后台化 / git_push_branch / git_commit_staged）。

use std::path::PathBuf;

use gpui::{MouseButton, SharedString, div, prelude::*, px, rgb};

use crate::Chat;
use crate::appearance::theme::Theme;
use crate::i18n::tr;
use crate::services::git;
use crate::*;

// ---------------------------------------------------------------------------
// Chat actions
// ---------------------------------------------------------------------------

impl Chat {
    pub(crate) fn git_push_branch(&mut self, cx: &mut Context<Self>) {
        self.ws.git_error = Some(tr("git.pushing").to_string());
        cx.notify();
        let Some(cwd) = self.ws.cwd.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            // push is network-bound: keep it off the frame path
            let r = cx
                .background_spawn(async move { git::git_push(&cwd) })
                .await;
            let _ = this.update(cx, |chat, cx| {
                chat.ws.git_error = r.err().or_else(|| Some(tr("git.pushed").to_string()));
                // 推完重刷变更面（错误条短暂显示推送结果）
                chat.refresh_git(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn git_commit_staged(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.ws.cwd.clone() else {
            return;
        };
        let msg = self.ws.git_commit_input.read(cx).value().to_string();
        // 勾选集先一次 git add 进暂存区，再走统一提交路径。空勾选/空信息
        // 直接不动作——不产生只暂存不提交的副作用，也不误提交旧暂存内容。
        if self.ws.commit_pick.is_empty() || msg.trim().is_empty() {
            return;
        }
        let mut paths: Vec<PathBuf> = self.ws.commit_pick.iter().cloned().collect();
        paths.sort();
        self.ws.git_error = git::git_stage_many(&cwd, &paths).err();
        match git::git_commit(&cwd, &msg) {
            Ok(()) => {
                self.ws.git_error = None;
                self.ws
                    .git_commit_input
                    .update(cx, |ti, cx| ti.set_value(String::new(), cx));
                // 已入库文件从勾选集清除（列表随之变短）
                self.ws.commit_pick.clear();
                self.refresh_git(cx);
            }
            Err(e) => self.ws.git_error = Some(e),
        }
        cx.notify();
    }

    /// git status/numstat 查询（pi-flash-9rk0：git 后台化，它本来就不是
    /// 主角）：两个同步 git 子进程（暖盘各 ~90ms）曾是切项目/启动主线程
    /// 冻结的主体——后台跑完换入，数据晚 ~150ms 无感。请求序号 + cwd
    /// 双守卫：换项目或 fs watch 合批泵又发了一次刷新时，这次的陈旧结果
    /// 直接作废（最后一次说了算）。换项目瞬间先清旧项目的 git 面，数据
    /// 换入前不留上一个项目的痕迹。
    pub(crate) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        self.ws.git_refresh_gen += 1;
        let seq = self.ws.git_refresh_gen;
        // 无项目态：清空 git 面（无工作区即无状态），照常走换入守卫
        let Some(cwd) = self.ws.cwd.clone() else {
            if !self.ws.git_files.is_empty() || self.ws.git_add_del != (0, 0) {
                self.ws.git_files.clear();
                self.ws.git_add_del = (0, 0);
                self.ws.git_files_cwd = PathBuf::new();
                cx.notify();
            }
            return;
        };
        if self.ws.git_files_cwd != cwd {
            self.ws.git_files_cwd = cwd.clone();
            self.ws.git_files.clear();
            self.ws.git_add_del = (0, 0);
        }
        let cwd_bg = cwd.clone();
        cx.spawn(async move |this, cx| {
            let (files, add_del) = cx
                .background_spawn(async move { (git_status_files(&cwd_bg), git_numstat(&cwd_bg)) })
                .await;
            let _ = this.update(cx, |chat, cx| {
                if chat.ws.git_refresh_gen != seq || chat.ws.cwd.as_deref() != Some(cwd.as_path()) {
                    return;
                }
                chat.ws.git_files = files;
                chat.ws.git_add_del = add_del;
                chat.rebuild_tree();
                cx.notify();
            });
        })
        .detach();
    }
}

// ---------------------------------------------------------------------------
// 提交区组件（文件树「只看变更」视图底部常驻）
// ---------------------------------------------------------------------------

/// 底部提交区：commit 输入框（4 行，Enter = 提交，构建见 boot）+
/// 提交钮（尾缀 = 已勾选数，0 勾选时只显示「提交」）。
pub(crate) fn commit_section(
    chat: &mut Chat,
    cx: &mut gpui::Context<Chat>,
    t: &'static Theme,
) -> gpui::AnyElement {
    let pick_n = chat.ws.commit_pick.len();
    div()
        .flex_shrink_0()
        .border_t_1()
        .border_color(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x66)))
        .px(px(10.))
        .pt(px(8.))
        .pb(px(7.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(chat.ws.git_commit_input.clone())
        .child(
            crate::ui::button_base(
                "git-commit-btn",
                crate::ui::BtnSize::Sm,
                crate::ui::BtnVariant::Secondary,
            )
            .ml_auto()
            .flex()
            .items_center()
            .gap(px(crate::ui::tokens::space::SP3))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _w, cx| {
                    this.git_commit_staged(cx);
                }),
            )
            .child(SharedString::from(tr("git.commit")))
            .children((pick_n > 0).then(|| SharedString::from(format!("({pick_n})")))),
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
