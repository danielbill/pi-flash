//! 孤儿裁决（095-1 §6）：台账说 running，但进程已经不在了 → 视图判 `lost`。
//!
//! 触发场景：pi 被 SIGKILL / 断电 / OOM —— `session_shutdown` 不会跑，扩展
//! 的「正常退出全杀」也来不及，台账留下 `started` 没有 `settled`。PID 属于
//! detached 子进程，PF 重启后还活着就是「孤儿运行中」，死了才是 lost。
//!
//! 纪律（2026-12-10 修订「裁决即标记」）：翻 lost 后调用方补写
//! `settled(status=lost)` 收口行（`ledger::append_lost_markers`，append-only
//! 单行追加，不重写原行）——只对无活 runtime 的会话动手（不与扩展同刻追加）；
//! 活会话的僵尸由扩展 quit 全杀自愈（stopAll 落 settled），PF 只翻视图不动盘。
//! `"lost"` 是两侧一致的终态字面量（扩展 TERMINAL_STATUSES 含 lost）；被
//! 标记行不进显示（面板/聚合过滤 Lost）。

use super::ledger::{AgentCarrier, AgentStatus, AgentTaskRow};

/// 探活连续失败容错窗：连续这么多拍假才翻 Lost。
/// 探活连续失败容错窗：连续这么多拍假才翻 Lost。
/// 2026-12-07 事故：活任务（bash 存活 59s、正常 settle）被瞬时翻失两次，
/// 重读又恢复 running——判定在 5s 内假→真→假振荡，探针本身不可能振荡，
/// 触发源是瞬时环境扰动（时钟阶跃/AV/调度抖动等，未定）。单拍假不再直接翻，
/// 真死任务的显示代价只是延迟 ~3s。
const PROBE_FAIL_GRACE: u32 = 3;

