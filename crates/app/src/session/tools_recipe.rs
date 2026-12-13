//! spawn 参数配方（031/041）：`full` 档与「full+」档（内部键 custom）。
//!
//! 为什么不是「full 的 `--tools` + `-e` 插件」：`--tools` 是**注册级**硬
//! allowlist —— 不在名单里的插件工具连 `getAllTools()` 都进不去，任何
//! exposure / 注册时机都挡，`*`、`all` 无通配，`-xt` 只减不加（031 设计
//! A–H 组实测）。唯一通路是**不发 `--tools`**、由扩展在 `session_start`
//! 调 `setActiveTools`（I 组实测）。
//!
//! 两个配方：
//!
//! **full 档（插件零注入）**：`-ne` + 显式加回「个人扩展」+ 内置扩展，
//! 再配 `--tools <full 名单>`。`-ne` 关掉发现/配置/内置扩展后，**包（plugins）
//! 一个都不装** ⇒ 任何插件往系统提示词注入的段落（实测 agent_browser 36,417
//! 字符、占提示词 58~67%）从源头消失；而个人扩展（`~/.pi/agent/extensions/*`，
//! 如 pi-notify）由 [`full_args`] 显式加回，不受影响。skills / prompts / themes
//! 本来就不受 `-ne` 管辖（个人 skills 照常）。
//!
//! **full+ 档（`custom`）**：`-ne` + 会话选中的包 + 内置 + `full_activate.ts`，
//! 不发 `--tools` —— 见 [`full_plugin_args`]。
//!
//! **源消重（2026-10，bead pi-flash-v2g）**：会话清单里的 `npm:x` 在拼装前
//! 先换成 managed 安装路径（`~/.pi/agent/npm/node_modules/<pkg>`，见
//! [`pi_link::extensions::managed_npm_source_path`]）。直接发 `-e npm:x` 会让
//! pi 按 temporary scope 又装一份到 `~/.pi/agent/tmp/extensions`（0700 私有
//! 临时安装）——同一插件 managed 根 / tmp 双份 node_modules + 版本漂移；
//! 而本地路径源 pi 走 `resolveLocalExtensionSource` → `collectPackageResources`
//! 全套挂载（extensions+skills+prompts+themes），零复制零安装。未安装/
//! 装坏的源原样回退 `-e npm:x`（让 pi 自己装）。
//!
//!
//! 为什么 full 不能「装着包只抑制注入」：pi 的扩展加载顺序是
//! `mergePaths(cliEnabledExtensions, enabledExtensions)`（CLI `-e` 在前），
//! 即我们的 `-e` 抑制器**先于**包加载，包的 `before_agent_start`
//! （agent_browser 就是这么注入的）会在我们之后写回；而 `-e` 又无法排到包后面。
//! 所以 full 的干净只能靠「不装载」这条结构性路线（实测：full 档命令集与
//! configured 一字不差 = 包全装，这才是 36KB 注入的来源）。
//!
//! 最终配方（本次 B/C/D/E 复测修订）：
//!
//! ```text
//! pi --mode rpc --session <file>
//!   -ne                                # 精确集：关掉已配置/发现/内置扩展
//!   -e <会话选中的插件…>                # npm:x 优先换成 managed 安装路径（消重）
//!   -e builtin:<settings 里开着的内置…>  # -ne 连内置扩展一起关，逐条加回
//!   -e <full_activate.ts>              # session_start 里 setActiveTools
//! ```
//!
//! 两条与初版设计不同的实测结论：
//! - `-ne` 关的是「已配置 + 发现 + **内置**」扩展：`builtin:codemode`、
//!   `builtin:tool-search` 一起消失（I2 实测），所以要按
//!   [`pi_link::config::enabled_builtin_extensions`] 逐条 `-e` 加回；
//! - `-e builtin:<name>` 会**覆盖** settings 里的 `-builtin:<name>`（C2 实测），
//!   所以内置清单必须跟着 settings 走，不能无条件写死 `builtin:mcp`
//!   （否则用户关掉的 MCP 会被这一档强行打开）。

