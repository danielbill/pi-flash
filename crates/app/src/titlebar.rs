//! topbar 三段 (016)：左段在 panel-col 内（收放钮；手机遥控钮已隐藏——
//! 2026-10-10 定，060 管线保留），右段在 content-col 内（中段标签栏 +
//! 窗口控制钮）。功能面板居右时窗口控制钮迁入左段（保持窗口右上角），
//! 收起态控制钮回右段右端（body.rs 两栏换序见 body_shell）。中段标签栏 =
//! 置顶会话 tab（第一位，无 ×；行尾 ⋯ 菜单 2026-10-11 撤销，三入口改
//! session tab 下方功能栏 session::session_fn_bar）+ 自由标签区（终端/文件，
//! 023 规则），
//! 激活 tab Obsidian 卡片融底、条上不画横线。设置钮下放 018 状态栏、+ 已删
//! （016 定案）。整条是客户区自绘标题栏——空段挂 `WindowControlArea::Drag`
//! 命中盒，三个窗口钮注册 Min/Max/Close 命中盒（zed platform_title_bar
//! parity）。收起态面板全隐，收放钮跳到右段起点（竖线镜像位）。

use gpui::WindowControlArea;
use gpui::{MouseButton, SharedString, Window, div, prelude::*, px, rgb};
use std::path::PathBuf;

use crate::Chat;
use crate::TabKey;
use crate::appearance::theme::theme as T;
use crate::i18n::tr;
use crate::ui::WithTip;
use crate::ui::icon;
use crate::ui::tokens::{align, space};

/// tab 拖拽载荷（zed `DraggedTab` 单 pane 版）：`ix` 供悬停插入侧判定
/// （zed drag_over 的 `ix < dragged_tab.ix` 同式）；`key` 供 drop 落位
/// （稳定键，防中途列表漂移错位，zed 用 item id 同语义）；其余 = 幽灵
/// 渲染所需的 tab 快照（zed 的 DraggedTab 持 item 句柄，幽灵现场重渲染
/// 同一个 Tab）。TypeId 与树拖拽 TreeDrag 互不串扰。会话 tab 不接
/// on_drag（固定段禁拖，016 定案）。
#[derive(Clone)]
pub(crate) struct TabDrag {
    pub(crate) ix: usize,
    pub(crate) key: TabKey,
    pub(crate) label: SharedString,
    /// 终端/更新日志 tab 的命名图标（`ui::icon` 口径）
    pub(crate) icon: Option<&'static str>,
    /// 文件 tab 的路径：幽灵按**文件类型图标主题**取图（同 `TreeDragGhost`
    /// 的 dir/file 两态口径），tab 本体则按 023 不画 icon
    pub(crate) path: Option<PathBuf>,
    pub(crate) active: bool,
    pub(crate) strike: bool,
}

/// tab 拖拽幽灵：zed `DraggedTab::render` 同款——把被拖的 tab 本体
/// （`Tab::new("").toggle_state(is_active).children(icon).child(label)`）
/// 原样画在光标处，不另造小签。 icon 取值同文件树拖拽幽灵（`TreeDragGhost`）：
/// 文件 = `file_icons` 类型图标，终端/更新日志 = tab 自身的命名图标。
pub(crate) struct TabDragGhost {
    pub(crate) drag: TabDrag,
}

impl gpui::Render for TabDragGhost {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let t = T();
        let active = self.drag.active;
        tab_body(
            drag_icon(&self.drag, 12., t.text_muted),
            self.drag.label.clone(),
            active,
            0.,
            t,
            None,
            None,
            self.drag.strike,
        )
        // 幽灵浮在内容之上：非激活 tab 在条上是平铺文字（底 = 条色），
        // 悬浮态补条底色，与 zed tab_inactive_background 同理
        .when(!active, |d| d.bg(rgb(t.chrome)))
        .shadow_md()
    }
}

/// topbar 标签图标档位：默认 ICON_XS(12)；`plug` 参照 ICON_SM(14)（光学尺寸
/// 补偿：该图形墨迹只占 ~13/24 宽，12 档下和方形图标并排显小）。
/// 菜单项同名图标走同一档（`market::menu`），两处必须一致。
fn tab_icon_size(name: &str) -> f32 {
    match name {
        "plug" => 14.,
        _ => 12.,
    }
}

