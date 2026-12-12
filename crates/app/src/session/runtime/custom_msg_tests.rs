//! custom 消息 live 事件回归锁（pi-flash-9eck）：`message_start` 的
//! customType/display/details 必须落表——background 子代理终态归一
//! （messages::apply_completion_messages）按
//! `custom_type=="subagent-completion"` + `details.childId` 找 patch，
//! live 事件臂此前丢弃这两个字段，卡片转圈到永远（重开会话走磁盘
//! 重放才自愈，见 stream.rs on_message_start custom 臂）。

use super::*;
use gpui::TestAppContext;

fn feed_custom(
    rt: &gpui::Entity<SessionRuntime>,
    cx: &mut TestAppContext,
    custom_type: Option<&str>,
    display: bool,
    details: Option<serde_json::Value>,
) {
    let ev = Event::MessageStart {
        role: "custom".into(),
        blocks: vec![pi_link::protocol::Block::Text {
            content_index: 0,
            text: "Background subagent sub-1 finished.".into(),
        }],
        timestamp: None,
        is_error: false,
        tool_call_id: None,
        custom_type: custom_type.map(str::to_string),
        custom_display: display,
        details,
        raw_system: None,
    };
    rt.update(cx, |r, cx| r.on_event(ev, cx));
}

/// subagent-completion 终态消息：customType + details 原样落表。
#[gpui::test]
fn completion_custom_msg_keeps_type_and_details(cx: &mut TestAppContext) {
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new("custom-t".into(), PathBuf::from("C:/t"), None);
        r.sound_on = false;
        r
    });
    feed_custom(
        &rt,
        cx,
        Some("subagent-completion"),
        true,
        Some(serde_json::json!({
            "childId": "sub-1",
            "stopReason": "completed",
            "session_file": "C:/t/sub-1.jsonl"
        })),
    );
    rt.read_with(cx, |r, _| {
        assert_eq!(r.messages.len(), 1);
        let m = &r.messages[0];
        assert_eq!(m.role, Role::Custom);
        assert_eq!(
            m.custom_type.as_deref(),
            Some("subagent-completion"),
            "customType 必须落表（回灌按它筛选 patch）"
        );
        let details = m.details.as_ref().expect("details 必须落表");
        assert_eq!(details["childId"], "sub-1");
        assert_eq!(details["stopReason"], "completed");
    });
}

/// display:false 的扩展消息照原样落表（渲染层折叠暗卡口径）。
#[gpui::test]
fn hidden_custom_msg_keeps_display_flag(cx: &mut TestAppContext) {
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new("custom-t".into(), PathBuf::from("C:/t"), None);
        r.sound_on = false;
        r
    });
    feed_custom(&rt, cx, Some("some-ext"), false, None);
    rt.read_with(cx, |r, _| {
        let m = &r.messages[0];
        assert!(!m.custom_display, "display:false 不得被硬编码成 true");
        assert_eq!(m.custom_type.as_deref(), Some("some-ext"));
    });
}

/// 任务完成通知只给 agent：live 流不落 transcript（人的通知 = `ctx.ui.notify`
/// 扩展消息 toast，与 pf-subagents 同一条通道；磁盘尾读同款过滤）。
#[gpui::test]
fn task_completion_msg_is_hidden_from_transcript(cx: &mut TestAppContext) {
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new("custom-t".into(), PathBuf::from("C:/t"), None);
        r.sound_on = false;
        r
    });
    feed_custom(&rt, cx, Some("task-completion"), false, None);
    rt.read_with(cx, |r, _| {
        assert!(r.messages.is_empty(), "task-completion 不得进入 transcript");
    });
}

// ---- 095-2 定制消息面板拦截器（2026-12-12）：滤除只管 transcript，面板
// ---- 必须含 agent 实际收到的全部定制消息（含 internal/agent-only）。

/// live 臂：internal（pf-plan-context）/agent-only（task-completion）被
/// transcript 滤除，但拦截器照收——面板 = agent 实际上下文。
#[gpui::test]
fn interceptor_captures_filtered_out_custom(cx: &mut TestAppContext) {
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new("custom-t".into(), PathBuf::from("C:/t"), None);
        r.sound_on = false;
        r
    });
    feed_custom(&rt, cx, Some(crate::mode::CONTEXT_CUSTOM_TYPE), false, None);
    feed_custom(
        &rt,
        cx,
        Some(crate::session::messages::TASK_COMPLETION_CUSTOM),
        false,
        None,
    );
    feed_custom(&rt, cx, Some("normal-ext"), true, None);
    rt.read_with(cx, |r, _| {
        assert_eq!(r.messages.len(), 1, "只有 normal-ext 进 transcript");
        assert_eq!(r.custom_msgs.len(), 3, "拦截器三条全收（滤除点之前）");
        assert_eq!(r.custom_msgs[0].custom_type, "pf-plan-context");
        assert_eq!(r.custom_msgs[1].custom_type, "task-completion");
        assert!(!r.custom_msgs[1].display);
        assert_eq!(r.custom_msgs[2].custom_type, "normal-ext");
        assert!(r.custom_msgs[2].display);
    });
}