/// 对运行中的行做身份探活，返回被判 lost 的 (taskId, carrier) 清单
/// （裁决即标记的上游：调用方拿它补写 settled(lost) 标记行）。
///
/// 判定 = 内核事实相等，不对 wall clock（wall clock 对表曾被时钟回拨击穿）：
/// - 首见：读进程内核创建时间，`≤ startedAt + 准入容差` 才锚定为该行身份
///   （挡 PID 复用/孤儿幽灵：复用进程的创建晚于落账几秒到几小时）
/// - 已锚定：创建时间与锚点相等 ⇒ 同一进程仍活着；不等 ⇒ pid 已被复用
/// - 读不到（已死/句柄失败）⇒ 失联候选；wall clock 只管显示不参与判定
pub(crate) fn apply(rows: &mut [AgentTaskRow]) -> Vec<(String, AgentCarrier)> {
    let mut lost = Vec::new();
    for row in rows.iter_mut() {
        if !row.status.is_running() {
            continue;
        }
        let verdict = row
            .pid
            .and_then(|pid| pi_link::proc_alive::pid_creation_ms(pid))
            .map(|creation| match row.first_seen_creation {
                None => {
                    if creation <= row.started_at + pi_link::proc_alive::CREATION_SLACK_MS {
                        row.first_seen_creation = Some(creation); // 锚定身份
                    }
                    row.first_seen_creation.is_some()
                }
                Some(anchor) => creation == anchor,
            })
            .unwrap_or(false);
        if verdict {
            row.probe_fails = 0;
            continue;
        }
        row.probe_fails += 1;
        if row.probe_fails < PROBE_FAIL_GRACE {
            // 容错窗内：保持 running，继续观察
            continue;
        }
        // 诊断：翻转时把探活各环节细节一并落日志（正常运行零额外开销）
        let detail = row
            .pid
            .map(|pid| pi_link::proc_alive::pid_alive_since_detail(pid, row.started_at))
            .unwrap_or_else(|| "pid=None".into());
        pf_context::log(
            "agent_tasks",
            &format!(
                "orphan flip: task={} anchor={:?} {detail}",
                row.task_id, row.first_seen_creation
            ),
        );
        row.status = AgentStatus::Lost;
        row.pid = None;
        lost.push((row.task_id.clone(), row.carrier));
    }
    lost
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::agent::ledger::AgentCarrier;

    fn row(id: &str, pid: Option<u32>) -> AgentTaskRow {
        AgentTaskRow {
            task_id: id.into(),
            carrier: AgentCarrier::Shell,
            command: "sleep 3".into(),
            description: None,
            status: AgentStatus::Running,
            pid,
            started_at: 4_102_444_800_000, // 2100：活 pid = 合法活行（创建早于落账）
            ended_at: None,
            duration_ms: None,
            exit_code: None,
            output_path: None,
            output_bytes: 0,
            probe_fails: 0,
            first_seen_creation: None,
        }
    }

    #[test]
    fn dead_or_missing_pid_turns_lost_after_grace() {
        let mut rows = vec![row("dead", Some(4_000_000)), row("nopid", None)];
        // 容错窗内：前两拍失败不翻
        assert_eq!(apply(&mut rows).len(), 0);
        assert_eq!(apply(&mut rows).len(), 0);
        assert!(rows.iter().all(|r| r.status == AgentStatus::Running));
        // 连续第 PROBE_FAIL_GRACE 拍假才翻
        assert_eq!(apply(&mut rows).len(), 2);
        assert!(rows.iter().all(|r| r.status == AgentStatus::Lost));
    }

    #[test]
    fn transient_probe_failure_recovers() {
        // 对死 pid 失败一拍（计数累积），换活 pid 后应锚定身份并清零恢复
        let mut rows = vec![row("t", Some(4_000_000))];
        assert_eq!(apply(&mut rows).len(), 0);
        assert_eq!(rows[0].probe_fails, 1);
        rows[0].pid = Some(std::process::id());
        assert_eq!(apply(&mut rows).len(), 0);
        assert_eq!(rows[0].probe_fails, 0);
        assert_eq!(rows[0].status, AgentStatus::Running);
        // 内核身份已锚定，后续不再对 wall clock
        assert!(rows[0].first_seen_creation.is_some());
    }

    #[test]
    fn identity_mismatch_is_reuse_not_alive() {
        // 锚点被手工写错（等价于 pid 被换成了别的进程）：创建时间不等 ⇒ 复用
        let me = std::process::id();
        let real = pi_link::proc_alive::pid_creation_ms(me).unwrap();
        let mut rows = vec![row("t", Some(me))];
        rows[0].first_seen_creation = Some(real + 5_000);
        assert_eq!(apply(&mut rows).len(), 0);
        assert_eq!(apply(&mut rows).len(), 0);
        assert_eq!(apply(&mut rows).len(), 1, "锚点失配 ≠ 活着");
        assert_eq!(rows[0].status, AgentStatus::Lost);
    }

    #[test]
    fn admission_rejects_post_ledger_creation() {
        // 孤儿首见准入：进程创建晚于落账太多 ⇒ 复用幽灵，不锚定、判失联
        // （2026-12-03 事故口径：msedge 复用 3488）
        let mut rows = vec![row("t", Some(std::process::id()))];
        rows[0].started_at = 0; // 1970：自身创建必晚于它
        assert_eq!(apply(&mut rows).len(), 0);
        assert!(rows[0].first_seen_creation.is_none(), "拒绝锚定");
        assert_eq!(apply(&mut rows).len(), 0);
        assert_eq!(apply(&mut rows).len(), 1);
        assert_eq!(rows[0].status, AgentStatus::Lost);
    }

    #[test]
    fn live_pid_stays_running_and_terminal_rows_are_untouched() {
        let mut live = row("live", Some(std::process::id()));
        let mut done = row("done", Some(4_000_000));
        done.status = AgentStatus::Completed;
        let mut rows = vec![live.clone(), done];
        assert_eq!(apply(&mut rows).len(), 0);
        live.status = AgentStatus::Running;
        assert_eq!(rows[0].status, AgentStatus::Running);
        assert_eq!(rows[1].status, AgentStatus::Completed);
    }
}
