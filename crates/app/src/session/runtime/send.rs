//! 发送路径：composer 发送/引导/排队（send_input / steer_input /
//! follow_up_input）、乐观上屏、abort 配对撤回、扩展/MCP 空闲重绑。
//! `!` bash 三件套在 bash.rs；斜杠/模型/思考/压缩在 actions.rs。

use gpui::Context;
use pi_link::protocol::{Block, Command};

use crate::i18n::tr;
use crate::session::messages::{Msg, Role};

use super::*;

impl SessionRuntime {
    /// 用户动作终局的统一反馈（zi2s.5 收编）：写 r.status（automation 快照
    /// 可见）+ 冒泡 [`SessionEvent::Toast`]（Chat 侧 status_toast，唯一用户
    /// 可见提示位）。runtime 层所有「要让用户知道」的终局都走这里，别再裸
    /// 写 `self.status = ...`——那是个无渲染死字段（真机验收实踩）。
    pub(crate) fn notify_toast(&mut self, msg: String, cx: &mut Context<Self>) {
        self.status = msg.clone();
        cx.emit(SessionEvent::Toast(msg));
        cx.notify();
    }

    /// 发送后进 ↑ 历史：**上限截断**。此前无上限——长会话里每次发送的全文
    /// （含粘贴的大段日志）都永久留底，内存随消息条数线性涨，且
    /// `with_active_editor` 每次收发还要整体 clone 两份（per-send O(历史)）。
    /// 100 条足够 ↑ 回溯；完整记录在会话文件里，这里只是输入历史。
    /// 去重/空文本判定由调用方负责（各发送路径口径不同）。
    pub(crate) fn remember_input(&mut self, text: String) {
        const INPUT_HISTORY_CAP: usize = 100;
        self.history.push(text);
        if self.history.len() > INPUT_HISTORY_CAP {
            let excess = self.history.len() - INPUT_HISTORY_CAP;
            self.history.drain(..excess);
        }
    }

    /// RPC 门面：session/runtime/ 域外的文件一律经此发送，不直摸
    /// `agent.session`——进程在场与否、wire 细节都收在 runtime 内部。
    /// 返回 false = 无进程（草稿/已断），调用方按需降级。
    pub(crate) fn rpc(&self, cmd: &Command) -> bool {
        match &self.agent.session {
            Some(s) => s.send(cmd).is_ok(),
            None => false,
        }
    }

    /// 同 [`Self::rpc`] 但带回执关联 id（031-1 /plan 防哑弹：response 按 id
    /// 校验 disposition）。无进程（草稿/断线）返回 None。
    pub(crate) fn rpc_id(&self, cmd: &Command) -> Option<String> {
        self.agent.session.as_ref().and_then(|s| s.send(cmd).ok())
    }

    /// steer（中断当前运行并立即注入）。090 起两个入口：设置「插话」模式下
    /// composer 的 Enter，与 queue 模式下卡片「立即」/Ctrl+Enter 的显式插话
    /// （pif-ui `session.steer` 自动化也走这里）。乐观上屏与翻页和 prompt/
    /// 排队发送一致——发送帧气泡钉视口顶，不等回显。
    /// 走 prompt + streamingBehavior:"steer"（pi-web onPromptWithStreamingBehavior
    /// parity）：排队与否由 pi 原子判定；裸 steer 落在空闲 agent 的 steering
    /// 队列里同样会滞留到下一轮中途才插话。
    /// 插话模式 Enter / queue 模式 Ctrl+Enter / pif-ui `session.steer`——
    /// **打断投递**（2026-10-20 用户定稿规则 3：立即 = 中止当前 agent 轮次、
    /// 重新下达指令）。运行中 abort 当前回复、本条立刻作为新一轮发出；空闲
    /// 直接开跑。机制见 queue.rs `interrupt_deliver`。
    pub(crate) fn steer_input(&mut self, cx: &mut Context<Self>) {
        // 只读观察窗无输入通道（同 send_input 兜底闸）
        if self.observer {
            return;
        }
        // 压缩锁：UI 已锁死，这里是绕过 UI 调用的兜底
        if self.compacting {
            return;
        }
        self.interrupt_from_composer(cx);
    }

