//! 读 API 与叶链回归测试（自 sessions.rs 内嵌 tests / leaf_chain_tests 外移；
//! 只搬不改）。

use super::*;
use crate::sessions::group_name_for_cwd;
use crate::sessions::testing::{BODY, temp_root, write_session};
use std::io::Write;

#[test]
fn stale_session_files_picks_old_jsonl_only() {
    // 052：只按 mtime 挑超期候选——老 jsonl 入选，新会话 / 非 jsonl /
    // 直接落在 root 的散文件都不入选
    let root = temp_root("stale");
    let old = write_session(&root, "D:\\proj-a", "old1", BODY);
    let fresh = write_session(&root, "D:\\proj-a", "new1", BODY);
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(10 * 86_400);
    std::fs::OpenOptions::new()
        .append(true)
        .open(&old)
        .unwrap()
        .set_modified(past)
        .unwrap();
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    let hits = stale_session_files(&root, cutoff);
    assert!(
        hits.iter().any(|p| p == &old),
        "mtime 早于 cutoff 的会话入选"
    );
    assert!(!hits.iter().any(|p| p == &fresh), "新会话不入选");
    let group = root.join(group_name_for_cwd("D:\\proj-a"));
    std::fs::write(group.join("notes.txt"), "x").unwrap();
    std::fs::write(root.join("loose.jsonl"), "{}").unwrap();
    let hits2 = stale_session_files(&root, cutoff);
    assert_eq!(hits2.len(), hits.len(), "散文件/非 jsonl 不入选");
    assert!(
        hits2
            .iter()
            .all(|p| p.extension().is_some_and(|e| e == "jsonl")),
        "结果全是 jsonl"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 2026-11-30 收窄：Sub（子代理子会话）与 Task（046 任务会话）不入自动
/// 清理候选——Sub 跟随主会话生死（手动删除级联），否则 pin 老主会话的
/// 子会话会被先清掉（观察窗/续跑断链）；Task 归任务域。
#[test]
fn stale_session_files_skips_sub_and_task_kinds() {
    let root = temp_root("stale-kind");
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(10 * 86_400);
    let mk = |id: &str, marker: &str| {
        let p = write_session(&root, "D:\\proj-a", id, BODY);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&p)
            .unwrap()
            .write_all(marker.as_bytes())
            .unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&p)
            .unwrap()
            .set_modified(past)
            .unwrap();
        p
    };
    // marker 行（子会话在 session_start 落 subagent/child；任务会话落
    // pf/session-type），头部都在 64KB 判定窗内
    let sub = mk(
        "sub1",
        "{\"type\":\"custom\",\"customType\":\"subagent/child\",\"data\":{\"provider\":\"x\",\"depth\":1}}\n",
    );
    let task = mk(
        "task1",
        "{\"type\":\"custom\",\"customType\":\"pf/session-type\",\"data\":{\"type\":\"task\"}}\n",
    );
    let user = mk("user1", "");
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    let hits = stale_session_files(&root, cutoff);
    assert!(hits.iter().any(|p| p == &user), "User 超期入选");
    assert!(
        !hits.iter().any(|p| p == &sub),
        "Sub 不独立清理（随主生死）"
    );
    assert!(!hits.iter().any(|p| p == &task), "Task 归 046 域，不在此清");
    let _ = std::fs::remove_dir_all(&root);
}

