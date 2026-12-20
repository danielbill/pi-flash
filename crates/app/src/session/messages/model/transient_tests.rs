//! 瞬时错误判定与文案瘦身（429 限速降档黄字警告，2026-12-20 用户令）。
//! 模式集镜像 pi-ai utils/retry.js RETRYABLE_PROVIDER_ERROR_PATTERN。

use super::*;

fn msg(err: &str) -> Msg {
    Msg {
        stall_notice: None,
        role: Role::Assistant,
        bash: None,
        blocks: Vec::new(),
        usage: None,
        entry_id: None,
        ts: None,
        end_ts: None,
        stop_reason: Some("error".into()),
        error_message: Some(err.into()),
        custom_type: None,
        custom_display: false,
        details: None,
        model: None,
    }
}

/// 2026-12-20 现场实锤：openrouter intellect-4:free 限速的 errorMessage 原文
/// （截取主干）。必须命中瞬时 → 黄档。
#[test]
fn rate_limit_429_hits_transient() {
    let raw = r#"429: {"message":"Provider returned error","code":429,"metadata":{"raw":"prime-intellect/intellect-4:free is temporarily rate-limited upstream. Please retry shortly.","provider_name":"Amazon-Bedrock"},"provider_error_code":"rate_limited"}"#;
    let m = msg(raw);
    assert!(m.is_transient_error());
}

#[test]
fn transient_wordings_and_status_codes() {
    for s in [
        "Too many requests, slow down",
        "Model is overloaded, try again",
        "The service is temporarily unavailable",
        "Internal Server Error",
        "503 Service Unavailable",
        "upstream request failed",
        "rate-limit exceeded",
    ] {
        assert!(transient_error_text(s), "should hit: {s}");
    }
    // 状态码词边界：request id / 字节计数里的数字不得假阳性
    assert!(transient_error_text("request 500 failed"));
    assert!(!transient_error_text("id=5001"), "5001 不是独立 500");
    assert!(!transient_error_text("tokens: 5000"), "5000 内嵌 500");
}

#[test]
fn non_retryable_stays_red() {
    for s in [
        "402: {\"message\":\"Insufficient balance\"}",
        "401: unauthorized",
        "FreeUsageLimitError: quota exceeded",
        "This operation was aborted",
        "Unknown provider error",
    ] {
        assert!(
            !transient_error_text(&s.to_ascii_lowercase()),
            "must stay red: {s}"
        );
    }
    // 非错误结局（length/aborted）永不算瞬时
    let mut m = msg("429 too many requests");
    m.stop_reason = Some("length".into());
    assert!(!m.is_transient_error());
    assert!(!msg("").is_transient_error(), "无 errorMessage 不命中");
}

#[test]
fn friendly_text_extracts_metadata_raw() {
    let m = msg(
        r#"429: {"message":"Provider returned error","metadata":{"raw":"is temporarily rate-limited upstream. Please retry shortly."}}"#,
    );
    assert_eq!(
        m.friendly_error_message(),
        "is temporarily rate-limited upstream. Please retry shortly."
    );
    // 解析不出 JSON / 无 raw → 原文兜底
    assert_eq!(
        msg("plain 429 text").friendly_error_message(),
        "plain 429 text"
    );
    assert_eq!(
        msg(r#"429: {"message":"no raw here"}"#).friendly_error_message(),
        r#"429: {"message":"no raw here"}"#
    );
    assert_eq!(msg("").friendly_error_message(), "Unknown provider error");
}
