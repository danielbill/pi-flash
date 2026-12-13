//! 047-内存削减：空闲退役独立模块——进程 + runtime 实体 + transcript
//! 一起弃（回开走 open_session 的磁盘 tail 秒开路径，与冷启动同一条路）。
//!
//! 定位：这是**内存回收**（何时释放），不是内存管理全域——预算化缓存、
//! 虚拟化、节流等管理纪律仍在各自域（047 文档钉口径），本模块只管退役
//! 决策与执行。
//!
//! 口径（2026-12-02 拍板，演进自 2026-11-24 双窗）：
//! - 参数**模块内定，不进 app_settings**——内存策略不是用户决策面；
//! - **失焦短窗**：池内会话除 active 外皆已失焦（active_key 硬闸保前台），
//!   通用会话失焦且空闲 [`IDLE_RETIRE_SECS`]（60s）即连实体退役；定时任务
//!   会话 [`TASK_IDLE_RETIRE_SECS`]（30s）——任务结算后驱动体内存无消费者
//!   且页签已关（046-T：任务页签开着 = 页面上有消费者，用户可能回来
//!   插话，按通用窗待遇；关了才落回 30s 快窗），30s 即弃，零 UX 回退；
//!   回看/续聊走 [`Chat::open_task_session`] 可交互重开（不再走 observer）；
//! - **切走不废后台任务**（2026-12-02 用户定案）：`agent_running` 硬闸挡
//!   运行中会话，且 pump 每事件批都 touch（last_activity 持续刷新）——
//!   切走的会话继续跑到跑完，跑完时刻起算短窗再退；重开走 tail 秒开
//!   + ensure_spawned 重连（发送链自动），消息全在磁盘不丢；
//! - 任务会话**跳过**扩展阻塞件保护窗：任务无输入通道，阻塞件永远无人
//!   兑现（放弃是必然），留着只会把 30s 快窗钉回保护窗时长；
//! - 豁免闸不变：`agent_running`（跑着不动）、`has_live_service`（090-6
//!   插件轮询会话，杀进程 = 远程消息没人收 → icon 假绿）、`active_key`
//!   （前台永不退役）、无进程不退役（observer 观察窗永不 spawn，天然豁免
//!   ——驻留期 = tab 打开期，释放靠 close_observer_tab 纯 drop）。

use std::time::Duration;

use super::runtime::ExtPending;
use crate::Chat;

// ---------------------------------------------------------------------------
// 参数（模块内配置——非用户设置；改动需带 047 文档同步）
// ---------------------------------------------------------------------------

/// 通用空闲退役窗（秒）：非 active 用户会话空闲超过此值即连实体退役。
/// 60s 失焦短窗（2026-12-02）：实测每退役会话还 ~110MB 进程常驻
/// （node 基线 ~50 + pi 模块图 ~75，SDK/RPC 同价），600s 意味着翻看
/// 过的历史会话驻留十分钟；60s 内回切零感知，超窗回切走 tail 秒开。
pub(crate) const IDLE_RETIRE_SECS: u64 = 60;
/// 定时任务会话退役窗（秒，046）：结算后 30s 即弃。
pub(crate) const TASK_IDLE_RETIRE_SECS: u64 = 30;
/// 扩展阻塞件保护窗（秒，047 P0-4）：对齐通用窗（「一个空闲周期」）——
/// 超窗未兑现 = 泵死扩展或用户已放弃，不再钉死退役。
pub(crate) const EXT_BLOCKING_TTL_SECS: u64 = IDLE_RETIRE_SECS;
/// 泵 tick（秒）：≤ 任务窗，保证 30s 快窗不被 tick 粒度稀释到翻倍以上。
pub(crate) const TICK_SECS: u64 = 30;

/// 双窗口径：任务派发铸造的会话（`task_owned`）默认走任务窗；页签开着
/// 时（`task_tab_open`，046-T）按通用窗待遇——页面上有消费者。其余走
/// 通用窗。
pub(crate) fn idle_cap_for(task_owned: bool) -> Duration {
    if task_owned {
        Duration::from_secs(TASK_IDLE_RETIRE_SECS)
    } else {
        Duration::from_secs(IDLE_RETIRE_SECS)
    }
}

