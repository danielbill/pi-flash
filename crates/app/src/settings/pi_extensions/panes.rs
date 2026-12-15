//! 扩展页渲染分区：安装条、左列表、右详情、更新按钮组。

use super::*;

/// 安装区（040）：输入框（400px，整条命令可粘贴，左缘对齐下方列表面板）
/// + 安装按钮；提示行在输入框下方。安装中按钮转圈禁用，错误行紧随其下。
pub(crate) fn pl_install_bar(
    weak: &gpui::WeakEntity<Chat>,
    install_input: &gpui::Entity<TextInput>,
    error: &Option<String>,
    busy: bool,
    t: &crate::appearance::theme::Theme,
) -> gpui::AnyElement {
    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(6.))
        // pl 15 = 列表内容左缘（list px7 + 行内 8），安装区与列表文字左对齐
        .pl(px(15.))
        .pr(px(20.))
        .pt(px(14.))
        .pb(px(10.))
        .border_b_1()
        .border_color(rgb(t.border))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .w(px(400.))
                        .flex_shrink_0()
                        .child(install_input.clone()),
                )
                .child(if busy {
                    div()
                        .id("pkg-install-go")
                        .h(px(32.))
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(5.))
                        .bg(rgb(t.accent))
                        .text_size(crate::appearance::ui_size(12.))
                        .text_color(rgb(t.accent_contrast))
                        .opacity(0.8)
                        .child(crate::ui::spinner(12., t.accent_contrast))
                        .child(tr("extensions.installing"))
                        .into_any_element()
                } else {
                    config_button(
                        "pkg-install-go",
                        weak,
                        &tr("extensions.install"),
                        Btn::Primary,
                        false,
                        false,
                        |c, cx| {
                            let src = c
                                .dlg
                                .settings
                                .clone()
                                .map(|st| st.read(cx).install_input.clone())
                                .map(|input| input.read(cx).value().to_string())
                                .unwrap_or_default();
                            c.mc_install_package(src, cx);
                        },
                    )
                }),
        )
        // 提示行：pi.dev/packages 做成下划线链接（accent 色），点击开浏览器
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_dim))
                .child(format!("{} ", tr("pi_extensions.from")))
                .child(
                    div()
                        .id("pkg-pi-dev-link")
                        .text_color(rgb(t.accent))
                        .underline()
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.75))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                            cx.open_url("https://pi.dev/packages");
                        })
                        .child("https://pi.dev/packages"),
                )
                .child(format!(" {}", tr("pi_extensions.copy_install"))),
        )
        .children(error.as_ref().map(|e| error_note(e)))
        .into_any_element()
}

/// 左列表（350px，040，无底色）：标题行【配置全局默认扩展】+ {enabled}/{total}
/// + 总开关（与行内开关同规格 32×18，标题字号同列表行）；行 = 展示名（去
/// npm:）+ 行内启停开关。列表内容左右各留 15px（list px7 + 行内 px8 等距，
/// 与右侧详情 p15 一致），上方安装栏 pl15 与之对齐。
pub(crate) fn pl_sidebar(
    chat: &Chat,
    weak: &gpui::WeakEntity<Chat>,
    section: &str,
    entries: &[(usize, &serde_json::Value)],
    t: &crate::appearance::theme::Theme,
) -> gpui::AnyElement {
    let mut list = sidebar_list().px(px(7.));
    let enabled = entries
        .iter()
        .filter(|(_, v)| !pi_link::skills::entry_disabled(v))
        .count();
    let total = entries.len();
    list = list.child(
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .pt(px(8.))
            .pb(px(3.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(crate::appearance::ui_size(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text_dim))
                    .child(tr("extensions.global_defaults")),
            )
            // 082：【更新全部(n)】——恒渲染，无可更新时禁用灰态
            .children(pl_update_all_button(chat, weak, t))
            // 计数 + 总开关合成一个组头三态开关（与技能页同一画法）：
            // 部分启用时轨道减淡、knob 停在开位，不装成全关也不同于全选。
            .child(group_switch(
                "pl-bulk-g",
                weak,
                format!("{enabled}/{total}"),
                SwitchMark::from_counts(enabled, total),
                false,
                move |c, cx| c.mc_toggle_packages_bulk(enabled != total, cx),
            )),
    );
    for entry in entries {
        let (ix, v) = *entry;
        let src = pi_link::skills::entry_source(v);
        let disabled = pi_link::skills::entry_disabled(v);
        let active = src == section;
        let weak_item = weak.clone();
        let item_src = src.clone();
        let mut item = widgets::sidebar_item(format!("pkg-{ix}-{}", src), active)
            // 行背景压平（040：列表无底色，选中态只靠加粗+深字色，hover 保留）
            .bg(rgb(t.bg))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = weak_item.update(cx, |c, cx| {
                    if let Some(st) = c.dlg.settings.clone() {
                        st.update(cx, |s, cx| {
                            s.section = item_src.clone();
                            s.error = None;
                            cx.notify();
                        });
                    }
                });
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(
                        pi_link::skills::display_source(&src).to_string(),
                    )),
            );
        // 082：有更新的包在标签右侧加 ↑
        if chat.aux.pi_extension_updates.state_of(&src)
            == Some(crate::services::pi_extension_updates::PkgUpdateState::UpdateAvailable)
        {
            item = item.child(
                div()
                    .px(px(2.))
                    .child(crate::ui::icon("arrow-up", 11., t.accent)),
            );
        }
        list = list.child(item.child(config_switch(
            SharedString::from(format!("pkg-sw-{ix}")),
            weak,
            !disabled,
            false,
            move |c, cx| c.mc_toggle_package(ix, cx),
        )));
    }
    sidebar_shell("mc-sidebar")
        .w(px(LIST_W))
        .bg(rgb(t.bg))
        .child(list)
        .into_any_element()
}

