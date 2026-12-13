//! psp 会话子面板视图（itlq.12 自 mod.rs 切出，纯结构搬移）：列表体
//! （行集构建 + 避让平移 + 滚动容器 + 自绘滚动条 + 拖拽漏斗）与控制栏
//! （项目/新建 + 搜索/列表切换/最大化自动隐藏钮组）。

use gpui::{Context, Entity, MouseButton, SharedString, div, prelude::*, px, rgb};

use crate::Chat;
use crate::ListMode;
use crate::appearance::theme::{Theme, theme as T};
use crate::i18n::tr;
use crate::ui::WithTip;
use crate::ui::tokens::align;

use super::project_row::project_row;
use super::psp_drag;
use super::psp_row_views::{pending_row_view, pinned_header_row, session_row_view};
use super::psp_rows::{PspRow, psp_page, psp_rows};

pub(crate) fn psp_view(
    chat: &mut Chat,
    _entity: Entity<Chat>,
    weak: gpui::WeakEntity<Chat>,
    window: &mut gpui::Window,
    cx: &mut Context<Chat>,
) -> gpui::AnyElement {
    // 020-1 会话子面板：控制栏固定在子面板顶（操作行永远可见），只有列表
    // 滚动。之前操作行放滚动容器内时，其按钮 hitbox 被 scroll mask 裁掉，
    // 点击全部失效——这也是设计的本意：操作行不是列表内容。
    let t = T();
    // 统一对齐线（§7 / tokens::align）：控制栏钮图标与列表行图标共
    // 用视觉左缘 ICON_LINE。容器 px = LIST_PX 是唯一水平留白源，
    // 行内 pl = ROW_PL 是对齐补偿（LIST_PX + ROW_PL = ICON_LINE）；右线 =
    // LIST_PX。改线只改 tokens 里 ICON_LINE，这里全自动跟随。
    let sess_min = chat.layout.sess_min;
    let files_min = chat.layout.files_min;
    let mut panel = div()
        .id("sub-sess")
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(psp_ctrl_bar(chat, &weak, t));
    if !sess_min {
        let mut body = div().flex_1().min_h_0().w_full().flex().flex_col();
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        // 避让位移（020 拖拽）的块归属：Project 行之后的一切行都属于该
        // 项目块（Session 自带下标；Empty/More 跟随最近的 Project 行），
        // 整组一起平移让位；首个 Project 之前的孤儿伪标签不参与平移。
        let mut last_pi: Option<usize> = None;
        let __t_rows = std::time::Instant::now();
        let rows_model = psp_rows(chat);
        crate::perf_span("frame.psp.rows", __t_rows);
        let __t_loop = std::time::Instant::now();
        // 徽标取数累计（row_badges = 插件 session_list_render 缓存查找 + hook），
        // 仪器化 2026-11-29 卡顿排查（row_cache 无界增长）。Instant−Duration
        // 回拨起点让 perf_span 打出的 elapsed 恰为累计值。
        let __t_badge = std::time::Instant::now();
        let mut __badge_total = std::time::Duration::ZERO;
        for row in rows_model {
            let block = match &row {
                PspRow::Project(pi) => {
                    last_pi = Some(*pi);
                    None
                }
                // 置顶组行不参与项目块避让平移（头行在所有 Project 之前，
                // 置顶组引用的是别组的项目块）
                PspRow::PinnedHeader | PspRow::PinnedSession { .. } => None,
                PspRow::Session { p, .. } => Some(*p),
                _ => last_pi,
            };
            let shift = block.map(|b| psp_drag::row_shift(chat, b)).unwrap_or(0.);
            match row {
                PspRow::Project(pi) => rows.push(project_row(chat, pi, &weak, t)),
                PspRow::PinnedHeader => rows.push(pinned_header_row(t)),
                PspRow::Session { p, s } => {
                    let __t_b = std::time::Instant::now();
                    let badges = row_badges(chat, p, s, cx);
                    __badge_total += __t_b.elapsed();
                    rows.push(session_row_view(
                        chat, p, s, shift, false, &weak, t, window, cx, &badges,
                    ));
                }
                PspRow::PinnedSession { p, s } => {
                    let __t_b = std::time::Instant::now();
                    let badges = row_badges(chat, p, s, cx);
                    __badge_total += __t_b.elapsed();
                    rows.push(session_row_view(
                        chat, p, s, shift, true, &weak, t, window, cx, &badges,
                    ));
                }
                PspRow::Pending { key } => rows.push(pending_row_view(chat, &key, shift, &weak, t)),
                PspRow::Empty => rows.push(
                    div()
                        .id("psp-empty")
                        .relative()
                        .top(px(shift))
                        .pl(px(45.))
                        .py(px(5.5))
                        // 与「显示更多」行同款：placeholder 色 + 面板字号−1（2026-10-10 定夺）
                        .text_size(crate::appearance::ui_size(11.))
                        .text_color(rgb(t.text_faint))
                        .child(tr("psp.no_sessions"))
                        .into_any_element(),
                ),
                PspRow::More { key } => {
                    let weak_more = weak.clone();
                    let key_more = key.clone();
                    rows.push(
                        div()
                            .id(SharedString::from(format!("psp-more-{key}")))
                            .relative()
                            .top(px(shift))
                            .flex()
                            .justify_center()
                            .py(px(5.5))
                            // placeholder 色 + 面板字号−1（2026-10-10 定夺）
                            .text_size(crate::appearance::ui_size(11.))
                            .text_color(rgb(t.text_faint))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(t.text)))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let key = key_more.clone();
                                let _ = weak_more.update(cx, |chat, cx| {
                                    *chat.psp.psp_shown.entry(key).or_insert_with(psp_page) +=
                                        psp_page();
                                    cx.notify();
                                });
                            })
                            .child(tr("settings.show_more"))
                            .into_any_element(),
                    );
                }
            }
        }
        crate::perf_span("frame.psp.loop", __t_loop);
        crate::perf_span("frame.psp.badge", __t_badge - __badge_total);
        // psp 会话列表滚动 + 右缘滚动条。Scrollbar 挂在与滚动容器平级的
        // relative 包裹上；留白已进滚动容器本体（包裹 = 整面板宽），滚动条
        // right_0 贴 dock 右缘；ZED Regular 视觉：只有 thumb 无 track
        //（track 色已在 sync_gpui_tokens 透明化）。
        body = body.child(
            div()
                .id("psp-scroll-wrap")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    div()
                        .id("psp-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&chat.psp.psp_scroll)
                        // 鼠标进 panel → 滚动条立现；离开 → 3s 后淡出（自绘
                        // psp_scrollbar 读这两个状态自绘透明度）
                        .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                            this.psp.psp_sb_state.set_parent_hovered(*hovered);
                            cx.notify();
                        }))
                        // 滚动时立刻关掉全部浮层（详情卡/项目tooltip/删除确认）
                        //——它们锚定的是行位置，滚动后锚点漂移，钉在原地
                        // 只会错位（用户定稿：滚动 = 菜单立即消失）
                        .on_scroll_wheel(cx.listener(|this, _: &gpui::ScrollWheelEvent, _w, cx| {
                            if this.dlg.hover_card.is_some()
                                || this.dlg.proj_card.is_some()
                                || this.dlg.proj_tip.is_some()
                            {
                                this.dlg.hover_card = None;
                                this.dlg.proj_card = None;
                                this.dlg.proj_tip = None;
                                cx.notify();
                            }
                        }))
                        // 项目拖拽（020）：容器级 drag_move = 状态同步漏斗——
                        // 列表区内续期、拖出列表区立即清态（指示线消失、收起
                        // 的组复原）；on_drop 兜底整片列表的落点提交（行内半行
                        // 判定已在 project_row 做，这里只消费 proj_drop_ix）
                        .on_drag_move::<psp_drag::ProjDragTab>({
                            let w_sync = weak.clone();
                            move |ev, window, cx| {
                                let inside = ev.bounds.contains(&ev.event.position);
                                let key = ev.drag(cx).key.clone();
                                // 拖拽全程全窗口握紧小手：AnyDrag.cursor_style
                                // 是窗口级光标（优先于一切行光标），拖拽激活时
                                // 从源行样式取值（OpenHand），这里覆写成
                                // ClosedHand；refresh 与拖拽期逐 move 刷新合并
                                let _ = cx.set_active_drag_cursor_style(
                                    gpui::CursorStyle::ClosedHand,
                                    window,
                                );
                                let _ = w_sync.update(cx, |c, cx| {
                                    psp_drag::sync_drag(c, key, inside, cx);
                                });
                            }
                        })
                        .on_drop::<psp_drag::ProjDragTab>({
                            let w_drop = weak.clone();
                            move |_, _, cx| {
                                let _ = w_drop.update(cx, |c, cx| {
                                    let target = c.psp.proj_drop_ix;
                                    psp_drag::commit_drop(c, target, cx);
                                });
                            }
                        })
                        // 水平留白 LIST_PX 挂滚动容器本体（2026-12-03：会话行
                        // 选中色条左右各外扩 4px；gpui 滚动遮罩 = 元素 bounds
                        // 仅减 border 不减 padding（style.rs overflow_mask），
                        // 留白挂外层时外扩部分落在遮罩外被裁，左右描边消失。
                        // 挂本体后留白区在遮罩内，色条可安全外扩）
                        .px(px(align::LIST_PX))
                        .flex()
                        .flex_col()
                        .children(rows),
                )
                // 自绘滚动条（ZED Regular 移植）：贴边 0px；无 track；panel 内
                // 常显、离开 3s+1s 淡出；thumb 悬停加宽；事件不穿透
                .child(
                    div()
                        .absolute()
                        .top(px(0.))
                        .bottom(px(0.))
                        .right_0()
                        .w(px(10.))
                        .child(crate::ui::psp_scrollbar::psp_scrollbar(
                            &chat.psp.psp_sb_state,
                            &chat.psp.psp_scroll,
                        )),
                ),
        );
        panel = panel.child(body);
    }
    // 子面板在 dock 列里的伸缩（020-1）：对面最大化 → 本面板填满；本面板
    // 最小 → 只剩控制栏（auto 高）；常态 = 分隔线占比
    if files_min {
        panel = panel.flex_1().min_h_0();
    } else if sess_min {
        panel = panel.flex_shrink_0();
    } else {
        panel = panel
            .flex_basis(gpui::relative(chat.layout.dock_split))
            .flex_shrink_0()
            .min_h_0();
    }
    panel.into_any_element()
}

