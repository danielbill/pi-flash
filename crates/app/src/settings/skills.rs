//! Skills tab (pi-web SkillsConfig parity)：项目/全局分组，组头 {可见}/
//! {总数} + 批量开关（写各 SKILL.md 的 disable-model-invocation），休眠
//! （对模型隐藏）技能排组内最后；右栏详情 + 单技能开关。

use gpui::prelude::FluentBuilder;

use super::*;

impl Chat {
    pub(crate) fn mc_toggle_skill(&mut self, path: String, disable: bool, cx: &mut Context<Self>) {
        self.mc_toggle_skills_bulk(vec![path], disable, cx);
    }

    /// 批量启停（组头开关）：逐个写 SKILL.md，失败的保持原状并计数报错
    /// (pi-web PATCH /api/skills {filePaths[]} parity)。
    pub(crate) fn mc_toggle_skills_bulk(
        &mut self,
        paths: Vec<String>,
        disable: bool,
        cx: &mut Context<Self>,
    ) {
        self.mc_clear_error(cx);
        let mut failed = 0usize;
        for path in &paths {
            let p = PathBuf::from(path);
            if let Err(e) = pi_link::skills::set_disable_invocation(&p, disable) {
                failed += 1;
                let _ = e;
            }
        }
        if failed > 0 {
            self.mc_set_error(
                &crate::i18n::tf(
                    "skills.failed_to_toggle_count",
                    &[
                        ("total", paths.len().to_string()),
                        ("count", failed.to_string()),
                    ],
                ),
                cx,
            );
        }
        self.reload_settings_panel();
        cx.notify();
    }

