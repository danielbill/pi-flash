// pi-flash-ks7w：runs_to_md 序列化器回归（doc 预览划选一期的正确性全押在
// 这份序列化器上：文本逐字还原、样式/链接目标原样保留、结构性字符失效）。
// 独立成文件是 arch §2 行数红线要求（tests.rs 顶破 1000 行存量基线）。

use super::runs::runs_to_md;
use super::*;

/// 与 tests.rs 同款重解析入口（markdown 块折叠，doc 口径 html=true）。
fn parse(src: &str) -> Vec<MdBlock> {
    parse_with(src, true)
}

fn parse_with(src: &str, html: bool) -> Vec<MdBlock> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_GFM);
    opts.insert(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS);
    opts.insert(Options::ENABLE_MATH);
    parse_blocks(&parse_events(src, opts), html)
}

// ---------------------------------------------------------------------------
// runs_to_md 往返（pi-flash-ks7w）：runs 序列化回 md → 重解析 → 逐段还原。
// 划选链路（doc.rs DocSelectableText）的正确性全押在这份序列化器上：
// 文本逐字还原、样式/链接目标原样保留、结构性字符（行首 # - > 等）失效。
// ---------------------------------------------------------------------------

fn run(text: &str, style: Style, url: Option<&str>) -> Run {
    Run {
        text: text.to_string(),
        style,
        url: url.map(str::to_string),
    }
}

/// 往返比较的规范化：合并相邻同款 run、裁掉整段首尾空白（样式化空白与
/// 普通空白渲染无差——序列化把样式 run 的边空白移出定界符，重解析后
/// 变成 Normal 空白 run，属等价输出；相邻同款 run 合并后重解析边界消失，
/// 同理等价）。空白全为单字节字符，字节切片安全。
fn norm_runs(runs: &[Run]) -> Vec<Run> {
    let mut merged: Vec<Run> = Vec::new();
    for r in runs {
        if let Some(last) = merged.last_mut() {
            if last.style == r.style && last.url == r.url {
                last.text.push_str(&r.text);
                continue;
            }
        }
        merged.push(r.clone());
    }
    let total: String = merged.iter().map(|r| r.text.as_str()).collect();
    let cut_start = total.len() - total.trim_start_matches([' ', '\n']).len();
    let cut_end = total.trim_end_matches([' ', '\n']).len();
    let mut out: Vec<Run> = Vec::new();
    let mut pos = 0usize;
    for r in &merged {
        let (a, b) = (pos, pos + r.text.len());
        pos = b;
        let (s, e) = (a.max(cut_start), b.min(cut_end));
        if e > s {
            out.push(run(&r.text[s - a..e - a], r.style, r.url.as_deref()));
        }
    }
    out
}

/// 序列化 → 解析 → 取首块 runs（期望恒为单个段落，规范化后比对）。
fn rt(runs: &[Run]) -> Vec<Run> {
    let md = runs_to_md(runs);
    match parse(&md).first() {
        Some(MdBlock::Paragraph { runs }) => norm_runs(runs),
        other => panic!("round-trip should yield one paragraph, got {other:?}\nmd = {md:?}"),
    }
}

fn assert_rt(runs: &[Run]) {
    let got = rt(runs);
    assert_eq!(got, norm_runs(runs), "md = {:?}", runs_to_md(runs));
}

#[test]
fn runs_to_md_plain_round_trip() {
    assert_rt(&[run("hello world 中文确认", Style::Normal, None)]);
}

#[test]
fn runs_to_md_escapes_structural_and_delimiter_chars() {
    // 行首结构性字符（# - > 1. ```）、定界字符、实体、反斜杠本体、
    // ASCII 标点全谱——逐字还原且不产生任何标记结构
    let text = "# - > + 1. *not* _em_ ~del~ `code` [a](b) &amp; <tag> \\ * _ ~ { } ( ) = | ! \" '";
    assert_rt(&[run(text, Style::Normal, None)]);
}

#[test]
fn runs_to_md_cjk_and_soft_break_round_trip() {
    // 段内 \n（Soft/HardBreak 折叠产物）→ 硬换行还原
    assert_rt(&[run(
        "第一行\n第二行：约 ~4.5%、5~10 倍",
        Style::Normal,
        None,
    )]);
}

#[test]
fn runs_to_md_emphasis_styles_round_trip() {
    assert_rt(&[
        run("a", Style::Normal, None),
        run("粗", Style::Bold, None),
        run("斜", Style::Italic, None),
        run("粗斜", Style::BoldItalic, None),
        run("删除", Style::Strike, None),
        run("b", Style::Normal, None),
    ]);
}

#[test]
fn runs_to_md_adjacent_same_style_merges() {
    // `**a****b**` 这类源码解析产出相邻同款 run；不合并会序列化出
    // `****` 四连定界歧义。合并后重解析边界消失——assert_rt 走规范化比对
    let md = runs_to_md(&[run("a", Style::Bold, None), run("b", Style::Bold, None)]);
    assert_eq!(md, "**ab**");
    assert_rt(&[run("a", Style::Bold, None), run("b", Style::Bold, None)]);
}

#[test]
fn runs_to_md_emphasis_edge_whitespace_moved_outside_markers() {
    // 首尾空白移出定界符：`** x **` 不是强调
    assert_rt(&[run("  x  ", Style::Bold, None)]);
}

#[test]
fn runs_to_md_code_span_round_trip() {
    assert_rt(&[
        run("普通", Style::Normal, None),
        run("a`b", Style::Code, None),
    ]);
    // 双反引号内容 → 三连定界
    assert_rt(&[run("x``y", Style::Code, None)]);
}

#[test]
fn runs_to_md_link_round_trip() {
    assert_rt(&[run("文档", Style::Link, Some("https://example.com/a?b=1"))]);
    // URL 含空格 → 尖括号形容纳；文本含 ] 转义
    assert_rt(&[run("路]径", Style::Link, Some("assets/文章 一/file.md"))]);
}

#[test]
fn runs_to_md_line_start_specials_in_middle_line() {
    // SoftBreak 后接行首结构性字符（Obsidian 常见「1、」式行块）
    assert_rt(&[run(
        "引言\n- 不是列表\n# 不是标题\n> 不是引用",
        Style::Normal,
        None,
    )]);
}

#[test]
fn runs_to_md_heading_round_trip() {
    let runs = [
        run("标题", Style::Normal, None),
        run("粗", Style::Bold, None),
    ];
    let md = format!("## {}", runs_to_md(&runs));
    match parse(&md).first() {
        Some(MdBlock::Heading { level, runs: got }) => {
            assert_eq!(*level, 2);
            assert_eq!(got, &runs);
        }
        other => panic!("expected heading, got {other:?}"),
    }
}

#[test]
fn runs_to_md_empty_runs_yield_empty_md() {
    assert_eq!(runs_to_md(&[]), "");
    assert_eq!(runs_to_md(&[run("", Style::Bold, None)]), "");
}
