//! composer 控件行：左 = 图片/工具预设，右 = 用量环/模型/思考/发送停止；
//! 附插件与 MCP 两个胶囊按钮。BAR_FONT 单点在此。

use gpui::{Context, MouseButton, SharedString, div, prelude::*, px, rgb};

use super::*;
use crate::Chat;
use crate::PillMenu;
use crate::i18n::tr;
use crate::ui::{WithTip, icon, icon_hover};

/// 操作栏字体大小（工具预设/模型/思考统一；单点改这里）。
/// inputpanel 操作栏 = 面板字体槽位（字体大小设置.md §1）：字号 = 面板
/// 字体字号 −1（`UI_BASE - 1`，fn_bar::FN_BAR 同款）、字体**族**由
/// composer_bar 栏根 + [`bar_trigger`] 显式 `.font_family(panel_font)`
/// 钉住（栏基座也复用于设置·子代理页，故基座自钉，不依赖祖先）。
const BAR_FONT: f32 = crate::appearance::UI_BASE - 1.;

/// 悬停标志更新 + 淡出状态机（乱序免疫）：只按 (was_open, open) 转移，

/// 扩展按钮（040 定稿 + 2026-10 改版）：工具胶囊右边，**仅「full+」档激活**。
/// 点击开合扩展菜单（勾选即生效，无确认按钮）；非 full+ 档置灰不可点。
pub(crate) mod toggle;
pub(super) use toggle::composer_bar;
/// 扩展按钮（040 定稿 + 2026-10 改版）：工具胶囊右边，**仅「full+」档激活**。
/// 点击开合扩展菜单（勾选即生效，无确认按钮）；非 full+ 档置灰不可点。
fn plugin_button(
    chat: &mut Chat,
    t: &'static crate::appearance::theme::Theme,
    cx: &mut Context<Chat>,
) -> gpui::AnyElement {
    // 激活条件只有一个：**当前档是「full+」**（内部键 custom）。运行中也能
    // 点开勾选，清单在下一轮发送前重绑生效（pending_ext_sources 链路）。
    // 046 任务页嵌入态：档位与计数读任务表单（清单落任务 spec，不碰背后
    // 会话的 ext_sources——2026-11-23 修，此前读的是背后会话的档位/清单）
    let (is_custom, n, open) = if chat.layout.content_view == crate::ContentView::Tasks {
        (
            chat.tasks.page.tools == "custom",
            crate::tasks::ext_count(&chat.tasks.page.extensions, &chat.pool.globals.packages),
            chat.dlg.pi_extension_picker.is_some(),
        )
    } else {
        let r = chat.rt().read(cx);
        (
            r.tool_preset_key() == "custom",
            r.ext_sources.len(),
            chat.dlg.pi_extension_picker.is_some(),
        )
    };
    let active = is_custom;
    // 2026-10-13 用户定夺：去掉「扩展」二字 + 方括号计数——按钮 = plug 图标
    // + `[n]`；n=0 也显示 `[0]`（已挂载扩展数的常驻视觉提示）
    let label = format!("[{n}]");
    let color = if !active {
        t.text_faint
    } else if open {
        t.accent
    } else {
        t.text_muted
    };
    let mut el = bar_trigger("plugins-menu", Some("plug"), &label, false, color, active);
    if active {
        el = el.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &gpui::MouseDownEvent, _w, cx| {
                this.toggle_plugin_menu_at(event.position, cx);
            }),
        );
    }
    // 统一定位测量端：抓按钮 bounds（paint 期，每帧覆盖）
    el.child(crate::PillBtns::tracker(&chat.dlg.pill_btn.ext))
        .into_any_element()
}

