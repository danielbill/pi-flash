//! 计划模式域（031-1）：pi 进程内的闸门扩展 + spawn 装配。
//!
//! 闸门必须住在 pi 进程里（RPC 模式无宿主审批回调，工具在 pi 内执行），
//! 所以载体是随包分发的 pi 扩展 [`PLAN_MODE_TS`]，机制同
//! `session::tools_recipe` 的 full_activate.ts：dev 直读工作区源文件、
//! release 落盘 `~/.pi-flash`。扩展与 PF 的通道契约（`/plan` 三命令、
//! `setStatus("pf-plan")` 广播、present_plan 挂起审批）见 plan_mode.ts
//! 文件头与 docs/模块设计/031-输入面板/031-1-计划模式.md §1。
//!
//! 本模块 P0 只管「把扩展挂上所有档位」；状态投影（P1）、工具菜单项（P2）、
//! 审批弹窗（P3）后续以 `mode/` 子模块落在这里。

pub(crate) mod dialog;
mod state;

pub(crate) use dialog::PlanUi;

use std::path::{Path, PathBuf};

/// 扩展→PF 状态广播的 statusKey（plan_mode.ts `setStatus` 契约键）。
pub(crate) const STATUS_KEY: &str = "pf-plan";

/// 每轮计划提醒的 customType（plan_mode.ts before_agent_start 注入）——
/// 内部指令消息，三个消息 ingest 点都跳过渲染（2026-11-08 用户反馈：
/// 卡片外露污染 transcript；LLM 侧由扩展的 context 事件自行清理）。
pub(crate) const CONTEXT_CUSTOM_TYPE: &str = "pf-plan-context";

/// setStatus("pf-plan") 广播载荷（plan_mode.ts 契约：
/// `{"v":1,"enabled":bool,"pending":string|null}`，pending = 挂起计划正文）。
pub(crate) struct PlanBroadcast {
    pub enabled: bool,
    pub pending: Option<String>,
}

/// 手工解析（app 侧不引 serde derive，JSON 字段按契约直读）；非 JSON 或缺
/// enabled 字段返回 None（照旧走通用状态带路径，防御性）。
pub(crate) fn parse_plan_broadcast(text: &str) -> Option<PlanBroadcast> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    Some(PlanBroadcast {
        enabled: v["enabled"].as_bool()?,
        pending: v["pending"].as_str().map(str::to_string),
    })
}

/// 随包分发的计划模式扩展（编译进二进制；dev 直接读工作区源文件）。
const PLAN_MODE_TS: &str = include_str!("plan_mode.ts");

/// present_plan 工具名：注册级 `--tools` allowlist 必须点名它
/// （tools_recipe A–H 组实测：不在名单的扩展工具连 getAllTools 都进不去）。
pub(crate) const PRESENT_PLAN_TOOL: &str = "present_plan";

/// plan_mode.ts 的磁盘绝对路径 —— `-e` 只吃真实文件路径，不吃内存。
///
/// 解析顺序（与 `session::tools_recipe::activate_script_path` 同机制）：
/// 1. `PI_FLASH_PLAN_MODE_TS` 显式覆盖（探针/调试）；
/// 2. 开发工作区源文件（编译期路径，改完即生效、无需重建）；
/// 3. 把内置内容落到 `~/.pi-flash/plan_mode.ts`（内容变了才写）——
///    release 包不带源码目录，靠这一步保证 `-e` 有路径可用。
pub(crate) fn script_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("PI_FLASH_PLAN_MODE_TS") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("mode")
        .join("plan_mode.ts");
    if dev.is_file() {
        return Some(dev);
    }
    let dir = pi_link::paths::ensure_dir()?;
    let path = dir.join("plan_mode.ts");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(PLAN_MODE_TS) {
        std::fs::write(&path, PLAN_MODE_TS).ok()?;
    }
    Some(path)
}

/// 全档位追加的挂载参数：`-e <plan_mode.ts>`（031-1 P0）。
pub(crate) fn mount_args() -> Vec<String> {
    match script_path() {
        Some(p) => vec!["-e".into(), p.to_string_lossy().into_owned()],
        None => {
            eprintln!(
                "plan-mode: plan_mode.ts 解析失败（无 dev 资产且 ~/.pi-flash 不可写）\
                 ——计划模式在本会话不可用"
            );
            Vec::new()
        }
    }
}

