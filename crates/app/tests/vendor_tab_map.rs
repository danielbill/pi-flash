//! vendor gpui-component `TabExpansion::expanded_to_source` 行首 tab 下溢
//! 修复（pi-flash-0q4q，2026-12-04）的回归测试。vendor 测试目标因
//! workspace 排除（dev-dependencies 无法解析）跑不了，按惯例放 app 侧
//! （同 vendor_highlight_diff.rs）。
//!
//! 事故（真机 crash-1796337777-8744）：鼠标移入输入框，行首为 tab 的行、
//! 指针落缩进左侧——state.rs 命中反算 `saturating_sub(indent)` 把行内列
//! 打到 0，落进行首 tab 段；`expanded_to_source` 段起点旧式
//! `exp - count + 1` 因结合序先算 `exp - count`，run_before = exp+1 时
//! 0-1 下溢 panic。panic 在 Win32 window_procedure 内不可 unwind，进程
//! 直接 abort。
//! 修复：叶子函数改有界运算（`(exp+1).saturating_sub(run_before)`），
//! 非崩场景与旧实现逐位等价；段首行为对齐 zed collapse_tabs 的
//! Bias::Left（落 tab 起点）。测试缝 `pif_expanded_to_source`。

use gpui_component::input::pif_expanded_to_source;

/// zed MAX_EXPANSION_COLUMN（vendor tab_map.rs 同名常量同值）。
const MAX_EXP: u32 = 256;

struct RefExpansion {
    map: Vec<usize>,
    is_tab: Vec<bool>,
}

/// 改动前旧实现逐行照抄（build 的 map/is_tab 部分 + expanded_to_source），
/// 非崩输入对拍参照（vendor_highlight_diff 模式）。行首即 tab 的输入旧
/// 实现必下溢（事故集），不在对拍范围。
fn ref_build(line: &str, tab_size: u32, max_exp: u32) -> RefExpansion {
    let tab_size = tab_size.max(1);
    let mut map = Vec::with_capacity(line.len() + 1);
    let mut is_tab = Vec::with_capacity(line.len() + 1);
    let mut col = 0u32;
    let mut collapsed = 0usize;
    for c in line.chars() {
        let src_len = c.len_utf8();
        if c == '\t' {
            let tab_len = if (collapsed as u32) < max_exp {
                tab_size - col % tab_size
            } else {
                1
            };
            for _ in 0..tab_len {
                map.push(collapsed);
                is_tab.push(true);
            }
            col += tab_len;
        } else {
            for _ in 0..src_len {
                map.push(collapsed);
                is_tab.push(false);
            }
            col += 1;
        }
        collapsed += src_len;
    }
    map.push(collapsed);
    is_tab.push(false);
    RefExpansion { map, is_tab }
}

fn ref_expanded_to_source(exp: &RefExpansion, mut ix: usize) -> usize {
    ix = ix.min(exp.map.len().saturating_sub(1));
    let src = exp.map[ix];
    if exp.is_tab[ix] {
        let seg_start = ix - exp.is_tab[..=ix].iter().rev().take_while(|&&t| t).count() + 1;
        let seg_len = exp.is_tab[ix..].iter().take_while(|&&t| t).count() + (ix - seg_start) + 1;
        if ix - seg_start >= seg_len / 2 {
            return (src + 1).min(*exp.map.last().unwrap_or(&0));
        }
    }
    src
}

/// 事故签名：行首 tab 行、展开位置全扫（含段首 exp=0 与越尾钳取）——
/// 修复前段内前半位置 0-1 下溢 panic；修复后全位置有值，且段首恒落
/// 源 0（tab 起点，zed Bias::Left 同款）。
#[test]
fn leading_tab_all_positions_safe_and_seg_start_lands_on_tab() {
    let lines = ["\tA", "\tAB", "\t\tX", "\t中文\tB", "\t\t\t"];
    for line in lines {
        for tab_size in [1u32, 2, 3, 4, 8] {
            for exp in 0..=line.len() + 1 {
                let src = pif_expanded_to_source(line, tab_size, MAX_EXP, exp);
                assert!(
                    src <= line.len(),
                    "line {line:?} tab {tab_size} exp {exp} → 越界 {src}"
                );
            }
            assert_eq!(
                pif_expanded_to_source(line, tab_size, MAX_EXP, 0),
                0,
                "line {line:?} tab {tab_size}：段首必须落 tab 起点（源 0）"
            );
        }
    }
}

/// 半分语义钉值："\tAB"（tab_size=4）展开 map=[0,0,0,0,1,2,3]、
/// is_tab=[T,T,T,T,F,F,F]。off_in_seg ≥ seg_len/2（恒等式
/// run_after+off+1）落 tab 之后（src+1），否则落 tab 起点。
#[test]
fn half_split_pinned_expectations() {
    let cases = [
        (0usize, 0usize), // 段首（Left）
        (1, 0),           // 4 空格第 2 格，未过半（Left）
        (2, 1),           // 第 3 格，过半（Right）
        (3, 1),           // 第 4 格（Right；修复前此处 3-4 下溢）
        (4, 1),           // 非段（A）→ map[4]
        (5, 2),           // 非段（B）→ map[5]
        (6, 3),           // 哨兵 → 行尾
        (7, 3),           // 越尾钳到哨兵
    ];
    for (exp, want) in cases {
        assert_eq!(
            pif_expanded_to_source("\tAB", 4, MAX_EXP, exp),
            want,
            "exp {exp}"
        );
    }
}

/// 非崩输入与旧实现逐位对拍：修复只补下溢面，不动任何旧有定义的位置。
/// 覆盖行首非 tab / 多字节中文 / 行尾 tab / max_exp 守卫（tab 收 1 格）。
#[test]
fn no_drift_vs_old_on_non_crash_inputs() {
    let lines = [
        "A\tB",
        "AB\tCD\tEF",
        "中文\t缩进\t再缩进",
        "no tabs at all",
        "A\t",
        "abcdefg\tX",
    ];
    for line in lines {
        for tab_size in [1u32, 2, 3, 4, 8] {
            for max_exp in [1u32, 4, 256] {
                let reference = ref_build(line, tab_size, max_exp);
                for exp in 0..=line.len() + 1 {
                    assert_eq!(
                        pif_expanded_to_source(line, tab_size, max_exp, exp),
                        ref_expanded_to_source(&reference, exp),
                        "line {line:?} tab {tab_size} max_exp {max_exp} exp {exp}"
                    );
                }
            }
        }
    }
}