/// 拖拽幽灵的图标元素：文件 tab → 文件类型图标（`ui::icon_path` 口径）；
/// 终端/更新日志 → tab 自身的命名图标（`ui::icon`）。
fn drag_icon(drag: &TabDrag, size: f32, color: u32) -> Option<gpui::AnyElement> {
    if let Some(path) = drag.path.as_deref() {
        return Some(crate::ui::icon_path(
            crate::services::file_icons::get_icon(path),
            size,
            color,
        ));
    }
    drag.icon
        .map(|n| crate::ui::icon(n, size, color).into_any_element())
}

/// topbar 高（两段同高 40；窗口控制钮高度跟随；与 statusbar 等高）。
pub(crate) const HEIGHT: f32 = 40.;

/// Caption-button glyph font (Win11; MDL2 covers Win10).
pub const CAPTION_FONT: &str = "Segoe Fluent Icons";

/// 左段（015 功能面板侧）：默认（面板居左）= 收放钮贴左 + 拖拽填充；
/// 面板居右时本段是窗口右缘段，窗口控制钮（min/max/close）迁入此段
/// 保持在窗口右上角，收放钮镜像到窗口控制钮旁（icon 换 panel-right），
/// 空心区仍是拖拽区。插件功能页入口钮**已撤**（2026-10-23 定夺：入口
/// 只留三横菜单，内容区全屏页），旧钮走 git 历史找回。
pub(crate) fn topbar_l(
    chat: &mut Chat,
    window: &Window,
    cx: &mut gpui::Context<Chat>,
) -> impl gpui::IntoElement {
    let t = T();
    let panel_right = chat.layout.panel_right;
    let mut bar = div()
        .id("topbar-l")
        .h(px(HEIGHT))
        .flex_shrink_0()
        .flex()
        .items_center()
        .bg(rgb(t.chrome));
    // 头部两钮（015/040-1），两模式同序同位：收放钮贴段首
    //（`tokens::align::TOGGLE_ML`，图标视觉线 ICON_LINE 与 psp 列表图标
    // 对齐，2026-10-13 定稿）+ 三横紧贴（ml SP2）。面板居右时“段首”即
    // 内容侧内缘——2026-11-26 用户定夺「顶到左前方」，不缩在窗口钮旁；
    // icon 按面板边取 panel-left/right。
    bar = bar.child(div().ml(px(align::TOGGLE_ML)).child(panes_toggle_btn(
        "panes-toggle",
        if panel_right {
            "panel-right"
        } else {
            "panel-left"
        },
        tr("titlebar.toggle_sidebar"),
        cx,
    )));
    // 040-1 「菜单」三横钮（紧贴收放钮右侧）：目前只有「Pi扩展市场」
    // 一项，浮层渲染挂 render.rs 根（dlg.market_menu = 按钮锚点）。
    // **本版隐藏**：市场页还没收拾干净，入口走 dev-flags
    // `pi_ext_market` 开关（默认关 = 发版不可见），开才渲染这个钮。
    if crate::services::workspace::market_menu_enabled() {
        // 2026-11-26 用户定夺：与收放钮的盒间距从 SP2(4) 放大到 SP4(8)，
        // 图标视觉间距 15→19px；两模式（面板左/右）共用本头部，一处生效
        bar = bar.child(div().ml(px(space::SP4)).child(market_menu_btn(cx)));
    }
    // 095-1 后台任务总数指示（2026-12 用户令加）：monitor-play + 运行数，
    // 全 PF 口径 = AgentTaskIndex 投影，载体 = shell（决策 #22：子代理另算）。
    // 零 = 不渲染不占位；非交互（tip 可点穿，不拦点击）；面板居右时也落在头部钮区尾部
    let bg_running = chat
        .agent_tasks
        .index
        .total_running_by(crate::tasks::agent::ledger::AgentCarrier::Shell);
    let subagents = chat
        .agent_tasks
        .index
        .total_running_by(crate::tasks::agent::ledger::AgentCarrier::Subagent);
    // 046 自动任务指示（2026-12-04 用户令加第三项）：calendar-clock +
    // 运行数，口径 = 跨源聚合里只取 AutoAgent/AutoScript 两源（
    // `running_auto`，不与后台任务/子代理重复计数）。零 = 不渲染不占位。
    let auto_tasks = chat.registry.running_auto();
    // 钮区（收放/菜单）与指示区（后台任务/子代理/自动任务）的组分隔线（2026-12
    // 用户令：竖线区隔两区；四 icon 同列 padding 统一固定变量 SP4）。
    // 视觉同 title_sep（1×18、border_alpha 0x8c），仅指示可见时渲染，
    // 避免竖线尾悬空；左段间距链 = SP4 全程（见 indicator_sep）。
    if bg_running > 0 || subagents > 0 || auto_tasks > 0 {
        bar = bar.child(indicator_sep());
    }
    // 可压缩指示组（2026-12-04 用户令）：竖线到段尾之间 = 压缩区——
    // 面板居右满员（三指示双位数 + 窗口三钮）需 ~400 而 slp_w 最窄
    // 360，装不下时本组整体收缩（flex_shrink 默认 1，min_w_0 破内容
    // min 让收缩能发生），overflow_hidden 从右往左遮：自动任务排组尾
    // 最先被遮，依次往前。组内各项 flex_shrink_0 保持原形——只裁不挤。
    let mut inds = div()
        .id("topbar-indicators")
        .min_w_0()
        .overflow_hidden()
        .flex()
        .items_center();
    if bg_running > 0 {
        inds = inds.child(
            div()
                .id("topbar-bg-tasks")
                .flex_shrink_0()
                // ml 缺席：与竖线的间距由竖线 mr(SP4) 统一供给，全段不叠距
                .flex()
                .items_center()
                .gap(px(space::SP4))
                .with_tip("psp.bg_tasks")
                // 16 = ICON_MD 档（规范「独立强调图标」用途；2026-12-03 用户令：
                // LG 18 满框字形 vs 三横 20 细线字形，视觉仍大，降 MD）
                .child(icon("monitor-play", 16., t.accent))
                .child(
                    div()
                        // 13px 写死（2026-12-03 用户令）：不随面板字号联动——
                        // 面板档 15→18 时 ui(10) 会从 13 放大到 16；参照 footer
                        // ui(10) 在面板最小档 15 的渲染值（13px）定死
                        .text_size(gpui::px(13.))
                        .text_color(rgb(t.accent))
                        .child(bg_running.to_string()),
                ),
        );
    }
    // 子代理总数指示（044-3，2026-12 用户令加，与后台任务分开两个指示）：
    // bot + 运行数，全 PF 口径 = 同一张台账的 subagent 载体（决策 #22）——
    // 跨会话、跨重启诚实，不再池求和。零 = 不渲染不占位；非交互（tip 可
    // 点穿）；刷新 = index 1s 节拍 + S7 task.* 事件即 notify
    if subagents > 0 {
        inds = inds.child(
            div()
                .id("topbar-subagents")
                .flex_shrink_0()
                // 19 = 收放↔菜单钮的视觉间距（2026-11-26 实测：30px 盒内留白
                // 合计 11px + 盒间 SP4；2026-12-03 用户令：数字↔bot 视觉等距，
                // 裸 icon 无盒留白，故 ml 直接取视觉值，不再 SP4）
                .ml(px(19.))
                .flex()
                .items_center()
                .gap(px(space::SP4))
                .with_tip("psp.subagents")
                .child(icon("bot", 16., t.accent))
                .child(
                    div()
                        .text_size(gpui::px(13.)) // 同左：写死不随面板字号
                        .text_color(rgb(t.accent))
                        .child(subagents.to_string()),
                ),
        );
    }
    // 046 自动任务指示本体：排组尾——压缩区从右往左遮时**第一个被遮**
    //（2026-12-04 用户令「太窄时后面的定时任务可以遮挡掉」）；余造型同
    // 子代理（ml 19 视觉等距、16 icon、13px 数字写死）
    if auto_tasks > 0 {
        inds = inds.child(
            div()
                .id("topbar-auto-tasks")
                .flex_shrink_0()
                .ml(px(19.))
                .flex()
                .items_center()
                .gap(px(space::SP4))
                .with_tip("psp.auto_tasks")
                .child(icon("calendar-clock", 16., t.accent))
                .child(
                    div()
                        .text_size(gpui::px(13.)) // 同左：写死不随面板字号
                        .text_color(rgb(t.accent))
                        .child(auto_tasks.to_string()),
                ),
        );
    }
    bar = bar.child(inds);
    if panel_right {
        // 尾部窗口控制钮（迁入本段 = 窗口右上角定位不变）：flex_1 拖拽
        // 填充隔开头部两钮，分隔线分组窗口钮区。
        bar = bar
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(title_sep())
            .child(caption_button(WindowControlArea::Min, "minus", t))
            .child(caption_button(
                WindowControlArea::Max,
                if window.is_maximized() {
                    "restore"
                } else {
                    "square"
                },
                t,
            ))
            .child(caption_button(WindowControlArea::Close, "\u{E8BB}", t));
        return bar;
    }
    bar
        // drag filler: the empty middle is the drag region (HTCAPTION —
        // platform handles move + double-click-zoom)
        .child(
            div()
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
}

/// 收放钮（icon_btn 包装；两端共用，icon 按面板边取 panel-left/right）。
fn panes_toggle_btn(
    id: &'static str,
    icon_name: &'static str,
    _tip: &'static str,
    cx: &mut gpui::Context<Chat>,
) -> impl gpui::IntoElement {
    icon_btn(
        id,
        icon_name,
        _tip,
        cx.listener(|this, _: &gpui::MouseDownEvent, _w, cx| {
            this.toggle_panes(cx);
        }),
    )
}

/// 1px×18px 竖分隔线（收放钮与相邻段之间的镜像位装饰，收起态/居右
/// 模式共用同一样式）。
fn title_sep() -> impl gpui::IntoElement {
    let t = T();
    div()
        .w(px(1.))
        .h(px(18.))
        .bg(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x8c)))
        .mx(px(4.))
}

