//! Response 命令回执臂：`on_event` 的 `Event::Response` 分支按命令拆成
//! 本文件的私有 fn 链（prompt/flush 关联、get_state/stats、fork/clone、
//! get_messages 投影、compact、bash、clear_queue 撤回……）。
//! 返回 false = 管道内提前收场（leaf 修复在飞），调用方跳过 on_event 尾部。

use std::path::PathBuf;

use gpui::Context;
use pi_link::protocol::{Command, SessionState, SessionStats, SlashCommand, parse_tree};

use crate::i18n::tr;
use crate::services::format::status_line;

use super::*;

impl SessionRuntime {
    /// 摘除「无回显替身」乐观气泡：扩展命令吃掉 prompt 时 pi 不回显同文
    /// user 消息；**会话已落盘**时 pi-web 的 `prompt_done → loadSession` 会用
    /// 磁盘真相覆盖列表（盘上没有这条命令消息），这里做同一口径的即时版。
    /// 未落盘（纯 UI 命令 / 新草稿）不调本函数——pi-web 的 loadSession 走
    /// 404 分支，**不动消息列表**。
    /// 文本匹配与回显臂同款（len 预筛 + plain_text 全量比对），echo 按
    /// FIFO 摘一条——连发同文命令时每个 response 各摘一对。
    pub(super) fn retire_stale_echo(&mut self) -> bool {
        let Some(text) = self.pending_echoes.last().map(|p| p.text.clone()) else {
            return false;
        };
        let Some(ix) = self.messages.iter().rposition(|m| {
            m.role == Role::User && m.text_len() == text.len() && m.plain_text().as_ref() == text
        }) else {
            return false;
        };
        self.messages.remove(ix);
        if let Some(p) = self.pending_echoes.iter().position(|p| p.text == text) {
            self.pending_echoes.remove(p);
        }
        true
    }

    /// 命令相位收场（只由 pi 的 `prompt` handled 回执驱动——rpc-mode 在
    /// `await command.handler()` 之后才发，等价 pi-web 的 prompt_done）：
    /// 命令相位（文案）**无条件**收场。`agent_running` 可能来自**上一轮**
    /// （用户在 agent 跑着时发的命令），拿它挡住会把等待行永远卡在
    /// 「执行扩展命令中」；真有 run 在跑时 `phase_waiting` 保持（那是那条
    /// 真轮在等，pi-web `if (!sdkAgentActive) settleUiStage()` 同款）。
    /// 消息处置按 pi-web `loadSession` 的磁盘真相：会话已落盘 → 盘上没有
    /// 这条命令消息，摘乐观气泡；**未落盘** → pi-web 走 404 分支不动列表，
    /// 气泡与侧栏 transient 行（PF 伪标签）都保留。
    pub(super) fn settle_command_phase(&mut self, cx: &mut Context<Self>) {
        self.phase_command = false;
        if !self.agent_running {
            self.phase_waiting = false;
            self.status = status_line(true, "idle");
        }
        // 顺手补绑定（文件已落盘就换真身）；绑定成功 = 盘上有这个会话 =
        // pi-web loadSession 拿到 200，磁盘真相赢。未绑定（草稿 / 纯 UI
        // 命令压根没落盘）保留气泡与伪标签。
        self.try_bind_reported_file(cx);
        if self.file.is_some() && self.retire_stale_echo() {
            self.pager.release();
        }
        cx.notify();
    }

