//! 048 会话共享 node 子进程（P1）：sessionId 信封层。
//!
//! 设计：`docs/模块设计/048-会话共享node子进程.md` §2.2。内层 wire 形状
//! **100% 等价单会话协议**（出站 = [`Command::to_record`] 产物原样内嵌，
//! 入站内层 = [`parse_record`] 可解析的行）——P4 全量切换时 app 侧唯一
//! 变化是 pump 按 sid 分发，协议解析零改动。
//!
//! 行形状（宿主 → pi）：
//!   `{"v":1,"sid":"...","cmd":{...}}`              会话命令（含 extension_ui_response）
//!   `{"v":1,"ctrl":"session_new","sid":...,"params":{...}}`
//!   `{"v":1,"ctrl":"session_close","sid":...}`
//!   `{"v":1,"ctrl":"ping","id":...}`
//!   `{"v":1,"ctrl":"shutdown"}`
//!   `{"v":1,"ctrl":"prewarm","params":{cwd,extensions?,noExtensions?}}`
//!       深度预热（2026-12-10）：不建会话，只付进程内一次性装载成本
//! （pi → 宿主）
//!   `{"v":1,"sid":"...","ev":{...}}`              会话事件/响应
//!   `{"v":1,"ctrl":"ready"|"pong"|"session_new_done"|"session_closed"|"fatal"|"error",...}`
//!   `{"v":1,"ctrl":"prewarm_done","ok":B,"ms":N,"error"?}`
//!
//! 未知 ctrl 保留原始 Value（`CtrlOther`，Event::Unparsed 同哲学：vendor
//! 升级不静默丢）；内层未知 type 透传 `Event::Unparsed` 不报错。

use serde_json::{Value, json};

use super::{Event, parse_record};

/// 信封协议版本。入口脚本（assets/multiplex.mjs）与宿主同仓同版发布，
/// 不存在跨版本漂移；版本字段只为防御未来形状演进。
pub const ENVELOPE_VERSION: u64 = 1;

/// 宿主 → pi 的信封行。
#[derive(Debug, Clone, PartialEq)]
pub enum EnvelopeOut {
    /// 会话命令。`record` = [`Command::to_record`] 产物（内层自带命令关联
    /// id；响应按 id/command 关联，语义与单会话协议一致）。
    Cmd { sid: String, record: Value },
    /// 建会话实例。params 形状（见 assets/multiplex.mjs 头注释）：
    /// `cwd` 必填；`sessionFile`（有=resume，无=新建落盘）、`sessionDir`、
    /// `extensions`（绝对路径数组）、`noExtensions`、`tools`（数组）、
    /// `excludeTools`（数组）、`noTools`（"all"|"builtin"）、`model`
    /// （"provider/id"）、`provider`、`thinking`、`models`（scope 数组）、
    /// `unknownFlags`（成对数组 `[[名(不带 --), 值]]`，pi 侧 for-of 逐对
    /// 解构，如 `[["mcp-config", 路径]]` = --mcp-config 通道）、`env`（进程级注入，
    /// 同车冲突靠池键 env 指纹规避）、`name`。
    SessionNew { sid: String, params: Value },
    /// 关会话实例（dispose 该 AgentSession；进程留给同车其他会话）。
    SessionClose { sid: String },
    /// 探活（进程级，无 sid）。
    Ping { id: String },
    /// 深度预热（进程级，无 sid）：mux 侧跑一次 ModelRuntime 首建 + 扩展
    /// 清单首装，不建会话。params 取 session_new 的 `cwd`/`extensions`/
    /// `noExtensions` 子集（与真实会话同清单才暖到同一批模块）。
    Prewarm { params: Value },
    /// 优雅退出整进程（逐会话 dispose 后 exit 0）。
    Shutdown,
}

impl EnvelopeOut {
    /// 编码为信封 Value（`encode` 是它的字符串形式；测试直接比 Value）。
    pub fn to_value(&self) -> Value {
        match self {
            EnvelopeOut::Cmd { sid, record } => json!({
                "v": ENVELOPE_VERSION,
                "sid": sid,
                "cmd": record,
            }),
            EnvelopeOut::SessionNew { sid, params } => json!({
                "v": ENVELOPE_VERSION,
                "ctrl": "session_new",
                "sid": sid,
                "params": params,
            }),
            EnvelopeOut::SessionClose { sid } => json!({
                "v": ENVELOPE_VERSION,
                "ctrl": "session_close",
                "sid": sid,
            }),
            EnvelopeOut::Ping { id } => json!({
                "v": ENVELOPE_VERSION,
                "ctrl": "ping",
                "id": id,
            }),
            EnvelopeOut::Prewarm { params } => json!({
                "v": ENVELOPE_VERSION,
                "ctrl": "prewarm",
                "params": params,
            }),
            EnvelopeOut::Shutdown => json!({
                "v": ENVELOPE_VERSION,
                "ctrl": "shutdown",
            }),
        }
    }

