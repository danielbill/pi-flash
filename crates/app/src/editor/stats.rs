//! 编辑器文本统计（023 编辑器状态栏浮层）。
//!
//! [`FileTextStats`] 是状态栏三件（x 行 y 字 z 字符）的数据源，存
//! FileTab，在 InputEvent::Change 订阅里整文一遍扫重算（直接迭代
//! ropey chars，零 String 物化）；行数语义与编辑器 gutter 同源
//! （ropey `len_lines(LineType::LF)` = `\n` 计数 + 1，空文本 1 行）。
//!
//! 「字」口径 = 网文界通版「小说文稿字数」（起点/番茄等平台字数统计）：
//! CJK 汉字逐个计 1，连续 ASCII 字母/数字串计 1，标点/空白（全半角）不计。
//!
//! 每次按键一次整扫：ropey chars 迭代 chunk 化，2MB 稿实测毫秒级；
//! 将来要增量可在 Change 订阅处做 diff 统计（本文件只留整扫口径）。

use gpui_component::input::Rope;

/// 一份文件文本的统计快照（状态栏展示用；Change 订阅里重算比较）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileTextStats {
    /// 行数（gutter 同源：`\n` 计数 + 1，空文本也是 1 行）
    pub lines: u32,
    /// 字数（小说文稿口径：CJK 逐字 + ASCII 字母/数字连续串计 1）
    pub words: u32,
    /// 字符数（`\n`/`\r` 以外的全部 Unicode 字符）
    pub chars: u32,
}

/// CJK 表意文字（含扩展区 A–H + 兼容表意）：小说正文的主体，逐字计。
fn is_cjk(ch: char) -> bool {
    matches!(ch,
        '\u{4E00}'..='\u{9FFF}'     // CJK 基本区
        | '\u{3400}'..='\u{4DBF}'   // 扩展 A
        | '\u{F900}'..='\u{FAFF}'   // 兼容表意
        | '\u{20000}'..='\u{2FA1F}' // 扩展 B–F + 兼容补充
        | '\u{30000}'..='\u{323AF}' // 扩展 G–H
    )
}

/// ASCII 字母/数字（连续串计 1，状态机见 compute）。
fn is_ascii_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
}

/// 整文一遍扫统计。O(n)（n = 字符数），无物化。
pub(crate) fn compute(text: &Rope) -> FileTextStats {
    // len_lines(LineType::LF) = 换行数 + 1（gutter 同源，空文本也是 1 行）
    let mut lines = 1u32;
    let mut words = 0u32;
    let mut chars = 0u32;
    let mut in_word = false;
    for ch in text.chars() {
        match ch {
            // LF 行型：只认 \n（\r\n 的 \r 属上一行行尾，单独 \r 不折行）
            '\n' => {
                lines += 1;
                in_word = false;
            }
            '\r' => in_word = false,
            _ => {
                chars += 1;
                // CJK 逐字计；ASCII 字母/数字连续串计 1（"42度" = 2 字，
                // "temperature42" = 2 字）；其余（标点/空白）只断段不计数
                if is_cjk(ch) {
                    words += 1;
                    in_word = false;
                } else if is_ascii_word(ch) {
                    if !in_word {
                        words += 1;
                        in_word = true;
                    }
                } else {
                    in_word = false;
                }
            }
        }
    }
    FileTextStats {
        lines,
        words,
        chars,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(s: &str) -> FileTextStats {
        compute(&Rope::from_str(s))
    }

    /// 空文本 = 1 行（gutter 同源：len_lines(LF) = 换行数 + 1）。
    #[test]
    fn empty_is_one_line() {
        assert_eq!(
            stats(""),
            FileTextStats {
                lines: 1,
                words: 0,
                chars: 0
            }
        );
    }

    /// 尾换行折出末空行（编辑器 gutter 对该行也编行号）。
    #[test]
    fn trailing_newline_counts() {
        let s = stats("abc\n");
        assert_eq!(s.lines, 2);
        assert_eq!(s.words, 1);
        assert_eq!(s.chars, 3);
    }

    /// 小说文稿口径：CJK 逐字 + ASCII 串计 1 + 标点空白不计。
    #[test]
    fn novel_word_counting() {
        let s = stats("雪落在长津湖，temperature 42度。");
        // CJK：雪落在长津湖度 = 7；串：temperature、42 = 2 → 9
        assert_eq!(s.words, 9);
        // 非换行全字符（含全角逗号/句号与空格）
        assert_eq!(s.chars, 23);
        assert_eq!(s.lines, 1);
    }

    /// CJK 与 ASCII 串相接（无分隔）仍是独立计数；字母数字粘连串 =
    /// 一个连续串计 1（「连续 ASCII 字母/数字串计 1」的字面口径）。
    #[test]
    fn cjk_ascii_adjacent() {
        assert_eq!(stats("雪temperature雪").words, 3);
        assert_eq!(stats("42度").words, 2);
        assert_eq!(stats("temperature42").words, 1);
    }

    /// 换行断词（\n 前后的 ASCII 串是两个词）。
    #[test]
    fn newline_breaks_words() {
        let s = stats("abc\ndef\n");
        assert_eq!(s.words, 2);
        assert_eq!(s.lines, 3);
        assert_eq!(s.chars, 6);
    }

    /// \r\n 只折一行；孤立 \r 不折行也不计字符。
    #[test]
    fn crlf_is_one_break() {
        let s = stats("a\r\nb");
        assert_eq!(s.lines, 2);
        assert_eq!(s.chars, 2);
        assert_eq!(stats("a\rb").lines, 1);
    }
}
