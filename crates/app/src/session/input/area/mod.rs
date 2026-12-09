//! composer 主输入区：input_area 键路由与装配、外层 wrap、惰性建
//! ComposerInput 实体（ensure_composer）。

use std::rc::Rc;

use gpui::{
    Context, KeyDownEvent, MouseButton, MouseDownEvent, SharedString, div, prelude::*, px, rgb,
};

use super::*;
use crate::Chat;
use crate::ComposerInput;
use crate::MenuKind;
use crate::appearance::theme::theme as T;
use crate::i18n::tr;
use crate::ui::icon;
use crate::{ComposerDown, ComposerPaste, ComposerTab, ComposerUp};

/// `/` `@` 是否出现在输入中（菜单/过滤相关的廉价判定）。
/// 单次字节扫描（memchr 级），不跑两遍 `contains`。
pub(crate) mod compose;
use compose::{composer_wrap, ensure_composer, pending_images_strip, wire_composer_keys};

/// `/` `$` `@` `&` 是否出现在输入中（菜单/过滤相关的廉价判定）。
/// 单次字节扫描（memchr 级），不跑四遍 `contains`。
fn has_menu_trigger(s: &str) -> bool {
    s.as_bytes()
        .iter()
        .any(|&b| b == b'/' || b == b'@' || b == b'$' || b == b'&')
}

/// 打开期加载条（2026-12-10）：胶囊顶部一行 = 旋转弧 + 「正在恢复会话…」。
/// 高度/字号/配色对齐 queue_cards_strip（text_dim），不抢视觉——只要让
/// 用户知道「还在等进程」，不是错误态。
fn open_loading_strip(t: &'static crate::appearance::theme::Theme) -> gpui::AnyElement {
    div()
        .w_full()
        .h(px(24.))
        .px(px(6.))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(crate::ui::spinner(12., t.text_dim))
        .child(
            div()
                .text_size(crate::appearance::ui_size(11.))
                .font_family(crate::appearance::panel_font().family)
                .text_color(rgb(t.text_dim))
                .child(tr("session.restoring")),
        )
        .into_any_element()
}

