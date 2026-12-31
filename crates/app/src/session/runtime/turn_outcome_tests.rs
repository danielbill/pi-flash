//! 轮末结局（三色通知点）的定义锁：结局 = **最后一条 assistant 消息的
//! stopReason**，由用户消息归零、由每条 assistant 消息覆盖。
//!
//! 两个真机回归：
//! 1. pi 的 `agent_end.willRetry` 是乐观预判（先报 true，再看
//! `_prepareRetry` 决定是否真重试）。原先在这里清旗 → 退避期间被
//! 中止/未重试时，错误结局被清掉 → 错误的轮次报青蓝完成点。
//! 2. `toolResult.isError`（grep 未命中、命令非零退出）被当成轮末错误 →
//! 正常完成的轮次报红点。
use super::*;
use gpui::TestAppContext;

fn ev_start(role: &str, is_error: bool) -> Event {
    Event::MessageStart {
        role: role.into(),
        blocks: Vec::new(),
        timestamp: None,
        is_error,
        tool_call_id: None,
        custom_type: None,
        custom_display: true,
        details: None,
        raw_system: None,
    }
}

fn ev_end(role: &str, stop: &str, err: Option<&str>) -> Event {
    Event::MessageEnd {
        role: role.into(),
        blocks: Vec::new(),
        usage: None,
        timestamp: None,
        stop_reason: Some(stop.into()),
        error_message: err.map(str::to_string),
        is_error: false,
        tool_call_id: None,
        custom_type: None,
        custom_display: true,
        model: Some("m".into()),
    }
}

fn runtime(cx: &mut TestAppContext) -> gpui::Entity<SessionRuntime> {
    cx.new(|_| {
        let mut r = SessionRuntime::new("t".into(), PathBuf::from("C:\t"), None);
        r.sound_on = false;
        r
    })
}

fn feed(rt: &gpui::Entity<SessionRuntime>, cx: &mut TestAppContext, ev: Event) {
    rt.update(cx, |r, cx| r.on_event(ev, cx));
}

/// 真机回归 1：错误尝试之后 willRetry=true，但重试没跑起来（退避期间被
/// 中止/新消息打断）→ 结算必须仍是「出错」，不能被乐观预判清成完成。
#[gpui::test]
fn error_survives_optimistic_will_retry(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("user", false));
    feed(&rt, cx, ev_start("assistant", false));
    feed(
        &rt,
        cx,
        ev_end("assistant", "error", Some("Connection error.")),
    );
    assert!(rt.read_with(cx, |r, _| r.turn_error), "error 消息当即置红");
    feed(&rt, cx, Event::AgentEnd { will_retry: true });
    assert!(
        rt.read_with(cx, |r, _| r.turn_error),
        "乐观 willRetry 不得清掉已发生的错误结局"
    );
    feed(&rt, cx, Event::AgentSettled);
    assert!(rt.read_with(cx, |r, _| r.turn_error), "结算时仍是红档");
}

/// 重试真的成功：最后一条 assistant 的 stop 覆盖错误结局 → 青蓝。
#[gpui::test]
fn retry_success_overwrites_error(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("user", false));
    feed(&rt, cx, ev_start("assistant", false));
    feed(
        &rt,
        cx,
        ev_end("assistant", "error", Some("Connection error.")),
    );
    // 重试：pi 会再发一次 agent_start + 一条成功的 assistant 消息
    feed(&rt, cx, Event::AgentStart);
    feed(&rt, cx, ev_start("assistant", false));
    feed(&rt, cx, ev_end("assistant", "stop", None));
    feed(&rt, cx, Event::AgentEnd { will_retry: false });
    feed(&rt, cx, Event::AgentSettled);
    assert!(!rt.read_with(cx, |r, _| r.turn_error));
    assert!(!rt.read_with(cx, |r, _| r.turn_interrupted));
}

