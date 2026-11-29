//! 事件源（095-0 §4-A 首批两只 + 095-1 S7；S3 定时泵 / S4 子代理账本在后续卡接入）。
//!
//! 源的形状只有两种，都**不做业务判断**：
//! - 推：业务代码在既有的结算点/回调点调 [`crate::services::eventbus::publish`]
//!   （S1 任务结算走这条）；
//! - 拉：一个后台线程盯着外部世界（fs watcher），变化了就 publish（S2/S7 走这条）。
//!
//! 每个源都必须是"可独立失败"的：起不来就退回旧路径（S2 起不来 → 退回 3s
//! 轮询），总线本身不能成为功能前置。

pub(crate) mod external_append;
pub(crate) mod task_file;
pub(crate) mod task_settle;
