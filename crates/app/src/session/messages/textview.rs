//! TextView 包装（消息划选一期 → 二期 pi-flash-qr4z）：聊天区所有 agent
//! 侧文本走 gpui-component TextView（鼠标划选 + 根级 Ctrl+C 复制，见
//! shell/render.rs 兜底）。
//!
//! - [`AgentMarkdown`]：markdown 文本块。**流式块与定稿块同走它**——二期起
//!   TextView 自带流式能力（追加文本由后台任务节流重解析，非追加变更当帧
//!   同步重解析），流式中的回复也能划选、选区在流式增长下保留。一期流式块
//!   走自研渲染器（当时 TextView 是 200ms 防抖，流式下永远等不到静默），
//!   整轮运行期间末条消息的正文都不可选。
//! - [`SelectableText`]：纯文本（思考块、工具卡参数/结果体、告警条），
//!   原文逐字显示，不解析标记。
//!
//! 为什么是 RenderOnce 包装而不是参数下传：list() 条目闭包里 `rt_view`
//! 不可变借用锁死 cx（turn_msgs 持 &Msg），再把 `&mut App` 传进渲染链必然
//! E0502；RenderOnce::render 是元素树实现期回调，天然持有 window+cx，
//! TextView::markdown（use_keyed_state 需要 &mut Window）在此构造零改造。
//!
//! 用户消息不动（气泡/技能折叠逻辑特殊）。

use gpui::{
    AnyElement, App, ElementId, IntoElement, RenderOnce, SharedString, Styled, Window, div,
    prelude::*, px, relative, rgb,
};
use gpui_component::ActiveTheme;
use gpui_component::text::TextView;

use crate::appearance::theme::theme as T;
use crate::editor::markdown;

#[derive(IntoElement, Clone)]
pub(crate) struct AgentMarkdown {
    /// id 基串（含主题名）；mermaid 拆段后逐段追加 `#m{ix}`
    id_str: SharedString,
    text: SharedString,
    /// 文本还在流式增长：未闭合的 mermaid 围栏只显源码（见 [`AgentMarkdown::live`]）
    live: bool,
}

impl AgentMarkdown {
    /// `id` 须在位置上**稳定**（消息序号 + 块序号，不含文本哈希）：TextView
    /// 按 id 存解析树与选区，id 随文本变就等于每帧新建状态——流式追加会被
    /// 当成全新内容反复同步重解析，选区也留不住。同位换内容（会话切换 /
    /// 分支跳转）由 TextView 识别为「非追加变更」当帧同步重解析，不会先画
    /// 旧内容（一期靠文本哈希规避的那个问题，现在由变更分类兜住）。
    ///
    /// 还必须带主题名（issue#4）：gpui-component CodeBlock 在解析期把
    /// highlight_theme 烘进逐 span 样式，id 不含主题时文本不变就不重
    /// 解析——浅色主题下渲染过的消息切到暗主题后，代码块永远停在浅色
    /// 语法盘上（暗底配 #0433ff/#0000A2，即用户截图的难读色）。
    pub(crate) fn new(id: SharedString, text: impl Into<SharedString>) -> Self {
        // pi-web（micromark）口径的表格守卫：表格后面紧跟的无竖线行请出表格
        // （pi 的 subagent 完成文案里 `Structured result: {...}` 紧贴表末行，
        // 否则被 GFM 吞成缺格行、把第 2 列顶出视口），见 editor/markdown/
        // table_guard.rs。无命中时不拷贝（聊天区每帧都会重建元素）。
        let text: SharedString = text.into();
        let text = match markdown::table_guard::terminate_tables(&text) {
            std::borrow::Cow::Borrowed(_) => text,
            std::borrow::Cow::Owned(fixed) => SharedString::from(fixed),
        };
        Self {
            id_str: SharedString::from(format!(
                "{}#{}",
                id,
                crate::appearance::theme::theme_name()
            )),
            text,
            live: false,
        }
    }

    /// 标记流式增长中。唯一的差别是 mermaid：未闭合的围栏只显源码、不出图
    /// （pi-web MermaidBlock 与旧流式渲染器同款规则）——流式期源码每个
    /// delta 都在变，逐帧同步渲染 SVG 是热路径重活，且半截图没有意义；
    /// 闭栏即源码定稿，当场出图。
    pub(crate) fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }
}

