//! 子代理右表单：agent_detail 全字段装配（名称/简介/定制指令/轮次等）
//! 与 detail_shell / seg_control 构件。

use super::menus::{model_thinking_control, skills_trigger, tools_control};
use super::*;

/// 右栏表单：新建 / 损坏 / 内置只读 / 自定义可编辑 四态。
pub(super) fn agent_detail(
    chat: &mut Chat,
    weak: &gpui::WeakEntity<Chat>,
    section: &str,
    d: &SettingsFormData,
    window: &gpui::Window,
) -> gpui::AnyElement {
    let t = T();
    let SettingsFormData {
        ag_name,
        ag_desc,
        ag_prompt,
        ag_turns,
        ag_inject,
        ag_cwd_pf,
        ag_dirty,
        ag_name_value,
        ag_desc_value,
        ag_prompt_value,
        ..
    } = d;

    // 新建态：空表单（可编辑）
    let (agent, is_new) = if section == AG_NEW {
        (None, true)
    } else {
        (
            chat.cfg.mc_agents.iter().find(|a| a.id == section).cloned(),
            false,
        )
    };
    let builtin = agent
        .as_ref()
        .map(|a| !a.origin.is_custom())
        .unwrap_or(false);
    let readonly = builtin; // 内置只读灰化
    let broken = agent.as_ref().and_then(|a| a.error.clone());

    // label 列宽 = 本页全部标签实测最宽（§9-7；含条件渲染行，各态列宽稳定）
    let lw = agent_label_w(
        &[
            tr("agents.name"),
            tr("agents.desc"),
            tr("agents.model"),
            tr("agents.tools"),
            tr("agents.skills_pick"),
            tr("agents.prompt"),
            tr("agents.inject_agents_md"),
            tr("agents.max_turns"),
            tr("agents.workdir"),
        ],
        window,
    );

    let head = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .flex_shrink_0()
        .child(
            div()
                .w(px(lw))
                .flex_shrink_0()
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(t.text))
                .child(tr("agents.name")),
        )
        .child({
            // 只读态渲染静态文本（TextInput 无禁用 API，原型 .frm.ro 整表单禁交互）
            if readonly {
                div()
                    .w(px(250.))
                    .h(px(30.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .opacity(0.62)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(crate::appearance::ui_size(12.))
                    .text_color(rgb(t.text))
                    .child(SharedString::from(ag_name_value.clone()))
            } else {
                div().w(px(250.)).flex_shrink_0().child(ag_name.clone())
            }
        })
        .child(div().flex_1())
        // 删除已挪列表行尾 icon 钮（2026-11-22 用户令）；表单头只留保存。
        // 保存钮 dirty 门控（2026-11-22 用户令，任务详情保存钮同款）：
        // 内容未改动 disable、有改动才点亮；改动小点提示同步取消
        .when(is_new || !builtin, |d| {
            d.child(config_button(
                "ag-save",
                weak,
                &tr("agents.save"),
                Btn::Primary,
                true,
                !*ag_dirty,
                |c, cx| c.mc_agent_save(cx),
            ))
        });

    let mut form = div().flex().flex_col().gap(px(16.)).mt(px(16.)).flex_1();

    // 损坏态：红条 + 打开文件修复（删除在列表行尾 icon 钮，2026-11-22 挪）
    if let Some(err) = broken {
        form = form
            .child(error_note(&format!("{}：{err}", tr("agents.broken"))))
            .child(config_button(
                "ag-fix",
                weak,
                &tr("agents.open_fix"),
                Btn::Secondary,
                true,
                false,
                {
                    let path = agent
                        .as_ref()
                        .and_then(|a| a.path.clone())
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    move |c, cx| c.mc_agent_open_fix(path.clone(), cx)
                },
            ));
        return detail_shell_with(head, form);
    }

    // 描述
    form = form.child(agent_row(
        &tr("agents.desc"),
        if readonly {
            div()
                .w_full()
                .opacity(0.62)
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(ag_desc_value.clone()))
        } else {
            div().w_full().child(ag_desc.clone())
        },
        true,
        lw,
    ));

    // 模型 + 思考强度（InputPanel 同款触发钮 + composer 菜单组件全复用，
    // 2026-11-07 对齐定稿）；工具 = 档位/ext/mcp 三菜单
    if let Some(panel) = chat.dlg.settings.clone() {
        form = form
            .child(agent_row(
                &tr("agents.model"),
                model_thinking_control(chat, &panel, weak, d, readonly),
                false,
                lw,
            ))
            .child(agent_row(
                &tr("agents.tools"),
                tools_control(chat, &panel, weak, d, readonly),
                false,
                lw,
            ));
    }

    // 技能设置（继承 | 自定义下拉，2026-11-08 设计对齐）：菜单 = 技能页
    // 同一份列表（mc_skills，全局在前项目在后）+ 搜索 + 全选。
    // 只读态（内置）不渲染定制入口。
    if let Some(panel) = chat.dlg.settings.clone() {
        form = form.child(agent_row(
            &tr("agents.skills_pick"),
            skills_trigger(chat, &panel, weak, d, readonly),
            false,
            lw,
        ));
    }

    // 定制指令 textarea（170px，追加在 Pi 系统指令之后）；只读态渲染静态文本块
    form = form.child(agent_row(
        &tr("agents.prompt"),
        if readonly {
            div()
                .w_full()
                .h(px(170.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.bg_panel))
                .p(px(8.))
                .px(px(10.))
                .opacity(0.62)
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(t.text))
                .child(SharedString::from(ag_prompt_value.clone()))
        } else {
            div()
                .w_full()
                .h(px(170.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(t.border))
                .bg(rgb(t.bg_panel))
                .child(ag_prompt.clone())
        },
        true,
        lw,
    ));

    // 环境注入（默认注入 = 与主代理一致的环境上下文；2026-11-08 设计对齐，
    // 自「最大轮次」行拆出独立行）
    let inject_hint = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(crate::appearance::ui_size(11.))
        .text_color(rgb(t.text_dim))
        .child(tr("agents.env_inject_hint"));
    let inject_sw = config_switch("ag-inject", weak, *ag_inject, readonly, |c, cx| {
        if let Some(st) = c.dlg.settings.clone() {
            let _ = st.update(cx, |s, cx| {
                s.ag_inject = !s.ag_inject;
                s.ag_dirty = true;
                cx.notify();
            });
        }
    });
    form = form.child(agent_row(
        &tr("agents.inject_agents_md"),
        // 开关在前、说明随后左对齐（2026-11-08 用户定稿）
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .child(inject_sw)
            .child(inject_hint),
        false,
        lw,
    ));

    // 最大轮次 seg（5/30/100/不限/指定；指定 = 主代理委派时给 maxloop）
    form = form.child(agent_row(
        &tr("agents.max_turns"),
        turns_seg(weak, ag_turns, readonly),
        false,
        lw,
    ));

    // 工作目录（继承 | PF运行目录；默认继承，2026-11-08 设计对齐）
    form = form.child(agent_row(
        &tr("agents.workdir"),
        workdir_seg(weak, *ag_cwd_pf, readonly),
        false,
        lw,
    ));

    if readonly {
        form = form.child(note(&tr("agents.readonly_builtin")));
    }

    detail_shell_with(head, form)
}

