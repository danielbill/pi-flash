//! 瘦事件信封（095-0 §4-A；字段口径采纳 100-0 §4 的事件协议）。
//!
//! 三条硬规矩：
//! 1. **不携带内容**——只有类型 / 编号 / 引用（`detail`）。内容由消费方
//!    自己去读事实源（会话文件、`tasks.jsonl`），总线不搬 payload；
//! 2. **eventId 幂等**——同一编号在 [`super::EVENT_ID_TTL`] 内重复进来直接丢
//!    （双发兜底、重连重放都靠它）；
//! 3. **TTL 过期即丢**——`ttl` 只管「这条事件还有没有意义」，不是重试期限；
//!    过期事件在合批窗口结束时统一丢弃，不投递、不记账。

use std::time::{Duration, Instant};

/// 投递语义：总线的 `target` 只说「投给谁」，这里说「投过去做什么」。
///
/// PF 本地扩展（100-0 §4 只定义了「唤醒」一种）：
/// - S2 外部追加只需要目标会话重读磁盘尾部，注入一条消息反而是污染；
/// - 095-1 S7 的 `task.started` / `task.updated` 只喂任务视图（T3），既不该注入
///   也不该触发会话重读——单列 `View`，唤醒器只记账。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// 唤醒：摘要注入目标会话，让 pi 开新一轮
    Wake,
    /// 刷新：只让目标会话重读磁盘尾部（S2 外部追加），不注入任何文本
    Refresh,
    /// 视图：只进台账/视图投影，不注入、不惊动会话（任务 started/updated）
    View,
}

/// 一条瘦事件。
#[derive(Clone, Debug)]
pub(crate) struct Envelope {
    /// 全局唯一编号（源自造，同编号重发 = 幂等丢弃）
    pub(crate) event_id: String,
    /// 事件类型（`"s2.external_append"` 这类源前缀 + 语义）
    pub(crate) kind: &'static str,
    /// 目标会话（池键或会话文件路径）；`None` = 广播（无注入对象，只记账）
    pub(crate) target: Option<String>,
    /// 分支代号（095-0-C 的 fencing 用；A 期恒 0）。`gen` 是 Rust 关键字，
    /// 故按设计稿的字段名写成 `branch_gen`。
    pub(crate) branch_gen: u64,
    /// 意义有效期：合批结束仍未投递即丢弃
    pub(crate) ttl: Option<Duration>,
    /// 引用（会话路径 / `task:sched:<key>` / 任务 id 之类，注入文本里带上供模型自查）
    pub(crate) detail: Option<String>,
    pub(crate) delivery: Delivery,
    /// 入总线时刻（TTL 从这一刻算）
    created: Instant,
}

impl Envelope {
    pub(crate) fn new(kind: &'static str, target: Option<String>, event_id: String) -> Self {
        Self {
            event_id,
            kind,
            target,
            branch_gen: 0,
            ttl: None,
            detail: None,
            delivery: Delivery::Wake,
            created: Instant::now(),
        }
    }

    pub(crate) fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = Some(ttl);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_branch_gen(mut self, branch_gen: u64) -> Self {
        self.branch_gen = branch_gen;
        self
    }

    pub(crate) fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub(crate) fn with_delivery(mut self, delivery: Delivery) -> Self {
        self.delivery = delivery;
        self
    }

    /// TTL 判定（None = 永不过期）
    pub(crate) fn expired(&self, now: Instant) -> bool {
        match self.ttl {
            Some(ttl) => now.duration_since(self.created) >= ttl,
            None => false,
        }
    }

    /// 从入总线到现在的时长（唤醒路径延迟，095-1 §10 预算 p95 < 1.5s）。
    pub(crate) fn age(&self) -> Duration {
        self.created.elapsed()
    }

    /// 注入正文：模型看到的一行摘要。**只带定位信息**，不带内容——
    /// 想深看就照 `detail` 去读事实源（会话 transcript / 任务台账）。
    pub(crate) fn wake_text(&self) -> String {
        match &self.detail {
            Some(d) => format!("[PF 事件|{}|{}] {d}", self.kind, self.event_id),
            None => format!("[PF 事件|{}|{}]", self.kind, self.event_id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ttl_expiry_only_when_set() {
        let now = Instant::now();
        let no_ttl = Envelope::new("t", None, "e1".into());
        assert!(!no_ttl.expired(now + Duration::from_secs(3600)));

        let short = Envelope::new("t", None, "e2".into()).with_ttl(Duration::from_millis(1));
        std::thread::sleep(Duration::from_millis(5));
        assert!(short.expired(Instant::now()));
    }

    #[test]
    fn wake_text_carries_locator_not_payload() {
        let ev = Envelope::new("task.settled", None, "s1:abc".into()).with_detail("task:sched:t1");
        assert_eq!(
            ev.wake_text(),
            "[PF 事件|task.settled|s1:abc] task:sched:t1"
        );
        let bare = Envelope::new("task.settled", None, "s1:abc".into());
        assert_eq!(bare.wake_text(), "[PF 事件|task.settled|s1:abc]");
    }
}
