//! 文档预览模式（doc mode）：DOC_MODE/IMG_BASE 开关、wiki 图片展开、
//! 文档渲染入口（render_doc_item/render_preview_body）与活动装饰同步。

use super::runs::{highlight, runs_to_md};
use super::*;
use crate::appearance::theme::Theme;
use gpui::{AnyElement, InteractiveElement, IntoElement, StatefulInteractiveElement, div, px, rgb};
use gpui_component::ActiveTheme;
use std::path::PathBuf;

/// 预览区 click（进源码）与拖拽手势的分界：down→up 位移不超过
/// [`CLICK_MAX_DRAG`] 算 genuine click，超过算拖拽。与 gpui div.rs
/// DRAG_THRESHOLD(2.) 同量级，取 4 宽松一点防手抖误判。路径形行内
/// code 盒（code_block.rs）共用同一条界。
const CLICK_MAX_DRAG: f32 = 4.0;

pub(super) fn click_within_drag(
    down: gpui::Point<gpui::Pixels>,
    up: gpui::Point<gpui::Pixels>,
) -> bool {
    let dx = f32::from(up.x) - f32::from(down.x);
    let dy = f32::from(up.y) - f32::from(down.y);
    dx * dx + dy * dy <= CLICK_MAX_DRAG * CLICK_MAX_DRAG
}

