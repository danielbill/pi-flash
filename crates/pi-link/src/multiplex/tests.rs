//! 048 P1：multiplex 管线单测（真进程冒烟在 tests/live_multiplex_probe.rs，
//! `#[ignore]`——机器依赖，按 live_*_probe 先例手动跑）。

use serde_json::json;

use crate::{
    multiplex::{MULTIPLEX_SCRIPT, multiplex_script_path},
    protocol::{Command, EnvelopeOut},
};

/// 入口脚本资产非空且语法结构在（信封分发入口与控制面分支都在源里——
/// 防手滑把脚本改坏而单测全绿）。
#[test]
fn script_carries_envelope_entrypoints() {
    for needle in [
        "session_new",
        "session_close",
        "session_new_done",
        "session_closed",
        "\"pong\"",
        "takeOverStdout",
        "handleCommand",
        "extension_ui_response",
        "extension_ui_request",
        // 镜像关键陷阱锚（升级时这些串消失 = rpc-mode 行为漂移，先查 pi-rpc.md）
        "preflightResult",
        "streamingBehavior",
        "Model not found: ",
        "clearQueue",
        "pendingExtensionRequests",
        // 048-P2c ③ 陷阱锚：uiContext 返回的对象字面量里普通方法被
        // `ui.setStatus(...)` 调用时 this = ui 对象，必须锚到 `ctl`——回到
        // `emitEv(this.sid, …)` 就是 sid=undefined → 信封按 BadShape 静默丢，
        // setStatus/notify/setWidget 全灭（阻塞件走箭头函数所以照常）。
        "const ctl = this;",
        "emitEv(ctl.sid",
        // 2026-12-10 深度预热锚：协议两端形状必须齐（信封 envelope.rs 的
        // Prewarm/PrewarmDone），且必须传 noExtensions——丢了它自动发现
        // 扩展会一起装载 = 暖错清单、还触发用户禁用扩展的 factory。
        "handlePrewarm",
        "ctrl: \"prewarm_done\"",
        "noExtensions: params.noExtensions",
        // 2026-12-13 定位埋点锚：建会话分段耗时（create-phases/create）与
        // 事件循环卡顿看门狗（loop-lag）——“加载页散去历史/导航/footer 三面
        // 空白”靠这两个数字定性是装载面慢还是主循环被挤占。
        "create-phases",
        "loop-lag",
        // 慢 IO 捕获：createAgentSessionServices 里 21.5s 的异步等待无名无姓，
        // 超 5s 的 fetch/dns 打 `slow-io`（带调用栈）指名元凶。
        "slow-io",
        "prewarm-phases",
    ] {
        assert!(
            MULTIPLEX_SCRIPT.contains(needle),
            "multiplex.mjs lost `{needle}` — check docs/agents/pi-rpc.md 镜像复核清单"
        );
    }
}

/// 三段式解析：env 覆盖 → dev assets → 嵌入落盘。dev 仓内必命中 dev
/// assets 分支（CARGO_MANIFEST_DIR/assets/multiplex.mjs 在）。
#[test]
fn script_path_resolves_to_dev_assets() {
    let p = multiplex_script_path().unwrap();
    let dev = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("multiplex.mjs");
    assert_eq!(p, dev);
    assert!(p.is_file());
}

/// EnvelopeOut 各变体编码成单行 JSON 且不含裸换行。
#[test]
fn envelope_out_encodes_single_lines() {
    let outs = [
        EnvelopeOut::Cmd {
            sid: "s1".into(),
            record: Command::GetState.to_record("cmd-1"),
        },
        EnvelopeOut::SessionNew {
            sid: "s1".into(),
            params: json!({ "cwd": "D:\\tmp", "noExtensions": true }),
        },
        EnvelopeOut::SessionClose { sid: "s2".into() },
        EnvelopeOut::Ping { id: "p1".into() },
        EnvelopeOut::Shutdown,
    ];
    for out in outs {
        let line = out.encode();
        assert!(!line.contains('\n'));
        serde_json::from_str::<serde_json::Value>(&line).expect("valid json");
    }
}
