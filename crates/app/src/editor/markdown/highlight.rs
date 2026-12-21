//! syntect 代码高亮集成：语法集 OnceLock、**每主题语法色**（Theme.syntax
//! 11 槽 → syntect scope，对齐 Zed：换主题界面+代码一起换）、逐段高亮与
//! thread_local LRU 缓存（cap 128）。render_code_block / component_syntax_colors 消费。

use super::*;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Color, StyleModifier, ThemeItem};
use syntect::parsing::SyntaxSet;

/// Syntax highlighting state (loaded once; ~100ms cold, cached for process life).
struct Syn {
    ps: SyntaxSet,
}

/// 启动期预热（startup::spawn_boot_tasks 的后台线程调用）：syntect 语法集
/// 冷加载 ~百 ms，此前落在首次 md 渲染帧里（第一次渲染卡顿）。
/// OnceLock 线程安全——预热未完成时 UI 线程首渲仍会等待，但启动后用户
/// 手速开文件必然晚于后台装载完成。
pub fn warm_up() {
    let syn = syn();
    let _ = syn.ps.syntaxes().len();
}

fn syn() -> &'static Syn {
    static SYN: std::sync::OnceLock<Syn> = std::sync::OnceLock::new();
    SYN.get_or_init(|| {
        // start from the built-in defaults (includes plain text + common langs),
        // then allow extra syntaxes from an optional assets folder
        let mut builder = SyntaxSet::load_defaults_newlines().into_builder();
        builder.add_from_folder("assets/syntaxes", false).ok();
        let ps = builder.build();
        Syn { ps }
    })
}

/// Theme.syntax 11 槽 → syntect scope 选择器表。syntect 按 scope 特异度
/// 取最优匹配（keyword.operator 命中 operator，其余 keyword.* 落 keyword）。
/// 选择器沿用 vscDarkPlus 那套 TM 粒度（实体/存储/支持类等），色值全部
/// 来自 Theme.syntax，不再有任何硬编码色。
fn syntect_theme(s: &Syntax) -> syntect::highlighting::Theme {
    let fg = |rgb24: u32| Color {
        r: (rgb24 >> 16) as u8,
        g: (rgb24 >> 8) as u8,
        b: rgb24 as u8,
        a: 0xff,
    };
    let item = |selector: &str, rgb24: u32| ThemeItem {
        scope: selector.parse().expect("valid scope selector"),
        style: StyleModifier {
            foreground: Some(fg(rgb24)),
            background: None,
            font_style: None,
        },
    };
    let table: &[(&str, u32)] = &[
        ("", s.plain),
        ("comment", s.comment),
        ("string", s.string),
        ("constant.numeric", s.number),
        ("constant.character.escape", s.number),
        ("constant.language", s.number),
        ("keyword.control", s.keyword),
        ("keyword.operator", s.operator),
        ("keyword", s.keyword),
        ("storage", s.keyword),
        ("entity.name.function", s.function),
        ("support.function", s.function),
        ("variable.function", s.function),
        ("entity.name.type", s.ty),
        ("entity.name.class", s.ty),
        ("entity.name.struct", s.ty),
        ("entity.name.enum", s.ty),
        ("support.type", s.ty),
        ("support.class", s.ty),
        ("entity.name.tag", s.keyword),
        ("entity.other.attribute-name", s.property),
        ("variable", s.variable),
        ("support.variable", s.variable),
        ("punctuation", s.punct),
        // markdown 结构（Zed title/emphasis/list_marker captures）
        ("markup.heading", s.title),
        ("entity.name.section", s.title),
        ("markup.bold", s.strong),
        ("emphasis.strong", s.strong),
        ("markup.italic", s.italic),
        ("emphasis", s.italic),
        ("punctuation.definition.list", s.marker),
        ("markup.list", s.marker),
        ("markup.quote", s.comment),
    ];
    syntect::highlighting::Theme {
        name: Some("pf-theme-syntax".into()),
        author: Some("pi-flash".into()),
        settings: Default::default(),
        scopes: table.iter().map(|(sel, c)| item(sel, *c)).collect(),
    }
}

/// Highlight `code` and return colored text segments (never spans across
/// lines — callers rely on per-line boundaries for the gutter).
pub(super) fn highlight_segments(code: &str, lang: &str, s: &Syntax) -> Vec<(String, [u8; 3])> {
    let syn = syn();
    let syntax = lang
        .split(',')
        .next()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .and_then(|l| syn.ps.find_syntax_by_token(l))
        .unwrap_or_else(|| syn.ps.find_syntax_plain_text());
    let theme = syntect_theme(s);
    let mut hl = HighlightLines::new(syntax, &theme);
    let mut out: Vec<(String, [u8; 3])> = Vec::new();
    for line in syntect::util::LinesWithEndings::from(code) {
        let Ok(ranges) = hl.highlight_line(line, &syn.ps) else {
            continue;
        };
        // 每行起一段新 run（行号 gutter 需要按行插入）
        let mut line_open = false;
        for (style, text) in ranges {
            let Color { r, g, b, a: _ } = style.foreground;
            if let Some(last) = out.last_mut() {
                if line_open && last.1 == [r, g, b] {
                    last.0.push_str(text);
                    continue;
                }
            }
            out.push((text.to_string(), [r, g, b]));
            line_open = true;
        }
    }
    out
}

