//! sessionView (v54): 聊天列（消息列表 + 悬浮 composer；空会话走 012 新会话页
//! = `new_session`）+ 会话导航面板（033：右缘 10px 刻度条，75% 高，悬停左弹
//! 400px 轮次摘要卡片列表）。顶部会话功能栏（2026-10-11，原 topbar ⋯ 菜单
//! 改条；仅会话态，新会话页隐藏）；无内嵌状态行（v54 按设计删除）。

pub(crate) mod actions_bar;
pub(crate) mod attachments;
pub(crate) mod chat_list;
pub(crate) mod diff;
pub(crate) mod footer_bar;
pub(crate) mod fork;
pub(crate) mod input;
pub(crate) mod mcp_picker;
pub(crate) mod menu;
pub(crate) mod menu_rows;
pub(crate) mod menu_views;
pub(crate) mod messages;
pub(crate) mod model_picker;
pub(crate) mod model_switch;
pub(crate) mod nav_panel;
pub(crate) mod new_session;
pub(crate) mod pi_extension_picker;
pub(crate) mod picker_shell;
pub(crate) mod pool;
pub(crate) mod retire;
pub(crate) mod runtime;
pub(crate) mod subagent_panel;
pub(crate) mod template;
pub(crate) mod tools_recipe;

use gpui::{
    Animation, AnimationExt, MouseButton, SharedString, div, list, prelude::*, px, relative, rgb,
};
use pi_link::protocol::Block;

use self::nav_panel::{nav_gutter, phase_row};
use crate::i18n::tr;

use self::messages::{
    Role, compute_meta, render_assistant_turn, render_bash_msg, render_custom_msg, render_msg,
};
use crate::ext_ui::{render_ext_dialog, render_ext_widget};

use crate::Chat;

// 流式 token 估算门（A4，2026-11-06 流式卡死修复）：stream_est 原为每帧
// 把末条消息全部 Text+Thinking 拼成一个 String 再逐字估算——O(已流式总
// 字数)/帧，快流模型（116 t/s）下与 markdown 重解析叠加把帧成本推爆。
// 250ms 时间门：门内复用上次估算值（t/s 徽章本来就按 250ms 量级波动，
// 无感知）；门过即重算。会话切换后 ≤250ms 内可能沿用上一会话的值，量级
// 不变，无感知。
thread_local! {
    static STREAM_EST_GATE: std::cell::RefCell<Option<(std::time::Instant, u64)>> =
        const { std::cell::RefCell::new(None) };
}
const STREAM_EST_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

fn stream_est_throttled(compute: impl FnOnce() -> u64) -> u64 {
    STREAM_EST_GATE.with(|cell| {
        let mut gate = cell.borrow_mut();
        if let Some((at, est)) = gate.as_ref() {
            if at.elapsed() < STREAM_EST_INTERVAL {
                return *est;
            }
        }
        let est = compute();
        *gate = Some((std::time::Instant::now(), est));
        est
    })
}
use crate::appearance::theme::theme as T;
use crate::services::format::*;

/// 当前活跃会话所属「线」的皮肤 = 会话页模版注入面的**唯一取值处**。
/// 新增一条功能线 = 在它自己的模块里给一份 `SessionPageSkin`，这里加一个
/// 分支；页面骨架保持零判定。
pub(crate) fn skin(_chat: &Chat) -> &'static template::SessionPageSkin {
    // 060 宿主功能面板退役（2026-10-29）：会话页皮肤恒桌面版（插件弹窗接管 UI）
    &template::DESKTOP
}