impl RenderOnce for AgentMarkdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = T();
        // mermaid 拆段：TextView 不识 ```mermaid，顶层围栏抽出来走自家
        // SVG 管线（mermaid.rs）；单普通段（常态）走原路径，id 语义不变。
        let segments = markdown::render::mermaid::split_mermaid_segments(&self.text);
        if segments.len() == 1 && segments[0].source.is_none() {
            return self
                .text_view(self.id_str.clone(), self.text.clone(), window, cx)
                .into_any_element();
        }
        let mut col = div().w_full().flex().flex_col();
        for (ix, seg) in segments.iter().enumerate() {
            if let Some(source) = seg.source.as_ref().filter(|_| seg.closed || !self.live) {
                if let Some(el) = markdown::render::mermaid::diagram_element(source, t.dark) {
                    col = col.child(el);
                    continue;
                }
                // 图渲染失败：该段原文照旧 TextView（落成码块）
            }
            let id = SharedString::from(format!("{}#m{}", self.id_str, ix));
            col = col.child(self.text_view(id, SharedString::from(seg.text.clone()), window, cx));
        }
        col.into_any_element()
    }
}

impl AgentMarkdown {
    /// `id` 必须逐段唯一（use_keyed_state 按全局 id 存解析树）。
    fn text_view(
        &self,
        id: SharedString,
        text: SharedString,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        div()
            .w_full()
            // 正文样式对齐自研渲染器：会话字体/字号、1.5 行高（gpui 0.2.2
            // StyledText 排版取容器继承链，字号/族必须挂容器）
            .font_family(crate::appearance::session_font().family)
            .text_size(crate::appearance::sess_size(0.))
            .line_height(relative(1.5))
            .text_color(rgb(T().text))
            .child(
                TextView::markdown(ElementId::from(id), text, window, cx)
                    .selectable()
                    .style(text_view_style(cx)),
            )
            .into_any_element()
    }
}

/// PF 主题 → TextViewStyle：标题梯度抄 markdown::size_for_level（pi-web
/// em 档，相对 14px 基准的绝对差），代码块底色 = Preview 文档代码块同款
/// `md_code_bg`（Obsidian `--code-background`；原 pi-web 口径
/// mix(t.bg, t.bg_panel, 0.92) 已弃），高亮盘用已随 sync_gpui_tokens 映射的
/// gpui-component Theme（选区色/前景色组件内自取，无需在此传）。
fn text_view_style(cx: &App) -> gpui_component::text::TextViewStyle {
    let t = T();
    // Styled 方法是 move 链式（self -> Self），只能整体一条链不能逐语句调
    // 边框对齐 pi-web .markdown-code-block（1px var(--border) + 圆角）；
    // 语言栏/行号仍是 vendor 级活（pi-flash-lamn 二期），此处先补框
    let code_block = gpui::StyleRefinement::default()
        .bg(gpui::rgb(crate::appearance::theme::md_code_bg(t)))
        .border_1()
        .border_color(rgb(t.border))
        .rounded(px(7.))
        .font_family(markdown::MONO_FAMILY)
        .text_size(crate::appearance::sess_size(-1.));
    gpui_component::text::TextViewStyle {
        // 块间距：自研渲染器正文块 CSS 规格 8px（root 16px 下 0.5rem）
        paragraph_gap: gpui::rems(0.5),
        heading_base_font_size: crate::appearance::sess_size(0.),
        heading_font_size: Some(std::sync::Arc::new(|level, base| {
            let delta = match level {
                1 => 14. * 0.16,
                2 => 14. * 0.08,
                3 => -14. * 0.02,
                _ => 0.,
            };
            px(f32::from(base) + delta)
        })),
        highlight_theme: cx.theme().highlight_theme.clone(),
        code_block,
        is_dark: t.dark,
        // 右上角复制钮：与 Preview 文档代码块同一份配方（markdown::code_copy_button），
        // vendor CodeBlock 把它作为最后一个子元素挂进 relative 外壳。闭包在
        // render 期逐帧调用、内部读 T()，主题切换即时生效；id 种子 = 节点指针
        //（vendor 给的逐块唯一键）。复制内容去尾换行，与 Preview 同口径
        code_block_chrome: Some(std::sync::Arc::new(|chrome| {
            markdown::code_copy_button(
                ElementId::named_usize("code-copy", chrome.key),
                chrome.code.trim_end_matches('\n'),
                T(),
            )
            .into_any_element()
        })),
        // ks7w 新钩子：会话路径不用，None = vendor 原硬编码（强调映射 /
        // 标题下边距 rems(0.3)）不变
        mark_highlight: None,
        heading_margin_bottom: None,
    }
}

/// 纯文本可划选块：TextView 纯文本模式，原文逐字显示（保留换行、不解析
/// 标记）。字体/字号/行高/颜色全部由外层容器继承——替换裸 `div().child(text)`
/// 时外层样式原样保留，观感不变，只多了划选。
#[derive(IntoElement, Clone)]
pub(crate) struct SelectableText {
    id: SharedString,
    text: SharedString,
}

