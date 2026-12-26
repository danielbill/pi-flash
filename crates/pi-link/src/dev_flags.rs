//! 开发旗标（dev flags）——重型模块的「发版排除」配置。
//!
//! 事实源 = `<PF数据目录>/dev-flags.json`（[`crate::paths::dev_flags_file`]；
//! debug 构建 = `./pi-flash-dev/`，release = `~/.pi-flash/`，用户机器无此
//! 文件 → 键走 [`default_for`] 默认值）。解析走
//! [`crate::config::read_json`]：容忍 `//` 注释 / 尾逗号 / BOM，缺文件 =
//! 空对象，文件可自带说明注释。
//!
//! 键约定：
//! - 键名 = 模块名 snake_case，注册在 [`KNOWN`]（后续模块在此加键即接入）；
//! - 值 bool，缺省 = [`default_for`] 默认值（subagents 默认开 044-0；
//!   auto_tasks 默认开 046 / 0.6.0，taskrunner 默认开 095-1 / 0.8.0；
//!   multiplex_pool 默认开 2026-12-03（048 全量切换真正落地）；其余
//!   发版排除语义默认关）；
//! - 环境变量覆盖最高优先：`PI_FLASH_<键大写>`，`1`/`true` 强开、`0`/`false`
//!   强关（如 `subagents` → `PI_FLASH_SUBAGENTS`）；
//! - 本模块**不缓存**（调用频率 = spawn 级）；app 渲染侧用
//!   `workspace::dev_flag_enabled` 的 OnceLock 快照——改动重启生效。

use serde_json::Value;

/// 已知旗标键（模块发版排除注册表）。新增可配置模块 = 在此加一个键。
pub const KNOWN: &[&str] = &[
    "subagents",
    "pi_native_market",
    "auto_tasks",
    "taskrunner",
    "session_auto_clean",
    "multiplex_pool",
    "pool_prewarm",
    "runaway_guard",
];

/// 键默认值（044-0 拍板 subagents 默认开——发布包子代理可见；046 任务管理
/// 0.6.0 起正式开放默认开；095-1 异步任务 0.8.0 起正式开放默认开——此前只在
/// 开发旗标开启的环境可见，首装用户拿不到 run_async 等工具）；其余重型模块
/// 维持发版排除语义默认关。dev-flags.json 显式值 / env 覆盖仍可翻转。
/// 例外：`session_auto_clean` 按**构建档位**取默认（052 自动清理，
/// pi-flash-0caq）——release 默认开（用户机器行为不变）；debug 默认关
/// （dev 实验实例与 release 日常实例共用 sessions 目录，各自只护本 home
/// 的 pin 清单会互删对方 pin 的会话，且 HEAD 实验代码不该对真实数据做
/// 破坏性回收），dev 上要测 052 本身时置 1。
///
/// `multiplex_pool`（048 会话共享 node）2026-12-03 默认**开**：此前默认关，
/// 于是「全量切换 ✅」写在文档里、用户机器上却从没生效——10 会话 10 个
/// node（~83MB/个）的 O(N) 底价照旧。回滚：`PI_FLASH_MULTIPLEX_POOL=0`
/// 或 dev-flags.json 写 `false`。
pub(crate) fn default_for(key: &str) -> bool {
    key == "subagents"
        || key == "auto_tasks"
        || key == "taskrunner"
        || key == "multiplex_pool"
        || key == "pool_prewarm"
        // 42wm：失控刹车只对已坏掉的输出动手，对正常模型零影响——保险丝没有
        // 默认关的道理。
        || key == "runaway_guard"
        || (key == "session_auto_clean" && !cfg!(debug_assertions))
}

/// 某模块旗标是否开启：env 覆盖 > dev-flags.json 键值 > 默认值（subagents /
/// auto_tasks / taskrunner / multiplex_pool / runaway_guard 开；session_auto_clean
/// 按档位——release 开 / debug 关）。
pub fn enabled(key: &str) -> bool {
    let env_name = format!("PI_FLASH_{}", key.to_uppercase());
    if let Ok(flag) = std::env::var(&env_name) {
        if flag == "0" || flag.eq_ignore_ascii_case("false") {
            return false;
        }
        if flag == "1" || flag.eq_ignore_ascii_case("true") {
            return true;
        }
    }
    file_values()
        .and_then(|v| v.get(key).and_then(Value::as_bool))
        .unwrap_or_else(|| default_for(key))
}