    /// 乐观上屏（prompt/排队共用，pi-web optimistic user message parity）：
    /// 气泡立即显示，RPC 回显经 pending_echo 去重就地升级。`pin` = 是否发言
    /// 钉顶（page_turn）——**空闲普通发送**钉顶；打断投递传 false：不翻页，
    /// 消息跟在流后面、视图保持贴底跟随（2026-10-20 用户定稿「打断消息
    /// 不要刷屏，跟在流后面」）。`pin` 记进 pending_echo 随条目走：回显到
    /// 达（message_start user）按同一决定行事，不再无条件补一次 page_turn。
    pub(crate) fn optimistic_send(&mut self, text: String, pin: bool, cx: &mut Context<Self>) {
        // 流看门狗自动重发的原料：只记真正的用户 prompt（斜杠命令不记——
        // 命令无模型流，卡死重发语义不适用）。所有发送路径（空闲/队列
        // flush/打断槽）都汇入本漏斗，盖一处即全覆盖。
        if !text.starts_with('/') {
            self.last_sent_prompt = Some(text.clone());
            // 新的用户动作链：自动重发机会重置（防 stall→resend→stall 死循环
            // 的闸只限同一链一次）
            self.stall_resend_used = false;
        }
        // 斜杠命令相位（pi-web isSlashCommandPrompt parity）：命令 handler
        // 在跑时等待行文案与模型无关（#7）；AgentStart / handled 回执时复位
        let is_command = text.starts_with('/');
        // 伪标签：还没绑定会话文件的 draft，乐观发送的同一帧就在侧栏挂标
        // 签（真标签要等 pi 落盘 + 磁盘扫描，进程冷启 1-3s）。prompt/排队/
        // 远程插件各入口共用本漏斗；已绑定会话被 file 守卫挡掉。
        if self.file.is_none() {
            let preview = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or_default()
                .to_string();
            cx.emit(SessionEvent::PendingTab(Some(preview)));
        }
        self.pending_echoes.push(PendingEcho {
            text: text.clone(),
            pin,
        });
        // 新用户 prompt 出发：看门狗黄字装填作废（防上一轮 settled 晚到时
        // 把标打到别的轮上）；装填的兑现窗口 = fire..AgentSettled
        self.stall_mark = None;
        self.messages.push(Msg {
            stall_notice: None,
            role: Role::User,
            bash: None,
            blocks: vec![Block::Text {
                content_index: 0,
                text,
            }],
            usage: None,
            entry_id: None,
            ts: Some(crate::services::format::now_ms()),
            end_ts: None,
            stop_reason: None,
            error_message: None,
            custom_type: None,
            custom_display: true,
            details: None,
            model: None,
        });
        self.phase_waiting = true;
        // 斜杠命令相位（pi-web isSlashCommandPrompt parity）：等待行文案用
        // 「执行扩展命令中」而非「正在等待模型」。收场**只认** pi 的
        // `response:prompt{disposition:"handled"}`——rpc-mode 的 prompt 是
        // fire-and-forget，但 `preflightResult("handled")` 在
        // `await command.handler()` 之后才发（agent-session.js），语义等价
        // pi-web 的 prompt_done。不要在这里再造「静默 N 秒当收场」的看门狗：
        // 那与真实在途状态无关，只会让弹窗关闭后多挂几秒、或误杀后台 handler。
        self.phase_command = is_command;
        // 钉顶：新用户消息立即钉视口顶、历史滚出屏，不等回显不等 bounds
        // （page_turn 内部完成 sync 落账）。不钉顶（打断投递）：notify_list
        // 做结构同步即可，视口停在贴底跟随位，消息自然跟在流尾部
        if pin {
            let ix = self.messages.len() - 1;
            let msgs = self.messages.len();
            let phase = self.phase_row_visible();
            self.pager.page_turn(ix, msgs, phase);
        } else {
            self.notify_list(cx);
        }
        cx.notify();
    }