// 线程本地：doc 解析/渲染全在 UI 线程同步进行。全局 AtomicBool 下并行测试
// 会互相翻转（一个测试的 set(false) 撞掉另一个正在渲染的 doc_mode），
// 造成列表/表格偶发回退不可选。
thread_local! {
    static DOC_MODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn doc_mode() -> bool {
    DOC_MODE.with(|m| m.get())
}

pub(super) fn set_doc_mode(on: bool) {
    DOC_MODE.with(|m| m.set(on));
}

static IMG_BASE: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

fn img_base() -> Option<std::path::PathBuf> {
    IMG_BASE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// 相对图片路径解析（025 P1）：md 目录直查 → md 同级 `assets/` 直层 →
/// `assets/<子目录>/`同名匹配（Obsidian 归档结构 assets/文章名/file.png，
/// wiki 引用多为裸文件名）→ 都找不到回退原路径（占位）。
pub(super) fn resolve_relative_image(url: &std::path::Path) -> std::path::PathBuf {
    let Some(base) = img_base() else {
        return url.to_path_buf();
    };
    let direct = base.join(url);
    if direct.exists() {
        return direct;
    }
    let assets = base.join("assets");
    if let Ok(rd) = std::fs::read_dir(&assets) {
        let flat = assets.join(url);
        if flat.exists() {
            return flat;
        }
        let Some(name) = url.file_name() else {
            return url.to_path_buf();
        };
        for e in rd.flatten() {
            let cand = e.path().join(name);
            if cand.is_file() {
                return cand;
            }
        }
    }
    url.to_path_buf()
}

/// 文档模式标题字号 = Obsidian 默认主题标题阶梯（--h1-size..--h6-size，
/// 本机 obsidian.asar 提取：1.802/1.602/1.424/1.266/1.125/1.0em；原
/// Zed/GitHub 尺度 2.05/1.5/1.26/1.1/1.0 层次感不足且 h1 过大致孤字换行）。
pub(super) fn doc_size_for_level(level: u8, base: f32) -> f32 {
    match level {
        1 => base * 1.802,
        2 => base * 1.602,
        3 => base * 1.424,
        4 => base * 1.266,
        5 => base * 1.125,
        _ => base,
    }
}

// ---------------------------------------------------------------------------
// doc 模式纯文本块 → vendor TextView 划选（pi-flash-ks7w）：段落/标题/列表
// 文本复用会话消息的同款链路（TextView::markdown().selectable()，选区几何
// 与鼠标管线都在 vendor 补丁里），划选、Ctrl+C（chat 根 take_last_selected_text
// 兑底）、链接点击（main.rs 全局 handler）全部现成。公式、行内 code、代码块、
// mermaid 等特殊块保留自研渲染，观感不变。
//
// ks7w 二期：所有 doc 预览块挂同一 `selection_scope`（见 [`DOC_SELECTION_SCOPE`]）
// ——vendor 侧按窗口坐标几何跨 TextView 共一条选区，列表跨条目、段落跨块、
// 表格跨单元格都能拖选，Ctrl+C 合并成员文本（doc.rs 上文注释同款）。
// ---------------------------------------------------------------------------

/// doc 预览划选作用域 id（ks7w 二期）：段落/标题/列表项/表格单元格的
/// TextView 全挂这一个 scope（PF 内容区同时只显示一个编辑器 tab，无需按
/// 文件区分）。
pub(crate) const DOC_SELECTION_SCOPE: &str = "md-doc-preview";

thread_local! {
    /// DocSelectableText 的 id 序数作用域：每文档块（虚拟化 list 条目）重置，
    /// 同条目内嵌套引用/列表/表格单元格递归续用自增。use_keyed_state 按全局
    /// id 存解析树，id 必须位置稳定——内容哈希不行（两段相同文本会共享同一
    /// state，划选串扰），用「文档块序号 + 条目内自增」（同 blocks.rs
    /// md_table_scope）。块内序数拼到 base 后面（`ix * SEL_STRIDE + k`）：
    /// 表格一个块会占多个 id（ks7w 二期每格一个 TextView），直接拿 ix 当
    /// 起点会与下一块的 id 撞车（共享同一个 TextViewState）。
    static SEL_SCOPE: std::cell::Cell<(usize, usize)> = std::cell::Cell::new((0, 0));
}

/// 每块最多 DocSelectableText 数（大于任何实际块：表格单元格计数远小于此；
/// 防撞阀）。
const SEL_STRIDE: usize = 1024;

/// 进入划选块 id 作用域：`base_ix` = 文档块序号（虚拟化列表传块序号）。
fn md_sel_scope(base_ix: usize) {
    SEL_SCOPE.with(|c| c.set((base_ix, 0)));
}

fn md_sel_next() -> usize {
    SEL_SCOPE.with(|c| {
        let (base, k) = c.get();
        c.set((base, k + 1));
        base * SEL_STRIDE + k
    })
}

/// doc 模式纯文本块：runs 序列化回 md（[`runs_to_md`]）后交给 vendor
/// TextView 划选。字号/行高/字重/颜色/字族全部挂在容器 div 上（gpui 0.2.2
/// 的排版取容器继承链，与自研 sized_text/base_style 同规）。构造返回 None
/// （空段）时调用方回退自研渲染。
#[derive(gpui::IntoElement, Clone)]
pub(crate) struct DocSelectableText {
    seq: usize,
    md: gpui::SharedString,
    size: f32,
    line_h: f32,
    weight: FontWeight,
    color: u32,
    family: gpui::SharedString,
    /// 块级成员占满容器宽（段落/标题/表格格）；行内富段碎片按内容宽
    /// （`max_w_full`），否则每个碎片都会独占一行。
    block_width: bool,
    /// 同 scope 同视觉行合并时是否补空格（表格格 true，行内碎片 false）。
    join_space: bool,
    /// true → `TextView::plain`（行内 code 原样文本，不二次解析 markdown）。
    plain: bool,
    /// 套自研行内 code 盒外观（圆角底/描边/padding + mono 字体）。
    code_box: bool,
    /// 路径形 code 的可点击目标（点击开文件 tab，沿用 inline_code_box）。
    click_path: Option<String>,
}

impl DocSelectableText {
    fn base(md: String, size: f32, line_h: f32, weight: FontWeight, color: u32) -> Self {
        let spec = active_md_spec();
        Self {
            seq: md_sel_next(),
            md: md.into(),
            size,
            line_h,
            weight,
            color,
            family: spec.family.into(),
            block_width: true,
            join_space: false,
            plain: false,
            code_box: false,
            click_path: None,
        }
    }

    /// 段落/列表项正文：md = 序列化 runs，size = 规格字号（BASE 档），
    /// 行距 = --line-height-normal 1.5（同自研分支）。
    pub(crate) fn paragraph(runs: &[Run], color: u32) -> Option<Self> {
        Self::build(
            runs_to_md(runs),
            active_md_spec().size,
            1.5,
            FontWeight::NORMAL,
            color,
        )
    }

    /// 标题：md = `#`×level + 序列化 runs。行内 code 可喂（vendor code span
    /// 底色高亮 = 自研「标题内 code 兖底」同规）；Math/DisplayMath 必须留在
    /// 自研路径（调用方判定）。size/行高/字重由 render_block 标题分支按
    /// Obsidian 阶梯传入。
    pub(crate) fn heading(
        level: u8,
        runs: &[Run],
        size: f32,
        line_h: f32,
        weight: FontWeight,
        color: u32,
    ) -> Option<Self> {
        let mut md = String::new();
        for _ in 0..level {
            md.push('#');
        }
        md.push(' ');
        md.push_str(&runs_to_md(runs));
        Self::build(md, size, line_h, weight, color)
    }

    /// 表格单元格（ks7w 二期）：字号/字重/颜色沿用 render_table 原口径
    ///（表头 spec.size + SEMIBOLD、正文 spec.size-1 + NORMAL）。含公式
    /// （Math/DisplayMath）也走可选：公式 run 由 runs_to_md 按普通文本
    /// 序列化（$0/$0 这类货币误判公式显示与拷贝一致）；同表同行成员
    /// 拷贝时以空格连接。
    pub(crate) fn table_cell(
        runs: &[Run],
        size: f32,
        line_h: f32,
        weight: FontWeight,
        color: u32,
    ) -> Option<Self> {
        let mut el = Self::build(runs_to_md(runs), size, line_h, weight, color)?;
        el.join_space = true;
        Some(el)
    }

    /// 行内富段（含 code 的段落）的文本碎片：`max_w_full` 不独占行，与
    /// 自研 code 盒/公式图一起 flex_wrap；碎片间无补空格（原有空白已在
    /// 文本里），选区仍走同一 scope。
    pub(crate) fn rich_chunk(runs: &[Run], color: u32) -> Option<Self> {
        let mut el = Self::build(
            encode_edge_spaces(&runs_to_md(runs)),
            active_md_spec().size,
            1.5,
            FontWeight::NORMAL,
            color,
        )?;
        el.block_width = false;
        Some(el)
    }

    /// 行内 code 盒（ks7w 三期）：外观沿用自研 inline_code_box（mono 字体/
    /// 圆角底/描边/padding/路径可点），文本层换 plain TextView 可划选可拷贝。
    pub(crate) fn inline_code(text: &str, t: &Theme) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        let spec = active_md_spec();
        let mut el = Self::base(
            text.to_string(),
            spec.size - 1.12,
            1.5,
            FontWeight::NORMAL,
            t.text,
        );
        el.family = MONO_FAMILY.into();
        el.block_width = false;
        el.plain = true;
        el.code_box = true;
        el.click_path = as_file_path(text);
        Some(el)
    }

    fn build(md: String, size: f32, line_h: f32, weight: FontWeight, color: u32) -> Option<Self> {
        if md.trim().is_empty() {
            return None;
        }
        Some(Self::base(md, size, line_h, weight, color))
    }
}

impl gpui::RenderOnce for DocSelectableText {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let spec = active_md_spec();
        let t = crate::appearance::theme::theme();
        let mut outer = div()
            // 测试探针（仅 test-support 生效，生产 noop）：debug_bounds 定位
            .debug_selector(|| format!("md-sel-{}", self.seq))
            .min_w(px(0.));
        outer = if self.block_width {
            outer.w_full()
        } else {
            outer.max_w_full()
        };
        outer = outer
            .font_family(self.family)
            .text_size(px(self.size))
            .line_height(relative(self.line_h))
            .font_weight(self.weight)
            .text_color(rgb(self.color));
        if self.code_box {
            outer = outer
                .rounded(px(5.))
                .bg(rgba(t.bg_subtle))
                .border_1()
                .border_color(gpui::rgba((t.border << 8) | 0xb3))
                .px(px(5.))
                .py(px(1.));
        }
        let tv = if self.plain {
            gpui_component::text::TextView::plain(
                gpui::ElementId::named_usize("md-sel", self.seq),
                self.md,
                window,
                cx,
            )
        } else {
            gpui_component::text::TextView::markdown(
                gpui::ElementId::named_usize("md-sel", self.seq),
                self.md,
                window,
                cx,
            )
        };
        let child = tv
            .selectable()
            .selection_scope(DOC_SELECTION_SCOPE)
            .selection_join_space(self.join_space)
            .style(doc_text_view_style(cx));
        if let Some(path) = self.click_path {
            let target = md_target();
            let accent = t.accent;
            let mut hasher = std::hash::DefaultHasher::new();
            use std::hash::{Hash, Hasher};
            hasher.write(path.as_bytes());
            return outer
                .id(gpui::ElementId::named_usize(
                    "md-code-path",
                    hasher.finish() as usize,
                ))
                .cursor_pointer()
                .hover(move |s| s.text_color(rgb(accent)))
                .on_click(move |ev, _, cx| {
                    let gpui::ClickEvent::Mouse(m) = ev else {
                        return;
                    };
                    if !click_within_drag(m.down.position, m.up.position) {
                        return;
                    }
                    cx.stop_propagation();
                    open_path_with(target.clone(), path.clone(), cx);
                })
                .child(child)
                .into_any_element();
        }
        outer.child(child).into_any_element()
    }
}

