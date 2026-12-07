//! toolbar pill 弹层：thinking/tools 菜单（composer 胶囊上方锚定）。

use gpui::{div, prelude::*, px, rgb};

use crate::i18n::tr;
use crate::*;

impl Chat {
    /// popup menu overlay anchored above the composer controls row
    pub(super) fn pill_menu_element(
        &self,
        weak: &gpui::WeakEntity<Chat>,
        t: &'static crate::appearance::theme::Theme,
        window: &gpui::Window,
        cx: &gpui::Context<Chat>,
    ) -> Option<gpui::AnyElement> {
        // 任务页嵌入态（046）：pill 菜单读写任务表单字段（tasks/page），
        // 不触会话 RPC/重绑——工具档是 spawn 参数（spec），思考档落 spec
        let task_form = self.layout.content_view == crate::ContentView::Tasks;
        let (thinking_override, preset_key) = if task_form {
            (
                Some(self.tasks.page.thinking.to_string()),
                self.tasks.page.tools.to_string(),
            )
        } else {
            let rt = self.rt();
            let r = rt.read(cx);
            (r.thinking_override.clone(), r.tools_preset.clone())
        };
        self.dlg.pill_menu.map(|menu| {
            let weak_menu = weak.clone();
            // 档位表 + 行渲染都收口在 session::menu_rows（设置·子代理页同源
            // 复用，2026-11-07）；这里只分派 on_pick 的写入目标
            let items: Vec<gpui::AnyElement> = match menu {
                PillMenu::Thinking => {
                    let cur = thinking_override.as_deref().unwrap_or("auto");
                    let rows = crate::session::menu_rows::thinking_rows(cur)
                        .into_iter()
                        .map(|row| {
                            let weak_row = weak_menu.clone();
                            let key_for_rpc = row.key;
                            crate::session::menu_rows::pill_row(
                                &weak_row,
                                move |c, cx| {
                                    c.dlg.pill_menu = None;
                                    if c.layout.content_view == crate::ContentView::Tasks {
                                        c.tasks.page.thinking = key_for_rpc;
                                    } else {
                                        c.set_thinking_level(&key_for_rpc, cx);
                                    }
                                },
                                row,
                            )
                        })
                        .collect::<Vec<_>>();
                    rows
                }
                PillMenu::Tools => {
                    // 031-1 计划模式顶项：独立勾选（与下方三/五档正交，不碰
                    // 档位选中态），分隔线与档位分隔（需求原文）；点击发
                    // /plan（乐观翻转 + 防哑弹见 mode::state）。计划模式的
                    // 唯一 UI 指示 = 此菜单条目（用户裁决，禁状态栏/标记）。
                    // 任务页嵌入态不出（计划属会话运行态，spec 无此字段）
                    let plan_on = {
                        let rt = self.rt();
                        rt.read(cx).plan_enabled
                    };
                    let mut items: Vec<gpui::AnyElement> = Vec::new();
                    if !task_form {
                        items.push(crate::session::menu_rows::pill_row(
                            &weak_menu,
                            |c, cx| {
                                c.dlg.pill_menu = None;
                                c.mc_toggle_plan(cx);
                            },
                            crate::session::menu_rows::PillRow {
                                key: "pf-plan",
                                label: tr("plan.menu").to_string(),
                                desc: tr("plan.menu_desc").to_string(),
                                active: plan_on,
                            },
                        ));
                        // 菜单分隔线（§5.6：1px t.border，上下留白 6）
                        items.push(
                            div()
                                .mx(px(crate::session::picker_shell::PAD))
                                .my(px(6.))
                                .h(px(1.))
                                .bg(rgb(t.border))
                                .into_any_element(),
                        );
                    }
                    items.extend(
                        crate::session::menu_rows::tools_preset_rows(&preset_key)
                            .into_iter()
                            // chat-only 档自 InputPanel 菜单隐藏（2026-12-01
                            // 用户令：用不到了）——只在消费端滤，共享表不删
                            // 行：档位本身与 spawn 分支保留（存量会话可能停
                            // 在该档，pill 照显示、可换出），设置·子代理页
                            // 044-0 六档不变
                            .filter(|row| row.key != "chat-only")
                            // 2026-12-07 用户令：composer 菜单收敛三档（只读/
                            // 默认/全量+）——full 精确集档与 chat-only 同法只
                            // 在消费端滤（共享表行、spawn 分支、设置页均保留），
                            // 存量停在 full 的会话 pill 照显示、可换出
                            .filter(|row| row.key != "full")
                            // 046 任务页嵌入态：档位固定 full+ 单档（2026-12-01
                            // 用户令：其余档会让 agent 运行卡死，工具胶囊已改
                            // 静态不弹菜单）——此过滤兜「会话区开着菜单切到
                            // 任务页」的残留路径（pill_menu 是 app 级状态，
                            // 切视图不自动收起）
                            .filter(|row| !task_form || row.key == "custom")
                            .map(|mut row| {
                                // 2026-12-07 用户令：中文界面档名（只读/默认/
                                // 全量+），说明文案对齐用户定稿（键在 i18n 表）
                                row.label =
                                    crate::session::menu_rows::preset_display_label(row.key);
                                let weak_row = weak_menu.clone();
                                let key_for_rpc = row.key;
                                crate::session::menu_rows::pill_row(
                                    &weak_row,
                                    move |c, cx| {
                                        c.dlg.pill_menu = None;
                                        if c.layout.content_view == crate::ContentView::Tasks {
                                            // 直写表单字段（不走重绑链——工具档
                                            // 是任务 spec 的 spawn 参数）
                                            c.tasks.page.tools = key_for_rpc;
                                        } else {
                                            c.mc_set_tools_preset(&key_for_rpc, cx);
                                        }
                                    },
                                    row,
                                )
                            }),
                    );
                    items
                }
            };
            // 浮层公共基座：遮挡不穿透 + 点外关闭（ESC 走 composer 的输入框焦点，
            // 这里不抢焦）
            {
                crate::ui::menu::menu_layer(None, &weak_menu, |c, cx| {
                    if c.dlg.pill_menu.is_some() {
                        c.dlg.pill_menu = None;
                        cx.notify();
                    }
                })
            }
            .child({
                // 统一定位（用户定稿）：与扩展/MCP/模型 picker 同一份
                // `pill_anchor_edges`——按钮水平居中 + 半屏定向（上半向下弹、
                // 下半向上弹），左右钳在视口内。InputPanel 弹出菜单行为完全
                // 一致；卡片自身 min_w 保持内容自适应（ picker 卡是定宽）。
                let vp = window.viewport_size();
                let menu_w = px(320.);
                let pos = crate::session::picker_shell::pill_anchor_edges(
                    self.dlg.pill_anchor,
                    vp,
                    menu_w,
                );
                div()
                    .absolute()
                    .left(pos.left)
                    .when_some(pos.top, |d, top| d.top(top))
                    .when_some(pos.bottom, |d, bottom| d.bottom(bottom))
                    .min_w(menu_w)
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(t.border))
                    .bg(rgb(t.bg))
                    .shadow_lg()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    // 内容区外围上下 PAD（同扩展菜单的头/列表外围留白节奏；
                    // 条目之间不塞 padding）
                    .pt(px(crate::session::picker_shell::PAD))
                    .pb(px(crate::session::picker_shell::PAD))
                    // 浮层规则 4：点卡片本身不关（菜单项自己关）
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(items)
            })
            .into_any_element()
        })
    }
}
