//! 派发账本回归：**两种调用者同一条路**（模型直调 / codemode 脚本里的
//! `tools.agent`）、被拒不落点、终态来源、快照重建幂等。
//!
//! 2026-11-08 报障现场：一轮 12 个调用里 3 个经 codemode 派出，transcript
//! 只多了一个 `codemode` 块，扫消息投影出来是 **0 个点**；下一轮直调 7 个
//! 才画出 7 个点。根因不是投影算错，而是**没有会话状态层**，渲染层只能靠
//! 扫 transcript 反推。

use super::*;
use crate::session::Role;
use crate::session::messages::Msg;
use pi_link::protocol::Block;

fn msg(role: Role, blocks: Vec<Block>) -> Msg {
    Msg {
        role,
        blocks,
        usage: None,
        entry_id: None,
        ts: Some(1),
        end_ts: None,
        stop_reason: None,
        error_message: None,
        custom_type: None,
        custom_display: true,
        details: None,
        model: None,
        bash: None,
    }
}

fn call(id: &str, name: &str) -> Block {
    Block::ToolCall {
        content_index: 0,
        id: id.into(),
        name: name.into(),
        args: "{}".into(),
        result: String::new(),
        is_error: false,
        images: Vec::new(),
        duration_s: None,
        details: None,
        args_partial: false,
        result_arrived: false,
    }
}

/// codemode 脚本里的 `tools.agent` 派发：pi 的事件形状
/// （`NestedToolCallRunner`：id = `<父调用>/N`，另带 parentToolCallId）。
#[test]
fn nested_dispatch_makes_a_dot_like_a_direct_call() {
    let mut led = SubagentLedger::default();
    // 直调：模型自己发的 agent 调用
    assert!(led.start("t1", AGENT_TOOL, None, 0, None, 0));
    // 嵌套：codemode 块 t2 内部派出 3 个
    for n in 1..=3 {
        let id = format!("t2/{n}");
        assert!(led.start(&id, AGENT_TOOL, Some("t2"), 0, None, 0));
    }
    // 非派发工具不上账
    assert!(!led.start("t9", "bash", None, 0, None, 0));
    assert_eq!(led.len(), 4);
    assert_eq!(led.turn_tones(), vec![vec![DotTone::Muted; 4]]);
}

/// 被 `CAPACITY_REACHED` 拒掉的调用：有 start 有 end，但**没有子代理**——
/// 点阵不能画（点 = 子代理数，不是调用数）。
#[test]
fn rejected_dispatch_leaves_no_dot() {
    let mut led = SubagentLedger::default();
    led.start("t1/1", AGENT_TOOL, Some("t1"), 0, None, 0);
    let details = serde_json::json!({ "error_code": "CAPACITY_REACHED" });
    assert!(led.finish("t1/1", AGENT_TOOL, true, Some(&details), 0, 0));
    assert!(
        led.turn_tones().iter().all(|t| t.is_empty()),
        "被拒不占点：{:?}",
        led.turn_tones()
    );
}

/// 终态上色：completed 青 / aborted·max_turns 橙 / error 红。
#[test]
fn finish_paints_the_terminal_tone() {
    let mut led = SubagentLedger::default();
    let cases = [
        ("a", "completed", DotTone::Notice),
        ("b", "aborted", DotTone::Warn),
        ("c", "max_turns", DotTone::Warn),
        ("d", "error", DotTone::Danger),
    ];
    for (id, stop, _) in cases {
        led.start(id, AGENT_TOOL, None, 0, None, 0);
        let details = serde_json::json!({ "child_id": format!("c-{id}"), "stop_reason": stop });
        led.finish(id, AGENT_TOOL, stop == "error", Some(&details), 0, 0);
    }
    assert_eq!(
        led.turn_tones()[0],
        cases.iter().map(|(_, _, tone)| *tone).collect::<Vec<_>>()
    );
}

/// 后台派发：toolResult 只是 ack（没有 stop_reason），终态走
/// `subagent-settled` 条目 / completion 消息 —— settle 按 child_id 归位。
#[test]
fn settle_by_child_id_fills_the_terminal_state() {
    let mut led = SubagentLedger::default();
    led.start("t1", AGENT_TOOL, None, 0, None, 0);
    // ack：status=started + child_id，不算终态
    led.finish(
        "t1",
        AGENT_TOOL,
        false,
        Some(&serde_json::json!({ "child_id": "c1", "status": "started" })),
        0,
        0,
    );
    assert_eq!(led.turn_tones()[0], vec![DotTone::Muted], "ack 仍是运行中");

    assert!(led.settle("c1", Some("completed"), 0));
    assert_eq!(led.turn_tones()[0], vec![DotTone::Notice]);
    // 幂等：同值再来不报变更（否则每帧 nav 重建）
    assert!(!led.settle("c1", Some("completed"), 0));
    // 未知 child 不报变更
    assert!(!led.settle("nope", Some("completed"), 0));
}