/// detail 容器（head + form）。
fn detail_shell_with(head: gpui::Div, form: gpui::Div) -> gpui::AnyElement {
    div()
        .id("mc-agents-detail")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .p(px(15.))
        .text_size(crate::appearance::ui_size(12.))
        .flex()
        .flex_col()
        .child(head)
        .child(form)
        .into_any_element()
}

/// 最大轮次五档 seg（原型 `.seg`；2026-11-08 设计对齐 + 2026-11-10 加 5 档）：
/// 5/30/100/不限/指定。「指定」= 主代理委派时给 maxloop，profile 不写
/// maxTurns（原数字输入退役）；5 档给内置摘要机用，不另造语义。
fn turns_seg(
    weak: &gpui::WeakEntity<Chat>,
    turns: &MaxTurnsTier,
    readonly: bool,
) -> gpui::AnyElement {
    seg_control(
        weak,
        readonly,
        [
            (MaxTurnsTier::Five, "5", *turns == MaxTurnsTier::Five),
            (MaxTurnsTier::Thirty, "30", *turns == MaxTurnsTier::Thirty),
            (
                MaxTurnsTier::Hundred,
                "100",
                *turns == MaxTurnsTier::Hundred,
            ),
            (
                MaxTurnsTier::Unlimited,
                tr("agents.unlimited"),
                *turns == MaxTurnsTier::Unlimited,
            ),
            (
                MaxTurnsTier::Custom,
                tr("agents.specify"),
                *turns == MaxTurnsTier::Custom,
            ),
        ],
        |s, tier| s.ag_turns = tier,
    )
}

