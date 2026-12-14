//! CSV/TSV/PSV/SSV 分隔符解析器——逐字移植 zed
//! `crates/tabular_data_preview/src/parser.rs`（手写字符状态机，无 csv crate）：
//! 引号转义（`""`）、引内换行、`\r\n` 与孤立 `\r`、全空行跳过、短行补空列到
//! 最大列数、每行记源文行号区间（`row_lines`，行号列展示用）。
//!
//! 输入是整段文本（打开时即全文，与 Zed 的 `BufferSnapshot.text()` 全量物化
//! 同口径）；解析在后台线程跑（见 mod.rs），本文件纯函数无副作用。

use gpui::SharedString;

/// 解析所得表格数据（不可变 Arc 共享给引擎与渲染）。
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TableData {
    /// 表头（源文第一条非空行），已补齐到 `ncols`
    pub headers: Vec<SharedString>,
    /// 数据行（表头之后），每行已补齐到 `ncols`
    pub rows: Vec<Vec<SharedString>>,
    /// 列数 = 所有行里的最大列数
    pub ncols: usize,
    /// 与 `rows` 对齐：每行在源文中的起止行号（1-based，闭区间；跨行单元格
    /// 的行区间跨多行）
    pub row_lines: Vec<(usize, usize)>,
}

/// 后缀 → 分隔符（Zed `TabularFormat`：csv=`,` tsv=`\t` psv=`|` ssv=`;`）。
pub(crate) fn delimiter_for_ext(ext: &str) -> Option<char> {
    match ext.to_ascii_lowercase().as_str() {
        "csv" => Some(','),
        "tsv" => Some('\t'),
        "psv" => Some('|'),
        "ssv" => Some(';'),
        _ => None,
    }
}

/// 解析整段分隔文本：第一行 = 表头，其余为数据行；空文本 / 全空行 → 空表。
pub(crate) fn parse_delimited(text: &str, delimiter: char) -> TableData {
    if text.trim().is_empty() {
        return TableData::default();
    }
    let (rows, line_numbers) = parse_rows(text, delimiter);
    if rows.is_empty() {
        return TableData::default();
    }
    let Some(ncols) = rows.iter().map(|r| r.len()).max() else {
        return TableData::default();
    };
    if ncols == 0 {
        return TableData::default();
    }
    let mut iter = rows.into_iter();
    let raw_headers = iter.next().unwrap_or_default();
    let headers = pad_row(raw_headers, ncols);
    let rows: Vec<Vec<SharedString>> = iter.map(|r| pad_row(r, ncols)).collect();
    let row_lines = line_numbers.into_iter().skip(1).collect();
    TableData {
        headers,
        rows,
        ncols,
        row_lines,
    }
}

fn pad_row(mut row: Vec<String>, ncols: usize) -> Vec<SharedString> {
    row.resize(ncols, String::new());
    row.into_iter().map(SharedString::from).collect()
}