/// 行内富段碎片是独立解析的 markdown：CommonMark 会剥掉行首/行尾普通空格
/// （及把两个行末空格当硬换行），而碎片边界上的空白（如行内 code 两侧）
/// 正是原段落文本的一部分。把每行首尾 ASCII 空格编码成数值字符引用
/// `&#32;`：vendor 的 markdown crate 会解码回普通空格，显示/拷贝不失真。
fn encode_edge_spaces(md: &str) -> String {
    let mut out = String::new();
    for (i, line) in md.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let body = line.trim_start_matches(' ');
        let lead = line.len() - body.len();
        let core = body.trim_end_matches(' ');
        let trail = body.len() - core.len();
        for _ in 0..lead {
            out.push_str("&#32;");
        }
        out.push_str(core);
        for _ in 0..trail {
            out.push_str("&#32;");
        }
    }
    out
}

/// doc 预览的 TextViewStyle：标题阶梯走 heading_font_size 闭包、块间距全在
/// 外层条目的外边距模型（paragraph_gap/heading_margin_bottom 归零）；行内
/// 强调样式复用自研 runs::highlight 同款映射（消除 vendor 硬编码 bold/em
/// 与 pi-web 规格的漂移），真链接色、code 路径检测仍由 vendor 分支接管。
/// 优先级对齐自研解析器：Code 事件直接落 run（压掉样式栈）→ Strike 推栈
/// 覆盖基样式 → Strong/Emphasis 组合。
fn doc_text_view_style(cx: &gpui::App) -> gpui_component::text::TextViewStyle {
    let t = crate::appearance::theme::theme();
    gpui_component::text::TextViewStyle {
        paragraph_gap: gpui::rems(0.),
        heading_base_font_size: px(active_md_spec().size),
        heading_font_size: Some(std::sync::Arc::new(|level, base| {
            px(doc_size_for_level(level, f32::from(base)))
        })),
        highlight_theme: cx.theme().highlight_theme.clone(),
        code_block: gpui::StyleRefinement::default(),
        is_dark: t.dark,
        code_block_chrome: None,
        mark_highlight: Some(std::sync::Arc::new(
            move |m: &gpui_component::text::TextMark, _cx| {
                let style = if m.code {
                    Style::Code
                } else if m.strikethrough {
                    Style::Strike
                } else if m.bold && m.italic {
                    Style::BoldItalic
                } else if m.bold {
                    Style::Bold
                } else if m.italic {
                    Style::Italic
                } else {
                    // 真链接的色/下划线由 vendor link 块覆盖，基样式给默认
                    Style::Normal
                };
                highlight(style, &t).unwrap_or_default()
            },
        )),
        heading_margin_bottom: Some(gpui::rems(0.)),
    }
}