    /// 排队消息（**路收窄**：仅 pif-ui 自动化；composer 走 send_input）。命令
    /// 与 send_input 同一付：prompt + streamingBehavior:"followUp"——排队与否
    /// 由 pi 原子判定（见 protocol.rs Prompt 注释的滞留队列竞态）。
    ///
    /// 三条硬要求（上一版踩过的坑）：
    /// 1. **先上屏再发**——pi 的 `followUp` 只入队 + 发 queue_update，等到
    ///    下一轮 turn 边界才 emit message_start(user)；不上屏就是“打字被
    ///    吞了”的观感；
    /// 2. **发成功才清输入**——上一版 `let _ = session.send(..)` 丢弃返回 +
    ///    无条件 `input.clear()`，pi 侧拒绝（`/ext-cmd` 扩展命令不允许排队、
    ///    输入被扩展 handler 消费、进程不在）时内容静默蒸发；
    /// 3. **失败保留草稿**并写 status（同 send_input 的 Err 口径）。
    pub(crate) fn follow_up_input(&mut self, cx: &mut Context<Self>) {
        // 压缩锁：UI 已锁死，这里是绕过 UI 调用的兜底
        if self.compacting {
            return;
        }
        // 同 send_input：pi 1.11.0 起文件工具不剥 `@`，发送前剥（本路径无 bash 分支）
        let text = crate::services::at_file::strip_at_mentions(self.input.trim(), &self.cwd);
        if text.is_empty() && self.pending_images.is_empty() {
            return;
        }
        let Some(session) = &self.agent.session else {
            self.status = tr("status.disconnected").into();
            cx.notify();
            return;
        };
        let images: Vec<serde_json::Value> = self
            .pending_images
            .iter()
            .map(|img| {
                serde_json::json!({
                    "type": "image", "data": img.data_b64, "mimeType": img.mime
                })
            })
            .collect();
        match session.send(&Command::Prompt {
            message: text.clone(),
            images,
            streaming_behavior: Some("followUp".into()),
        }) {
            Ok(_) => {
                if !text.is_empty() && self.history.last().map(|h| h != &text).unwrap_or(true) {
                    self.remember_input(text.clone());
                }
                self.history_ix = None;
                self.input.clear();
                self.pending_images.clear();
                self.status = tr("status.queued").into();
                // 技能命令不做乐观回显（pi-web parity）：RPC 回显的是展开信封
                // 文本，乐观插入裸 "/skill:xxx" 会多出一条重复气泡
                if !text.is_empty() && !text.starts_with("/skill:") {
                    self.optimistic_send(text, true, cx);
                }
            }
            Err(e) => {
                // 排队被拒：草稿与附件原样留着，用户改完能重发
                self.status = e;
            }
        }
        cx.notify();
    }

    /// 停止（rpc abort + clear_queue 配对）。
    pub(crate) fn abort_stream(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &self.agent.session {
            let _ = session.send(&Command::Abort);
            // **abort 必须配对 clear_queue**：pi 的 abort 只掐当前 run，不清
            // followUp/steering 队列——已排队未投递的消息留在队列里，下一轮
            // 跑完时被 would-stop drain 冲出来当新轮执行（「停止后消息又自己
            // 执行了一遍」，2026-10-19 会话 01a1564b 实证）。clear_queue 把
            // 它们撤下，response 回传原文（{steering,followUp}），由
            // clear_queue response 臂删乐观气泡 + 回填输入框。
            let _ = session.send(&Command::ClearQueue);
        }
        // 090 定批：**本地队列全部退回编辑器**（文本不丢，改完可再发）——
        // 与 pi 侧 clear_queue 撤回同一「回填编辑器」口径。queue 模式下
        // composer 消息不再进 pi 队列，这里撤的是本地扣住的条目；两条撤回
        // 通路（clear_queue response 异步 / 本地同步）互不重叠。
        let (recalled, images) = self.restore_queue_to_editor();
        if !recalled.is_empty() || !images.is_empty() {
            cx.emit(SessionEvent::RecallInput {
                text: recalled,
                images,
            });
        }
        self.stream_started = None;
        // 看门狗装填作废：用户手动停止 = 收回控制权，AgentSettled 不得再
        // 自动重发（ESC 语义优先）
        self.stall_resend = None;
        self.model_stream_active = false;
        // 与 interrupt_deliver 同款在途竞态：Esc 停止后旧流残包仍在管道里，
        // 紧接着的发送（乐观气泡）后面不得长出旧内容（stream_cut 字段注释）
        self.stream_cut = true;
        // 中止：等待行立即收起（不等 agent_settled）
        self.phase_waiting = false;
        self.phase_command = false;
        // pending_echoes **不在此清**：撤回的条目由 clear_queue response 臂
        // 随气泡一起摘（response 异步回来）；已被投递的条目回显时正常消费。
        // 中止即「不在跑」：状态槽转圈 / composer 停止按钮都读 agent_running，
        // 若 pi 的终止事件迟到或压根不来（进程被掐），不就地复位就会永久显示
        // 运行中——同一条「立即收起」语义。退避窗随中止取消（pi abortRetry
        // 同款，不取消则等待行会多转一段已不存在的倒计时）
        self.agent_running = false;
        self.retry_backoff = None;
        if let Some(s) = self.state.as_mut() {
            s.is_streaming = false;
        }
        self.notify_list(cx);
        cx.notify();
    }