/// 020-1 会话子面板控制栏（38px、无下 border）：左三 icon+文字（大图标
/// LG18）= 项目（打开项目）/ 会话（新建会话）/ 任务（046 入口，dev-flag）
/// ——三颗常驻 text_soft（2026-11-30 用户令：与栏首项目名、文件树操作栏
/// 项目名三处统一 psp dock title 色，同日复审弃 accent）；右三纯 icon（小图标 MD16）
/// = 搜索 + 列表切换（下拉菜单：项目分组/最近会话/标记会话，图标随模式
/// 换，锚点=钮 paint 期 bounds）+ 最大化（本面板
/// 填满、文件树收起到操作栏）。搜索已降级为小 icon 并入右侧组（去掉文字，
/// 与右侧钮同宽 26 同档 MD16）。左缘 = ICON_LINE 12（容器 pl4 + 钮 px8）、
/// 右缘 = LIST_PX 10，与文件树操作栏同线。
///
/// **自动隐藏**：右侧「搜索」「列表切换」「最大化」三颗常态不可见
/// （opacity 0），鼠标进入本控制栏（group `psp-bar-reveal`）才显影——少三
/// 颗粒常驻图标减视觉冗余。只用绘制期 opacity，钮盒位置/命中区不变（列
/// 对齐不抖）。受设置-界面「部分操作隐藏」总开关（`autohide_icons`，默认
/// on）控制。
fn psp_ctrl_bar(chat: &Chat, weak: &gpui::WeakEntity<Chat>, t: &'static Theme) -> gpui::AnyElement {
    let w_open = weak.clone();
    let w_new = weak.clone();
    let w_tasks = weak.clone();
    let w_search = weak.clone();
    let w_toggle = weak.clone();
    let w_max = weak.clone();
    // 钮盒：h30（tokens::panel_ctrl::BTN_H）px8 gap6，左二带文字（ui_size
    // 12.5 Semibold），右三定宽 26 纯 icon（与文件树操作栏钮盒同宽，列对
    // 齐见下方注释）；前景色/hover 前景参数化：左三入口钮（项目/会话/任务）
    // 传 text_soft（2026-11-30 用户令：与栏首项目名、文件树操作栏项目名
    // 三处统一 psp dock title 色，同日复审弃 accent——太亮）；hover 前景
    // 提到 text；右三纯 icon 钮维持 text_dim→text 亮化不受影响
    let btn = |id: &'static str, fg: u32, fg_hover: u32| {
        div()
            .id(id)
            .h(px(crate::ui::tokens::panel_ctrl::BTN_H))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(crate::ui::tokens::space::SP3))
            .rounded(px(8.))
            .cursor_pointer()
            .group("pc-btn")
            .text_size(crate::appearance::ui_size(12.5))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(rgb(fg))
            .hover(move |s| s.bg(rgb(t.bg_hover)).text_color(rgb(fg_hover)))
    };
    let icon = |name: &'static str, size: f32, fg: u32, fg_hover: u32| {
        gpui::svg()
            .path(SharedString::from(format!("icons/{name}.svg")))
            .text_color(rgb(fg))
            .group_hover("pc-btn", move |s| s.text_color(rgb(fg_hover)))
            .size(px(size))
            .into_any_element()
    };
    // 右缘三颗纯 icon 钮链外组好再进 child（child 实参位置不能写 let）。
    // 自动隐藏（设置-界面「部分操作隐藏」，默认 on）= 常态透明、控制栏
    // hover 显影；命中区/布局不动，关掉开关则恒显。搜索/列表切换/最大化
    // 三颗低频入口一并纳入显影组
    let autohide = |b: gpui::Stateful<gpui::Div>| {
        if crate::services::workspace::autohide_icons() {
            b.opacity(0.)
                .group_hover("psp-bar-reveal", |s| s.opacity(1.))
        } else {
            b
        }
    };
    let search_btn = autohide(
        btn("psp-search", t.text_dim, t.text)
            .w(px(26.))
            .px(px(0.))
            .justify_center(),
    );
    let list_toggle = autohide(
        btn("psp-list-toggle", t.text_dim, t.text)
            .w(px(26.))
            .px(px(0.))
            .justify_center(),
    );
    div()
        .id("psp-ctrl")
        // 自动隐藏的显影组：鼠标在本控制栏内 → 右侧三颗低频钮显影
        .group("psp-bar-reveal")
        .w_full()
        .flex_shrink_0()
        .h(px(crate::ui::tokens::panel_ctrl::BAR_H))
        .flex()
        .items_center()
        .gap(px(2.))
        // 左线 = ICON_LINE（4 + 钮内边距 8）；右缘 = LIST_PX
        .pl(px(4.))
        .pr(px(align::LIST_PX))
        // 左二：icon+文字
        .child(
            btn("psp-open-project", t.text_soft, t.text)
                .with_tip_action("psp.open_project", &crate::OpenProjectPicker)
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = w_open.update(cx, |c, cx| c.open_project_picker(false, cx));
                })
                .child(icon(
                    "icon-project",
                    crate::ui::tokens::icon::LG,
                    t.text_soft,
                    t.text,
                ))
                .child(tr("scope.project")),
        )
        .child(
            btn("psp-new-session", t.text_soft, t.text)
                .with_tip_action("psp.new_session", &crate::NewSession)
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = w_new.update(cx, |c, cx| c.new_session(cx));
                })
                // 会话 icon 是 iconfont 实底形（viewBox 824×767，笔画内容
                // 占 ~79%），比 lucide 描边形（~83%）光学上小一圈——19 =
                // 旧操作行验证过的补偿值（其余两颗 18 时它 19），维持同视高
                .child(icon("icon-new-chat", 19., t.text_soft, t.text))
                .child(tr("psp.session_label")),
        )
        // 046 任务入口第三颗（dev-flag `auto_tasks` 关 = 不渲染，§1.0；
        // 窗口自然不可达——与按钮/弹窗/source 注册三处同源）
        .when(crate::services::workspace::auto_tasks_enabled(), |d| {
            d.child(
                btn("psp-open-tasks", t.text_soft, t.text)
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        let _ = w_tasks.update(cx, |c, cx| c.open_tasks_page(cx));
                    })
                    .child(icon(
                        "calendar-clock",
                        crate::ui::tokens::icon::LG,
                        t.text_soft,
                        t.text,
                    ))
                    .child(tr("task.entry")),
            )
        })
        .child(div().flex_1())
        // 右三：纯 icon（钮盒 26 = 文件树操作栏 bar_btn 同款，bar gap 2 →
        // 与下方操作栏右缘逐列对齐：最大化列、次列图标中心严格同 x）。
        // 搜索居本组最左 = 右缘定宽对齐不动，只往左多占一列
        .child(
            search_btn
                .with_tip_action("psp.search_sessions", &crate::OpenSessionSearch)
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = w_search.update(cx, |c, cx| c.open_session_search_panel(cx));
                })
                .child(icon(
                    "search",
                    crate::ui::tokens::icon::MD,
                    t.text_dim,
                    t.text,
                )),
        )
        .child(
            // 列表切换：下拉菜单（2026-12-13 用户令，替代原两态直切）——
            // 项目分组 / 最近会话 / 标记会话三选一（psp_list_menu 层）；
            // 图标随当前模式换（分组 = folder-list、最近 = icon-flat、
            // 标记 = bookmark）。锚点 = 钮盒 paint 期 bounds（canvas 捕获
            // 到 psp_toggle_bounds，ft_title_bounds 同款；autohide opacity
            // 是绘制态不影响 bounds 捕获）
            list_toggle
                .with_tip("psp.list_mode")
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = w_toggle.update(cx, |c, cx| c.toggle_psp_list_menu(cx));
                })
                .child(icon(
                    match chat.psp.list_mode {
                        ListMode::Grouped => "icon-folder-list",
                        ListMode::Flat => "icon-flat",
                        ListMode::Marked => "bookmark",
                    },
                    crate::ui::tokens::icon::MD,
                    t.text_dim,
                    t.text,
                ))
                .child({
                    let toggle_bounds = chat.layout.psp_toggle_bounds.clone();
                    gpui::canvas(
                        move |bounds, _, _| *toggle_bounds.borrow_mut() = Some(bounds),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0()
                }),
        )
        .child(
            // 最大化（单钮 max↔min 两态切换）：min 态（只剩控制栏）或
            // 常态点击 → 本面板填满、文件树收起到控制栏（max）；max 态
            // 再点 → 本面板收到只剩控制栏（min）。回平分态拖分隔线。
            // Alt+1 = 同一键（082 全局绑定，chip 反查 keymap）。与搜索/
            // 列表切换同入显影组（自动隐藏，见 autohide 头注）
            autohide(
                btn("psp-panel-max", t.text_dim, t.text)
                    .w(px(26.))
                    .px(px(0.))
                    .justify_center(),
            )
            .with_tip_action("psp.maximize_session_list", &crate::MaximizeSessionList)
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = w_max.update(cx, |c, cx| {
                    // max↔min 两态直切，不落平分态：max → min，min/常态 → max
                    let was_max = c.layout.files_min;
                    c.layout.files_min = !was_max;
                    c.layout.sess_min = was_max;
                    // 状态立即落盘（不必等关窗，防异常退出丢失）
                    c.persist_ui();
                    cx.notify();
                });
            })
            .child(icon(
                "maximize",
                crate::ui::tokens::icon::MD,
                t.text_dim,
                t.text,
            )),
        )
        .into_any_element()
}

