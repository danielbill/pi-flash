//! 状态带开关已自本行挪入「设置 - 界面」（显示状态栏）；本文件只剩
//! composer 控件行。

use super::*;

/// 控件行：左 = 图片 + 工具预设；右 = 上下文环 + 模型 + 思考 + 发送/停止。
/// `task_form` = 046 任务页嵌入态：右组**无发送/停止**（任务由表单【保存】
/// 提交，2026-11-17 拍板），其余 pill/环原样。
/// `hero` = 012 新会话页：无上下文环（2026-12-14 用户令——会话尚未产生
/// 用量，环恒空徒占位）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn composer_bar(
    chat: &mut Chat,
    streaming: bool,
    can_queue: bool,
    // 压缩锁：整行控件禁用（图片/工具预设/模型/思考/发送）
    locked: bool,
    model_label: &str,
    thinking_label: &str,
    tools_label: &str,
    ctx_pct: Option<f64>,
    task_form: bool,
    hero: bool,
    t: &'static crate::appearance::theme::Theme,
    cx: &mut Context<Chat>,
) -> gpui::Div {
    // `!` bash 执行中与模型流共用停止按钮形态（031）
    let bash_running = chat.rt().read(cx).bash_running;
    let running = streaming || bash_running;
    // `!` shell 模式（与 input_area 边框同判定）：左组控件整组换成提示。
    // 任务嵌入态不出（指令以 ! 开头是正文，不是 shell 触发）——与边框
    // 同口径；文本读当前视图缓冲（2026-11-22 两 view 缓冲分流）
    let bash_mode = !task_form
        && chat.composer.pending_images.is_empty()
        && chat.active_input().trim_start().starts_with('!');
    let bash_excluded = !task_form && chat.active_input().trim_start().starts_with("!!");
    let thinking_open = chat.dlg.pill_menu == Some(PillMenu::Thinking);
    let tools_open = chat.dlg.pill_menu == Some(PillMenu::Tools);
    // 工具预设 = spawn 参数（--tools/--no-tools），换它要重绑会话进程 +
    // 整表重读：运行中换会把当前这一轮掐掉、并让「等待模型响应」掉回屏底。
    // 所以 agent 跑动期间置灰禁止（思考强度/模型都是实时 RPC，不动消息表，照旧可用）。
    let tools_locked = locked || streaming;
    // 操作栏字体 = 面板字体槽位（字体大小设置.md §1，用户定夺 2026-12）：
    // 族钉在栏根，环悬浮详情/提示文案等全部子层继承；五颗触发钮另在
    // bar_trigger 基座自钉（设置·子代理页复用无本祖先）
    let mut bar = div()
        .font_family(crate::appearance::panel_font().family.clone())
        .flex()
        .items_center()
        .px(px(10.))
        // 左组定宽不缩（2026-12-01）：窄容器收缩量全部由模型 pill 吸收
        // （bar_trigger label 省略壳），左组 pill 不被压扁
        .child(
            div()
                .flex_shrink_0()
                .child(bar_left_group(
                    chat,
                    locked,
                    tools_locked,
                    tools_open,
                    tools_label,
                    bash_mode,
                    bash_excluded,
                    t,
                    cx,
                )),
        )
        // 右组不再用 ml_auto（无弹性空隙子项）：右组自己 flex_1 吃掉剩余
        // 宽度、内容 justify_end 靠右（见下方 right，2026-12-01 统一规则）
        ;
    // 右侧：环 + 模型 + 思考 + 发送，按钮间距统一 15px（2026-10-13 用户
    // 定夺，与左组一致）；操作栏左右 padding 10px = 发送钮距胶囊边框 10px。
    // 任务嵌入态无上下文环（2026-11-19 用户令：会话用量与任务表单无关）；
    // 新会话页同免（2026-12-14 用户令：无用量环恒空）
    let ctx_tip = if task_form || hero {
        None
    } else {
        Some(ctx_tip_element(chat, t, cx))
    };
    // 布局契约（2026-12-01 用户令：同一 InputPanel 两处表现必须一致）：
    // 右组 **flex_1 + min_w_0 + justify_end**——宽度由父行剩余空间决定，
    // 不依赖自身内容测量。这是关键：ml_auto 时组宽=内容宽，内部文本的
    // 可省略测量会反馈给父级（文本按可用宽截断→内容宽变小→父级又变
    // 小），最终能把模型 pill 收敛到 0；flex_1 把组宽钉到「剩余空间」后，
    // 子项拿到确定宽度预算，反馈环不存在。
    let mut right = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(15.))
        .when(!task_form && !hero, |d| {
            d.child(
                // 上下文用量环：track 在下、实际比例的主题色弧在上（弧 SVG 按百分比
                // 运行时生成，icons/ring-p{1-99}；100% 走静态 ring-100）。悬浮显示
                // 用量详情，挪开淡出（ctx_tip_* 状态机）
                div()
                    .id("ctx-ring")
                    .relative()
                    .p(px(4.))
                    .m(px(-4.)) // 命中区扩到 26px，视觉位置不变
                    .cursor_pointer()
                    .rounded_full()
                    .flex_shrink_0()
                    .hover(|s| s.bg(rgb(t.bg_hover)))
                    .on_hover(
                        cx.listener(|this, h: &bool, _w, cx| ctx_tip_hover(this, true, *h, cx)),
                    )
                    .child(
                        // 同心双环：track 在下、进度弧在上（svg 是 flex 行内子元素
                        // 会并排——必须各自绝对定位铺满后居中才叠成同心）
                        div()
                            .relative()
                            .size(px(18.))
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(crate::ui::icon("ring-track", 18., t.bg_selected)),
                            )
                            .children(ctx_pct.map(|p| {
                                let path = if p >= 100. {
                                    "icons/ring-100.svg".to_string()
                                } else {
                                    format!("icons/ring-p{}.svg", p.round().clamp(1., 99.) as u8)
                                };
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        gpui::svg()
                                            .path(SharedString::from(path))
                                            .text_color(rgb(t.accent))
                                            .size(px(18.)),
                                    )
                            }))
                            // 悬浮详情浮层（absolute 越界，浮层随 hover/淡出态挂载）
                            // flatten：ctx_tip_element 返回 Option，外面这层 Some 是双包裹（f624fcdf）
                            .children(ctx_tip.flatten()),
                    ),
            )
        });
    // 模型 ∨（基座 = bar_trigger；锚点与守卫留在本处）。cpu 前缀：
    // 与思考/工具钮同款 icon+label 节奏（2026-11-08 用户定稿）。
    // min_w 56 = 硬地板（2026-12-01 真机）：这是本行唯一可压缩的 pill——
    // 窄容器里它吃掉全部负空间。没有地板时 taffy 能把它压到 0（只剩
    // chevron）；56px 保证「几字 + … + ∨」永远可见，思考 pill 又不会被
    // 挤出行（它是 flex_shrink_0）。宽容器不受影响（base = 文本宽）。
    right = right.child(
        super::bar_trigger(
            "open-model-select",
            // Some("cpu"), // 2026-11-10 用户：去掉模型左侧 chip icon
            None,
            model_label,
            true,
            if locked { t.text_faint } else { t.text_muted },
            !locked,
        )
        .min_w(px(56.))
        .when(!locked, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _w, cx| {
                    if this.rt().read(cx).compacting {
                        return;
                    }
                    // 042：模型菜单锚定本按钮（原居中 ModelSelect 弹窗退役）；
                    // 目录缺失时 ensure_models_requested 借同 cwd 活进程补拉，
                    // 草稿无进程也照常弹出（列表来自 Chat 共享目录）
                    this.toggle_model_menu_at(event.position, cx);
                }),
            )
        })
        // 统一定位测量端：抓按钮 bounds（paint 期，每帧覆盖）
        .child(crate::PillBtns::tracker(&chat.dlg.pill_btn.model)),
    );
    // 思考强度 ∨（基座 = bar_trigger；定宽不缩——收缩量全由模型 pill 吸收）
    right = right.child(
        super::bar_trigger(
            "thinking-menu",
            Some("lightbulb"),
            thinking_label,
            true,
            if locked {
                t.text_faint
            } else if thinking_open {
                t.accent
            } else {
                t.text_muted
            },
            !locked,
        )
        .flex_shrink_0()
        .when(!locked, |d| {
            d.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _w, cx| {
                    if this.rt().read(cx).compacting {
                        return;
                    }
                    this.dlg.pill_anchor = Some(crate::PillBtns::anchor(
                        &this.dlg.pill_btn.thinking,
                        event.position,
                    ));
                    this.dlg.pill_menu = match this.dlg.pill_menu {
                        Some(PillMenu::Thinking) => None,
                        _ => Some(PillMenu::Thinking),
                    };
                    cx.notify();
                }),
            )
        })
        // 统一定位测量端：抓按钮 bounds（paint 期，每帧覆盖）
        .child(crate::PillBtns::tracker(&chat.dlg.pill_btn.thinking)),
    );
    // 061 语音输入（系统 Win+H）：发送钮左侧。五信号检测不过 → 不出
    //（隐藏 ≠ 屏蔽：用户手动 Win+H 文字照进输入框）。icon 状态**乐观翻转**
    //（浮条 cloaked UWP 不可探测，不承诺与系统同步）。点击 = 焦点显式设回
    // 输入框 → 短延迟落稳 → SendInput Win↓ H↓ H↑ Win↑——语音文字打进
    // 发键那一刻的前台焦点，顺序不能反（设计文档前置 spike 之一）。在线
    // 识别未开时按 Win+H 系统自弹 consent 引导，属预期。
    #[cfg(windows)]
    if !task_form && !locked && crate::services::voice_input::detect().available {
        let active = chat.composer.voice_typing_active;
        right = right.child(
            div()
                .id("voice-input")
                .flex_shrink_0()
                // §5.2 图标按钮口径：方形槽 ib::MD、圆角 radius::INLINE、
                // 内图标 icon::XL（2026-12-18 用户令：比其他行内钮大一号）
                .size(px(crate::ui::tokens::ib::MD))
                .rounded(px(crate::ui::tokens::radius::INLINE))
                .flex()
                // 图标上提 2px（2026-12-18 用户令）：XL 图标视觉重心偏下，
                // items_start + pt(SP1) 代替居中（20 图标在 28 盒原 pt=4）
                .items_start()
                .pt(px(crate::ui::tokens::space::SP1))
                .justify_center()
                .cursor_pointer()
                .text_color(rgb(if active { t.accent } else { t.text_muted }))
                .hover(move |s| {
                    s.bg(rgb(t.bg_hover))
                        .text_color(rgb(if active { t.accent } else { t.text }))
                })
                .with_tip(if active {
                    "composer.mic_tip_active"
                } else {
                    "composer.mic_tip"
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        this.composer.voice_typing_active = !this.composer.voice_typing_active;
                        // 焦点先落稳（gpui focus 下一帧生效），延迟后再发键
                        if let Some(c) = this.composer.composer.as_ref() {
                            window.focus(&c.read(cx).focus_handle_in(cx));
                        }
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(120))
                                .await;
                            this.update(cx, |_, _| {
                                crate::services::voice_input::send_win_h();
                            })
                            .ok();
                        })
                        .detach();
                        cx.notify();
                    }),
                )
                .child(icon(
                    if active { "mic-audio-lines" } else { "mic" },
                    crate::ui::tokens::icon::XL,
                    if active { t.accent } else { t.text_muted },
                )),
        );
    }
    // 圆形发送 ↑（运行中变停止：主题色圆角方块+对比色停止块）；用户定位：
    // 左移 5px、上移 13px（034 胶囊 pb 12→7 后底距只剩 7，补上 5 追平右边
    // 距 12——2026-11-08 用户定夺）。任务嵌入态整颗不出
    if !task_form {
        right = right.child(
            div()
                .id("send")
                .flex_shrink_0()
                .mr(px(2.)) // 右边距=栏padding10+2=12（与下边距对齐）
                // 态分化（2026-12-18 用户令）：停止态保持下=右对齐不动；
                // 发送态下移 2px（视觉略偏高）。两态都行高守恒 28：
                // 36-13+5=28 / 36-11+3=28
                .mt(px(if running { -13. } else { -11. }))
                .mb(px(if running { 5. } else { 3. }))
                .size(px(36.)) // 发送/停止共用直径（用户微调处）
                .rounded(if running { px(9.) } else { px(18.) })
                .flex()
                .items_center()
                .justify_center()
                .when(!locked, |d| d.cursor_pointer())
                .bg(rgb(if locked {
                    // 压缩锁：恒灰，不给"可点"的暗示
                    t.bg_selected
                } else if running {
                    t.accent // 停止态外圈=主题色（用户定稿，非深色）
                } else if can_queue {
                    t.accent
                } else {
                    t.bg_selected
                }))
                .hover(move |s| if locked { s } else { s.opacity(0.9) })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _w, cx| {
                        if this.rt().read(cx).compacting {
                            return;
                        }
                        // 与按钮渲染同源：agent_running（事件驱动），快照
                        // is_streaming 恒 false 会把"停止"点成"发送"；
                        // `!` bash 执行中点它 = abort_bash
                        let bash_running = this.rt().read(cx).bash_running;
                        if bash_running {
                            this.abort_bash(cx);
                        } else if this.rt().read(cx).agent_running {
                            this.abort_stream(cx);
                        } else {
                            this.send_input(cx);
                        }
                    }),
                )
                .child(if running {
                    // 停止方块
                    div()
                        .size(px(12.))
                        .rounded(px(2.5))
                        .bg(rgb(t.accent_contrast))
                        .into_any_element()
                } else {
                    icon("arrow-up", 15., t.accent_contrast)
                }),
        );
    }
    bar = bar.child(right);
    bar
}