//! spawn 配方（031/034/041）——三档工具预设**单一形状**（034 R7，2026-12-07
//! 架构重做）。
//!
//! ```text
//! pi --mode rpc --session <file>
//!   -ne                                # 精确集：关掉发现/配置/内置扩展
//!   -e <会话选中的插件…>                # npm:x 优先换成 managed 安装路径（消重）
//!   -e builtin:<settings 里开着的内置…>  # -ne 连内置扩展一起关，逐条加回
//!   -e <full_activate.ts>              # 档位闸门：每轮把 active 集对齐到档位表
//! ```
//!
//! 为什么是 `-ne` + 显式清单、不是 pi 自发现：**会话级插件清单**（031
//! session-ext.json，每个会话勾自己的插件）——pi 的发现是全局/项目级，
//! 表达不了「这个会话勾了 A 没勾 B」。`-ne` 关的是「已配置 + 发现 +
//! 内置」扩展，所以内置要按 [`pi_link::config::enabled_builtin_extensions`]
//! 逐条加回；且 `-e builtin:<name>` 会**覆盖** settings 里的
//! `-builtin:<name>`（C2 实测），清单必须跟着 settings 走，不能写死。
//!
//! 为什么不发 `--tools`：它是注册级硬 allowlist——不在名单里的插件工具连
//! 注册都进不去（031 设计 A–H 组实测），且白名单分支会无条件激活点名的
//! direct/model-only 工具、每次 registerTool 都重跑（present_plan 曾因此在
//! 非计划态「复活」）。
//!
//! **档位差异不在 spawn 参数里**：档位经 env `PF_TOOLS_PRESET_FILE`（PF 写
//! 的档位文件）交给 [`FULL_ACTIVATE_TS`] 闸门，它每轮对齐 active 集——
//! 只读 = read/grep/find/ls，默认 = read/bash/edit/write（+ 计划态的
//! present_plan），全量+ 不干预。切档 = 改写档位文件，进程不重启、会话不
//! resume、树不分叉（旧路 kill + 新开 + resume 文件末条，池化交接失败即
//! 分叉树，13:06 事故）。
//!
//! **源消重**（2026-10，bead pi-flash-v2g）：会话清单里的 `npm:x` 在拼装前
//! 先换成 managed 安装路径（`~/.pi/agent/npm/node_modules/<pkg>`，见
//! [`pi_link::extensions::managed_npm_source_path`]）。直接发 `-e npm:x` 会让
//! pi 按 temporary scope 又装一份到 `~/.pi/agent/tmp/extensions`——同一插件
//! managed 根 / tmp 双份 node_modules + 版本漂移。未安装/装坏的源原样回退
//! `-e npm:x`（让 pi 自己装）。

use crate::*;
use std::path::{Path, PathBuf};

/// app 随包分发的激活脚本（编译进二进制；dev 直接读工作区源文件）。
const FULL_ACTIVATE_TS: &str = include_str!("../../assets/full_activate.ts");

/// gate 扩展→PF 的档位广播键（full_activate.ts `setStatus` 契约键，载荷 =
/// 档位键字符串）。消费点：dialogs/ext_ui/actions.rs。
pub(crate) const PRESET_STATUS_KEY: &str = "pf-tools-preset";

/// gate 切档后首轮注入的档位告知 customType（full_activate.ts
/// `before_agent_start` 注入）——内部指令，三个消息 ingest 点跳过渲染
///（同 `mode::CONTEXT_CUSTOM_TYPE`）。
pub(crate) const PRESET_CONTEXT_CUSTOM_TYPE: &str = "pf-preset-context";

/// PF 内部指令 customType（不进 transcript 渲染）：计划提醒 + 档位告知。
pub(crate) fn is_internal_context(custom_type: Option<&str>) -> bool {
    matches!(
        custom_type,
        Some(crate::mode::CONTEXT_CUSTOM_TYPE) | Some(PRESET_CONTEXT_CUSTOM_TYPE)
    )
}

