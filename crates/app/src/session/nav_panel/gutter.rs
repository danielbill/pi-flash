//! 导航面板槽（nav_gutter）：图标列与悬浮卡装配。

use super::*;

/// 会话导航面板 (033)：窗缘 12px 竖条（实体段 4px 居中、两侧各 4px
/// 透明，2026-12 定稿：13/5→12/4），屏高 75%，按「屏高 − composer
/// 高度×50%」居中；生成算法（v63-5，2026-10-10 上限 20→10）：轮次均分
/// 切割整条——1 轮整条弱主题色、N 轮切 N 段（flex_1 等分 + 2px 缝），10
/// 轮后段高不再缩小，>10 走百分比桶映射（轮 k → 段 k×10/N，点击回桶首
/// 轮）。当前定位段 accent
/// 实色——选中跟随真实滚动位置（贴底 = 末段），卡片悬浮框不回写。
/// **两个块**（2026-12 用户定稿）：选中块 active_tick（真实位置/导航点击
/// 固化）+ 悬停预览块 nav_preview_tick（悬停第 i 格面板预览该段首轮，
/// 中档色；不点不固化，面板关闭即作废，选中块原封不动）。
/// 悬停向左弹出 500px 轮次摘要卡片列表（用户前 50 字 + agent 首条回复
/// 前 50 字，编号两位起步、破百自动加宽列）+ 36px 总结栏，点击卡片/段定位会话；内容溢出
/// 时右缘显示滚动条。摘要数据走 runtime 缓存（v63-3）：notify_list 置
/// 脏惰性重建，渲染帧零重算。
pub(crate) fn nav_gutter(
    chat: &mut Chat,
    rt_entity: gpui::Entity<crate::session::runtime::SessionRuntime>,
    weak: gpui::WeakEntity<Chat>,
    t: &'static crate::appearance::theme::Theme,
    cx: &mut gpui::Context<Chat>,
) -> gpui::AnyElement {
    // 摘要读 runtime 缓存（v63-3：notify_list 置脏、惰性重建，渲染帧
    // 零重算——摘要「一轮一次」，不随渲染帧反复拼前缀）
    let (summary, scroll_top_ix, nav_pinned, open_loading) = rt_entity.update(cx, |rt, _| {
        (
            rt.nav_summary(),
            rt.pager.scroll_top_ix(),
            rt.pager.nav_pinned(),
            rt.open_loading(),
        )
    });
    // 刻度选中 = 真实定位轮次（033）：视口顶之上最近的轮。贴底（含未
    // 滚动的短会话）时逻辑位是 None，scroll_top_ix 回退成总条目数 →
    // 自然选中末轮（对话常态在末轮）。**不能**用 pager.is_at_bottom：
    // 那是滚轮回调维护的 Cell，程序化定位不经过它——导航点击后它仍是
    // true，刻度会错停在末轮（v63-1 踩坑）。
    // 导航点击优先：nav_pinned = 被点轮次（贴底钳制会改写视口顶，位置
    // 推导会错选上一段；物理滚轮清除交还推导，v63-7）
    let active_turn: Option<usize> = nav_pinned.or_else(|| {
        summary
            .turns
            .iter()
            .rposition(|s| s.user_ix <= scroll_top_ix + 1)
    });
    // 033 段上限 10（v63-5 生成算法；2026-10-10 由 20 收紧——20 段太碎）：
    // 轮次均分切割整条竖条——N 轮切
    // N 段（flex_1 等分 + 2px 缝），10 轮后段高不再缩小，>10 走既有的
    // 百分比桶映射（轮 k 命中段 k×10/N，点击段回桶首轮 i×N/10）。定位/
    // 选中算法与刻度时代完全一致：active 跟随真实滚动位置；飞出卡片仍
    // 逐轮全列（滚动查看）
    // 打开窗口期（加载页在屏）不按尾窗预渲染画刻度：尾窗只带末 256KB，
    // 大会话常只含末 1 轮 → 整条弱色「单独一条」，磁盘全量直出落地前这一
    // 眼就是穿帮（2026-12-21 用户报障）。宁可空着，散页时刻度已是全量。
    // 刻度轨 / 预览面板的守卫一律按 ticks（n_turns > 0）而非 summary.turns：
    // 曾按 turns 非空进轨、按 n_turns=0 算段，`tick_count - 1` 无符号下溢
    // panic 穿 GPUI 窗口回调直接 abort（0xC0000409，点会话即崩）——现在
    // 0 轮根本构造不出 TickMap，算术层编译期不可达。
    let n_turns = if open_loading { 0 } else { summary.turns.len() };
    let ticks = TickMap::new(n_turns);

    let mut gutter = div()
        .id("nav-gutter")
        .relative()
        // 12 = 段命中区宽（两侧各 4px 透明 + 实体 4 居中）。原设计仅在
        // 窗口缘侧留 4px（2026-11-08 透明余量 8→4，实体 6→5 弃边框改
        // accent 填充）；2026-11-28 定稿两侧都有——条宽 9→13；2026-12
        // 用户令条宽 13→12、实体 5→4。宽度常量 = nav_panel::NAV_GUTTER_W（会话区
        // 对称补偿占位同源，勿回裸字面量）
        .w(px(nav_panel::NAV_GUTTER_W))
        .h_full()
        .flex_shrink_0();
    // 悬停展开的轮次摘要列表（033：topbar 之下 100% 高、400px 宽、向左
    // 弹出、内容溢出显示滚动条）。滚动条挂在滚动容器平级的 absolute
    // 兄弟上（滚动容器内的绝对定位子元素会随内容滚走）。整包结构：
    // wrap（flex 列）= 总结栏 30px 固定 + 卡片滚动区 flex_1
    if chat.layout.nav_open && ticks.is_some() {
        // absolute 定位本身即绝对定位子孙（滚动条）的包含块，无需再挂
        // relative——且 position 是单字段，relative 会覆盖 absolute
        let mut flyout_wrap = div()
            .id("nav-flyout-wrap")
            .absolute()
            // 9 = 条宽 13 − 对侧透明 4，弹出侧恒贴段实体缘（2026-11-28
            // 两侧等距定稿后左右同数）：默认贴实体左缘向左弹出；面板居右
            // 镜像贴实体右缘向右弹出
            .when(chat.layout.panel_right, |d| d.left(px(9.)))
            .when(!chat.layout.panel_right, |d| d.right(px(9.)))
            .top_0()
            // 下缘与 input panel 底线对齐：composer 悬浮容器的 bottom =
            // footer_bar::BAR_H（034 起永久上移，input/area.rs composer_wrap
            // 同一常量）——旧硬编码 20 与状态带高度脱钩（状态带 28 后 flyout
            // 比输入面板多探出 8px）。500 = 用户定稿（2026-11-08）：面板
            // 加宽至 500（2026-11-07 曾补偿 +50 到 450）
            .bottom(px(crate::session::footer_bar::BAR_H))
            .w(px(500.))
            .flex()
            .flex_col()
            // 全面板字体族跟随「面板」槽位设置（2026-11-08）：总结栏 + 摘要
            // 卡全部继承；卡内轮次编号仍显式 mono（右对齐等宽设计）
            .font_family(crate::appearance::panel_font().family)
            // 1px accent 描边 + 5px 圆角（2026-11-08 用户定夺）：挂在 wrap
            // 上，总结栏/滚动区子元素的方角由 overflow_hidden 裁进圆角
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(t.accent))
            .overflow_hidden()
            // 悬停保持打开：挂 wrap（含总结栏）而不是滚动区——鼠标挪到
            // 总结栏不算离开面板，否则 250ms 宽限一到面板就收了
            .occlude()
            .shadow_lg()
            .on_hover(cx.listener(|this, h: &bool, _w, cx| {
                if *h {
                    this.layout.nav_open = true;
                    this.layout.nav_hide_at = None;
                    this.layout.nav_flyout_hovered = true;
                } else {
                    this.layout.nav_flyout_hovered = false;
                    this.layout.nav_hover_turn = None;
                    this.layout.nav_hide_at = Some(std::time::Instant::now());
                }
                cx.notify();
            }));
        // 总结栏（v63-4）：「icon 数字」四组统计，装配在 nav_summary_header
        // 编号列宽按本轮总数位数自适应（破百三位自动加宽），卡与总结栏同源
        let num_w = super::num_col_w(summary.turns.len());
        let header = nav_summary_header(&summary, num_w, t);
        // 卡片列表虚拟化（v63-6）：ListState 只建可视卡片（~20）而非全
        // 量（千轮会话原先是 1.2 万+ div/帧）。轮次数仅在用户新增一轮时
        // 变化（面板开着时几乎不可能），reset 重算计数
        if chat.layout.nav_flyout_list.item_count() != summary.turns.len() {
            chat.layout.nav_flyout_list.reset(summary.turns.len());
        }
        let weak_cards = weak.clone();
        let summary_cards = summary.clone();
        let rt_cards = rt_entity.clone();
        let flyout = div()
            .id("nav-flyout")
            .w_full()
            .flex_1()
            .min_h_0()
            // list 子元素靠 flex_1 撑高——父容器必须是 flex 列：block 容
            // 器里 flex_grow 无效，list 高度 auto 塌成 0，一张卡都不渲染
            //（v63-6 踩坑；session_list 的父容器同样是 flex().flex_col()）
            .flex()
            .flex_col()
            // 背景同功能面板（左 dock t.nav）——旧值 t.bg 比面板浅一档；
            // 左描边已上收至 wrap 的整圈 accent 边框，此处不再重复
            .bg(rgb(t.nav))
            // 水平 padding 必须挂外层容器：gpui List 的 prepaint 只应用
            // 条目的 padding.top/bottom，左右 padding 对条目完全无效
            //（session_list 同款结论）。两侧等宽 10 = 高亮框（选中/悬浮
            // 卡）与面板缘空隙对称（2026-11-27 用户定夺）；旧 pl 6 / pr 14
            // 是给右缘滚动条留位的非对称值，面板镜像到左侧后穿帮
            .px(px(10.))
            .child(
                gpui::list(
                    chat.layout.nav_flyout_list.clone(),
                    move |ix, _window, cx| {
                        let Some(s) = summary_cards.turns.get(ix) else {
                            return div().into_any_element();
                        };
                        // 选中框 = 悬浮光标（enter 置位），状态在 Chat 上，
                        // 经 weak 升级读取（list 闭包只有 &mut App）
                        let on = weak_cards
                            .upgrade()
                            .is_some_and(|c| c.read(cx).layout.nav_hover_turn == Some(ix));
                        nav_card(ix, s, on, num_w, &weak_cards, &rt_cards, t)
                    },
                )
                // 上下 padding 挂 list 本体（prepaint 会应用）
                .pt(px(8.))
                .pb(px(8.))
                .flex_1()
                .min_h_0(),
            );
        flyout_wrap = flyout_wrap.child(header).child(flyout);
        // 滚动条仅在实际溢出时渲染；ListStateHandle 把 ListState 适配成
        // gpui-component Scrollbar 的句柄（拖拽走 list.rs 的 scrollbar 协
        // 作接口），锚在滚动区（总结栏之下）
        if chat
            .layout
            .nav_flyout_list
            .max_offset_for_scrollbar()
            .height
            > px(0.)
        {
            let handle =
                crate::ui::list_handle::ListStateHandle(chat.layout.nav_flyout_list.clone());
            let sb_state = gpui_component::scroll::ScrollbarState::default();
            flyout_wrap = flyout_wrap.child(
                div()
                    .absolute()
                    // 44 = 总结栏 36 + list pt 8（v63-4 口径同款）；组件竖向
                    // 滚动条按容器**右缘**锚定绘制（WIDTH 12 = 右
                    // inset 2 + thumb 8 + 余 2），容器只当锚点用：居左面板
                    // left 3 → thumb 落 [1,9]；居右面板镜像后改 right 0 →
                    // thumb 落 [490,498]——都收进 10px 空隙，不压卡片高亮框
                    //（right 3 + 空隙缩到 10 会叠上卡片缘 3px）
                    .top(px(44.))
                    .bottom(px(8.))
                    .when(chat.layout.panel_right, |d| d.left(px(3.)))
                    .when(!chat.layout.panel_right, |d| d.right(px(0.)))
                    .w(px(8.))
                    .child(gpui_component::scroll::Scrollbar::vertical(
                        &sb_state, &handle,
                    )),
            );
        }
        gutter = gutter.child(flyout_wrap);
    }

    // 导航刻度条（033）：屏高 75%；居中规则 = 屏高 − inputpanel 高度×50%
    // 后居中——rail 挂 mb(0.5×composer高)，flex 连 margin 盒一起居中，
    // 视觉中心正好上移 composer/4。生成算法（v63-5）：轮次均分切割整条
    // ——flex_1 等分 + 2px 缝，1 轮 = 整条弱主题色、2 轮 = 上下两段……
    // 10 轮后段高不再缩小（>10 百分比桶映射）。段色 = 弱 accent 填充常驻，
    // 选中/hover = accent 实色填充（2026-11-08 弃边框方案），命中区 12px =
    // 实体 4px 居中 + 两侧各 4px 透明可点（2026-10-10：命中不满宽会点穿
    // 下方内容误收面板；2026-11-08 实体 10→6→5、透明余量定稿 4；
    // 2026-11-28 两侧等距 9→13）
    if let Some(ticks) = ticks {
        let composer_h = chat.composer.composer_h.get();
        let active_tick = active_turn.map(|t| ticks.tick_of_turn(t));
        let mut rail = div()
            .id("nav-rail")
            .h_full()
            .w(px(12.))
            .flex()
            .flex_col()
            // 段体水平位置由命中区内 mx(4) 决定（两侧透明对称），rail 不
            // 再按面板侧镜像对齐——items_* 只作用于 w_full 命中区本就无感
            //（2026-11-26 镜像放置穿帮根因：block 流段体恒贴命中区左缘）
            .gap(px(2.));
        for i in 0..ticks.tick_count {
            let on = active_tick == Some(i);
            // 悬停预览块（033）：鼠标最近悬停的段，面板正预览它的首轮区；
            // 与选中块 on 并存——悬停第 2 格时选中仍在末格，两块同时在
            let previewing = chat.layout.nav_preview_tick == Some(i);
            let target_ix = summary.turns[ticks.turn_of_tick(i)].user_ix;
            let rt_scroll = rt_entity.clone();
            rail = rail.child(
                div()
                    .id(SharedString::from(format!("nav-node-{i}")))
                    // 命中区吃满 rail 12px，两侧 4px 透明同权
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .group("navtick")
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, h: &bool, _w, cx| {
                        // 悬停预览块（2026-12 用户报障：锚在会话底部时末格
                        // 选中，悬停第 2 格面板仍停末段）：enter 即把摘要
                        // 列表顶到该段首轮。只 enter 置位、leave 不清——
                        // 鼠标从格子移进面板点卡的途中会先 leave，清了
                        // 预览块会跳回选中块；也不重置同段重复 enter
                        //（从面板回滑到同一格，保留用户在面板内的手滚位）
                        if *h && this.layout.nav_preview_tick != Some(i) {
                            this.layout.nav_preview_tick = Some(i);
                            this.layout.nav_flyout_list.scroll_to(gpui::ListOffset {
                                item_ix: ticks.turn_of_tick(i),
                                offset_in_item: px(0.),
                            });
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            // 面板联动（v63-6）：面板滚到该段的区域起始卡
                            //（卡序号 = 轮序号）。scroll_to 顶对齐——点段
                            // 语义是「看这一段」，reveal 语义在目标已可见时
                            // 不动，且列表未布局时不保证到位
                            this.layout.nav_flyout_list.scroll_to(gpui::ListOffset {
                                item_ix: ticks.turn_of_tick(i),
                                offset_in_item: px(0.),
                            });
                            // 点段 = 固化：nav_goto 钉住该轮 → active_tick
                            // 变成这一格，预览块与选中块合一
                            rt_scroll
                                .read(cx)
                                .pager
                                .nav_goto(ticks.turn_of_tick(i), target_ix);
                            window.refresh();
                        }),
                    )
                    // 可见段体 5px 居中（mx 4 = 两侧透明间距，block 流下
                    // 恒定不随面板侧翻转）；透明区同属命中区
                    .child(
                        div()
                            .w(px(4.))
                            .mx(px(4.))
                            .h_full()
                            .rounded(px(2.))
                            // 弱 accent 填充常驻，选中/hover = accent 实色
                            //（2026-11-08 弃边框：填充色区分选中，无尺寸跳动）
                            .bg(gpui::rgba((t.accent as u32) << 8 | 0x3d))
                            // 预览块中档：鼠标已移进面板后该段仍可辨「面板
                            // 正在看这一段」，与实色选中块、弱色常驻段三档
                            // 可分（选中块优先，同段合一）
                            .when(previewing && !on, |d| {
                                d.bg(gpui::rgba((t.accent as u32) << 8 | 0x80))
                            })
                            .when(on, |d| d.bg(rgb(t.accent)))
                            // 段 hover：整段增亮到实色（navtick 组联动——
                            // 4px 透明区悬停同样增亮）
                            .group_hover("navtick", |s| s.bg(rgb(t.accent))),
                    ),
            );
        }
        gutter = gutter.child(
            // 居中外层（与原 rail 定位一致）：h_full + justify_center 把
            // rail 垂直居中，连 margin 盒一起算（视觉中心上移 composer/4）
            div()
                .flex()
                .h_full()
                .w_full()
                .flex_col()
                .justify_center()
                .child(
                    // hover 响应区 = rail 垂直带 × gutter 全宽（033「悬浮
                    // 竖条弹出」）：高度 0.75 屏 + composer 偏移与 rail 同
                    // 款，宽度 w_full 含两侧各 4px 呼吸位——只挂 rail 实体
                    // 的话透明区是死区；挂 gutter 全高又会误触上下空白区
                    div()
                        .id("nav-rail-hit")
                        .h(relative(0.75))
                        .mb(px(composer_h * 0.5))
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_start()
                        .on_hover(cx.listener(move |this, h: &bool, _w, cx| {
                            if *h {
                                // 面板联动（033 设计语义：第 N 格 = 第 N 段）：
                                // 进入刻度条即把摘要列表顶到当前选中段的
                                // 区域起始卡，与点段同一轮次——面板关闭后
                                // 再从另一格进入不再停在上次离开位置
                                //（2026-12 用户报障：上百轮会话从末格
                                // 进面板看到的却是第 1 条）。用 scroll_to
                                // 顶对齐而非 scroll_to_reveal_item：后者
                                // 是「已可见就不动」的 reveal 语义，面板
                                // 刚开时列表尚未布局，对不可见项不保证到位
                                if !this.layout.nav_open {
                                    // 悬停预览块优先（gpui hover 监听按绘制
                                    // 序派发，若内层段 enter 先到已置预览，
                                    // 外层打开边沿不能再用选中块盖掉它），
                                    // 无预览才看选中段
                                    let tick = this
                                        .layout
                                        .nav_preview_tick
                                        .or_else(|| active_turn.map(|t| ticks.tick_of_turn(t)));
                                    if let Some(tk) = tick {
                                        this.layout.nav_flyout_list.scroll_to(gpui::ListOffset {
                                            item_ix: ticks.turn_of_tick(tk),
                                            offset_in_item: px(0.),
                                        });
                                    }
                                }
                                this.layout.nav_open = true;
                                this.layout.nav_hide_at = None;
                            } else if !this.layout.nav_flyout_hovered {
                                this.layout.nav_hide_at = Some(std::time::Instant::now());
                            }
                            cx.notify();
                        }))
                        .child(rail),
                ),
        );
    }
    gutter.into_any_element()
}