// ---------------------------------------------------------------------------
// 退役闸
// ---------------------------------------------------------------------------

/// 事件批次是否算「活动」（pump 据此重置空闲窗）。
///
/// **状态类扩展推送不算活动**（048-T5 真机实测）：usage / 配额类扩展每 ~60s
/// 给**所有**会话（含停放会话）推一批 setStatus / setWidget，泵此前对任何批次
/// 无条件 `touch()` → 停放会话 idle 被反复重置（实测 22.5→52.5→22.8→52.8…
/// 永远过不了 60s 窗）→ 047 的空闲退役在该场景**全程失效**，任何存活 >60s
/// 的会话永不退役。口径：只有「非状态类」事件才算活动；阻塞件（select /
/// confirm / input / editor）照算——它要求用户应答，靠 `ext_queue` 保护窗
/// （[`ext_queue_allows_retire`]）兜底，不靠持续 touch。
/// 消费方 = `runtime/pump.rs`（每批一次）。
pub(crate) fn batch_counts_as_activity(events: &[pi_link::protocol::Event]) -> bool {
    events.iter().any(|e| !is_ext_status_push(e))
}

/// 周期性扩展状态推送：`setStatus` / `setWidget` / `setTitle` /
/// `setEditorText` / `notify`（[`ExtUiMethod::is_blocking`] 为假即此族）。
fn is_ext_status_push(ev: &pi_link::protocol::Event) -> bool {
    matches!(ev, pi_link::protocol::Event::ExtensionUi(req) if !req.method.is_blocking())
}

/// 扩展阻塞件拦退役闸（自 session/runtime/mod.rs 迁入）：无保护窗内的未兑现
/// 阻塞件即放行；fire-and-forget 从不拦（黄点事故口径）。消费方 = [`retire_due`]。
pub(crate) fn ext_queue_allows_retire(q: &[ExtPending]) -> bool {
    let ttl = Duration::from_secs(EXT_BLOCKING_TTL_SECS);
    q.iter()
        .all(|p| !p.req.method.is_blocking() || p.at.elapsed() >= ttl)
}

/// 退役判定（纯函数，单测钉死）：`idle` = `last_activity.elapsed()`
///（agent 流式运行期间 pump 每事件批 touch，天然凑不够窗；加上
/// `agent_running` 硬闸，切走的工作中会话双保险不退役）。硬闸
///（运行中 / 活插件 / 无进程）先挡，再看窗口，最后阻塞件保护窗
/// （任务页签关着的任务会话跳过——见模块头注释）。`task_tab_open` =
/// 该会话有 [`crate::PanelTab::Task`] 页签开着（046-T）：任务窗只在页签
/// 关闭后生效，开着按通用窗待遇（阻塞件保护窗同样恢复）。
/// - `subagents_running`（2026-12）：有 Running 子代理硬门禁——后台派发
/// 的子代理活着就绝不能退（否则 pi 侧车被杀 → 子代理陪葬 →
/// subagent-completion 永不到 → 面板行幽灵 Running）。
pub(crate) fn retire_due(
    task_owned: bool,
    task_tab_open: bool,
    agent_running: bool,
    has_process: bool,
    live_service: bool,
    idle: Duration,
    ext_queue: &[ExtPending],
    subagents_running: bool,
) -> bool {
    let fast = task_owned && !task_tab_open;
    if agent_running || subagents_running || live_service || !has_process {
        return false;
    }
    if idle <= idle_cap_for(fast) {
        return false;
    }
    fast || ext_queue_allows_retire(ext_queue)
}

// ---------------------------------------------------------------------------
// 泵（自 startup/pumps.rs 迁入：机制跟域走，启动只负责拉起）
// ---------------------------------------------------------------------------