/// 派发轮序**定格**在派发那一刻：之后到达的消息（含新一轮 User）不会把
/// 既有记录挪走——旧投影实现的「第 2 轮的点画在第 3 轮卡上」由此根除。
#[test]
fn dispatch_turn_is_fixed_at_dispatch_time() {
    let mut led = SubagentLedger::default();
    led.start("t1", AGENT_TOOL, None, 1, None, 0);
    // 后续轮次再派
    led.start("t2", AGENT_TOOL, None, 2, None, 0);
    let tones = led.turn_tones();
    assert_eq!(tones.len(), 3, "第 0 轮无点也占位（序号不得塌缩）");
    assert!(tones[0].is_empty());
    assert_eq!(tones[1].len(), 1, "第 1 轮的点留在第 1 轮");
    assert_eq!(tones[2].len(), 1);
}

/// 快照重建：从 transcript 的 `agent` 块回放历史，且与随后到达的实时事件
/// 按 `toolCallId` 去重（不重复画点、不丢新点）。
#[test]
fn seed_from_transcript_dedupes_with_live_events() {
    let msgs = vec![
        msg(Role::User, Vec::new()),
        msg(
            Role::Assistant,
            vec![
                // 直调派发：transcript 里有块
                call("t1", AGENT_TOOL),
                // codemode：块名不是 agent（内层派发在 transcript 里不可见）
                call("t2", "codemode"),
            ],
        ),
    ];
    let mut led = SubagentLedger::default();
    led.reset_and_seed(&msgs, 0);
    assert_eq!(led.len(), 1, "只有直调的块能回放");
    assert_eq!(led.turn_tones()[0], vec![DotTone::Muted]);

    // 重放同一条 start（快照与事件撞车）：不重复记账
    assert!(led.start("t1", AGENT_TOOL, None, 0, None, 0));
    assert_eq!(led.len(), 1);
    assert_eq!(led.turn_tones()[0].len(), 1);

    // 嵌套派发在实时路径上补进来，落在同一轮
    assert!(led.start("t2/1", AGENT_TOOL, Some("t2"), 0, None, 0));
    assert_eq!(led.len(), 2);
    assert_eq!(led.turn_tones()[0].len(), 2);
}

/// 快照重建同源提取块 args 的 label/profile（与实时 start 同口径）：重开
/// 后历史行标题不得退化为 call 号（2026-11-30 报障：面板行全变 call_a05ff…）。
#[test]
fn seed_picks_up_labels_from_call_args() {
    let mut with_label = call("t1", AGENT_TOOL);
    if let Block::ToolCall { args, .. } = &mut with_label {
        *args = r#"{"label":"长跑数行数","profile":"explorer","prompt":"数数"}"#.into();
    }
    let mut partial = call("t2", AGENT_TOOL);
    if let Block::ToolCall { args, .. } = &mut partial {
        *args = r#"{"prompt":"只有 prompt，无 label"}"#.into();
    }
    let bad = call("t3", AGENT_TOOL); // args="{}" → label/profile 都 None
    let msgs = vec![
        msg(Role::User, Vec::new()),
        msg(Role::Assistant, vec![with_label, partial, bad]),
    ];
    let mut led = SubagentLedger::default();
    led.reset_and_seed(&msgs, 0);
    let label_of = |id: &str| {
        led.records()
            .find(|(k, _)| *k == id)
            .map(|(_, r)| (r.label.clone(), r.profile.clone()))
            .unwrap()
    };
    assert_eq!(
        label_of("t1"),
        (Some("长跑数行数".into()), Some("explorer".into()))
    );
    assert_eq!(label_of("t2"), (None, None), "无 label/profile → None");
    assert_eq!(label_of("t3"), (None, None), "非法/空 args → None");
    // 点阵不受 label 提取影响
    assert_eq!(led.turn_tones()[0].len(), 3);
}

