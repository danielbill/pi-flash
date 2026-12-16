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
        stall_notice: None,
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

/// 2026-12-10 真机：childId 跨进程重编号，重开的会话里历史种子的 sub-2
/// （已终态）与本轮实时的 sub-2（运行中）并存——续跑的子代理完成后终态
/// 必须落到**未收口的那条**，不能被同 child 的历史行吞掉（旧行为按
/// HashMap 任意序取第一条、同值即 return，面板行永远转圈）。
#[test]
fn settle_targets_the_unsettled_record_when_child_ids_repeat() {
    let mut seed = unified("old", r#"{"action":"spawn","prompt":"x","label":"上一轮"}"#);
    if let Block::ToolCall {
        details,
        result_arrived,
        ..
    } = &mut seed
    {
        *details = Some(
            serde_json::json!({ "action": "spawn", "child_id": "sub-2", "status": "completed", "stop_reason": "completed" }),
        );
        *result_arrived = true;
    }
    let msgs = vec![
        msg(Role::User, Vec::new()),
        msg(Role::Assistant, vec![seed]),
    ];
    let mut led = SubagentLedger::default();
    led.reset_and_seed(&msgs, 0);
    // 本轮：新进程里又一个 sub-2（此处是 resume），后台派发 ack 后运行中
    let resume =
        serde_json::json!({ "action": "resume", "sessionFile": "/s/c.jsonl", "message": "继续" });
    assert!(led.start("new", SUBAGENT_TOOL, None, 1, Some(&resume), 0));
    let ack = serde_json::json!({ "action": "resume", "child_id": "sub-2", "status": "started" });
    assert!(led.finish("new", SUBAGENT_TOOL, false, Some(&ack), 1, 0));
    assert!(matches!(
        led.records().find(|(k, _)| *k == "new").unwrap().1.status,
        ChildStatus::Running
    ));

    // 续跑的子代理完成：终态必须落到本轮那条
    assert!(
        led.settle("sub-2", Some("completed"), 0),
        "不能被同 child 的历史行吞掉"
    );
    let status_of = |id: &str| led.records().find(|(k, _)| *k == id).unwrap().1.status;
    assert!(matches!(status_of("new"), ChildStatus::Completed));
    assert!(
        matches!(status_of("old"), ChildStatus::Completed),
        "历史行不动"
    );
    assert_eq!(led.running_count(), 0);
    // 幂等：同值再来不报变更
    assert!(!led.settle("sub-2", Some("completed"), 0));
}

/// 2026-12-10 真机：菜单末项点标题开的是别的子会话。childId 跨进程重号
/// （历史种子与本轮的 sub-2 并存），行必须自带**自己的**子会话文件——实时
/// 路径取自派发 details（ack / 流式首帧），快照重建取自块 details。
#[test]
fn records_carry_their_own_session_file() {
    let mut seed = unified(
        "old",
        r#"{"action":"resume","sessionFile":"/s/old.jsonl","message":"继续"}"#,
    );
    if let Block::ToolCall {
        details,
        result_arrived,
        ..
    } = &mut seed
    {
        *details = Some(serde_json::json!({
            "action": "resume", "child_id": "sub-2", "status": "completed",
            "stop_reason": "completed", "session_file": "/s/old.jsonl",
        }));
        *result_arrived = true;
    }
    let msgs = vec![
        msg(Role::User, Vec::new()),
        msg(Role::Assistant, vec![seed]),
    ];
    let mut led = SubagentLedger::default();
    led.reset_and_seed(&msgs, 0);
    // 不捕获 led：后面还要可变借用（start/touch/finish）
    let file_of = |led: &SubagentLedger, id: &str| {
        led.records()
            .find(|(k, _)| *k == id)
            .unwrap()
            .1
            .session_file
            .clone()
    };
    assert_eq!(
        file_of(&led, "old").as_deref(),
        Some("/s/old.jsonl"),
        "快照重建行带块 details 的 session_file"
    );

    // 本轮：流式首帧就带 session_file（ack 未到也能开）
    let resume =
        serde_json::json!({ "action": "resume", "sessionFile": "/s/new.jsonl", "message": "继续" });
    assert!(led.start("new", SUBAGENT_TOOL, None, 1, Some(&resume), 0));
    assert!(led.touch(
        "new",
        &serde_json::json!({ "action": "resume", "child_id": "sub-2", "status": "running", "session_file": "/s/new.jsonl" })
    ));
    assert_eq!(file_of(&led, "new").as_deref(), Some("/s/new.jsonl"));
    // ack：同值不推进修订号
    let ack = serde_json::json!({ "action": "resume", "child_id": "sub-2", "status": "started", "session_file": "/s/new.jsonl" });
    let rev = led.revision();
    assert!(!led.touch("new", &ack), "同值不推进");
    assert_eq!(led.revision(), rev);
    assert!(led.finish("new", SUBAGENT_TOOL, false, Some(&ack), 1, 0));
    // 同号两条 sub-2，各自的文件不串
    assert_eq!(file_of(&led, "old").as_deref(), Some("/s/old.jsonl"));
    assert_eq!(file_of(&led, "new").as_deref(), Some("/s/new.jsonl"));
}

/// 044-5 §3：续跑的子会话文件在调用参数里就有——`start()` 当帧落账，
/// 面板首帧就能把这一行并回它所属的代理，不必等 ack。
#[test]
fn resume_records_its_session_file_at_start() {
    let mut led = SubagentLedger::default();
    let args = serde_json::json!({ "action": "resume", "sessionFile": "/s/a.jsonl" });
    assert!(led.start("r1", SUBAGENT_TOOL, None, 0, Some(&args), 0));
    let (_, rec) = led.records().next().unwrap();
    assert_eq!(rec.session_file.as_deref(), Some("/s/a.jsonl"));
    // message 可选：没写就先没标题，等 ack 回填继承来的名字
    assert_eq!(rec.label, None);
    // spawn 的文件要等 ack（参数里没有）
    let spawn = serde_json::json!({ "action": "spawn", "prompt": "x" });
    assert!(led.start("s1", SUBAGENT_TOOL, None, 0, Some(&spawn), 0));
    let (_, rec) = led.records().find(|(k, _)| *k == "s1").unwrap();
    assert_eq!(rec.session_file, None);
}

/// ack / 流式帧的 details 带 label / profile（谱系继承，args 里没有）：回填，
/// 盖掉 message 前缀凑的兜底标题。
#[test]
fn inherited_identity_arrives_with_the_ack() {
    let args =
        serde_json::json!({ "action": "resume", "sessionFile": "/s/a.jsonl", "message": "接着做" });
    let label_of = |led: &SubagentLedger| led.records().next().unwrap().1.label.clone();
    let profile_of = |led: &SubagentLedger| led.records().next().unwrap().1.profile.clone();

    let mut led = SubagentLedger::default();
    led.start("r1", SUBAGENT_TOOL, None, 0, Some(&args), 0);
    assert_eq!(
        label_of(&led).as_deref(),
        Some("接着做"),
        "ack 前是兜底标题"
    );
    let frame = serde_json::json!({
        "action": "resume", "child_id": "sub-2", "status": "running",
        "label": "AI新闻调研", "profile": "本地探索者",
        "session_file": "/s/a.jsonl", "generation": 2, "resumed_from": "sub-1",
    });
    assert!(led.touch("r1", &frame));
    assert_eq!(label_of(&led).as_deref(), Some("AI新闻调研"));
    assert_eq!(profile_of(&led).as_deref(), Some("本地探索者"));
    assert!(!led.touch("r1", &frame), "同值不推进修订号");

    // 默认投递只回 ack（没有 running 帧）：finish 回填
    let mut led = SubagentLedger::default();
    led.start("r2", SUBAGENT_TOOL, None, 0, Some(&args), 0);
    let ack = serde_json::json!({
        "action": "resume", "child_id": "sub-2", "delivery": "parent", "status": "started",
        "label": "AI新闻调研", "profile": "本地探索者", "session_file": "/s/a.jsonl",
    });
    assert!(led.finish("r2", SUBAGENT_TOOL, false, Some(&ack), 0, 0));
    let (_, rec) = led.records().next().unwrap();
    assert_eq!(rec.label.as_deref(), Some("AI新闻调研"));
    assert_eq!(rec.profile.as_deref(), Some("本地探索者"));
    assert_eq!(rec.status, ChildStatus::Running, "ack 不是终态");
}

/// 模型自己给的 label 不被 details 盖；谱系没查到（ack 没带名字）时兜底
/// 标题保留。
#[test]
fn explicit_labels_survive_and_a_fallback_stays_without_an_inherited_one() {
    let mut led = SubagentLedger::default();
    let spawn = serde_json::json!({ "action": "spawn", "prompt": "x", "label": "自己起的名" });
    led.start("s1", SUBAGENT_TOOL, None, 0, Some(&spawn), 0);
    let resume =
        serde_json::json!({ "action": "resume", "sessionFile": "/s/a.jsonl", "message": "接着做" });
    led.start("r1", SUBAGENT_TOOL, None, 0, Some(&resume), 0);
    let by = |led: &SubagentLedger, id: &str| {
        let r = led.records().find(|(k, _)| *k == id).unwrap().1;
        (r.label.clone(), r.profile.clone())
    };
    let spawn_ack = serde_json::json!({
        "action": "spawn", "child_id": "sub-1", "status": "started",
        "label": "自己起的名", "session_file": "/s/1.jsonl",
    });
    assert!(led.finish("s1", SUBAGENT_TOOL, false, Some(&spawn_ack), 0, 0));
    assert_eq!(by(&led, "s1"), (Some("自己起的名".into()), None));
    // 别处送来不同的名字：显式的不被盖，profile 空着才补
    let other = serde_json::json!({
        "action": "spawn", "child_id": "sub-1", "status": "running",
        "label": "别的名", "profile": "探索者",
    });
    assert!(led.touch("s1", &other));
    assert_eq!(
        by(&led, "s1"),
        (Some("自己起的名".into()), Some("探索者".into()))
    );
    // 谱系没查到的续跑：ack 没带名字，兜底标题保留
    let plain = serde_json::json!({
        "action": "resume", "child_id": "sub-2", "status": "started", "session_file": "/s/a.jsonl",
    });
    assert!(led.finish("r1", SUBAGENT_TOOL, false, Some(&plain), 0, 0));
    assert_eq!(by(&led, "r1"), (Some("接着做".into()), None));
}

/// 同一 child 名下多条都未收口（重复派发）：一次终态全部落齐。
#[test]
fn settle_closes_every_running_record_of_the_child() {
    let mut led = SubagentLedger::default();
    let ack = serde_json::json!({ "child_id": "sub-1", "status": "started" });
    for id in ["a", "b"] {
        assert!(led.start(id, AGENT_TOOL, None, 0, None, 0));
        assert!(led.finish(id, AGENT_TOOL, false, Some(&ack), 0, 0));
    }
    assert_eq!(led.running_count(), 2);
    assert!(led.settle("sub-1", Some("aborted"), 0));
    assert_eq!(led.running_count(), 0);
    assert_eq!(led.turn_tones()[0], vec![DotTone::Warn, DotTone::Warn]);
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

// ---- 四工具合一（2026-12-09）：同一个 `subagent` 工具承载派发与控制 ----

fn unified(id: &str, args: &str) -> Block {
    let mut b = call(id, SUBAGENT_TOOL);
    if let Block::ToolCall { args: a, .. } = &mut b {
        *a = args.into();
    }
    b
}

/// 控制动作（list / send_message / interrupt）没有子会话、没有终态：start
/// 不落行、finish 不认领、details 缺 action 之外的一切字段都不影响判类。
/// 上一轮整合的真机 bug 就是 send_message 的 details 带 child_id 被当成
/// 派发结果，面板多出一行永远转圈的幽灵卡。
#[test]
fn control_actions_never_enter_the_ledger() {
    let mut led = SubagentLedger::default();
    for (id, args) in [
        ("c1", serde_json::json!({ "action": "list" })),
        (
            "c2",
            serde_json::json!({ "action": "send_message", "childId": "sub-1", "message": "go on" }),
        ),
        (
            "c3",
            serde_json::json!({ "action": "interrupt", "childId": "sub-1" }),
        ),
    ] {
        assert!(
            !led.start(id, SUBAGENT_TOOL, None, 0, Some(&args), 0),
            "{id} 不上账"
        );
    }
    assert_eq!(led.len(), 0);
    // 控制结果：details 带 action（扩展契约），带 child_id 也不是派发
    let sent =
        serde_json::json!({ "action": "send_message", "child_id": "sub-1", "delivered": true });
    assert!(!led.finish("c2", SUBAGENT_TOOL, false, Some(&sent), 0, 0));
    let outcome =
        serde_json::json!({ "action": "interrupt", "child_id": "sub-1", "outcome": "interrupted" });
    assert!(!led.finish("c3", SUBAGENT_TOOL, false, Some(&outcome), 0, 0));
    assert!(
        !led.finish("c1", SUBAGENT_TOOL, false, None, 0, 0),
        "list 结果无 details 也不是派发"
    );
    assert_eq!(led.len(), 0);
    assert!(led.turn_tones().iter().all(|t| t.is_empty()));
    // 子代理终态照旧只能落到派发行上
    led.settle("sub-1", Some("completed"), 0);
    assert_eq!(led.len(), 0);
}

/// 统一工具的派发动作与旧名 `agent` 同一条账：spawn 取 label/profile，
/// resume 没有 label（续聊沿用原子代理的名）退回 message 前 25 字——否则
/// 面板行标题退化成 call 号。
#[test]
fn unified_dispatch_is_ledgered_like_the_legacy_name() {
    let mut led = SubagentLedger::default();
    let spawn = serde_json::json!({ "action": "spawn", "prompt": "数数", "label": "长跑数行数", "profile": "explorer" });
    assert!(led.start("s1", SUBAGENT_TOOL, None, 0, Some(&spawn), 0));
    let resume = serde_json::json!({ "action": "resume", "sessionFile": "/s/old.jsonl", "message": "继续查日志里剩余的报错" });
    assert!(led.start("r1", SUBAGENT_TOOL, Some("cm"), 0, Some(&resume), 0));
    assert_eq!(led.len(), 2);
    let label_of = |id: &str| {
        led.records()
            .find(|(k, _)| *k == id)
            .map(|(_, r)| (r.label.clone(), r.profile.clone()))
            .unwrap()
    };
    assert_eq!(
        label_of("s1"),
        (Some("长跑数行数".into()), Some("explorer".into()))
    );
    assert_eq!(
        label_of("r1"),
        (Some("继续查日志里剩余的报错".into()), None)
    );
    // 派发结果的 details 同样带 action：finish 按它认领
    let details = serde_json::json!({ "action": "spawn", "child_id": "c1", "stop_reason": "completed", "session_file": "/s/c1.jsonl" });
    assert!(led.finish("s1", SUBAGENT_TOOL, false, Some(&details), 0, 0));
    // 派发失败（抛错路径，如 NOT_RESUMABLE）没有 details：仍按派发收尾，
    // 才能落「派发失败」卡；没有 child 所以不占点（点 = 子代理数）
    assert!(
        led.finish("r1", SUBAGENT_TOOL, true, None, 0, 0),
        "无 details 的失败仍是派发"
    );
    led.settle("c1", Some("completed"), 0);
    assert_eq!(led.turn_tones()[0].len(), 1, "被拒的 resume 不占点");
    let (_, r1) = led.records().find(|(k, _)| *k == "r1").unwrap();
    assert!(matches!(r1.status, ChildStatus::Rejected));
    assert!(matches!(
        led.records().find(|(k, _)| *k == "s1").unwrap().1.status,
        ChildStatus::Completed
    ));
}

/// 流式半截 args 的判类：action 是模型最先写出的键，控制词在前就是控制
/// 调用；完整 JSON 一律精确判类（message 里出现 "spawn" 字样不算数）。
#[test]
fn classify_block_reads_partial_args() {
    use SubagentCall::{Control, Dispatch};
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"action":"sen"#),
        Some(Control)
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"action":"send_message""#),
        Some(Control)
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"action":"int"#),
        Some(Control)
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"action":"li"#),
        Some(Control)
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"action":"sp"#),
        Some(Dispatch)
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"action":"s"#),
        Some(Dispatch),
        "s 有歧义按派发"
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"action":""#),
        Some(Dispatch),
        "值还没出来按派发"
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"prompt":"请 spawn 一个"#),
        Some(Dispatch),
        "没写到 action 按派发"
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"action":"resume""#),
        Some(Dispatch)
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"action":"list"}"#),
        Some(Control)
    );
    assert_eq!(
        classify_block(
            SUBAGENT_TOOL,
            r#"{"action":"send_message","childId":"sub-1","message":"please spawn more"}"#
        ),
        Some(Control)
    );
    assert_eq!(
        classify_block(SUBAGENT_TOOL, r#"{"prompt":"x"}"#),
        Some(Control),
        "无 action 不是派发"
    );
    // 旧名只做派发；非子代理工具不判类
    assert_eq!(classify_block(AGENT_TOOL, "{}"), Some(Dispatch));
    assert_eq!(classify_block(AGENT_TOOL, ""), Some(Dispatch));
    assert_eq!(classify_block("bash", r#"{"action":"spawn"}"#), None);
    // 结果 details 的判类口径与参数一致
    assert_eq!(
        classify_details(
            SUBAGENT_TOOL,
            Some(&serde_json::json!({ "action": "interrupt" }))
        ),
        Some(Control)
    );
    assert_eq!(
        classify_details(
            SUBAGENT_TOOL,
            Some(&serde_json::json!({ "error_code": "X" }))
        ),
        Some(Dispatch)
    );
    assert_eq!(classify_details(SUBAGENT_TOOL, None), Some(Dispatch));
    assert_eq!(classify_details(AGENT_TOOL, None), Some(Dispatch));
    assert_eq!(classify_details("bash", None), None);
}

/// 快照重建只从派发块回放：控制块（list / send_message / interrupt）不是
/// 派发，不进种子——否则重开后面板多出幽灵行。
#[test]
fn reset_and_seed_skips_control_blocks() {
    let mut sent = unified(
        "c1",
        r#"{"action":"send_message","childId":"sub-1","message":"go on"}"#,
    );
    if let Block::ToolCall { details, .. } = &mut sent {
        *details = Some(
            serde_json::json!({ "action": "send_message", "child_id": "sub-1", "delivered": true }),
        );
    }
    let msgs = vec![
        msg(Role::User, Vec::new()),
        msg(
            Role::Assistant,
            vec![
                unified(
                    "s1",
                    r#"{"action":"spawn","prompt":"数数","label":"长跑数行数"}"#,
                ),
                unified("c0", r#"{"action":"list"}"#),
                sent,
                unified("c2", r#"{"action":"interrupt","childId":"sub-1"}"#),
                call("a1", AGENT_TOOL),
            ],
        ),
    ];
    let mut led = SubagentLedger::default();
    led.reset_and_seed(&msgs, 0);
    assert_eq!(led.len(), 2, "spawn 块 + 旧名块，控制块全部滤掉");
    let ids: Vec<_> = led.records().map(|(k, _)| k.to_string()).collect();
    assert_eq!(ids, vec!["s1".to_string(), "a1".to_string()]);
    assert_eq!(led.turn_tones()[0].len(), 2);
}
