//! 消息摄入：ingest_message 落表、assistant 槽位寻址（流式分片
//! 写入点，事件臂共用）。

use gpui::Context;
use pi_link::protocol::{Block, Usage, content_blocks};

use crate::session::messages::{
    BashInfo, COMPLETION_CUSTOM, Msg, Role, UsageLine, merge_tool_result, result_payload,
};

use super::*;

impl SessionRuntime {
    /// Convert one wire message (get_messages snapshot shape) into render
    /// state. Mirrors msgs_from_tail semantics exactly: user/assistant push,
    /// toolResult merges into the paired tool call, other roles skipped.
    pub(super) fn ingest_message(
        &mut self,
        msg: &serde_json::Value,
        blocks: Vec<Block>,
        usage: Option<Usage>,
        entry_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let role = msg["role"].as_str().unwrap_or("");
        let ts = msg["timestamp"].as_i64();
        // 095-2 定制消息面板拦截（快照/回灌臂）：convertToLlm 把这三类
        // role 全送 LLM（含 internal/agent-only custom）——滤除分支只管
        // transcript 渲染，面板在滤除之前先收快照
        if let Some(rec) = crate::session::messages::custom_msg_rec_from_json(msg) {
            self.record_custom_msg(rec);
        }
        match role {
            "user" => {
                // 快照重建路径（打开会话/刷新循环调用）：不做清屏，
                // reset 后 Bottom 对齐保持贴底；清屏只属活事件路径
                self.messages.push(Msg {
                    stall_notice: None,
                    role: Role::User,
                    bash: None,
                    blocks,
                    usage: None,
                    entry_id,
                    ts,
                    end_ts: None,
                    stop_reason: None,
                    error_message: None,
                    custom_type: None,
                    custom_display: true,
                    details: None,
                    model: None,
                });
            }
            "assistant" => {
                self.messages.push(Msg {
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
                    end_ts: None,
                    stop_reason: msg["stopReason"].as_str().map(str::to_string),
                    error_message: msg["errorMessage"].as_str().map(str::to_string),
                    model: msg["model"].as_str().map(str::to_string),
                    custom_type: None,
                    custom_display: true,
                    details: None,
                });
            }
            "toolResult" => {
                let (text, images) = result_payload(&blocks);
                let is_error = msg["isError"].as_bool().unwrap_or(false);
                let tcid = msg["toolCallId"].as_str();
                let details = msg["details"].as_object().map(|_| msg["details"].clone());
                if let Some(m) = self.messages.last_mut() {
                    merge_tool_result(m, tcid, is_error, &text, images, details, ts);
                }
            }
            "custom" => {
                // 031-1/034：计划提醒、档位告知是内部指令，不进 transcript
                if crate::session::tools_recipe::is_internal_context(msg["customType"].as_str()) {
                    return;
                }
                // 095-1/095-2：终态通知与运行中状态消息只给 agent，UI 不落卡。
                if crate::session::messages::is_agent_only_custom(msg["customType"].as_str()) {
                    return;
                }
                self.messages.push(Msg {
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
                    custom_type: Some(msg["customType"].as_str().unwrap_or("").to_string()),
                    custom_display: msg["display"].as_bool().unwrap_or(true),
                    details: msg["details"].as_object().map(|_| msg["details"].clone()),
                    model: None,
                });
            }
            // `!` 执行记录：get_messages 快照（agent 投影）不携带，快照里
            // 出现只可能是未来 pi 行为——照磁盘口径转成 Role::Bash
            "bashExecution" => {
                self.messages.push(Msg {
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
                        command: msg["command"].as_str().unwrap_or("").to_string(),
                        output: msg["output"].as_str().unwrap_or("").to_string(),
                        exit_code: msg["exitCode"].as_i64(),
                        cancelled: msg["cancelled"].as_bool().unwrap_or(false),
                        truncated: msg["truncated"].as_bool().unwrap_or(false),
                        full_output_path: msg["fullOutputPath"].as_str().map(str::to_string),
                        excluded: msg["excludeFromContext"].as_bool().unwrap_or(false),
                        running: false,
                    }),
                });
            }
            _ => {}
        }
        // 子代理终态即到即归一（设计：一个子会话只有一个状态）——background
        // 派发的卡片 details 只有 started，终态在这条 custom 消息里；
        // 到消息流当场折进卡片，卡片 spinner / 导航点不出现两段式。
        if role == "custom" && msg["customType"].as_str() == Some(COMPLETION_CUSTOM) {
            crate::session::messages::apply_completion_messages(&mut self.messages);
            // 账本同源：后台派发的 toolResult 只是 ack，终态在这条 custom
            // 消息的 details（camelCase，扩展 onCompleted 落盘）。
            if let Some(cid) = msg["details"]["childId"].as_str() {
                let stop = msg["details"]["stopReason"].as_str();
                if self.subagents.settle(cid, stop, self.branch_gen) {
                    self.nav_dirty = true;
                }
            }
        }
        self.notify_list(cx);
    }

    /// 当前轮序号（第 n 条 User 消息 = 第 n 轮，0 基）。派发落地时取**一次**，
    /// 之后由账本定格——不再事后按消息位置反推（旧投影实现的差一错根源）。
    pub(super) fn current_turn(&self) -> usize {
        self.messages
            .iter()
            .filter(|m| m.role == Role::User)
            .count()
            .saturating_sub(1)
    }

    fn last_assistant(&mut self) -> &mut Msg {
        if !matches!(self.messages.last(), Some(m) if m.role == Role::Assistant) {
            // 流已切断（abort 在途）：管道残包属于**旧轮**，最后一条消息往往
            // 已是乐观追加的打断气泡——照常兜底推壳会让旧内容长在气泡后面，
            // 气泡视觉上跳到 agent 输出上方。并入最后一条既有 assistant
            // （TextEnd/ThinkingEnd 携带全文，正好把被截断的旧回复补完整）；
            // 一个 assistant 都没有（理论边缘）才退回推壳。
            if self.stream_cut
                && let Some(ix) = self
                    .messages
                    .iter()
                    .rposition(|m| m.role == Role::Assistant)
            {
                return &mut self.messages[ix];
            }
            self.messages.push(Msg {
                stall_notice: None,
                role: Role::Assistant,
                bash: None,
                blocks: Vec::new(),
                usage: None,
                entry_id: None,
                ts: None,
                end_ts: None,
                stop_reason: None,
                error_message: None,
                custom_type: None,
                custom_display: true,
                details: None,
                model: None,
            });
        }
        self.messages.last_mut().expect("just pushed")
    }

    pub(super) fn assistant_slot(&mut self, content_index: usize, fresh: Block) -> &mut Block {
        let msg = self.last_assistant();
        while msg.blocks.len() <= content_index {
            let pad = msg.blocks.len();
            msg.blocks.push(Block::Text {
                content_index: pad,
                text: String::new(),
            });
        }
        let same_kind = match (&msg.blocks[content_index], &fresh) {
            (Block::Text { .. }, Block::Text { .. })
            | (Block::Thinking { .. }, Block::Thinking { .. })
            | (Block::ToolCall { .. }, Block::ToolCall { .. }) => true,
            _ => false,
        };
        if !same_kind {
            msg.blocks[content_index] = fresh;
        }
        &mut msg.blocks[content_index]
    }

    /// get_messages 的权威投影（整表替换——fixes doubled rows after the tail
    /// pre-render）：ingest 全表 + fork 锚点映射 + 尾部时间戳回填 + 定位/
    /// 钉顶/重绘。同步路径与后台 leaf 修复的落败分支共用（秒开深度优化
    /// pi-flash-2o92 把修复改后台后，落败分支在这里补投影）。
    pub(crate) fn project_rpc_messages(
        &mut self,
        rpc_msgs: Vec<serde_json::Value>,
        cx: &mut Context<Self>,
    ) {
        self.messages.clear();
        self.custom_msgs.clear();
        self.pending_echoes.clear();
        // 整表已按权威快照归一：切断窗口随之作废（残包即使再到也不能并入）
        self.stream_cut = false;
        for msg in &rpc_msgs {
            let blocks = content_blocks(&msg["content"]);
            let usage = Usage::parse(&msg["usage"]);
            self.ingest_message(msg, blocks, usage, None, cx);
        }
        // map user messages to active-path entry ids (fork anchors)
        let mut ids = self.active_user_entry_ids.iter();
        for m in self.messages.iter_mut() {
            if m.role == Role::User {
                m.entry_id = ids.next().cloned();
            }
        }
        // get_messages payloads carry generation-START stamps only;
        // completion stamps (回复用时) come from the session file's entry
        // write-times
        self.merge_tail_stamps();
        self.apply_pending_locate(cx);
        // 同一会话的重读保住钉顶（换工具预设/压缩后重拉都走这里）
        self.restore_anchor_after_reload();
        // 终态一次性归一：磁盘上派发卡永远停在 started，终态只在
        // completion custom 消息里——进内存即折进卡片（首帧卡片已停
        // spinner、导航点已青红），而不是等事后回灌。
        crate::session::messages::apply_completion_messages(&mut self.messages);
        // 子代理账本随权威快照重建（内存态：丢了大不了重建）。历史只能
        // 从 transcript 的派发块回放——嵌套派发在 transcript 里没有
        // 块（见 `runtime/subagents.rs` 模块文档）。
        self.subagents
            .reset_and_seed(&self.messages, self.branch_gen);
        self.nav_dirty = true;
        // 权威内容落定（哪怕带回 0 条——真空会话不能永久钉在加载页）
        self.messages_loaded = true;
        // 打开期磁盘直出的闸门从此关上：RPC 全量在屏，磁盘版不得反覆盖
        self.rpc_projected = true;
        self.notify_list(cx);
    }
}
