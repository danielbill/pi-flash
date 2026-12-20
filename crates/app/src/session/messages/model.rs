//! 消息模型层：Role/Msg/MsgMeta 类型、toolResult 合并、tail 窗口解码
//! （msgs_from_tail）与元数据计算。纯数据 + 纯函数，无渲染。

use crate::session::runtime::{SubagentCall, classify_block};
use pi_link::protocol::{Block, Usage, content_blocks};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Role {
    User,
    Assistant,
    /// pi CustomMessage (compaction summary, extension messages,
    /// branch summaries) — v56-6 renders the card; skipped until then
    Custom,
    /// 用户 `!` / `!!` 发起的 shell 命令执行（pi `role:"bashExecution"`）。
    /// 独立角色而非 assistant 消息：不进轮分组、不计 nav 统计；pi 侧它
    /// 由 convertToLlm 在下一次 prompt 时折叠为 user 文本
    Bash,
}

/// 一条 shell 命令执行（Msg.bash；pi BashExecutionMessage 同名字段）。
/// 流式阶段 output 逐步追加（bash_execution_update），final 由 bash response
/// 回填（exit_code/cancelled/truncated/full_output_path）。
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct BashInfo {
    pub(crate) command: String,
    pub(crate) output: String,
    pub(crate) exit_code: Option<i64>,
    pub(crate) cancelled: bool,
    pub(crate) truncated: bool,
    pub(crate) full_output_path: Option<String>,
    /// `!!` 前缀：会话有记录、模型看不到（pi excludeFromContext）
    pub(crate) excluded: bool,
    /// true = 乐观插入的执行中卡片（response 回填后翻 false）
    pub(crate) running: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct UsageLine {
    pub(crate) input: u64,
    pub(crate) output: u64,
    pub(crate) cache_read: u64,
    pub(crate) cache_write: u64,
    pub(crate) cost: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Msg {
    pub(crate) role: Role,
    pub(crate) blocks: Vec<Block>,
    pub(crate) usage: Option<UsageLine>,
    /// session entry id for user messages (fork anchor), filled from get_entries
    pub(crate) entry_id: Option<String>,
    /// wall-clock stamp, epoch ms (032 发送时间/回复时间): user = send time,
    /// assistant = generation end; from pi message payloads / session entries
    pub(crate) ts: Option<i64>,
    /// completion stamp (回复用时 anchor): pi's message-object timestamp is
    /// the START of generation (≈ the user's send time — real files show a
    /// ~300ms delta), so duration needs the entry write-time (tails) or the
    /// MessageEnd arrival (live). None in get_messages snapshots.
    pub(crate) end_ts: Option<i64>,
    /// AssistantMessage.stopReason (v56 error/length alert boxes)
    pub(crate) stop_reason: Option<String>,
    /// AssistantMessage.errorMessage — set when stop_reason == "error"
    pub(crate) error_message: Option<String>,
    /// CustomMessage.customType (None for user/assistant)
    pub(crate) custom_type: Option<String>,
    /// CustomMessage.display — false = hidden extension payload
    pub(crate) custom_display: bool,
    /// CustomMessage.details (compaction: tokensBefore/firstKeptEntryId)
    pub(crate) details: Option<serde_json::Value>,
    /// AssistantMessage.model — per-message label (pi-web getModelDisplayName
    /// source); None on live-streamed messages until MessageEnd
    pub(crate) model: Option<String>,
    /// Role::Bash 专属（其余角色恒 None）
    pub(crate) bash: Option<BashInfo>,
    /// 流看门狗留痕（2026-12-16 用户令）：看门狗 abort 的轮由 runtime 在
    /// AgentSettled 时写入提示文案——渲染层对 abort 类错误天然静音（人工
    /// ESC 是正常操作），只有看门狗打的标才显黄字框。live 独有：磁盘
    /// 重放时恒 None（transcript 无法区分人工 ESC 与看门狗）。
    pub(crate) stall_notice: Option<String>,
}

/// 最后一次真实请求的 prompt 口径（provider 上报的事实数据）：倒序取第
/// 一条有效 assistant 消息，`input + cache_read + cache_write` 三者和 =
/// 该请求实际发送的上下文（pi `calculateContextTokens` 同款口径减 output，
/// input 不含缓存部分）。有效性规则与 pi `getAssistantUsage` 一致：跳过
/// aborted/error 与全零 usage。树投影口径（stats.context_tokens）在后台
/// 折叠（插件 003 请求改写层剔除原文）后不回落——本函数给出与请求真实
/// 大小对齐的数据源，不依赖任何插件、零估算。
/// 倒找途中先撞到 compaction 卡则截停返回 None（bd pi-flash-sdja）：卡
/// 之前的 assistant usage 全是压缩前口径——内核 getContextUsage 同款判定
/// （压缩后没有新 LLM 响应前 usage 不可信），顶着旧值会让面板一直显示
/// 压缩前大小，直到下一轮请求才跳变（活体：压缩后仍显示 134K）。None
/// 由调用方回落压缩后近似估算。
pub(crate) fn last_actual_context_tokens(messages: &[Msg]) -> Option<u64> {
    for m in messages.iter().rev() {
        if m.role == Role::Custom && m.custom_type.as_deref() == Some("compaction") {
            return None;
        }
        if m.role != Role::Assistant {
            continue;
        }
        if matches!(m.stop_reason.as_deref(), Some("aborted" | "error")) {
            continue;
        }
        let tokens = m
            .usage
            .as_ref()
            .map(|u| u.input + u.cache_read + u.cache_write)
            .filter(|&t| t > 0);
        if tokens.is_some() {
            return tokens;
        }
    }
    None
}

/// 上下文显示口径链（三轮战役定稿，bd pi-flash-sdja）——纯函数便于测试：
/// ① actual——provider 实测；② 内核压缩完成估算 estimatedTokensAfter
/// （与压缩 toast 同源同数，压缩后无新响应期间显它）；③ stats 树投影
/// （无响应新会话，第二轮原行为）。数字直接引用不加 ≈（用户定稿：
/// 内核报数 toast 都不标，面板不自作聪明）。
pub(crate) fn display_chain(
    actual: Option<u64>,
    post_compact: Option<u64>,
    stats_tokens: Option<u64>,
) -> Option<u64> {
    actual.or(post_compact).or(stats_tokens)
}

/// Per-message display metadata computed by the list owner (needs whole-list
/// lookarounds): pi-web showTimestamp rule + the turn's user stamp for
/// 回复用时.
#[derive(Clone, Copy, Default)]
pub(crate) struct MsgMeta {
    pub(crate) show_ts: bool,
    pub(crate) turn_user_ts: Option<i64>,
}

/// Decoded image payload from a toolResult content array (v56-0 c3).
pub(crate) fn result_payload(blocks: &[Block]) -> (String, Vec<pi_link::protocol::ImageData>) {
    use pi_link::protocol::ImageData;
    let mut text = String::new();
    let mut images = Vec::new();
    for b in blocks {
        match b {
            Block::Text { text: t, .. } => text.push_str(t),
            Block::Image { mime, data, .. } => images.push(ImageData {
                mime: mime.clone(),
                data: data.clone(),
            }),
            _ => {}
        }
    }
    (text.trim_end().to_string(), images)
}

/// 派发调用（`agent` / `subagent` 的 spawn、resume）的 details 是否已到终态。
///
/// 前台派发（`delivery: result`）的终态**只在** toolResult 的 details 里：
/// `stop_reason`（completed / max_turns / aborted）或 `error_code`（派发失败）。
/// 后台派发的 ack 形如 `{child_id, status: "started", delivery: "parent"}`，
/// 终态另走 completion 消息 / `subagent-settled` 条目——ack 不能算「结果已到」，
/// 否则卡片会在两个通道之间闪一下红色「执行异常」。
fn agent_details_terminal(d: Option<&serde_json::Value>) -> bool {
    let Some(d) = d else { return false };
    d.get("stop_reason").is_some()
        || d.get("error_code").is_some()
        || matches!(
            d.get("status").and_then(|v| v.as_str()),
            Some("failed" | "completed" | "done" | "aborted" | "error")
        )
}

/// Merge a toolResult payload into the paired ToolCall of `msg` (must be the
/// last assistant message). Correlates by toolCallId; blind-fallback to the
/// last call keeps old snapshots without ids working.
pub(crate) fn merge_tool_result(
    msg: &mut Msg,
    tool_call_id: Option<&str>,
    is_error: bool,
    text: &str,
    images: Vec<pi_link::protocol::ImageData>,
    details: Option<serde_json::Value>,
    result_ts: Option<i64>,
) {
    if msg.role != Role::Assistant {
        return;
    }
    // two-pass by index: rposition's immutable borrow ends before get_mut
    let ix = msg
        .blocks
        .iter()
        .rposition(|b| matches!(b, Block::ToolCall { id, .. } if tool_call_id == Some(id.as_str())))
        .or_else(|| {
            msg.blocks
                .iter()
                .rposition(|b| matches!(b, Block::ToolCall { .. }))
        });
    // pi-web {n}s duration = result arrival − message start (rounded s)
    let duration_s = match (result_ts, msg.ts) {
        (Some(r), Some(start)) => Some(((r - start).max(0)) / 1000),
        _ => None,
    };
    if let Some(ix) = ix {
        if let Some(Block::ToolCall {
            name,
            args,
            result,
            is_error: err,
            images: imgs,
            duration_s: dur,
            details: det,
            result_arrived,
            ..
        }) = msg.blocks.get_mut(ix)
        {
            result.push_str(text);
            *err = is_error;
            imgs.extend(images);
            *det = details;
            *dur = duration_s;
            // 结果到达 = 卡片离开「运行中」（2026-11-08 用户报障：前台子代理
            // 完成/轮次用尽后卡片永远转圈、点阵却已上色——因为点阵读 details、
            // 卡片读本标记，而后台通道之外的 toolResult 从来没人置它）。
            // 派发卡只认 details 契约（或错误）；其余工具（含 `subagent` 的
            // 控制动作）的结果即终态。
            if !*result_arrived
                && (is_error
                    || classify_block(name, args) != Some(SubagentCall::Dispatch)
                    || agent_details_terminal(det.as_ref()))
            {
                *result_arrived = true;
            }
        }
    }
}

/// Merge a tool_execution_update partial into the paired ToolCall of `msg`
/// （044-0 B3②：委派被拒的失败 details 即时上卡，不等整轮 toolResult）。
/// 只替换 details、不动 result/result_arrived——正文仍走 toolResult 主通道，
/// 终态 details 由 merge_tool_result 覆盖。按 id 精确匹配，匹配不到就丢弃
/// （update 不做盲回退：写错块比丢一条分片糟）。
pub(crate) fn merge_tool_update(msg: &mut Msg, tool_call_id: &str, details: serde_json::Value) {
    if msg.role != Role::Assistant {
        return;
    }
    if let Some(ix) = msg
        .blocks
        .iter()
        .rposition(|b| matches!(b, Block::ToolCall { id, .. } if id == tool_call_id))
    {
        // 控制调用（list / send_message / interrupt）没有 running 态：details
        // 一并留给 toolResult 主通道，不在此提前上卡。
        let is_dispatch = matches!(
            msg.blocks.get(ix),
            Some(Block::ToolCall { name, args, .. })
                if classify_block(name, args) == Some(SubagentCall::Dispatch)
        );
        if is_dispatch {
            if let Some(Block::ToolCall { details: det, .. }) = msg.blocks.get_mut(ix) {
                *det = Some(details);
            }
        }
    }
}

/// 044-0 B4：子代理终态来源归一——completion custom 消息与 settled 自定义
/// 条目（扩展 `SETTLED_ENTRY_TYPE`）都带同一套扁平 details（childId /
/// stopReason / errorCode? / session_file? / durationMs?）；这里折成「卡片
/// details 的终态合并键」。返回 `(child_id, 终态字段)`。
///
/// `durationMs`（扩展实测的子代理真实运行时长）特殊：不进卡片 details，
/// 由 [`apply_child_settled`] 分流写进**块的** `duration_s`——后台派发的
/// toolResult 只是 ack（几秒即达），`merge_tool_result` 按它算出的块时长
/// 是 ack 延迟不是运行时长；快照重建（reset_and_seed）读块 `duration_s`
/// 兜底显面板「运行时长」，2026-12-07 报障：重启后完成行全显 6~9s。
pub(crate) fn settled_patch_fields(
    details: &serde_json::Value,
) -> Option<(String, serde_json::Value)> {
    let child_id = details.get("childId").and_then(|v| v.as_str())?;
    let stop = details.get("stopReason").and_then(|v| v.as_str())?;
    let mut merged = serde_json::Map::new();
    merged.insert("status".into(), stop.into());
    merged.insert("stop_reason".into(), stop.into());
    if let Some(v) = details.get("errorCode") {
        merged.insert("error_code".into(), v.clone());
    }
    if let Some(v) = details.get("session_file") {
        merged.insert("session_file".into(), v.clone());
    }
    if let Some(v) = details
        .get("durationMs")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
    {
        merged.insert("duration_ms".into(), v.into());
    }
    Some((child_id.to_string(), serde_json::Value::Object(merged)))
}

/// 把终态字段并入 `details.child_id` 匹配的派发 ToolCall 并置
/// `result_arrived`——卡片从「运行中」即刻切到任务完成/执行异常。整表扫描：
/// 一次结算只发生一次，数百条消息也是微秒级（无需 panel 索引）。幂等：
/// 重复应用值相同返回 false（调用方据此决定是否 notify）。
pub(crate) fn apply_child_settled(
    msgs: &mut [Msg],
    child_id: &str,
    fields: &serde_json::Value,
) -> bool {
    let mut changed = false;
    for m in msgs.iter_mut() {
        for b in m.blocks.iter_mut() {
            let Block::ToolCall {
                name,
                args,
                details: Some(serde_json::Value::Object(cur)),
                ..
            } = b
            else {
                continue;
            };
            // 只认派发卡：send_message / interrupt 的 details 也带 child_id
            // （它作用的那个子代理），不能被当成派发卡折终态。
            if classify_block(name, args) != Some(SubagentCall::Dispatch)
                || cur.get("child_id").and_then(|v| v.as_str()) != Some(child_id)
            {
                continue;
            }
            changed |= patch_agent_block(b, fields, None);
        }
    }
    changed
}

/// 单个派发卡块折终态字段（[`apply_child_settled`] 事件路径与装载匹配
/// 共用）。`duration_ms` 不进 details：换算秒写块 duration_s（后台派发的
/// 块时长原是 ack 延迟，快照重建的面板行靠它兜底——见
/// [`settled_patch_fields`] 注）；`durationMs` 缺失（旧扩展）时用
/// `fallback_s`（settle − 派发，装载路径计算）兜底。其余字段照常折进
/// details。幂等：值相同零变更。
fn patch_agent_block(
    block: &mut Block,
    fields: &serde_json::Value,
    fallback_s: Option<i64>,
) -> bool {
    let Block::ToolCall {
        details: slot,
        result_arrived,
        duration_s: dur,
        ..
    } = block
    else {
        return false;
    };
    let serde_json::Value::Object(fields) = fields else {
        return false;
    };
    let mut changed = false;
    let d = match fields.get("duration_ms").and_then(|v| v.as_i64()) {
        Some(ms) => Some(ms.max(0) / 1000),
        None => fallback_s,
    };
    if let Some(d) = d {
        if *dur != Some(d) {
            *dur = Some(d);
            changed = true;
        }
    }
    let map = slot.get_or_insert_with(|| serde_json::Value::Object(Default::default()));
    if let serde_json::Value::Object(map) = map {
        for (k, v) in fields {
            if k == "duration_ms" {
                continue;
            }
            if map.get(k) != Some(v) {
                map.insert(k.clone(), v.clone());
                changed = true;
            }
        }
    }
    if !*result_arrived {
        *result_arrived = true;
        changed = true;
    }
    changed
}

/// 一并归一磁盘上全部 `subagent-completion` 终态（装载 / 即到即用）。
///
/// 设计判据（2026-11-08 用户定夺）：**一个子会话只有一个状态**——终态在
/// 消息流里只此一份（派发卡 details 落盘永远停在 started），所以进内存时
/// 一次性折进卡片，渲染层（卡片 spinner、导航第三行点）看到的从来是同一
/// 个状态，不存在「先运行中、后补终态」的两段式画面。幂等：重复应用零
/// 变更、零 notify。
///
/// 只认 `customType == subagent-completion`；`settled` 自定义条目走
/// [`apply_child_settled`] 的事件路径，不在此重复（两者字段可重叠）。
///
/// childId 每轮从 sub-1 重新编号，同 childId 的历史派发卡可有多张——
/// 每条 completion 按「同 childId、未被认领、可判定时间时块消息 ts ≤
/// settle ts、取最近派发」贪心认领一张（2026-12-07 老数据兜底时一并修：
/// 此前按 cid 全量覆盖，多轮 sub-1 会互相污染）。settle ts 取 completion
/// 消息自身 Msg.ts（快照投影 epoch ms）；`durationMs` 缺失（旧扩展）时
/// 以 settle − 派发兜底块时长（含 pre-call 轻微高估，量级正确）。
pub(crate) fn apply_completion_messages(msgs: &mut [Msg]) -> bool {
    // (settle_ts, cid, fields) 按消息序 = settle 升序
    let patches: Vec<(Option<i64>, String, serde_json::Value)> = msgs
        .iter()
        .filter(|m| m.role == Role::Custom && m.custom_type.as_deref() == Some(COMPLETION_CUSTOM))
        .filter_map(|m| {
            m.details
                .as_ref()
                .and_then(settled_patch_fields)
                .map(|(cid, fields)| (m.ts, cid, fields))
        })
        .collect();
    if patches.is_empty() {
        return false;
    }
    // 派发卡索引：(child_id, 所在消息 ts, 消耗标记)，位置隐含在序里
    let mut slots: Vec<(String, Option<i64>, bool)> = Vec::new();
    let mut locs: Vec<(usize, usize)> = Vec::new();
    for (ix, m) in msgs.iter().enumerate() {
        for (bix, b) in m.blocks.iter().enumerate() {
            if let Block::ToolCall {
                name,
                args,
                details: Some(d),
                ..
            } = b
            {
                if classify_block(name, args) == Some(SubagentCall::Dispatch) {
                    if let Some(cid) = d.get("child_id").and_then(|v| v.as_str()) {
                        slots.push((cid.to_string(), m.ts, false));
                        locs.push((ix, bix));
                    }
                }
            }
        }
    }
    let mut changed = false;
    for (settle_ts, cid, fields) in &patches {
        let mut best: Option<usize> = None;
        let mut best_ts = i64::MIN;
        for (si, (scid, msg_ts, taken)) in slots.iter().enumerate() {
            if *taken || scid != cid {
                continue;
            }
            if let (Some(mts), Some(sts)) = (msg_ts, settle_ts) {
                if mts > sts {
                    continue; // 派发在 settle 之后——不是这条 completion 的卡
                }
            }
            let t = msg_ts.unwrap_or(i64::MIN);
            if best.is_none() || t > best_ts {
                best = Some(si);
                best_ts = t;
            }
        }
        let Some(si) = best else {
            continue;
        };
        slots[si].2 = true;
        let fallback_s = match (settle_ts, slots[si].1) {
            (Some(sts), Some(mts)) => Some((sts - mts).max(0) / 1000),
            _ => None,
        };
        let (mix, bix) = locs[si];
        changed |= patch_agent_block(&mut msgs[mix].blocks[bix], fields, fallback_s);
    }
    changed
}

/// 子代理终态 custom 消息类型（扩展 completion.ts 落盘）。
pub(crate) const COMPLETION_CUSTOM: &str = "subagent-completion";

/// 后台任务终态 custom 消息类型（pf-taskrunner 落盘，模型可见、UI 不渲染）。
pub(crate) const TASK_COMPLETION_CUSTOM: &str = "task-completion";

/// 运行中任务状态消息类型（095-2，pf-taskrunner 变更驱动注入，同上：
/// 模型可见、UI 不渲染——集合变化一条 display:false 小消息，不折叠暗卡）。
pub(crate) const RUNNING_TASKS_CUSTOM: &str = "pf-running-tasks";

/// 只给 agent 的 custom 消息（终态通知 + 状态消息），不在 PF transcript
/// 里出现（用户定调：不要卡片；人的通知走 `ctx.ui.notify` toast，任务的
/// 人的视图是 fn bar/聚合面板——与 subagent 同一条扩展消息通道）。
pub(crate) fn is_agent_only_custom(custom_type: Option<&str>) -> bool {
    custom_type == Some(TASK_COMPLETION_CUSTOM) || custom_type == Some(RUNNING_TASKS_CUSTOM)
}

/// 瞬时错误文本判定（[`Msg::is_transient_error`] 的真身，独立成函数便于
/// 测试）。匹配主干子集：常见措辞 + 状态码词边界（镜像 retry.js 的
/// `(?<![a-z0-9])(?:429|500|...)(?![a-z0-9])`）。
fn transient_error_text(m: &str) -> bool {
    let m = m.to_ascii_lowercase();
    const SUBS: &[&str] = &[
        "overloaded",
        "server_busy",
        "servers are currently busy",
        "currently experiencing high demand",
        "model is at capacity",
        "admission ceiling",
        "too many requests",
        "throttling error:",
        "rate increased too quickly",
        "temporarily unavailable",
        "unable to forward upstream",
        "upstream_stream_read_error",
        "upstream_error",
        "stream was interrupted",
        "http/2 stream failed",
        "provider returned error",
        "provider returned an error",
        "\"type\": \"api_error\"",
        "\"type\":\"api_error\"",
    ];
    // pi 正则 .? 容错（rate.?limit / server.?error / internal.?error /
    // upstream.?request.?failed）→ 穷举四形
    const FLEX: &[&[&str]] = &[
        &["rate", "limit"],
        &["server", "error"],
        &["internal", "error"],
        &["upstream", "request", "failed"],
    ];
    if SUBS.iter().any(|s| m.contains(s)) {
        return true;
    }
    for parts in FLEX {
        let joined = parts.concat();
        let hyphen = parts.join("-");
        let under = parts.join("_");
        let spaced = parts.join(" ");
        if m.contains(&joined) || m.contains(&hyphen) || m.contains(&under) || m.contains(&spaced) {
            return true;
        }
    }
    ["429", "500", "502", "503", "504", "520", "524", "525"]
        .iter()
        .any(|c| code_word_at(&m, c))
}

/// `code` 是否以独立词身出现在 m 中（两侧非 ASCII 字母数字，镜像 pi
/// 状态码正则的 lookaround；排除 request id/字节计数里的假阳性）。
fn code_word_at(m: &str, code: &str) -> bool {
    let b = m.as_bytes();
    let mut start = 0;
    while let Some(i) = m[start..].find(code) {
        let s = start + i;
        let e = s + code.len();
        let ok_prev = s == 0 || !b[s - 1].is_ascii_alphanumeric();
        let ok_next = e == b.len() || !b[e].is_ascii_alphanumeric();
        if ok_prev && ok_next {
            return true;
        }
        start = e;
    }
    false
}

impl Msg {
    /// 031-1：pi 在「工具执行中被打断」（宿主 Abort/取消）时会把整轮标成
    /// stopReason=="error" + errorMessage="This operation was aborted"——
    /// 这是**内部中断**（用户取消），不是外部错误。按 aborted 口径显示：
    /// 黄点、无红框。真机实锤于计划模式否决（Abort 通道）。
    pub(crate) fn is_abort_error(&self) -> bool {
        self.stop_reason.as_deref() == Some("error")
            && self
                .error_message
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().contains("abort"))
    }

    /// 可重试/瞬时失败（429 限速、5xx、过载、上游断流…）：错误框降档为
    /// 黄字警告。用户定调（2026-12-20）：限速不是错误是提示——pi 本来就
    /// 会对这类错误自动重试（退避倒计时黄字），只是耗尽后的终局框不该
    /// 再红。镜像 pi-ai utils/retry.js RETRYABLE_PROVIDER_ERROR_PATTERN
    /// 主干子集（正则 .? 穷举四形、状态码词边界近似）；不可重试类
    /// （402 余额、401 鉴权、FreeUsageLimitError 等）不命中，保持红档。
    pub(crate) fn is_transient_error(&self) -> bool {
        self.stop_reason.as_deref() == Some("error")
            && self
                .error_message
                .as_deref()
                .is_some_and(transient_error_text)
    }

    /// 瞬时错误框文案瘦身：`429: {json}` 形态抽出 metadata.raw（pi-ai
    /// 拼装的 provider 原话，人话）；解析不出保持原文。
    pub(crate) fn friendly_error_message(&self) -> String {
        let fallback = "Unknown provider error";
        let Some(m) = self.error_message.as_deref().map(str::trim) else {
            return fallback.into();
        };
        if m.is_empty() {
            return fallback.into();
        }
        let Some(js) = m.find('{') else {
            return m.to_string();
        };
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&m[js..]) {
            if let Some(raw) = v["metadata"]["raw"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return raw.to_string();
            }
        }
        m.to_string()
    }

    /// 返回 Cow：单文本块（绝大多数用户消息）零拷贝借用。每帧每个可见
    /// 用户行都要调（气泡 markdown/技能折叠判定），长粘贴消息的全量 String
    /// 拷贝是白付的打字延迟。
    pub(crate) fn plain_text(&self) -> std::borrow::Cow<'_, str> {
        match self.blocks.as_slice() {
            [Block::Text { text, .. }] => std::borrow::Cow::Borrowed(text.as_str()),
            blocks => {
                let joined = blocks
                    .iter()
                    .map(|b| match b {
                        Block::Text { text, .. } => text.as_str(),
                        _ => "",
                    })
                    .collect::<Vec<_>>()
                    .join("");
                std::borrow::Cow::Owned(joined)
            }
        }
    }

    /// 文本总字节数（Text 块长度和）：回显去重的廉价预筛——先比长度再
    /// 全量 plain_text，避免在几百条消息上逐条全量拼 String（大粘贴会话
    /// 里这是发送路径上秒级的主线程冻结源）。
    pub(crate) fn text_len(&self) -> usize {
        self.blocks
            .iter()
            .map(|b| match b {
                Block::Text { text, .. } => text.len(),
                _ => 0,
            })
            .sum()
    }

    /// 文本前缀（导航面板摘要专用）：拼够 max_chars 个字符即停，避免为
    /// 截断摘要把整条长回复全量拼接一遍（nav 每帧都取，长程任务会话里
    /// 全量 join 的成本随回复长度线性涨）。换行拍平成空格：摘要靠
    /// line_clamp(3) 限三行，而 gpui line_clamp 只限软换行，硬 \n 会
    /// 绕过钳制（slash 菜单 desc 同款处理）
    pub(crate) fn plain_text_prefix(&self, max_chars: usize) -> String {
        let mut out = String::new();
        let mut taken = 0usize;
        for b in &self.blocks {
            if let Block::Text { text, .. } = b {
                for ch in text.chars() {
                    if taken >= max_chars {
                        return out;
                    }
                    out.push(if ch == '\n' || ch == '\r' { ' ' } else { ch });
                    taken += 1;
                }
            }
        }
        out
    }
}