/// 台架诊断开关（048-T5 定位「退役永不触发」用的三打点，保留为常规排查件）：
/// `PI_FLASH_RETIRE_DEBUG=1` 时泵心跳 + 逐闸打点进 stderr，默认零开销。
fn retire_debug() -> bool {
    std::env::var("PI_FLASH_RETIRE_DEBUG").as_deref() == Ok("1")
}

/// 空闲退役泵：`TICK_SECS` 一跳，先收集后摘除（退役即 drop 实体，不在遍历
/// 中动 map）。transcript（消息含工具结果全文、system_msgs 含整份系统提示词）
/// 随实体释放，是长跑内存的大头；清单/psp 标记/tab 标题快照不动。
pub(crate) fn spawn_idle_retire(cx: &mut gpui::Context<Chat>) {
    if retire_debug() {
        eprintln!("[retire-pump] spawn_idle_retire called");
    }
    cx.spawn(async move |this, cx| {
        if retire_debug() {
            eprintln!("[retire-pump] async body entered");
        }
        loop {
            cx.background_executor()
                .timer(Duration::from_secs(TICK_SECS))
                .await;
            let dbg = retire_debug();
            if dbg {
                eprintln!("[retire-pump] tick");
            }
            let ok = this
                .update(cx, |chat, cx| {
                    let mut retire: Vec<String> = Vec::new();
                    for (key, rt) in &chat.pool.runtimes {
                        if *key == chat.pool.active_key {
                            continue; // 活跃会话永不退役
                        }
                        // 046 轮终 ≠ 运行终（tasks/run.rs on_turn_settled）：
                        // 运行未结算的任务会话不退役——结算正等后台活（子代
                        // 理之外的载体不在 subagents_running 门禁里，如 095-1
                        // 异步任务），退役杀进程 = 后台活陪葬、轮终永不到
                        if chat.tasks.pending.contains_key(key) {
                            continue;
                        }
                        let due = {
                            // 执行域豁免（90-6）：该会话挂着绑定中的插件实例
                            // 时，pi 进程 = 轮询器本体；回收它 = 远程消息没人
                            // 收、ui.json 的绑定指针却还在 → icon 假绿
                            //（2026-10-30 真机「发消息收不到」主因之一）。
                            // 046-T 页签开合先行查（不可变借用，顺序在
                            // has_live_service 的 &mut 之前）。
                            let tab_open = chat.ws.panel_tabs.iter().any(
                                |t| matches!(t, crate::PanelTab::Task { key: k } if *k == *key),
                            );
                            // 095-0-A：有未兑现唤醒（刚注入 / 重开待投）的会话
                            // 与活插件同待遇——否则「唤醒 → 30s 任务快窗又退
                            // 役 → 再唤醒」会打成循环，刚投的消息跟着消失。
                            let live_service =
                                chat.has_live_service(key, cx) || chat.wake_exempt(key);
                            let r = rt.read(cx);
                            let due = retire_due(
                                r.task_owned,
                                tab_open,
                                r.agent_running,
                                r.agent.session.is_some(),
                                live_service,
                                r.last_activity.elapsed(),
                                &r.ext_queue,
                                r.subagents.running_count() > 0,
                            );
                            // 台架诊断（048-T5）：PI_FLASH_RETIRE_DEBUG=1 时逐闸打点
                            if dbg {
                                let blocking = r.ext_queue.iter().any(|p| p.req.method.is_blocking());
                                eprintln!(
                                    "[retire-dbg] key={key} agent_running={} has_process={} live={} idle={:?} extq={} blocking={} sub={} task_owned={} tab={} due={due}",
                                    r.agent_running,
                                    r.agent.session.is_some(),
                                    live_service,
                                    r.last_activity.elapsed(),
                                    r.ext_queue.len(),
                                    blocking,
                                    r.subagents.running_count(),
                                    r.task_owned,
                                    tab_open,
                                );
                            }
                            due
                        };
                        if due {
                            retire.push(key.clone());
                        }
                    }
                    for key in retire {
                        if let Some(rt) = chat.pool.runtimes.remove(&key) {
                            rt.update(cx, |r2, _| r2.shutdown_process());
                            // rt 在此 drop：transcript 随实体释放；
                            // session_tail_cache 不动，供秒开回切
                        }
                    }
                })
                .is_ok();
            if !ok {
                break;
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(blocking: bool, age: Duration) -> Vec<ExtPending> {
        let method = if blocking {
            pi_link::protocol::ExtUiMethod::Select {
                title: "t".into(),
                options: vec!["a".into()],
            }
        } else {
            pi_link::protocol::ExtUiMethod::Notify {
                message: "m".into(),
                notify_type: None,
            }
        };
        vec![ExtPending {
            at: std::time::Instant::now() - age,
            req: pi_link::protocol::ExtensionUiRequest {
                id: "r1".into(),
                method,
            },
        }]
    }

    #[test]
    fn dual_idle_windows() {
        assert_eq!(idle_cap_for(false), Duration::from_secs(60));
        assert_eq!(idle_cap_for(true), Duration::from_secs(30));
    }

    #[test]
    fn hard_gates_block_regardless_of_idle() {
        let long = Duration::from_secs(3600);
        assert!(!retire_due(
            false,
            false,
            true,
            true,
            false,
            long,
            &[],
            false
        ));
        assert!(!retire_due(
            false,
            false,
            false,
            true,
            true,
            long,
            &[],
            false
        ));
        // 无进程不退役：observer 观察窗永不 spawn，天然豁免——
        // 驻留期 = tab 打开期，释放靠 close_observer_tab。
        assert!(!retire_due(
            false,
            false,
            false,
            false,
            false,
            long,
            &[],
            false
        ));
        // 有 Running 子代理不退役（2026-12）：父会话空闲 ≠ 活干完了，
        // 后台派发的子代理还挂在 pi 进程树下
        assert!(!retire_due(
            false,
            false,
            false,
            true,
            false,
            long,
            &[],
            true
        ));
    }

    #[test]
    fn general_window_respects_blocking_ttl() {
        let fresh = Duration::from_secs(59);
        let stale = Duration::from_secs(61);
        // 通用窗内不退
        assert!(!retire_due(
            false,
            false,
            false,
            true,
            false,
            fresh,
            &[],
            false
        ));
        // 通用窗外 + 新鲜阻塞件拦（P0-4）
        assert!(!retire_due(
            false,
            false,
            false,
            true,
            false,
            stale,
            &q(true, Duration::ZERO),
            false
        ));
        // 通用窗外 + 无阻塞件放行
        assert!(retire_due(
            false,
            false,
            false,
            true,
            false,
            stale,
            &[],
            false
        ));
    }

    #[test]
    fn task_window_discards_fast_and_skips_blocking_ttl() {
        // 任务窗内不退（哪怕刚好过通用窗的一半）
        assert!(!retire_due(
            true,
            false,
            false,
            true,
            false,
            Duration::from_secs(29),
            &[],
            false
        ));
        // 任务窗外即退——新鲜阻塞件不拦（页签关着 = 无消费者，放弃是必然）
        assert!(retire_due(
            true,
            false,
            false,
            true,
            false,
            Duration::from_secs(31),
            &q(true, Duration::ZERO),
            false
        ));
    }

    #[test]
    fn task_tab_open_upgrades_to_general_window() {
        // 046-T：页签开着 = 有消费者，按通用窗待遇（阻塞件保护窗同步恢复）
        let fresh = Duration::from_secs(59);
        let stale = Duration::from_secs(61);
        assert!(!retire_due(
            true,
            true,
            false,
            true,
            false,
            fresh,
            &[],
            false
        ));
        // 通用窗外 + 新鲜阻塞件拦（页签开着恢复保护窗）
        assert!(!retire_due(
            true,
            true,
            false,
            true,
            false,
            stale,
            &q(true, Duration::ZERO),
            false
        ));
        // 通用窗外 + 无阻塞件放行
        assert!(retire_due(
            true,
            true,
            false,
            true,
            false,
            stale,
            &[],
            false
        ));
    }
}