/// pi-flash-7ep 回归：退避窗口轮**未**结束——agent_end{willRetry:true}
/// 不得复位 agent_running（composer 停止按钮/输入框提示/等待行同源，
/// 就地复位会在退避的 2-8s 里把「停止」翻回「发送」）；auto_retry_start
/// 报倒计时；真轮末（willRetry=false + settled）才回落 idle。
#[gpui::test]
fn retry_backoff_keeps_running_state(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, Event::AgentStart);
    feed(&rt, cx, ev_start("assistant", false));
    feed(
        &rt,
        cx,
        ev_end("assistant", "error", Some("429: too many requests")),
    );
    feed(&rt, cx, Event::AgentEnd { will_retry: true });
    assert!(
        rt.read_with(cx, |r, _| r.agent_running),
        "退避窗口必须保持运行态，否则停止按钮翻回发送"
    );
    feed(
        &rt,
        cx,
        Event::AutoRetryStart {
            attempt: 1,
            max_attempts: 3,
            delay_ms: 2000,
            error_message: Some("429".into()),
        },
    );
    assert!(rt.read_with(cx, |r, _| r.agent_running));
    assert!(
        rt.read_with(cx, |r, _| r.status.contains("2s")),
        "状态行报退避倒计时，实际：{}",
        rt.read_with(cx, |r, _| r.status.clone())
    );
    // 重试跑起来并成功收尾
    feed(&rt, cx, Event::AgentStart);
    feed(&rt, cx, ev_start("assistant", false));
    feed(&rt, cx, ev_end("assistant", "stop", None));
    feed(
        &rt,
        cx,
        Event::AutoRetryEnd {
            success: true,
            attempt: 1,
            final_error: None,
        },
    );
    feed(&rt, cx, Event::AgentEnd { will_retry: false });
    feed(&rt, cx, Event::AgentSettled);
    assert!(!rt.read_with(cx, |r, _| r.agent_running), "真轮末回落 idle");
}

/// 真机回归 2：工具报错（isError）是工作过程，不是轮末结局。
#[gpui::test]
fn tool_error_is_not_a_turn_error(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("user", false));
    feed(&rt, cx, ev_start("assistant", false));
    feed(&rt, cx, ev_start("toolResult", true));
    feed(&rt, cx, ev_end("toolResult", "stop", None));
    feed(&rt, cx, ev_start("assistant", false));
    feed(&rt, cx, ev_end("assistant", "stop", None));
    feed(&rt, cx, Event::AgentSettled);
    assert!(!rt.read_with(cx, |r, _| r.turn_error));
}

/// 黄色档：length/aborted 是内部中断，非外部错误。
#[gpui::test]
fn length_stop_is_warning_not_error(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("user", false));
    feed(&rt, cx, ev_start("assistant", false));
    feed(&rt, cx, ev_end("assistant", "length", None));
    feed(&rt, cx, Event::AgentSettled);
    assert!(!rt.read_with(cx, |r, _| r.turn_error));
    assert!(rt.read_with(cx, |r, _| r.turn_interrupted));
}

/// 新一轮用户消息把上轮结局归零（上一轮的黄/红不得泄漏进下一轮）。
#[gpui::test]
fn new_user_turn_resets_outcome(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("user", false));
    feed(&rt, cx, ev_start("assistant", false));
    feed(&rt, cx, ev_end("assistant", "error", Some("boom")));
    assert!(rt.read_with(cx, |r, _| r.turn_error));
    // 用户再发一条 → 归零（重试不发用户消息，所以重试不会误清）
    feed(&rt, cx, ev_start("user", false));
    assert!(!rt.read_with(cx, |r, _| r.turn_error));
    assert!(!rt.read_with(cx, |r, _| r.turn_interrupted));
}

