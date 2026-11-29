//! ext_status 呈现时限（034，2026-11-29）：条目自最后写入起 `EXT_STATUS_TTL`
//! 内可见，到点直接消失（无渐隐；到点唤醒 timer 见 `arm_status_expiry`——
//! 排程只认未到期条目，0 延迟自旋事故修在 `next_status_expiry`）；数据面不摘
//! （ext 的下一次写入/摘除才变）。持续刷新的键写入续命恒常驻——那是
//! actions.rs 写入路径的 `Instant::now()` 刷新，这里验纯函数口径（pif-ui L3
//! 验写入路径）。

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
fn next_expiry_ignores_expired_items_no_busy_spin() {
    // busy 自旋回归闸（首版事故：app 卡死，2026-11-29）：过期条目留在数据
    // 面不摘，若排程认它，min(at+TTL) 永远在过去 → 0 延迟 timer → 醒来→
    // notify→重排→……死循环。只剩过期条目 = 无未来到期 = 不排程
    let ttl = SessionRuntime::EXT_STATUS_TTL;
    let now = std::time::Instant::now();
    let only_expired = [(
        "bac".to_string(),
        "x".to_string(),
        now - ttl - std::time::Duration::from_secs(1),
    )];
    assert_eq!(next_status_expiry(&only_expired, now, ttl), None);
}

#[test]
fn next_expiry_is_earliest_future() {
    let ttl = SessionRuntime::EXT_STATUS_TTL;
    let now = std::time::Instant::now();
    // 统一基准：条目时刻必须从同一个 now 推导，各自 now() 的时钟偏移会让
    // 精确相等断言脆断
    let mk = |age: std::time::Duration, key: &str, text: &str| {
        (key.to_string(), text.to_string(), now - age)
    };
    let items = [
        mk(std::time::Duration::from_secs(3), "a", "x"), // 到期 now + (TTL−3)
        mk(std::time::Duration::from_secs(1), "b", "y"), // 到期 now + (TTL−1)
        mk(ttl + std::time::Duration::from_secs(5), "c", "z"), // 已过期
    ];
    let next = next_status_expiry(&items, now, ttl).unwrap();
    assert_eq!(next, now + ttl - std::time::Duration::from_secs(3));
    assert!(next > now, "排程时刻必须严格在未来（0 延迟自旋的根因）");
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