/// `full_activate.ts` 的磁盘绝对路径 —— `-e` 只吃真实文件路径，不吃内存。
///
/// 解析顺序（与 `pi_link::vendor::cli_path` 同机制）：
/// 1. `PI_FLASH_FULL_ACTIVATE` 显式覆盖（探针/调试）；
/// 2. 开发工作区 `<crates/app>/assets/full_activate.ts`（编译期路径，改完
///    即生效、无需重建）；
/// 3. 把内置内容落到 `~/.pi-flash/full_activate.ts`（内容变了才写）——
///    release 包不带 `assets/` 目录，靠这一步保证 `-e` 有路径可用。
pub(crate) fn activate_script_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("PI_FLASH_FULL_ACTIVATE") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("full_activate.ts");
    if dev.is_file() {
        return Some(dev);
    }
    let dir = pi_link::paths::ensure_dir()?;
    let path = dir.join("full_activate.ts");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(FULL_ACTIVATE_TS) {
        std::fs::write(&path, FULL_ACTIVATE_TS).ok()?;
    }
    Some(path)
}

/** 全档位统一的 spawn 配方（034 R7）：`-ne` + 会话插件清单 + 内置扩展 +
 * gate 扩展。三档形状**完全相同**（内置扩展含 `builtin:mcp`，与档位无关）
 * ——档位差异全在 gate 的 active 集对齐（`assets/full_activate.ts`）：
 * 只读/默认档的表外工具（MCP、插件工具）不声明 = 模型不可见不可调。
 * 切档零重启；形状恒定也让空闲回收/重 spawn 后不随档位漂移。 */
pub(crate) fn preset_args(ext_sources: &[String], cwd: &Path) -> Vec<String> {
    let kept: Vec<String> = ext_sources
        .iter()
        .filter(|s| !pi_link::service_ext::is_exec_entry(Path::new(s)))
        .cloned()
        .collect();
    let resolved = resolve_ext_sources(&kept, cwd);
    let builtins = pi_link::config::enabled_builtin_extensions(cwd);
    let script = activate_script_path();
    if script.is_none() {
        eprintln!(
            "tools-preset: gate 扩展解析失败（无 dev 资产且 ~/.pi-flash 不可写）——             只读/默认档的 active 集对齐失效，退回 pi 默认"
        );
    }
    args_from(&resolved, &builtins, script.as_deref())
}

/// `-e` 源消重：`npm:x`/`git:host/path` 换成 managed 安装路径（pi 对本地
/// 目录全套挂载、不再触发 tmp 临时安装与每次 create 的 git 联网刷新）；
/// 未安装的源原样保留（pi 临时安装兼做兑底）。
pub(crate) fn resolve_ext_sources(ext_sources: &[String], cwd: &Path) -> Vec<String> {
    resolve_ext_sources_at(ext_sources, &pi_link::config::agent_dir(), cwd)
}

/// 纯内核（显式注入 agent dir，便于断言）。
pub(crate) fn resolve_ext_sources_at(
    ext_sources: &[String],
    agent_dir: &Path,
    cwd: &Path,
) -> Vec<String> {
    ext_sources
        .iter()
        .map(|src| {
            pi_link::extensions::managed_npm_source_path(src, agent_dir, cwd)
                .or_else(|| pi_link::extensions::managed_git_source_path(src, agent_dir, cwd))
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| src.clone())
        })
        .collect()
}

