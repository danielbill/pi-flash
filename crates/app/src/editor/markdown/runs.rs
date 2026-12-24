//! Run → gpui 元素层（自 mod.rs 外移）：行内样式映射（highlight）、
//! styled_text/link_ranges/runs_element 组装、标题字号、块边距合并与
//! render_blocks 整树渲染。

use super::*;

pub(crate) fn highlight(style: Style, t: &Theme) -> Option<HighlightStyle> {
    let h = match style {
        Style::Normal => return None,
        // pi-web strong: 700 字重 + color-mix(text 88%, accent)
        Style::Bold => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            color: Some(rgb(crate::appearance::theme::mix_rgb(t.text, t.accent, 0.88)).into()),
            ..Default::default()
        },
        // pi-web em: var(--text-muted)
        Style::Italic => HighlightStyle {
            font_style: Some(FontStyle::Italic),
            color: Some(rgb(t.text_muted).into()),
            ..Default::default()
        },
        Style::BoldItalic => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            font_style: Some(FontStyle::Italic),
            color: Some(rgb(crate::appearance::theme::mix_rgb(t.text, t.accent, 0.88)).into()),
            ..Default::default()
        },
        // note: gpui 0.2.2 highlights cannot change font family; 正文的行内 code
        // 走 paragraph_element 拆段成等宽盒，此高亮只是表格/标题内的兜底
        Style::Code => HighlightStyle {
            background_color: Some(rgb(t.tool_bg).into()),
            ..Default::default()
        },
        // pi-web a: 下划线 45% 透明（offset gpui 无对应）
        Style::Link => HighlightStyle {
            color: Some(rgb(t.accent).into()),
            underline: Some(gpui::UnderlineStyle {
                thickness: px(1.),
                color: Some(gpui::rgba((t.accent << 8) | 0x73).into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        // 024 P1 标题：正文色 + 字重（字号上浮由 Decorations.line_scale
        // 行级 shaping 承担，行高 uniform 内 cap）
        Style::Heading(_) => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            color: Some(rgb(t.text).into()),
            ..Default::default()
        },
        Style::Strike => HighlightStyle {
            strikethrough: Some(gpui::StrikethroughStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            ..Default::default()
        },
        // 公式在渲染前已拆段为图片；防御性落到代码风
        Style::Math | Style::DisplayMath => HighlightStyle {
            background_color: Some(rgb(t.tool_bg).into()),
            ..Default::default()
        },
    };
    Some(h)
}

pub(super) fn styled_text(
    runs: &[Run],
    t: &Theme,
    size: f32,
    line_h: f32,
    color: u32,
    weight: FontWeight,
) -> StyledText {
    let mut s = String::new();
    let mut highlights = Vec::new();
    for r in runs {
        let start = s.len();
        s.push_str(&r.text);
        let end = s.len();
        if let Some(h) = highlight(r.style, t) {
            highlights.push((start..end, h));
        }
    }
    StyledText::new(s).with_default_highlights(&base_style(size, line_h, color, weight), highlights)
}

/// 链接 run 的（拼接后字节区间, URL）平行列表，供 InteractiveText 命中。
pub(super) fn link_ranges(runs: &[Run]) -> (Vec<Range<usize>>, Vec<String>) {
    let mut ranges = Vec::new();
    let mut urls = Vec::new();
    let mut pos = 0usize;
    for r in runs {
        let end = pos + r.text.len();
        if let Some(url) = &r.url {
            ranges.push(pos..end);
            urls.push(url.clone());
        }
        pos = end;
    }
    (ranges, urls)
}

/// runs → 文本元素：含链接 run 时包 InteractiveText（点击 = cx.open_url 调
/// 系统默认浏览器；悬停手型光标由 InteractiveText 自动处理），否则纯
/// StyledText（多数块零开销）。element id 用拼接文本哈希——渲染无状态，
/// 靠内容稳定性保住 InteractiveText 跨帧的 mouse down/up 状态（流式中
/// 正在增长的段落点击可能失效，定稿即恢复）。
pub(super) fn runs_element(
    runs: &[Run],
    t: &Theme,
    size: f32,
    line_h: f32,
    color: u32,
    weight: FontWeight,
) -> AnyElement {
    let text = styled_text(runs, t, size, line_h, color, weight);
    let (ranges, urls) = link_ranges(runs);
    if ranges.is_empty() {
        return text.into_any_element();
    }
    let mut hasher = DefaultHasher::new();
    hasher.write(runs_text(runs).as_bytes());
    let id = gpui::ElementId::named_usize("md-link", hasher.finish() as usize);
    let target = md_target();
    InteractiveText::new(id, text)
        .on_click(ranges, move |ix, _window, cx| {
            let Some(url) = urls.get(ix) else { return };
            // 点击归链接自己消费（本地文件开 tab，其余开浏览器），冒泡到
            // md 预览容器的「点击进编辑」不得再触发
            cx.stop_propagation();
            // href 指向本地文件 → 内置文件标签页（pi-web 拦截 file 链接同型）
            if let Some(path) = as_file_path(url) {
                open_path_with(target.clone(), path, cx);
            } else {
                cx.open_url(url);
            }
        })
        .into_any_element()
}

/// 正文块（段落/表格/代码等）：字号必须挂在容器 div 上——gpui 0.2.2 的
/// StyledText 排版字号取 `window.text_style()`（容器继承链），runs 里的
/// font_size 只决定字族/字重/颜色，对字形尺寸无效。此前 base_style 里算好
/// 的字号对正文/表格/代码块从未生效（一直画容器继承的默认值），只有像
/// 标题、列表标号那样把 text_size 挂在容器上的元素才真正随设置变。
pub(super) fn sized_text(
    runs: &[Run],
    t: &Theme,
    size: f32,
    line_h: f32,
    color: u32,
    weight: FontWeight,
) -> AnyElement {
    let spec = active_md_spec();
    div()
        .w_full()
        .text_size(px(spec.size + (size - BASE)))
        .line_height(relative(line_h))
        .font_weight(weight)
        .child(runs_element(runs, t, size, line_h, color, weight))
        .into_any_element()
}

/// pi-web 标题字号（em 相对 14px 正文）。
pub(super) fn size_for_level(level: u8) -> f32 {
    match level {
        1 => BASE * 1.16,
        2 => BASE * 1.08,
        3 => BASE * 0.98,
        _ => BASE,
    }
}

pub(super) fn runs_text(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

// ---------------------------------------------------------------------------
// runs → Markdown 序列化（pi-flash-ks7w，doc 预览划选一期）：纯文本块交给
// vendor TextView::markdown().selectable() 复用会话划选链路，先把 runs 序列
// 化回 md——样式 run 必须带回定界标记（**/ */***/~~），否则重解析后强调
// 全丢。转义策略：文本段对全部 ASCII 标点前插反斜杠（CommonMark 规定任意
// ASCII 标点均可转义并还原字面字符——行首 #、-、> 等结构性字符与可能粘连
// 定界符的 * ` ~ [ ] < > 全部失效），成本可忽略、逐字还原；code run 用反
// 引号包裹（内含
// 反引号时按最长连击 +1 定界、两端补空格）；链接文本同转义、URL 走尖括号
// 形（合法容纳空格；<> 本体按惯例百分号编码，Windows 文件名本就非法）。
// 段内 \n（parser 把 Soft/HardBreak 统一折成 \n）发硬换行 `\`+换行还原。
// ---------------------------------------------------------------------------

/// 普通文本段转义：全部 ASCII 标点前插反斜杠 + \n 转硬换行。
fn push_escaped_md(out: &mut String, text: &str) {
    for (i, seg) in text.split('\n').enumerate() {
        if i > 0 {
            // 解析器把 SoftBreak/HardBreak 统一折成 \n，这里一律发硬换行，
            // 两侧渲染器（自研/TextView）都把 \n 排成折行，语义对齐
            out.push_str("\\\n");
        }
        for c in seg.chars() {
            if c.is_ascii_punctuation() {
                out.push('\\');
            }
            out.push(c);
        }
    }
}

/// code run → 反引号 code span：定界符 = 最长反引号连击 +1；内容含反引号
/// 或起止贴反引号时两端补空格（CommonMark 会剥掉这对补位空格）。
fn push_code_span_md(out: &mut String, text: &str) {
    let (mut longest, mut cur) = (0usize, 0usize);
    for c in text.chars() {
        if c == '`' {
            cur += 1;
            longest = longest.max(cur);
        } else {
            cur = 0;
        }
    }
    let fence = "`".repeat(longest + 1);
    out.push_str(&fence);
    let pad = longest > 0;
    if pad {
        out.push(' ');
    }
    out.push_str(text);
    if pad {
        out.push(' ');
    }
    out.push_str(&fence);
}

/// 链接 URL → 尖括号目的地形：空格/括号/CJK 原样合法；<> 本体按浏览器
/// 惯例百分号编码（%3C/%3E——Windows 文件名不含这两字符，不影响路径打开）。
fn push_url_md(out: &mut String, url: &str) {
    out.push('<');
    for c in url.chars() {
        match c {
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            _ => out.push(c),
        }
    }
    out.push('>');
}

/// runs → Markdown 文本（供 [`crate::editor::markdown::doc`] 的
/// DocSelectableText 喂 vendor TextView）：相邻同 (style, url) run 合并
/// （解析器在 `**a****b**` 这类源码上本就会产出相邻同款 run，不合并会
/// 产生 `****` 定界歧义）。
pub(crate) fn runs_to_md(runs: &[Run]) -> String {
    let mut out = String::new();
    let mut iter = runs.iter().filter(|r| !r.text.is_empty()).peekable();
    while let Some(r) = iter.next() {
        let mut text = r.text.clone();
        // matches! 里借 peek、判定完即还，借用期不跨过 next() 消费
        while matches!(iter.peek(), Some(n) if n.style == r.style && n.url == r.url) {
            text.push_str(&iter.next().unwrap().text);
        }
        match (&r.style, &r.url) {
            (Style::Code, _) => push_code_span_md(&mut out, &text),
            (Style::Math | Style::DisplayMath, _) => {
                // 公式 run 不该走到这（调用方已把含公式的块留在自研路径）；
                // 防御性按普通文本转义发出
                push_escaped_md(&mut out, &text);
            }
            (_, Some(url)) => {
                out.push('[');
                push_escaped_md(&mut out, &text);
                out.push_str("](");
                push_url_md(&mut out, url);
                out.push(')');
            }
            (style, _) => push_emphasis_md(&mut out, &text, *style),
        }
    }
    out
}

/// 强调样式 → 定界标记包裹（Bold `**` / Italic `*` / BoldItalic `***` /
/// Strike `~~`）；首尾空白移到标记外（CommonMark 定界符不能紧贴空白，
/// `** x **` 不会被解析成强调）。Normal 原样转义。
fn push_emphasis_md(out: &mut String, text: &str, style: Style) {
    let (open, close) = match style {
        Style::Bold => ("**", "**"),
        Style::Italic => ("*", "*"),
        Style::BoldItalic => ("***", "***"),
        Style::Strike => ("~~", "~~"),
        _ => ("", ""),
    };
    if open.is_empty() {
        return push_escaped_md(out, text);
    }
    let lead = text.len() - text.trim_start_matches([' ', '\n']).len();
    let trail = text.len() - text.trim_end_matches([' ', '\n']).len();
    out.push_str(&text[..lead]);
    out.push_str(open);
    push_escaped_md(out, &text[lead..text.len() - trail]);
    out.push_str(close);
    out.push_str(&text[text.len() - trail..]);
}

/// 各块的 CSS margin (mt, mb)，pi-web globals.css .markdown-body 规格。
/// flex 不做外边距折叠——render_blocks 用 max(prev.mb, cur.mt) 复现 CSS
/// 兄弟折叠，末块自然无 mb（= p:last-child { margin-bottom: 0 } 同效，
/// 此前逐块挂 margin 导致块间距系统性偏大：8+6=14 而 CSS 取 8）。
pub(super) fn block_margins(b: &MdBlock) -> (f32, f32) {
    match b {
        MdBlock::Heading { .. } => (10., 5.),
        MdBlock::Paragraph { .. } => (0., 8.),
        MdBlock::Code { .. } | MdBlock::Mermaid { .. } => (6., 6.),
        MdBlock::Quote { .. } => (6., 6.),
        // 列表容器 ul/ol { margin: 5px 0 8px }
        MdBlock::ListItem { .. } => (5., 8.),
        MdBlock::Table { .. } => (8., 8.),
        // pi-web img { margin: 8px 0 }
        MdBlock::Image { .. } => (8., 8.),
        // katex-display { margin: 0.6em }
        MdBlock::Math { .. } => (8., 8.),
        MdBlock::Rule => (12., 12.),
    }
}

/// 文档模式块间距 = Obsidian 阅读节奏（--p-spacing 1rem、
/// --heading-spacing = p-spacing × 2.5，本机 asar 提取；原 pi-web 块间距
/// 8px 级偏紧，是预览「壱息感不足」的主因之一）。聊天气泡继续用
/// [`block_margins`]。
pub(super) fn doc_block_margins(b: &MdBlock) -> (f32, f32) {
    match b {
        // 标题上方 2.5rem、下方 23px（文档首块的 mt 由入口 pt(26) 叠加）。
        // 23 = 像素实测对齐 Obsidian：用户截图（同为霞鹜文楷 轻便版正文）量得
        // 标题 ink 底 → 下一行 ink 顶 = 1.566em（Obsidian LP 空源行 1.5em 行高
        // + 行盒 lead），PF mb 16 时只有 1.24em 偏紧（用户比图）；补 6.9 CSS px
        // （@ markdown_font 20+doc 隐藏 +1，1.5x 屏量）→ 23
        MdBlock::Heading { .. } => (40., 23.),
        MdBlock::Paragraph { .. } => (0., 16.),
        MdBlock::Code { .. } | MdBlock::Mermaid { .. } => (16., 16.),
        MdBlock::Quote { .. } => (16., 16.),
        // 列表内部节奏（li gap 3px）不变，只抬容器外距
        MdBlock::ListItem { .. } => (8., 10.),
        MdBlock::Table { .. } => (16., 16.),
        MdBlock::Image { .. } => (16., 16.),
        MdBlock::Math { .. } => (16., 16.),
        MdBlock::Rule => (24., 24.),
    }
}

pub(super) fn render_blocks(
    blocks: &[MdBlock],
    depth: usize,
    t: &Theme,
    streaming: bool,
    color: u32,
) -> gpui::Div {
    let mut col = div().flex().flex_col();
    // 间距 = max(前块 mb, 本块 mt)；首块保留自身 mt（引用块内有 padding，
    // 首元素 margin 不折叠出去，与 CSS 一致）
    let mut prev_mb: Option<f32> = None;
    let mut push = |col: gpui::Div, el: gpui::AnyElement, mt: f32, mb: f32| -> gpui::Div {
        let space = prev_mb.map_or(mt, |p| p.max(mt));
        prev_mb = Some(mb);
        col.child(div().mt(px(space)).child(el))
    };
    // 连续 ListItem 收进列表容器（li 间距 3px 用 gap）
    let mut i = 0;
    while i < blocks.len() {
        if matches!(blocks[i], MdBlock::ListItem { .. }) {
            let mut list = div().flex().flex_col().gap(px(3.));
            while i < blocks.len() && matches!(blocks[i], MdBlock::ListItem { .. }) {
                list = list.child(render_block(&blocks[i], depth, t, streaming, color));
                i += 1;
            }
            col = push(col, list.into_any_element(), 5., 8.);
        } else {
            let (mt, mb) = block_margins(&blocks[i]);
            let el = render_block(&blocks[i], depth, t, streaming, color);
            col = push(col, el, mt, mb);
            i += 1;
        }
    }
    col
}