/// 工具定义面板投影过滤（2026-12-05 用户口径：「只有选择了计划模式，才
/// 出现 present plan」）。`sys.tools` 来自 transcript 重放（声明态），历史
/// 会话在计划态跑过会留 toolsAdded 残留；transcript 本身不改写（磁盘是
/// 事实），面板展示侧按当前计划态摘除。计划开 = 无操作。
pub(crate) fn hide_plan_tool_when_off(
    sys: &mut Option<pi_link::transcript::TranscriptSystem>,
    plan_enabled: bool,
) {
    if plan_enabled {
        return;
    }
    if let Some(s) = sys.as_mut() {
        let before = s.tools.len();
        s.tools.retain(|t| t.name != PRESENT_PLAN_TOOL);
        if s.tools.len() != before {
            // tools 段保留 pi 原文（promptSnippet 短行）；计划关闭后同步从
            // 原文里摘掉 present_plan 行（`- name:` 行首匹配，无行则不动）
            if let Some(slot) = s.parts.iter_mut().find(|(label, _)| label == "tools") {
                let needle = format!("- {}:", PRESENT_PLAN_TOOL);
                slot.1 = slot
                    .1
                    .lines()
                    .filter(|line| !line.starts_with(&needle))
                    .collect::<Vec<_>>()
                    .join("\n");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srcs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn mount_args_pair_e_with_dev_script() {
        // dev 工作区必然带源文件（include_str! 同路径），除非显式覆盖 env
        // 指向别处——那种环境跳过精确断言，只验形状。
        if std::env::var("PI_FLASH_PLAN_MODE_TS").is_ok() {
            let args = mount_args();
            assert_eq!(args.len(), 2);
            assert_eq!(args[0], "-e");
            return;
        }
        let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("mode")
            .join("plan_mode.ts");
        let args = mount_args();
        assert_eq!(args, srcs(&["-e", &dev.to_string_lossy()]));
    }

    #[test]
    fn hide_plan_tool_when_off_three_states() {
        let mk = |name: &str| pi_link::transcript::ToolDecl {
            name: name.to_string(),
            description: String::new(),
            parameters: serde_json::Value::Null,
        };
        // 计划关：摘 present_plan，其余保序；`<tools>` 段文本同步重写
        let mut off = Some(pi_link::transcript::TranscriptSystem {
            tools: vec![mk("read"), mk("present_plan"), mk("bash")],
            parts: vec![(
                "tools".to_string(),
                "- read: \n- present_plan: \n- bash: \n\nAdditional tools may be available."
                    .to_string(),
            )],
            ..Default::default()
        });
        hide_plan_tool_when_off(&mut off, false);
        let sys = off.unwrap();
        let names: Vec<String> = sys.tools.iter().map(|t| t.name.clone()).collect();
        assert_eq!(names, ["read", "bash"]);
        let text = &sys.parts.iter().find(|(l, _)| l == "tools").unwrap().1;
        assert!(
            !text.contains("present_plan"),
            "工具摘除后 `<tools>` 文本同步重写"
        );
        // 计划开：原样保留
        let mut on = Some(pi_link::transcript::TranscriptSystem {
            tools: vec![mk("present_plan")],
            ..Default::default()
        });
        hide_plan_tool_when_off(&mut on, true);
        assert_eq!(on.unwrap().tools.len(), 1);
        // 无 system 消息（未加载）：不 panic
        let mut none = None;
        hide_plan_tool_when_off(&mut none, false);
        assert!(none.is_none());
    }

    #[test]
    fn embedded_script_declares_contract_surface() {
        // 内嵌件自检：三命令 + 工具 + 状态键都在源里（防止 include 指错文件）
        for needle in [
            "registerCommand(\"plan\"",
            "registerCommand(\"plan-approve\"",
            "registerCommand(\"plan-reject\"",
            "registerTool(",
            // 2026-12-05 真因修复钉死：deferred 才能档住注册刷新（registerTool→
            // refreshTools 白名单分支）对 direct 点名工具的无条件复活
            "exposure: \"deferred\",",
            "pf-plan",
            "present_plan",
            "session_start",
            // 2026-12-07 关闭告知：/plan off 与批准都置 notice；
            // 2026-12-12 升级：OFF 瞬间即时 steer 注入 OFF 锚点（流式
            // 当轮可见，非流式落盘下轮可见），成功即清 notice，
            // 失败保留由下轮 before_agent_start 兑底
            "let pendingOffNotice = false;",
            "pendingOffNotice = true;",
            "pushOffNotice();",
            "function pushOffNotice(): void {",
            "Plan mode is off now.",
        ] {
            assert!(PLAN_MODE_TS.contains(needle), "missing {needle}");
        }
    }
}