/// Per-message display metadata (pi-web ChatWindow renderMessage parity):
/// assistant rows show the reply-time meta only on the last one of an
/// exchange (no later assistant before the next user); every row's
/// 回复用时 anchor is the nearest prior user stamp.
pub(crate) fn compute_meta(messages: &[Msg], ix: usize) -> MsgMeta {
    let mut meta = MsgMeta::default();
    let Some(m) = messages.get(ix) else {
        return meta;
    };
    meta.show_ts = if m.role == Role::User {
        true
    } else {
        messages[ix + 1..]
            .iter()
            .all(|later| later.role != Role::Assistant)
    };
    for prev in messages[..ix].iter().rev() {
        if prev.role == Role::User {
            meta.turn_user_ts = prev.ts;
            break;
        }
    }
    meta
}

/// Convert raw session-file tail entries (`{"type":"message","message":{…}}`,
/// as produced by `pi_link::sessions::read_tail_messages`) into renderable
/// `Msg`s. Mirrors `Chat::ingest_message` semantics exactly: user/assistant
/// push, toolResult merges into the last assistant's tool call, other roles
/// skipped. Timestamps: the message object's epoch-ms `timestamp`, falling
/// back to the entry's ISO `timestamp` (032 发送时间).
/// pi 冷启动横幅（「🔌 MCP: 1 server enabled」）：进程每次冷启动都会作为
/// **独立 assistant 消息**发进会话流并落盘，渲染成聊天气泡毫无意义
/// （2026-10-25 定夺：识别口径收紧——「含 mcp: 且 enabled 结尾」，
/// 避免误杀真在聊 MCP 的长回复）。
pub(crate) fn is_mcp_banner(s: &str) -> bool {
    let low = s.trim().to_lowercase();
    low.contains("mcp:") && low.ends_with("enabled")
}