/// HTML 块的文档模式兜底（html.rs 块级解析对「<p><img></p>+裸文本」这类
/// 连排块会整段丢失——README 头部即此形态）：提取全部 <img> 为图片块，
/// 剩余标签剥掉、内文保留为段落。
pub(super) fn html_block_doc(h: &str) -> Vec<MdBlock> {
    fn attr(tag: &str, name: &str) -> Option<String> {
        let lower = tag.to_ascii_lowercase();
        let key = format!("{name}=");
        let i = lower.find(&key)?;
        let rest = &tag[i + key.len()..];
        let quote = rest.chars().next()?;
        let val = if quote == '"' || quote == '\'' {
            let end = rest[1..].find(quote)? + 1;
            &rest[1..end]
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            &rest[..end]
        };
        Some(val.to_string())
    }
    let mut out = Vec::new();
    let mut rest = h;
    while let Some(pos) = rest.find("<img") {
        let Some(end) = rest[pos..].find('>') else {
            break;
        };
        let tag = &rest[pos..=pos + end];
        if let Some(url) = attr(tag, "src") {
            let width = attr(tag, "width")
                .map(|w| w.trim().trim_end_matches("px").trim().to_string())
                .and_then(|w| w.parse::<f32>().ok());
            out.push(MdBlock::Image {
                url,
                width,
                alt: Vec::new(),
                seq: 0,
            });
        }
        rest = &rest[pos + end + 1..];
    }
    // 剥标签留内文
    let mut text = String::new();
    let mut in_tag = false;
    for ch in h.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text = text
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if !text.is_empty() {
        out.push(MdBlock::Paragraph {
            runs: vec![Run {
                text,
                style: Style::Normal,
                url: None,
            }],
        });
    }
    out
}

