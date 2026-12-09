//! 048 P1：sessionId 信封层编解码（见 protocol/envelope.rs）。

use serde_json::json;

use crate::protocol::{Command, EnvelopeError, EnvelopeIn, EnvelopeOut, decode_line};

// ---- EnvelopeOut 编码 ----

#[test]
fn out_cmd_embeds_record_verbatim() {
    let record = Command::GetState.to_record("cmd-7");
    let out = EnvelopeOut::Cmd {
        sid: "s1".into(),
        record: record.clone(),
    };
    let v = out.to_value();
    assert_eq!(v["v"], 1);
    assert_eq!(v["sid"], "s1");
    // 内层逐字节等价单会话 wire：id/type 原样内嵌
    assert_eq!(v["cmd"], record);
    assert_eq!(v["cmd"]["type"], "get_state");
    assert_eq!(v["cmd"]["id"], "cmd-7");
}

#[test]
fn out_control_plane_shapes() {
    let v = EnvelopeOut::SessionNew {
        sid: "s2".into(),
        params: json!({ "cwd": "D:\\x", "noExtensions": true }),
    }
    .to_value();
    assert_eq!(v["ctrl"], "session_new");
    assert_eq!(v["sid"], "s2");
    assert_eq!(v["params"]["cwd"], "D:\\x");

    assert_eq!(
        EnvelopeOut::SessionClose { sid: "s3".into() }.to_value()["ctrl"],
        "session_close"
    );
    let ping = EnvelopeOut::Ping { id: "p1".into() }.to_value();
    assert_eq!(ping["ctrl"], "ping");
    assert_eq!(ping["id"], "p1");
    assert_eq!(EnvelopeOut::Shutdown.to_value()["ctrl"], "shutdown");
    // 控制面无 cmd、会话行无 ctrl——路由键互斥
    assert!(EnvelopeOut::Shutdown.to_value().get("sid").is_none());
}

