//! 模型就地切换扩展的分发与契约（随包分发：机制照 `tasks/session_type.rs`
//! 同款——include_str! + 三级路径解析 + spawn `-e` 挂载，全档位恒挂）。
//!
//! 为什么需要它：长驻 pi 进程的模型目录快照在 spawn 时定型、此后不重读。
//! 用户在 PF 模型菜单选了一个新上架/新配置的模型，rpc `set_model` 回
//! `"Model not found: p/id"`。原先的兜底是**重绑进程**（`--model` 重建），
//! 而 `session_shutdown(quit)` 会让 pf-taskrunner `stopAll()`——跑着的后台
//! 任务被杀且按设计不发完成通知（2026-12-25 会话 01a2a7fe：agent 死等
//! 13 分钟）。
//!
//! 修法：拒绝后先发 `/pf-model-switch p id`（扩展命令，pi 在进 agent 轮
//! 之前同步执行，不进转录、不起 turn），扩展在同进程内重读本地目录后
//! `ctx.setModel`；结果经 `ctx.ui.setStatus(STATUS_KEY)` 广播回来。只有
//! 扩展报 not-found/no-auth/错误，或广播超时，才退回原路径。
//!
//! **全档位恒挂是硬约束**：`-e` 清单进共车池键
//! （`pi_link::multiplex_pool::compute_key`），按会话条件挂载会让池键
//! 随「是否切过模型」漂移，等于自己制造换车。

use std::path::{Path, PathBuf};

pub(crate) const MODEL_SWITCH_TS: &str = include_str!("model_switch.ts");

/// 扩展→PF 广播的 statusKey（model_switch.ts `STATUS_KEY` 同名）。
pub const STATUS_KEY: &str = "pf-model-switch";

/// 扩展命令名（`/pf-model-switch <provider> <modelId>`）。
pub const COMMAND: &str = "pf-model-switch";

/// 广播超时：本地重读 + setModel 正常几十毫秒；给 3s 是留给 pi 正在
/// 流式输出时命令排队的余量。超时 = PF 侧按「扩展没挂/没应答」走原路径。
pub const BROADCAST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// 扩展广播的结果载荷（model_switch.ts `SwitchOutcome` 契约）。
#[derive(Debug, Clone, PartialEq)]
pub enum SwitchOutcome {
    /// 切换成功
    Switched,
    /// 刷新后目录里仍没有这个模型
    NotFound,
    /// 该商没有可用凭据
    NoAuth,
    /// 其他错误（detail 原样带出）
    Error(String),
}

/// 一次在途的就地切换（`set_model` 被拒后改走扩展命令）。
///
/// 到齐条件是**两件**：prompt 回执 `disposition=handled`（证明扩展真的挂
/// 着并执行了，而不是 pi 把命令当普通消息发给模型）+ 一条 provider/model
/// 匹配的 `pf-model-switch` 广播。两者到达顺序不固定（实测广播先到：
/// handler 内 setStatus 先于 `preflightResult("handled")`），所以谁先到
/// 谁记账，另一个到了再结算。
#[derive(Debug, Clone, PartialEq)]
pub struct InflightModelSwitch {
    /// `/pf-model-switch` 的 prompt 回执关联 id
    pub cmd_id: String,
    pub provider: String,
    pub model: String,
    /// 广播已到时暂存的结果；None = 还没收到
    pub outcome: Option<SwitchOutcome>,
    /// prompt 回执已到：Some(handled)。None = 还没收到
    pub receipt: Option<bool>,
    /// 超时时刻：到点还没到齐 → 退回原路径（扩展挂了/没应答）
    pub deadline: std::time::Instant,
}

impl InflightModelSwitch {
    pub fn new(cmd_id: String, provider: String, model: String) -> Self {
        Self {
            cmd_id,
            provider,
            model,
            outcome: None,
            receipt: None,
            deadline: std::time::Instant::now() + BROADCAST_TIMEOUT,
        }
    }