/// 进程死亡收尾（pi-flash-7r0）：半截工具卡就地落错误态
/// （红框 + 中断文案），已回结果的卡不动。
#[gpui::test]
fn process_death_closes_dangling_tool_calls(cx: &mut TestAppContext) {
    use pi_link::protocol::{AssistantEvent, Block};
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("assistant", false));
    feed(
        &rt,
        cx,
        Event::MessageUpdate(AssistantEvent::ToolCallStart {
            content_index: 0,
            id: "a".into(),
            tool_name: "bash".into(),
        }),
    );
    feed(
        &rt,
        cx,
        Event::MessageUpdate(AssistantEvent::ToolCallStart {
            content_index: 1,
            id: "b".into(),
            tool_name: "read".into(),
        }),
    );
    // 卡 B 先回了结果：进程死时不得被改写
    rt.update(cx, |r, _| {
        if let Block::ToolCall {
            result,
            result_arrived,
            ..
        } = &mut r.messages[0].blocks[1]
        {
            *result = "ok".into();
            *result_arrived = true;
        }
    });
    rt.update(cx, |r, _| r.fail_dangling_tool_calls());
    rt.read_with(cx, |r, _| {
        let blocks = &r.messages[0].blocks;
        let Block::ToolCall {
            result: ra,
            is_error: ea,
            args_partial: pa,
            result_arrived: va,
            ..
        } = &blocks[0]
        else {
            panic!("block 0 not toolcall")
        };
        assert!(*va && *ea && !*pa, "半截卡落错误态");
        assert!(!ra.is_empty(), "中断文案已填");
        let Block::ToolCall {
            result: rb,
            is_error: eb,
            result_arrived: vb,
            ..
        } = &blocks[1]
        else {
            panic!("block 1 not toolcall")
        };
        assert_eq!(rb, "ok", "已回结果的卡不动");
        assert!(*vb && !*eb);
    });
}

/// ProcessExited 存退出码；Unparsed 按 type 去重留痕。
#[gpui::test]
fn exit_code_and_unparsed_dedup(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, Event::ProcessExited { code: Some(1) });
    feed(
        &rt,
        cx,
        Event::Unparsed(serde_json::json!({"type":"mystery"})),
    );
    feed(
        &rt,
        cx,
        Event::Unparsed(serde_json::json!({"type":"mystery"})),
    );
    feed(
        &rt,
        cx,
        Event::Unparsed(serde_json::json!({"type":"other"})),
    );
    rt.read_with(cx, |r, _| {
        assert_eq!(r.exit_code, Some(1));
        assert_eq!(r.unparsed_types.len(), 2, "同 type 只记一次");
    });
}