#[test]
fn out_prewarm_shape_and_in_prewarm_done_decode() {
    // 出站：进程级（无 sid），params 原样内嵌 cwd/extensions/noExtensions
    let v = EnvelopeOut::Prewarm {
        params: json!({ "cwd": "D:\\w", "extensions": ["a.ts"], "noExtensions": true }),
    }
    .to_value();
    assert_eq!(v["v"], 1);
    assert_eq!(v["ctrl"], "prewarm");
    assert!(v.get("sid").is_none(), "深度预热是进程级，不带 sid");
    assert_eq!(v["params"]["cwd"], "D:\\w");
    assert_eq!(v["params"]["extensions"][0], "a.ts");

    // 入站：prewarm_done 成功带 ms；失败带 error；两者都不进 CtrlOther 广播
    assert_eq!(
        decode_line(r#"{"v":1,"ctrl":"prewarm_done","ok":true,"ms":2718}"#).unwrap(),
        EnvelopeIn::PrewarmDone {
            ok: true,
            error: None,
            ms: Some(2718)
        }
    );
    assert_eq!(
        decode_line(r#"{"v":1,"ctrl":"prewarm_done","ok":false,"ms":40,"error":"boom"}"#).unwrap(),
        EnvelopeIn::PrewarmDone {
            ok: false,
            error: Some("boom".into()),
            ms: Some(40)
        }
    );
}

#[test]
fn out_encode_is_single_line() {
    let line = EnvelopeOut::Ping { id: "p".into() }.encode();
    assert!(!line.contains('\n'));
    // decode_line 只认 pi→宿主方向的 ctrl（pong/ready/session_*_done/fatal）；
    // 出站专属 ctrl（ping 等）落在未知臂保留原始行——升级不静默丢
    let Ok(EnvelopeIn::CtrlOther(v)) = decode_line(&line) else {
        panic!("expect CtrlOther");
    };
    assert_eq!(v["ctrl"], "ping");
    assert_eq!(v["id"], "p");
}

// ---- decode_line ----

#[test]
fn decode_ev_response() {
    // 内层 = 单会话响应行原样（含关联 id）；构造入站形状（出站命令 record
    // 不是事件，decode 出 Unparsed —— 由 decode_ev_unknown_type 用例覆盖）
    let line = r#"{"v":1,"sid":"s1","ev":{"type":"response","id":"cmd-1","command":"get_messages","success":true,"data":{"messages":[]}}}"#;
    let EnvelopeIn::Ev { sid, event } = decode_line(line).unwrap() else {
        panic!("expect Ev");
    };
    assert_eq!(sid, "s1");
    match event {
        crate::protocol::Event::Response { command, .. } => assert_eq!(command, "get_messages"),
        other => panic!("expect Response, got {other:?}"),
    }
}

#[test]
fn decode_ev_unknown_type_is_unparsed_not_error() {
    // vendor 升级新增事件：Unparsed 透传（不静默丢，同单会话口径）
    let line = r#"{"v":1,"sid":"s1","ev":{"type":"brand_new_event","x":1}}"#;
    let EnvelopeIn::Ev { sid, event } = decode_line(line).unwrap() else {
        panic!("expect Ev");
    };
    assert_eq!(sid, "s1");
    assert!(matches!(event, crate::protocol::Event::Unparsed(_)));
}

#[test]
fn decode_ctrl_family() {
    assert_eq!(
        decode_line(r#"{"v":1,"ctrl":"ready","pid":42}"#),
        Ok(EnvelopeIn::Ready { pid: Some(42) })
    );
    assert_eq!(
        decode_line(r#"{"v":1,"ctrl":"pong","id":"p1"}"#),
        Ok(EnvelopeIn::Pong {
            id: Some("p1".into())
        })
    );
    assert_eq!(
        decode_line(r#"{"v":1,"ctrl":"session_new_done","sid":"s1","ok":true}"#),
        Ok(EnvelopeIn::SessionNewDone {
            sid: "s1".into(),
            ok: true,
            error: None
        })
    );
    assert_eq!(
        decode_line(r#"{"v":1,"ctrl":"session_new_done","sid":"s1","ok":false,"error":"boom"}"#),
        Ok(EnvelopeIn::SessionNewDone {
            sid: "s1".into(),
            ok: false,
            error: Some("boom".into())
        })
    );
    assert_eq!(
        decode_line(r#"{"v":1,"ctrl":"session_closed","sid":"s1","ok":true}"#),
        Ok(EnvelopeIn::SessionClosed {
            sid: "s1".into(),
            ok: true,
            error: None
        })
    );
    assert_eq!(
        decode_line(r#"{"v":1,"ctrl":"fatal","error":"oom"}"#),
        Ok(EnvelopeIn::Fatal {
            error: Some("oom".into())
        })
    );
}

#[test]
fn decode_unknown_ctrl_kept_as_raw() {
    let line = r#"{"v":1,"ctrl":"future_ctrl","data":7}"#;
    let Ok(EnvelopeIn::CtrlOther(v)) = decode_line(line) else {
        panic!("expect CtrlOther");
    };
    assert_eq!(v["ctrl"], "future_ctrl");
    assert_eq!(v["data"], 7);
}

#[test]
fn decode_bad_shapes() {
    assert_eq!(decode_line("not json"), Err(EnvelopeError::NotJson));
    // 缺 v
    assert!(matches!(
        decode_line(r#"{"ctrl":"ping"}"#),
        Err(EnvelopeError::BadShape(_))
    ));
    // v≠1
    assert!(matches!(
        decode_line(r#"{"v":2,"ctrl":"ping"}"#),
        Err(EnvelopeError::BadShape(_))
    ));
    // ev 缺 sid
    assert!(matches!(
        decode_line(r#"{"v":1,"ev":{"type":"agent_start"}}"#),
        Err(EnvelopeError::BadShape(_))
    ));
    // sid 非字符串
    assert!(matches!(
        decode_line(r#"{"v":1,"sid":9,"ev":{"type":"agent_start"}}"#),
        Err(EnvelopeError::BadShape(_))
    ));
    // 无 ev 也无 ctrl
    assert!(matches!(
        decode_line(r#"{"v":1,"hello":1}"#),
        Err(EnvelopeError::BadShape(_))
    ));
    // 控制面缺 sid（session_new_done）
    assert!(matches!(
        decode_line(r#"{"v":1,"ctrl":"session_new_done","ok":true}"#),
        Err(EnvelopeError::BadShape(_))
    ));
    // 非 object
    assert!(matches!(
        decode_line("[1,2]"),
        Err(EnvelopeError::BadShape(_))
    ));
}