/// assistant 消息是否纯横幅（所有非空 text 块都是横幅、且无别的块型）。
pub(crate) fn msg_is_mcp_banner(m: &Msg) -> bool {
    let mut saw_text = false;
    for b in &m.blocks {
        match b {
            Block::Text { text, .. } if !text.trim().is_empty() => {
                if !is_mcp_banner(text) {
                    return false;
                }
                saw_text = true;
            }
            Block::Text { .. } => {}
            _ => return false,
        }
    }
    saw_text
}

/// 定制消息面板行数据（095-2 拦截器口径，2026-12-12）：面板显示的不是
/// 会话落盘流水，而是 **agent 实际看到的上下文快照** —— leaf 链上会被
/// `convertToLlm` 送进 LLM 请求的三类非标消息（pi messages.js）：
/// `custom` / `compactionSummary` / `branchSummary`。由三臂（live 事件 /
/// get_messages 快照 / 磁盘回灌）在各自滤除点**之前**拦截铸条目，滤除
/// 只管 transcript 渲染，面板必须含 internal（pf-plan-context）/agent-only
/// （pf-running-tasks / task-completion）这些模型真收到的消息。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CustomMsgRec {
    /// epoch ms（pi message timestamp）；None = 无时间戳
    pub ts: Option<i64>,
    /// customType；compactionSummary → "compaction"、branchSummary →
    /// "branch_summary"（磁盘信封同款命名，两臂口径归一）
    pub custom_type: String,
    /// display:false = 仅模型（不进用户聊天视图，但模型收到了）
    pub display: bool,
    /// 正文全文（string content 直取；块数组取全部 text 块拼接）
    pub content: String,
}