/// MCP 按钮（043 定稿 + 2026-11 改版）：扩展按钮右边的兄弟节点。**不设档位
/// 守卫**——扩展只在 full+ 档挂载，MCP 各档都装载。按钮 = server 图标 +
/// `[n]`（n=已启用数；n=0 也显示 `[0]`，与扩展按钮同款常驻提示），常驻渲染。
/// 点击开合 MCP 勾选菜单（勾选即生效，写盘 + 运行中标记重绑）。
fn mcp_button(
    chat: &mut Chat,
    t: &'static crate::appearance::theme::Theme,
    cx: &mut Context<Chat>,
) -> gpui::AnyElement {
    // 计数按宿主分流（2026-12-01）：任务页 = 任务配方里的 server 数（None
    // = 沿用全局启用集）；会话区（任务会话与普通会话同口径）= 本会话显式集
    // session_mcp_servers（否则真机 2026-12-01 出现「胶囊 [0] 但 ghzw 明明
    // 可用」）；无显式集回落全局启用数。
    let enabled_n = chat
        .cfg
        .mcp_servers
        .iter()
        .filter(|s| s.scope == pi_link::mcp::Scope::Global && s.enabled)
        .count();
    let n = if chat.layout.content_view == crate::ContentView::Tasks {
        chat.tasks.page.mcp.clone().map_or(enabled_n, |l| l.len())
    } else {
        match chat.rt().read(cx).session_mcp_servers.clone() {
            Some(list) => list.len(),
            None => enabled_n,
        }
    };
    let open = chat.dlg.mcp_picker.is_some();
    let label = format!("[{n}]");
    let color = if open { t.accent } else { t.text_muted };
    let el = bar_trigger("mcp-menu", Some("server"), &label, false, color, true).on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, event: &gpui::MouseDownEvent, _w, cx| {
            this.toggle_mcp_menu_at(event.position, cx);
        }),
    );
    // 统一定位测量端：抓按钮 bounds（paint 期，每帧覆盖）
    el.child(crate::PillBtns::tracker(&chat.dlg.pill_btn.mcp))
        .into_any_element()
}

/// 031-1 计划模式状态 pill（仅计划态渲染，见 bar_left_group 插入点）：
/// notebook-pen 图标 + 「计划」，悬停原位换 x（§5.10 状态驱动，send/stop
/// 先例），tooltip「取消计划模式」；点击 = mc_toggle_plan
/// （计划态下即退出）。不开菜单、无 PillBtns 槽位。
fn plan_marker_button(
    chat: &mut Chat,
    t: &'static crate::appearance::theme::Theme,
    cx: &mut Context<Chat>,
) -> gpui::AnyElement {
    let icon_name: &'static str = if chat.composer.plan_marker_hover {
        "x"
    } else {
        "notebook-pen"
    };
    let color = if chat.composer.plan_marker_hover {
        t.text
    } else {
        t.text_muted
    };
    bar_trigger(
        "plan-marker",
        Some(icon_name),
        &tr("plan.marker"),
        false,
        color,
        true,
    )
    .with_tip("plan.marker_tip")
    .on_hover(cx.listener(|this, h: &bool, _w, cx| {
        if this.composer.plan_marker_hover != *h {
            this.composer.plan_marker_hover = *h;
            cx.notify();
        }
    }))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, _: &gpui::MouseDownEvent, _w, cx| {
            this.mc_toggle_plan(cx);
        }),
    )
    .into_any_element()
}