/// 扩展命令收场按 pi-web `prompt_done → loadSession` 的磁盘真相语义：
/// 会话已落盘 → 盘上没有这条命令消息，摘乐观气泡；**未落盘** → pi-web
/// 的 loadSession 走 404 分支不动消息列表，气泡与侧栏 transient 行（PF
/// 伪标签）都保留。真机回归：/usage 一关，屏幕与侧栏都像没执行过。
#[gpui::test]
fn command_phase_settle_follows_disk_truth(cx: &mut TestAppContext) {
    // 未落盘：气泡 / 伪标签保留
    let rt = runtime(cx);
    rt.update(cx, |r, cx| r.optimistic_send("/usage".into(), true, cx));
    rt.update(cx, |r, cx| r.settle_command_phase(cx));
    rt.read_with(cx, |r, _| {
        assert_eq!(r.messages.len(), 1, "未落盘：命令气泡保留");
        assert_eq!(r.pending_echoes.len(), 1);
        assert!(!r.phase_waiting && !r.phase_command, "相位已收场");
    });

    // 已落盘：磁盘真相赢，摘除气泡
    let real = std::env::temp_dir().join(format!(
        "pf-cmd-settle-{}-{}.jsonl",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::write(&real, "{}\n").unwrap();
    let rt2 = runtime(cx);
    rt2.update(cx, |r, cx| {
        r.state = Some(SessionState {
            session_file: Some(real.to_string_lossy().into_owned()),
            ..Default::default()
        });
        r.optimistic_send("/usage".into(), true, cx);
        r.settle_command_phase(cx);
        assert!(r.messages.is_empty(), "已落盘：气泡随磁盘真相摘除");
        assert!(r.pending_echoes.is_empty());
        assert!(r.file.is_some(), "收场时补上文件绑定");
    });
    let _ = std::fs::remove_file(&real);
}

/// 运行中发扩展命令（agent 还在上一轮里）：handled 回执必须收场命令相位。
/// 真机回归：`agent_running` 来自**上一轮**，旧守卫 `if !agent_running`
/// 直接跳过 → 等待行永远卡在「执行扩展命令中...」。
#[gpui::test]
fn handled_settles_command_phase_while_previous_run_active(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, Event::AgentStart);
    rt.update(cx, |r, cx| r.optimistic_send("/usage".into(), true, cx));
    assert!(rt.read_with(cx, |r, _| r.phase_command && r.phase_waiting));
    feed(
        &rt,
        cx,
        Event::Response {
            id: "p1".into(),
            command: "prompt".into(),
            success: true,
            error: None,
            data: Some(serde_json::json!({"disposition": "handled"})),
        },
    );
    rt.read_with(cx, |r, _| {
        assert!(!r.phase_command, "命令相位无条件收场");
        assert!(r.phase_waiting, "上一轮仍在跑：等待行让给真轮");
        assert!(r.agent_running);
    });
}

/// flush 链上的扩展命令：排队发出的 /usage（agent 跑着时用户发的），
/// 回执也是 disposition=handled（pi 对扩展命令不开 run）。此前被 flush
/// 回执分支吞掉 → 等待行永久「执行扩展命令中」，弹窗关掉也不退。
#[gpui::test]
fn handled_on_flush_path_settles_command_phase(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    rt.update(cx, |r, cx| {
        r.optimistic_send("/usage".into(), true, cx);
        r.flush_in_flight = Some(FlushInFlight {
            id: "cmd-9".into(),
            interrupt: None,
        });
    });
    assert!(rt.read_with(cx, |r, _| r.phase_command && r.phase_waiting));
    feed(
        &rt,
        cx,
        Event::Response {
            id: "cmd-9".into(),
            command: "prompt".into(),
            success: true,
            error: None,
            data: Some(serde_json::json!({"disposition": "handled"})),
        },
    );
    rt.read_with(cx, |r, _| {
        assert!(
            !r.phase_command && !r.phase_waiting,
            "flush 路径 handled 也必须收场"
        );
        assert!(r.flush_in_flight.is_none(), "flush 关联已消化");
    });
}

/// 退避窗（retry_backoff）生命周期定义锁：AutoRetryStart 装填 → 等待行文案
/// 源（r.status 无渲染点，窗口文案必须落在可见位）；AgentStart（重试真跑）、
/// AgentEnd{willRetry:false}（定局不重试）、AgentSettled（轮末兑底）、
/// abort_stream（pi abortRetry 同款，停止即取消）四处收窗。窗内
/// agent_running 必须保持 true——停止按钮/等待行都读它。
#[gpui::test]
fn auto_retry_backoff_window_lifecycle(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, Event::AgentStart);
    feed(
        &rt,
        cx,
        Event::AutoRetryStart {
            attempt: 2,
            max_attempts: 3,
            delay_ms: 4000,
            error_message: Some("boom".into()),
        },
    );
    rt.read_with(cx, |r, _| {
        let b = r.retry_backoff.expect("退避窗装填");
        assert_eq!((b.attempt, b.max), (2, 3));
        assert!(r.agent_running, "退避期轮未结束，运行态保持");
    });
    // 重试真跑起来：窗收，等待行回「工作中」
    feed(&rt, cx, Event::AgentStart);
    assert!(rt.read_with(cx, |r, _| r.retry_backoff.is_none()));
    // 定局（不重试）：窗收
    feed(
        &rt,
        cx,
        Event::AutoRetryStart {
            attempt: 3,
            max_attempts: 3,
            delay_ms: 8000,
            error_message: None,
        },
    );
    feed(&rt, cx, Event::AgentEnd { will_retry: false });
    assert!(rt.read_with(cx, |r, _| r.retry_backoff.is_none()));
    // 轮末兑底：窗收
    feed(
        &rt,
        cx,
        Event::AutoRetryStart {
            attempt: 1,
            max_attempts: 3,
            delay_ms: 2000,
            error_message: None,
        },
    );
    feed(&rt, cx, Event::AgentSettled);
    rt.read_with(cx, |r, _| {
        assert!(r.retry_backoff.is_none(), "结算收窗");
        assert!(!r.agent_running);
    });
    // 中止收窗（session None 只走本地复位，同真机 abortRetry 语义）
    feed(&rt, cx, Event::AgentStart);
    feed(
        &rt,
        cx,
        Event::AutoRetryStart {
            attempt: 1,
            max_attempts: 3,
            delay_ms: 2000,
            error_message: None,
        },
    );
    rt.update(cx, |r, cx| r.abort_stream(cx));
    rt.read_with(cx, |r, _| {
        assert!(r.retry_backoff.is_none(), "中止取消退避窗");
        assert!(!r.agent_running);
    });
}

