//! 090-5 技能安装目标菜单：搜索框 + 【全局】（默认选中）+ 最近 30 天活动
//! 项目列表 + 底部确认栏（宽 600 高 500，用户定稿）。形态复刻 ProjectPicker
//! （行高/键盘导航/扫描回填同款），但行点击 = 只改选中，真装在确认栏；
//! 全局 = agent-dir skills，项目 = `<project>/.pi/skills`。

use crate::*;

use gpui::{App, Div, MouseButton, div, px, rgb};

use super::dialog_shell;
use super::project_picker::{collect_recent_projects, project_visible};
use crate::TextInput;
use crate::appearance::theme;
use crate::i18n::tr;
use crate::ui::icon;
use crate::ui::kit::{Btn, config_button};

/// 090-5 技能安装目标菜单：打开即落【全局】行（用户定稿：默认勾选全局），
/// 最近 30 天项目后台扫描回填（回填不改选中）。键盘 ↑/↓/Enter，Esc 关。
/// 确认栏 [取消] 关菜单；[安装] 按选中行落点真装（全局 / `<project>/.pi/skills`）。
pub(super) fn render_skill_install_picker(
    chat: &Chat,
    weak: &gpui::WeakEntity<Chat>,
    input: &gpui::Entity<TextInput>,
    scroll: &gpui::ScrollHandle,
    t: &theme::Theme,
    _cx: &App,
) -> Div {
    const ROW_H: f32 = 40.;
    // 宽不变高改 500（2026-12-17 用户定稿）
    const PANEL_W: f32 = 600.;
    const PANEL_H: f32 = 500.;
    // 行圆角 / 列表右 padding（滚动条让位）/ 分隔线高（ProjectPicker 同款值收常量）
    const ROW_R: f32 = 4.;
    const LIST_PR: f32 = 6.;
    const DIV_H: f32 = 1.;
    let visible = project_visible(chat);
    let sel = chat.psp.project_sel.min(visible.len());
    let mut rows: Vec<gpui::AnyElement> = Vec::new();
    if visible.is_empty() {
        let empty = if chat.psp.project_hits.is_empty() {
            tr("project.idle_30d")
        } else {
            tr("project.no_match")
        };
        rows.push(
            div()
                .py_4()
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(t.text_dim))
                .child(empty)
                .into_any_element(),
        );
    }
    for (row_ix, hit_ix) in visible.iter().enumerate() {
        let p = &chat.psp.project_hits[*hit_ix];
        let weak_row = weak.clone();
        let name: gpui::SharedString = p.name.clone().into();
        rows.push(
            div()
                .id(gpui::SharedString::from(format!("skill-inst-{row_ix}")))
                .h(px(ROW_H))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(ROW_R))
                // 选中行 1px 主题色描边：border_1 常驻占位，避免选中切换横移 1px
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                // 行点击 = 只改选中；真装走底部确认栏（用户定稿）
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = weak_row.update(cx, |c, cx| {
                        c.psp.project_sel = row_ix + 1;
                        cx.notify();
                    });
                })
                .child(icon("folder", 16., t.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::appearance::ui_size(13.))
                        .text_color(rgb(t.text))
                        .child(name),
                )
                .when(sel == row_ix + 1, |d| d.child(icon("check", 14., t.accent)))
                .into_any_element(),
        );
    }
    // 全局行 = 行号 0，默认选中；真装落 agent-dir skills
    let weak_glob = weak.clone();
    let global_row = div()
        .id("skill-inst-global")
        .h(px(ROW_H))
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(ROW_R))
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .text_size(crate::appearance::ui_size(13.))
        .text_color(rgb(t.text))
        .when(sel == 0, |d| {
            d.bg(rgb(t.bg_selected)).border_color(rgb(t.accent))
        })
        .hover(|s| s.bg(rgb(t.bg_hover)))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            let _ = weak_glob.update(cx, |c, cx| {
                c.psp.project_sel = 0;
                cx.notify();
            });
        })
        .child(icon("folder", 16., t.text_muted))
        .child(tr("market.skill.inst_global"))
        .when(sel == 0, |d| d.child(icon("check", 14., t.accent)));
    let weak_enter = weak.clone();
    let weak_up = weak.clone();
    let weak_down = weak.clone();
    // 确认栏：右对齐 [取消] [安装]（§5.1 唯一按钮表）
    let weak_cancel = weak.clone();
    let weak_ok = weak.clone();
    let confirm_bar = div()
        .flex()
        .items_center()
        .justify_end()
        .gap_2()
        .pt_2()
        .child(config_button(
            "skill-inst-cancel",
            &weak_cancel,
            &tr("market.skill.inst_cancel").to_string(),
            Btn::Secondary,
            true,
            false,
            |c, cx| c.skill_install_cancel(cx),
        ))
        .child(config_button(
            "skill-inst-confirm",
            &weak_ok,
            &tr("market.btn.install").to_string(),
            Btn::Primary,
            true,
            false,
            |c, cx| c.skill_install_confirm(cx),
        ));
    let panel = div()
        .w(px(PANEL_W))
        .h(px(PANEL_H))
        .bg(rgb(t.bg_panel))
        .border_1()
        .border_color(rgb(t.border))
        .rounded(px(10.))
        .p_4()
        .flex()
        .flex_col()
        .gap_2()
        .shadow_lg()
        // Enter：过滤输入单行模式的 Enter 会向上冒泡，在卡片上拦下；
        // 激活会丢弃派发中的弹窗/输入实体，defer 出派发周期
        .on_key_down(move |ev: &gpui::KeyDownEvent, _w, cx| {
            if ev.keystroke.key != "enter" {
                return;
            }
            cx.stop_propagation();
            let weak = weak_enter.clone();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |c, cx| c.skill_install_confirm(cx));
            });
        })
        // ↑/↓：沿 bubble 到卡片即菜单导航（Input 上下文绑定的 ComposerUp/Down）
        .on_action(move |_: &crate::ComposerUp, _w, cx| {
            let _ = weak_up.update(cx, |c, cx| c.skill_install_move_sel(-1, cx));
        })
        .on_action(move |_: &crate::ComposerDown, _w, cx| {
            let _ = weak_down.update(cx, |c, cx| c.skill_install_move_sel(1, cx));
        })
        .child(input.clone())
        .child(global_row)
        .child(
            div()
                .h(px(DIV_H))
                .w_full()
                .bg(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x66))),
        )
        .child(
            div()
                .relative()
                .mt_1()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .id("skill-inst-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pr(px(LIST_PR))
                        .children(rows),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(10.))
                        .child(crate::ui::psp_scrollbar::menu_scrollbar(scroll)),
                ),
        )
        .child(
            div()
                .h(px(DIV_H))
                .w_full()
                .bg(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x66))),
        )
        .child(confirm_bar);
    dialog_shell(chat, weak, panel)
}