impl SelectableText {
    /// `id` 须在位置上稳定（见 [`AgentMarkdown::new`]）：流式增长的文本块
    /// （思考、工具参数）靠稳定 id 走追加路径，不全量重建状态。
    pub(crate) fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
        }
    }
}

impl RenderOnce for SelectableText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .w_full()
            .min_w_0()
            .child(TextView::plain(ElementId::from(self.id), self.text, window, cx).selectable())
    }
}

#[cfg(test)]
mod code_copy_tests {
    //! 会话代码块复制钮的回归锁（pi-flash-lamn 二期①，2026-12-24）。
    //!
    //! vendor CodeBlock 经 `TextViewStyle::code_block_chrome` 钩子把宿主元素
    //! 作为**最后一个**子元素挂进代码块。本测走真实链路（AgentMarkdown →
    //! text_view_style → markdown::code_copy_button），锁四件事：
    //! ① 钮在代码块右上角（top SP3 / right SP4），行为 BlockMouseExceptScroll；
    //! ② 钮面处 TextView 的 hitbox 不在 hover 链——起选守卫拒绝，点复制不起选；
    //! ③ 点钮 → 剪贴板 = 代码全文（去尾换行，与 Preview 同口径）；
    //! ④ 代码体照常可划选（钮没误挡正文）。
    use super::*;
    use gpui::{
        Context, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        ParentElement, Render, TestAppContext, VisualTestContext, point,
    };
    use gpui_component::text::take_last_selected_text;

    const WIDTH: f32 = 300.;
    const LINE2: &str = "let bb = 22;";
    /// 围栏原文（带尾换行，mdast code 节点的 value 形状）
    const CODE: &str = "let a = 1;\nlet bb = 22;\n";
    /// 复制钮边长 = 图标 SM + 内边距 SP2 ×2
    const BTN: f32 = crate::ui::tokens::icon::SM + 2. * crate::ui::tokens::space::SP2;