/// 流看门狗黄字留痕锁（2026-12-16 真机：ghzw 会话看门狗 abort 只有 3s
/// toast，切走再回无痕 = 观感静默断；用户令持久黄字）。定义：fire 装填
/// stall_mark 文案 → AgentSettled 写进本轮末条 aborted assistant 消息
///（stall_notice，渲染层黄字框）；纯 thinking 轮（无 answer）也要标上。
#[gpui::test]
fn stall_fire_marks_aborted_final_message(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("assistant", false));
    rt.update(cx, |r, _| {
        r.agent_running = true;
        r.model_stream_active = true;
        r.last_wire_activity = Some(std::time::Instant::now() - std::time::Duration::from_secs(26));
    });
    rt.update(cx, |r, cx| r.check_stream_stall(cx));
    rt.read_with(cx, |r, _| {
        assert!(r.stall_mark.is_some(), "fire 装填黄字文案");
        assert!(r.stall_resend.is_none(), "无 last_sent_prompt → 不重发");
    });
    feed(
        &rt,
        cx,
        ev_end("assistant", "aborted", Some("Request was aborted")),
    );
    feed(&rt, cx, Event::AgentSettled);
    rt.read_with(cx, |r, _| {
        assert!(r.stall_mark.is_none(), "settled 消化装填");
        let last = r
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::Assistant)
            .expect("aborted assistant 消息");
        assert_eq!(last.stop_reason.as_deref(), Some("aborted"));
        assert!(last.stall_notice.is_some(), "看门狗轮必须带黄字标");
    });
}

/// 防串轮锁：fire → abort 后 settled 未到，用户抢发新消息（乐观发送
/// 漏斗）→ stall_mark 作废，旧轮不打标——黄字只属于看门狗轮，不隔轮
/// 串到后续轮。
#[gpui::test]
fn stall_mark_cleared_on_new_prompt(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("assistant", false));
    rt.update(cx, |r, _| {
        r.agent_running = true;
        r.model_stream_active = true;
        r.last_wire_activity = Some(std::time::Instant::now() - std::time::Duration::from_secs(26));
    });
    rt.update(cx, |r, cx| r.check_stream_stall(cx));
    rt.read_with(cx, |r, _| assert!(r.stall_mark.is_some()));
    rt.update(cx, |r, cx| {
        r.optimistic_send("？".into(), false, cx);
    });
    rt.read_with(cx, |r, _| {
        assert!(r.stall_mark.is_none(), "新 prompt 作废装填");
    });
}

/// 首包看门狗锁（2026-12-16 novels 真机：glm-5.3-flash 高峰 TTFT ~40s，
/// 界面空白无提示——流看门狗只盯流内，等首包阶段不设防）。定义：
/// AgentStart 后 45s 无 assistant message_start → 巡检一次性 Toast，
/// **不中止不重发**（排队中 abort 会丢掉已排的位置）；首包到达收闸。
#[gpui::test]
fn ttft_fire_toasts_once(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, Event::AgentStart);
    rt.update(cx, |r, _| {
        r.ttft_started_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(46));
    });
    rt.update(cx, |r, cx| r.check_stream_stall(cx));
    rt.read_with(cx, |r, _| {
        assert!(r.ttft_toast_fired, "fire 一次性 Toast");
        assert!(r.stall_resend.is_none(), "TTFT 不中止不重发");
        assert!(r.agent_running, "轮继续跑");
    });
    // 3s 巡检重复拍：不连发
    rt.update(cx, |r, cx| r.check_stream_stall(cx));
    rt.read_with(cx, |r, _| assert!(r.ttft_toast_fired));
}