    /// 广播是否属于本次切换（provider/model 都匹配）。
    pub fn matches(&self, provider: &str, model: &str) -> bool {
        self.provider == provider && self.model == model
    }

    /// 记回执（prompt 回执臂调）。非 handled 立即返回 `FallbackAbort`。
    pub fn note_receipt(&mut self, handled: bool) -> Option<Settle> {
        self.receipt = Some(handled);
        if !handled {
            return Some(Settle::FallbackAbort);
        }
        self.judge(std::time::Instant::now())
    }

    /// 记广播（ext_ui 臂调，调用方已 `matches` 校验）。
    pub fn note_outcome(&mut self, outcome: SwitchOutcome) -> Option<Settle> {
        self.outcome = Some(outcome);
        self.judge(std::time::Instant::now())
    }

    /// 超时检查（timer 臂调）：没到齐就按超时退回原路径。
    pub fn note_timeout(&mut self) -> Option<Settle> {
        self.judge(std::time::Instant::now())
    }

    /// 结算判定（纯函数，测试友好）：回执 + 广播都到才出结果；否则看超时。
    fn judge(&self, now: std::time::Instant) -> Option<Settle> {
        match (self.receipt, &self.outcome) {
            (Some(true), Some(outcome)) => Some(match outcome {
                SwitchOutcome::Switched => Settle::Switched,
                SwitchOutcome::NotFound => Settle::FallbackReason("not-found".into()),
                SwitchOutcome::NoAuth => Settle::FallbackReason("no-auth".into()),
                SwitchOutcome::Error(d) => Settle::FallbackReason(d.clone()),
            }),
            // 超时：任一方缺席都算扩展没应答
            _ if now >= self.deadline => Some(Settle::FallbackTimeout),
            _ => None,
        }
    }
}

/// 就地切换的结算动作。
#[derive(Debug, Clone, PartialEq)]
pub enum Settle {
    /// 扩展已在同进程切完：PF 只需同步 state（模型标签/thinking level）
    Switched,
    /// 扩展没挂，命令被当普通消息：先 abort 再退回原路径
    FallbackAbort,
    /// 扩展报错：退回原路径（原路径按 reason 决定报错/重绑）
    FallbackReason(String),
    /// 超时无人应答：退回原路径
    FallbackTimeout,
}

/// 解析广播 JSON；非本扩展契约形状返回 None（PF 走通用状态带路径）。
pub fn parse_outcome(text: &str) -> Option<(String, String, SwitchOutcome)> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    if v["v"].as_u64()? != 1 {
        return None;
    }
    let provider = v["provider"].as_str()?.to_string();
    let model = v["model"].as_str()?.to_string();
    let ok = v["ok"].as_bool()?;
    let outcome = match (ok, v["reason"].as_str()) {
        (true, _) => SwitchOutcome::Switched,
        (false, Some("not-found")) => SwitchOutcome::NotFound,
        (false, Some("no-auth")) => SwitchOutcome::NoAuth,
        (false, _) => SwitchOutcome::Error(v["detail"].as_str().unwrap_or("").to_string()),
    };
    Some((provider, model, outcome))
}

/// model_switch.ts 的磁盘绝对路径 —— `-e` 只吃真实文件路径，不吃内存。
///
/// 解析顺序（与 `crate::mode::script_path` 同机制）：
/// 1. `PI_FLASH_MODEL_SWITCH_TS` 显式覆盖（探针/调试）；
/// 2. 开发工作区源文件（编译期路径，改完即生效、无需重建）；
/// 3. 把内置内容落到 `~/.pi-flash/model_switch.ts`（内容变了才写）——
///    release 包不带源码目录，靠这一步保证 `-e` 有路径可用。
pub(crate) fn script_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("PI_FLASH_MODEL_SWITCH_TS") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("session")
        .join("model_switch.ts");
    if dev.is_file() {
        return Some(dev);
    }
    let dir = pi_link::paths::ensure_dir()?;
    let path = dir.join("model_switch.ts");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(MODEL_SWITCH_TS) {
        std::fs::write(&path, MODEL_SWITCH_TS).ok()?;
    }
    Some(path)
}