    pub(super) fn on_response(
        &mut self,
        id: String,
        command: &str,
        success: bool,
        error: Option<String>,
        data: Option<serde_json::Value>,
        cx: &mut Context<Self>,
    ) -> bool {
        // 031-1 裁决 7 防哑弹：/plan 类扩展命令的在途回执。disposition 非
        // handled（-e 装载失败 → pi 把它当普通消息发给模型）= 回滚乐观位 +
        // toast；handled 时真值由 setStatus("pf-plan") 广播驱动（裁决 1），
        // 这里无需动作。/plan 不走命令相位机制（没设 phase_command），提前
        // 收场不落下面的 prompt 臂。
        if command == "prompt"
            && self
                .plan_cmd_inflight
                .as_ref()
                .is_some_and(|(pid, _)| pid == &id)
        {
            let (_, prev) = self.plan_cmd_inflight.take().unwrap();
            let handled = success
                && data
                    .as_ref()
                    .and_then(pi_link::protocol::prompt_disposition)
                    == Some("handled");
            if !handled {
                self.plan_enabled = prev;
                self.notify_toast(tr("plan.ext_unavailable").to_string(), cx);
            }
            cx.notify();
            return true;
        }
        // 034 R7 防哑弹：/pf-preset 同机制——disposition 非 handled（gate
        // 扩展装载失败，pi 把它当普通消息发给模型）= 回滚乐观档位 + toast。
        if command == "prompt"
            && self
                .preset_cmd_inflight
                .as_ref()
                .is_some_and(|(pid, _)| pid == &id)
        {
            let (_, prev) = self.preset_cmd_inflight.take().unwrap();
            let handled = success
                && data
                    .as_ref()
                    .and_then(pi_link::protocol::prompt_disposition)
                    == Some("handled");
            if !handled {
                self.tools_preset = prev;
                self.notify_toast(tr("plan.ext_unavailable").to_string(), cx);
            }
            cx.notify();
            return true;
        }
        // 模型就地切换的回执（session/model_switch.rs）：handled 只证明扩展
        // 真的执行了，结果以广播为准（广播通常先到，已暂存在 outcome）。
        if command == "prompt"
            && self
                .model_switch_inflight
                .as_ref()
                .is_some_and(|f| f.cmd_id == id)
        {
            let handled = success
                && data
                    .as_ref()
                    .and_then(pi_link::protocol::prompt_disposition)
                    == Some("handled");
            // 非 handled 立即 abort 退回；handled 先记下，广播到了再结算
            let settle = self
                .model_switch_inflight
                .as_mut()
                .map(|f| f.note_receipt(handled))
                .flatten();
            self.settle_model_switch(settle, cx);
            return true;
        }
        if command == "prompt" && self.flush_in_flight.as_ref().is_some_and(|f| f.id == id) {
            // 090 flush 关联（queue.rs flush_local_queue）：队首/打断槽
            // 消息以 Prompt{None} 发出后的回执。success = pi 接受并开跑
            // （普通队列 flush 摘掉队首——回显经 message_start 正常入
            // 流；打断槽条目已出槽，无动作）；failure = pi 实际在忙
            // （AgentEnd..Settled 续跑窗的猜测误差）**响亮拒绝**——
            // 队首仍在队列、打断条目放回槽，等下一次 settled 重试，
            // 不静默丢、更不会插进当前轮。
            let in_flight = self.flush_in_flight.take();
            // 排队的斜杠命令（agent 跑着时用户发 /usage 之类）也走这条
            // 链：pi 对扩展命令**立即执行且不开 run**，回执是
            // `disposition:"handled"` 而不是普通轮。命令相位必须在这里
            // 收场——等 settled 永远等不到（真机回归：等待行永久
            // 「执行扩展命令中」，弹窗关不掉/关掉也不退）。
            if success
                && data
                    .as_ref()
                    .and_then(pi_link::protocol::prompt_disposition)
                    == Some("handled")
            {
                self.settle_command_phase(cx);
            }
            if success {
                let from_interrupt = in_flight.is_some_and(|f| f.interrupt.is_some());
                if !from_interrupt && !self.queued_inputs.is_empty() {
                    self.queued_inputs.remove(0);
                }
            } else {
                if let Some(entry) = in_flight.and_then(|f| f.interrupt) {
                    self.interrupt_pending = Some(entry);
                }
                self.status = tr("queue.pushed_back").into();
            }
            cx.notify();
        } else if command == "set_thinking_level" && success {
            // 请求档可能被 pi 按模型能力**截断**，而 pi 只在真变了才
            // 广播 thinking_level_changed（请求 minimal 落在当前档时
            // 一声不响）——回执补一次 get_state 把 override 归一到
            // 真值，菜单打勾才与 pi 同档（否则 override 会留着一个
            // pi 根本不支持的档，respawn 的 --thinking 也带着它）。
            self.rpc(&Command::GetState);
        } else if command == "get_state" && success {
            if let Some(data) = &data {
                let st = SessionState::parse(data);
                // pi 换了绑定的会话文件（draft 首条 prompt 落盘 /
                // fork / clone 换分支）→ shell 身份必须跟着换
                let rebound = st.session_file.clone().map(PathBuf::from);
                self.state = Some(st);
                // RPC 就绪（2026-12-10）：首份 state 落地 = 模型/思考档真值
                // 可信，打开期加载态散去；计时起点清零（3s 闸不再介入）
                self.mark_rpc_ready(cx);
                // 草稿手选在此清账（spawn.rs --model 用 clone 不 take 的对侧）：
                // state 已就位成为标签真值源，留着旧手选会在三段链里遮蔽
                // pi 的真值（--model 解析失败时 pi 回落默认模型）
                self.pending_model = None;
                // 换模型/轮末/思考档回执都会走到这里：状态槽是
                // 标签真值源，override 相形之下只是草稿意图
                self.reconcile_thinking_override();
                if let Some(f) = rebound {
                    self.follow_session_file(f, cx);
                }
            }
            if self.pending_rename {
                self.pending_rename = false;
                // 预填优先级 = PF 台账名 → pi state 名 → 首条用户消息
                // （session_names/pi-flash-pkhr：台账是 PF 的显示真值，
                // 用户上次在 PF 里改过的名要原样回填）
                let prefill = self
                    .file
                    .as_deref()
                    .and_then(pi_link::session_names::get)
                    .or_else(|| self.state.as_ref().and_then(|s| s.session_name.clone()))
                    .or_else(|| {
                        self.messages
                            .iter()
                            .find(|m| matches!(m.role, Role::User))
                            .map(|m| m.plain_text().into_owned())
                    })
                    .map(|v| v.chars().take(50).collect::<String>())
                    .unwrap_or_default();
                cx.emit(SessionEvent::RenameReady(prefill));
            }
        } else if command == "get_session_stats" && success {
            if let Some(data) = &data {
                self.stats = Some(SessionStats::parse(data));
                if let Some(f) = data["sessionFile"].as_str().map(PathBuf::from) {
                    // same follow-the-rebind path as get_state: a draft
                    // persisted by its first prompt, or a fork/clone
                    // that moved pi onto the branched file
                    self.follow_session_file(f, cx);
                }
            }
        } else if command == "set_session_name" {
            if success {
                // pi flushed the name to the session file — reload the
                // sidebar labels (pi-web onRenamed → loadSessions), with
                // one delayed pass to cover flush lag
                cx.emit(SessionEvent::ListDirty);
                cx.notify();
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(500))
                        .await;
                    let _ = this.update(cx, |_c, cx| {
                        cx.emit(SessionEvent::ListDirty);
                        cx.notify();
                    });
                })
                .detach();
            } else {
                // pi 拒绝（空名等）：显示真值已由 PF 台账兜住
                // （session_names overlay），刷一遍保持缓存对齐
                cx.emit(SessionEvent::ListDirty);
                cx.notify();
            }
        } else if command == "get_commands" && success {
            if let Some(data) = &data {
                let commands = SlashCommand::parse_list(data);
                // 转发给 Chat：并进全局清单 + 回写自有缓存（010-启动.md §3）
                cx.emit(SessionEvent::Commands(commands.clone()));
                self.commands = commands;
            }
        } else if command == "get_available_models" && success {
            if let Some(data) = &data {
                // project-level shared catalog: forward, don't store
                cx.emit(SessionEvent::Models(pi_link::protocol::parse_model_list(
                    data,
                )));
            }
        } else if command == "set_model" && success {
            // pi 1.0 swaps the model asynchronously — a get_state sent
            // right after the command still reports the PREVIOUS model
            // (measured), which made the pill lag one click behind.
            // The set_model response carries the swapped model: apply
            // it immediately, then re-sync state (thinking level now
            // reflects the new model, e.g. "off" for non-reasoning).
            if let Some(data) = &data {
                if let Some(st) = self.state.as_mut() {
                    st.model = pi_link::protocol::parse_model_info(data);
                }
            }
            self.refresh_state();
        } else if command == "set_model" && !success {
            // pi 拒绝切换（此前静默吞掉 = 用户「点了没反应」）。最常见根因
            // 是**长驻进程目录快照过期**：pi 只在 spawn 时读一次 models.dev
            // 目录缓存，活进程永不重读；菜单目录却来自 PF 自有缓存 / 同 cwd
            // 新进程的新答案（models_by_cwd 后写覆盖）——新上架模型菜单里
            // 有、老进程快照里没有，rpc `set_model` 在可用快照里 find 不到
            // 即回 "Model not found: p/id"（rpc-mode.js 拒绝串，钉版 1.5.2
            // 稳定）。兜底：空闲时记 pending_model + 重绑进程——spawn 重读
            // 磁盘目录（TTL 过期自动刷新），--model 在新目录上必然可解析，
            // `--session` 复接不丢消息（rebind_pending 同通道）。运行中只报
            // 错不重绑（打断输出换模型不值，等空闲重试）；auth 类报错重绑
            // 也救不了且 --model 解析失败会静默回落默认模型（切错模型），
            // 一并只报错。
            let reason = error.clone().unwrap_or_else(|| "unknown".into());
            let idle = !self.agent_running && !self.compacting;
            match stale_model_from_error(&reason) {
                // 2026-12-25（会话 01a2a7fe）：第一选择改为**就地切换**——发扩展命令
                // 同进程重读目录再切，不重绑、不杀后台任务（重绑的
                // session_shutdown(quit) 会让 pf-taskrunner stopAll 且不发通知）。
                // 运行中也允许。失败/超时由 select_model_inplace 自己退回原路径。
                Some((provider, id)) if self.select_model_inplace(&provider, &id, cx) => {}
                Some((provider, id)) => {
                    // 没进程可发（已断）：原路径
                    self.select_model_fallback(&provider, &id, None, cx);
                }
                // pi-flash-7f3d：Unknown session = sid 不在 mux 表（池换车/
                // 重建窗口），重绑救得了；手选已在 select_model 落账，
                // pending 缺席（异常时序）时不瞎重绑，退回裸 toast
                _ if idle && unknown_session_error(&reason) && self.pending_model.is_some() => {
                    self.spawn_attached(cx);
                    self.refresh_state();
                    self.notify_toast(tr("model.switch_stale_respawn").to_string(), cx);
                }
                _ => {
                    self.notify_toast(format!("{}: {reason}", tr("model.switch_failed")), cx);
                }
            }
            cx.notify();
        } else if command == "get_entries" && success {
            // fork 锚点的唯一可靠来源：扁平 entries + parentId 回溯。
            // get_tree 在长会话上会被 pi 自己拒绝（见 GetEntries 注释），
            // 033 导航面板因此降级为空，但「新分支」必须一直可用。
            if let Some(data) = &data {
                let (entries, leaf) = pi_link::protocol::parse_entries(data);
                self.active_user_entry_ids =
                    pi_link::protocol::active_user_entry_ids(&entries, leaf.as_deref());
                self.apply_entry_ids();
            }
        } else if command == "get_tree" && success {
            if let Some(data) = &data {
                let (tree, leaf) = parse_tree(data);
                // 树只是 033 导航面板的数据源；锚点以 get_entries 为准
                // （同一条链、同一顺序），这里同步一份作为短会话的兜底
                self.active_user_entry_ids =
                    super::fork::collect_path_user_ids(&tree, leaf.as_deref());
                self.apply_entry_ids();
                self.branch_tree = Some((tree, leaf));
            }
        } else if command == "fork" || command == "clone" {
            // clone = 整段复制（rpc clone → fork at leaf），与 fork
            // 的落地动作完全一样
            self.on_fork_response(success, error.as_deref(), cx);
        } else if command == "get_messages" && success {
            if let Some(data) = &data {
                let rpc_msgs = data["messages"].as_array().cloned().unwrap_or_default();
                // 系统提示词 + 工具声明：pi 0.86+ 把它们写进 transcript
                // 的 system 消息（sections / toolsAdded），replay 是唯一读法
                // （pi-ai transcript.js；pi-web 的 System/Tools 面板同源）。
                // 快照是权威源：折算器整表重建后重放（live 流式追加的增量
                // 以快照为准对齐）。在叶子链修复之前算——那份回退只喂显示
                // 用的消息。
                let mut fold = pi_link::transcript::TranscriptFold::new();
                for e in &rpc_msgs {
                    fold.apply(e);
                }
                self.sys_fold = Some(fold);
                self.replay_system(cx);
                // leaf-chain repair: pi anchors its restored leaf at the
                // last entry of ANY type; a mis-parented custom entry
                // (plan-mode-state 实测) strands whole turns off the
                // chain and get_messages comes back short. Rebuild from
                // the file anchored at the last message entry instead.
                // 秒开深度优化（pi-flash-2o92）：全文重读是 O(会话大小)
                // 的主线程冻结源（20MB 上限下 ~300ms+）——改后台线程
                // 执行，期间维持现有显示（tail 预渲染），落地后磁盘链
                // 赢则换入、落败则执行权威投影（同守卫下无陈旧回退）。
                self.last_rpc_msg_count = Some(rpc_msgs.len());
                // leaf-repair 只增强、不闸门（pi-flash-9eck）：needle 计数有
                // 假阳性，先把 RPC 权威投影上屏放行（空尾窗的老洪泛会话不能
                // 再等一轮全文件重读才看到内容）；后台磁盘链更长才整表换入，
                // 落败无需动作——权威投影已在屏上。
                let short = rpc_msgs.len() < self.disk_msg_count && self.file.is_some();
                // 048-P2c 追踪：真机上磁盘链换入未发生，三条日志定位断在哪环
                eprintln!(
                    "[leaf-repair] get_messages rpc={} disk_count={} file={} short={}",
                    rpc_msgs.len(),
                    self.disk_msg_count,
                    self.file.is_some(),
                    short
                );
                let rpc_len = rpc_msgs.len();
                self.project_rpc_messages(rpc_msgs, cx);
                if short {
                    self.spawn_leaf_repair(rpc_len, self.messages.len(), None, cx);
                }
            } else {
                // 快照缺 data：没有可投影的内容，加载页放行（真空会话语义，
                // 2026-11-07）——不能让打开永远钉在「会话载入中…」
                self.messages_loaded = true;
            }
            self.status = status_line(true, "resumed");
        } else if command == "get_messages" {
            // 失败响应：加载页放行（回退空会话页 + 状态条报错，不无限加载）
            self.messages_loaded = true;
        } else if command == "compact" {
            // 手动压缩（圆环弹窗按钮/斜杠命令）：response 在摘要 LLM
            // 完成后才回（带 summary/usage）——清防连点标志并重拉
            // stats/messages（compaction 卡片 + 上下文环跟着变）
            self.compacting = false;
            if success {
                self.refresh_state();
                if let Some(s) = self.agent.session.as_ref() {
                    let _ = s.send(&Command::GetMessages);
                }
                // 090：压缩期间扣住的本地队列（flush 复核 compacting
                // 会跳过），压缩收尾这里补发队首
                self.flush_local_queue(cx);
                // 压缩前后 token 对比（response data 有 tokensBefore/
                // estimatedTokensAfter，pi agent-session.js compactResult）
                let data_ref = data.as_ref();
                let before = data_ref.and_then(|d| d["tokensBefore"].as_u64());
                let after = data_ref.and_then(|d| d["estimatedTokensAfter"].as_u64());
                // 内核对压缩后窗口的投影估算落 runtime（bd pi-flash-sdja）：
                // 压缩后无新响应期间 getContextUsage 报 null，面板/圆环
                // 兑现这个数（与 toast 同源同数），不再顶压缩前旧值
                self.post_compact_tokens = after;
                let detail = match (before, after) {
                    (Some(b), Some(a)) if b > 0 => format!("（{b} → {a} tokens）"),
                    _ => String::new(),
                };
                let msg = format!("{}{}", tr("slash.compact_done"), detail);
                self.notify_toast(msg, cx);
            } else {
                // pi 拒绝场景要有出口：会话太小（Nothing to compact）/
                // 已压缩过（Already compacted）/摘要 LLM 出错——此前
                // 写进无渲染死字段，用户视角就是「压缩毫无反应」
                let msg = format!(
                    "{}: {}",
                    tr("slash.compact_failed"),
                    error.unwrap_or_default()
                );
                self.notify_toast(msg, cx);
            }
        } else if command == "bash" {
            // `!` shell 命令最终结果（流式增量已就地追加；这里回填
            // 退出码/截断/取消并点亮完成态）。失败响应（会话忙被 pi
            // 拒等）同样要收尾乐观卡片，否则「执行中」永不消失。
            let result = if success {
                data.map(|d| pi_link::protocol::BashResult::parse(&d))
                    .unwrap_or_default()
            } else {
                pi_link::protocol::BashResult {
                    output: error.clone().unwrap_or_default(),
                    exit_code: Some(1),
                    ..Default::default()
                }
            };
            self.finalize_bash(result, cx);
        } else if command == "clear_queue" && success {
            // abort 的配对撤回（根因见 abort_stream 注释）：response
            // data 携带被撤下的未投递原文 {steering:[..], followUp:[..]}。
            // 分流（2026-10-20 验收修订）：
            // - **已乐观上屏的**（pending_echoes 命中）= 用户视角
            //   「已发送」——气泡**保留**、文本不回编辑器（回输入框
            //   会把发出去的话原样弹回，真机验收否掉；转排队卡同理）。
            //   它确实没进模型上下文，快照重读后气泡自然消失；↑ 历史
            //   里仍有原文可捞回。
            // - 从未上屏的（090 后只剩 pif-ui 自动化残留）：删乐观
            //   气泡兜底 + 文本回填输入框（14e6059 语义）。
            let d = data.unwrap_or(serde_json::Value::Null);
            let mut recalled: Vec<String> = Vec::new();
            for key in ["followUp", "steering"] {
                if let Some(arr) = d.get(key).and_then(|v| v.as_array()) {
                    for t in arr {
                        if let Some(s) = t.as_str() {
                            if !s.is_empty() {
                                recalled.push(s.to_string());
                            }
                        }
                    }
                }
            }
            if !recalled.is_empty() {
                let mut dropped = 0usize;
                let mut editor_recalled: Vec<String> = Vec::new();
                for text in &recalled {
                    if let Some(ix) = self.pending_echoes.iter().position(|p| p.text == *text) {
                        // 已上屏：摘 pending_echoes（不会再回显），气泡留
                        self.pending_echoes.remove(ix);
                        dropped += 1;
                    } else {
                        // 未上屏：删乐观气泡兜底（同文匹配口径与回显臂
                        // 一致）+ 回编辑器
                        if let Some(ix) = self.messages.iter().rposition(|m| {
                            m.role == Role::User
                                && m.text_len() == text.len()
                                && m.plain_text().as_ref() == text
                        }) {
                            self.messages.remove(ix);
                        }
                        editor_recalled.push(text.clone());
                    }
                }
                if !editor_recalled.is_empty() {
                    // 锚点可能指着被删的气泡：按「重读后」口径重锚
                    self.restore_anchor_after_reload();
                    self.status = crate::i18n::tf(
                        "status.recalled_queued",
                        &[("count", editor_recalled.len().to_string())],
                    );
                    // pi 侧撤回的条目不带附件（附件随消息入队即消费），
                    // images 恒空；本地队列的撤回（090 abort）才有附件
                    cx.emit(SessionEvent::RecallInput {
                        text: editor_recalled.join("\n\n"),
                        images: Vec::new(),
                    });
                }
                if dropped > 0 {
                    self.status =
                        crate::i18n::tf("status.steer_dropped", &[("count", dropped.to_string())]);
                    cx.notify();
                }
            }
        } else if command == "prompt"
            && success
            && data
                .as_ref()
                .and_then(pi_link::protocol::prompt_disposition)
                == Some("handled")
        {
            // 扩展命令 / 输入 handler 吃掉了 prompt（#7「装了扩展，
            // 使用的时候会话页面卡住了」）：pi 对这类输入**不开 run**
            // ——没有 agent_start / 同文回显 / agent_settled 可等，
            // wire 上只有命令自己的 UI 事件（extension_ui_request/
            // extension_error，ext_ui 已渲染）+ 本 response。
            // handled 无条件收场命令相位：`agent_running` 为 true 可能
            // 只是**上一轮**还在跑（用户在 agent 跑着时发的命令），
            // 拿它挡住 = 行永远卡在「执行扩展命令中」（真机回归）。
            // handler 自己 sendMessage 引出真轮的情形：AgentStart 先于
            // 本 response 到达（同管道序），`phase_waiting` 由真轮接管。
            self.settle_command_phase(cx);
        } else if success {
            self.status = format!("{command} ok");
        } else if command == "prompt" {
            self.status = format!("prompt failed: {}", error.unwrap_or_default());
            // 发送失败：等待行不能一直转下去；锚点也无从跟随
            self.phase_waiting = false;
            self.phase_command = false;
            // **不清 pending_echoes**：prompt 被拒（鉴权/无模型）时 pi
            // 侧队列原封不动——之前排队的消息仍会在下一轮跑完时回
            // 显，届时还要靠 pending_echoes 去重（清了就是「排队气泡
            // 几分钟后又冒出一条」的重复气泡）。
            self.pager.release();
            // 发送失败 = 本轮未跑成，红点
            self.turn_error = true;
            // preflight 拒绝（无鉴权/无模型）= 什么都没落盘，撤伪标签
            if !self.try_bind_reported_file(cx) {
                cx.emit(SessionEvent::PendingTab(None));
            }
        } else if command == "follow_up" || command == "steer" {
            // 排队/插话被 pi 拒（扩展命令不允许排队、输入被
            // handler 消费掉、无可用模型…）：`PiSession::send` 只写 stdin
            // 不等应答，拒信是**异步**回来的，所以不能在发送帧上
            // 就判死。乐观气泡**留着**（用户还看得见自己写了什么，
            // 不算静默丢失），这里只负责出声原因。
            self.status = format!(
                "{}: {}",
                tr("status.queued"),
                error.unwrap_or_else(|| "—".into())
            );
        } else {
            self.status = format!("{command} failed: {}", error.unwrap_or_default());
        }
        true
    }
}