/// 右侧详情（040 五行）：名称+版本+[全局]+卸载 / 说明 / 状态 / 来源 / 路径。
/// 启停统一在左列表的行内开关（040：详情页不放开关）。
pub(crate) fn pl_detail(
    chat: &Chat,
    weak: &gpui::WeakEntity<Chat>,
    section: &str,
    entries: &[(usize, &serde_json::Value)],
    t: &crate::appearance::theme::Theme,
) -> gpui::AnyElement {
    let Some((_, v)) = entries
        .iter()
        .find(|(_, v)| pi_link::skills::entry_source(v) == section)
        .or_else(|| entries.first())
        .map(|(i, v)| (*i, *v))
    else {
        return detail_shell("mc-detail")
            .p(px(15.))
            .child(
                div()
                    .text_size(crate::appearance::ui_size(12.))
                    .text_color(rgb(t.text_dim))
                    .child(tr("extensions.not_installed")),
            )
            .into_any_element();
    };
    let src = pi_link::skills::entry_source(v);
    let disabled = pi_link::skills::entry_disabled(v);
    let description = pi_link::skills::package_description(&src);
    let weak_trash = weak.clone();
    let trash_src = src.clone();
    // 转圈落点：正在卸载本包 → 垃圾桶转圈；有任一 op → 垃圾桶禁用
    let removing_this = matches!(chat.cfg.pkg_op.as_ref(), Some(crate::settings::pi_extensions::PkgOp::Remove(s)) if *s == src);
    let mut trash = div()
        .id("pkg-remove")
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .border_1()
        .border_color(gpui::rgba(crate::appearance::theme::danger_alpha(
            crate::appearance::theme::theme(),
            0x59,
        )))
        .bg(gpui::rgba(crate::appearance::theme::danger_alpha(
            crate::appearance::theme::theme(),
            0x0f,
        )));
    if removing_this {
        trash = trash.child(crate::ui::spinner(
            12.,
            crate::appearance::theme::theme().danger,
        ));
    } else {
        trash = trash.child(crate::ui::icon(
            "icon-trash-solid",
            14.,
            crate::appearance::theme::theme().danger,
        ));
    }
    if removing_this || chat.cfg.pkg_op.is_some() {
        trash = trash.opacity(0.5);
    } else {
        trash = trash
            .cursor_pointer()
            .hover(|s| {
                s.bg(gpui::rgba(crate::appearance::theme::danger_wash(
                    crate::appearance::theme::theme(),
                )))
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ =
                    weak_trash.update(cx, |c, cx| c.mc_ask_remove_package(trash_src.clone(), cx));
            });
    }
    // 本页详情内边距与列表 15px 统一（detail_shell 默认 p20）
    detail_shell("mc-detail")
        .p(px(15.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_h(px(28.))
                // 版本号夹在 title 与范围标之间：不加粗（普通字重、次级色），
                // 未安装/无 version 字段时整段不渲染
                .child(
                    div()
                        .font_family(crate::editor::markdown::MONO_FAMILY)
                        .text_size(crate::appearance::ui_size(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text))
                        .child(SharedString::from(
                            pi_link::skills::display_source(&src).to_string(),
                        )),
                )
                .children(pi_link::skills::package_installed_version(&src).map(|ver| {
                    div()
                        .font_family(crate::editor::markdown::MONO_FAMILY)
                        .text_size(crate::appearance::ui_size(12.))
                        .text_color(rgb(t.text_dim))
                        .child(SharedString::from(ver))
                }))
                .child(scope_tag(&tr("scope.global"), false))
                .child(div().flex_1())
                .children(pl_update_button(chat, weak, &src, t))
                .child(trash),
        )
        // 详情排版与技能页同款：field = 标签在上、内容在下（040 定稿）
        .child(field(
            &tr("about.description"),
            div()
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(
                    description.unwrap_or_else(|| "—".to_string()),
                )),
        ))
        .child(field(
            &tr("pi_extensions.state"),
            div().flex().flex_col().gap(px(2.)).child(if disabled {
                SharedString::from(tr("status.disabled").to_string())
            } else {
                SharedString::from(tr("status.enabled").to_string())
            }),
        ))
        .child(field(
            &tr("tokens.prompt_size"),
            // 尚未测得（延迟加载未跑完/未安装）显示「—」
            mono_text(
                match chat.pool.ext_tokens.get(&src) {
                    Some(e) => format!(
                        "{} tokens",
                        crate::services::format::fmt_thousand(e.ext.max(0) as u64)
                    ),
                    None => "—".to_string(),
                },
                true,
            ),
        ))
        .child(field(
            &tr("extensions.source"),
            mono_text(src.clone(), false),
        ))
        .child(field(
            &tr("extensions.path"),
            div()
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(breakable_path(
                    &pi_link::skills::package_install_dir(&src).to_string_lossy(),
                ))),
        ))
        .into_any_element()
}

