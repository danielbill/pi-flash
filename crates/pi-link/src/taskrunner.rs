//! Locating the bundled async-task extension (`extensions/pf-taskrunner`).
//!
//! 095-1 T1：PF 用 `-e <path>` 挂载本扩展（与 `pf-subagents` / `pfctx-manager`
//! 同款）。扩展是纯 TypeScript，pi 用 jiti 直载，无构建步骤；随包分发靠
//! `scripts/release.sh` 的 `SHIP_EXTS` 登记（漏登记 = 静默缺席，0.5.0 实录）。
//!
//! 查找顺序（四步，与 `crate::subagents` 逐字同构）：
//! 1. `PI_FLASH_TASKRUNNER_EXT`（显式覆盖；开关政策归 [`crate::dev_flags`]）
//! 2. 可执行文件旁（`<exe_dir>/extensions/pf-taskrunner`，发布布局）
//! 3. 上一级/上两级（`target/debug/../..`，`cargo run` 开发布局）
//! 4. 由 vendored pi 反推仓根（`vendor/pi` → 仓根）

use std::path::{Path, PathBuf};

const REL: &str = "extensions/pf-taskrunner/src/index.ts";

/// 开发旗标键（`PI_FLASH_TASKRUNNER` 强开/强关 > dev-flags.json > 默认关）。
///
/// 默认关是发版排除语义：T1 只交付骨架，PF 侧视图（T3）与唤醒接线（T2）
/// 没到位之前，生产包不该让模型看见 `run_async`（任务跑起来却没人接管）。
pub fn dev_enabled() -> bool {
    crate::dev_flags::enabled("taskrunner")
}

/// 挂载决策：宿主意愿 **且** 开发旗标，才回落到 [`ext_path`] 定位。
///
/// `host_allows` 预留给 PF 的「任务模块」开关（095-1 T3 接设置页）；在那之前
/// 调用方传 `true`，可见性由默认关的开发旗标把守。
pub fn mount_target(host_allows: bool) -> Option<PathBuf> {
    decide(host_allows, dev_enabled(), ext_path())
}

/// 纯决策核（不读 env/磁盘，测试友好）。
fn decide(host_allows: bool, dev_on: bool, path: Option<PathBuf>) -> Option<PathBuf> {
    if host_allows && dev_on { path } else { None }
}

/// Resolve the extension entry file, if this build ships it.
pub fn ext_path() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("PI_FLASH_TASKRUNNER_EXT") {
        let p = PathBuf::from(explicit);
        return p.is_file().then_some(p);
    }
    for base in candidates() {
        let p = base.join(REL);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn candidates() -> Vec<PathBuf> {
    roots_from(
        std::env::current_exe().ok().as_deref(),
        crate::vendor::vendor_dir().as_deref(),
    )
}

/// 四步查找根（纯函数：四步顺序与去重都可在测试里钉死）。
fn roots_from(exe: Option<&Path>, vendor: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = exe.and_then(Path::parent) {
        out.push(dir.to_path_buf());
        if let Some(up) = dir.parent() {
            out.push(up.to_path_buf());
            // target/debug/<exe> → 仓根是上两级
            if let Some(root) = up.parent() {
                out.push(root.to_path_buf());
            }
        }
    }
    if let Some(vendor) = vendor {
        // <root>/vendor/pi → <root>
        if let Some(root) = vendor.parent().and_then(Path::parent) {
            out.push(root.to_path_buf());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> Option<PathBuf> {
        Some(PathBuf::from("/ext/index.ts"))
    }

    /// 宿主意愿是硬闸（与 subagents 同一条教训：只查 dev 旗标会让开关形同虚设）。
    #[test]
    fn decide_requires_host_switch() {
        assert_eq!(decide(false, true, p()), None);
        assert_eq!(decide(true, true, p()), p());
    }

    /// 开发旗标是发版排除兜底：默认关（T1 阶段生产包不挂）。
    #[test]
    fn decide_requires_dev_flag() {
        assert_eq!(decide(true, false, p()), None);
        assert_eq!(decide(false, false, p()), None);
    }

    #[test]
    fn default_flag_is_off() {
        assert!(!crate::dev_flags::default_for("taskrunner"));
        assert!(crate::dev_flags::KNOWN.contains(&"taskrunner"));
    }

    /// 四步查找：exe 旁 → 上一级 → 上两级 → vendor 推仓根。
    #[test]
    fn roots_follow_the_four_step_chain() {
        let exe = Path::new("D:/repo/target/debug/pi-flash.exe");
        let vendor = Path::new("D:/repo/vendor/pi");
        let roots = roots_from(Some(exe), Some(vendor));
        assert_eq!(
            roots,
            vec![
                PathBuf::from("D:/repo/target/debug"),
                PathBuf::from("D:/repo/target"),
                PathBuf::from("D:/repo"),
                PathBuf::from("D:/repo"),
            ],
            "发布布局 exe 旁、开发布局上两级、vendor 反推，顺序不能变"
        );
        assert_eq!(roots_from(None, None), Vec::<PathBuf>::new());
    }

    /// env 覆盖优先，且只认真实存在的文件（指向不存在的路径 = 回落定位链）。
    #[test]
    fn env_override_wins_when_file_exists() {
        let base = std::env::temp_dir().join(format!("pi-link-taskrunner-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let entry = base.join("index.ts");
        std::fs::write(&entry, "export default function () {}\n").unwrap();
        unsafe {
            std::env::set_var("PI_FLASH_TASKRUNNER_EXT", &entry);
        }
        assert_eq!(ext_path().as_deref(), Some(entry.as_path()));
        unsafe {
            std::env::set_var("PI_FLASH_TASKRUNNER_EXT", base.join("missing.ts"));
        }
        assert_ne!(ext_path().as_deref(), Some(entry.as_path()));
        unsafe {
            std::env::remove_var("PI_FLASH_TASKRUNNER_EXT");
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