/// 加载页主体（2026-11-07 用户定夺）：文件已绑定、权威内容未到第一份——
/// 空白页 + 居中载入动画，不用欢迎语冒充加载态。放行条件见
/// `SessionRuntime::messages_loaded`（投影落定/失败响应/tail 非空）与
/// `open_loading`（打开窗口，2026-12-10）。PF logo 水印与新会话页同款
/// 同位同尺寸（2026-12-13 用户令），加载→页面切换不跳；spinner 行绘制
/// 序在水印之后恒盖其上。
fn loading_body(t: &'static crate::appearance::theme::Theme, viewport_h: f32) -> gpui::AnyElement {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .items_center()
        .justify_center()
        // PF logo 水印整层（新会话页共用件，垂直居中态）：绝对定位不参与
        // flex 居中，载入动画仍是唯一流内子、恒居中（压墨迹中心）
        .child(new_session::logo_watermark(t, viewport_h, true))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                // 旋转弧（pi-web RunningSessionIndicator 同款）：加载页是
                // 用户令「打开会话直接给加载动画」的落点，不能只是一行灰字
                .child(crate::ui::spinner(14., t.text_dim))
                .child(
                    div()
                        .text_size(crate::appearance::ui_size(13.))
                        .text_color(rgb(t.text_dim))
                        .child(tr("session.loading")),
                ),
        )
        .into_any_element()
}