/// 只看文件的键值（不含 env 覆盖；缺文件/缺键 = 默认值，非 bool = 默认值）。
pub fn from_file(key: &str) -> bool {
    file_values()
        .and_then(|v| v.get(key).and_then(Value::as_bool))
        .unwrap_or_else(|| default_for(key))
}

/// dev-flags 全文件内容；缺文件 = 空对象，坏文件 = None（fail-closed 全关）。
fn file_values() -> Option<Value> {
    let path = crate::paths::dev_flags_file()?;
    crate::config::read_json(&path).ok()
}

/// 启动日志一行：KNOWN 全键**生效**状态（`subagents=off`；env 覆盖计入，
/// 与 enabled 同语义——2026-11-15 修：原版只看 dev-flags.json，env 开的旗标
/// 在日志里显 off 误导排障）+ 未知键提示（typo 检测）。
pub fn summary() -> String {
    let mut out = String::new();
    let file = file_values();
    for key in KNOWN {
        let on = enabled(key);
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&format!("{key}={}", if on { "on" } else { "off" }));
    }
    if let Some(v) = &file {
        let unknown: Vec<&str> = v
            .as_object()
            .map(|o| {
                o.keys()
                    .map(String::as_str)
                    .filter(|k| !KNOWN.contains(k))
                    .collect()
            })
            .unwrap_or_default();
        if !unknown.is_empty() {
            out.push_str(&format!(
                " (未知键 {}——已知键清单见 pi-link dev_flags::KNOWN)",
                unknown.join(",")
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PI_FLASH_DIR 指到临时目录再读写 dev-flags.json。
    /// env 操作在测试进程内是进程级的：持 test_support::env_lock 与其它
    /// 动 env / 读 env 的测试串行（守卫全程持有，Drop 先清 env 后放锁）。
    struct DirGuard(std::path::PathBuf, std::sync::MutexGuard<'static, ()>);
    impl DirGuard {
        fn new(tag: &str) -> Self {
            let lock = crate::test_support::env_lock();
            let dir = std::env::temp_dir().join(format!("devflags-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            unsafe { std::env::set_var("PI_FLASH_DIR", &dir) };
            Self(dir, lock)
        }
    }
    impl Drop for DirGuard {
        fn drop(&mut self) {
            unsafe { std::env::remove_var("PI_FLASH_DIR") };
            let _ = std::fs::remove_dir_all(&self.0);
            // self.1（锁）字段在 drop 体之后释放：env 清理在放锁前完成
        }
    }

    /// 单测试串行覆盖全部路径：env（PI_FLASH_DIR）是进程级的，拆多个测试
    /// 会在并行下互踩（from_file/summary 曾因此各拿各的目录）。
    #[test]
    fn file_keys_and_summary_all_paths() {
        let _g = DirGuard::new("all");
        // 缺文件 = 默认值（subagents/auto_tasks/taskrunner 默认开；其余键默认关；
        // session_auto_clean 按档位：release 开 / debug 关）
        assert!(from_file("subagents"));
        assert!(from_file("auto_tasks"));
        assert!(from_file("taskrunner"));
        assert!(from_file("runaway_guard"), "42wm 失控刹车默认开");
        assert!(!from_file("pi_native_market"));
        assert_eq!(
            from_file("session_auto_clean"),
            !cfg!(debug_assertions),
            "052 自动清理默认随构建档位"
        );
        let empty = summary();
        assert!(empty.contains("subagents=on"), "{empty}");
        assert!(empty.contains("auto_tasks=on"), "{empty}");
        assert!(empty.contains("taskrunner=on"), "{empty}");
        assert!(empty.contains("runaway_guard=on"), "{empty}");
        assert!(empty.contains("pi_native_market=off"), "{empty}");
        // true（注释与尾逗号都认）/ false / 缺键 = 默认；未知键进 summary 提示
        let path = crate::paths::dev_flags_file().unwrap();
        std::fs::write(&path, "// 注释也认得\n{ \"subagents\": true, }").unwrap();
        assert!(from_file("subagents"));
        assert!(summary().contains("subagents=on"));
        std::fs::write(&path, "{ \"subagents\": false }").unwrap();
        assert!(!from_file("subagents"));
        std::fs::write(&path, "{ \"subagent\": 1 }").unwrap();
        assert!(from_file("subagents"), "缺键 = 默认开（044-0）");
        let s = summary();
        assert!(s.contains("subagents=on"), "{s}");
        assert!(s.contains("未知键 subagent"), "{s}");
    }
}