/// 指示区组分隔线：视觉同 title_sep（1×18、border_alpha 0x8c）。左右
/// padding = 20px（2026-12-03 用户定夺，非 SP 档）：钮盒自带内边距，
/// SP4(8) 会出现视觉不均；指示间 ml(SP4)、icon↔数字 gap(SP4) 不变。
fn indicator_sep() -> impl gpui::IntoElement {
    let t = T();
    div()
        .w(px(1.))
        .h(px(18.))
        .bg(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x8c)))
        .mx(px(20.))
}

/// 040-1 三横菜单钮（仅 dev-flags `pi_ext_market` 开时渲染；锚点 =
/// 点击坐标，浮层四象限定位自适应面板边）。
fn market_menu_btn(cx: &mut gpui::Context<Chat>) -> impl gpui::IntoElement {
    icon_btn_sized(
        "market-menu",
        "menu",
        tr("titlebar.menu"),
        20.,
        cx.listener(|this, ev: &gpui::MouseDownEvent, _w, cx| {
            this.dlg.market_menu = Some((f32::from(ev.position.x), f32::from(ev.position.y)));
            cx.notify();
        }),
    )
}

/// 右段：中段标签栏 + 窗口控制（面板居左）/ 拖拽填充（面板居右——控制
/// 钮已迁 topbar_l；收起态除外，面板不渲染时控制钮留在本段右端）。
pub(crate) fn topbar_r(
    chat: &mut Chat,
    window: &mut Window,
    cx: &mut gpui::Context<Chat>,
) -> impl gpui::IntoElement {
    let t = T();
    let maximized = window.is_maximized();
    let panel_right = chat.layout.panel_right;

    let mut bar = div()
        .id("topbar-r")
        .h(px(HEIGHT))
        .flex_shrink_0()
        .relative()
        .flex()
        .items_center()
        .bg(rgb(t.chrome));

    // 收起态（面板居左）：收放钮跳到右段起点（4px 等距，竖线镜像位）——
    // 必须在标签栏**之前**（段起点，原 016 版位；标签栏 flex_1 吃掉余
    // 间，后挂的钮会被推到条尾）
    if !panel_right && chat.layout.panes_hidden {
        bar = bar
            .child(div().ml(px(4.)).mr(px(2.)).child(panes_toggle_btn(
                "panes-toggle-r",
                "panel-left",
                tr("titlebar.expand_sidebar"),
                cx,
            )))
            .child(title_sep());
    }

    // 016 中段标签栏：置顶会话 tab + 自由标签区（终端/文件），激活 tab
    // 卡片融底（Obsidian 式，条上不画横线）。flex_1 吃满余间——**后面不
    // 能再挂任何 flex_1 兄弟**（两个 flex_1 平分一行 = 标签栏只剩一半
    // 宽，2026-11-26 用户报障；居右展开态的后挂填充已拆除，拖拽区由
    // 面板段 topbar_l 的填充承担）
    bar = bar.child(tab_strip(chat, cx));

    if panel_right {
        if chat.layout.panes_hidden {
            // 居右 + 收起：面板段不渲染，收放钮与窗口控制钮都留在本段
            // 右端（左模式收起态 [收放|分隔|标签|拖拽][控制] 的镜像）
            bar = bar
                .child(
                    div()
                        .w(px(20.))
                        .flex_shrink_0()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
                .child(title_sep())
                .child(panes_toggle_btn(
                    "panes-toggle-r",
                    "panel-right",
                    tr("titlebar.expand_sidebar"),
                    cx,
                ))
                .child(caption_button(WindowControlArea::Min, "minus", t))
                .child(caption_button(
                    WindowControlArea::Max,
                    if maximized { "restore" } else { "square" },
                    t,
                ))
                .child(caption_button(WindowControlArea::Close, "\u{E8BB}", t));
        }
        // 居右 + 展开：标签栏吃满本段，无后挂控件；窗口拖拽区在面板段
        // topbar_l 的填充（原 flex_1 拖拽填充与标签栏平分一行，已拆）
        return bar;
    }

    // 标签区右缘到最小化钮左缘固定 20px（016 2026-10-14 定案），仍是
    // 窗口拖拽命中区
    bar = bar.child(
        div()
            .w(px(20.))
            .flex_shrink_0()
            .h_full()
            .window_control_area(WindowControlArea::Drag),
    );

    // 016 右段：仅窗口控制钮（设置下放 018 状态栏、+ 删除）
    // v55: min/max switch to SVG icons via HoverIcon; close keeps red-bg exemption
    for (area, icon_name) in [
        (WindowControlArea::Min, "minus"),
        (
            WindowControlArea::Max,
            if maximized { "restore" } else { "square" },
        ),
    ] {
        bar = bar.child(caption_button(area, icon_name, &t));
    }
    bar.child(caption_button(WindowControlArea::Close, "\u{E8BB}", &t))
}

/// 30×30 图标钮（topbar 通用；hover chrome-hover）。钮盒/图标走 align 令牌。
fn icon_btn(
    id: &'static str,
    icon_name: &'static str,
    _tip: &'static str,
    handler: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl gpui::IntoElement {
    icon_btn_sized(id, icon_name, _tip, align::TOGGLE_ICON, handler)
}

/// 同 [`icon_btn`]，图标尺寸可指定（040-1：菜单三横是细线图形，18 档视觉
/// 质量比收放钮的 18×18 实心盒小一圈——用户定夺升 20 光学对齐）。
#[allow(clippy::too_many_arguments)]
fn icon_btn_sized(
    id: &'static str,
    icon_name: &'static str,
    _tip: &'static str,
    icon_size: f32,
    handler: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl gpui::IntoElement {
    let t = T();
    div()
        .id(id)
        .size(px(align::TOGGLE_BTN))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .text_color(rgb(t.text_muted))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(t.bg_hover)).text_color(rgb(t.text)))
        .on_mouse_down(MouseButton::Left, handler)
        .child(crate::ui::icon_hover(icon_name, icon_size, t.text_muted))
}

fn caption_button(
    area: WindowControlArea,
    icon_name: &'static str,
    t: &crate::appearance::theme::Theme,
) -> impl gpui::IntoElement {
    // 关闭钮豁免：红底白字（v54 语义，glyph 渲染）；min/max 走 HoverIcon
    // 统一动效（无底色，图标自身上抬+放大，v55 全局规格）
    if area == WindowControlArea::Close {
        return div()
            .id(SharedString::from(format!("wb-{}", area as u8)))
            .w(px(42.))
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .font_family(CAPTION_FONT)
            // §2：随界面字号缩放（原 text_sm 裸字号；默认档下与旧 14px 等值）
            // 2026-12-04 用户令：三个窗口控制钮图标统一 LG(18) 档——与 min/max
            // 的 SVG 图标同尺寸，不再随界面字号缩放（图标档是固定 px）
            .text_size(gpui::px(crate::ui::tokens::icon::LG))
            .text_color(rgb(t.text_muted))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(t.danger_hover)).text_color(rgb(0xffffff)))
            .window_control_area(area)
            .child(SharedString::from("\u{E8BB}"))
            .into_any_element();
    }
    div()
        .id(SharedString::from(format!("wb-{}", area as u8)))
        .w(px(42.))
        .h(px(HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.text_color(rgb(t.text)))
        .window_control_area(area)
        // 2026-12-04 用户令：min/max 图标 13. → icon::LG(18)，与关闭钮同档
        .child(crate::ui::icon_hover(
            icon_name,
            crate::ui::tokens::icon::LG,
            t.text_muted,
        ))
        .into_any_element()
}

mod tab_item;
mod tabs;

pub(crate) use self::tab_item::tab_body;
use self::tabs::tab_strip;