pub(crate) fn main_column(
    chat: &mut Chat,
    entity: gpui::Entity<Chat>,
    weak: &gpui::WeakEntity<Chat>,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<Chat>,
) -> gpui::Div {
    let t = T();
    // all conversation state comes from the ACTIVE session runtime
    let rt = chat.rt();
    // 滚屏补账（chat_list.rs）：滚动事件回调与列表布局期严禁触碰
    // ListState（RefCell 冲突即崩），垫片的延迟卸载/结算借这里的下一帧
    // 渲染补 sync——page_turn 后消息测完即 settle 精确高度交还胶水；滚轮
    // 退役锚点后就地卸垫片
    let pager_pending = rt.read(cx).pager.take_frame_sync();
    if pager_pending {
        rt.update(cx, |r, cx| r.notify_list(cx));
    }
    // composer 的流式态用事件驱动的 agent_running（AgentStart/End 实时更新），
    // 不用 get_state 快照的 is_streaming——发消息后无人重拉快照，它恒 false
    // 导致 stop 按钮永远不出现
    let streaming = rt.read(cx).agent_running;
    // 会话页模版（030）：桌面线与插件功能线共用本骨架，差异全部由皮肤注入
    // （操作栏右侧簇 / 空会话策略 / 新会话页皮肤）——骨架里不写任何线判定。
    let page_skin = skin(chat);
    // 012 新会话页判据 = pi-web isEmptyNew（空会话且 agent 未跑）：启动时
    // 项目|会话列表为空、或「新建会话」都落在这里。插件功能线除外（皮肤
    // `keep_on_empty`）：它空会话也停在会话页，设置页由功能页分段承担。
    // 加载页（2026-11-07 用户定夺；2026-12-10 用户令「会话打开直接给加载
    // 动画，但加载时长不得超过 3s」）两种进入方式：
    // ① 打开窗口 `open_loading`（只有 open_session 真实打开路径显式置位）：
    //    **无论 tail 是否有内容都直出**。此前 tail 非空即绕过加载页，拿尾窗
    //    内容 + 草稿默认值的模型名/思考档/footer 撑门面，几秒后跳真值 =
    //    用户所说的「秒进是假象」。窗口散去（RPC 就绪 / 3s 闸）时 tail 已在
    //    内存，即时接上；composer 不渲染（pi 还没建完会话，此时发送只会堆
    //    进未挂线的队列）。
    // ② 文件已绑定但内容未到第一份（messages_loaded 未就位）：空尾窗
    //    （文件刚建 / 老洪泛会话尾段全是 custom 条目）等 get_messages 投影；
    //    投影/失败响应落定即放行（真空会话落正常会话页空列表）。
    // 两条都不拿新会话欢迎页冒充加载态——草稿（file=None）才落新会话页。
    let (messages_empty, file_bound, messages_loaded, open_loading, users) = {
        let r = rt.read(cx);
        (
            r.messages.is_empty(),
            r.file.is_some(),
            r.messages_loaded,
            r.open_loading(),
            // 导航条锚点数（每轮 = user 消息）：尾窗全是工具流时为 0 → 导航条
            // 整条空着，这是 2026-12-13「导航条没就位」的真因。
            r.messages
                .iter()
                .filter(|m| m.role == crate::session::messages::Role::User)
                .count(),
        )
    };
    let new_session_page = messages_empty && !streaming && !page_skin.keep_on_empty && !file_bound;
    let loading_page = file_bound
        && !streaming
        && !page_skin.keep_on_empty
        && (open_loading || (messages_empty && !messages_loaded));
    // 判定留痕（2026-12-13 定位「加载页散去后历史/导航/footer 三面空白」）：
    // 渲染热路径只做整数比较，**状态一变才写一条**——能直接读出用户看到空白
    // 那段时间里 messages/ext_status 到底是不是空的。
    {
        use std::cell::Cell;
        thread_local! {
            static LAST: Cell<Option<(usize, usize, bool, bool, bool, usize)>> = const { Cell::new(None) };
        }
        let status_len = rt.read(cx).ext_status.len();
        let cur = (
            messages_empty as usize,
            status_len,
            messages_loaded,
            open_loading,
            loading_page,
            users,
        );
        if LAST.with(|c| c.get()) != Some(cur) {
            LAST.with(|c| c.set(Some(cur)));
            let key = rt.read(cx).key.clone();
            pi_link::client::ext_trace(&format!(
                "[page] key={key} msgs_empty={messages_empty} users={users} status_n={status_len} loaded={messages_loaded} open_loading={open_loading} loading_page={loading_page}"
            ));
        }
    }
    // composer 焦点态来自输入组件（chat.layout.focus 仅是组件创建前的回退）
    let input_focused = chat
        .composer
        .composer
        .as_ref()
        .map(|c| c.read(cx).focus_handle_in(cx).is_focused(window))
        .unwrap_or(false);
    chat.composer.input_focused = input_focused;
    let chat_entity = entity.clone();
    let rt_entity = rt.clone();
    let rt_list = rt.read(cx).pager.state();
    // 只读观察窗（044-0）：子代理子会话/任务会话 tab —— composer/操作栏
    // 全隐，底部换只读提示条（措辞按会话类型，2026-11-22 任务日志行点名
    // 开任务会话观察窗）
    let observer = rt.read(cx).observer;
    let observer_task = rt.read(cx).session_type == Some("task");

    let sf = crate::appearance::session_font();

    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .relative()
        .bg(rgb(t.bg))
        .text_color(rgb(t.text))
        .font_family(sf.family.clone())
        .when(!new_session_page, |d| {
            // 专注态（FocusLevel::Focus）：Fn Bar 整条不建，会话区只剩消息
            // 流 + composer（017 定案那 38px 操作条是 chrome，不属于内容）
            if chat.layout.focus_level == crate::FocusLevel::Focus {
                d
            } else {
                // 栏首项目名/会话目录跟**会话自身项目**（rt.cwd）走，不跟 ws.cwd
                // ——2026-12-06 定案「项目切了 ≠ 新开会话」后，跑着的会话可以在
                // ws.cwd 已切到别的项目时仍连着原项目（用户 2026-12-30 报障：
                // 会话跑着打开另一项目，FN bar 项目名跟着变成新项目）。会话页
                // 归属会话，归属口径一律 rt.cwd。
                let session_cwd = rt.read(cx).cwd.clone();
                d.child(session_fn_bar(chat, &session_cwd, page_skin, cx))
            }
        })
        .child({
            // 033 导航条（轮次刻度）：面板居左挂行尾（会话区右缘）；居右时
            // 用 flex_row_reverse 视觉镜像到行首（左缘）——**DOM/绘制序保
            // 持 wrap→gutter 不变**（gpui 按树序绘制，gutter 恒末子 = 摘要
            // 卡面板恒盖在会话内容之上；曾改真实子序导致 flyout 被消息列
            // 表盖住，2026-11-26 用户报障）。刻度贴边与摘要卡弹出方向由
            // gutter 内部按 panel_right 翻转。
            // 专注态：刻度条与对侧配宽透明 pad 一并去掉（消息列归中需两侧
            // 等宽，只藏一侧会偏轴）
            let focus_on = chat.layout.focus_level == crate::FocusLevel::Focus;
            let gutter = nav_gutter(chat, rt_entity.clone(), weak.clone(), t, cx);
            let mut host = div().id("chat-and-nav").flex_1().min_h_0().flex();
            if chat.layout.panel_right {
                host = host.flex_row_reverse();
            }
            let wrap = {
                let mut wrap = div()
                    .id("chat-wrap")
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .flex()
                    .flex_col()
                    // wrap bounds 每帧捕获（PillBtns::tracker 同款 canvas，
                    // dock 容器同模式）：子代理面板的窗口坐标 → wrap 坐标
                    // 换算需要 wrap 原点（044-0 与按钮居中对齐）
                    .child(crate::PillBtns::tracker(&chat.dlg.pill_btn.chat_wrap));
                if new_session_page {
                    // 012 新会话页：标题 + 超大背景 logo + inputpanel +
                    // 额外操作栏；扩展行照旧挂页面上下。034 状态带**不挂**
                    // （draft 无扩展状态，且会破坏空态构图）。
                    let viewport_h = f32::from(window.viewport_size().height);
                    wrap = wrap
                        .children(ext_widget_rows(chat, t, true))
                        .child(new_session::page(
                            chat,
                            weak,
                            page_skin,
                            streaming,
                            input_focused,
                            viewport_h,
                            cx,
                        ))
                        .children(ext_widget_rows(chat, t, false));
                } else if loading_page {
                    // 加载页：空白页 + 背景 PF logo（新会话页同款）+ 居中
                    // 载入动画，composer/footer 不渲染（pi 还没建完会话，
                    // 此时发送只会堆进未挂线的队列）；放行条件见上方
                    // loading_page。
                    wrap = wrap.child(loading_body(t, f32::from(window.viewport_size().height)));
                } else {
                    wrap = wrap
                        // message list（底部 135px 让位悬浮 composer；
                        // 观察窗无 composer，让位高度由提示条占住观感）
                        .child(session_list(
                            chat,
                            chat_entity,
                            weak.clone(),
                            rt_list,
                            rt_entity.clone(),
                            t,
                        ))
                        // 悬浮 composer：0 高 wrapper（不吞点击/滚轮），
                        // 胶囊绝对定位上浮叠在聊天区上。观察窗不渲染
                        // （044-0：用户输入会生成第二驱动分叉账本/双花
                        // token/抢占并发槽——子代理由主agent独占管理），
                        // 换只读提示条。
                        .children(ext_widget_rows(chat, t, true))
                        .children(if observer {
                            // 任务会话观察窗：composer 与提示条都不出
                            //（2026-11-22 用户令：简单去掉 InputPanel，
                            // 不补冗余信息）；子代理观察窗维持原提示条
                            if observer_task {
                                None
                            } else {
                                Some(observer_notice(t))
                            }
                        } else {
                            Some(
                                input::input_area(
                                    chat,
                                    weak,
                                    streaming,
                                    input_focused,
                                    false,
                                    false,
                                    cx,
                                )
                                .into_any_element(),
                            )
                        })
                        .children(ext_widget_rows(chat, t, false))
                        // 034 会话区底部状态栏：**absolute** 盖在 chat-wrap
                        // 底缘（最后绘制，压在消息列表之上），不参与 flex 流
                        // —— 开闭都不推挤 Inputpanel（胶囊底距恒为条高）。
                        // 无白名单项或开关关闭时整条不建 element。
                        // 专注态同样整条不建（034 状态带是 chrome）
                        .children(if focus_on {
                            None
                        } else {
                            footer_bar::bar(chat, cx)
                        });
                }
                // ── 会话域居中浮层槽（机制）──────────────────────────
                // 所有「以 InputPanel 为居中基准」的会话弹窗统一挂
                // chat-wrap 尾部（absolute inset_0 随中栏定界，
                // items_center 自动对齐 composer 中轴）。挂全窗根会被
                // 左右侧栏挤偏（ask_card 090 用户实测定案）。新增会话
                // 弹窗 = 在此追加一个 if 挂载；z 序 = 子节点绘制序，
                // 模态压非模态。切走 content tab 时随主栏同隐（状态
                // 仍在，切回即见；ask_card 同语义）。
                // 非模态在下（插件弹窗），模态在上（问卷卡 → 扩展阻塞弹窗）。
                if chat.plugins.popup.is_some() {
                    wrap = wrap.child(crate::pf_plugin::plugin_popup_layer(chat, t, cx));
                }
                // ask_user_question 问卷卡浮层：挂进 chat-wrap（中栏）——
                // 与 composer 同一居中基准；挂整窗根会被左右侧栏挤偏
                //（用户实测不对齐）。窄窗口下卡片收缩不溢出。
                if chat.aux.ask.as_ref().is_some_and(|a| a.open) {
                    wrap = wrap.child(crate::ask_card::render_ask_card(chat, weak));
                }
                // 扩展阻塞弹窗（select/confirm/input/editor）：与问卷卡
                // 同基准，遮罩只盖会话区
                if let Some(req) = chat.aux.ext_dialog.clone() {
                    wrap = wrap.child(render_ext_dialog(chat, req, weak));
                }
                // 095-1 任务命令弹窗（fn bar【后台任务】点标题）：以
                // InputPanel 为居中基准——会话域居中浮层槽统一机制，
                // 挂全窗根会被左右侧栏挤偏（2026-11-30 用户截图定案）。
                if let Some(crate::Dialog::TaskCommand {
                    task_id,
                    command,
                    scroll,
                }) = chat.dlg.dialog.as_ref()
                {
                    wrap = wrap.child(crate::dialogs::render_task_command(
                        chat, weak, task_id, command, scroll, t,
                    ));
                }
                // 031-1 计划审批弹窗：挂最后（模态压非模态）——宽度=
                // 会话区 100%、高度 90% 上下居中（chat-wrap absolute
                // inset_0 随中栏定界；dock/topbar/statusbar 不在内）。
                // 版式与两动作见 crate::mode::dialog/state。切会话经
                // switch_to 浮层寄存换手（session::runtime::SessionOverlay）
                // ——全局槽只镜像活跃会话，不跟人漂。
                if chat.dlg.plan.approval.is_some() {
                    wrap = wrap.child(crate::mode::dialog::render_plan_approval(
                        chat, weak, window, cx, t,
                    ));
                }
                wrap
            };
            // 居中基准对称补偿（2026-12 用户令：InputPanel 距离左/右两缘
            // 不等）：wrap 在 flex 流里被刻度条（固定 12px，shrink_0）挤去
            // 一侧，内容列（消息列 + 胶囊 + 各居中浮层）在 wrap 内居中 →
            // 相对会话区整体偏 12/2=6px。在背离刻度条一侧补同宽透明
            // 占位，两缘等距；消息列与胶囊一起归中，相互对齐关系不变。
            // DOM 序固定 pad→wrap→gutter（wrap 仍在 gutter 之前 = 摘要卡
            // 仍后绘制盖在会话内容上）；panel_right 靠 flex_row_reverse
            // 镜像成「gutter | wrap | pad」。两分支同形，故不分支。
            // 专注态：只剩 wrap（消息列 + composer 全宽居中，无刻度无 pad）
            // 表达式收尾（无分号）：本块即外层 .child({...) 的实参
            if focus_on {
                host.child(wrap)
            } else {
                let nav_pad = div()
                    .w(px(crate::session::nav_panel::NAV_GUTTER_W))
                    .h_full()
                    .flex_shrink_0();
                host.child(nav_pad).child(wrap).child(gutter)
            }
        })
}

/// 会话功能栏（2026-10-11：topbar ⋯ 菜单撤下拉改常驻条）：会话 tab 下方
/// 36px 操作条，版式对齐文件标签下方的 file_nav_bar（同下边框、同
/// pl12/pr8；2026-10-21 用户定案：栏高 36，不再与 file_nav_bar 32px 同高）。2026-10-16 系统提示词 / 会话工具集两钮迁入上下文用量面板
/// （session/input/ctx_tip.rs）；新增「会话目录」（资源管理器打开当前项目
/// 的 pi 会话组目录，动作同 psp 项目详情卡 explorer 钮）+「打开终端」，
/// 钮间淡色 `|` 区隔。终端视图开着时终端钮点亮 accent。
pub(crate) mod fn_bar;
pub(crate) use fn_bar::{
    ext_widget_rows, observer_notice, scroll_to_bottom_button, session_fn_bar, session_list,
};