/// JSON 形态铸面板条目（快照/回灌臂）：内层 message 引用，收三类 role；
/// 其余 None。compactionSummary/branchSummary 无 customType/display 字段，
/// 按磁盘信封命名补齐（custom_type/display=true）。
pub(crate) fn custom_msg_rec_from_json(m: &serde_json::Value) -> Option<CustomMsgRec> {
    let (ty, content) = match m["role"].as_str()? {
        "custom" => (
            m["customType"].as_str().unwrap_or("").to_string(),
            custom_content_text(&m["content"]),
        ),
        "compactionSummary" => (
            "compaction".to_string(),
            m["summary"].as_str().unwrap_or("").to_string(),
        ),
        "branchSummary" => (
            "branch_summary".to_string(),
            m["summary"].as_str().unwrap_or("").to_string(),
        ),
        _ => return None,
    };
    Some(CustomMsgRec {
        ts: m["timestamp"].as_i64(),
        custom_type: ty,
        display: m["display"].as_bool().unwrap_or(true),
        content,
    })
}

/// live 臂铸面板条目（事件参数是解析后的零散字段，无 raw JSON）：
/// 仅 role=="custom"（compactionSummary/branchSummary 是快照/回灌专属
/// 形态，live 事件若到达由调用方按 None 归属处理）。
pub(crate) fn custom_msg_rec_from_parts(
    ts: Option<i64>,
    custom_type: Option<&str>,
    display: bool,
    blocks: &[Block],
) -> CustomMsgRec {
    let text = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");
    CustomMsgRec {
        ts,
        custom_type: custom_type.unwrap_or("").to_string(),
        display,
        content: text,
    }
}

