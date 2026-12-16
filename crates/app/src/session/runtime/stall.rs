//! 流看门狗（031 提交计划卡死修复，2026-11-30）。
//!
//! 真机报障：计划模式提交计划时「工作中」无限转——模型以巨型工具参数
//! （整份计划 markdown）生成 `present_plan` 调用，GLM 档 8.6 t/s 慢速
//! 生成数分钟，期间 zai 静默断流（无报错无 FIN）或假死观感；pi/PF 无
//! 流看门狗，只能人工 ESC。ZCode 同场景不卡死的关键差异即
//! `model_stream_stalled` 空闲看门狗（adapters/model/stream-idle-timeout.ts）
//! + 显式收轮策略（streaming-runtime-plan.md :113/:246/:286）。
//!
//! PF 侧等价物落在**事件投影层**（pi-ai 流层摸不到）：模型流活跃窗内
//! （assistant message_start..message_end）wire 静默超阈值 → 判卡死 →
//! abort（与 ESC 同路径）→ 有资格时自动重发一次。
//!
//! 工具执行期静默是常态（bash 跑几分钟无事件），由 `model_stream_active`
//! 窗口天然排除，不会误杀。

use std::time::{Duration, Instant};

use gpui::Context;

use crate::i18n;

use super::{SessionEvent, SessionRuntime};

/// 模型流静默判死阈值：流式生成中 25s 无**任何** wire 事件即病理态
/// （流式 provider 的 delta 间隔是亚秒级；用户口径 25s，与 sleep-guard
/// 一致）。3s 巡检粒度下实际 25–28s 触发。
pub(crate) const MODEL_STREAM_STALL_SILENCE_MS: u64 = 25_000;

/// 首包延迟（TTFT）超时阈值：prompt 发出后 assistant message_start 迟迟
/// 不来（服务端排队/预推理，2026-12-16 novels 真机实测 ~40s 零事件）。
/// 只提示不中止——排队中 abort 会丢掉已排的位置，重发照样排队。
pub(crate) const MODEL_TTFT_STALL_MS: u64 = 45_000;

/// 看门狗决策（纯函数，便于单测）：当前是否应判卡死。
/// 窗口未开 / 轮不在跑 / 已切断 / 静默不足 → 否。
fn stall_should_fire(
    agent_running: bool,
    model_stream_active: bool,
    stream_cut: bool,
    last_wire_activity: Option<Instant>,
    now: Instant,
) -> bool {
    if !agent_running || !model_stream_active || stream_cut {
        return false;
    }
    match last_wire_activity {
        Some(last) => {
            now.duration_since(last) >= Duration::from_millis(MODEL_STREAM_STALL_SILENCE_MS)
        }
        None => false,
    }
}

/// 首包看门狗决策（纯函数）：轮在跑、流窗未开（首包未到）、未切断、
/// AgentStart 后静默超阈、Toast 未发过 → 提示一次。
fn ttft_should_fire(
    agent_running: bool,
    model_stream_active: bool,
    stream_cut: bool,
    ttft_started_at: Option<std::time::Instant>,
    toast_fired: bool,
    now: std::time::Instant,
) -> bool {
    if !agent_running || model_stream_active || stream_cut || toast_fired {
        return false;
    }
    match ttft_started_at {
        Some(t) => now.duration_since(t) >= std::time::Duration::from_millis(MODEL_TTFT_STALL_MS),
        None => false,
    }
}

