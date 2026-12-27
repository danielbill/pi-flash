//! 101 远程 APP：配对凭据（`<PF数据目录>/remote.json`）与运行开关。
//!
//! 文件形状：`{"v":0,"code":"<24 字符>","password":"<32 字符>","relay":"wss://…"}`。
//! 首次启用自动生成并落盘；已有合法字段保留不覆盖（用户手改生效），
//! 缺字段/非法才补写。凭据不进日志正文、不入仓。

use pi_link::remoting;
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub(crate) struct Pairing {
    pub code: String,
    pub password: String,
    pub relay: String,
}

/// 总开关（env）：`PI_FLASH_REMOTE=1|true|yes` 显式开启；缺省关
/// （Settings 冻结期用 env 而非设置项）。
pub(crate) fn enabled() -> bool {
    matches!(
        std::env::var("PI_FLASH_REMOTE")
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1") | Some("true") | Some("yes")
    )
}

/// 合并：从已读 JSON 里取合法字段，缺失/非法则生成补齐；返回 `(凭据, 是否有改动)`。
/// 纯函数（测试入口）。
pub(crate) fn merge_pairing(v: &mut Value) -> Result<(Pairing, bool), String> {
    if !v.is_object() {
        *v = json!({});
    }
    let mut changed = false;
    let code = match v.get("code").and_then(Value::as_str) {
        Some(c) if remoting::valid_code(c) => c.to_string(),
        _ => {
            // 18 字节 → 24 字符（relay 码下限 16）
            let c = remoting::random_token(18)?;
            v["code"] = json!(c);
            changed = true;
            c
        }
    };
    let password = match v.get("password").and_then(Value::as_str) {
        Some(p) if p.len() >= remoting::PASSWORD_MIN_LEN => p.to_string(),
        _ => {
            // 24 字节 → 32 字符
            let p = remoting::random_token(24)?;
            v["password"] = json!(p);
            changed = true;
            p
        }
    };
    let relay_in_file = match v.get("relay").and_then(Value::as_str) {
        Some(r) if r.starts_with("wss://") || r.starts_with("ws://") => r.to_string(),
        _ => {
            let r = remoting::DEFAULT_RELAY.to_string();
            v["relay"] = json!(r);
            changed = true;
            r
        }
    };
    if v.get("v").and_then(Value::as_u64) != Some(remoting::PROTO_VERSION as u64) {
        v["v"] = json!(remoting::PROTO_VERSION);
        changed = true;
    }
    let relay = std::env::var("PI_FLASH_REMOTE_RELAY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with("wss://") || s.starts_with("ws://"))
        .unwrap_or(relay_in_file);
    Ok((
        Pairing {
            code,
            password,
            relay,
        },
        changed,
    ))
}

/// 读 `<PF数据目录>/remote.json`（损坏/缺失 = 从空对象重建并落盘）。
pub(crate) fn load_or_create() -> Result<Pairing, String> {
    let file = pi_link::paths::remote_pairing_file().ok_or("拿不到 PF 数据目录")?;
    let mut v = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .unwrap_or_else(|| json!({}));
    let (pairing, changed) = merge_pairing(&mut v)?;
    if changed {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("建目录失败: {e}"))?;
        }
        std::fs::write(&file, serde_json::to_string_pretty(&v).unwrap_or_default())
            .map_err(|e| format!("写 remote.json 失败: {e}"))?;
    }
    Ok(pairing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_generates_valid_pairing() {
        let mut v = json!({});
        let (p, changed) = merge_pairing(&mut v).unwrap();
        assert!(changed);
        assert!(remoting::valid_code(&p.code), "code={}", p.code);
        assert_eq!(p.code.len(), 24);
        assert_eq!(p.password.len(), 32);
        assert_eq!(p.relay, remoting::DEFAULT_RELAY);
        assert_eq!(v["v"], json!(0));
        assert_eq!(v["code"], json!(p.code));
        assert_eq!(v["password"], json!(p.password));
    }

    #[test]
    fn merge_keeps_user_fields() {
        let mut v = json!({
            "v": 0,
            "code": "my-own-code-0123456789",
            "password": "user-chosen-password-16+",
            "relay": "ws://127.0.0.1:8791/ws"
        });
        let (p, changed) = merge_pairing(&mut v).unwrap();
        assert!(!changed);
        assert_eq!(p.code, "my-own-code-0123456789");
        assert_eq!(p.password, "user-chosen-password-16+");
        assert_eq!(p.relay, "ws://127.0.0.1:8791/ws");
    }

    #[test]
    fn merge_replaces_invalid_fields() {
        let mut v = json!({"code": "short", "password": "tiny", "relay": "http://x"});
        let (p, changed) = merge_pairing(&mut v).unwrap();
        assert!(changed);
        assert_ne!(p.code, "short");
        assert_ne!(p.password, "tiny");
        assert_eq!(p.relay, remoting::DEFAULT_RELAY);
    }
}