    /// 编码为 JSONL 行。
    pub fn encode(&self) -> String {
        self.to_value().to_string()
    }
}

/// pi → 宿主的信封行（[`decode_line`] 产物）。
#[derive(Debug, Clone, PartialEq)]
pub enum EnvelopeIn {
    /// 会话事件/响应。内层与单会话协议同源（含 `Event::Unparsed` 透传：
    /// vendor 升级新增事件先以 Unparsed 落地留痕，不静默丢）。
    Ev { sid: String, event: Event },
    /// 入口就绪（spawn 后第一条；pid 供诊断对账）。
    Ready { pid: Option<u64> },
    /// ping 应答。
    Pong { id: Option<String> },
    /// 深度预热回执（成功失败都回；`ms` = mux 侧实测耗时）。
    PrewarmDone {
        ok: bool,
        error: Option<String>,
        ms: Option<u64>,
    },
    /// session_new 完成（成功失败都回；done 前该 sid 的一切 ev 不可信）。
    SessionNewDone {
        sid: String,
        ok: bool,
        error: Option<String>,
    },
    /// session_close 完成。
    SessionClosed {
        sid: String,
        ok: bool,
        error: Option<String>,
    },
    /// 进程级致命（多在退出前最后一条；stderr tail 同步看）。
    Fatal { error: Option<String> },
    /// 未识别的 ctrl 行（保留原始 Value 留痕）。
    CtrlOther(Value),
}

/// 解码失败原因。`BadShape` 携带原始 Value 供 wire log 留痕。
#[derive(Debug, Clone, PartialEq)]
pub enum EnvelopeError {
    /// 非 JSON 行（ANSI 标题序列等噪声——单会话管线静默丢，同口径）。
    NotJson,
    /// JSON 但不是信封形状：缺 `v` / `v≠1` / 无 `sid`+`ev` 也无 `ctrl` /
    /// `sid` 非字符串。
    BadShape(Value),
}

/// 解析 pi → 宿主的一行信封。
pub fn decode_line(line: &str) -> Result<EnvelopeIn, EnvelopeError> {
    // NOT serde_json::from_str：内层 get_tree 等深嵌套行由 parse_record
    // 内部用深栈解析器处理；这里先用同一宽容解析器解外层。
    let v = crate::json::parse_value(line).map_err(|_| EnvelopeError::NotJson)?;
    let map = v
        .as_object()
        .ok_or_else(|| EnvelopeError::BadShape(v.clone()))?;
    if map.get("v").and_then(Value::as_u64) != Some(ENVELOPE_VERSION) {
        return Err(EnvelopeError::BadShape(v));
    }
    if map.contains_key("ev") {
        let Some(sid) = map.get("sid").and_then(Value::as_str) else {
            return Err(EnvelopeError::BadShape(v));
        };
        let sid = sid.to_string();
        // 摘走 ev 子树（move 进 parse_record，避免大会话行 clone 两份——
        // 同 wire.rs parse_record 的所有权口径）
        let mut v = v;
        let ev = v
            .as_object_mut()
            .and_then(|m| m.remove("ev"))
            .unwrap_or(Value::Null);
        // 非法形状已在上面的 contains_key + sid 校验拦住；这里 ev 摘出后
        // 交给 typed 层——未知 type 是合法 Unparsed，不报错
        return Ok(EnvelopeIn::Ev {
            sid,
            event: parse_record(ev),
        });
    }
    let Some(ctrl) = map.get("ctrl").and_then(Value::as_str) else {
        return Err(EnvelopeError::BadShape(v));
    };
    let s = |k: &str| map.get(k).and_then(Value::as_str).map(str::to_string);
    match ctrl {
        "ready" => Ok(EnvelopeIn::Ready {
            pid: map.get("pid").and_then(Value::as_u64),
        }),
        "pong" => Ok(EnvelopeIn::Pong { id: s("id") }),
        "prewarm_done" => Ok(EnvelopeIn::PrewarmDone {
            ok: map.get("ok").and_then(Value::as_bool).unwrap_or(false),
            error: s("error"),
            ms: map.get("ms").and_then(Value::as_u64),
        }),
        "session_new_done" | "session_closed" => {
            let Some(sid) = s("sid") else {
                return Err(EnvelopeError::BadShape(v));
            };
            let ok = map.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let error = s("error");
            if ctrl == "session_new_done" {
                Ok(EnvelopeIn::SessionNewDone { sid, ok, error })
            } else {
                Ok(EnvelopeIn::SessionClosed { sid, ok, error })
            }
        }
        "fatal" => Ok(EnvelopeIn::Fatal { error: s("error") }),
        _ => Ok(EnvelopeIn::CtrlOther(v)),
    }
}