/// 自动重发资格（纯函数）：纯生成轮（从未到过工具阶段）+ 本动作链未用
/// 过重发 + 手头有原 prompt。
fn resend_candidate(
    turn_tool_ran: bool,
    stall_resend_used: bool,
    last_sent_prompt: Option<&str>,
) -> Option<String> {
    if turn_tool_ran || stall_resend_used {
        return None;
    }
    last_sent_prompt
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

impl SessionRuntime {
    /// 3s 巡检（startup/pumps.rs 主泵派生拍）：卡死判定的唯一入口。
    pub(crate) fn check_stream_stall(&mut self, cx: &mut Context<Self>) {
        // 首包等待（TTFT）分支先行：流窗未开时流内判定无从谈起。
        // 只提示不中止（用户定稿 2026-12-16）：排队中 abort 白排，等真首包。
        if ttft_should_fire(
            self.agent_running,
            self.model_stream_active,
            self.stream_cut,
            self.ttft_started_at,
            self.ttft_toast_fired,
            Instant::now(),
        ) {
            self.ttft_toast_fired = true;
            let secs = self
                .ttft_started_at
                .map(|t| Instant::now().duration_since(t).as_secs())
                .unwrap_or(0);
            self.notify_toast(
                i18n::tf("status.ttft_stalled", &[("secs", secs.to_string())]).into(),
                cx,
            );
            cx.emit(SessionEvent::Changed);
            return;
        }
        // 装填态已在等 AgentSettled 兑现，不重复 fire
        if self.stall_resend.is_some() {
            return;
        }
        if !stall_should_fire(
            self.agent_running,
            self.model_stream_active,
            self.stream_cut,
            self.last_wire_activity,
            Instant::now(),
        ) {
            return;
        }
        // 观察窗/子代理会话：无输入通道（044-0），abort 是第二驱动，跳过
        if self.observer {
            return;
        }
        self.model_stream_active = false;
        let resend = resend_candidate(
            self.turn_tool_ran,
            self.stall_resend_used,
            self.last_sent_prompt.as_deref(),
        );
        if resend.is_some() {
            // 装填：AgentSettled 时兑现重发。本链机会用掉（下次手动发送复位）
            self.stall_resend = resend.clone();
            self.stall_resend_used = true;
        }
        // 黄字留痕装填（2026-12-16 用户令：toast 3s 即逝、切走再回无痕）：
        // 文案区分已重发与否，AgentSettled 时写进本轮末条 aborted assistant
        // 消息（stall_notice），渲染层显持久黄字框
        let notice_key = if resend.is_some() {
            "status.stream_stalled_notice_resend"
        } else {
            "status.stream_stalled_notice"
        };
        self.stall_mark = Some(i18n::tr(notice_key).to_string());
        // abort 与 ESC 同路径（Abort+ClearQueue+本地队列退回编辑器）
        self.abort_stream(cx);
        cx.emit(SessionEvent::StreamStalled);
        match resend {
            Some(_) => self.notify_toast(i18n::tr("status.stream_stalled_resend").into(), cx),
            None => self.notify_toast(i18n::tr("status.stream_stalled_stop").into(), cx),
        }
    }

    /// AgentSettled 兑现装填的重发（on_event.rs AgentSettled 臂尾部调用；
    /// 此时 pi 已 idle、abort/clear_queue 已撤净在途与队列）。
    pub(super) fn resend_stalled_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        if self.agent.session.is_none() {
            return;
        }
        let cmd = pi_link::protocol::Command::Prompt {
            message: text.clone(),
            images: Vec::new(),
            streaming_behavior: None,
        };
        if self.rpc(&cmd) {
            self.status = "running".into();
            // 乐观上屏走同一漏斗（气泡 + 回显去重 + last_sent_prompt 盖章）
            self.optimistic_send(text, true, cx);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs_ago: u64) -> (Instant, Instant) {
        let now = Instant::now();
        (now - Duration::from_secs(secs_ago), now)
    }

    #[test]
    fn fires_on_model_stream_silence() {
        let (last, now) = at(MODEL_STREAM_STALL_SILENCE_MS / 1000 + 1);
        assert!(stall_should_fire(true, true, false, Some(last), now));
    }

    #[test]
    fn quiet_below_threshold_does_not_fire() {
        let (last, now) = at(3);
        assert!(!stall_should_fire(true, true, false, Some(last), now));
    }

    #[test]
    fn tool_phase_window_excluded() {
        // 工具执行期（窗口关）静默再久也不判死——bash 跑几分钟是常态
        let (last, now) = at(600);
        assert!(!stall_should_fire(true, false, false, Some(last), now));
    }

    #[test]
    fn idle_or_cut_or_unstamped_excluded() {
        let (last, now) = at(600);
        assert!(!stall_should_fire(false, true, false, Some(last), now));
        assert!(!stall_should_fire(true, true, true, Some(last), now));
        assert!(!stall_should_fire(true, true, false, None, now));
    }

    #[test]
    fn resend_only_for_pure_generation_turn() {
        let prompt = Some("修订计划：统一 25s".to_string());
        // 纯生成轮 + 未用过 → 有资格
        assert_eq!(resend_candidate(false, false, prompt.as_deref()), prompt);
        // 到过工具阶段（有副作用风险）→ 不重发
        assert_eq!(resend_candidate(true, false, prompt.as_deref()), None);
        // 本链已用过（防 stall→resend→stall 循环）→ 不重发
        assert_eq!(resend_candidate(false, true, prompt.as_deref()), None);
        // 没有 prompt 原料（如 pif-ui 自动化直发）→ 不重发
        assert_eq!(resend_candidate(false, false, None), None);
        assert_eq!(resend_candidate(false, false, Some("")), None);
    }
}
