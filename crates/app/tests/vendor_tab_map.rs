//! vendor gpui-component tab 点击反算链（`TabSnapshot::tab_point_to_fold_point`，
//! zed collapse_tabs 移植）的回归测试。vendor 测试目标因 workspace 排除
//! （dev-dependencies 无法解析）跑不了，按惯例放 app 侧（同
//! vendor_highlight_diff.rs）。测试缝 `pif_tab_point_to_fold_point`。
//!
//! 事故（pi-flash-0q4q，真机 crash-1796337777-8744）：鼠标移入输入框、
//! 行首为 tab 且指针落缩进左侧即崩——旧鼠标路径是移植发明的行级表反算
//! （显示列 −indent +seg_start → `TabExpansion::expanded_to_source` 过半
//! 落右），段起点 `exp - count + 1` 因结合序先算 `exp - count`，tab 段贴
//! 行首（run_before = exp+1）时 0-1 下溢 panic；panic 在 Win32
//! window_procedure 内不可 unwind，进程直接 abort。
//! 修法 = 彻底移植（zed 语义）：三处鼠标路径收口进链
//! `display_point_to_fold_point`（tab 反算 = zed collapse_tabs 带 bias，
//! Bias::Left 落 tab 起点 = zed DisplayPoint::to_point 同款），发明反算
//! 全删。本文件把 zed 参考实现（expected_collapse_tabs 原样拷贝）当参照
//! 与链叶子逐位对拍，钉死「点击反算不再有自造路径」。

use gpui_component::input::{Bias, pif_tab_point_to_fold_point};

/// zed MAX_EXPANSION_COLUMN（vendor tab_map.rs 同名常量同值）。
const MAX_EXP: u32 = 256;

/// zed expected_collapse_tabs 原样对照（vendor tab_map.rs tests 同款拷贝）。
fn expected_collapse(
    line: &str,
    column: u32,
    bias: Bias,
    tab_size: u32,
    max_exp: u32,
) -> (u32, u32, u32) {
    let tab_size = tab_size.max(1);
    let mut expanded_bytes = 0u32;
    let mut expanded_chars = 0u32;
    let mut collapsed_bytes = 0u32;
    for c in line.chars() {
        if expanded_bytes >= column {
            break;
        }
        if collapsed_bytes >= max_exp {
            break;
        }

        if c == '\t' {
            let tab_len = tab_size - expanded_chars % tab_size;
            expanded_chars += tab_len;
            expanded_bytes += tab_len;
            if expanded_bytes > column {
                expanded_chars -= expanded_bytes - column;
                return match bias {
                    Bias::Left => (collapsed_bytes, expanded_chars, expanded_bytes - column),
                    Bias::Right => (collapsed_bytes + 1, expanded_chars, 0),
                };
            }
        } else {
            expanded_chars += 1;
            expanded_bytes += c.len_utf8() as u32;
        }

        if expanded_bytes > column && matches!(bias, Bias::Left) {
            expanded_chars -= 1;
            break;
        }

        collapsed_bytes += c.len_utf8() as u32;
    }

    (
        collapsed_bytes + column.saturating_sub(expanded_bytes),
        expanded_chars,
        0,
    )
}

/// 全行展开后的显示字节长（收尾 sweep 边界用）。
fn expanded_len(line: &str, tab_size: u32, max_exp: u32) -> u32 {
    let tab_size = tab_size.max(1);
    let mut expanded_bytes = 0u32;
    let mut expanded_chars = 0u32;
    let mut collapsed_bytes = 0u32;
    for c in line.chars() {
        if c == '\t' {
            let tab_len = if collapsed_bytes < max_exp {
                tab_size - expanded_chars % tab_size
            } else {
                1
            };
            expanded_bytes += tab_len;
            expanded_chars += tab_len;
        } else {
            expanded_bytes += c.len_utf8() as u32;
            expanded_chars += 1;
        }
        collapsed_bytes += c.len_utf8() as u32;
    }
    expanded_bytes
}

