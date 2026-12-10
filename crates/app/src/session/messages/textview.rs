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
/// em 档，相对 14px 基准的绝对差），代码块底色抄 render_code_block 的
/// mix(t.bg, t.bg_panel, 0.92)，高亮盘用已随 sync_gpui_tokens 映射的
/// gpui-component Theme（选区色/前景色组件内自取，无需在此传）。
fn text_view_style(cx: &App) -> gpui_component::text::TextViewStyle {
    let t = T();
    // Styled 方法是 move 链式（self -> Self），只能整体一条链不能逐语句调
    // 边框对齐 pi-web .markdown-code-block（1px var(--border) + 圆角）——
    // 语言栏/复制/行号是 vendor 级活（pi-flash-lamn 二期），此处先补框
    let code_block = gpui::StyleRefinement::default()
        .bg(gpui::rgb(crate::appearance::theme::mix_rgb(
            t.bg, t.bg_panel, 0.92,
        )))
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