    /// 「回到最新」按钮（pi-web scrollToBottom）：钉顶期回锚点顶，跟尾期交还
    /// 贴底胶水（目标选取见 [`ChatList::jump_to_bottom`]，那里有跟尾期不能用
    /// 锚点顶的完整因果）。
    pub(crate) fn scroll_to_bottom(&mut self) {
        self.pager.jump_to_bottom();
    }

    /// 整表重读（`get_messages` / 会话文件重读）之后恢复锚点，**不要**无条件
    /// `release`：工具预设换绑就是一次 `GetMessages`，退役锚点会让「等待模型
    /// 响应」等短内容连同刚上翻的历史一起掉回屏底（用户实测）。锚点仍指着一条
    /// 用户消息就原样保留；否则按「最后一条用户消息」重锚；确实找不到才退役。
    pub(super) fn restore_anchor_after_reload(&mut self) {
        if !self.pager.anchor_active() {
            return;
        }
        let msgs = self.messages.len();
        let phase = self.phase_row_visible();
        let valid = self
            .pager
            .anchor_ix()
            .filter(|ix| self.messages.get(*ix).is_some_and(|m| m.role == Role::User));
        if let Some(ix) = valid {
            self.pager.reanchor(ix, msgs, phase);
        } else if let Some(ix) = self.messages.iter().rposition(|m| m.role == Role::User) {
            self.pager.reanchor(ix, msgs, phase);
        } else {
            self.pager.release();
        }
    }

    /// 040/043/044：picker/MCP/子代理开关任意时刻确认的变更，空闲发送
    /// （或 090 flush）开始前生效——换包集必须重绑进程（RPC 无运行时切
    /// 换；MCP 清单/扩展挂载活进程也不会自己重读），`--session` 复接不
    /// 丢消息。返回 false = 重绑 spawn 失败，调用方放弃本次发送。
    pub(crate) fn rebind_pending(&mut self, cx: &mut Context<Self>) -> bool {
        if self.agent_running {
            return true; // 运行中不重绑（下一轮空闲时再生效）
        }
        let pending_ext = self.pending_ext_sources.take();
        if pending_ext.is_none() && !self.pending_mcp_reload && !self.pending_subagents_reload {
            return true;
        }
        self.pending_mcp_reload = false;
        self.pending_subagents_reload = false;
        if let Some(list) = pending_ext {
            self.ext_sources = list;
            if let Some(p) = pi_link::session_ext::store_path() {
                // 同勾选面板写入口：保路径型条目（插件挂载通道），勿整表覆写
                let _ = pi_link::session_ext::write_for_preserving_mounts(
                    &p,
                    &self.key,
                    &self.ext_sources,
                );
            }
        }
        if !self.spawn_attached(cx) {
            return false;
        }
        if let Some(s) = &self.agent.session {
            let _ = s.send(&Command::GetMessages);
        }
        self.refresh_state();
        true
    }

