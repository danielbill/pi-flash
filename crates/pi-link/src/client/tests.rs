//! client spawn 参数解析单测（047-P2-1）。env 本体不在此测——edition 2024
//! 的 set_var 是 unsafe 且并行测试共享环境；parse_heap_mb 抽成纯函数直接
//! 覆盖口径，env 读取只剩一行薄封装。

use super::{DEFAULT_NODE_HEAP_MB, parse_heap_mb};

/// 三态口径：未设/非法 → None（spawn 回落缺省 3072）；"0" → Some(0) 显式
/// 禁用（≠回落）；数值容忍周边空白；负数/溢出按非法处理。
#[test]
fn heap_env_parse_three_states() {
    assert_eq!(parse_heap_mb(None), None, "未设 → 回落缺省");
    assert_eq!(
        parse_heap_mb(Some("abc")),
        None,
        "非法 → 回落缺省（不裸奔）"
    );
    assert_eq!(parse_heap_mb(Some("")), None, "空串 → 回落缺省");
    assert_eq!(parse_heap_mb(Some("-1")), None, "负数非法");
    assert_eq!(parse_heap_mb(Some(" 256 ")), Some(256), "容忍周边空白");
    assert_eq!(parse_heap_mb(Some("0")), Some(0), "0 = 显式禁用，不是缺省");
    assert_eq!(
        parse_heap_mb(Some("99999999999999999999")),
        None,
        "溢出 → 非法"
    );
}

/// 缺省值口径：spawn 未设 env 时必须插 --max-old-space-size=3072。
/// （插旗位置测试做不了——那要真 spawn node；位置约束「flag 必须在
/// cli.js 之前」由 spawn 组装处注释锁定，P2-1 验收走真机 env=256。）
#[test]
fn heap_default_is_3072() {
    assert_eq!(DEFAULT_NODE_HEAP_MB, 3072);
}

// ---- append_rolling 滚动日志（log 类内部默认：1 MiB / 至多 2 份）----

use super::append_rolling;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "pif-link-roll-{}-{}-{}",
        tag,
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).expect("tmp dir");
    d
}

/// 滚动上限：任一时刻单文件 ≤ max，且目录里至多 base.log + base.log.1 两份。
#[test]
fn rolling_never_exceeds_cap_and_two_files() {
    let dir = tmp_dir("cap");
    let max: u64 = 64;
    let line = "x".repeat(20) + "\n"; // 21B/行，几轮必滚动
    for i in 0..40 {
        append_rolling(&dir, "t", &format!("{i:>3}{line}"), max).expect("append");
    }
    let mut logs: Vec<(PathBuf, u64)> = fs::read_dir(&dir)
        .expect("read")
        .map(|e| {
            let p = e.expect("entry").path();
            let n = p.metadata().expect("meta").len();
            (p, n)
        })
        .collect();
    logs.sort();
    assert!(
        logs.len() <= 2,
        "至多 2 份，实际 {:?}",
        logs.iter().map(|(p, _)| p.file_name()).collect::<Vec<_>>()
    );
    for (p, n) in &logs {
        assert!(n <= &max, "{} 超 cap：{n} > {max}", p.display());
    }
    let _ = fs::remove_dir_all(&dir);
}

/// 滚动语义：新内容在 base.log，被顶出去的在 base.log.1；历史遗留
/// 超限 2 倍的旧文件（如上线前的 76M）不带入 .1，直接丢弃。
#[test]
fn rolling_rotation_and_legacy_drop() {
    let dir = tmp_dir("legacy");
    let max: u64 = 64;
    // 1) 遗留超限文件：首轮写直接丢弃，不 rename 进 .1
    fs::write(dir.join("t.log"), vec![b'z'; 200]).expect("seed");
    append_rolling(&dir, "t", "first\n", max).expect("append");
    assert!(!dir.join("t.log.1").exists(), "遗留超限不带入 .1");
    assert_eq!(fs::read(dir.join("t.log")).expect("cur"), b"first\n");
    // 2) 正常滚动：写满 → 旧内容顶入 .1
    let mut lines: Vec<String> = Vec::new();
    for i in 0..10 {
        let l = format!("{i:>3}{}\n", "x".repeat(18)); // 22B/行
        append_rolling(&dir, "t", &l, max).expect("append");
        lines.push(l);
    }
    let old = fs::read(dir.join("t.log.1")).expect(".1 存在");
    let cur = fs::read(dir.join("t.log")).expect("cur");
    assert!(!old.is_empty(), "滚动后 .1 有旧内容");
    let old_s = String::from_utf8_lossy(&old);
    let cur_s = String::from_utf8_lossy(&cur);
    assert!(cur_s.ends_with(&lines[9]), "cur 保留最新一行");
    assert!(!old_s.contains(&lines[9]), ".1 严格早于 cur（不含最新行）");
    assert!(old_s < cur_s, ".1 是较早的内容");
    assert_eq!(fs::read_dir(&dir).expect("read").count(), 2, "至多两份");
    let _ = fs::remove_dir_all(&dir);
}