/// 刻度段数上限：N 轮 → k = min(N, TICK_MAX) 段，超出按百分比桶。
const TICK_MAX: usize = 10;

/// 轮 ↔ 段双向映射。**只在 N > 0 时存在**（`new` 返回 Option）：两个方向的
/// 算术都以 k ≥ 1 为前提（除数 N、`tick_count - 1`），N = 0 时根本构造不出来，
/// 守卫与算术由类型系统绑定——2026-12-21 曾因守卫看 `summary.turns` 非空、
/// 段数却按 0 算，`0usize - 1` 下溢 panic 穿过 GPUI 窗口回调 abort
/// （0xC0000409，点会话即崩）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TickMap {
    n_turns: usize,
    tick_count: usize,
}

impl TickMap {
    fn new(n_turns: usize) -> Option<Self> {
        (n_turns > 0).then(|| Self {
            n_turns,
            tick_count: n_turns.min(TICK_MAX),
        })
    }

    /// 段 i 的起始轮：floor(i·N/k)
    fn turn_of_tick(&self, i: usize) -> usize {
        i * self.n_turns / self.tick_count
    }

    /// 轮 t 所在段：桶包含式 floor(((t+1)·k − 1)/N)，与正向边界自洽
    /// （i = max{i : floor(i·N/k) ≤ t}）。两个错例都踩过：朴素 floor(t·k/N)
    /// 对桶起始轮（i·N mod k ≠ 0）floor 回上一桶——点段 i 高亮 i−1；不带 −1
    /// 的 floor((t+1)·k/N) 整体偏下一桶（恒等映射下 = t+1，点哪段亮下一段）
    /// ——v63-7 两版都踩过，此为终版。
    fn tick_of_turn(&self, t: usize) -> usize {
        (((t + 1) * self.tick_count - 1) / self.n_turns).min(self.tick_count - 1)
    }
}

