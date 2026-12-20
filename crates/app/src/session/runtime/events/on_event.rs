//! `on_event` 主分发器：pi wire 事件的全部会话级反应（轮次起止、压缩/
//! 重试/扩展臂、翻页与列表通知收尾）。拆出自 events.rs，逐字未动；
//! Response 回执臂 / 消息流三臂仍分别在 response.rs / stream.rs。

use gpui::Context;
use pi_link::protocol::Event;

use crate::i18n::tr;

use super::*;

/// 长错误文本截成单行状态条（按 chars 计，超长加省略号）
fn truncate_line(s: &str, cap: usize) -> String {
    let total = s.chars().count();
    let mut out: String = s.chars().take(cap).collect();
    if total > cap {
        out.push('…');
    }
    out
}

impl SessionRuntime {
    pub(in crate::session::runtime) fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        // 流看门狗静默计量锚：任何 wire 活动都重置（031 卡死修复）
        self.last_wire_activity = Some(std::time::Instant::now());
        // 用户消息到达携带发送帧的钉顶决定（None = 未到；Some(pin) = 到了，
        // 见函数尾 page_turn）
        let mut user_arrived: Option<bool> = None;
        match event {
            Event::Response {
                id,
                command,
                success,
                error,
                data,
                ..
            } => {
                if !self.on_response(id, &command, success, error, data, cx) {
                    return;
                }
            }
            Event::MessageStart {
                role,
                blocks,
                timestamp,
                is_error,
                tool_call_id,
                custom_type,
                custom_display,
                details,
                raw_system,
            } => {
                user_arrived = self.on_message_start(
                    role,
                    blocks,
                    timestamp,
                    is_error,
                    tool_call_id,
                    custom_type,
                    custom_display,
                    details,
                    raw_system,
                    cx,
                );
            }
            Event::MessageUpdate(assistant_event) => self.on_message_update(assistant_event),
            Event::MessageEnd {
                role,
                blocks,
                usage,
                timestamp,
                stop_reason,
                error_message,
                model,
                ..
            } => {
                if !self.on_message_end(
                    role,
                    blocks,
                    usage,
                    timestamp,
                    stop_reason,
                    error_message,
                    model,
                    cx,
                ) {
                    return;
                }
            }
            Event::AgentStart => {
                // 不动 turn_error/turn_interrupted：自动重试也会走这里，结局由
                // assistant 消息（MessageEnd）覆盖、由用户消息（MessageStart）
                // 归零（见那两处注释）。
                self.agent_running = true;
                // 重试真跑起来：退避窗收（等待行文案切回「工作中」）
                self.retry_backoff = None;
                // 新一轮：工具执行记录归零（自动重发资格闸按轮重算）
                self.turn_tool_ran = false;
                self.model_stream_active = false;
                // TTFT 计量开表：从本轮 AgentStart 到首个 assistant 消息壳
                // （流窗开）之间是服务端首包延迟，超阈由巡检提示（45s 一次）
                self.ttft_started_at = Some(std::time::Instant::now());
                self.ttft_toast_fired = false;
                // 真轮开跑：命令相位让位（扩展 handler 里 sendMessage 引出的
                // 轮次从这一刻起就是正经的模型等待语义）
                self.phase_command = false;
                self.status = "running".into();
                if self.stream_started.is_none() {
                    self.stream_started = Some(std::time::Instant::now());
                }
                // 跑动状态的订阅方（psp 状态槽的未读绿点）只挂在 Changed 上，
                // 而 Changed 只在进程退出 / 压缩 / 换工具预设时才发——轮次起止
                // 必须自己冒泡，否则后台会话跑起来也点不亮未读。
                cx.emit(SessionEvent::Changed);
            }
            Event::AgentSettled => {
                self.agent_running = false;
                self.phase_waiting = false;
                self.phase_command = false;
                self.streaming_content = false;
                self.model_stream_active = false;
                // 轮已收：退避窗不可能再兑现
                self.retry_backoff = None;
                // TTFT 计量收表：轮已结束，等待行黄字副行随之消失
                self.ttft_started_at = None;
                self.ttft_toast_fired = false;
                // 轮次彻底结束：残包窗口（abort..settle）关闭的兜底清除——
                // 之后到达的流事件都属新轮，不得再并入旧 assistant
                self.stream_cut = false;
                // 一轮结束**不**退役锚点：pi-web 只是 promptAnchorActive=false
                // 让垫片收敛，容器 scrollTop 保持——短回复留在屏顶、长回复由
                // 胶水跟随尾部。锚点在此退役会把内容拽回屏底（消息从屏顶跳走，
                // 等于立刻撤销「发言钉顶」）。锚点留待用户滚轮 / 发送失败 /
                // 快照重建 / 会话切换退役。
                self.status = status_line(true, "idle");
                // 流看门狗留痕打标（2026-12-16 用户令）：fire 时装填的文案写进
                // 本轮末条 aborted assistant 消息——abort 类错误渲染天然静音
                //（人工 ESC 是正常操作），只有看门狗打的标才显黄字框。找不到
                // aborted 消息时直接丢弃装填（兜底，不隔轮串标）。
                if let Some(notice) = self.stall_mark.take() {
                    if let Some(m) = self.messages.iter_mut().rev().find(|m| {
                        m.role == Role::Assistant && m.stop_reason.as_deref() == Some("aborted")
                    }) {
                        m.stall_notice = Some(notice);
                    }
                }
                self.settle_turn();
                self.refresh_state();
                // 090：本轮**彻底**结束（settled 是唯一可靠信号——AgentEnd
                // 之后 pi 还可能 post-run continue/boundary 续跑），本地队列
                // 在这里发队首；有队列时状态行随即由 flush 拨回 running
                self.flush_local_queue(cx);
                // 轮末对账：文件落盘了就绑定换真身（首条消息处通常已绑，这里
                // 幂等）；确定没落盘（prompt 被扩展接管等，pi 没写过任何
                // user/assistant 消息）就撤伪标签——标签不能挂一个永远不会
                // 变真的会话。
                if !self.try_bind_reported_file(cx) {
                    cx.emit(SessionEvent::PendingTab(None));
                }
                // 轮次终点专用事件（turn_error 终值随行）：订阅方按「窗口
                // 没焦点」规则给点——走 Changed 的话 running 已复位，永远
                // 轮不到记点
                cx.emit(SessionEvent::TurnSettled);
                // 流看门狗重发：fire 时 abort + 装填的文本，轮终到这里兑现——
                // 此时 pi 已 idle，直接发新轮（Abort+ClearQueue 已把在途/队列
                // 撤净；queue 非空时让位给本地队列，本拍不重发）
                if let Some(text) = self.stall_resend.take() {
                    if self.queued_inputs.is_empty() && self.interrupt_pending.is_none() {
                        self.resend_stalled_prompt(text, cx);
                    }
                }
            }
            Event::AgentEnd { will_retry } => {
                // willRetry 只说明 pi「打算」重试（乐观预判）——结局旗标不在这里
                // 清：重试真跑起来后由它的 assistant 消息覆盖，没跑起来就保留
                // 上一跳的错误结局（见 AgentStart / MessageEnd 注释）。
                if will_retry {
                    // 重试退避：轮**没**结束（pi 退避后重发 agent_start 接着跑），
                    // agent_running 必须保持 true——composer 停止按钮/输入框提示/
                    // 等待行都读它，就地复位会在退避的 2-8s 里把「停止」翻回
                    // 「发送」、界面假装空闲（pi 语义：isStreaming=_isAgentRunActive
                    // 持续到 settled，isIdle 明列 retry 不算 idle；pi-web 全程
                    // 显示运行中）。轮末收尾（响铃/落盘基线/列表/锚点）一并推迟
                    // 到真轮末；退避倒计时文案由 auto_retry_start 负责。用户此时
                    // 点停止仍走 abort_stream：pi abortRetry 取消退避，乐观复位
                    // 语义不变。
                    self.phase_waiting = false;
                    self.streaming_content = false;
                    cx.emit(SessionEvent::Changed);
                } else {
                    self.agent_running = false;
                    self.phase_waiting = false;
                    self.streaming_content = false;
                    // 定局（不重试）：退避窗不可能再兑现
                    self.retry_backoff = None;
                    // 同上：轮末不退役锚点（短回复继续钉在屏顶）
                    self.settle_turn();
                    // our own writer advanced the file — re-baseline so the
                    // external-append tick doesn't re-read our own turn
                    self.sync_disk_baseline();
                    // the session file exists now — make the new session show up
                    // in the sidebar (pi-web refreshKey-on-agent_end parity)
                    cx.emit(SessionEvent::ListDirty);
                    // refresh fork anchors so newly-sent user messages gain entry ids
                    self.refresh_anchors();
                    // agent may have written files: refresh git status
                }
            }
            Event::AutoRetryStart {
                attempt,
                max_attempts,
                delay_ms,
                error_message: _,
            } => {
                // 状态行（快照/远程端消费）报倒计时与次数；错误原文可能很长，
                // 不进一行状态。桌面端此时按钮保持停止态、等待行照常转。
                // 退避窗装填：等待行文案在窗口内切「出错，Ns 后自动重试」
                // （r.status 无渲染点，等待行才是用户看得见的那一处）。
                self.retry_backoff = Some(super::super::RetryBackoff {
                    deadline: std::time::Instant::now()
                        + std::time::Duration::from_millis(delay_ms),
                    attempt,
                    max: max_attempts,
                });
                // pi 同帧已把这次失败尝试 appendContextEdit(targetId,null)
                // 从模型投影永久剔除（agent-session.js _prepareRetry →
                // _omitRecoveryAttempt，退避前）——中间失败尝试不应出现在
                // 转写区。对齐投影：摘掉尾部这条 stopReason=error 的失败
                // 尝试。耗尽后的最后一条错误 pi 不剔除（
                // _retryAttempt > maxRetries 直接 return false），保持可见
                // = 「出错只回一条」；限速一轮回 4 个红框即由此而来
                // （2026-12-20 现场：初次 + 3 次自动重试全败）。
                let drop = self.messages.last().is_some_and(|m| {
                    m.role == Role::Assistant
                        && m.stop_reason.as_deref() == Some("error")
                        && !m.is_abort_error()
                });
                if drop {
                    self.messages.pop();
                    self.nav_dirty = true;
                    // 结局旗标重算：失败尝试摘除后回溯最后一条 assistant
                    // 重新定档（新尾部常是 user，此时两旗归零），红档不挂
                    // 在退避等待窗里（下一跳 MessageEnd 会重写真结局）。
                    // 与 on_message_end 同一口径。
                    let last_asst = self
                        .messages
                        .iter()
                        .rev()
                        .find(|m| m.role == Role::Assistant);
                    if let Some(last) = last_asst {
                        let abort_err = last.is_abort_error();
                        self.turn_error =
                            last.stop_reason.as_deref() == Some("error") && !abort_err;
                        self.turn_interrupted =
                            matches!(last.stop_reason.as_deref(), Some("length" | "aborted"))
                                || abort_err;
                    } else {
                        self.turn_error = false;
                        self.turn_interrupted = false;
                    }
                }
                let secs = (delay_ms / 1000).max(1);
                self.status = crate::i18n::tf(
                    "status.auto_retry",
                    &[
                        ("secs", secs.to_string()),
                        ("attempt", attempt.to_string()),
                        ("max", max_attempts.to_string()),
                    ],
                );
                cx.emit(SessionEvent::Changed);
            }
            Event::AutoRetryEnd {
                success,
                attempt: _,
                final_error: _,
            } => {
                // success=true：重试尝试已通过，轮继续（随后的 AgentStart 会把
                // 状态行拨回 running）；false：耗尽/被中止，真轮末的
                // agent_end{willRetry:false}+agent_settled 马上到，收尾归它们。
                if success {
                    self.status = "running".into();
                }
            }
            // ---- 此前落 Unparsed 被静默丢弃的会话事件（见 pi-rpc.md）----
            Event::CompactionStart { .. } => {
                // 上下文自动压缩（threshold/overflow）在轮中发生：此前整个
                // 事件被丢，界面毫无说明地「卡住」
                self.status = tr("status.auto_compacting").into();
            }
            Event::CompactionEnd {
                aborted,
                will_retry,
                error_message,
                ..
            } => {
                // 定局失败（不重试、未中止）才报：其余情况真轮末事件马上到
                if let Some(err) = error_message.filter(|_| !aborted && !will_retry) {
                    self.status = crate::i18n::tf(
                        "status.auto_compact_failed",
                        &[("error", truncate_line(&err, 160))],
                    );
                }
            }
            Event::SummarizationRetryScheduled {
                attempt,
                max_attempts,
                delay_ms,
                error_message: _,
            } => {
                // 上下文溢出摘要重试：与 auto_retry 同构的退避窗口，轮未结束
                let secs = (delay_ms / 1000).max(1);
                self.status = crate::i18n::tf(
                    "status.summarization_retry",
                    &[
                        ("secs", secs.to_string()),
                        ("attempt", attempt.to_string()),
                        ("max", max_attempts.to_string()),
                    ],
                );
                cx.emit(SessionEvent::Changed);
            }
            Event::SummarizationRetryAttemptStart { .. } => {
                // 一次摘要重试尝试开跑（同 AutoRetryEnd success → running）
                self.status = "running".into();
            }
            Event::SummarizationRetryFinished => {}
            Event::ExtensionError { error, .. } => {
                // 扩展崩溃不终止轮，但要在状态行留痕（此前静默丢弃）
                self.status = crate::i18n::tf(
                    "status.extension_error",
                    &[("error", truncate_line(&error.unwrap_or_default(), 160))],
                );
            }
            Event::ProcessExited { code } => {
                // 合成事件：退出码先存，轮终语义由 pump 尾部（通道关闭后）
                // 统一补全——那里才能拿到 was_running 并一次收尾
                self.exit_code = code;
            }
            Event::ToolExecutionStart {
                tool_call_id,
                tool_name,
                parent_tool_call_id,
                args,
            } => {
                // 流看门狗自动重发资格闸：本轮到过工具阶段 = 可能有副作用，
                // 之后流再卡死也不自动重发（重发会重复执行工具）
                self.turn_tool_ran = true;
                // 031-1 P3：present_plan 到达 → Chat 开审批弹窗（正文在工具
                // args；扩展 handler 挂起等待裁决，agent 停在原地）。
                if tool_name == crate::mode::PRESENT_PLAN_TOOL {
                    if let Some(plan) = args
                        .as_ref()
                        .and_then(|a| a.get("plan"))
                        .and_then(|v| v.as_str())
                    {
                        if !plan.is_empty() {
                            cx.emit(SessionEvent::PlanPresent {
                                plan: plan.to_string(),
                            });
                        }
                    }
                }
                // 子代理派发：直调（parent 为空）与 codemode 脚本里的
                // `tools.subagent`（parent = codemode 调用 id）走同一条事件，
                // transcript 只能看见前者——账本是两者共同的唯一入口（控制
                // 动作在账本入口处按 args.action 判类，不落行）。
                let turn = self.current_turn();
                if self.subagents.start(
                    &tool_call_id,
                    &tool_name,
                    parent_tool_call_id.as_deref(),
                    turn,
                    args.as_ref(),
                    self.branch_gen,
                ) {
                    self.nav_dirty = true;
                    cx.notify();
                }
            }
            // 工具收尾：嵌套调用的完整 result（含 `details.child_id` /
            // `stop_reason`）只在这里出现，账本靠它落终态。
            Event::ToolExecutionEnd {
                tool_call_id,
                tool_name,
                is_error,
                result,
                ..
            } => {
                // 031 计划审批卡后台挂起随工具终局清（pi-flash-tahr）：
                // 裁决（approve/reject/feedback）与流产（abort）都以工具
                // 结果落地——挂起体不再可信，留着会被切回重水合成幽灵卡
                if tool_name == crate::mode::PRESENT_PLAN_TOOL {
                    self.plan_pending = None;
                }
                let turn = self.current_turn();
                let details = result.as_ref().and_then(|r| r.get("details"));
                if self.subagents.finish(
                    &tool_call_id,
                    &tool_name,
                    is_error,
                    details,
                    turn,
                    self.branch_gen,
                ) {
                    self.nav_dirty = true;
                    cx.notify();
                }
            }
            Event::WireEvent { kind, value } => {
                // 044-0 B3②：tool_execution_update 此前整体丢弃——委派被拒的
                // 失败 details 要等同帧其余工具全部收尾才随 toolResult 上屏，
                // 运行期完全不可见。这里把 partialResult.details 合入对应
                // ToolCall 块（先限定子代理工具族：running/failed 状态即时化
                // 的唯一消费者；块内再按 args.action 只认派发卡）；正文仍走
                // toolResult 主通道避免双写。
                if kind == "tool_execution_update"
                    && value["toolName"].as_str().is_some_and(is_subagent_tool)
                {
                    if let (Some(tcid), Some(det)) = (
                        value["toolCallId"].as_str(),
                        value["partialResult"]["details"].as_object(),
                    ) {
                        if let Some(m) = self.messages.last_mut() {
                            crate::session::messages::merge_tool_update(
                                m,
                                tcid,
                                serde_json::Value::Object(det.clone()),
                            );
                            // 前台派发先报 running + child_id：账本记上，终态
                            // 到达时按 child_id 归位
                            if self
                                .subagents
                                .touch(tcid, &serde_json::Value::Object(det.clone()))
                            {
                                self.nav_dirty = true;
                            }
                            cx.notify();
                        }
                    }
                }
                // 044-0 B4：子代理结算的 `subagent-settled` 自定义条目——扩展在
                // 子会话结算当帧 appendEntry，pi 立即广播（custom entry 不参与
                // 消息顺序，不像 completion 消息会被 steer 排到父轮工具结束）。
                // 收到即把派发卡片切到终态：spinner 停、点开子会话可点。
                if kind == "entry_appended" {
                    let entry = &value["entry"];
                    if entry["type"].as_str() == Some("custom")
                        && entry["customType"].as_str() == Some("subagent-settled")
                    {
                        if let Some((cid, fields)) =
                            crate::session::messages::settled_patch_fields(&entry["data"])
                        {
                            // 账本同源：先按 child_id 补终态（后台派发的
                            // toolResult 只是 ack，这里是终态的第一手）
                            let stop = fields["stop_reason"].as_str().map(str::to_string);
                            if self
                                .subagents
                                .settle(&cid, stop.as_deref(), self.branch_gen)
                            {
                                self.nav_dirty = true;
                            }
                            if crate::session::messages::apply_child_settled(
                                &mut self.messages,
                                &cid,
                                &fields,
                            ) {
                                cx.notify();
                            }
                        }
                    }
                    // 001-4：pfctx_manager 的设置 op 条目——扩展 set 当帧
                    // appendEntry，pi 立即广播；收进 op 队列，由 120ms 泵在
                    // Chat 上下文按设置页同链执行（services::pfctx_ops）。
                    if entry["type"].as_str() == Some("custom")
                        && entry["customType"].as_str() == Some("pfctx-manager-op")
                    {
                        if let Some(ops) = entry["data"]["ops"].as_array() {
                            for op in ops {
                                let (Some(setting), Some(value)) =
                                    (op["setting"].as_str(), op.get("value"))
                                else {
                                    continue;
                                };
                                crate::services::pfctx_ops::push(&self.key, setting, value.clone());
                            }
                        }
                    }
                }
            }
            // 思考档真值（pi 按模型能力截断后广播）：状态槽是胶囊标签的
            // 首选来源，不跟着它走就永远停在 get_state 那一刻的旧值——真机
            // 症状「怎么换都是 high」（pi 早已是 low/minimal，标签不动）。
            Event::ThinkingLevelChanged { level } => {
                if let Some(st) = self.state.as_mut() {
                    st.thinking_level = Some(level.clone());
                }
                self.reconcile_thinking_override();
                cx.notify();
            }
            // pi 队列全量快照（入队/投递/清空都发）：镜像供「已排队 N 条」
            // 状态行；投递回显时 pi 已同步摘除队列项，镜像自动跟真
            Event::QueueUpdate {
                steering,
                follow_up,
            } => {
                self.queued_steering = steering;
                self.queued_followups = follow_up;
                // 090：计数并入 PF 本地队列（状态行口径 = queue_total）
                if self.agent_running && self.queue_total() > 0 {
                    self.status = crate::i18n::tf(
                        "status.queued_n",
                        &[("count", self.queue_total().to_string())],
                    );
                }
            }
            Event::ExtensionUi(req) => cx.emit(SessionEvent::ExtUi(req)),
            // `!` 执行的流式输出增量：就地追加进乐观卡片（pi-web 不消费这个
            // 事件、靠会话重载——这里直接流式渲染，严格更好）
            Event::BashExecutionUpdate { delta, .. } => {
                if let Some(ix) = self.pending_bash {
                    if let Some(m) = self.messages.get_mut(ix) {
                        if let Some(b) = m.bash.as_mut() {
                            b.output.push_str(&delta);
                        }
                    }
                    self.notify_list(cx);
                }
            }
            Event::Unparsed(v) => {
                // 未知 wire 事件不再完全静默：按 type 去重留痕（新 pi 版本
                // 加事件时至少 console 有一条）
                let kind = v["type"].as_str().unwrap_or("(no type)").to_string();
                if self.unparsed_types.insert(kind.clone()) {
                    eprintln!("[pi-flash] unparsed pi wire event type: {kind}");
                }
            }
        }
        // 用户消息到达 → 按**发送帧**的钉顶决定翻页：空闲普通发送钉视口
        // 顶，历史滚出屏（回显升级同锚点重入不重钉，见 page_turn）；打断
        // 投递（立即/Ctrl+Enter）发送帧不钉（queue.rs interrupt_deliver），
        // 回显到达同样不钉——否则乐观上屏的「不刷屏」在这里被补一刀，立
        // 即消息照旧把整屏顶出去（2026-10-20 三次验收）
        if user_arrived == Some(true) {
            let ix = self.messages.len() - 1;
            self.pager
                .page_turn(ix, self.messages.len(), self.phase_row_visible());
        }
        self.notify_list(cx);
    }
}

