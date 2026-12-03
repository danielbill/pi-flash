//! leaf-repair 磁盘计数回灌守卫（048-P2c）：计数是**文件属性**，不是进程
//! 身份——open 时排的后台计数常在 pi 进程 spawn（`agent.epoch += 1`）之后
//! 才落地，早前版本拿 epoch 当闸门，把它当「陈旧」静默丢掉 → `disk_msg_count`
//! 恒 0 → `short` 恒 false、计数晚到补偿也不触发 → 压缩过的会话内容区永远
//! 只到压缩点（真机 7.7MB/45 轮会话实测 messages.count 卡在 635）。

use super::*;
use gpui::TestAppContext;

fn write_session(path: &std::path::Path, msgs: usize) {
    let line = r#"{"type":"message","id":"m","parentId":null,"timestamp":"2026-12-03T00:00:00.000Z","message":{"role":"user","content":"hi"}}"#;
    let mut body = String::new();
    for _ in 0..msgs {
        body.push_str(line);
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
