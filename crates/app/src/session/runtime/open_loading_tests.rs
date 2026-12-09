//! 打开窗口 / 加载页（2026-12-10）生命周期锁：
//!
//! 1. **显式置位**：只有 `Chat::open_session` 的真实打开路径调
//!    `begin_open_wait()`；草稿、池内切换、任务会话、只读观察窗（永不
//!    spawn）不置位 → 永不出加载页。靠「文件绑定 ∧ 未就绪」推断会把观察窗
//!    永久钉在加载页（2026-12-10 改造时识别的陷阱）。
//! 2. 首个 `get_state` 成功响应 = RPC 就绪，窗口散去（`rpc_ready`），
//!       计时起点清零。
//! 3. 3s 硬闸（`rpc_wait_timeout`）独立于 2：到点强制散去，之后 RPC 到达
//!    照常置 `rpc_ready`（两者幂等，互不回退）。
//! 4. 硬上限写进判据：起点起算满 3s 即散，不依赖闸的 timer 赶上。
//! 5. 重绑（spawn_attached）**不**清 `rpc_ready`——换模型/切档时旧 state 仍
//!    是真值，清了会让加载页重现。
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

/// 文件绑定 + 真实打开路径（begin_open_wait）。
fn opened_runtime(cx: &mut TestAppContext) -> gpui::Entity<SessionRuntime> {
    let rt = bound_runtime(cx);
    rt.update(cx, |r, _| r.begin_open_wait());
    rt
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

/// 草稿不参与：file=None 时无论 rpc_ready 与否都不出加载页。
#[gpui::test]
fn draft_never_enters_open_loading(cx: &mut TestAppContext) {
    let rt = cx.new(|_| SessionRuntime::new("draft-1".into(), PathBuf::from("C:\\p"), None));
    rt.read_with(cx, |r, _| assert!(!r.open_loading()));
}

/// 文件绑定但未走真实打开路径（只读观察窗 / 任务会话 / 池内切换）：
/// 永不 spawn、rpc_ready 恒 false——**不得**因「文件绑定 ∧ 未就绪」出加载页。
#[gpui::test]
fn file_bound_without_open_wait_never_loads(cx: &mut TestAppContext) {
    let rt = bound_runtime(cx);
    rt.read_with(cx, |r, _| {
        assert!(r.file.is_some());
        assert!(!r.rpc_ready, "观察窗形态：进程永不就绪");
        assert!(!r.open_loading(), "未显式置位 = 不在打开窗口");
    });
}

/// 真实打开：窗口可见；首个 get_state 成功即散去、计时起点清零。
#[gpui::test]
fn opened_session_settles_on_first_get_state(cx: &mut TestAppContext) {
    let rt = opened_runtime(cx);
    rt.read_with(cx, |r, _| {
        assert!(r.open_loading(), "打开窗口直出加载页");
        assert!(!r.rpc_ready);
    });

    rt.update(cx, |r, cx| r.on_event(state_ev("1", true), cx));
    rt.read_with(cx, |r, _| {
        assert!(r.rpc_ready, "get_state 成功 = RPC 就绪");
        assert!(!r.open_loading(), "窗口散去");
        assert!(r.rpc_wait_started.is_none(), "计时起点清零");
    });
}

/// 3s 硬闸：到点强制散去；之后 RPC 到达仍可置 rpc_ready（不回退）。
#[gpui::test]
fn timeout_settles_and_later_rpc_still_marks_ready(cx: &mut TestAppContext) {
    let rt = opened_runtime(cx);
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

/// 硬上限写进判据：起点起算满 3s 即散——闸的 timer 没赶上（或重绘早于
/// timer 回调）也不会让用户盯着转圈超过 3s。
#[gpui::test]
fn open_window_is_capped_by_deadline_itself(cx: &mut TestAppContext) {
    let rt = opened_runtime(cx);
    rt.update(cx, |r, _| {
        r.rpc_wait_started = Some(std::time::Instant::now() - SessionRuntime::OPEN_RPC_TIMEOUT);
    });
    rt.read_with(cx, |r, _| {
        assert!(!r.open_loading(), "满 3s 即散，不依赖 rpc_wait_timeout");
        assert!(!r.open_settled(), "闸本身还没到点（判据独立于闸）");
    });
}

/// mark_rpc_ready 幂等：已就绪再调不改任何字段（无 Changed 可发 = 不重绘）。
#[gpui::test]
fn mark_rpc_ready_is_idempotent(cx: &mut TestAppContext) {
    let rt = opened_runtime(cx);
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
    let rt = opened_runtime(cx);
    rt.update(cx, |r, cx| r.on_event(state_ev("x", false), cx));
    rt.read_with(cx, |r, _| {
        assert!(r.open_loading(), "失败响应不得散去加载页");
        assert!(!r.rpc_ready);
    });
}