/// 082 列表 title 行的【更新全部(n)】：UI 规范按钮（config_button，与新
/// 会话页通知统一，验收定稿）；恒渲染：无可更新/任一 op 进行中为禁用，
/// 更新全部进行中显示「更新中…」。
fn pl_update_all_button(
    chat: &Chat,
    weak: &gpui::WeakEntity<Chat>,
    _t: &crate::appearance::theme::Theme,
) -> Option<gpui::AnyElement> {
    let updating_all = matches!(
        chat.cfg.pkg_op.as_ref(),
        Some(crate::settings::pi_extensions::PkgOp::Update(None))
    );
    let n = chat.aux.pi_extension_updates.available();
    let label = if updating_all {
        tr("extensions.updating_all").to_string()
    } else {
        format!("{}({n})", tr("extensions.update_all"))
    };
    Some(config_button(
        "pkg-update-all",
        weak,
        &label,
        Btn::Secondary,
        true,
        updating_all || chat.cfg.pkg_op.is_some() || n == 0,
        |c, cx| c.mc_update_all_packages(cx),
    ))
}

/// 082 详情【更新】按钮（删除 icon 左侧）：UI 规范按钮（config_button，
/// small 与垃圾桶 28px 对齐）。仅该包检测为「有可用更新」时显示（验收
/// 定稿：没有更新的包不显示）；更新本包时显示「更新中…」禁用，任一 op
/// 进行中禁用。
fn pl_update_button(
    chat: &Chat,
    weak: &gpui::WeakEntity<Chat>,
    src: &str,
    _t: &crate::appearance::theme::Theme,
) -> Option<gpui::AnyElement> {
    let updating_this = matches!(
        chat.cfg.pkg_op.as_ref(),
        Some(crate::settings::pi_extensions::PkgOp::Update(Some(s))) if *s == src
    );
    if !updating_this
        && chat.aux.pi_extension_updates.state_of(src)
            != Some(crate::services::pi_extension_updates::PkgUpdateState::UpdateAvailable)
    {
        return None;
    }
    let label = if updating_this {
        tr("extensions.updating_all").to_string()
    } else {
        tr("extensions.update").to_string()
    };
    let s = src.to_string();
    Some(config_button(
        "pkg-update",
        weak,
        &label,
        Btn::Secondary,
        true,
        chat.cfg.pkg_op.is_some(),
        move |c, cx| c.mc_update_package(s.clone(), cx),
    ))
}
