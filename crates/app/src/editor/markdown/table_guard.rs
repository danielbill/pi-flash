//! 表格守卫：让「表格后紧跟无竖线行」按 pi-web（micromark/remark-gfm）的口径
//! 断表。
//!
//! 背景（实测 2026-12）：pi 的 subagent 完成文案把子代理话术原样贴出，再在
//! 末尾用**单个换行**追加 `Structured result: {...}`：
//!
//! ```text
//! | 文件 | 行数 |
//! |---|---|
//! | gpui.md | 594 |
//! Structured result: {"childId":"sub-2",...}
//! ```
//!
//! GFM 规范里表格在「空行或另一个块级结构」处结束，而 pulldown-cmark 与
//! markdown(mdast) 都把这条无竖线的普通行**吞成表格的一条缺格行**：其中
//! ~200 字符的 JSON 是唯一一个不可断 token，于是第 1 列的像素地板被抬到
//! 超过整张表的宽度，横向滚动兜底下第 2 列被整体顶出视口（2 列表只剩第 1
//! 列）。micromark（pi-web 走 react-markdown + remark-gfm）续行要求行内
//! 必须有竖线，故同一段文本在 pi-web 里表是干净的 2 列。
//!
//! 这里在**渲染前**做纯文本修补：表格体内遇到「非空且不含竖线」的行，先补
//! 一个空行把它请出表格。只改显示文本，不回写存储；代码围栏内的内容一律
//! 不动；没有命中时借用原串（零分配，聊天区每帧都会重建元素）。

use std::borrow::Cow;

/// 代码围栏行 → 围栏字符（``` / ~~~）。
fn fence_marker(line: &str) -> Option<char> {
    let t = line.trim_start();
    for ch in ['`', '~'] {
        let n = t.chars().take_while(|c| *c == ch).count();
        if n >= 3 {
            return Some(ch);
        }
    }
    None
}

/// GFM 表格分隔行：`|---|---|`、` --- | :--: ` 等（必须带竖线）。
fn is_delim_row(line: &str) -> bool {
    if !line.contains('|') {
        return false;
    }
    let mut cells = 0usize;
    for cell in line
        .trim()
        .trim_start_matches('|')
        .trim_end_matches('|')
        .split('|')
    {
        let c = cell.trim();
        let c = c.strip_prefix(':').unwrap_or(c);
        let c = c.strip_suffix(':').unwrap_or(c);
        if c.is_empty() || !c.chars().all(|ch| ch == '-') {
            return false;
        }
        cells += 1;
    }
    cells > 0
}

/// 需要在前面插一个空行的行首字节偏移。
fn insertions(text: &str) -> Vec<usize> {
    let mut ins = Vec::new();
    let mut fence: Option<char> = None;
    // 上一行是否是候选表头（含竖线）
    let mut prev_had_pipe = false;
    let mut in_table = false;
    let mut off = 0usize;
    for line in text.split_inclusive('\n') {
        let body = line.trim();
        let has_pipe = body.contains('|');
        if let Some(ch) = fence {
            // 围栏内原样：只等同类围栏关闭
            if fence_marker(body) == Some(ch) {
                fence = None;
            }
            off += line.len();
            continue;
        }
        if let Some(ch) = fence_marker(body) {
            fence = Some(ch);
            prev_had_pipe = false;
            off += line.len();
            continue;
        }
        if body.is_empty() {
            in_table = false;
            prev_had_pipe = false;
        } else if in_table {
            if has_pipe {
                prev_had_pipe = false;
            } else {
                ins.push(off);
                in_table = false;
                prev_had_pipe = false;
            }
        } else if prev_had_pipe && is_delim_row(body) {
            in_table = true;
            prev_had_pipe = false;
        } else {
            prev_had_pipe = has_pipe;
        }
        off += line.len();
    }
    ins
}

/// 表格体内「无竖线的非空行」前补空行（见模块注释）。无命中时返回借用。
pub(crate) fn terminate_tables(text: &str) -> Cow<'_, str> {
    // 快路径：没有竖线就不可能有表格
    if !text.contains('|') || !text.contains('\n') {
        return Cow::Borrowed(text);
    }
    let ins = insertions(text);
    if ins.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + ins.len() * 2);
    let mut prev = 0usize;
    for at in ins {
        out.push_str(&text[prev..at]);
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
        prev = at;
    }
    out.push_str(&text[prev..]);
    Cow::Owned(out)
}
