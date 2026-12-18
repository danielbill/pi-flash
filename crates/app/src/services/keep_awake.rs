//! 防休眠（keep-awake）：设置-其他「防休眠」全局开关（ZCode
//! `keepAwakeWhileRunning` parity）。开 = 主进程持续持有
//! `ES_CONTINUOUS | ES_SYSTEM_REQUIRED`，阻止系统**闲置**休眠；同 ZCode
//! `prevent-app-suspension` 语义，防不了合盖/手动睡眠。非 Windows no-op。
//!
//! Win32 语义要点：`ES_CONTINUOUS` 的电源请求**挂在调用线程**上，线程退出
//! 即失效——所有调用点（boot / 设置开关）都在 gpui 主线程（进程生命周期
//! 最长的线程），一致性由「只在主线程调用」约定保证，见 set_enabled 文档。

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
const ES_CONTINUOUS: u32 = 0x8000_0000;
#[cfg(windows)]
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

/// 当前持有态（幂等判定 + 诊断用；真源仍是 OS 侧请求，这里只镜像意图）。
#[cfg(windows)]
static HELD: AtomicBool = AtomicBool::new(false);

/// 设置开关变更 / 启动时调用：on = 阻止系统闲置休眠；off = 恢复系统电源策略。
///
/// 幂等：与当前持有态相同则零 API 调用。**必须在主线程调用**（`ES_CONTINUOUS`
/// 挂调用线程；boot 与设置回调本就在主线程）。返回调用后的持有态。
#[allow(unused_variables)]
pub(crate) fn set_enabled(on: bool) -> bool {
    #[cfg(windows)]
    {
        if on == HELD.load(Ordering::Relaxed) {
            return on;
        }
        use windows::Win32::System::Power::{EXECUTION_STATE, SetThreadExecutionState};
        let flags = if on {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        // SAFETY: 无指针参数；仅调整本线程的电源请求，不影响系统全局状态。
        let prev = unsafe { SetThreadExecutionState(EXECUTION_STATE(flags)) };
        HELD.store(on, Ordering::Relaxed);
        if prev.0 == 0 {
            // 失败（极罕见）：不镜像成功态，下次开关再试。
            HELD.store(false, Ordering::Relaxed);
        }
        // release 零输出门禁：状态行只在 debug 构建打印（同 startup 约定）。
        if cfg!(debug_assertions) {
            eprintln!(
                "[keep-awake] {} (prev={:#x})",
                if on { "started" } else { "stopped" },
                prev.0
            );
        }
        HELD.load(Ordering::Relaxed)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::set_enabled;

    #[test]
    fn toggle_is_idempotent() {
        // 非 Windows 恒 false（no-op）；Windows 上两次同向调用结果一致。
        let a = set_enabled(true);
        let b = set_enabled(true);
        assert_eq!(a, b);
        let off = set_enabled(false);
        assert_eq!(off, set_enabled(false));
        // 还原：测试不遗留持有态（Windows 上 ES_CONTINUOUS 清请求）。
        let _ = set_enabled(false);
    }
}
