//! 打开期加载态（2026-12-10）生命周期锁：
//!
//! 1. 文件绑定的会话打开即进入加载态（`open_loading` = file ∧ ¬settled）；
//!    草稿（file=None）永不参与——无「恢复」语义，懒 spawn。
//! 2. 首个 `get_state` 成功响应 = RPC 就绪，加载态散去（`rpc_ready`），
//!    计时起点清零。
//! 3. 3s 硬闸（`rpc_wait_timeout`）独立于 2：到点强制散去，之后 RPC 到达
//!    照常置 `rpc_ready`（两者幂等，互不回退）。
//! 4. 重绑（spawn_attached）**不**清 `rpc_ready`——换模型/切档时旧 state 仍
//!    是真值，清了会让转圈重现。
use super::*;
use gpui::TestAppContext;

fn bound_runtime(cx: &mut TestAppContext) -> gpui::Entity<SessionRuntime> {
    cx.new(|_| {
        let mut r = SessionRuntime::new(
            "f".into(),
            PathBuf::from("C:\\p"),
            Some(PathBuf::from("C:\\p\\f.jsonl")),
        );
        r.sound_on = false;
        r
    })
}

fn state_ev(id: &str, success: bool) -> Event {
    Event::Response {
        id: id.into(),
        command: "get_state".into(),
        success,
        error: (!success).then(|| "boom".into()),
        data: success.then(|| {
            serde_json::json!({
                "model": {"id": "m", "name": "M", "provider": "p"},
                "thinkingLevel": "high",
                "isStreaming": false,
                "messageCount": 0,
            })
        }),
    }
}

/// 草稿不参与：file=None 时无论 rpc_ready 与否都不出加载态。
#[gpui::test]
fn draft_never_enters_open_loading(cx: &mut TestAppContext) {
    let rt = cx.new(|_| SessionRuntime::new("draft-1".into(), PathBuf::from("C:\\p"), None));
    rt.read_with(cx, |r, _| assert!(!r.open_loading()));
}

/// 文件绑定 + 未就绪 = 加载态；首个 get_state 成功即散去、计时起点清零。
#[gpui::test]
fn bound_session_settles_on_first_get_state(cx: &mut TestAppContext) {
    let rt = bound_runtime(cx);
    rt.update(cx, |r, _| {
        r.rpc_wait_started = Some(std::time::Instant::now())
    });
    rt.read_with(cx, |r, _| {
        assert!(r.open_loading());
        assert!(!r.rpc_ready);
    });

    rt.update(cx, |r, cx| r.on_event(state_ev("1", true), cx));
    rt.read_with(cx, |r, _| {
        assert!(r.rpc_ready, "get_state 成功 = RPC 就绪");
        assert!(!r.open_loading(), "加载态散去");
        assert!(r.rpc_wait_started.is_none(), "计时起点清零");
    });
}

/// 3s 硬闸：到点强制散去；之后 RPC 到达仍可置 rpc_ready（不回退）。
#[gpui::test]
fn timeout_settles_and_later_rpc_still_marks_ready(cx: &mut TestAppContext) {
    let rt = bound_runtime(cx);
    rt.read_with(cx, |r, _| assert!(r.open_loading()));
    rt.update(cx, |r, _| r.rpc_wait_timeout = true);
    rt.read_with(cx, |r, _| {
        assert!(!r.open_loading(), "硬闸放行");
        assert!(!r.rpc_ready, "超时放行 ≠ RPC 就绪：真值仍未到");
    });

    rt.update(cx, |r, cx| r.on_event(state_ev("2", true), cx));
    rt.read_with(cx, |r, _| {
        assert!(r.rpc_ready, "迟到的真值照常落定");
        assert!(!r.open_loading());
    });
}

/// mark_rpc_ready 幂等：已就绪再调不改任何字段（无 Changed 可发 = 不重绘）。
#[gpui::test]
fn mark_rpc_ready_is_idempotent(cx: &mut TestAppContext) {
    let rt = bound_runtime(cx);
    rt.update(cx, |r, cx| r.mark_rpc_ready(cx));
    rt.read_with(cx, |r, _| {
        assert!(r.rpc_ready);
        assert!(r.rpc_wait_started.is_none());
    });
    // 第二次：state 不变（幂等路径不 panic、不回退）
    rt.update(cx, |r, cx| r.mark_rpc_ready(cx));
    rt.read_with(cx, |r, _| assert!(r.rpc_ready));
}

/// get_state 失败响应不放行（进程可能还在恢复；由 3s 闸兜底）。
#[gpui::test]
fn failed_get_state_keeps_loading(cx: &mut TestAppContext) {
    let rt = bound_runtime(cx);
    rt.update(cx, |r, cx| r.on_event(state_ev("x", false), cx));
    rt.read_with(cx, |r, _| {
        assert!(r.open_loading(), "失败响应不得散去加载态");
        assert!(!r.rpc_ready);
    });
}