    pub(crate) fn send_input(&mut self, cx: &mut Context<Self>) {
        // 只读观察窗无输入通道（044-0）：子代理由主 agent 独占管理，这里
        // 再发一条 = 第二驱动（分叉账本/双花 token）。composer 已隐藏，
        // 这是 pif-ui 自动化等非 UI 入口的兜底闸。
        if self.observer {
            return;
        }
        // 压缩锁：UI 已锁死，这里是绕过 UI 调用的兜底
        if self.compacting {
            return;
        }
        let text = self.input.trim().to_string();
        // 空文本+图片可发送（pi-web handleSend：!msg && !images 才拦）
        if text.is_empty() && self.pending_images.is_empty() {
            return;
        }
        // 040/043：空闲发送前生效的扩展/MCP 重绑（抽取件，flush 也走）
        if !self.rebind_pending(cx) {
            return;
        }
        if !self.ensure_spawned(cx) {
            return;
        }
        if self.agent.session.is_none() {
            self.status = tr("status.disconnected").into();
            cx.notify();
            return;
        }
        // `!` / `!!` shell 命令（031）：不经 prompt/插话，走 rpc bash。
        // 带图片时 ! 只当普通文本（pi-web bashMode 需无附件）。
        if self.pending_images.is_empty() && text.starts_with('!') {
            self.send_bash(&text, cx);
            if self.bash_running {
                // 与普通消息同口径：进 ↑ 历史、清输入
                if self.history.last().map(|h| h != &text).unwrap_or(true) {
                    self.remember_input(text.clone());
                }
                self.history_ix = None;
                self.input.clear();
            }
            cx.notify();
            return;
        }
        // pi 1.11.0 起文件工具不再剥路径开头的 `@`（`@types/` 等真路径要能
        // 读），模型照抄 `read("@x")` 会 ENOENT 多一轮——发送前把 `@path`
        // 剥成 `path`（只剥磁盘上存在的路径；补全形态/菜单不动，见
        // at_file.rs）。放 bash 分支之后：`!` 命令走 rpc bash，`@` 是 shell 语义
        let text = crate::services::at_file::strip_at_mentions(&text, &self.cwd);
        // 规则 1+2（2026-10-20 终稿）：仅**运行中**才进缓冲（轮次结束自动
        // 发出；缓冲非空时 enqueue 内部拒绝）。空闲 = 直接发送，不经过缓冲
        // ——「前面没话」时缓冲毫无意义。
        if self.queue_mode() {
            if self.agent_running {
                self.enqueue_from_composer(text, cx);
                cx.notify();
                return;
            }
            let images: Vec<serde_json::Value> = self
                .pending_images
                .iter()
                .map(|img| {
                    serde_json::json!({
                        "type": "image",
                        "data": img.data_b64,
                        "mimeType": img.mime
                    })
                })
                .collect();
            let cmd = Command::Prompt {
                message: text.clone(),
                images,
                // pi 原子判定：恰有 run 溜进（AgentEnd..Settled 续跑窗）时
                // pi 侧 followUp 接住，与本任务同源
                streaming_behavior: Some("followUp".into()),
            };
            match self.agent.session.as_ref().map(|s| s.send(&cmd)) {
                Some(Ok(_)) => {
                    if !text.is_empty() && self.history.last().map(|h| h != &text).unwrap_or(true) {
                        self.remember_input(text.clone());
                    }
                    self.history_ix = None;
                    self.input.clear();
                    self.pending_images.clear();
                    self.status = "running".into();
                    // 技能命令不做乐观回显（pi-web parity）
                    if !text.is_empty() && !text.starts_with("/skill:") {
                        self.optimistic_send(text, true, cx);
                    }
                }
                Some(Err(e)) => self.status = e,
                None => {}
            }
            cx.notify();
            return;
        }
        // steer 模式（规则 3）：显式插入 = **打断**——中止当前轮次，草稿立刻
        // 作为新一轮指令发出（空闲同样直接开跑），不再走 pi steer 注入通道。
        self.interrupt_from_composer(cx);
        cx.notify();
    }
}