#[cfg(test)]
mod pfctx_bridge_tests {
    //! 001-4 桥单测：pfctx-manager-op 条目 → op 队列（无 UI，纯实体上下文）。
    use crate::session::runtime::SessionRuntime;
    use gpui::AppContext as _;
    use pi_link::protocol::Event;

    /// 扩展 set 投递的自定义条目被宿主收进 op 队列（session 归属 + FIFO）。
    /// 这是「agent 能调用工具」宿主侧契约的第一环：条目形状由扩展
    /// `extensions/pfctx-manager/src/index.ts` 定义，此处锁定消费契约。
    #[gpui::test]
    fn pfctx_manager_op_entry_feeds_queue(cx: &mut gpui::TestAppContext) {
        let _g = crate::services::pfctx_ops::test_lock();
        crate::services::pfctx_ops::drain(); // 清残留
        let rt =
            cx.new(|_| SessionRuntime::new("pfctx-test-key".into(), std::env::temp_dir(), None));
        let event = Event::WireEvent {
            kind: "entry_appended".into(),
            value: serde_json::json!({
                "entry": {
                    "type": "custom",
                    "customType": "pfctx-manager-op",
                    "data": { "ops": [
                        { "setting": "subagents.capacity", "value": 8 },
                        { "setting": "chat.send_mode", "value": "steer" },
                    ] },
                },
            }),
        };
        rt.update(cx, |r, cx| r.on_event(event, cx));
        let ops = crate::services::pfctx_ops::drain();
        assert_eq!(ops.len(), 2, "两个 op 全部入队");
        assert_eq!(ops[0].session, "pfctx-test-key");
        assert_eq!(ops[0].setting, "subagents.capacity");
        assert_eq!(ops[0].value, serde_json::json!(8));
        assert_eq!(ops[1].setting, "chat.send_mode");
        assert!(
            crate::services::pfctx_ops::drain().is_empty(),
            "drain 即清空"
        );
    }

    /// 其它自定义条目（如 subagent-settled）不串进 op 队列。
    #[gpui::test]
    fn other_custom_entries_do_not_feed_queue(cx: &mut gpui::TestAppContext) {
        let _g = crate::services::pfctx_ops::test_lock();
        crate::services::pfctx_ops::drain();
        let rt = cx.new(|_| SessionRuntime::new("k".into(), std::env::temp_dir(), None));
        let event = Event::WireEvent {
            kind: "entry_appended".into(),
            value: serde_json::json!({
                "entry": { "type": "custom", "customType": "subagent-settled", "data": {} },
            }),
        };
        rt.update(cx, |r, cx| r.on_event(event, cx));
        assert!(crate::services::pfctx_ops::drain().is_empty());
    }
}