/// 快照重建同源提取块 details 的 child_id（扩展 toolResult details，transcript
/// 持久化）：重开后面板行必须有 action（点标题 → 打开子会话观察窗）。
/// 2026-12-04 报障「app 重开子代理菜单点标题无反应」根因即种子投影丢
/// child_id → 行 action 退化 None（卡片/导航点都正常，唯独面板行不可点）。
#[test]
fn seed_picks_up_child_id_from_result_details() {
    let with_cid = {
        let mut b = call("t1", AGENT_TOOL);
        if let Block::ToolCall { details, .. } = &mut b {
            // 真实 transcript 形状：后台派发的 toolResult details 停在 started，
            // 但 child_id / session_file 当帧就在（pf-subagents tool.ts B4）
            *details = Some(serde_json::json!({
                "child_id": "sub-1",
                "delivery": "parent",
                "status": "started",
                "label": "扫PF异步任务现状",
                "session_file": "C:/x/sub-1.jsonl"
            }));
        }
        b
    };
    // 准入被拒（capacity/参数）：details 没有 child_id → 行保持不可点
    let rejected = {
        let mut b = call("t2", AGENT_TOOL);
        if let Block::ToolCall {
            details, is_error, ..
        } = &mut b
        {
            *details = Some(serde_json::json!({"error_code": "capacity"}));
            *is_error = true;
        }
        b
    };
    let msgs = vec![
        msg(Role::User, Vec::new()),
        msg(Role::Assistant, vec![with_cid, rejected]),
    ];
    let mut led = SubagentLedger::default();
    led.reset_and_seed(&msgs, 0);
    let cid_of = |led: &SubagentLedger, id: &str| {
        led.records()
            .find(|(k, _)| *k == id)
            .map(|(_, r)| r.child_id.clone())
            .unwrap()
    };
    assert_eq!(cid_of(&led, "t1"), Some("sub-1".into()));
    assert_eq!(cid_of(&led, "t2"), None, "被拒的调用没有 child_id");

    // 与实时终态撞车（finish 带同一 child_id）：不覆盖丢值
    assert!(led.finish(
        "t1",
        AGENT_TOOL,
        false,
        Some(&serde_json::json!({"child_id": "sub-1", "stop_reason": "completed"})),
        0,
        0
    ));
    assert_eq!(cid_of(&led, "t1"), Some("sub-1".into()));
}

/// `tool_execution_update` 的 running 回填只补 child_id，不改终态。
#[test]
fn running_update_only_fills_child_id() {
    let mut led = SubagentLedger::default();
    led.start("t1", AGENT_TOOL, None, 0, None, 0);
    assert!(led.touch(
        "t1",
        &serde_json::json!({ "child_id": "c1", "status": "running" })
    ));
    assert!(!led.touch(
        "t1",
        &serde_json::json!({ "child_id": "c1", "status": "running" })
    ));
    assert_eq!(led.turn_tones()[0], vec![DotTone::Muted], "running 不上色");
    // 有了 child_id 才收得到后台结算
    assert!(led.settle("c1", Some("max_turns"), 0));
    assert_eq!(led.turn_tones()[0], vec![DotTone::Warn]);
}

/// 095-1-T4：fork 后旧代记录不渲染（历史由新分支 transcript 重新 seed）。
#[test]
fn fork_drops_old_branch_records() {
    let mut led = SubagentLedger::default();
    led.start("old", AGENT_TOOL, None, 0, None, 0);
    led.start("new", AGENT_TOOL, None, 0, None, 1);
    led.retain_branch(1);
    let tones = led.turn_tones();
    assert_eq!(tones.len(), 1);
    assert_eq!(tones[0].len(), 1, "只剩当前分支那一条");
    assert_eq!(led.len(), 1);
}

/// 095-1-T4：旧代 child 的终态不再改写本分支记录（只记 miss 台账）。
#[test]
fn settle_requires_same_branch() {
    let mut led = SubagentLedger::default();
    led.start("t1", AGENT_TOOL, None, 0, None, 0);
    led.finish(
        "t1",
        AGENT_TOOL,
        false,
        Some(&serde_json::json!({ "child_id": "c1", "status": "started" })),
        0,
        0,
    );
    assert!(!led.settle("c1", Some("completed"), 1), "父分支终态不注入");
    assert_eq!(led.turn_tones()[0], vec![DotTone::Muted]);
    assert!(led.settle("c1", Some("completed"), 0));
    assert_eq!(led.turn_tones()[0], vec![DotTone::Notice]);
}