/// pi `set_model` 拒绝串 → 过期目录场景的 (provider, modelId)。
///
/// 只识别 "Model not found: p/id"（rpc-mode.js 在可用快照里 find 不到时
/// 的拒绝文案，钉版 1.5.2 稳定；vendor 升级复核点：这串变了兜底就退化成
/// 只报错，无害）。其余拒绝（"No API key for p/i" 等）返回 None——重绑
/// 救不了那些，spawn 的 `--model` 解析失败还会静默回落默认模型。商 id
/// 不含 `/`，模型 id 可能含（openrouter `thinkingmachines/inkling-2-small`），
/// 所以 `split_once` 取商。
fn stale_model_from_error(error: &str) -> Option<(String, String)> {
    let rest = error.strip_prefix("Model not found: ")?.trim();
    let (provider, id) = rest.split_once('/')?;
    if provider.is_empty() || id.is_empty() {
        return None;
    }
    Some((provider.to_string(), id.to_string()))
}

/// mux 拒绝串：sid 不在 mux 表（池换车 / 幂等重建窗口 / 会话摘除，
/// pi-flash-7f3d 真机串「Unknown session: <会话文件路径>」）。与
/// [`stale_model_from_error`] 不同：不携带模型信息，重绑依赖 select_model
/// 已落的 pending_model。
fn unknown_session_error(error: &str) -> bool {
    error.starts_with("Unknown session")
}

