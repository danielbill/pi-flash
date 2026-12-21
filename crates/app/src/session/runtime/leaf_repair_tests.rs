//! leaf-repair 磁盘计数回灌守卫（048-P2c）：计数是**文件属性**，不是进程
//! 身份——open 时排的后台计数常在 pi 进程 spawn（`agent.epoch += 1`）之后
//! 才落地，早前版本拿 epoch 当闸门，把它当「陈旧」静默丢掉 → `disk_msg_count`
//! 恒 0 → `short` 恒 false、计数晚到补偿也不触发 → 压缩过的会话内容区永远
//! 只到压缩点（真机 7.7MB/45 轮会话实测 messages.count 卡在 635）。

use super::*;
use gpui::TestAppContext;

fn write_session(path: &std::path::Path, msgs: usize) {
    // 行必须成**叶链**（parentId 串起来）：read_leaf_messages 只认从最后
    // 一条 anchor 回溯的链，同 id / 断链会把 4 行归并成 1 条。
    let mut body = String::new();
    for i in 0..msgs {
        let parent = if i == 0 {
            "null".to_string()
        } else {
            format!("\"m{}\"", i - 1)
        };
        body.push_str(&format!(
            r#"{{"type":"message","id":"m{i}","parentId":{parent},"timestamp":"2026-12-03T00:00:{:02}.000Z","message":{{"role":"user","content":"hi{i}"}}}}"#,
            i % 60
        ));
        body.push('\n');
    }
    std::fs::write(path, body).unwrap();
}

/// 计数回灌不得被进程 epoch 前移作废。
#[gpui::test]
fn disk_count_survives_process_epoch_bump(cx: &mut TestAppContext) {
    let path = std::env::temp_dir().join(format!("pf-count-{}.jsonl", std::process::id()));
    write_session(&path, 5);
    let rt = cx.new(|_| {
        let mut r =
            SessionRuntime::new("count-t".into(), PathBuf::from("C:/t"), Some(path.clone()));
        r.sound_on = false;
        r
    });
    // open 路径时序：先排计数，随后 pi 进程 spawn 抬 epoch（真机几 ms 内发生）
    rt.update(cx, |r, cx| r.load_disk_msg_count(cx));
    rt.update(cx, |r, _| r.agent.epoch += 1);
    cx.run_until_parked();
    rt.read_with(cx, |r, _| {
        assert_eq!(
            r.disk_msg_count, 5,
            "epoch 前移后计数仍须回灌（否则 short 恒 false，磁盘全文永不换入）"
        )
    });
    let _ = std::fs::remove_file(&path);
}

/// 换绑到别的文件时旧计数仍须作废（文件身份守卫不能一起拆掉）。
#[gpui::test]
fn disk_count_dropped_when_file_rebound(cx: &mut TestAppContext) {
    let a = std::env::temp_dir().join(format!("pf-count-a-{}.jsonl", std::process::id()));
    let b = std::env::temp_dir().join(format!("pf-count-b-{}.jsonl", std::process::id()));
    write_session(&a, 3);
    write_session(&b, 7);
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new("count-t2".into(), PathBuf::from("C:/t"), Some(a.clone()));
        r.sound_on = false;
        r
    });
    rt.update(cx, |r, cx| r.load_disk_msg_count(cx));
    // 计数还在飞时换绑到 b：a 的计数必须作废
    rt.update(cx, |r, cx| {
        r.file = Some(b.clone());
        r.load_disk_msg_count(cx);
    });
    cx.run_until_parked();
    rt.read_with(cx, |r, _| {
        assert_eq!(r.disk_msg_count, 7, "只认当前绑定文件的计数")
    });
    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&b);
}

/// 打开期磁盘直出（2026-12-13）：尾窗空（老洪泛会话）时打开瞬间就要有历史，
/// 不能等 RPC——且同样不能被 epoch 前移作废。
#[gpui::test]
fn open_prefill_fills_history_from_disk(cx: &mut TestAppContext) {
    let path = std::env::temp_dir().join(format!("pf-prefill-{}.jsonl", std::process::id()));
    write_session(&path, 4);
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new(
            "prefill-t".into(),
            PathBuf::from("C:/t"),
            Some(path.clone()),
        );
        r.sound_on = false;
        r
    });
    rt.update(cx, |r, cx| r.spawn_open_prefill(cx));
    // open 路径时序：prefill 刚排上，pi 进程 spawn 就抬 epoch
    rt.update(cx, |r, _| r.agent.epoch += 1);
    cx.run_until_parked();
    rt.read_with(cx, |r, _| {
        assert_eq!(r.messages.len(), 4, "尾窗空时历史须由磁盘直出");
        assert!(r.messages_loaded, "直出后放行加载页");
        assert!(r.nav_dirty, "导航条随直出数据置脏重建");
    });
    let _ = std::fs::remove_file(&path);
}