/// 面板口径 = **模型当前上下文快照**（2026-12-12 用户定调：对齐 agent、
/// 供 debug，不是历史）：状态类注入各恒单条最新，**content 为空的空壳 =
/// 清除信号**（扩展在状态消失时发：任务集合 N→0、计划模式关闭），收到
/// 即从面板撤下。`task-completion` 列在末尾：完成通知也是模型收到的，
/// 恒显最近一次（与状态类同口径 keep-latest）。其余定制消息（compaction /
/// branch_summary 结构事件、旧注入流水）不进面板。
/// （2026-12-12 二改：原先漏了 task-completion，用户调试时看不到终态通知。）
pub(crate) const SNAPSHOT_CUSTOM_TYPES: &[&str] = &[
    "pf-plan-context",
    "pf-running-tasks",
    "task-completion",
    // 预估到点自动延长的唤醒（2026-12-13 软预估，095-2 决策 #21）：与完成通知同
    // 性质（模型真收到、人工要看得到），但任务还在跑——keep-latest 足够。
    "task-extended",
    "pf-preset-context", // 切档告知：agent 仅切档后首轮可见（context 钩子滤旧不回填），面板 keep-latest 挂最新一条
];

/// 面板快照铸形（record 逐条收臂与整表铸臂共用）：对 SNAPSHOT 类型
/// 「空壳=清除、非空=恒单条最新」；名单外类型全滤（不进面板）。
pub(crate) fn snapshot_filter(recs: Vec<CustomMsgRec>) -> Vec<CustomMsgRec> {
    let mut out: Vec<CustomMsgRec> = Vec::new();
    for r in recs {
        if !SNAPSHOT_CUSTOM_TYPES.contains(&r.custom_type.as_str()) {
            continue; // 名单外消息不进面板
        }
        out.retain(|x| x.custom_type != r.custom_type); // 恒单条：先撤旧
        if !r.content.is_empty() {
            out.push(r); // 空壳 = 清除信号：只撤不补
        }
    }
    out
}