/// 文档预览虚拟化（抄 zed thread_view 的 list 架构，v60）：文件预览不再
/// 一次性构建整棵元素树（progress.md 784 块全量构建 ≈ 30ms/帧，滚动必
/// 卡），改由 ListState 每帧只建可视条目。条目 = 单个 md 块（zed 的
/// MarkdownElement 同样按块出元素、块自带 margins）。两步交给调用方接
/// gpui::list：
/// - [`doc_blocks`]：解析（LRU 缓存）+ 取块数当 item_count；
/// - [`render_doc_item`]：list 条目闭包，懒渲染第 ix 块。
pub fn doc_blocks(src: &str) -> std::rc::Rc<Vec<MdBlock>> {
    // 025 P1：Obsidian wiki 图片 `![[file.png]]` → 标准 `![](file.png)`。
    // pulldown-cmark 不认 wiki 语法（Obsidian 迁移库大量存在）；在解析
    // 前统一展开（fence 代码块内不碰，纯 `[[wiki链接]]` 不碰）。
    let expanded = expand_wiki_images(src);
    set_doc_mode(true);
    let blocks = cached_blocks(&expanded, true);
    set_doc_mode(false);
    blocks
}

/// list 条目渲染。doc_mode/字体规格/img 基准在条目内自设——list 条目
/// 懒渲染发生在调用方 render 函数返回之后，不能依赖外层的 set/reset 窗口。
pub fn render_doc_item(
    blocks: &std::rc::Rc<Vec<MdBlock>>,
    ix: usize,
    base_dir: Option<&std::path::Path>,
) -> AnyElement {
    let mut spec = crate::appearance::file_font();
    // 预览 = 源码字号 +1（用户拍板）：保持「预览比源码略大一档」的阅读感，
    // 但不再隐式乘 1.15（与文件字体设置值脱钩且双份放大，15px 档被放
    // 大到 17px，用户反馈预览字号偏大）
    spec.size += 1.;
    set_md_spec(spec);
    set_doc_mode(true);
    *IMG_BASE.lock().unwrap_or_else(|e| e.into_inner()) = base_dir.map(|p| p.to_path_buf());
    // pi-flash patch: 表格滚动容器 id 作用域——base = 块文档序号（虚拟化
    // 列表逐块建作用域，id 跟随文档位置跨帧稳定）；嵌套表（引用块内）
    // 计数续走 ix+1…
    super::blocks::md_table_scope(ix);
    // 划选块 id 作用域（pi-flash-ks7w）：base = 块文档序号，同 md_table_scope
    md_sel_scope(ix);
    let el = render_doc_item_inner(blocks, ix, crate::appearance::theme::theme());
    super::blocks::md_table_scope_clear();
    set_doc_mode(false);
    el
}