/// 首包到达（assistant message_start）收闸：TTFT 提示消失、巡检不再发，
/// 流窗正常开。
#[gpui::test]
fn ttft_cleared_on_first_packet(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, Event::AgentStart);
    rt.update(cx, |r, _| {
        r.ttft_started_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(46));
    });
    feed(&rt, cx, ev_start("assistant", false));
    rt.read_with(cx, |r, _| {
        assert!(r.ttft_started_at.is_none(), "首包收表");
        assert!(!r.ttft_toast_fired);
        assert!(r.model_stream_active, "流窗开");
    });
}

/// 限速一轮回 4 条错误卡（初次 + 3 次自动重试全败）：**屏幕上全留**。
/// pi 的 context_edit(null) 只剔模型上下文，它自己的 TUI 也把失败回复留在
/// 聊天区；此前对齐到屏幕（AutoRetryStart pop）是多余的，且摘掉长回复会让
/// 列表骤缩、等待行被贴底胶水推出屏幕（2026-12-31 用户报障，定夺：不摘）。
/// 事件序列：fail#1 → ARS#1 → fail#2 → ARS#2 → fail#3 → ARS#3 →
/// fail#4（终局，无 ARS）。
#[gpui::test]
fn auto_retry_keeps_failed_attempts_on_screen(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("user", false));
    feed(&rt, cx, ev_start("assistant", false));
    feed(
        &rt,
        cx,
        ev_end(
            "assistant",
            "error",
            Some(
                r#"429: {"message":"Provider returned error","metadata":{"raw":"rate-limited upstream"}}"#,
            ),
        ),
    );
    feed(&rt, cx, Event::AgentEnd { will_retry: true });
    assert!(rt.read_with(cx, |r, _| r.turn_error), "失败当即置红");
    for attempt in 1..=3u32 {
        feed(
            &rt,
            cx,
            Event::AutoRetryStart {
                attempt,
                max_attempts: 3,
                delay_ms: 2000,
                error_message: Some("429".into()),
            },
        );
        rt.read_with(cx, |r, _| {
            assert_eq!(
                r.messages.len(),
                (attempt as usize) + 1,
                "失败尝试留在屏幕上"
            );
            assert!(r.turn_error, "失败回复还在屏幕上 → 红档保持");
        });
        feed(&rt, cx, Event::AgentStart);
        feed(&rt, cx, ev_start("assistant", false));
        feed(
            &rt,
            cx,
            ev_end(
                "assistant",
                "error",
                Some(
                    r#"429: {"message":"Provider returned error","metadata":{"raw":"rate-limited upstream"}}"#,
                ),
            ),
        );
        feed(
            &rt,
            cx,
            Event::AgentEnd {
                will_retry: attempt < 3,
            },
        );
    }
    feed(&rt, cx, Event::AgentSettled);
    rt.read_with(cx, |r, _| {
        assert_eq!(r.messages.len(), 5, "user + 4 条失败尝试全留");
        assert!(r.turn_error, "终局红档点位");
        let last = r.messages.last().unwrap();
        assert_eq!(last.stop_reason.as_deref(), Some("error"));
        assert!(last.is_transient_error(), "限速错误 → 黄档警告框");
        assert_eq!(last.friendly_error_message(), "rate-limited upstream");
    });
}

/// 乐观 willRetry 之后没有 AutoRetryStart（退避被中止）：消息照常保持、
/// 红档不丢（AutoRetryStart 本就不动消息，这里锁的是「没有它也不丢」）。
#[gpui::test]
fn error_stays_without_auto_retry_start(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    feed(&rt, cx, ev_start("user", false));
    feed(&rt, cx, ev_start("assistant", false));
    feed(
        &rt,
        cx,
        ev_end("assistant", "error", Some("Connection error.")),
    );
    feed(&rt, cx, Event::AgentEnd { will_retry: true });
    // 没有 AutoRetryStart（退避被中止）：消息保持、红档不丢
    feed(&rt, cx, Event::AgentSettled);
    rt.read_with(cx, |r, _| {
        assert_eq!(r.messages.len(), 2, "无剔除事件 → 消息保持");
        assert!(r.turn_error, "错误结局保持");
    });
}