/// 操作栏触发钮基座（InputPanel 五颗触发钮唯一样式落点：工具/模型/思考/
/// 扩展/MCP，2026-11-07 自各处内联样式收口）：28px 高、gap5、圆角 4、
/// 左右 4px 内边距（背景较内容左右各扩 4px，2026-11-12 用户令；含 + 钮
/// 操作栏背景圆角统一 4px）、
/// BAR_FONT 字号；可选前置 icon（`icon_hover` 悬停提亮，尺寸**恒
/// [`tokens::icon::MD`]**——同一控件行 icon 不许两种大小，2026-11-08 用户
/// 定稿，原 plug 16 特档一并废除；参数已删，想漂移都没门）+ 文案 + 可选
/// 右挂 chevron。`color` = icon+文案色（open→accent / 锁定→text_faint /
/// 常态→text_muted 由调用方按各自语义给），`hoverable` = 可点态（挂
/// cursor + hover 洗底提字；锁定钮不挂）。点击行为、tracker、守卫由调用
/// 方续挂——设置·子代理页表单（settings/agents）同款复用。
pub(crate) fn bar_trigger(
    id: &'static str,
    icon_name: Option<&'static str>,
    label: &str,
    chevron: bool,
    color: u32,
    hoverable: bool,
) -> gpui::Stateful<gpui::Div> {
    let ui = crate::appearance::ui_size;
    let t = crate::appearance::theme::theme();
    let mut el = div()
        .id(id)
        .h(px(28.))
        // 允许整钮收缩到内容以下（flex item min-width:auto 默认不缩）；
        // 收缩量由 label 壳吸收（下方省略壳），icon/chevron 定宽不缩
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(4.))
        .rounded(px(4.))
        .font_family(crate::appearance::panel_font().family.clone())
        .text_size(ui(BAR_FONT))
        .text_color(rgb(color))
        .children(icon_name.map(|name| {
            div()
                .flex_shrink_0()
                .child(icon_hover(name, crate::ui::tokens::icon::MD, color))
        }))
        .child(
            // label 省略壳（2026-12-01）：文本层 TextOverflow::Truncate 出
            // ——窄容器（右 dock/详情面板）长模型名自动缩成 …，思考 pill
            // 不再被挤出行；宽容器全名照旧。短文案零影响。
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(label.to_string())),
        )
        .when(chevron, |d| {
            d.child(div().flex_shrink_0().child(icon(
                "chevron-down",
                10.,
                if hoverable { t.text_dim } else { t.text_faint },
            )))
        });
    if hoverable {
        el = el
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(t.bg_hover)).text_color(rgb(t.text)));
    }
    el
}