fn render_doc_item_inner(blocks: &[MdBlock], ix: usize, t: &Theme) -> AnyElement {
    let Some(b) = blocks.get(ix) else {
        return div().into_any_element();
    };
    // 本块的 mb 不在这里落：非末块由下一条目的 top 取用，末块弃用
    // （文档 pb(40) 兜底）——与整树版"末块 mb 无人消费"一致
    let mt = doc_block_margins(b).0;
    let first = ix == 0;
    let last = ix + 1 == blocks.len();
    // 块间距 = max(前块 mb, 本块 mt)——整树版 render_blocks 的合并规则，
    // 但虚拟化后没有"上一条目的已渲染 margin"可折算，改按块数据自洽：
    // 每条目自己算 pt（前块 margins 可查），mb 只喂给下一条目、自身不落。
    // li→li 之间是列表容器 gap 3px；首条目额外吃文档 pt(26)；末条目弃
    // mb、文档 pb(40) 兜底（全部与整树版逐像素同规）
    let top = if first {
        26. + mt
    } else if matches!(blocks[ix - 1], MdBlock::ListItem { .. })
        && matches!(b, MdBlock::ListItem { .. })
    {
        3.
    } else {
        doc_block_margins(&blocks[ix - 1]).1.max(mt)
    };
    div()
        .w_full()
        .flex()
        .pt(px(top))
        .when(last, |d| d.pb(px(40.)))
        // 宽度固化（用户拍板）：左右各 40px 固定 padding、内容占满中间，
        // 不再跟随 92/4/4 两侧留白带比例 + 会话内容宽度滑杆
        //（chat_content_width）——阅读列宽稳定，不受聊天面板设置拖拽
        .px(px(40.))
        .child(
            div()
                // flex 项自动最小尺寸 = min-content，gpui 文本在 MinContent
                // 下不折行（wrap_width = None，单行宽度）——min_w(0) 后段宽
                // = 容器宽，StyledText 拿到 definite 宽自然折行
                .min_w(px(0.))
                .flex_1()
                .child(render_block(b, 1, t, false, t.text)),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// 文件 md 预览（MarkdownKind::render_body 的 preview 态，自 view.rs 归位）
// ---------------------------------------------------------------------------

/// md 渲染预览面板：内容真值 = **缓冲区** + 块级虚拟化 + 滚动锚点恢复 +
/// 溢出滚动条（v60/v63-6 配方，注释保留原始依据）。
pub(crate) fn render_preview_body(
    chat: &mut crate::Chat,
    weak: &gpui::WeakEntity<crate::Chat>,
    path: &std::path::Path,
    cx: &mut gpui::Context<crate::Chat>,
) -> gpui::AnyElement {
    let t = crate::appearance::theme::theme();
    // 预览内容真值 = **缓冲区**（Zed 的 markdown preview 渲染 buffer 文本，
    // 不是磁盘文件）：有未保存修改（源码态改完切预览 / 冲突挂着 / 自动保存
    // 还没落地）时取编辑器值，否则用磁盘真值缓存（省一次 Rope 物化）。
    let content = match chat.ws.file_cache.get(path) {
        Some(ft) if ft.dirty => ft
            .editor
            .as_ref()
            .map(|e| e.read(cx).text().to_string())
            .unwrap_or_else(|| ft.content.clone()),
        Some(ft) => ft.content.clone(),
        None => String::new(),
    };
    // 图片相对路径解析基准：tab 路径可能来自消息文本（相对形态），
    // 统一按工作区 cwd 绝对化再取父目录，不依赖进程 cwd
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match chat.ws.cwd.clone() {
            // 相对路径按工作区绝对化（不依赖进程 cwd）
            Some(cwd) => cwd.join(path),
            // 无项目态没有基准：给必然读不到的路径 → 按图片缺失渲染
            None => PathBuf::from(std::path::MAIN_SEPARATOR.to_string()),
        }
    };
    // 块级虚拟化（抄 zed thread_view 的 list 架构，v60）：ListState 每
    // 帧只建可视块条目（progress.md 784 块全量构建 ≈ 30ms/帧，滚动必
    // 卡）。滚动条 = v63-6 配方：ListStateHandle 适配 gpui-component
    // Scrollbar，仅实际溢出时渲染，且必须是 list 容器的**兄弟**（同
    // 旧滚动层——作为子元素会被连带位移，滚动了滑块跟内容漂出视口）。
    let blocks = doc_blocks(&content);
    if chat.ws.md_preview_list_path.as_deref() != Some(path) {
        chat.ws.md_preview_list.reset(blocks.len());
        chat.ws.md_preview_list_path = Some(path.to_path_buf());
    } else if chat.ws.md_preview_list.item_count() != blocks.len() {
        // 块数变了（外部改动/编辑动了段落结构）也不能跳回顶部：记下
        // 当前阅读锚点（条目 + 条目内偏移），重建后原样恢复（Zed 的
        // preview 由 buffer anchor 驱动，滚动位跨 reload 不掉）。
        let anchor = chat.ws.md_preview_list.logical_scroll_top();
        chat.ws.md_preview_list.reset(blocks.len());
        chat.ws.md_preview_list.scroll_to(gpui::ListOffset {
            item_ix: anchor.item_ix.min(blocks.len().saturating_sub(1)),
            offset_in_item: anchor.offset_in_item,
        });
    }
    let base = abs.parent().map(|p| p.to_path_buf());
    let blocks_for_list = blocks.clone();
    let weak_preview = weak.clone();
    div()
        .id("md-preview")
        .relative()
        // 082 三期：预览容器可聚焦（被动只读视图，持焦只为了键盘滚动，
        // 无输入副作用）——逐帧仲裁在 File+预览态把焦点交给它，↑/↓/翻页
        // 键不再死角；Ctrl+←/→ 是无上下文壳层绑定，仍优先切 tab
        .track_focus(&chat.ws.md_preview_focus)
        .key_context("MdPreview")
        // ks7w 二期：预览划选后右键 → 「复制」菜单（复用消息内容区
        // msg_menu_layer，复制走 take_last_selected_text 的 scope 合并）。
        // 仅当有选区时弹出，无选区右键不弹空菜单。TextView 的 scope
        // mouse-down 只看左键，右键不会清掉既有划选。
        .on_mouse_down(gpui::MouseButton::Right, {
            let weak_menu = weak.clone();
            move |ev: &gpui::MouseDownEvent, _, cx| {
                if gpui_component::text::take_last_selected_text(cx).is_none() {
                    return;
                }
                cx.stop_propagation();
                let _ = weak_menu.update(cx, |c, cx| {
                    c.dlg.msg_menu = Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                    cx.notify();
                });
            }
        })
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .bg(rgb(t.bg))
        // 2026-12-19 用户拍板：点预览区不再切回源码（进编辑改走 eye
        // 按钮或双击 Ctrl）。原 on_click 切源码逻辑（含拖拽/真点区分
        // click_within_drag）连同 weak_click 一并删除；链接与路径 code
        // 块自身 handler 不受影响。
        // 082 三期：预览键盘滚动（绑定见 main.rs MdPreview 上下文）。
        // 方向键 = 3 行步进，翻页 = 85% 视口；Home/End 到首/尾
        .on_action(cx.listener(|this, _: &crate::PreviewUp, window, cx| {
            this.ws
                .md_preview_list
                .scroll_by(-window.line_height() * 3.);
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &crate::PreviewDown, window, cx| {
            this.ws.md_preview_list.scroll_by(window.line_height() * 3.);
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &crate::PreviewPageUp, window, cx| {
            this.ws
                .md_preview_list
                .scroll_by(-window.viewport_size().height * 0.85);
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &crate::PreviewPageDown, window, cx| {
            this.ws
                .md_preview_list
                .scroll_by(window.viewport_size().height * 0.85);
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &crate::PreviewHome, _window, cx| {
            this.ws.md_preview_list.scroll_to(gpui::ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            });
            cx.notify();
        }))
        .on_action(cx.listener(|this, _: &crate::PreviewEnd, _window, cx| {
            this.ws.md_preview_list.scroll_by(px(1_000_000.));
            cx.notify();
        }))
        .child(
            gpui::list(chat.ws.md_preview_list.clone(), move |ix, _window, _cx| {
                // 预览内路径点击基准 = 预览文件所在目录（pi-web baseDir 同型）
                set_link_target(weak_preview.clone(), base.clone());
                render_doc_item(&blocks_for_list, ix, base.as_deref())
            })
            // list 元素自身要 flex_1 从 flex 列父容器拿高度——Auto 尺寸
            // 下无内容贡献、无 grow 会被 taffy 布局成 0 高（条目建了
            // 也全画在 0 高视口外，预览全空）；session_list 同款
            .flex_1()
            .min_h_0(),
        )
        .when(
            chat.ws.md_preview_list.max_offset_for_scrollbar().height > px(0.),
            |d| {
                let handle =
                    crate::ui::list_handle::ListStateHandle(chat.ws.md_preview_list.clone());
                d.child(
                    div()
                        .absolute()
                        .top(px(4.))
                        .bottom(px(4.))
                        .right(px(3.))
                        .w(px(8.))
                        .child(gpui_component::scroll::Scrollbar::vertical(
                            &chat.ws.md_preview_scrollbar,
                            &handle,
                        )),
                )
            },
        )
        .into_any_element()
}

/// 024: md 源码态 WYSIWYG 装饰幂等同步——`source_mode=true` 且「界面页
/// Markdown 所见即所得」开关开启时挂装饰 provider（非光标行折叠语法字符 +
/// 渲染器同款着色；preview 渲染页不渲染编辑器，无需装饰）。开关默认关
/// （2026-10-13 用户定夺：回车崩溃 + 标题行距两缺陷未修，默认退普通编辑
/// 路径），关 = 摘 provider 即 stock 编辑器。行号保持默认（024 新设计：
/// 源码视图既有能力不丢）。鼠标 eye 与 `file.view_mode` op 都只改
/// ft.md_source，状态差异在此收口防漂移。
///
/// dqjd S3（pi-flash-dqjd）后本函数**不再耦合软换行**：装饰折叠进 vendor
/// 变换链（fold→tab→wrap 空占位符 Transform），md 折行恒开（kind.rs
/// EditorConfig）在 WYSIWYG 态照常生效——挂/摘装饰只切换 provider。
pub(crate) fn sync_live_decorations(
    chat: &mut crate::Chat,
    path: &std::path::Path,
    source_mode: bool,
    cx: &mut gpui::Context<crate::Chat>,
) {
    let live = source_mode && crate::services::workspace::md_live_preview();
    let Some(ed) = chat.ws.file_cache.get(path).and_then(|f| f.editor.clone()) else {
        return;
    };
    if ed.read(cx).has_decorations() == live {
        return;
    }
    // dqjd S3（pi-flash-dqjd）：装饰折叠进 vendor 变换链（空占位符
    // Transform），与软换行自由组合——挂/摘装饰不再动 soft_wrap（疤 B 删除，
    // md 折行恒开由 kind.rs EditorConfig 声明）。
    ed.update(cx, |st, _scx| {
        st.set_decorations(if live {
            Some(std::rc::Rc::new(wysiwyg::MdLiveProvider))
        } else {
            None
        });
    });
}

#[cfg(test)]
mod tests;
mod wiki_images;

use wiki_images::expand_wiki_images;
