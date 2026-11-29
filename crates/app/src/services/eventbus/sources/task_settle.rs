//! S1：任务/脚本终态（046 调度结算点直推）。
//!
//! 结算点（[`crate::services::scheduler::spawn_settle`]）是本进程里最权威的
//! 「一轮结束了」事实，先把它接进管道：A 期**广播**（`target = None`，无注入
//! 对象，只进台账）——095-0-B 的 TaskRegistry、046 的任务页刷新都是这条流
//! 的下游消费者，接线在各自卡里做。
//!
//! 不指定目标会话的理由：任务会话本身就是 30s 快窗退役对象（046-T/047），
//! 唤醒它会反转退役语义；任务的结果由任务域（台账/页签）呈现，不需要模型
//! 自己读自己的产出。

use crate::services::eventbus::{self, Envelope};

/// 源标识（也是 eventId 前缀）
pub(crate) const SOURCE_ID: &str = "s1.task_settle";

/// 结算发生（`origin` = 调度源 id，`job_key` = 任务/作业键，`kind` = 终态细分）。
pub(crate) fn publish(origin: &str, job_key: &str, kind: &str) {
    let event_id = format!("{SOURCE_ID}:{origin}:{job_key}:{kind}");
    eventbus::publish(
        Envelope::new(SOURCE_ID, None, event_id)
            .with_detail(format!("{origin}/{job_key} → {kind}"))
            // 结算事件 5 分钟内有意义（够一次合批 + 一次慢 UI 追平），
            // 过期说明这一轮没人关心了
            .with_ttl(std::time::Duration::from_secs(300)),
    );
}