/// 兼容旧名：整表铸臂收口（nav/pool/restore）。
pub(crate) fn deduped(recs: Vec<CustomMsgRec>) -> Vec<CustomMsgRec> {
    snapshot_filter(recs)
}

/// custom 消息 content 字段提取：string 直取；块数组取全部 text 块拼接
/// （与旧 custom_msg_entry 同口径）。
fn custom_content_text(content: &serde_json::Value) -> String {
    match content {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

pub(crate) fn msgs_from_tail(values: Vec<serde_json::Value>) -> Vec<Msg> {
    let mut out: Vec<Msg> = Vec::new();
    for v in values {
        let m = &v["message"];
        let role = m["role"].as_str().unwrap_or("");
        let blocks = content_blocks(&m["content"]);
        let usage = Usage::parse(&m["usage"]);
        let ts = m["timestamp"]
            .as_i64()
            .or_else(|| parse_iso_ms(&v["timestamp"]));
        let entry_ts = parse_iso_ms(&v["timestamp"]);
        match role {
            "user" => out.push(Msg {
                stall_notice: None,
                role: Role::User,
                bash: None,
                blocks,
                usage: None,
                entry_id: None,
                ts,
                end_ts: None,
                stop_reason: None,
                error_message: None,
                custom_type: None,
                custom_display: true,
                details: None,
                model: None,
            }),
            "assistant" => out.push(Msg {
                stall_notice: None,
                role: Role::Assistant,
                bash: None,
                blocks,
                usage: usage.map(|u| UsageLine {
                    input: u.input,
                    output: u.output,
                    cache_read: u.cache_read,
                    cache_write: u.cache_write,
                    cost: u.cost,
                }),
                entry_id: None,
                ts,
                end_ts: entry_ts.or(ts),
                stop_reason: m["stopReason"].as_str().map(str::to_string),
                error_message: m["errorMessage"].as_str().map(str::to_string),
                model: m["model"].as_str().map(str::to_string),
                custom_type: None,
                custom_display: true,
                details: None,
            }),
            "custom"
                if crate::session::tools_recipe::is_internal_context(m["customType"].as_str()) =>
            {
                // 031-1/034：计划提醒、档位告知是内部指令，磁盘尾读也不进
                // transcript（ingest/stream 两路径同款过滤）
            }
            "custom" if is_agent_only_custom(m["customType"].as_str()) => {
                // 095-1/095-2：任务完成通知 + 运行中状态消息都是 agent 通知，
                // 不是用户可见消息；面板读台账，transcript 零接触
                //（ingest/stream 同款过滤）。
            }
            "custom" => out.push(Msg {
                stall_notice: None,
                role: Role::Custom,
                bash: None,
                blocks,
                usage: None,
                entry_id: None,
                ts,
                end_ts: None,
                stop_reason: None,
                error_message: None,
                custom_type: Some(m["customType"].as_str().unwrap_or("").to_string()),
                custom_display: m["display"].as_bool().unwrap_or(true),
                details: m["details"].as_object().map(|_| m["details"].clone()),
                model: None,
            }),
            // `!` 执行记录（pi role:"bashExecution"；会话文件里的 message 条目。
            // get_messages 快照不带它——磁盘重读是唯一来源）
            "bashExecution" => out.push(Msg {
                stall_notice: None,
                role: Role::Bash,
                blocks: Vec::new(),
                usage: None,
                entry_id: None,
                ts,
                end_ts: None,
                stop_reason: None,
                error_message: None,
                custom_type: None,
                custom_display: true,
                details: None,
                model: None,
                bash: Some(BashInfo {
                    command: m["command"].as_str().unwrap_or("").to_string(),
                    output: m["output"].as_str().unwrap_or("").to_string(),
                    exit_code: m["exitCode"].as_i64(),
                    cancelled: m["cancelled"].as_bool().unwrap_or(false),
                    truncated: m["truncated"].as_bool().unwrap_or(false),
                    full_output_path: m["fullOutputPath"].as_str().map(str::to_string),
                    excluded: m["excludeFromContext"].as_bool().unwrap_or(false),
                    running: false,
                }),
            }),
            "toolResult" => {
                let (text, images) = result_payload(&blocks);
                let is_error = m["isError"].as_bool().unwrap_or(false);
                let tcid = m["toolCallId"].as_str();
                let details = m["details"].as_object().map(|_| m["details"].clone());
                if let Some(last) = out.last_mut() {
                    merge_tool_result(last, tcid, is_error, &text, images, details, ts);
                }
            }
            _ => {}
        }
    }
    // 历史里的纯横幅 assistant 消息（pi 每次冷启动都会落盘一条）不渲染
    out.retain(|m| !(m.role == Role::Assistant && msg_is_mcp_banner(m)));
    // 磁盘口径一次性归一：派发卡落盘永远停在 started，终态只在
    // `subagent-completion` 消息里——所有磁盘链路（秒开 tail、观察窗、
    // 外部追加对账、leaf 修复）都在这里收口，首帧即终态，没有两段式。
    apply_completion_messages(&mut out);
    out
}

/// RFC3339 entry stamp -> epoch ms (session entries carry ISO timestamps).
fn parse_iso_ms(v: &serde_json::Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|d| d.timestamp_millis())
}

#[cfg(test)]
mod tail_tests;

#[cfg(test)]
mod tool_update_tests;

#[cfg(test)]
mod settled_tests;

#[cfg(test)]
mod actual_ctx_tests;

#[cfg(test)]
mod transient_tests;