// ---------------------------------------------------------------------------
// 打开器与键盘导航（impl Chat）
// ---------------------------------------------------------------------------

impl Chat {
    /// 090-5 技能安装目标菜单（触发：市场卡 [安装]）：打开即落【全局】行
    /// （默认勾选全局，用户定稿——回填不跳当前项目），项目列表后台扫描回填
    /// 复用 004 聚合。命中/过滤词与打开项目菜单共用 psp 字段（两菜单互斥
    /// 使用，各自打开时重置）。
    pub(crate) fn open_skill_install_picker(&mut self, slug: String, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        let weak_esc = weak.clone();
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(tr("project.search_placeholder"))
                .on_change(Box::new(move |q: &str, cx: &mut App| {
                    let _ = weak.update(cx, |c, cx| {
                        c.psp.project_filter = q.to_string();
                        // 过滤词变了行集就变：选中回【全局】行（不猜项目意图）
                        c.psp.project_sel = 0;
                        cx.notify();
                    });
                }))
                .on_escape(Box::new(move |cx: &mut App| {
                    let _ = weak_esc.update(cx, |c, cx| {
                        c.dlg.dialog = None;
                        cx.notify();
                    });
                }))
        });
        self.psp.project_hits.clear();
        self.psp.project_filter.clear();
        self.psp.project_sel = 0;
        self.dlg.dialog = Some(Dialog::SkillInstallPicker {
            slug,
            input,
            scroll: gpui::ScrollHandle::new(),
        });
        cx.notify();
        // 后台聚合同 004：全量会话按 cwd 聚合 → 30 天窗口 → 字母序
        cx.spawn(async move |weak, cx| {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            let cutoff = now_ms - 30 * 86_400_000;
            let mut entries = cx
                .background_spawn(async move { collect_recent_projects(cutoff) })
                .await;
            let _ = weak.update(cx, |c, cx| {
                // 当前项目兜底入选（无 30 天活动也显示）；选中保持【全局】
                if let Some(cwd) = c.ws.cwd.clone() {
                    let cwd_key = cwd.to_string_lossy().to_string();
                    if !entries.iter().any(|p| {
                        crate::services::workspace::same_ws(&p.path.to_string_lossy(), &cwd_key)
                    }) {
                        let name = cwd
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| cwd_key.clone());
                        // 当前项目即刚在用：opened_ms 取 now，稳居列表首位
                        entries.push(crate::ProjectEntry {
                            name,
                            path: cwd,
                            opened_ms: now_ms,
                        });
                        entries.sort_by(|a, b| {
                            super::project_picker::project_sort_key(a)
                                .cmp(&super::project_picker::project_sort_key(b))
                        });
                    }
                }
                c.psp.project_hits = entries;
                // 回填不覆盖选中：打开即【全局】，用户若已抢先选行尊重之
                cx.notify();
            });
        })
        .detach();
    }

    /// ↑/↓（卡片 on_action）：0 = 【全局】，1.. = 过滤后项目行；
    /// scroll_to_item 按滚动容器直接子行跟随。
    pub(crate) fn skill_install_move_sel(&mut self, delta: i32, cx: &mut Context<Self>) {
        let max = project_visible(self).len();
        let next = ((self.psp.project_sel.min(max) as i32) + delta).clamp(0, max as i32) as usize;
        if next == self.psp.project_sel {
            return;
        }
        self.psp.project_sel = next;
        if next >= 1 {
            if let Some(Dialog::SkillInstallPicker { scroll, .. }) = self.dlg.dialog.as_ref() {
                scroll.scroll_to_item(next - 1);
            }
        }
        cx.notify();
    }

    /// [安装] / Enter：按选中行落点真装。0 = 全局 agent-dir skills；
    /// 项目行 = `<project>/.agents/skills`（对齐 pf 目录下的 skill 目录结构；
    /// `.pi/skills` 只作识别口径不作安装落点）。选中真值 =
    /// `psp.project_sel`（渲染/键盘/行点击同口径）。菜单关闭归 UI 入口。
    pub(crate) fn skill_install_confirm(&mut self, cx: &mut Context<Self>) {
        let slug = match self.dlg.dialog.as_ref() {
            Some(Dialog::SkillInstallPicker { slug, .. }) => slug.clone(),
            _ => return,
        };
        let visible = project_visible(self);
        let sel = self.psp.project_sel.min(visible.len());
        let target_root = if sel == 0 {
            crate::market::skill_market::install_target("").0
        } else {
            self.psp.project_hits[visible[sel - 1]]
                .path
                .join(".agents")
                .join("skills")
        };
        self.dlg.dialog = None;
        self.skill_install_to(slug, target_root, cx);
    }

    /// [取消] / Esc / 外点：关菜单不装。
    pub(crate) fn skill_install_cancel(&mut self, cx: &mut Context<Self>) {
        self.dlg.dialog = None;
        cx.notify();
    }
}