#[cfg(test)]
mod stale_model_tests {
    use super::{stale_model_from_error, unknown_session_error};

    #[test]
    fn parses_not_found_with_slashed_model_id() {
        // openrouter 模型 id 自带 `/`：商取第一段，其余全归模型 id
        let got =
            stale_model_from_error("Model not found: openrouter/thinkingmachines/inkling-2-small");
        assert_eq!(
            got,
            Some((
                "openrouter".into(),
                "thinkingmachines/inkling-2-small".into()
            ))
        );
    }

    #[test]
    fn parses_not_found_with_plain_id() {
        assert_eq!(
            stale_model_from_error("Model not found: zai/glm-5.3-flash"),
            Some(("zai".into(), "glm-5.3-flash".into()))
        );
    }

    #[test]
    fn rejects_auth_and_other_errors() {
        // auth 缺失：重绑救不了，不兜底
        assert_eq!(stale_model_from_error("No API key for openrouter/x"), None);
        assert_eq!(stale_model_from_error(""), None);
        assert_eq!(stale_model_from_error("Model not found: noprov"), None);
        assert_eq!(stale_model_from_error("Model not found: /id"), None);
    }

    #[test]
    fn unknown_session_matches_mux_rejection_prefix() {
        // pi-flash-7f3d 真机串（mux 侧 sid 未注册拒绝）
        assert!(unknown_session_error(
            "Unknown session: C:\\Users\\x\\.pi\\agent\\sessions\\a.jsonl"
        ));
        assert!(!unknown_session_error("Model not found: zai/glm-5.3-flash"));
        assert!(!unknown_session_error(""));
    }
}