    /// 090-5 设置-技能面板：删除技能——SKILL.md 所在的技能根目录整目录
    /// 进回收站（trash crate；后台执行，COM FFI panic 就地降级成 Err 防
    /// 整进程 abort，同 tree_delete_commit）。成功静默重载面板（skills
    /// 盘上现读，删除立即从列表消失），失败挂面板错误条。
    pub(crate) fn mc_delete_skill(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let root = match path.parent() {
            Some(p) => p.to_path_buf(),
            None => return,
        };
        let root_bg = root.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        trash::delete(&root_bg)
                    }))
                    .unwrap_or_else(|_| {
                        Err(trash::Error::Unknown {
                            description: "trash::delete panicked".into(),
                        })
                    })
                })
                .await;
            let _ = this.update(cx, |c, cx| {
                match res {
                    Ok(()) => {
                        c.reload_settings_panel();
                    }
                    Err(e) => {
                        c.mc_set_error(&e.to_string(), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// 休眠（对模型隐藏）技能排后面。
fn order_by_dormancy<'a>(
    items: &'a [&'a pi_link::skills::SkillEntry],
) -> Vec<&'a &'a pi_link::skills::SkillEntry> {
    let mut out: Vec<&&pi_link::skills::SkillEntry> = items.iter().collect();
    out.sort_by_key(|s| s.disable_invocation);
    out
}

/// Skills tab: project/global groups with bulk switches + detail.
pub(crate) fn mc_skills_view(
    chat: &mut Chat,
    weak: &gpui::WeakEntity<Chat>,
    section: &str,
) -> (gpui::AnyElement, gpui::AnyElement) {
    let t = T();
    // px7 + 行内 px8 = 内容左右 15px（与右侧详情 p15 等距，040 扩展页定稿）
    let mut list = sidebar_list().px(px(7.));
    for (label, scope) in [
        (tr("scope.project"), pi_link::skills::SkillScope::Project),
        (tr("scope.global"), pi_link::skills::SkillScope::Global),
    ] {
        let items: Vec<&pi_link::skills::SkillEntry> = chat
            .cfg
            .mc_skills
            .iter()
            .filter(|s| s.scope == scope)
            .collect();
        if items.is_empty() {
            continue;
        }
        let visible = items.iter().filter(|s| !s.disable_invocation).count();
        // 全选 = 开；有部分/全关分得清（见 [`SwitchMark`]）
        let mark = SwitchMark::from_counts(visible, items.len());
        let all_visible = visible == items.len();
        let bulk_paths: Vec<String> = items
            .iter()
            .map(|s| s.path.to_string_lossy().to_string())
            .collect();
        list = list.child(group_header(
            label,
            Some(group_switch(
                format!(
                    "skill-bulk-{}",
                    if scope == pi_link::skills::SkillScope::Project {
                        "p"
                    } else {
                        "g"
                    }
                ),
                weak,
                format!("{visible}/{}", items.len()),
                mark,
                false,
                move |c, cx| c.mc_toggle_skills_bulk(bulk_paths.clone(), all_visible, cx),
            )),
        ));
        for sk in order_by_dormancy(&items) {
            let active = sk.path.to_string_lossy() == section;
            let weak_item = weak.clone();
            let path = sk.path.to_string_lossy().to_string();
            list = list.child(
                widgets::sidebar_item(format!("skill-{}", sk.name), active)
                    // 行背景压平（040：列表无底色，选中态只靠加粗+深字色，hover 保留）
                    .bg(rgb(t.bg))
                    .on_mouse_down(MouseButton::Left, {
                        let handler = widgets::select_section(&weak_item, path.clone());
                        move |_, w, cx| handler(w, cx)
                    })
                    .child(status_dot(if sk.disable_invocation {
                        t.border
                    } else {
                        t.accent
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .when(sk.disable_invocation, |d| d.text_color(rgb(t.text_dim)))
                            .child(SharedString::from(sk.name.clone())),
                    ),
            );
        }
    }
    if chat.cfg.mc_skills.is_empty() {
        list = list.child(
            div()
                .p(px(12.))
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_dim))
                .child(tr("skills.empty_hint")),
        );
    }

    let selected = chat
        .cfg
        .mc_skills
        .iter()
        .find(|s| s.path.to_string_lossy() == section)
        .or_else(|| chat.cfg.mc_skills.first());
    let detail = match selected {
        None => div()
            .flex_1()
            .p(px(15.))
            .text_size(crate::appearance::ui_size(12.))
            .text_color(rgb(t.text_dim))
            .child(tr("skills.no_skills_found"))
            .into_any_element(),
        Some(sk) => {
            let project = sk.scope == pi_link::skills::SkillScope::Project;
            let visible = !sk.disable_invocation;
            let sw_path = sk.path.to_string_lossy().to_string();
            let del_path = sw_path.clone();
            div()
                .id("mc-detail")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .p(px(15.))
                .text_size(crate::appearance::ui_size(12.))
                .flex()
                .flex_col()
                .gap_4()
                // 头部：scope 徽标 + 相对路径 + 右上单技能开关
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_h(px(28.))
                        .child(scope_tag(
                            if project {
                                tr("scope.project")
                            } else {
                                tr("scope.global")
                            },
                            project,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(crate::editor::markdown::MONO_FAMILY)
                                .text_size(crate::appearance::ui_size(11.))
                                .text_color(rgb(t.text_dim))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(SharedString::from(sk.path.to_string_lossy().to_string())),
                        )
                        .child(config_switch(
                            "skill-switch",
                            weak,
                            visible,
                            false,
                            move |c, cx| c.mc_toggle_skill(sw_path.clone(), visible, cx),
                        ))
                        // 开启按钮右侧删除钮（090-5 用户令）：技能根目录进回收站
                        .child(widgets::icon_btn(
                            "skill-delete",
                            weak,
                            "trash",
                            "skills.remove_skill",
                            false,
                            move |c, cx| c.mc_delete_skill(PathBuf::from(&del_path), cx),
                        )),
                )
                .child(field(&tr("field.name"), mono_text(sk.name.clone(), false)))
                .child(field(
                    &tr("tool_defs.description"),
                    div()
                        .text_size(crate::appearance::ui_size(12.))
                        .text_color(rgb(t.text_muted))
                        .child(SharedString::from(sk.description.clone())),
                ))
                .child(field(
                    &tr("tokens.prompt_size"),
                    // 描述 = pi 注入提示词的常驻块（休眠为「—」）；
                    // 正文 = SKILL.md 全文，调用时 read 的一次性开销
                    div()
                        .font_family(crate::editor::markdown::MONO_FAMILY)
                        .text_size(crate::appearance::ui_size(11.))
                        .text_color(rgb(t.text_dim))
                        .child(SharedString::from(crate::i18n::tf(
                            "skills.description_tokens",
                            &[
                                (
                                    "desc",
                                    if visible {
                                        crate::services::format::fmt_thousand(
                                            pi_link::skills::prompt_tokens(sk),
                                        )
                                    } else {
                                        "—".to_string()
                                    },
                                ),
                                (
                                    "tokens",
                                    crate::services::format::fmt_thousand(
                                        pi_link::skills::body_tokens(sk),
                                    ),
                                ),
                            ],
                        ))),
                ))
                .child(note(if visible {
                    tr("skills.injected")
                } else {
                    tr("skills.not_injected")
                }))
                .into_any_element()
        }
    };
    (
        sidebar_shell("mc-sidebar")
            .w(px(LIST_W))
            // 列表底色压平（040：与页面同色，选中态只靠字重字色）
            .bg(rgb(t.bg))
            .child(list)
            .into_any_element(),
        detail.into_any_element(),
    )
}
