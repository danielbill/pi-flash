//! ext_status 呈现时限（034，2026-11-29）：条目自最后写入起 `EXT_STATUS_TTL`
//! 内可见，到点不再绘制（直接消失，无渐隐）；数据面不摘（ext 的下一次
//! 写入/摘除才变）。活跃键写入续命恒常驻——那是 actions.rs 写入路径的
//! `Instant::now()` 刷新，这里验纯函数口径（pif-ui L3 验写入路径）。

use super::*;

fn item(age: std::time::Duration, key: &str, text: &str) -> (String, String, std::time::Instant) {
    (
        key.to_string(),
        text.to_string(),
        std::time::Instant::now() - age,
    )
}

fn visible(items: &[(String, String, std::time::Instant)]) -> Vec<(String, String)> {
    ext_status_visible(
        items,
        std::time::Instant::now(),
        SessionRuntime::EXT_STATUS_TTL,
    )
}

#[test]
fn within_ttl_visible_expired_gone() {
    let ttl = SessionRuntime::EXT_STATUS_TTL;
    let items = [
        item(std::time::Duration::from_secs(1), "bac", "BAC 11:22 [..]"),
        item(ttl + std::time::Duration::from_secs(1), "stale", "old"),
    ];
    let v = visible(&items);
    // 保到达序；过线条目消失
    assert_eq!(v, vec![("bac".to_string(), "BAC 11:22 [..]".to_string())]);
}

#[test]
fn boundary_exactly_ttl_is_gone() {
    // 正好 TTL：不算窗内（< 严格比较）——到点即消失
    let items = [item(SessionRuntime::EXT_STATUS_TTL, "bac", "x")];
    assert!(visible(&items).is_empty());
}

#[test]
fn empty_text_never_visible() {
    // 空文本 = pi 的 setStatus(key, undefined) 语义前置态，恒不可见
    let items = [item(std::time::Duration::ZERO, "ghost", "")];
    assert!(visible(&items).is_empty());
}

#[test]
fn arrival_order_preserved_no_sorting_here() {
    // 排序是消费侧（footer_bar 字母序）的事，可见性过滤保到达序
    let items = [
        item(std::time::Duration::from_secs(1), "zeta", "z"),
        item(std::time::Duration::from_secs(2), "alpha", "a"),
    ];
    let v = visible(&items);
    assert_eq!(v[0].0, "zeta");
    assert_eq!(v[1].0, "alpha");
}