/// zed 参考实现逐位对拍：链叶子（点击反算唯一路径）× 双 bias × 全列扫，
/// 覆盖行首 tab / 行中 tab / 多字节中文 / 纯 ASCII / 无 tab。
#[test]
fn chain_leaf_matches_zed_reference() {
    let lines = [
        "A\tBC\tDEF\tG",
        "A\tB",
        "\tA",
        "\tAB",
        "\t\tX",
        "\t中文\tB",
        "中文\t缩进\t再缩进",
        "no tabs at all",
        "A\t",
        "\t\t\t",
    ];
    for line in lines {
        for tab_size in [1u32, 2, 3, 4, 8] {
            let end = expanded_len(line, tab_size, MAX_EXP);
            for col in 0..=end + 1 {
                for bias in [Bias::Left, Bias::Right] {
                    let (row, fold_col) = pif_tab_point_to_fold_point(line, tab_size, col, bias);
                    let expected = expected_collapse(line, col, bias, tab_size, MAX_EXP);
                    assert_eq!(
                        row, 0,
                        "line {line:?} tab {tab_size} col {col}：单行 row 恒 0"
                    );
                    assert_eq!(
                        fold_col, expected.0,
                        "line {line:?} tab {tab_size} col {col} bias {bias:?}"
                    );
                }
            }
        }
    }
}

/// 事故签名：行首 tab 行、指针落缩进左侧（显示列 0..tab 宽）——旧发明反
/// 算在段内贴行首位置 0-1 下溢崩进程；链版全位置有值，且 Bias::Left 恒
/// 落 tab 起点（源 0，zed to_point 同款）。
#[test]
fn leading_tab_click_lands_on_tab_start() {
    let lines = ["\tA", "\tAB", "\t\tX", "\t中文\tB", "\t\t\t"];
    for line in lines {
        for tab_size in [1u32, 2, 3, 4, 8] {
            let first_tab_w = expanded_len("\t", tab_size, MAX_EXP);
            for col in 0..first_tab_w {
                let (row, fold_col) = pif_tab_point_to_fold_point(line, tab_size, col, Bias::Left);
                assert_eq!(row, 0);
                assert_eq!(
                    fold_col, 0,
                    "line {line:?} tab {tab_size} col {col}：首 tab 段必须落 tab 起点（源 0）"
                );
            }
            let end = expanded_len(line, tab_size, MAX_EXP);
            for col in 0..=end + 2 {
                let (row, fold_col) = pif_tab_point_to_fold_point(line, tab_size, col, Bias::Left);
                assert_eq!(row, 0);
                // 越界列：zed 尾部公式给「行尾+余量」虚拟位（可超行长，真实
                // 鼠标路径上游已钳列）；安全上界 = 显示列自身。
                assert!(
                    fold_col <= col,
                    "line {line:?} tab {tab_size} col {col} → 越界 {fold_col}"
                );
            }
        }
    }
}

/// 点击语义钉值（zed to_point = 恒 Bias::Left）：tab 空白内任意列落 tab
/// 起点。旧行为变更点——"A\tB"（tab 4）显示列 1..5 是 tab 空白，旧发明
/// 「过半落右」在列 2..4 落 tab 之后（源 2），对齐后恒落 tab 起点（源 1）。
#[test]
fn click_bias_left_pinned_no_half_split() {
    // "A\tB"：tab 起始于列 1，下一制表位列 4 → tab 展开 3 空格，显示
    // "A   B"（A=0，空格 1..4，B=4）；tab 占源字节 1..2
    let left_cases = [
        (0u32, 0u32), // 'A'（源字节 0）
        (1, 1),       // tab 空白 → tab 起点
        (2, 1),       // tab 空白（旧：过半落右 → 2）
        (3, 1),       // tab 空白（旧：落右 → 2）
        (4, 2),       // 'B'（源字节 2）
        (5, 3),       // 越界虚拟位：zed 尾部公式 = 折叠行尾 3 + 超出显示宽余量（col5 恰在宽端 → 3）
        (6, 4),
    ];
    for (col, want) in left_cases {
        let (row, fold_col) = pif_tab_point_to_fold_point("A\tB", 4, col, Bias::Left);
        assert_eq!(row, 0);
        assert_eq!(fold_col, want, "col {col}");
    }
    // Right bias（调用方自选场景）：tab 空白内（列 2..4）落 tab 之后（源
    // 字节 2）；列 1 = tab 起点恰为前字符边界，右偏仍落前字符处源 1——zed
    // 参考/产线两版循环均在前字符处解析（expanded_bytes >= column 先断），
    // 不过 tab，实测对拍一致
    for (col, want) in [(1u32, 1u32), (2, 2), (3, 2), (4, 2)] {
        let (_, fold_col) = pif_tab_point_to_fold_point("A\tB", 4, col, Bias::Right);
        assert_eq!(fold_col, want, "Right col {col}");
    }
}
