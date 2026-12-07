//! 进程存活探活（095-1 §6 孤儿裁决）：台账里 `running` 的任务，pid 还活着
//! 就是「孤儿运行中」（pi 崩了但 detached 子进程还在跑），死了才判 `lost`。
//!
//! 为什么是 OpenProcess 而不是 `tasklist`：探活会在面板每次打开/事件到达时
//! 跑，起子进程既慢（几十 ms）又会刷一屏控制台窗口；OpenProcess 是微秒级
//! 系统调用，且**不需要** PROCESS_VM_READ 之类敏感权限。
//!
//! 已知自限（照抄口径，别当 PID 所有权证明）：
//! - PID 复用已用 [`pid_alive_since`] 收窄（2026-12-03 真机事故：遗留
//!   running 行 pid=3488 被复用成 msedge，重启后 topbar 幽灵「后台任务 1」
//!   ——单看存活不够，比对进程创建时间）；
//! - Windows 上访问被拒（别的用户/受保护进程）返回 `false`——宁可把活任务
//!   标成 lost，也好过永远显示「运行中」骗人；
//! - 探活只用于**视图裁决**，绝不改写台账（扩展是台账唯一写者）。

/// 诊断版：返回与 [`pid_alive_since`] 同判定的结果 + 各环节细节（只在裁决翻转时打日志用）。
pub fn pid_alive_since_detail(pid: u32, started_at_ms: i64) -> String {
    let mut parts = vec![format!("pid={pid} started_at={started_at_ms}")];
    if !pid_alive(pid) {
        parts.push("pid_alive=false".into());
        return parts.join(" ");
    }
    parts.push("pid_alive=true".into());
    #[cfg(windows)]
    {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
        use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess};
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                parts.push("open2=null".into());
                return parts.join(" ");
            }
            let zero = || FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            };
            let (mut creation, mut exit, mut kernel, mut user) = (zero(), zero(), zero(), zero());
            let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user);
            CloseHandle(handle);
            let ft_ms = |f: &FILETIME| {
                (((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64) / 10_000
                    - 11_644_473_600_000
            };
            let c = ft_ms(&creation);
            parts.push(format!(
                "times_ok={ok} creation={c} delta={} gate={}",
                c - started_at_ms,
                c <= started_at_ms + CREATION_SLACK_MS
            ));
        }
    }
    #[cfg(not(windows))]
    parts.push("non-windows: alive".into());
    parts.join(" ")
}

/// pid 是否存活。`pid == 0` 恒 false（台账里 0 = 没记到 pid）。
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        // PROCESS_QUERY_LIMITED_INFORMATION（Vista+）：只读退出码所需的最小权限
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        // STILL_ACTIVE（NTSTATUS 259）：进程还活着时 GetExitCodeProcess 的返回值
        const STILL_ACTIVE: u32 = 259;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess};
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return false;
            }
            let mut code: u32 = 0;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == STILL_ACTIVE
        }
    }
    #[cfg(not(windows))]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
}

/// pid 的内核创建时间（unix ms）。拿不到（已死/权限/时序失败）返回 None。
/// 创建时间是进程终生的固定属性（内核快照），不受后续时钟步进影响——
/// 同一 pid 两次读取相等即同一进程，这是比 wall clock 对表更硬的身份判据。
pub fn pid_creation_ms(pid: u32) -> Option<i64> {
    if !pid_alive(pid) {
        return None;
    }
    #[cfg(windows)]
    {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
        use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess};
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return None;
            }
            let zero = || FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            };
            let (mut creation, mut exit, mut kernel, mut user) = (zero(), zero(), zero(), zero());
            let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user);
            CloseHandle(handle);
            if ok == 0 {
                return None;
            }
            // FILETIME（100ns since 1601-01-01）→ unix ms
            Some(
                (((creation.dwHighDateTime as i64) << 32) | creation.dwLowDateTime as i64) / 10_000
                    - 11_644_473_600_000,
            )
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        None
    }
}

/// pid 是否存活且**进程创建时间不晚于 `started_at_ms` 加时钟容差**——PID 复用
/// 防线：台账行的宿主（pi 进程）创建必然早于任务落账（先启动后跑任务）；若
/// 该 pid 现在指向的进程创建于落账之后，必是宿主死后系统把号复用给了新进程。
/// 拿不到创建时间（权限/已死）按死算，口径同 [`pid_alive`]。
///
/// 时钟容差 [`CREATION_SLACK_MS`]：2026-12-07 真机事故（活任务被误判失联）
/// 最可疑触发源——`created ≤ startedAt` 在「spawn→落账」仅相差几 ms 的窗口内
/// 被一次微小系统时钟回拨击穿（Hyper-V/VM 宿主会静默校正客机时钟），门被
/// 击穿后每拍探活全败，直到 settled 收口。真实 PID 复用的创建时间晚于落账
/// 几秒到几小时，1.5s 容差不损失复用防线。
/// 首见准入容差：孤儿场景（PF 重启后无锚点可依）首见时，进程创建时间
/// 不得晚于台账落账太多——真实 PID 复用的创建晚于落账几秒到几小时。
/// 稳态判定不使用任何 wall clock（内核对内核相等），此容差只在锚定那一次生效。
pub const CREATION_SLACK_MS: i64 = 1_500;

pub fn pid_alive_since(pid: u32, started_at_ms: i64) -> bool {
    if !pid_alive(pid) {
        return false;
    }
    #[cfg(windows)]
    {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
        use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess};
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return false;
            }
            let zero = || FILETIME {
                dwLowDateTime: 0,
                dwHighDateTime: 0,
            };
            let (mut creation, mut exit, mut kernel, mut user) = (zero(), zero(), zero(), zero());
            let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user);
            CloseHandle(handle);
            if ok == 0 {
                return false;
            }
            // FILETIME（100ns since 1601-01-01）→ unix ms
            let ft_ms = |f: &FILETIME| {
                (((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64) / 10_000
                    - 11_644_473_600_000
            };
            ft_ms(&creation) <= started_at_ms + CREATION_SLACK_MS
        }
    }
    #[cfg(not(windows))]
    {
        let _ = started_at_ms;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_process_is_alive() {
        assert!(pid_alive(std::process::id()));
    }

    #[test]
    fn zero_and_absurd_pids_are_not_alive() {
        assert!(!pid_alive(0));
        // 4_000_000 超出 Windows pid 常见范围（且远大于当前系统 pid 上限）
        assert!(!pid_alive(4_000_000));
    }

    #[test]
    fn creation_time_gate_rules_out_reused_pid() {
        let me = std::process::id();
        // started_at=0（1970）：自身进程创建于测试运行时，必晚于落账时刻
        // → 按复用判死（真机事故口径：msedge 复用 3488）
        assert!(!pid_alive_since(me, 0));
        // started_at=远未来：创建必早于落账 → 合法活行
        assert!(pid_alive_since(me, 4_102_444_800_000));
        // 死 pid 无论何判均死
        assert!(!pid_alive_since(4_000_000, 4_102_444_800_000));
    }
}
