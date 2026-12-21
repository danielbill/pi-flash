//! 防休眠（keep-awake）：设置-其他「防休眠」全局开关（ZCode
//! `keepAwakeWhileRunning` parity）。开 = 进程持续持有
//! `ES_CONTINUOUS | ES_SYSTEM_REQUIRED`，阻止系统**闲置**休眠；同 ZCode
//! `prevent-app-suspension` 语义，防不了合盖/手动睡眠。非 Windows no-op。
//!
//! **为什么单次调用守不住（实测踩坑）**：Modern Standby（S0）机器上，OS 会在
//! 睡眠/电源切换时丢弃已持有的执行状态请求——微软文档明文规定电池下睡眠定时器
//! 到期 5 分钟后强制清除（实测 8:31 进待机流程、8:36 整 5 分钟后被掐、断网）；
//! PowerToys 同款坑 #44286（唤醒后不重申请）/ #36864（电源切换后不重申请）。
//! 所以除设置开关的即时调用外，必须由**常驻持有线程**周期性重发（心跳），
//! 请求被 OS 静默掐掉后 ≤ 一个心跳周期内自动恢复。
//!
//! Win32 语义要点：`ES_CONTINUOUS` 的电源请求**挂在调用线程**上，线程退出
//! 即失效——持有线程常驻（进程生命周期）且幂等重发；设置开关路径仍在调用
//! 线程立即生效（主线程/设置回调），两条线程各自持请求对 OS 幂等无冲突。
//! `HELD` 只是意图镜像（真源是 OS 侧请求），跨线程读写竞态良性。

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
const ES_CONTINUOUS: u32 = 0x8000_0000;
#[cfg(windows)]
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

/// 当前持有态（幂等判定 + 诊断用；真源仍是 OS 侧请求，这里只镜像意图）。
#[cfg(windows)]
static HELD: AtomicBool = AtomicBool::new(false);

/// 心跳重申请周期：请求被 OS 丢弃后最多这个时长内自动恢复。
#[cfg(windows)]
const REASSERT_TICK: Duration = Duration::from_secs(15);

/// 应用一次执行状态到**当前调用线程**并镜像意图。失败（返回 0，极罕见）不
/// 镜像成功态，下个心跳/开关再试。
#[cfg(windows)]
fn apply(on: bool) {
    use windows::Win32::System::Power::{EXECUTION_STATE, SetThreadExecutionState};
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS // 关 = 单发 ES_CONTINUOUS 清除本线程请求
    };
    // SAFETY: 无指针参数；仅调整本线程的电源请求，不影响系统全局状态。
    let prev = unsafe { SetThreadExecutionState(EXECUTION_STATE(flags)) };
    HELD.store(on, Ordering::Relaxed);
    if prev.0 == 0 {
        HELD.store(false, Ordering::Relaxed);
        if cfg!(debug_assertions) {
            eprintln!("[keep-awake] SetThreadExecutionState failed (prev=0)");
        }
    }
}

/// 常驻持有线程（进程生命周期）：每心跳读 `HELD` 意图——
/// - 意图与自身上次应用态不同：切换（on→off 清残留）；
/// - 意图为 on：心跳重发，兜住 OS 睡眠/电源切换导致的静默丢弃；
/// - 意图为 off 且自身未持有：纯睡眠等待，零 API 调用。
#[cfg(windows)]
fn ensure_holder() {
    use std::sync::Once;
    static START: Once = Once::new();
    START.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("keep-awake".into())
            .spawn(|| {
                let mut holding = false;
                loop {
                    std::thread::sleep(REASSERT_TICK);
                    let desired = HELD.load(Ordering::Relaxed);
                    if desired != holding {
                        // 开关翻转（含 off 清掉本线程残留）。
                        apply(desired);
                        holding = desired;
                    } else if desired {
                        // 心跳重申请：OS 在 Modern Standby 睡眠/电源切换时会
                        // 静默丢弃请求（见模块注释），幂等重发即恢复。
                        apply(true);
                    }
                }
            });
    });
}

/// 设置开关变更 / 启动时调用：on = 阻止系统闲置休眠；off = 恢复系统电源策略。
///
/// 调用线程立即生效（boot 主线程 / 设置回调），持有线程随后接管心跳；幂等：
/// 与当前持有态相同则零 API 调用。返回调用后的持有态。
#[allow(unused_variables)]
pub(crate) fn set_enabled(on: bool) -> bool {
    #[cfg(windows)]
    {
        if on != HELD.load(Ordering::Relaxed) {
            apply(on);
        }
        ensure_holder();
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