/// 行徽标预算：PF 钩子 session_list_render（每行每插件一次，宿主 1s 缓存）。
fn row_badges(
    chat: &mut Chat,
    p: usize,
    s: usize,
    cx: &mut gpui::Context<Chat>,
) -> Vec<(gpui::SharedString, String)> {
    let path = chat
        .psp
        .projects
        .get(p)
        .and_then(|g| g.sessions.get(s))
        .map(|i| i.path.clone());
    match path {
        Some(path) => chat.plugin_badge(&path, cx),
        None => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// 会话列表切换下拉（2026-12-13 用户令：右三列表切换钮改下拉菜单，三选一）
// ---------------------------------------------------------------------------

impl Chat {
    /// 列表切换钮左键：开/收下拉。打开时键盘高亮默认落当前模式
    ///（tree_proj_menu 同款；Enter 空转、↓ 即下一项）。
    pub(crate) fn toggle_psp_list_menu(&mut self, cx: &mut gpui::Context<Self>) {
        if self.dlg.psp_list_menu.take().is_some() {
            cx.notify();
            return;
        }
        let sel = match self.psp.list_mode {
            ListMode::Grouped => 0,
            ListMode::Flat => 1,
            ListMode::Marked => 2,
        };
        self.dlg.psp_list_menu = Some(crate::function_panel::PspListMenu { sel });
        cx.notify();
    }

    /// ↑/↓ 移动键盘高亮（钳位不回绕，tree_proj_menu_move 同款）。
    pub(crate) fn psp_list_menu_move(&mut self, delta: i32, cx: &mut gpui::Context<Self>) {
        let Some(m) = self.dlg.psp_list_menu.as_mut() else {
            return;
        };
        m.sel = ((m.sel as i32) + delta).clamp(0, 2) as usize;
        cx.notify();
    }

    /// Enter：应用当前高亮行。
    pub(crate) fn psp_list_menu_apply(&mut self, cx: &mut gpui::Context<Self>) {
        let sel = match self.dlg.psp_list_menu.as_ref() {
            Some(m) => m.sel,
            None => return,
        };
        self.psp_list_menu_pick(sel, cx);
    }

    /// 点击行 / Enter 共用：切列表模式并收下拉。切换立即落盘（原两态直
    /// 切钮语义，persist_ui 同款）。
    pub(crate) fn psp_list_menu_pick(&mut self, ix: usize, cx: &mut gpui::Context<Self>) {
        self.dlg.psp_list_menu = None;
        self.psp.list_mode = match ix {
            0 => ListMode::Grouped,
            1 => ListMode::Flat,
            _ => ListMode::Marked,
        };
        self.persist_ui();
        cx.notify();
    }
}