/// 字符状态机扫描：返回非空行列表 + 每行源文行号区间。
fn parse_rows(text: &str, delimiter: char) -> (Vec<Vec<String>>, Vec<(usize, usize)>) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut line_numbers: Vec<(usize, usize)> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_field = String::new();
    let mut in_quotes = false;
    let mut current_line = 1usize; // 1-based
    let mut row_start_line = 1usize;
    let mut chars = text.chars().peekable();

    // 行尾收束：字段入行、非全空行才落表（Zed：跳过全空行）。
    macro_rules! finish_row {
        ($end_line:expr) => {{
            current_row.push(std::mem::take(&mut current_field));
            if !current_row.iter().all(|f| f.trim().is_empty()) {
                rows.push(std::mem::take(&mut current_row));
                line_numbers.push((row_start_line, $end_line));
            } else {
                current_row.clear();
            }
            row_start_line = current_line;
        }};
    }

    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                if in_quotes {
                    if chars.peek() == Some(&'"') {
                        // 转义引号 ""
                        chars.next();
                        current_field.push('"');
                    } else {
                        in_quotes = false;
                    }
                } else {
                    in_quotes = true;
                }
            }
            c if c == delimiter && !in_quotes => {
                current_row.push(std::mem::take(&mut current_field));
            }
            '\n' => {
                current_line += 1;
                if !in_quotes {
                    finish_row!(current_line - 1);
                } else {
                    current_field.push(ch);
                }
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    // \r\n：\r 吞掉，由紧随的 \n 收行
                    continue;
                }
                current_line += 1;
                if !in_quotes {
                    finish_row!(current_line - 1);
                } else {
                    current_field.push(ch);
                }
            }
            _ => current_field.push(ch),
        }
    }

    // 末尾无换行收尾
    if !current_field.is_empty() || !current_row.is_empty() {
        current_row.push(current_field);
    }
    if !current_row.is_empty() && !current_row.iter().all(|f| f.trim().is_empty()) {
        rows.push(current_row);
        line_numbers.push((row_start_line, current_line));
    }
    (rows, line_numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(row: &[SharedString]) -> Vec<&str> {
        row.iter().map(|s| s.as_ref()).collect()
    }

    #[test]
    fn basic_csv() {
        let d = parse_delimited("Name,Age,City\nJohn,30,New York\nJane,25,Los Angeles", ',');
        assert_eq!(d.ncols, 3);
        assert_eq!(strs(&d.headers), vec!["Name", "Age", "City"]);
        assert_eq!(d.rows.len(), 2);
        assert_eq!(strs(&d.rows[0]), vec!["John", "30", "New York"]);
        assert_eq!(strs(&d.rows[1]), vec!["Jane", "25", "Los Angeles"]);
        assert_eq!(d.row_lines, vec![(2, 2), (3, 3)]);
    }

    #[test]
    fn quotes_escaped() {
        let text = "Name,Description\n\"John Doe\",\"A person with \"\"special\"\" characters\"\nJane,\"Simple name\"";
        let d = parse_delimited(text, ',');
        assert_eq!(d.rows.len(), 2);
        assert_eq!(
            d.rows[0][1].as_ref(),
            "A person with \"special\" characters"
        );
        assert_eq!(d.rows[1][1].as_ref(), "Simple name");
    }

    #[test]
    fn newlines_in_quotes() {
        let text = "Name,Description,Status\n\"John\nDoe\",\"A person with\nmultiple lines\",Active\n\"Jane\",\"Simple\",\"Also\nActive\"";
        let d = parse_delimited(text, ',');
        assert_eq!(d.rows.len(), 2);
        assert_eq!(d.rows[0][0].as_ref(), "John\nDoe");
        assert_eq!(d.rows[0][1].as_ref(), "A person with\nmultiple lines");
        assert_eq!(d.rows[1][2].as_ref(), "Also\nActive");
        // 跨行单元格的源行区间跨多行
        assert_eq!(d.row_lines[0], (2, 4));
        assert_eq!(d.row_lines[1], (5, 6));
    }

    #[test]
    fn crlf_and_trailing_newline() {
        let d = parse_delimited("a,b\r\n1,2\r\n3,4\r\n", ',');
        assert_eq!(d.ncols, 2);
        assert_eq!(d.rows.len(), 2);
        assert_eq!(strs(&d.rows[0]), vec!["1", "2"]);
        assert_eq!(strs(&d.rows[1]), vec!["3", "4"]);
    }

    #[test]
    fn blank_lines_skipped_and_short_rows_padded() {
        let d = parse_delimited("a,b,c\n1\n\n   \n4,5,6,7", ',');
        assert_eq!(d.ncols, 4);
        assert_eq!(d.rows.len(), 2);
        // 短行补空串到最大列数
        assert_eq!(strs(&d.headers), vec!["a", "b", "c", ""]);
        assert_eq!(strs(&d.rows[0]), vec!["1", "", "", ""]);
        assert_eq!(strs(&d.rows[1]), vec!["4", "5", "6", "7"]);
    }

    #[test]
    fn other_delimiters() {
        let tsv = parse_delimited("a\tb\n1\t2", '\t');
        assert_eq!(strs(&tsv.headers), vec!["a", "b"]);
        let psv = parse_delimited("a|b\n1|2", '|');
        assert_eq!(strs(&psv.rows[0]), vec!["1", "2"]);
        let ssv = parse_delimited("a;b\n1;2", ';');
        assert_eq!(strs(&ssv.rows[0]), vec!["1", "2"]);
    }

    #[test]
    fn empty_input() {
        assert!(parse_delimited("", ',').rows.is_empty());
        assert_eq!(parse_delimited("", ',').ncols, 0);
        assert_eq!(parse_delimited("  \n\n ", ',').ncols, 0);
    }

    #[test]
    fn header_only() {
        let d = parse_delimited("a,b\n", ',');
        assert_eq!(d.ncols, 2);
        assert!(d.rows.is_empty());
    }

    #[test]
    fn ext_delimiters() {
        assert_eq!(delimiter_for_ext("CSV"), Some(','));
        assert_eq!(delimiter_for_ext("tsv"), Some('\t'));
        assert_eq!(delimiter_for_ext("psv"), Some('|'));
        assert_eq!(delimiter_for_ext("ssv"), Some(';'));
        assert_eq!(delimiter_for_ext("txt"), None);
    }
}
