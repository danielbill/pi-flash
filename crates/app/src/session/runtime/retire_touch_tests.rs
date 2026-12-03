//! 泵「活动」判定（048-T5 修复的回归锚）：状态类扩展推送不得重置空闲窗。
//!
//! 背景（真机实测）：usage / 配额类扩展每 ~60s 给**所有**会话推一批
//! setStatus，泵此前对任何批次无条件 `touch()` → 停放会话 idle 永远
//! 过不了 60s 窗 → 047 空闲退役在长跑实例里全程失效（实测 idle
//! 22.5→52.5→22.8→52.8… 死循环）。闸本体 = `session::retire::
//! batch_counts_as_activity`，文件留 runtime 域随泵就近。

use super::*;
use crate::session::retire::batch_counts_as_activity;
use pi_link::protocol::{Event, ExtUiMethod, ExtensionUiRequest};

fn req(method: ExtUiMethod) -> Event {
    Event::ExtensionUi(ExtensionUiRequest {
        id: "r1".into(),
        method,
    })
}

fn status_push() -> Event {
    req(ExtUiMethod::SetStatus {
        status_key: "usage".into(),
        status_text: Some("↻ 4h6m".into()),
    })
}

#[test]
fn status_push_batch_is_not_activity() {
    // 单条 setStatus（+1s 来的那批）→ 不算活动，空闲窗继续走
    assert!(!batch_counts_as_activity(&[status_push()]));
    // 一批全是状态类（usage + widget + notify + title + editorText）
    assert!(!batch_counts_as_activity(&[
        status_push(),
        req(ExtUiMethod::SetWidget {
            widget_key: "w".into(),
            widget_lines: Some(vec!["a".into()]),
            placement: None,
        }),
        req(ExtUiMethod::Notify {
            message: "m".into(),
            notify_type: None,
        }),
        req(ExtUiMethod::SetTitle { title: "t".into() }),
        req(ExtUiMethod::SetEditorText { text: "x".into() }),
        req(ExtUiMethod::Unknown {
            method: "future".into()
        }),
    ]));
    // 空批（理论上不可能，防御）不算活动
    assert!(!batch_counts_as_activity(&[]));
}

#[test]
fn blocking_dialog_and_real_events_are_activity() {
    // 阻塞件要求用户应答：来了就重置窗（后续由 ext_queue 保护窗兜底）
    assert!(batch_counts_as_activity(&[req(ExtUiMethod::Select {
        title: "t".into(),
        options: vec!["a".into()],
    })]));
    // 真实轮事件（agent 起止 / 进程退出）照算
    assert!(batch_counts_as_activity(&[Event::AgentStart]));
    assert!(batch_counts_as_activity(&[Event::AgentEnd {
        will_retry: false
    }]));
    assert!(batch_counts_as_activity(&[Event::ProcessExited {
        code: None
    }]));
    // 混合批：状态推送 + 一条真事件 → 整批算活动（不做逐条 touch，
    // 批语义是「这一窗有活」，宁可多刷一次窗，不可少刷真活动）
    assert!(batch_counts_as_activity(&[
        status_push(),
        Event::AgentSettled
    ]));
}
