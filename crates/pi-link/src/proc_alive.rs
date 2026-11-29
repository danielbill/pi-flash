//! 进程存活探活（095-1 §6 孤儿裁决）：台账里 `running` 的任务，pid 还活着
//! 就是「孤儿运行中」（pi 崩了但 detached 子进程还在跑），死了才判 `lost`。
//!
//! 为什么是 OpenProcess 而不是 `tasklist`：探活会在面板每次打开/事件到达时
//! 跑，起子进程既慢（几十 ms）又会刷一屏控制台窗口；OpenProcess 是微秒级
//! 系统调用，且**不需要** PROCESS_VM_READ 之类敏感权限。
//!
//! 已知自限（照抄口径，别当 PID 所有权证明）：
//! - PID 会被系统复用：判活只能回答「这个号现在有活进程」，不能证明它还是
//!   那个 bash。任务短命（分钟级）+ 台账带 startedAt，实际碰撞概率可忽略；
//! - Windows 上访问被拒（别的用户/受保护进程）返回 `false`——宁可把活任务
//!   标成 lost，也好过永远显示「运行中」骗人；
//! - 探活只用于**视图裁决**，绝不改写台账（扩展是台账唯一写者）。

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
}
