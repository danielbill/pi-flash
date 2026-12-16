use super::*;
use serde_json::json;

// 044-0 B4：settled 自定义条目/ completion 消息 → 卡片终态。真机症状（用户
// 2026-11-08）：子代理已完成、toast 已弹，卡片因只认 completion 消息（父会话
// 流式中被 steer 排队）而一直转圈，要等父 agent 下一轮才刷。

fn running_card(child_id: &str) -> Msg {
    Msg {
        stall_notice: None,
        role: Role::Assistant,
        blocks: vec![Block::ToolCall {
            content_index: 0,
            id: "t1".into(),
            name: "agent".into(),
            args: "{}".into(),
            result: String::new(),
            is_error: false,
            images: Vec::new(),
            duration_s: None,
            details: Some(json!({
                "child_id": child_id,
                "status": "started",
                "label": "台积电能力调研",
            })),
            args_partial: false,
            result_arrived: false,
        }],
        usage: None,
        entry_id: None,
        ts: None,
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

fn user_msg() -> Msg {
    Msg {
        stall_notice: None,
        role: Role::User,
        blocks: vec![Block::Text {
            content_index: 0,
            text: "使用subagent".into(),
        }],
        usage: None,
        entry_id: None,
        ts: None,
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

fn card_details(m: &Msg) -> &serde_json::Value {
    m.blocks
        .iter()
        .find_map(|b| match b {
            Block::ToolCall { details, .. } => details.as_ref(),
            _ => None,
        })
        .expect("card details")
}

// 终态合并键：camelCase 的宿主 payload → 卡片 details 的 snake_case 键
#[test]
fn settled_fields_map_to_card_keys() {
    let (cid, fields) = settled_patch_fields(&json!({
        "childId": "sub-1",
        "stopReason": "completed",
        "session_file": "C:\\x\\sub-1.jsonl",
        "durationMs": 42,
    }))
    .expect("fields");
    assert_eq!(cid, "sub-1");
    assert_eq!(fields["status"], json!("completed"));
    assert_eq!(fields["stop_reason"], json!("completed"));
    assert_eq!(fields["session_file"], json!("C:\\x\\sub-1.jsonl"));
    // durationMs 进合并键集（apply 时分流写块 duration_s，不进 details）
    assert_eq!(fields["duration_ms"], json!(42));

    let (_, err) = settled_patch_fields(&json!({
        "childId": "sub-2",
        "stopReason": "error",
        "errorCode": "CHILD_CRASHED",
    }))
    .expect("fields");
    assert_eq!(err["error_code"], json!("CHILD_CRASHED"));

    // 缺 childId / stopReason 直接放弃（不写半截终态）
    assert!(settled_patch_fields(&json!({"stopReason": "completed"})).is_none());
    assert!(settled_patch_fields(&json!({"childId": "sub-1"})).is_none());
}

// 即时补丁：跳过无关消息与无关 child，命中就置 result_arrived 并可点开会话
#[test]
fn settled_patch_flips_the_matching_card() {
    let mut msgs = vec![user_msg(), running_card("sub-1"), running_card("sub-2")];
    let (cid, fields) = settled_patch_fields(&json!({
        "childId": "sub-2",
        "stopReason": "completed",
        "session_file": "C:\\sessions\\sub-2.jsonl",
        "durationMs": 5230,
    }))
    .expect("fields");
    assert!(apply_child_settled(&mut msgs, &cid, &fields));

    let other = card_details(&msgs[1]);
    assert_eq!(other["status"], json!("started"));
    assert!(!matches!(
        &msgs[1].blocks[0],
        Block::ToolCall {
            result_arrived: true,
            ..
        }
    ));

    let hit = card_details(&msgs[2]);
    assert_eq!(hit["status"], json!("completed"));
    assert_eq!(hit["stop_reason"], json!("completed"));
    assert_eq!(hit["session_file"], json!("C:\\sessions\\sub-2.jsonl"));
    // durationMs 分流写块 duration_s（5230ms→5s 截断），不污染 details
    assert!(hit.get("duration_ms").is_none());
    assert!(matches!(
        &msgs[2].blocks[0],
        Block::ToolCall {
            duration_s: Some(5),
            ..
        }
    ));
    // 原有字段不丢
    assert_eq!(hit["child_id"], json!("sub-2"));
    assert_eq!(hit["label"], json!("台积电能力调研"));
    assert!(matches!(
        &msgs[2].blocks[0],
        Block::ToolCall {
            result_arrived: true,
            ..
        }
    ));
}

// 幂等：重复应用（entry 与 completion 两条通道都会来）不报变更
#[test]
fn settled_patch_is_idempotent() {
    let mut msgs = vec![running_card("sub-1")];
    let (cid, fields) = settled_patch_fields(&json!({
        "childId": "sub-1",
        "stopReason": "completed",
        "durationMs": 30_000,
    }))
    .expect("fields");
    assert!(apply_child_settled(&mut msgs, &cid, &fields));
    assert!(!apply_child_settled(&mut msgs, &cid, &fields));
}

// 2026-12-07 报障回归：后台派发（delivery: parent）的 toolResult 只是 ack，
// 块 duration_s 被 merge_tool_result 算成 ack 延迟（几秒）；重启后面板
// 快照重建拿它兑底，完成行全显「完成 7s」。终态折叠必须把块时长修正为
// 扩展实测 durationMs（真实运行时长）。
#[test]
fn settled_patch_fixes_ack_duration_for_replay() {
    let mut m = running_card("sub-1");
    if let Block::ToolCall { duration_s, .. } = &mut m.blocks[0] {
        *duration_s = Some(7); // merge_tool_result 按 ack 条目时间戳算出的假时长
    }
    let mut msgs = vec![m];
    let (cid, fields) = settled_patch_fields(&json!({
        "childId": "sub-1",
        "stopReason": "completed",
        "durationMs": 345_600,
    }))
    .expect("fields");
    assert!(apply_child_settled(&mut msgs, &cid, &fields));
    assert!(matches!(
        &msgs[0].blocks[0],
        Block::ToolCall {
            duration_s: Some(345),
            ..
        }
    ));

    // 不带 durationMs 的终态（旧扩展/孤儿消息）不碰块时长
    let mut m = running_card("sub-2");
    if let Block::ToolCall { duration_s, .. } = &mut m.blocks[0] {
        *duration_s = Some(7);
    }
    let mut msgs = vec![m];
    let (cid, fields) = settled_patch_fields(&json!({"childId": "sub-2", "stopReason": "aborted"}))
        .expect("fields");
    assert!(apply_child_settled(&mut msgs, &cid, &fields));
    assert!(matches!(
        &msgs[0].blocks[0],
        Block::ToolCall {
            duration_s: Some(7),
            ..
        }
    ));
}

// 非 agent 卡片（同 details 形态的其它工具）不动
#[test]
fn settled_patch_ignores_non_agent_cards() {
    let mut m = running_card("sub-1");
    if let Block::ToolCall { name, .. } = &mut m.blocks[0] {
        *name = "bash".into();
    }
    let mut msgs = vec![m];
    let (cid, fields) =
        settled_patch_fields(&json!({"childId": "sub-1", "stopReason": "completed"}))
            .expect("fields");
    assert!(!apply_child_settled(&mut msgs, &cid, &fields));
    assert_eq!(card_details(&msgs[0])["status"], json!("started"));
}

// —— 装载路径（apply_completion_messages）：老数据兑底 + 同 childId 多轮认领 ——

fn completion_msg(child_id: &str, ts: i64, duration_ms: Option<i64>) -> Msg {
    let mut details = json!({
        "childId": child_id,
        "stopReason": "completed",
    });
    if let Some(ms) = duration_ms {
        details["durationMs"] = json!(ms);
    }
    Msg {
        stall_notice: None,
        role: Role::Custom,
        blocks: Vec::new(),
        usage: None,
        entry_id: None,
        ts: Some(ts),
        end_ts: None,
        stop_reason: None,
        error_message: None,
        custom_type: Some(COMPLETION_CUSTOM.into()),
        custom_display: true,
        details: Some(details),
        model: None,
        bash: None,
    }
}

// 2026-12-07 二次报障回归：旧扩展 completion details 落盘无 durationMs
//（首次修复只认得新数据），重启后面板仍显 ack 假时长。装载路径以
// completion 消息自身 Msg.ts（快照投影 epoch ms）− 派发消息 ts 兑底。
#[test]
fn completion_replay_falls_back_to_settle_minus_dispatch() {
    let mut m = running_card("sub-1");
    if let Block::ToolCall { duration_s, .. } = &mut m.blocks[0] {
        *duration_s = Some(7); // ack 延迟假时长
    }
    m.ts = Some(1_000_000);
    let mut msgs = vec![
        user_msg(),
        m,
        completion_msg("sub-1", 1_345_600, None), // 旧扩展：无 durationMs
    ];
    assert!(apply_completion_messages(&mut msgs));
    assert_eq!(card_details(&msgs[1])["status"], json!("completed"));
    assert!(matches!(
        &msgs[1].blocks[0],
        Block::ToolCall {
            duration_s: Some(345),
            ..
        }
    ));
    // 幂等：重复应用零变更
    assert!(!apply_completion_messages(&mut msgs));
}

// childId 每轮从 sub-1 重新编号：多轮同 cid 的 completion 按「块消息 ts ≤
// settle ts 中最近派发」认领，不再按 cid 全量覆盖互相污染（此前第二条
// sub-1 会把第一张卡改写成 settle2 − 派发1 的荒谬时长）。
#[test]
fn completion_replay_routes_sibling_rounds_by_time() {
    let mut a = running_card("sub-1"); // 第一轮（gpui 排查）
    a.ts = Some(1_000_000);
    if let Block::ToolCall { duration_s, .. } = &mut a.blocks[0] {
        *duration_s = Some(6);
    }
    let mut b = running_card("sub-1"); // 第二轮（zed 变更树）
    b.ts = Some(2_000_000);
    if let Block::ToolCall { duration_s, .. } = &mut b.blocks[0] {
        *duration_s = Some(9);
    }
    let mut msgs = vec![
        a,
        completion_msg("sub-1", 1_284_000, None), // 第一轮 284s 后 settle
        b,
        completion_msg("sub-1", 2_037_000, None), // 第二轮 37s 后 settle
    ];
    assert!(apply_completion_messages(&mut msgs));
    assert!(matches!(
        &msgs[0].blocks[0],
        Block::ToolCall {
            duration_s: Some(284),
            ..
        }
    ));
    assert!(matches!(
        &msgs[2].blocks[0],
        Block::ToolCall {
            duration_s: Some(37),
            ..
        }
    ));
}
