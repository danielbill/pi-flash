//! 孤儿裁决（095-1 §6）：台账说 running，但进程已经不在了 → 视图判 `lost`。
//!
//! 触发场景：pi 被 SIGKILL / 断电 / OOM —— `session_shutdown` 不会跑，扩展
//! 的「正常退出全杀」也来不及，台账留下 `started` 没有 `settled`。PID 属于
//! detached 子进程，PF 重启后还活着就是「孤儿运行中」，死了才是 lost。
//!
//! 纪律：**只改内存视图，不写台账**（扩展是台账唯一写者；PF 追加会双写）。
//! 所以同一任务在扩展重启后可能又显示 running——下一次退出/探活会再纠正；
//! 真实终态以扩展写下的 settled 行为准。

use super::ledger::{AgentStatus, AgentTaskRow};

/// 对运行中的行做 pid 探活，返回被判 lost 的条数。
pub(crate) fn apply(rows: &mut [AgentTaskRow]) -> usize {
    let mut lost = 0;
    for row in rows.iter_mut() {
        if !row.status.is_running() {
            continue;
        }
        let alive = row
            .pid
            .map(|pid| pi_link::proc_alive::pid_alive_since(pid, row.started_at))
            .unwrap_or(false);
        if !alive {
            row.status = AgentStatus::Lost;
            row.pid = None;
            lost += 1;
        }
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
        }
    }

    #[test]
    fn dead_or_missing_pid_turns_lost() {
        let mut rows = vec![row("dead", Some(4_000_000)), row("nopid", None)];
        assert_eq!(apply(&mut rows), 2);
        assert!(
            rows.iter()
                .all(|r| r.status == AgentStatus::Lost && r.pid.is_none())
        );
    }

    #[test]
    fn live_pid_stays_running_and_terminal_rows_are_untouched() {
        let mut live = row("live", Some(std::process::id()));
        let mut done = row("done", Some(4_000_000));
        done.status = AgentStatus::Completed;
        let mut rows = vec![live.clone(), done];
        assert_eq!(apply(&mut rows), 0);
        live.status = AgentStatus::Running;
        assert_eq!(rows[0].status, AgentStatus::Running);
        assert_eq!(rows[1].status, AgentStatus::Completed);
    }
}