/// 2026-11-30：脚本任务台账（095-1 `<主名>.tasks.jsonl`）后缀尾巴也是
/// jsonl、头扫无 session marker（缺省 User），不排除会被当超期用户会话
/// 清掉——主会话活跃时任务历史先丢。输出目录后缀非 jsonl 天然不入选。
#[test]
fn stale_session_files_skips_agent_task_ledger() {
    let root = temp_root("stale-ledger");
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(10 * 86_400);
    let user = write_session(&root, "D:\\proj-a", "u1", BODY);
    let ledger = user.with_file_name("u1.tasks.jsonl");
    std::fs::write(&ledger, "{\"type\":\"started\"}\n").unwrap();
    for p in [&user, &ledger] {
        std::fs::OpenOptions::new()
            .append(true)
            .open(p)
            .unwrap()
            .set_modified(past)
            .unwrap();
    }
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    let hits = stale_session_files(&root, cutoff);
    assert!(hits.iter().any(|p| p == &user), "User 会话照常入选");
    assert!(!hits.iter().any(|p| p == &ledger), "台账不是会话，跳过");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn tail_messages_window_and_cap() {
    let root = temp_root("tail");
    let mut body = String::new();
    for i in 0..5 {
        body.push_str(&format!(
            "{{\"type\":\"message\",\"message\":{{\"role\":\"user\",\"content\":\"m{i}\"}}}}\n"
        ));
    }
    let path = write_session(&root, "D:\\proj", "t1", &body);
    let msgs = read_tail_messages(&path, 1024 * 1024, 3);
    assert_eq!(msgs.len(), 3, "capped at max");
    let last = msgs.last().unwrap()["message"]["content"].as_str().unwrap();
    assert_eq!(last, "m4");
    let first = msgs.first().unwrap()["message"]["content"]
        .as_str()
        .unwrap();
    assert_eq!(first, "m2", "oldest of the window dropped first");

    // tiny window starting mid-line: first partial line discarded
    let small = read_tail_messages(&path, 200, 10);
    assert!(small.len() <= 5);
    for v in &small {
        assert!(v["message"]["content"].is_string(), "no partial JSON rows");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// 老洪泛会话（pi-flash-9eck）：尾段塞满不可渲染的 subagent/descriptor
/// custom 条目，256KB 固定窗口会读空 → 打开卡「载入中」。倍增窗口必须把
/// 垃圾行前面的正常消息读出来。
#[test]
fn tail_window_grows_past_descriptor_flood() {
    let root = temp_root("tailflood");
    let mut body = String::new();
    for i in 0..12 {
        body.push_str(&format!(
            "{{\"type\":\"message\",\"id\":\"m{i}\",\"message\":{{\"role\":\"user\",\"content\":\"m{i}\"}}}}\n"
        ));
    }
    // 尾部灌 ~300KB descriptor 垃圾行（同扩展 manager.ts 曾有的落盘形状）：
    // 远超 256KB 初窗，且全是 non-renderable
    let pad = "x".repeat(128); // 撑行宽，控制行数即可灌体积
    let junk = format!(
        r#"{{"type":"custom","customType":"subagent/descriptor","id":"d","data":{{"childId":"sub-1","provider":"spawn","phase":"active","depth":1,"cwd":"/w"}},"timestamp":9,"pad":"{pad}"}}"#
    );
    for _ in 0..2400 {
        body.push_str(&junk);
        body.push('\n');
    }
    let path = write_session(&root, "D:\\proj", "flood", &body);
    let len = std::fs::metadata(&path).unwrap().len();
    assert!(len > 256 * 1024, "垃圾段必须超过初窗（实际 {len}B）");

    // 256KB 初窗全垃圾；扩窗后必须读到正常消息
    let msgs = read_tail_messages(&path, 256 * 1024, 100);
    assert!(
        msgs.len() >= 10,
        "扩窗后必须读到 ≥10 条 renderable（实际 {}）",
        msgs.len()
    );
    // 消息在最前面：窗口 max=100 时应含首条 m0 附近
    assert_eq!(
        msgs.first().unwrap()["message"]["content"]
            .as_str()
            .unwrap(),
        "m0",
        "扩窗到 2MB 后 12 条消息全部在窗内"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn lists_real_sessions_when_present() {
    // machine-dependent smoke test: only asserts invariants, never fails
    // when no sessions exist (e.g. fresh CI machine). Prints the scan
    // timing + index diagnostics used by the startup budget record.
    let t0 = std::time::Instant::now();
    let sessions = list_sessions(50);
    let elapsed = t0.elapsed();
    let (scans, rows) = scan_diagnostics();
    eprintln!(
        "scan: {} sessions in {elapsed:?} (files scanned: {scans}, index rows: {rows})",
        sessions.len()
    );
    for s in &sessions {
        assert!(!s.id.is_empty());
        assert!(s.path.exists());
    }
}

// 原 leaf_chain_tests 模块并入此处（itlq.6 外移）。
/// Synthetic session: linear messages, then a mis-parented custom entry
/// (plan-mode-state shape) that pi's own restore anchors the leaf at —
/// stranding the final turn. read_leaf_messages must anchor at the last
/// MESSAGE instead and recover the stranded turn.
#[test]
fn leaf_anchored_at_last_message_recovers_stranded_turn() {
    let dir = std::env::temp_dir().join("pi-flash-leaf-chain-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("leaf-chain.jsonl");
    std::fs::write(
        &path,
        concat!(
            r#"{"type":"session","version":3,"id":"hdr","cwd":"/w"}"#, "\n",
            r#"{"type":"message","id":"m1","parentId":"hdr","timestamp":1,"message":{"role":"user","content":[{"type":"text","text":"hi"}]}}"#, "\n",
            r#"{"type":"message","id":"m2","parentId":"m1","timestamp":2,"message":{"role":"assistant","content":[{"type":"text","text":"first"}]}}"#, "\n",
            r#"{"type":"message","id":"m3","parentId":"m2","timestamp":3,"message":{"role":"user","content":[{"type":"text","text":"again"}]}}"#, "\n",
            // mis-parented: pi's default leaf lands here (parent = m2, not m3)
            r#"{"type":"custom","customType":"plan-mode-state","id":"c1","parentId":"m2","timestamp":4,"data":{"enabled":false}}"#, "\n",
            // stranded turn
            r#"{"type":"message","id":"m4","parentId":"m3","timestamp":5,"message":{"role":"assistant","content":[{"type":"text","text":"stranded tail"}]}}"#, "\n",
        ),
    )
    .unwrap();

    assert_eq!(count_message_entries(&path), 4);
    let msgs = read_leaf_messages(&path, 100);
    let texts: Vec<String> = msgs
        .iter()
        .map(|v| {
            v["message"]["content"][0]["text"]
                .as_str()
                .unwrap_or("")
                .to_string()
        })
        .collect();
    assert_eq!(texts, vec!["hi", "first", "again", "stranded tail"]);

    // max trims from the head, keeps the newest
    let trimmed = read_leaf_messages(&path, 2);
    let texts: Vec<String> = trimmed
        .iter()
        .map(|v| {
            v["message"]["content"][0]["text"]
                .as_str()
                .unwrap_or("")
                .to_string()
        })
        .collect();
    assert_eq!(texts, vec!["again", "stranded tail"]);

    std::fs::remove_file(&path).ok();
}

/// P0-1（047-内存削减）：count_message_entries 流式化后与整文件字节扫描
/// 的等价性边界——行首/行尾命中、单行多 needle、嵌套假阳性、垃圾行、
/// 空文件、无换行尾行。occurrence 计数（单行两个 needle = 2）。
#[test]
fn count_message_entries_streaming_edge_cases() {
    let dir = std::env::temp_dir().join("pi-flash-count-entries-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("count-entries.jsonl");

    // 空文件
    std::fs::write(&path, "").unwrap();
    assert_eq!(count_message_entries(&path), 0);

    let body = concat!(
        "\"type\":\"message\"\n",                        // 行首命中
        "{\"x\":1,\"type\":\"message\"}\n",              // 行尾命中
        "\"type\":\"message\" x \"type\":\"message\"\n", // 单行 2 次
        "{\"type\":\"custom\",\"id\":\"c\",\"data\":{\"type\":\"message\"}}\n", // 嵌套假阳性（计入上界）
        "not json\n",                                                           // 垃圾行
        "{\"type\":\"message\"}",                                               // 无换行尾行
    );
    std::fs::write(&path, body).unwrap();
    assert_eq!(count_message_entries(&path), 6);

    std::fs::remove_file(&path).ok();
}

/// P1-3 两遍法等价性：分叉链末锚支路胜出、链外消息不进结果（旧实现全量
/// Value 驻留再 retain，新实现第一遍即弃）、max 截断保最新。
#[test]
fn leaf_two_pass_branch_pick_and_off_chain_excluded() {
    let dir = std::env::temp_dir().join("pi-flash-leaf-two-pass");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("two-pass.jsonl");
    std::fs::write(
        &path,
        concat!(
            r#"{"type":"session","version":3,"id":"hdr","cwd":"/w"}"#, "\n",
            r#"{"type":"message","id":"m1","parentId":"hdr","timestamp":1,"message":{"role":"user","content":[{"type":"text","text":"q"}]}}"#, "\n",
            // 支路 A + 链外洪泛（先写；锚定规则 = 文件序最后一条 message 胜出）
            r#"{"type":"message","id":"m2a","parentId":"m1","timestamp":2,"message":{"role":"assistant","content":[{"type":"text","text":"branch-a"}]}}"#, "\n",
            r#"{"type":"message","id":"x0","parentId":"m2a","timestamp":4,"message":{"role":"user","content":[{"type":"text","text":"off-chain-0"}]}}"#, "\n",
            r#"{"type":"message","id":"x1","parentId":"x0","timestamp":5,"message":{"role":"assistant","content":[{"type":"text","text":"off-chain-1"}]}}"#, "\n",
            // 支路 B（最后落盘 = 末锚，胜出）
            r#"{"type":"message","id":"m2b","parentId":"m1","timestamp":3,"message":{"role":"assistant","content":[{"type":"text","text":"branch-b"}]}}"#, "\n",
        ),
    )
    .unwrap();

    let msgs = read_leaf_messages(&path, 100);
    let texts: Vec<&str> = msgs
        .iter()
        .map(|v| v["message"]["content"][0]["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, vec!["q", "branch-b"], "末锚支路胜出，链外排除");

    let trimmed = read_leaf_messages(&path, 1);
    let texts: Vec<&str> = trimmed
        .iter()
        .map(|v| v["message"]["content"][0]["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, vec!["branch-b"], "max 截断保留最新");

    std::fs::remove_file(&path).ok();
}

/// P1-3 环防护：锚点的祖先链成环（a↔b）时不得挂死/不得爆栈——环内非
/// renderable 条目不进结果，renderable 叶照常返回。
#[test]
fn leaf_two_pass_cycle_guard_terminates() {
    let dir = std::env::temp_dir().join("pi-flash-leaf-cycle");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cycle.jsonl");
    std::fs::write(
        &path,
        concat!(
            r#"{"type":"session","version":3,"id":"hdr","cwd":"/w"}"#, "\n",
            // 环：cyc1 ↔ cyc2
            r#"{"type":"custom","id":"cyc1","parentId":"cyc2","data":{}}"#, "\n",
            r#"{"type":"custom","id":"cyc2","parentId":"cyc1","data":{}}"#, "\n",
            // 叶挂在环上
            r#"{"type":"message","id":"m9","parentId":"cyc1","timestamp":9,"message":{"role":"assistant","content":[{"type":"text","text":"leaf-on-cycle"}]}}"#, "\n",
        ),
    )
    .unwrap();

    let msgs = read_leaf_messages(&path, 100);
    let texts: Vec<&str> = msgs
        .iter()
        .map(|v| v["message"]["content"][0]["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, vec!["leaf-on-cycle"], "环防护截断回溯，叶照常返回");

    std::fs::remove_file(&path).ok();
}

/// 2026-12-20 现场回归：限速一轮（初次失败 + 3 次自动重试全败）在盘上
/// 留 4 条 error 消息 + 3 条 context_edit(replacement=null)（pi
/// _prepareRetry/_omitRecoveryAttempt 剔除失败尝试）。回放读路径必须应用
/// 该投影——只渲染 user + 最后一条未被剔除的终局错误，不重放 4 个红框。
#[test]
fn context_edit_projection_omits_failed_retry_attempts() {
    let root = temp_root("ctxedit");
    let err = |id: &str, parent: &str, note: &str| {
        format!(
            "{{\"type\":\"message\",\"id\":\"{id}\",\"parentId\":\"{parent}\",\"message\":{{\"role\":\"assistant\",\"content\":\"\",\"stopReason\":\"error\",\"errorMessage\":\"429: {{\\\"message\\\":\\\"{note}\\\"}}\"}}}}\n"
        )
    };
    let edit = |id: &str, target: &str| {
        format!(
            "{{\"type\":\"context_edit\",\"id\":\"{id}\",\"parentId\":\"{target}\",\"targetId\":\"{target}\",\"replacement\":null}}\n"
        )
    };
    let mut body = String::new();
    body.push_str(&format!(
        "{{\"type\":\"message\",\"id\":\"u1\",\"parentId\":\"\",\"message\":{{\"role\":\"user\",\"content\":\"画个 3D 鹈鹕\"}}}}\n"
    ));
    body.push_str(&err("e1", "u1", "fail 1"));
    body.push_str(&edit("c1", "e1"));
    body.push_str(&err("e2", "c1", "fail 2"));
    body.push_str(&edit("c2", "e2"));
    body.push_str(&err("e3", "c2", "fail 3"));
    body.push_str(&edit("c3", "e3"));
    // 耗尽：第 4 次失败无 context_edit（pi _retryAttempt>maxRetries 直接返回）
    body.push_str(&err("e4", "c3", "final"));
    // 扩展换装（replacement 非 null）不在剔除投影范围：目标保留
    body.push_str(&format!(
        "{{\"type\":\"context_edit\",\"id\":\"c4\",\"parentId\":\"e4\",\"targetId\":\"u1\",\"replacement\":{{\"content\":\"hi\"}}}}\n"
    ));
    let path = write_session(&root, r"D:\proj", "t1", &body);

    for (label, msgs) in [
        ("tail", read_tail_messages(&path, 1024 * 1024, 100)),
        ("leaf", read_leaf_messages(&path, 100)),
    ] {
        assert_eq!(msgs.len(), 2, "{label}: user + 唯一终局错误");
        assert_eq!(msgs[0]["message"]["content"].as_str(), Some("画个 3D 鹈鹕"));
        let last = &msgs[1]["message"];
        assert_eq!(last["stopReason"].as_str(), Some("error"));
        assert!(
            last["errorMessage"].as_str().unwrap().contains("final"),
            "{label}: 终局错误保持可见"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