/// 纯参数拼装（去重、跳过空格；显式注入内置清单与脚本路径，便于断言）。
pub(crate) fn args_from(
    ext_sources: &[String],
    builtins: &[String],
    script: Option<&Path>,
) -> Vec<String> {
    let mut out = vec!["-ne".to_string()];
    let mut seen: Vec<&str> = Vec::new();
    for src in ext_sources {
        let src = src.trim();
        if src.is_empty() || seen.contains(&src) {
            continue;
        }
        seen.push(src);
        out.push("-e".into());
        out.push(src.to_string());
    }
    for b in builtins {
        out.push("-e".into());
        out.push(b.clone());
    }
    if let Some(p) = script {
        out.push("-e".into());
        out.push(p.to_string_lossy().into_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srcs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn zero_selection_is_legal_and_keeps_ne_and_script() {
        let builtins = srcs(&["builtin:codemode"]);
        let args = args_from(&[], &builtins, Some(Path::new("/x/full_activate.ts")));
        assert_eq!(
            args,
            srcs(&["-ne", "-e", "builtin:codemode", "-e", "/x/full_activate.ts"])
        );
        // 不发 --tools：它是注册级 allowlist，会把插件工具挡在注册之外
        assert!(!args.iter().any(|a| a == "--tools" || a == "--no-tools"));
    }

    #[test]
    fn selection_order_is_preserved_and_deduped() {
        let args = args_from(
            &srcs(&["npm:a", "npm:b", "npm:a", "  ", "npm:c"]),
            &[],
            None,
        );
        assert_eq!(
            args,
            srcs(&["-ne", "-e", "npm:a", "-e", "npm:b", "-e", "npm:c"])
        );
    }

    #[test]
    fn preset_shape_is_preset_independent() {
        let builtins = srcs(&["builtin:mcp", "builtin:codemode", "builtin:tool-search"]);
        let args = preset_args(&srcs(&["npm:a"]), Path::new("/cwd"));
        // 不发 --tools / --no-tools：注册级 allowlist 会把插件工具挡在注册之外，
        // 且白名单分支会复活点名的 direct 工具（present_plan 前科）
        assert!(args.iter().all(|a| a != "--tools" && a != "--no-tools"));
        // 形状恒定：-ne 打头、gate 恒挂载在最后
        assert_eq!(args[0], "-ne");
        assert!(args.last().is_some_and(|p| p.ends_with("full_activate.ts")));
        let _ = builtins;
    }

    #[test]
    fn custom_keeps_builtin_mcp() {
        let builtins = srcs(&["builtin:mcp", "builtin:codemode"]);
        let args = args_from(&srcs(&["npm:a"]), &builtins, Some(Path::new("/g.ts")));
        assert_eq!(
            args,
            srcs(&[
                "-ne",
                "-e",
                "npm:a",
                "-e",
                "builtin:mcp",
                "-e",
                "builtin:codemode",
                "-e",
                "/g.ts"
            ])
        );
    }

    #[test]
    fn gate_script_is_always_mounted() {
        let a = args_from(&[], &[], Some(Path::new("/g.ts")));
        assert_eq!(a.last().unwrap(), "/g.ts", "gate 必须恒挂载");
    }

    #[test]
    fn embedded_gate_declares_contract_surface() {
        // 内嵌件自检（同 mode::embedded_script_declares_contract_surface）：
        // 档位表 + 钩子接线 + 通道契约都在源里，防止 include 指错文件
        for needle in [
            "\"read-only\": [\"read\", \"grep\", \"find\", \"ls\"],",
            "default: [\"read\", \"bash\", \"edit\", \"write\"],",
            // 钩子接线：每轮对齐（MCP 注册刷新漂移的兵底）
            "pi.on(\"before_agent_start\"",
            "pi.on(\"session_start\"",
            // 通道契约（PF 侧 mc_set_tools_preset / ext_ui actions 消费）
            "registerCommand(\"pf-preset\"",
            "setStatus(STATUS_KEY, state.preset)",
            "\"pf-tools-preset\"",
            // present_plan 只透传不主动加（计划模式归 plan_mode.ts）
            // 切档告知（bd gbl4）：两行文案 + 仅切档后首轮 + 历史不累积
            "Toolset switched.",
            "Current preset: ",
            "customType: CONTEXT_TYPE",
            "pi.on(\"context\"",
            "active.includes(PLAN_TOOL)",
        ] {
            assert!(FULL_ACTIVATE_TS.contains(needle), "missing {needle}");
        }
        // 档位表里不得出现 present_plan（只读/默认 = 限定列表，计划态才追加）
        for line in FULL_ACTIVATE_TS
            .lines()
            .filter(|l| l.starts_with("\t\"read-only\"") || l.starts_with("\tdefault:"))
        {
            assert!(
                !line.contains("present_plan"),
                "present_plan 不得进档位表: {line}"
            );
        }
    }

    #[test]
    fn npm_sources_rewrite_to_managed_paths_with_fallback() {
        let base = std::env::temp_dir().join(format!("pi-flash-recipe-{}", std::process::id()));
        let agent = base.join("agent");
        let cwd = base.join("proj");
        std::fs::create_dir_all(agent.join("npm").join("node_modules").join("pi-freeflow"))
            .unwrap();
        std::fs::create_dir_all(
            cwd.join(".pi")
                .join("npm")
                .join("node_modules")
                .join("pi-goal"),
        )
        .unwrap();

        let out = resolve_ext_sources_at(
            &srcs(&[
                "npm:pi-freeflow",                        // user 根命中 → 路径
                "npm:pi-goal",                            // 项目根命中 → 路径
                "npm:pi-missing",                         // 没装 → 原样回退
                "git:github.com/x/y@v1",                  // 非 npm: 原样
                "C:/u/.pi/agent/extensions/pi-notify.ts", // 本地路径原样
            ]),
            &agent,
            &cwd,
        );
        assert_eq!(
            out[0],
            agent
                .join("npm")
                .join("node_modules")
                .join("pi-freeflow")
                .to_string_lossy()
        );
        assert_eq!(
            out[1],
            cwd.join(".pi")
                .join("npm")
                .join("node_modules")
                .join("pi-goal")
                .to_string_lossy()
        );
        assert_eq!(out[2], "npm:pi-missing");
        assert_eq!(out[3], "git:github.com/x/y@v1");
        assert_eq!(out[4], "C:/u/.pi/agent/extensions/pi-notify.ts");
        let _ = std::fs::remove_dir_all(&base);
    }
}

impl Chat {
    /// 切工具档（034 R7，2026-12-07 架构重做）：发 `/pf-preset <key>` 给
    /// gate 扩展（assets/full_activate.ts）——**不重绑进程**。旧路 kill +
    /// 新开 + resume 文件末条，在池化 fire-and-forget 下交接失败即分叉树
    /// （13:06 事故：接手进程接到旧叶位，24 条对话被孤儿化）。
    ///
    /// 通道机制同计划模式（crate::mode）：有进程 → 命令立即生效（gate 落
    /// custom entry + 对齐 active 集）；无进程（草稿/断线）→ 记意图态，
    /// spawn 后由 spawn_attached 补发（先于用户首条消息，首轮即生效）。
    /// 运行中锁：本轮已声明的工具集中途变化会让后续工具调用突然不可用，
    /// UI 已置灰，这里是绕过 UI 的兜底。
    pub(crate) fn mc_set_tools_preset(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.rt().read(cx).agent_running {
            self.set_status(crate::i18n::tr("compaction.preset_locked").to_string(), cx);
            return;
        }
        let t0 = std::time::Instant::now();
        let (id, prev) = {
            let rt = self.rt();
            let r = rt.read(cx);
            let prev = r.tools_preset.clone();
            let id = r.rpc_id(&Command::Prompt {
                message: format!("/pf-preset {key}"),
                images: Vec::new(),
                streaming_behavior: None,
            });
            (id, prev)
        };
        let rt = self.rt();
        rt.update(cx, |r, cx| {
            r.tools_preset = key.to_string();
            match id {
                Some(id) => r.preset_cmd_inflight = Some((id, prev)),
                None => r.preset_sync_pending = true,
            }
            // 热路径实测：只发一条 RPC 命令（无进程/无重绑）
            pi_link::client::ext_trace(&format!(
                "[perf] preset switch key={key} cmd={:?} (no respawn)",
                t0.elapsed()
            ));
            // 状态行与胶囊同文案
            let label = r.tool_preset_label();
            r.status = crate::i18n::tf("tools.preset_rebound", &[("k", label)]);
            cx.emit(session::runtime::SessionEvent::Changed);
        });
        cx.notify();
    }
}
