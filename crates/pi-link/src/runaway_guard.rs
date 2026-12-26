//! Locating the bundled pf-runaway-guard extension (`extensions/pf-runaway-guard`).
//!
//! 插件定位：PF 的 **Agent 输出护栏**（宿主统一管拾断→通知→告知模型重做，
//! 规则清单在 `src/rules.ts` 的 `DEFAULT_RULES`，以后输出类错误都加在那里；
//! 目前第一条规则是工具参数流失控）。
//!
//! 背景（pi-flash-42wm）：glm-5.3-flash 两次在工具参数流里退化成空白复读
//! （2026-12-21 bash 780KB/6min 人工停；2026-12-26 edit 1MB/25min），整条
//! 链路无一处能掐断——antiloop 只在回合边界生效、只防"反复调同一工具"；
//! PF 看门狗只测"静默"不测"洪流"。扩展在 pi 进程内逐 delta 判定，
//! 命中即 `ctx.abort()`，`agent_settled` 时告知模型重做（同 antiloop
//! 模式），连续失控超限只停不重试。
//!
//! 为什么放 pi 扩展层而不是 PF 侧：刹车要在 PF 界面线程之外活着——
//! 失控流把界面拖慢时，PF 自己的巡检也会被拖慢；pi 进程不受影响。
//!
//! 挂载：PF 用 `-e <path>` 挂载（与 `pf-taskrunner` / `pf-subagents` 同款，
//! 两条 spawn 路径都经 [`crate::client::host_mount_extensions`]）。扩展是
//! 纯 TypeScript，pi 用 jiti 直载，无构建步骤；随包分发靠
//! `scripts/release.sh` 的 `SHIP_EXTS` 登记。
//!
//! 查找顺序（四步，与 `crate::taskrunner` 逐字同构）：
//! 1. `PI_FLASH_RUNAWAY_GUARD_EXT`（显式覆盖；开关政策归 [`crate::dev_flags`]）
//! 2. 可执行文件旁（`<exe_dir>/extensions/pf-runaway-guard`，发布布局）
//! 3. 上一级/上两级（`target/debug/../..`，`cargo run` 开发布局）
//! 4. 由 vendored pi 反推仓根（`vendor/pi` → 仓根）

use std::path::{Path, PathBuf};

const REL: &str = "extensions/pf-runaway-guard/src/index.ts";

/// 开发旗标键（`PI_FLASH_RUNAWAY_GUARD` 强开/强关 > dev-flags.json > 默认开）。
///
/// 默认开：刹车只对已经坏掉的输出动手（客观字节量 / 空白占比），对正常
/// 模型零影响，没有理由默认关。回滚：`PI_FLASH_RUNAWAY_GUARD=0`。
pub fn dev_enabled() -> bool {
    crate::dev_flags::enabled("runaway_guard")
}

/// 挂载决策：只看开发旗标——刹车没有设置页开关（它不是"功能"，是保险丝）。
pub fn mount_target() -> Option<PathBuf> {
    decide(dev_enabled(), ext_path())
}

/// 纯决策核（不读 env/磁盘，测试友好）。
fn decide(dev_on: bool, path: Option<PathBuf>) -> Option<PathBuf> {
    if dev_on { path } else { None }
}

/// Resolve the extension entry file, if this build ships it.
pub fn ext_path() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("PI_FLASH_RUNAWAY_GUARD_EXT") {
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

    /// 旗标关 = 不挂（默认开，见下一条）。
    #[test]
    fn decide_follows_dev_flag() {
        assert_eq!(decide(true, p()), p());
        assert_eq!(decide(false, p()), None);
        assert_eq!(decide(true, None), None, "仓里没有扩展文件也不挂");
    }

    #[test]
    fn default_flag_is_on() {
        assert!(crate::dev_flags::default_for("runaway_guard"));
        assert!(crate::dev_flags::KNOWN.contains(&"runaway_guard"));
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
        let base = std::env::temp_dir().join(format!("pi-link-runaway-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let entry = base.join("index.ts");
        std::fs::write(&entry, "export default function () {}\n").unwrap();
        unsafe {
            std::env::set_var("PI_FLASH_RUNAWAY_GUARD_EXT", &entry);
        }
        assert_eq!(ext_path().as_deref(), Some(entry.as_path()));
        unsafe {
            std::env::set_var("PI_FLASH_RUNAWAY_GUARD_EXT", base.join("missing.ts"));
        }
        assert_ne!(ext_path().as_deref(), Some(entry.as_path()));
        unsafe {
            std::env::remove_var("PI_FLASH_RUNAWAY_GUARD_EXT");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 开发布局：从仓根能定位到真实扩展入口（钉死 REL 路径不写错）。
    #[test]
    fn dev_layout_locates_real_entry() {
        // 本测试跑在 target/debug(deps)/ 下，current_exe 上两级/上三级是仓根；
        // 走 vendor 反推那条最稳。
        let roots = roots_from(None, Some(crate::vendor::vendor_dir().as_deref().unwrap()));
        let found = roots.into_iter().find_map(|r| {
            let p = r.join(REL);
            p.is_file().then_some(p)
        });
        assert!(found.is_some(), "仓内应存在 {REL}");
    }
}