#[cfg(test)]
mod tick_map_tests {
    use super::{TICK_MAX, TickMap};

    /// 0 轮不得构造映射（除数 / 下溢前提都不成立）——2026-12-21 崩溃回归。
    #[test]
    fn zero_turns_has_no_map() {
        assert!(TickMap::new(0).is_none());
    }

    /// 不超上限时是恒等映射：第 t 轮 ↔ 第 t 段。
    #[test]
    fn identity_when_within_max() {
        let m = TickMap::new(5).unwrap();
        assert_eq!(m.tick_count, 5);
        for t in 0..5 {
            assert_eq!(m.tick_of_turn(t), t);
            assert_eq!(m.turn_of_tick(t), t);
        }
    }

    /// 任意轮数：段号单调不越界，且正逆映射互为边界（段 k 起始轮 ≤ t，
    /// 段 k+1 起始轮 > t）——点哪段亮哪段、面板顶到该段首轮。
    #[test]
    fn buckets_are_monotone_and_boundaries_invert() {
        for n in [1usize, 2, 9, 10, 11, 54, 147, 1000] {
            let m = TickMap::new(n).unwrap();
            assert_eq!(m.tick_count, n.min(TICK_MAX), "n={n}");
            assert_eq!(m.turn_of_tick(0), 0, "首段从第 0 轮起 n={n}");
            let mut last = 0;
            for t in 0..n {
                let k = m.tick_of_turn(t);
                assert!(k < m.tick_count, "段号越界 n={n} t={t} k={k}");
                assert!(k >= last, "段号须单调 n={n} t={t}");
                assert!(
                    m.turn_of_tick(k) <= t,
                    "段 {k} 起始轮应在 t 之前 n={n} t={t}"
                );
                if k + 1 < m.tick_count {
                    assert!(
                        m.turn_of_tick(k + 1) > t,
                        "段 {} 起始轮应在 t 之后 n={n} t={t}",
                        k + 1
                    );
                }
                last = k;
            }
            assert_eq!(m.tick_of_turn(n - 1), m.tick_count - 1, "末轮落末段 n={n}");
        }
    }
}