/// 工作目录两档 seg（2026-11-08 设计对齐）：继承委派者 | PF 数据目录
/// （profile `cwd: pf-data`，子进程落 PF 数据目录）。
fn workdir_seg(weak: &gpui::WeakEntity<Chat>, cwd_pf: bool, readonly: bool) -> gpui::AnyElement {
    seg_control(
        weak,
        readonly,
        [
            (false, tr("agents.inherit"), !cwd_pf),
            (true, tr("agents.workdir_pf"), cwd_pf),
        ],
        |s, v| s.ag_cwd_pf = v,
    )
}

/// seg 通用装配（最大轮次/工作目录共用一份壳）。视觉 = 任务详情-类型
/// type_seg（tasks/form.rs，2026-11-22 用户拍板「凸/凹」）同款：轨道 = 凹槽
/// （bg_panel 沉底 + 边框 + SP1 内衬，CTRL 圆角），选中段 = 凸起（t.bg 浮出
/// 槽底 + t.border 描边 + SEMIBOLD，INLINE 圆角），未选段 = 凹陷（透明底/
/// 透明描边 + text_muted，hover 提亮）。芯片走 SM_H 24：SP1 内衬×2 + 边框
/// ×2 后轨道总高 30。`options` = (值, 文案, 选中)，`set` 写对应表单字段 +
/// 脏标。
fn seg_control<T: Copy + PartialEq + 'static>(
    weak: &gpui::WeakEntity<Chat>,
    readonly: bool,
    options: impl IntoIterator<Item = (T, &'static str, bool)>,
    set: impl Fn(&mut SettingsPanel, T) + Copy + 'static,
) -> gpui::AnyElement {
    let t = T();
    let mut seg = div()
        .flex()
        .flex_shrink_0()
        .rounded(px(crate::ui::tokens::radius::CTRL))
        .border_1()
        .border_color(rgb(t.border))
        .bg(rgb(t.bg_panel))
        .overflow_hidden()
        .p(px(crate::ui::tokens::space::SP1));
    for (value, label, on) in options {
        let weak_item = weak.clone();
        seg = seg.child(
            div()
                .h(px(crate::ui::tokens::btn::SM_H))
                .px(px(crate::ui::tokens::btn::SM_PX))
                .flex()
                .items_center()
                .text_size(crate::appearance::ui_size(12.))
                .rounded(px(crate::ui::tokens::radius::INLINE))
                // 描边两态都占位（透明 vs 实线），选中切换不推挤文字
                .border_1()
                .when(on, |d| {
                    d.bg(rgb(t.bg))
                        .border_color(rgb(t.border))
                        .text_color(rgb(t.text))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .when(!on, |d| {
                    d.border_color(gpui::transparent_black())
                        .text_color(rgb(t.text_muted))
                })
                .when(!readonly, |d| {
                    d.cursor_pointer()
                        .when(!on, |d| d.hover(|s| s.text_color(rgb(t.text))))
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            let _ = weak_item.update(cx, |c, cx| {
                                if let Some(st) = c.dlg.settings.clone() {
                                    st.update(cx, |s, cx| {
                                        set(s, value);
                                        s.ag_dirty = true;
                                        cx.notify();
                                    });
                                }
                            });
                        })
                })
                .child(SharedString::from(label.to_string())),
        );
    }
    seg.into_any_element()
}