/// RPC 投影已落地时磁盘版不得反覆盖（权威在 RPC，磁盘只是占位）。
#[gpui::test]
fn open_prefill_skipped_when_projection_landed(cx: &mut TestAppContext) {
    let path = std::env::temp_dir().join(format!("pf-prefill-skip-{}.jsonl", std::process::id()));
    write_session(&path, 3);
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new(
            "prefill-t2".into(),
            PathBuf::from("C:/t"),
            Some(path.clone()),
        );
        r.sound_on = false;
        r.messages_loaded = true;
        r.rpc_projected = true;
        r
    });
    rt.update(cx, |r, cx| r.spawn_open_prefill(cx));
    cx.run_until_parked();
    rt.read_with(cx, |r, _| {
        assert!(r.messages.is_empty(), "投影已落地：磁盘版不得插入")
    });
    let _ = std::fs::remove_file(&path);
}

/// 尾窗预渲染非空 ≠ 投影落地（2026-12-21「会话都加载完了，导航条还是单独
/// 一条」）：open_session 先装末 256KB（大会话常只含末 1 轮）且 tail 非空就
/// 置 messages_loaded，旧闸门把它当权威直接 return，全量只能等
/// get_messages（实测 1~19s）——内容区看底部察觉不到，导航条段数一眼穿帮。
#[gpui::test]
fn open_prefill_replaces_tail_prerender(cx: &mut TestAppContext) {
    let path = std::env::temp_dir().join(format!("pf-prefill-tail-{}.jsonl", std::process::id()));
    write_session(&path, 6);
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new(
            "prefill-tail".into(),
            PathBuf::from("C:/t"),
            Some(path.clone()),
        );
        r.sound_on = false;
        // 模拟 open_session 的尾窗预渲染：只带末 1 条，messages_loaded 已置位
        let tail = pi_link::sessions::read_leaf_messages(&path, 1);
        r.messages = crate::session::messages::msgs_from_tail(tail);
        r.messages_loaded = !r.messages.is_empty();
        r.pager.reload(r.messages.len());
        r
    });
    assert_eq!(
        rt.read_with(cx, |r, _| r.messages.len()),
        1,
        "前置：尾窗只带 1 条"
    );
    rt.update(cx, |r, cx| r.spawn_open_prefill(cx));
    cx.run_until_parked();
    rt.read_with(cx, |r, _| {
        assert_eq!(r.messages.len(), 6, "尾窗非空时磁盘全量须整表替换尾窗");
        assert!(r.nav_dirty, "导航条随全量置脏重建");
        assert!(!r.rpc_projected, "磁盘直出不是权威：RPC 到达仍可覆盖");
    });
    let _ = std::fs::remove_file(&path);
}

/// 用户已在尾窗上开跑（发送回显在途 / agent 运行中）：磁盘快照不得覆盖
/// ——否则回显与流式回复被整表替换掉。
#[gpui::test]
fn open_prefill_skipped_while_running_on_tail(cx: &mut TestAppContext) {
    let path = std::env::temp_dir().join(format!("pf-prefill-run-{}.jsonl", std::process::id()));
    write_session(&path, 6);
    let rt = cx.new(|_| {
        let mut r = SessionRuntime::new(
            "prefill-run".into(),
            PathBuf::from("C:/t"),
            Some(path.clone()),
        );
        r.sound_on = false;
        let tail = pi_link::sessions::read_leaf_messages(&path, 1);
        r.messages = crate::session::messages::msgs_from_tail(tail);
        r.messages_loaded = true;
        r.pager.reload(r.messages.len());
        r
    });
    rt.update(cx, |r, cx| {
        r.agent_running = true;
        r.spawn_open_prefill(cx);
    });
    cx.run_until_parked();
    rt.read_with(cx, |r, _| {
        assert_eq!(
            r.messages.len(),
            1,
            "运行中：磁盘全量不得覆盖尾窗上的流式内容"
        )
    });
    let _ = std::fs::remove_file(&path);
}