/// 095-1-T4：点色走统一六态映射（registry::subagent_status），视图只定色。
#[test]
fn tones_come_from_the_shared_six_state_mapping() {
    use crate::tasks::registry::subagent_status;
    use pf_context::domain::tasks::TaskStatus;
    for (child, status, tone) in [
        (ChildStatus::Running, TaskStatus::Running, DotTone::Muted),
        (
            ChildStatus::Completed,
            TaskStatus::Completed,
            DotTone::Notice,
        ),
        (ChildStatus::Aborted, TaskStatus::Stopped, DotTone::Warn),
        (ChildStatus::MaxTurns, TaskStatus::Stopped, DotTone::Warn),
        (ChildStatus::Error, TaskStatus::Failed, DotTone::Danger),
        (ChildStatus::Rejected, TaskStatus::Cancelled, DotTone::Muted),
    ] {
        assert_eq!(subagent_status(child), status);
        assert_eq!(child.tone(), tone);
    }
}

/// 列表面板的刷新信号：任何会改变行内容的写都要推进修订号（120ms 泵只
/// 比数字，不遍历记录）。同值重复写入不推进，避免无意义重绘。
#[test]
fn revision_tracks_visible_mutations() {
    let mut led = SubagentLedger::default();
    let r0 = led.revision();
    led.start("t1", AGENT_TOOL, None, 0, None, 0);
    let r1 = led.revision();
    assert!(r1 > r0, "派发要推进修订号");
    led.touch("t1", &serde_json::json!({ "child_id": "c1" }));
    let r2 = led.revision();
    assert!(r2 > r1, "补 child_id 要推进修订号");
    assert!(!led.touch("t1", &serde_json::json!({ "child_id": "c1" })));
    assert_eq!(led.revision(), r2, "同值不推进");
    led.settle("c1", Some("completed"), 0);
    assert!(led.revision() > r2, "终态要推进修订号");
}

// —— 磁盘快路径 seed（装载起点，权威投影到达前先出最近行）——

/// 复刻本 bug 会话的磁盘形态：派发→ack（假时长 7s）→ completion（旧扩展
/// 无 durationMs）。disk_seed_ledger 必须给出兜底时长（settle−派发 345s），
/// 面板毫秒级先出的行就是真实时长而非 ack 延迟。
#[test]
fn disk_seed_replays_tail_to_ledger_with_fallback_duration() {
    let dir = std::env::temp_dir().join(format!("pf-diskseed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("s.jsonl");
    std::fs::write(
        &f,
        concat!(
            r##"{"type":"message","id":"e1","parentId":null,"timestamp":"2026-09-21T14:13:20.000Z","message":{"role":"user","timestamp":1790000000000,"content":[{"type":"text","text":"开始调研"}]}}"##,
            "\n",
            r##"{"type":"message","id":"e2","parentId":"e1","timestamp":"2026-09-21T14:13:21.000Z","message":{"role":"assistant","timestamp":1790000001000,"content":[{"type":"text","text":"派出调研"},{"type":"toolCall","id":"t1","name":"agent","arguments":{"label":"zed 调研","prompt":"调研"}}]}}"##,
            "\n",
            r##"{"type":"message","id":"e3","parentId":"e2","timestamp":"2026-09-21T14:13:28.000Z","message":{"role":"toolResult","timestamp":1790000008000,"toolCallId":"t1","content":[{"type":"text","text":"started subagent sub-1"}],"isError":false,"details":{"child_id":"sub-1","delivery":"parent","status":"started","label":"zed 调研"}}}"##,
            "\n",
            r##"{"type":"custom_message","id":"e4","parentId":"e3","timestamp":"2026-09-21T14:19:06.000Z","customType":"subagent-completion","content":"done","display":true,"details":{"childId":"sub-1","stopReason":"completed","session_file":"sub.jsonl"}}"##,
            "\n",
        ),
    )
    .unwrap();
    let led = disk_seed_ledger(&f, 7);
    assert_eq!(led.len(), 1, "tail 里的派发卡要回放成行");
    let (_, rec) = led.records().next().unwrap();
    assert_eq!(rec.label.as_deref(), Some("zed 调研"));
    assert_eq!(rec.child_id.as_deref(), Some("sub-1"));
    assert_eq!(rec.branch_gen, 7);
    // 旧扩展无 durationMs：兜底 settle−派发 = 345s，而不是 ack 假时长 7s
    assert_eq!(rec.replay_duration_s, Some(345));
    std::fs::remove_file(&f).ok();
}

/// 空/坏文件 → 空账本（不开面板的现口径），不 panic。
#[test]
fn disk_seed_on_missing_file_is_empty() {
    let led = disk_seed_ledger(
        &std::env::temp_dir().join(format!("pf-diskseed-absent-{}.jsonl", std::process::id())),
        0,
    );
    assert_eq!(led.len(), 0);
}
