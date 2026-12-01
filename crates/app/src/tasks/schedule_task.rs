//! schedule_task 扩展的分发（046-S6；机制照 session_type.rs 同款：
//! include_str! + 三级路径解析 + spawn `-e` 挂载，自身按 env 无值零动作）。
//! 工具面契约与教学口径见 schedule_task.ts 头注。

use std::path::{Path, PathBuf};

pub(crate) const SCHEDULE_TASK_TS: &str = include_str!("schedule_task.ts");

/// schedule_task.ts 的磁盘绝对路径 —— `-e` 只吃真实文件路径，不吃内存。
///
/// 解析顺序（与 `session_type::script_path` 同机制）：
/// 1. `PI_FLASH_SCHEDULE_TASK_TS` 显式覆盖（探针/调试）；
/// 2. 开发工作区源文件（编译期路径，改完即生效、无需重建）；
/// 3. 把内置内容落到 `~/.pi-flash/schedule_task.ts`（内容变了才写）——
///    release 包不带源码目录，靠这一步保证 `-e` 有路径可用。
pub(crate) fn script_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("PI_FLASH_SCHEDULE_TASK_TS") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("tasks")
        .join("schedule_task.ts");
    if dev.is_file() {
        return Some(dev);
    }
    let dir = pi_link::paths::ensure_dir()?;
    let path = dir.join("schedule_task.ts");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(SCHEDULE_TASK_TS) {
        std::fs::write(&path, SCHEDULE_TASK_TS).ok()?;
    }
    Some(path)
}

/// 挂载参数：`-e <schedule_task.ts>`（扩展自按 env 无值零注册；这里恒挂，
/// 与 session_type 同口径——无端点时挂载成本 ≈ 0）。
pub(crate) fn mount_args() -> Vec<String> {
    match script_path() {
        Some(p) => vec!["-e".into(), p.to_string_lossy().into_owned()],
        None => {
            eprintln!(
                "schedule-task: schedule_task.ts 解析失败（无 dev 资产且 ~/.pi-flash 不可写）\
                 ——对话内建任务不可用"
            );
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_args_pair() {
        if std::env::var("PI_FLASH_SCHEDULE_TASK_TS").is_ok() {
            return; // 显式覆盖环境跳过精确断言，只验形状
        }
        let args = mount_args();
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], "-e");
        assert!(args[1].ends_with("schedule_task.ts"));
        assert!(Path::new(&args[1]).is_file(), "挂载路径必须真实存在");
    }

    #[test]
    fn ts_contract() {
        // 扩展契约自检（session_type.rs 同款）：改键名先改这里
        assert!(SCHEDULE_TASK_TS.contains("schedule_task"));
        assert!(SCHEDULE_TASK_TS.contains("计划任务"));
        assert!(SCHEDULE_TASK_TS.contains("PF_TASK_ENDPOINT"));
        assert!(SCHEDULE_TASK_TS.contains("PF_TASK_TOKEN"));
        // script 入口（两种 kind 都能建）
        assert!(SCHEDULE_TASK_TS.contains("script_path"));
        assert!(SCHEDULE_TASK_TS.contains("kind=script"));
        // 四动作 + update/delete 教学（id/enabled/改 kind 不支持）
        assert!(SCHEDULE_TASK_TS.contains("\"update\""));
        assert!(SCHEDULE_TASK_TS.contains("\"delete\""));
        assert!(SCHEDULE_TASK_TS.contains("未传保持原值"));
        assert!(SCHEDULE_TASK_TS.contains("删除重建"));
        // 二段式（2026-12-01）：tools 只发 full+；add 结果 select 回显 ext/mcp
        // 候选，update 二次选择（extensions/mcp 字段）
        assert!(SCHEDULE_TASK_TS.contains("full+"));
        assert!(SCHEDULE_TASK_TS.contains("select"));
        assert!(SCHEDULE_TASK_TS.contains("\"extensions\""));
        assert!(SCHEDULE_TASK_TS.contains("\"mcp\""));
        assert!(
            !SCHEDULE_TASK_TS.contains("TOOL_TIERS"),
            "档位枚举已收敛，勿回潜"
        );
    }
}