/// `hero` = 012 新会话页模式：胶囊走正常流（由新会话页内容簇摆位），
/// 不再 0 高 + 绝对定位贴聊天区底。
///
/// `task_form` = 046 任务页【指令】嵌入态（2026-11-17 用户拍板「InputPanel
/// 直接搬上来，只改高度/宽度、去发送钮」）：同一组件原样挂任务表单——
/// 只换四样：统一菜单限高按视口钳（composer 在页中段，全高会顶出屏）、
/// 编辑区最小高 200、宽度不吃内容列宽封顶（随 60% 详情列走）、无发送钮；
/// 菜单/操作栏/pill 全是会话区同一份。
pub(crate) fn input_area(
    chat: &mut Chat,
    weak: &gpui::WeakEntity<Chat>,
    streaming: bool,
    input_focused: bool,
    hero: bool,
    task_form: bool,
    cx: &mut Context<Chat>,
) -> gpui::AnyElement {
    let t = T();
    let can_queue =
        !task_form && (!chat.composer.input.is_empty() || !chat.composer.pending_images.is_empty());
    // 新会话默认值（pi selectInitialModelScope parity：settings 默认模型
    // 在 scope 内 → 用它，否则 scope 首个；思考档 pin > per-model > 全局）
    // ——草稿态（无 state）的 pill 显示就落在它身上，进程起来后由 pi 的
    // get_state 接管。只在 fallback 真会被消费时才算：它每帧全量扫模型
    // 目录（逐模型 format! 拼键 + 排序键），挂会话后模型/思考都有 state
    // 答案，扫描是纯浪费（打字每键一帧，最忌每帧 O(目录)）。
    let (model_label, thinking_label, tools_label, ctx_pct, compacting) = if task_form {
        // 任务页：pill 读任务表单状态（tasks/page 字段是写入端，菜单
        // 分支见 pill.rs / model_picker；任务 spawn 落 spec）。未选模型
        // 时按 InputPanel 同一条链显示**实际默认模型名**（pending → state
        // → 新会话默认）——不出「继承」字样（2026-11-17 用户拍板）
        let page = &chat.tasks.page;
        let model_label = match page.model.as_ref() {
            Some((p, id)) => chat.model_display_name(p, id),
            None => {
                let r = chat.rt().read(cx);
                let state_model = r.state.as_ref().and_then(|s| s.model_label());
                let need_draft = state_model.is_none();
                let draft_model = if need_draft {
                    chat.new_session_default().0
                } else {
                    None
                };
                state_model
                    .or_else(|| {
                        draft_model
                            .as_ref()
                            .map(|(p, id)| chat.model_display_name(p, id))
                    })
                    .unwrap_or_else(|| tr("model.select_title").to_string())
            }
        };
        // 模型名不做字符截断（2026-12-01 用户令：同一组件必须表现一致）：
        // 长短由布局决定——宽容器全名，窄容器由 bar_trigger 的省略壳
        // （overflow_hidden + whitespace_nowrap + text_ellipsis）自动缩成 …，
        // 模型 pill min_w 56 硬地板保证永不为 0。菜单 ✓ 匹配读 page.model
        // 原始 provider/id，不受影响。
        (
            model_label,
            page.thinking.to_string(),
            crate::tasks::form::tools_display(page.tools),
            chat.rt().read(cx).context_ring_percent(),
            false,
        )
    } else {
        let r = chat.rt().read(cx);
        let state_model = r.state.as_ref().and_then(|s| s.model_label());
        let state_thinking = r.state.as_ref().and_then(|s| s.thinking_level.clone());
        let need_draft = (state_model.is_none() && r.pending_model.is_none())
            || (state_thinking.is_none() && r.thinking_override.is_none());
        let (draft_model, draft_thinking) = if need_draft {
            chat.new_session_default()
        } else {
            (None, None)
        };
        // 手选（pending_model）优先于 state：它只在无活进程时写入（草稿 /
        // 进程已死），是用户最新意图，spawn 时变成 --model 但不清账——
        // 首个 get_state 到达才由 response 臂清零（pi 冷启动 1-3s+，这
        // 段窗口 state 没答案，清早了标签会先跳默认模型再跳回手选）
        let model_label = r
            .pending_model
            .as_ref()
            .map(|(p, id)| chat.model_display_name(p, id))
            .or(state_model)
            .or_else(|| {
                draft_model
                    .as_ref()
                    .map(|(p, id)| chat.model_display_name(p, id))
            })
            .unwrap_or_else(|| tr("model.select_title").to_string());
        let thinking_label = state_thinking
            .or_else(|| r.thinking_override.clone())
            .or_else(|| draft_thinking.clone())
            .unwrap_or_else(|| "auto".to_string());
        // 模型名不截断：与任务页分支完全同一规则（宽则全名、窄则……，
        // pill min_w 56 地板）。两分支只差数据源，不差布局。
        (
            model_label,
            thinking_label,
            r.tool_preset_label(),
            r.context_ring_percent(),
            r.compacting,
        )
    };

    // 输入组件：惰性创建 + 每帧同步占位/值（set_value 同值跳过）
    let composer = ensure_composer(chat, weak, cx);
    // `!` shell 模式（031 pi-web bashMode parity）：去前导空白后以 ! 开头且
    // 无图片附着——边框着色 + 提示行（!! = 输出仅本地）。任务嵌入态不出
    // （指令以 ! 开头是正文，不是 shell 触发）
    let bash_mode = !task_form
        && chat.composer.pending_images.is_empty()
        && chat.composer.input.trim_start().starts_with('!');
    // @ 菜单/万能搜索可能用到文件索引：预热/续期（TTL 内幂等，后台构建）
    let menu_open = chat.active_menu(cx).is_some();
    if menu_open && (chat.active_menu(cx) == Some(MenuKind::File) || chat.menu_searching()) {
        chat.ensure_at_index(cx);
    }
    // 菜单已关但搜索词残留（点外收起路径等）：清掉，下次打开不落旧视图
    if !menu_open && !chat.composer.menu_query.is_empty() {
        chat.clear_menu_search(cx);
    }
    // 统一菜单搜索栏实体惰性创建（模型菜单过滤框同款）
    if menu_open {
        chat.ensure_menu_search(cx);
    }
    let ph: SharedString = if task_form {
        tr("task.desc_ph").into()
    } else if compacting {
        // 压缩期间输入锁死（下方 on_change/on_submit 丢弃变更），用
        // placeholder 文案告知用户系统在做什么
        tr("composer.compacting_wait2").into()
    } else if streaming {
        // 090：按发送方式分档（排队=继续输入以排队 / 插话=Enter 即插话）
        if chat.rt().read(cx).queue_mode() {
            tr("composer.hint_queue").into()
        } else {
            tr("composer.hint_steer").into()
        }
    } else {
        tr("composer.hint_shortcuts").into()
    };
    // 一次实体 update 搞定全部镜像（P4）：四次 update = 四次租借 +
    // 四次可能的重绘标记，而它们本属于同一帧的同一件事。
    // set_value 只传借用切片（长草稿不全文拷贝，同值短路零分配）。
    //
    // 命令名同步只在 '/' 前缀时算（chip 派生只消费 '/' 前缀），普通打字
    // 每键不碰命令表；会话进程答案优先，否则启动装载的（项目 skill + 扩展
    // 缓存）。names 在 update 外先算好，避与 chat 的借用嵌套。
    let names: Option<Vec<String>> = if chat.active_input().starts_with('/') {
        Some(
            chat.slash_commands(cx)
                .iter()
                .map(|c| c.name.clone())
                .collect(),
        )
    } else {
        None
    };
    // 会话 chip token 同帧派生：输入以已知会话路径开头时下发 (path, title)，
    // composer 把原始路径藏进「图标+会话名」胶囊（内部有前缀门控，普通
    // 打字不扫清单）。update 外先算好，避与 chat 的借用嵌套（同 names）。
    let session_token = chat.session_token_for_input();
    {
        // 每帧镜像 = 当前视图缓冲（2026-11-22 两 view 缓冲分流：任务页灌
        // 指令草稿，会话侧灌 composer.input；实体共用一份，同值跳过）
        let input = chat.active_input();
        composer.update(cx, |f, fcx| {
            f.set_placeholder(Some(ph));
            // 压缩锁：编辑器组件整块不挂载（无焦点/IME/粘贴），显示
            // placeholder 样式的压缩提示；草稿保留，解锁即恢复
            f.set_read_only(compacting, fcx);
            // 任务嵌入态定高（min=max 地板），会话区回 AutoGrow 3..10；
            // 同值跳过，实体共用一份的视图分流
            f.set_fixed_height(task_form, fcx);
            f.set_value(input, fcx);
            if let Some(names) = names {
                f.set_command_names(names, fcx);
            }
            f.set_session_token(session_token, fcx);
        });
    }

    // ---- 胶囊 ----
    let mut capsule = div()
        .id("composer")
        .w_full() // 尺寸由外层锚点统一定（消息列宽 / 内容列宽封顶），/ 菜单与胶囊同宽
        .rounded(px(16.))
        .border_1()
        // 边框不随 agent 运行变色（pi-web 的 streaming 琥珀色已去掉）：
        // 焦点态用 accent；`!` shell 模式用工具绿（pi-web tool-bg parity）
        .border_color(if bash_mode {
            gpui::rgba(crate::appearance::theme::rgba_a(0x22c55e, 0.4))
        } else if input_focused {
            rgb(t.accent)
        } else {
            rgb(t.border)
        })
        // 任务页嵌入态分支配色（2026-11-19 用户令）：胶囊底=bg_panel 与表单
        // 上方小输入框同色（gpui-component TextInput 填充即 c.background=
        // bg_panel，appearance/mod.rs 同步）；会话区照旧 bg
        .bg(rgb(if task_form { t.bg_panel } else { t.bg }))
        .shadow_lg()
        // 鼠标透传修复（psp_overlays 同款方案）：胶囊浮在聊天区上，指针处
        // 双层 hitbox 都命中，事件漏进底下的消息列表（悬停/滚轮/点击穿
        // 透）。occlude 让胶囊自身 bounds 遮挡先绘制的 hitbox；控件行子
        // 元素后绘制不受影响（occlusion 只作用于更早的 hitbox）。
        .occlude()
        .flex()
        .flex_col()
        .pt(px(10.))
        // 034：为底部状态带收紧胶囊内部留白（原 12，−5 定案见 034 §3.1）
        .pb(px(7.)); // 操作栏到下边框的距离
    // 附加图片缩略图条（v58 图片粘贴；布局与删除/预览交互见 pending_images_strip）。
    // 任务嵌入态不出（指令是纯文本 prompt，图片/排队语义都属会话发送）
    if let Some(strip) = pending_images_strip(chat, weak, t).filter(|_| !task_form) {
        capsule = capsule.child(strip);
    }
    // 打开期加载态（2026-12-10）：tail 已上屏但 pi 进程还没答回 get_state
    // ——模型名/思考档此时是草稿默认值撑门面，与其让用户无感地等几秒看
    // 它跳变，不如诚实标出「正在恢复」；3s 硬闸到点散去（runtime 常量
    // OPEN_RPC_TIMEOUT）。任务嵌入态不出（无恢复语义）
    if !task_form && chat.rt().read(cx).open_loading() {
        capsule = capsule.child(open_loading_strip(t));
    }
    // 090 排队卡条（queue_cards.rs）：queue 模式运行中的发送以卡片呈现，
    // 不进气泡流；立即/撤回编辑/删除/拖拽重排
    if let Some(strip) = queue_cards_strip(chat, weak, t, cx).filter(|_| !task_form) {
        capsule = capsule.child(strip);
    }
    // 编辑区：真输入组件（多行 AutoGrow，超出 max 出纵向滚动条）；右键
    // 弹输入菜单（031，事件从组件冒泡上来——vendored 组件右键只做
    // 「无选区时移动光标」，不吞事件）。压缩锁期间整块是提示占位、无
    // 可编辑对象，不弹。
    // 任务嵌入态：**定高**（h 非 min_h——父链 definite 才能让 vendored
    // multi-line 的 height:100% 生效，textarea 恒等于设计高 160，内容超出
    // 走组件内滚动；原 min_h 随 AutoGrow 地板向下长，agent 写的长指令把
    // 操作栏顶出详情列视口。2026-12-01 用户令「textarea 默认高度就是设计
    // 高度，回车换行不得向下延伸」——定高由 vendored 定高地板实现
    // （composer.set_fixed_height → min=max=7 行，min_size=7×行高）：容器
    // 不钉高度、由子元素内在高度撑起，恒为行高整数倍。曾硬编 h(160)（视
    // 口 156 非整数行倍），vendored 滚动 max 按 ceil 整行数算差出半行，
    // 底行永远露不全（真机 2026-12-01）；会话区保持 min_h 60 自增高不变。
    let weak_menu = weak.clone();
    capsule = capsule.child(
        div()
            .id("composer-editor")
            .w_full()
            .when(!task_form, |d| d.min_h(px(60.)))
            .pt(px(2.))
            .pb(px(2.))
            .px(px(6.))
            .on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, _, cx| {
                if compacting {
                    return;
                }
                cx.stop_propagation();
                let _ = weak_menu.update(cx, |c, cx| {
                    c.dlg.input_menu = Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                    cx.notify();
                });
            })
            .child(composer),
    );
    capsule = wire_composer_keys(capsule, cx);
    // 控件行
    // 锁定期间强制收起胶囊菜单（工具预设/思考），否则菜单会浮在
    // 锁定的控件上还能点
    if compacting && chat.dlg.pill_menu.is_some() {
        chat.dlg.pill_menu = None;
    }
    capsule = capsule.child(composer_bar(
        chat,
        if task_form { false } else { streaming },
        can_queue,
        if task_form { false } else { compacting },
        &model_label,
        &thinking_label,
        &tools_label,
        ctx_pct,
        task_form,
        t,
        cx,
    ));

    // 012 新会话页（hero）胶囊走正常流，由新会话页的内容簇摆位；会话界面
    // 则 0 高 wrapper + 胶囊绝对定位悬浮（聊天消息从胶囊后滚过）。/ 菜单两种
    // 模式同构：挂在测量元素正上方（pi-web：bottom 100% + 8px 间隙）
    // 斜杠与 @ 菜单共用 slash_menu_view（视图内部按 kind 分支渲染）
    let slash_open = chat.active_menu(cx).is_some();
    // 「回到最新」按钮：不贴底且有消息时，悬浮在输入面板顶部上方 20px
    let show_scroll_btn = !task_form
        && !chat.rt().read(cx).pager.is_at_bottom()
        && !chat.rt().read(cx).messages.is_empty();
    // 内容列宽（设置-界面可调；与消息列同源）。任务嵌入态不吃封顶——
    // 宽度随 60% 详情列（2026-11-17 拍板「改宽度」）
    let content_w = crate::services::workspace::chat_content_width();
    let cap_w = (!task_form).then(|| px(content_w));
    // 任务嵌入态统一菜单限高：菜单挂详情滚动列内，全高既会顶出窗口上沿
    // 又被列顶裁剪（用户实测）——按上一帧胶囊 bounds 测距：胶囊顶缘 −
    // 列顶净空(130 = topbar+页头+8缝) 即列内可用高，上限 700（2026-11-22
    // 用户令：再 +30）；未就绪退 500 兜底
    // 2026-12-04 用户令：会话区统一菜单（+ 号钉住菜单 / `/` / `@` 共用壳）
    // 限高 520 → 470（−50）
    let menu_max_h = if task_form {
        chat.tasks
            .page
            .anchors
            .composer
            .borrow()
            .map(|b| (b.origin.y - px(85.)).min(px(700.)).max(px(160.)))
            .unwrap_or(px(500.))
    } else {
        px(470.)
    };
    // 胶囊高度测量槽（导航刻度条 033 居中用）；先克隆引用再拼元素，
    // 避免 &chat.composer.composer_h 与下方 slash_menu_view(&mut chat) 借用冲突
    let composer_h_slot = chat.composer.composer_h.clone();
    let inner = div()
        .relative()
        // 必须撑满父宽：为 `w_full`+`max_w(内容列宽)` 的测量元素提供宽度基准，
        // 否则 shrink-to-fit 会把胶囊挤成窄条（会话界面实测踩坑）
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .when(slash_open, |d| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(gpui::relative(1.))
                    // 菜单贴胶囊缝 5px（2026-11-19 用户令：会话区/任务页统一）
                    .pb(px(5.))
                    // 与胶囊同宽同位：inner 会话界面下是全宽（仅 px(15) 内
                    // 边距），直接铺满会比内容列宽封顶的胶囊宽一截；居中约束
                    // 与测量元素（同款 max_w）对齐后左右边缘贴合胶囊
                    .flex()
                    .justify_center()
                    .child(div().w_full().when_some(cap_w, |d, w| d.max_w(w)).child(
                        crate::slash_menu_view(chat, weak, t, menu_max_h.to_f64() as f32, cx),
                    )),
            )
        })
        .child(
            // 测量元素只包胶囊本体（不含回底按钮，按钮显隐会
            // 引入 ±52px 抖动）；/ 菜单是 absolute 不占布局
            crate::ui::measure_height(
                "composer-h",
                &composer_h_slot,
                div()
                    .relative()
                    // 外层（会话界面 px(15) / 新会话页内容簇）已扣除内边距，
                    // 此处宽度 == 消息列宽，再按内容列宽封顶（pi-web 单一内容列宽）
                    .w_full()
                    .when_some(cap_w, |d, w| d.max_w(w))
                    // 任务嵌入态：胶囊 bounds 测距端（slash 菜单限高）
                    .when(task_form, |d| {
                        d.child(crate::PillBtns::tracker(&chat.tasks.page.anchors.composer))
                    })
                    .child(capsule),
            ),
        );
    composer_wrap(inner, hero || task_form, show_scroll_btn, weak, t)
}