/// 全档位追加的挂载参数：`-e <model_switch.ts>`。
pub(crate) fn mount_args() -> Vec<String> {
    match script_path() {
        Some(p) => vec!["-e".into(), p.to_string_lossy().into_owned()],
        None => {
            eprintln!(
                "model-switch: model_switch.ts 解析失败（无 dev 资产且 ~/.pi-flash 不可写）\
				 ——切新模型将退回重绑进程（在跑的后台任务会被终止）"
            );
            Vec::new()
        }
    }
}

/// 组一条 `/pf-model-switch p id` prompt 命令文本。
pub fn command_text(provider: &str, id: &str) -> String {
    format!("/{COMMAND} {provider} {id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_args_pair() {
        if std::env::var("PI_FLASH_MODEL_SWITCH_TS").is_ok() {
            return; // 显式覆盖环境跳过精确断言，只验形状
        }
        let args = mount_args();
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], "-e");
        assert!(args[1].ends_with("model_switch.ts"));
        assert!(Path::new(&args[1]).is_file(), "挂载路径必须真实存在");
    }

    #[test]
    fn ts_contract() {
        // 扩展契约自检：改键名/命令名/广播形状先改这里
        assert!(MODEL_SWITCH_TS.contains(&format!("\"{STATUS_KEY}\"")));
        assert!(
            MODEL_SWITCH_TS.contains(&format!("export const COMMAND = \"{COMMAND}\"")),
            "命令名常量（Rust 侧 command_text 与 .ts 必须同名）"
        );
        assert!(
            MODEL_SWITCH_TS.contains("pi.registerCommand(COMMAND"),
            "注册入口"
        );
        assert!(
            MODEL_SWITCH_TS.contains("allowNetwork: false"),
            "只重读本地，不联网"
        );
        assert!(MODEL_SWITCH_TS.contains("modelRegistry.refresh"));
        // setModel 只在 pi 根对象上（真机冒烟抓过 ctx.setModel is not a function）
        assert!(
            MODEL_SWITCH_TS.contains("pi.setModel"),
            "setModel 必须走 pi 根对象"
        );
        // 精确到调用形式：注释里允许出现 ctx.setModel 字样（记录踩过的坑）
        assert!(
            !MODEL_SWITCH_TS.contains("await ctx.setModel("),
            "ctx 上没有 setModel，不能调"
        );
        for reason in ["\"not-found\"", "\"no-auth\"", "\"error\""] {
            assert!(MODEL_SWITCH_TS.contains(reason), "缺 reason 分支 {reason}");
        }
    }

    #[test]
    fn parses_all_outcomes() {
        let p = |s: &str| parse_outcome(s).map(|(p, m, _)| (p, m));
        assert_eq!(
            parse_outcome(r#"{"v":1,"ok":true,"provider":"zai","model":"glm-5.4"}"#),
            Some(("zai".into(), "glm-5.4".into(), SwitchOutcome::Switched))
        );
        assert_eq!(
            p("{\"v\":1,\"ok\":true}"),
            None,
            "缺 provider/model 的广播不认"
        );
        let reason = |s: &str| parse_outcome(s).map(|(_, _, o)| o);
        assert_eq!(
            reason(r#"{"v":1,"ok":false,"provider":"x","model":"y","reason":"not-found"}"#),
            Some(SwitchOutcome::NotFound)
        );
        assert_eq!(
            reason(r#"{"v":1,"ok":false,"provider":"x","model":"y","reason":"no-auth"}"#),
            Some(SwitchOutcome::NoAuth)
        );
        assert_eq!(
            reason(
                r#"{"v":1,"ok":false,"provider":"x","model":"y","reason":"error","detail":"boom"}"#
            ),
            Some(SwitchOutcome::Error("boom".into()))
        );
    }

    #[test]
    fn rejects_foreign_shapes() {
        // 别的扩展恰好用了同名 key、坏 JSON、旧版本号：都当没看见
        assert_eq!(parse_outcome("not json"), None);
        assert_eq!(parse_outcome(r#"{"v":2,"ok":true}"#), None);
        assert_eq!(parse_outcome(r#"{"enabled":true}"#), None);
    }

    #[test]
    fn command_text_shape() {
        // 模型 id 可能含 `/`（openrouter）：provider 与 id 之间只隔一个空格，
        // 扩展侧按首个空格切分
        assert_eq!(
            command_text("openrouter", "thinkingmachines/inkling-2-small"),
            "/pf-model-switch openrouter thinkingmachines/inkling-2-small"
        );
    }

    #[test]
    fn settle_waits_for_both_halves() {
        let mut f = InflightModelSwitch::new("cmd-7".into(), "zai".into(), "glm-5.4".into());
        assert!(f.matches("zai", "glm-5.4"));
        assert!(!f.matches("zai", "glm-5.3"), "别的模型的广播不能结算这次");

        // 谁都没到：不结算
        assert_eq!(f.note_timeout(), None);
        // 广播先到、回执未到：不结算（还得等 handled 证明扩展真的执行了）
        assert_eq!(f.note_outcome(SwitchOutcome::Switched), None);
        // 回执到、广播未到：不结算（等广播）
        let mut g = InflightModelSwitch::new("c".into(), "zai".into(), "glm-5.4".into());
        assert_eq!(g.note_receipt(true), None);
        // 到齐：成功（广播先到 → 回执到）
        assert_eq!(f.note_receipt(true), Some(Settle::Switched));
        // 到齐：成功（回执先到 → 广播到）——2026-12-25 接线测试抓到：旧实现
        // 不记回执，这一序永远等不齐
        assert_eq!(
            g.note_outcome(SwitchOutcome::Switched),
            Some(Settle::Switched)
        );

        // 扩展没挂：命令被当普通消息 → 立刻 abort（不等广播、不等超时）
        let mut h = InflightModelSwitch::new("c".into(), "zai".into(), "glm-5.4".into());
        h.outcome = Some(SwitchOutcome::Switched);
        assert_eq!(
            h.note_receipt(false),
            Some(Settle::FallbackAbort),
            "非 handled 压过已到的广播"
        );

        // 超时：任一方缺席都退回原路径
        let mut n = InflightModelSwitch::new("c".into(), "zai".into(), "glm-5.4".into());
        n.receipt = Some(true);
        n.deadline = std::time::Instant::now();
        assert_eq!(n.note_timeout(), Some(Settle::FallbackTimeout));
        let mut e = InflightModelSwitch::new("c".into(), "zai".into(), "glm-5.4".into());
        e.receipt = Some(true);
        e.deadline = std::time::Instant::now();
        assert_eq!(
            e.note_timeout(),
            Some(Settle::FallbackTimeout),
            "广播到了但回执没到也算超时"
        );

        // 扩展报错：到齐后退回原路径并带原因
        let mut r = InflightModelSwitch::new("c".into(), "zai".into(), "glm-5.4".into());
        r.note_receipt(true);
        assert_eq!(
            r.note_outcome(SwitchOutcome::NotFound),
            Some(Settle::FallbackReason("not-found".into()))
        );
        let mut r2 = InflightModelSwitch::new("c".into(), "zai".into(), "glm-5.4".into());
        r2.note_receipt(true);
        assert_eq!(
            r2.note_outcome(SwitchOutcome::Error("boom".into())),
            Some(Settle::FallbackReason("boom".into()))
        );
    }
}