/// 左组：`!` shell 模式提示，或 图片 + 工具预设 + 扩展/MCP 胶囊。
/// （自 composer_bar 拆出，函数行数守卫。）
#[allow(clippy::too_many_arguments)]
fn bar_left_group(
    chat: &mut Chat,
    locked: bool,
    tools_locked: bool,
    tools_open: bool,
    tools_label: &str,
    bash_mode: bool,
    bash_excluded: bool,
    t: &'static crate::appearance::theme::Theme,
    cx: &mut Context<Chat>,
) -> gpui::AnyElement {
    if bash_mode {
        // `!` shell 模式：左组换成模式提示（覆盖图片/工具/插件位，
        // 不额外占一行；右侧环/模型/思考/发送照旧）
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(8.))
            .h(px(28.))
            .child(icon(
                "icon-terminal-solid",
                crate::ui::tokens::icon::MD,
                t.text_dim,
            ))
            .child(
                div()
                    .font_family(crate::appearance::panel_font().family.clone())
                    .text_size(crate::appearance::ui_size(BAR_FONT))
                    .text_color(rgb(t.text_dim))
                    .child(SharedString::from(if bash_excluded {
                        tr("composer.shell_local_only")
                    } else {
                        tr("composer.shell_to_model")
                    })),
            )
            .into_any_element()
    } else {
        // 左侧：图片 + 工具预设（内容裸宽，组内间距 15px——2026-10-13 用户
        // 定夺；盒间距即字形间距，不做按钮内边距）
        // 任务页嵌入态（046）：工具胶囊 = 静态「full+」单档标签（2026-12-01
        // 用户令：ext/MCP 配方即配 full+，其余档会让 agent 运行卡死——不再
        // 给换档入口：无 chevron、不可点、不弹菜单）
        let task_form = chat.layout.content_view == crate::ContentView::Tasks;
        div()
            .flex()
            .items_center()
            .gap(px(15.))
            .child(
                // 图片
                div()
                    .id("attach-image")
                    // 方形 hover 底（ZCode parity，2026-11-11 四轮用户令）：
                    // 28×28 居中 18px 字形，ml(3) 保字形左缘 18 = 正文首行左
                    // 对齐；圆角 4 与操作栏各背景统一（2026-11-12 用户令）
                    .ml(px(3.))
                    .size(px(28.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(if locked { t.text_faint } else { t.text_muted }))
                    .when(!locked, |d| d.cursor_pointer())
                    .hover(move |s| {
                        if locked {
                            s
                        } else {
                            s.bg(rgb(t.bg_hover)).text_color(rgb(t.text))
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                            // 任务嵌入态跳过：任务页工具栏是 spec 草稿编辑器，
                            // 与会话进程运行态无关（compacting 守卫只属
                            // InputPanel；agent 经 schedule_task 建长指令
                            // 任务后跑会话时点任务页 + 钮不应被静默锁死）
                            if this.layout.content_view != crate::ContentView::Tasks
                                && this.rt().read(cx).compacting
                            {
                                return;
                            }
                            // 031-2 五轮定夺：+ 钮 = 钉住统一菜单技能页
                            //（无前缀触发，不往输入里插 `/`，草稿保留为查询
                            // 词）；图片附件入口 = Ctrl+V 粘贴
                            this.composer.menu_pinned = Some(crate::MenuKind::Skill);
                            this.composer.menu_dismissed = false;
                            window.focus(&this.focus_handle(cx));
                            cx.notify();
                        }),
                    )
                    .child(icon_hover(
                        "plus",
                        18.,
                        if locked { t.text_faint } else { t.text_muted },
                    )),
            )
            .child(
                // 工具预设 pill（基座 = bar_trigger，点击行为与锚点留在本处）。
                // 会话区 = 「档名∨」五档菜单；任务页嵌入态见上方 task_form 注
                bar_trigger(
                    "tools-menu",
                    Some("wrench"),
                    tools_label,
                    !task_form,
                    if task_form {
                        t.text_muted
                    } else if tools_locked {
                        t.text_faint
                    } else if tools_open {
                        t.accent
                    } else {
                        t.text_muted
                    },
                    !tools_locked && !task_form,
                )
                .when(!tools_locked && !task_form, |d| {
                    d.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _w, cx| {
                            // 本处理器只在会话区可达（任务页胶囊已改静态不可
                            // 点），运行态守卫只属 InputPanel（换预设 =
                            // kill+respawn 重绑会话）
                            if this.rt().read(cx).compacting {
                                return;
                            }
                            if this.rt().read(cx).agent_running {
                                // 置灰之外再给一句说明：工具预设换不了是因为要重绑进程
                                this.set_status(
                                    crate::i18n::tr("compaction.preset_locked").to_string(),
                                    cx,
                                );
                                return;
                            }
                            this.dlg.pill_anchor = Some(crate::PillBtns::anchor(
                                &this.dlg.pill_btn.tools,
                                event.position,
                            ));
                            this.dlg.pill_menu = match this.dlg.pill_menu {
                                Some(PillMenu::Tools) => None,
                                _ => Some(PillMenu::Tools),
                            };
                            cx.notify();
                        }),
                    )
                })
                // 统一定位测量端：抓按钮 bounds（paint 期，每帧覆盖）
                .child(crate::PillBtns::tracker(&chat.dlg.pill_btn.tools)),
            )
            // 031-1 计划模式状态 pill：**仅计划态渲染**（提示当前状态），
            // 工具胶囊右侧挤开 ext/MCP（flex 兄弟节点；各自弹窗锚点 paint
            // 在自身，不受影响）。常态 notebook-pen 图标，悬停原位换 x
            // （2026-11-09 用户定稿）；点击退出计划模式（同工具菜单行一条
            // mc_toggle_plan 分派——乐观翻转+广播确认）。不开菜单，无锚点
            // 槽位；tooltip 走 §5.10 WithTip。
            .children(
                chat.rt()
                    .read(cx)
                    .plan_enabled
                    .then(|| plan_marker_button(chat, t, cx)),
            )
            // 扩展按钮（040 定稿）：**工具胶囊的兄弟节点**，不是子节点——
            // 塞进胶囊里点它会冒泡触发工具菜单（用户踩过）。仅「full+」档
            // 激活，点开扩展菜单（勾选即生效，单列已勾置顶）。
            .child(plugin_button(chat, t, cx))
            // MCP 按钮（043）：扩展按钮右边的兄弟节点（常驻渲染，n=0 显 [0]）
            .child(mcp_button(chat, t, cx))
            .into_any_element()
    }
}