// 高亮结果缓存：gpui List 每帧对可见条目重建元素树，syntect 正则状态机
// 对大代码块是 ms 级纯 CPU，输入不变时每帧白打（打字/拖选/流式动画/光标
// 闪烁任一原因的重绘都会连坐）。key = 代码哈希 + 长度 + 语言哈希 + 语法
// 色板（Syntax 全量入 key，换主题自动失配），命中后源文全等校验防碰撞；
// 线程局部 VecDeque LRU（与 MD_PARSE_CACHE 同款，元素构建只在主线程）。
// 流式期间代码块逐 delta 变化，最多占满队头被挤出，不影响命中态。
thread_local! {
    static HL_CACHE: std::cell::RefCell<
        std::collections::VecDeque<
            ((u64, usize, u64, Syntax), (String, String, std::rc::Rc<Vec<(String, [u8; 3])>>)),
        >,
    > = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}
const HL_CACHE_CAP: usize = 128;
/// 字节预算（代码源 32MB）：大代码块场景 128 条只按条数封顶时稳态可到几十
/// MB；超预算从头驱逐（LRU）。按 key.1（代码字节数）计，语言串占比极小忽略
const HL_CACHE_BUDGET_BYTES: usize = 32 * 1024 * 1024;

/// [`highlight_segments`] 的 LRU 包装（渲染热路径一律走这里）。
pub(crate) fn cached_highlight_segments(
    code: &str,
    lang: &str,
    s: &Syntax,
) -> std::rc::Rc<Vec<(String, [u8; 3])>> {
    let key = (hash_str(code), code.len(), hash_str(lang), *s);
    HL_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(pos) = cache.iter().rposition(|(k, _)| *k == key) {
            let entry = cache.remove(pos).expect("pos 来自刚才的迭代");
            // 精确复检：哈希碰撞防护（同 key 不同源文/语言拒绝命中）
            if entry.1.0.as_str() == code && entry.1.1.as_str() == lang {
                cache.push_back(entry); // 刷新到队尾（LRU）
                let (_, (_, _, segs)) = cache.back().expect("刚 push_back");
                return segs.clone();
            }
            // 源文不同：把碰撞条目放回队尾继续驱逐流程
            cache.push_back(entry);
        }
        let segs = std::rc::Rc::new(highlight_segments(code, lang, s));
        cache.push_back((key, (code.to_string(), lang.to_string(), segs.clone())));
        while cache.len() > HL_CACHE_CAP
            || cache.iter().map(|(k, _)| k.1).sum::<usize>() > HL_CACHE_BUDGET_BYTES
        {
            if cache.pop_front().is_none() {
                break;
            }
        }
        segs
    })
}

/// 缓存规模探针（测试/诊断）。
pub(crate) fn hl_cache_probe() -> (usize, usize) {
    HL_CACHE.with(|cell| {
        let cache = cell.borrow();
        (cache.len(), cache.iter().map(|(k, _)| k.1).sum::<usize>())
    })
}

/// gpui-component 组件盘语法色：chat 的 TextView 代码块与 023 CodeEditor
/// 都吃 `sync_gpui_tokens` 注入的这一份。从 Theme.syntax（每主题一套）
/// 派生组件的 33 个细槽——md 预览 / chat 代码块 / CodeEditor 与 syntect
/// 路径同一个色语言，全应用代码一个色，随主题一起换。
///
/// SyntaxColors/ThemeStyle 字段私有，走 serde 直构造（与组件
/// default-theme.json 同构，未知字段忽略，组件加槽位不破此处）。
pub(crate) fn component_syntax_colors(s: &Syntax) -> gpui_component::highlighter::SyntaxColors {
    let hex = |v: u32| format!("#{:06x}", v);
    let obj = serde_json::json!({
        "primary":                {"color": hex(s.plain)},
        "keyword":                {"color": hex(s.keyword)},
        "function":               {"color": hex(s.function)},
        "string":                 {"color": hex(s.string)},
        "string.escape":          {"color": hex(s.string)},
        "string.regex":           {"color": hex(s.string)},
        "string.special":         {"color": hex(s.string)},
        "string.special.symbol":  {"color": hex(s.string)},
        "text.literal":           {"color": hex(s.string)},
        "comment":                {"color": hex(s.comment)},
        "comment.doc":            {"color": hex(s.comment)},
        "number":                 {"color": hex(s.number)},
        "constant":               {"color": hex(s.number)},
        "boolean":                {"color": hex(s.number)},
        "type":                   {"color": hex(s.ty)},
        "enum":                   {"color": hex(s.ty)},
        "constructor":            {"color": hex(s.ty)},
        "variable":               {"color": hex(s.variable)},
        "variable.special":       {"color": hex(s.variable)},
        "property":               {"color": hex(s.property)},
        "attribute":              {"color": hex(s.property)},
        "tag":                    {"color": hex(s.keyword)},
        "operator":               {"color": hex(s.operator)},
        "punctuation":            {"color": hex(s.punct)},
        "punctuation.bracket":    {"color": hex(s.punct)},
        "punctuation.delimiter":  {"color": hex(s.punct)},
        "punctuation.special":    {"color": hex(s.title)},
        "link_text":              {"color": hex(s.function)},
        "link_uri":               {"color": hex(s.ty)},
        "label":                  {"color": hex(s.keyword)},
        "preproc":                {"color": hex(s.keyword)},
        // md 结构槽（组件 ln 语法捕获：atx_heading @title、
        // strong_emphasis @emphasis.strong、emphasis @emphasis、
        // atx_*_marker @punctuation.special、list_marker_* @punctuation.list_marker）
        "title":                  {"color": hex(s.title)},
        "emphasis.strong":        {"color": hex(s.strong)},
        "emphasis":               {"color": hex(s.italic)},
        "punctuation.list_marker": {"color": hex(s.marker)}
    });
    serde_json::from_value(obj).expect("component_syntax_colors: 内置 JSON 必须合法")
}
