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

// ---- 095-2 定制消息面板拦截器（2026-12-12）：滤除只管 transcript，
// ---- 拦截臂照收全部定制消息；面板 = 活跃状态镜像（同日用户定调），
// ---- 事件型（completion/compaction/branch）收到即滤出，不显示。

/// live 臂：internal（pf-plan-context）/agent-only（task-completion）被
/// transcript 滤除，但拦截器照收；面板只留名单类（plan/completion）。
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
        assert_eq!(
            r.custom_msgs.len(),
            2,
            "拦截臂照收三类，面板快照口径 = plan + completion"
        );
        assert_eq!(r.custom_msgs[0].custom_type, "pf-plan-context");
        assert!(!r.custom_msgs[0].display);
        assert_eq!(r.custom_msgs[1].custom_type, "task-completion");
    });
}

/// 快照臂：compactionSummary / branchSummary 照铸拦截臂收到，但实况
/// 口径下面板只留状态注入；整表重建（project_rpc_messages）同步清空
/// 重铸，不与 live 残留叠加。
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
            1,
            "compaction/branch 事件型不进面板；custom 状态注入留单条；live 残留被重建清空"
        );
        assert_eq!(r.custom_msgs[0].custom_type, "pf-running-tasks");
        assert_eq!(r.custom_msgs[0].content, "<tasks/>");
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
    // 快照口径：面板 = 模型当前上下文；每类 keep-latest。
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
            vec!["pf-plan-context", "pf-running-tasks", "task-completion"],
            "状态注入恒单条最新；completion 同口径只留最近一次"
        );
        assert_eq!(r.custom_msgs[0].content, "plan v2");
        assert_eq!(r.custom_msgs[1].content, "<tasks>b</tasks>");
        assert_eq!(r.custom_msgs[2].content, "task 2 done");
    });
    // 空壳 = 清除信号：任务集合 N→0，扩展发 content 空的 pf-running-tasks，
    // 面板收到即撤下旧快照（不残留历史注入）。
    feed_custom_text(&rt, cx, "pf-running-tasks", "");
    rt.read_with(cx, |r, _| {
        let tys: Vec<&str> = r
            .custom_msgs
            .iter()
            .map(|m| m.custom_type.as_str())
            .collect();
        assert_eq!(
            tys,
            vec!["pf-plan-context", "task-completion"],
            "空壳撤下旧快照，completion 保留"
        );
        assert_eq!(r.custom_msgs[1].content, "task 2 done");
    });
    // 快照重建同口径：磁盘重放含历史 completion + 空壳 + plan×2，
    // 铸后只留最后一次非空状态。序 = 各类型最近一次出现的先后（面板
    // 倒序渲染「最新在上」）：plan new（ts 4）晚于 task-completion（ts 2），
    // 撤旧后排在其后。
    let msgs = vec![
        serde_json::json!({"role":"custom","customType":"pf-plan-context","content":"plan old","timestamp":1}),
        serde_json::json!({"role":"custom","customType":"task-completion","content":"task 0 done","timestamp":2}),
        serde_json::json!({"role":"custom","customType":"pf-running-tasks","content":"","timestamp":3}),
        serde_json::json!({"role":"custom","customType":"pf-plan-context","content":"plan new","timestamp":4}),
    ];
    rt.update(cx, |r, cx| r.project_rpc_messages(msgs, cx));
    rt.read_with(cx, |r, _| {
        assert_eq!(
            r.custom_msgs.len(),
            2,
            "快照重建：plan 单条最新 + completion 最近一次"
        );
        assert_eq!(r.custom_msgs[0].content, "task 0 done");
        assert_eq!(r.custom_msgs[1].content, "plan new");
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