/// 快照臂：compactionSummary / branchSummary（convertToLlm 送 LLM、此前
/// 落兜底丢弃的两类）照铸面板条目；整表重建（project_rpc_messages）
/// 同步清空重铸，不与 live 残留叠加。
#[gpui::test]
fn snapshot_rebuild_captures_compaction_and_branch_summary(cx: &mut TestAppContext) {
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new("custom-t".into(), PathBuf::from("C:/t"), None);
        r.sound_on = false;
        r
    });
    // 先 live 收一条，快照重建必须把它清掉（整表权威）
    feed_custom(&rt, cx, Some("stale-live"), true, None);
    let msgs = vec![
        serde_json::json!({"role":"user","content":"hi","timestamp":1000}),
        serde_json::json!({"role":"compactionSummary","summary":"kept a..b","timestamp":2000}),
        serde_json::json!({"role":"custom","customType":"pf-running-tasks","content":"<tasks/>","display":false,"timestamp":3000}),
        serde_json::json!({"role":"branchSummary","summary":"forked at c","timestamp":4000}),
    ];
    rt.update(cx, |r, cx| r.project_rpc_messages(msgs, cx));
    rt.read_with(cx, |r, _| {
        assert_eq!(
            r.custom_msgs.len(),
            3,
            "compaction/custom/branch 三条；live 残留被重建清空"
        );
        assert_eq!(r.custom_msgs[0].custom_type, "compaction");
        assert_eq!(r.custom_msgs[0].content, "kept a..b");
        assert!(
            r.custom_msgs[0].display,
            "非 custom role 无 display 字段，默认 true"
        );
        assert_eq!(r.custom_msgs[1].custom_type, "pf-running-tasks");
        assert_eq!(r.custom_msgs[2].custom_type, "branch_summary");
        assert_eq!(r.custom_msgs[2].content, "forked at c");
        assert_eq!(r.custom_msgs[2].ts, Some(4000));
    });
}

/// keep-latest（2026-12-12 用户否决「面板=历史」）：pf-plan-context /
/// pf-running-tasks 与扩展 context 钩子同口径恒单条——多条历史里只留
/// 最后一条；其他类型（task-completion 等）不去重。
#[gpui::test]
fn keep_latest_types_dedup_to_snapshot(cx: &mut TestAppContext) {
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new("custom-t".into(), PathBuf::from("C:/t"), None);
        r.sound_on = false;
        r
    });
    for (ty, text) in [
        ("pf-plan-context", "plan v1"),
        ("pf-running-tasks", "<tasks>a</tasks>"),
        ("pf-plan-context", "plan v2"),
        ("task-completion", "task 1 done"),
        ("pf-running-tasks", "<tasks>b</tasks>"),
        ("task-completion", "task 2 done"),
    ] {
        feed_custom_text(&rt, cx, ty, text);
    }
    rt.read_with(cx, |r, _| {
        let tys: Vec<&str> = r
            .custom_msgs
            .iter()
            .map(|m| m.custom_type.as_str())
            .collect();
        assert_eq!(
            tys,
            vec![
                "pf-plan-context",
                "task-completion",
                "pf-running-tasks",
                "task-completion"
            ],
            "plan/run 保持最新一份，completion 不去重"
        );
        assert_eq!(r.custom_msgs[0].content, "plan v2");
        assert_eq!(r.custom_msgs[2].content, "<tasks>b</tasks>");
    });
    // 快照重建同口径：整表铸后 keep-latest
    let msgs = vec![
        serde_json::json!({"role":"custom","customType":"pf-plan-context","content":"plan old","timestamp":1}),
        serde_json::json!({"role":"custom","customType":"pf-plan-context","content":"plan new","timestamp":2}),
    ];
    rt.update(cx, |r, cx| r.project_rpc_messages(msgs, cx));
    rt.read_with(cx, |r, _| {
        assert_eq!(r.custom_msgs.len(), 1, "快照重建恒单条最新");
        assert_eq!(r.custom_msgs[0].content, "plan new");
    });
}

/// feed_custom 的多文本变体：正文可区分的 custom 事件。
fn feed_custom_text(
    rt: &gpui::Entity<SessionRuntime>,
    cx: &mut TestAppContext,
    custom_type: &str,
    text: &str,
) {
    let ev = Event::MessageStart {
        role: "custom".into(),
        blocks: vec![pi_link::protocol::Block::Text {
            content_index: 0,
            text: text.into(),
        }],
        timestamp: None,
        is_error: false,
        tool_call_id: None,
        custom_type: Some(custom_type.to_string()),
        custom_display: false,
        details: None,
        raw_system: None,
    };
    rt.update(cx, |r, cx| r.on_event(ev, cx));
}
