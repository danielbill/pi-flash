//! 模型就地切换的 PF 侧接线锁（session/model_switch.rs 契约 → runtime）：
//!
//! 纯判定在 `InflightModelSwitch`（model_switch.rs 单测）；这里锁的是**接线**
//! ——prompt 回执臂（disposition handled → note_receipt）+ 广播臂（ext_ui
//! SetStatus → note_outcome）无论谁先到，到齐就清在途；非 handled 回执
//! 立即退回原路径。
//!
//! 背景（2026-12-25 会话 01a2a7fe）：切模型 → set_model 被拒 → PF 重绑
//! → session_shutdown(quit) → pf-taskrunner stopAll 杀掉在跑的编译且不
//! 发通知 → agent 死等 13 分钟。就地切换是拒后的第一选择。
use super::*;
use crate::session::model_switch::{InflightModelSwitch, SwitchOutcome};
use gpui::TestAppContext;

fn runtime(cx: &mut TestAppContext) -> gpui::Entity<SessionRuntime> {
    cx.new(|_| {
        let mut r = SessionRuntime::new("t".into(), PathBuf::from("C:\\t"), None);
        r.sound_on = false;
        // 只读观察窗：spawn() 短路（不起真进程）——退回原路径会调 spawn_attached
        r.observer = true;
        r
    })
}

fn receipt(id: &str, disposition: &str) -> Event {
    Event::Response {
        id: id.into(),
        command: "prompt".into(),
        success: true,
        error: None,
        data: Some(serde_json::json!({ "disposition": disposition })),
    }
}

fn feed(rt: &gpui::Entity<SessionRuntime>, cx: &mut TestAppContext, ev: Event) {
    rt.update(cx, |r, cx| r.on_event(ev, cx));
}

fn arm(rt: &gpui::Entity<SessionRuntime>, cx: &mut TestAppContext, provider: &str, model: &str) {
    rt.update(cx, |r, _| {
        r.model_switch_inflight = Some(InflightModelSwitch::new(
            "cmd-1".into(),
            provider.into(),
            model.into(),
        ));
    });
}

/// 模拟 ext_ui 广播臂：matches 校验 → note_outcome → settle。
fn broadcast(
    rt: &gpui::Entity<SessionRuntime>,
    cx: &mut TestAppContext,
    provider: &str,
    model: &str,
    ok: bool,
) {
    rt.update(cx, |r, cx| {
        let settle = r
            .model_switch_inflight
            .as_mut()
            .filter(|f| f.matches(provider, model))
            .map(|f| {
                f.note_outcome(if ok {
                    SwitchOutcome::Switched
                } else {
                    SwitchOutcome::NotFound
                })
            });
        r.settle_model_switch(settle.flatten(), cx);
    });
}

fn inflight(rt: &gpui::Entity<SessionRuntime>, cx: &mut TestAppContext) -> bool {
    rt.read_with(cx, |r, _| r.model_switch_inflight.is_some())
}

/// 广播先到（真机实测顺序：handler 内 setStatus 先于 prompt 回执）→ 回执
/// handled 到齐 → 在途清空。
#[gpui::test]
fn broadcast_first_then_receipt_settles(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    arm(&rt, cx, "zai", "glm-5.4");
    broadcast(&rt, cx, "zai", "glm-5.4", true);
    assert!(inflight(&rt, cx), "回执未到不能结算");
    feed(&rt, cx, receipt("cmd-1", "handled"));
    assert!(!inflight(&rt, cx), "到齐必须清在途");
}

/// 回执先到、广播后到：回执到时不结算（没 outcome），广播到才清。
/// 2026-12-25 接线测试抓到：旧实现不记回执，这一序永远等不齐直到超时。
#[gpui::test]
fn receipt_first_waits_for_broadcast(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    arm(&rt, cx, "zai", "glm-5.4");
    feed(&rt, cx, receipt("cmd-1", "handled"));
    assert!(inflight(&rt, cx), "广播未到不能结算");
    broadcast(&rt, cx, "zai", "glm-5.4", true);
    assert!(!inflight(&rt, cx), "广播到了就该结算");
}

/// 广播 provider/model 不匹配在途的那一次：当没看见，在途保留。
#[gpui::test]
fn foreign_broadcast_ignored(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    arm(&rt, cx, "zai", "glm-5.4");
    feed(&rt, cx, receipt("cmd-1", "handled"));
    broadcast(&rt, cx, "zai", "glm-5.3-flash", true);
    assert!(inflight(&rt, cx), "别的模型的广播不能结算这次");
    broadcast(&rt, cx, "zai", "glm-5.4", true);
    assert!(!inflight(&rt, cx));
}

/// 非 handled 回执（扩展没挂，命令被当普通消息）= FallbackAbort：立刻清
/// 在途并退回原路径；空闲 → pending_model 落账（原路径的重绑准备）。
#[gpui::test]
fn not_handled_receipt_falls_back(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    arm(&rt, cx, "zai", "glm-5.4");
    feed(&rt, cx, receipt("cmd-1", "started"));
    rt.read_with(cx, |r, _| {
        assert!(r.model_switch_inflight.is_none(), "非 handled 必须立即结算");
        assert_eq!(
            r.pending_model.clone(),
            Some(("zai".to_string(), "glm-5.4".to_string())),
            "空闲时退回原路径 = 手选落账"
        );
    });
}

/// 扩展报 not-found（回执 handled + 广播 ok:false）：退回原路径，空闲时
/// 同样落 pending_model 走重绑（重绑后 --model 由 spawn 侧解析，若真不存
/// 在 pi 会回落默认模型——这是原路径的既有行为）。
#[gpui::test]
fn not_found_broadcast_falls_back(cx: &mut TestAppContext) {
    let rt = runtime(cx);
    arm(&rt, cx, "zai", "glm-5.4");
    broadcast(&rt, cx, "zai", "glm-5.4", false);
    assert!(inflight(&rt, cx), "回执未到不能结算");
    feed(&rt, cx, receipt("cmd-1", "handled"));
    rt.read_with(cx, |r, _| {
        assert!(r.model_switch_inflight.is_none());
        assert_eq!(
            r.pending_model.clone(),
            Some(("zai".to_string(), "glm-5.4".to_string()))
        );
    });
}