    struct Probe {
        text: SharedString,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(WIDTH))
                .child(AgentMarkdown::new("probe".into(), self.text.clone()))
        }
    }

    /// 测试平台的窗口不会在 notify 后自动重绘，每次状态变化后都要显式重画
    fn paint(window: &mut VisualTestContext) {
        window.update(|window, cx| window.draw(cx).clear());
        window.run_until_parked();
    }

    fn pt(p: (f32, f32)) -> gpui::Point<gpui::Pixels> {
        point(px(p.0), px(p.1))
    }

    /// 复制钮中心（块右上角内缩 SP4 / SP3）
    fn btn_center() -> (f32, f32) {
        (
            WIDTH - crate::ui::tokens::space::SP4 - BTN / 2.,
            crate::ui::tokens::space::SP3 + BTN / 2.,
        )
    }

    fn mouse_down(window: &mut VisualTestContext, p: (f32, f32)) {
        window.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: pt(p),
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        });
    }

    fn drag(window: &mut VisualTestContext, from: (f32, f32), to: (f32, f32)) -> Option<String> {
        paint(window);
        mouse_down(window, from);
        paint(window);
        window.simulate_event(MouseMoveEvent {
            position: pt(to),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        });
        window.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: pt(to),
            modifiers: Modifiers::default(),
            click_count: 1,
        });
        // 松开后重画才结算各文本块的选区
        paint(window);
        window.update(|_, cx| take_last_selected_text(cx))
    }

    /// 开窗并画两帧
    fn open<'a>(cx: &'a mut TestAppContext) -> &'a mut VisualTestContext {
        cx.update(|cx| gpui_component::init(cx));
        let text = format!("```rust\n{CODE}```");
        let (_, window) = cx.add_window_view(move |_, _| Probe { text: text.into() });
        paint(window);
        paint(window);
        window
    }

    /// 链里复制钮的下标：唯一 BlockMouseExceptScroll 且盖住该点的 hitbox
    fn btn_ix(
        chain: &[(gpui::Bounds<gpui::Pixels>, gpui::HitboxBehavior, bool)],
        p: (f32, f32),
    ) -> usize {
        chain
            .iter()
            .position(|(b, behavior, _)| {
                *behavior == gpui::HitboxBehavior::BlockMouseExceptScroll && b.contains(&pt(p))
            })
            .unwrap_or_else(|| panic!("复制钮 hitbox 应挡在 {p:?}: {chain:#?}"))
    }

    /// `p` 处 hit-test 链：(hitbox 盒, 行为, 是否在 hover 链里)，按绘制顺序。
    fn chain_at(
        window: &mut VisualTestContext,
        p: (f32, f32),
    ) -> Vec<(gpui::Bounds<gpui::Pixels>, gpui::HitboxBehavior, bool)> {
        window.update(|w, _| {
            w.debug_hit_test_chain(pt(p))
                .into_iter()
                .map(|(_, b, _, behavior, hovered)| (b, behavior, hovered))
                .collect()
        })
    }

    #[gpui::test]
    fn copy_button_top_right_and_shields_textview(cx: &mut TestAppContext) {
        let window = open(cx);
        let c = btn_center();
        let chain = chain_at(window, c);
        let ix = btn_ix(&chain, c);
        let (b, _, hovered) = &chain[ix];
        assert!(hovered, "复制钮自己应在 hover 链里: {chain:#?}");
        // 代码体 hitbox：钮位处不含钮，取钮右下方一点、含该点的最后一个
        // Normal hitbox（绘制序最后一个 = 最内层 = Inline）
        let body_pt = (50., 40.);
        let inline = chain_at(window, body_pt)
            .iter()
            .rev()
            .find(|(b, behavior, _)| {
                *behavior == gpui::HitboxBehavior::Normal && b.contains(&pt(body_pt))
            })
            .map(|(b, _, _)| *b)
            .unwrap_or_else(|| panic!("应有代码体 hitbox"));
        // 绝对定位相对代码块内边距盒（1px 边框内）：钮右缘 = 内盒右缘 - SP4，
        // 钮顶 = 内盒顶 + SP3；内盒右/顶 = inline 右缘 + p_3 / inline 顶 - p_3
        let near = |a: gpui::Pixels, want: f32| (f32::from(a) - want).abs() < 0.51;
        assert!(
            near(
                b.right() + px(crate::ui::tokens::space::SP4),
                f32::from(inline.right()) + 12.
            ),
            "钮右缘 = 代码块内盒右缘 - SP4: 钮{b:?} 体{inline:?}"
        );
        assert!(
            near(
                b.top() - px(crate::ui::tokens::space::SP3),
                f32::from(inline.top()) - 12.
            ),
            "钮顶 = 代码块内盒顶 + SP3: 钮{b:?} 体{inline:?}"
        );
        assert!(
            near(b.size.width, BTN) && near(b.size.height, BTN),
            "钮边长: {b:?}"
        );
        // ② 钮身后的 hitbox（代码体 Inline / TextView 自身）在该点都不得 hovered
        for (b, _, hovered) in &chain[..ix] {
            if b.contains(&pt(c)) {
                assert!(!hovered, "钮身后的 hitbox 不得 hovered: {b:?}");
            }
        }
    }

    #[gpui::test]
    fn click_copies_code_without_starting_selection(cx: &mut TestAppContext) {
        let window = open(cx);
        window.update(|_, cx| assert!(cx.read_from_clipboard().is_none()));
        // 点钮，并顺手拖到代码体：若 TextView 起了选，这一拖会划出文字
        drag(window, btn_center(), (40., 60.));
        let copied = window.update(|_, cx| cx.read_from_clipboard().and_then(|i| i.text()));
        assert_eq!(copied.as_deref(), Some(CODE.trim_end_matches('\n')));
        let selected = window.update(|_, cx| take_last_selected_text(cx));
        assert!(selected.is_none(), "点复制钮不得起选: {selected:?}");
    }

    #[gpui::test]
    fn code_body_still_selectable(cx: &mut TestAppContext) {
        let window = open(cx);
        // 代码体 Inline 的 hitbox：含探测点的最后一个 Normal hitbox
        //（绘制序最后一个 = 最内层）
        let probe = (WIDTH / 2., 40.);
        let (body, _, _) = *chain_at(window, probe)
            .iter()
            .rev()
            .find(|(b, behavior, _)| {
                *behavior == gpui::HitboxBehavior::Normal && b.contains(&pt(probe))
            })
            .unwrap_or_else(|| panic!("应有代码体 hitbox"));
        // 第二行中线：钮只占首行右上角（y ∈ [6, 28]），第二行完全在钮下方
        let lh = f32::from(body.size.height) / 2.;
        let y = f32::from(body.top()) + lh * 1.5;
        let sel = drag(window, (16., y), (WIDTH - 40., y))
            .unwrap_or_else(|| panic!("代码体应可划选（y={y}）"));
        assert!(LINE2.contains(&sel), "选到的应是第二行代码: {sel:?}");
        assert!(sel.len() >= 4, "应划到一段文字而非单字符: {sel:?}");
    }
}
