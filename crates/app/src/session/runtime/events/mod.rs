//! 运行时事件分发：on_event 主分发器（Agent 轮次臂 + 压缩/重试/扩展等
//! 小臂）、轮结算与 phase/通知小件。Response 命令回执臂在 response.rs，
//! 消息流三臂在 stream.rs，RPC 泵（consume_runtime_events）epoch 守卫在
//! pump.rs。

use gpui::Context;
use pi_link::protocol::Block;

use crate::i18n::tr;
use crate::session::messages::Role;

use super::*;

mod on_event;

impl SessionRuntime {
    /// 取走轮末待响旗（置 false 并返回原值）：TurnSettled 订阅方专用。
    pub(crate) fn take_turn_sound(&self) -> bool {
        self.turn_sound_pending.replace(false)
    }

    /// 轮末提示音（「其他」页开关）。`stream_started` 兼作「本轮在飞」的闩：
    /// AgentSettled 与 AgentEnd 是同一轮的两个终止事件、都会到达，所以在这里
    /// take 掉它就恰好响一次；abort_stream() 会清掉闩，用户中止的一轮静音。
    /// 闩消费后**只挂旗不响**：短促首拍/完整双音的分流要问 Chat 的统一后台
    /// 查询（子代理/异步任务是否还在跑），由 TurnSettled 订阅方选音。
    pub(super) fn settle_turn(&mut self) {
        if self.stream_started.take().is_some() && self.sound_on {
            self.turn_sound_pending.set(true);
        }
    }

    /// 进程死亡收尾：最后一条 assistant 消息里未回结果的工具卡就地落
    /// 错误态（红框 + 中断文案），不再永远转圈。其余块不动。
    pub(super) fn fail_dangling_tool_calls(&mut self) {
        let text = tr("messages.tool_interrupted").to_string();
        if let Some(m) = self.messages.last_mut() {
            if m.role == Role::Assistant {
                for b in m.blocks.iter_mut() {
                    if let Block::ToolCall {
                        result,
                        is_error,
                        args_partial,
                        result_arrived,
                        ..
                    } = b
                    {
                        if !*result_arrived {
                            *result_arrived = true;
                            *is_error = true;
                            *args_partial = false;
                            if result.is_empty() {
                                *result = text.clone();
                            }
                        }
                    }
                }
            }
        }
    }

    /// 从 [`Self::sys_fold`] 折算态产出刷新 `sys`（从未见过 system 消息时
    /// 保留旧值，维持「尚未加载」语义）；变了就发 Changed，让开着的信息
    /// 面板当场点亮。
    pub(super) fn replay_system(&mut self, cx: &mut Context<Self>) {
        if let Some(sys) = self.sys_fold.as_ref().and_then(|f| f.finish()) {
            let changed = match &self.sys {
                Some(prev) => prev.prompt != sys.prompt || prev.tools != sys.tools,
                None => true,
            };
            self.sys = Some(sys);
            if changed {
                cx.emit(SessionEvent::Changed);
            }
        }
    }

    /// 思考档对账：pi 的 `thinkingLevel` 是唯一真值（请求档会被模型能力
    /// 截断——deepseek-flash 只有 off/low/high/max，请求 `minimal` 实际是
    /// `low`）。override 只在不是 auto（None）时归一过来：它要跟 pi 同档，
    /// 否则菜单打勾与胶囊各说各话，respawn 的 `--thinking` 还会带着一个 pi
    /// 根本不支持的档。
    pub(super) fn reconcile_thinking_override(&mut self) {
        let Some(real) = self.state.as_ref().and_then(|s| s.thinking_level.clone()) else {
            return;
        };
        if self
            .thinking_override
            .as_deref()
            .is_some_and(|ov| ov != real)
        {
            self.thinking_override = Some(real);
        }
    }
}

impl SessionRuntime {
    /// pi-web ChatWindow agentRunning && !hasStreamingContent parity: the
    /// waiting/running row shows while no content is streaming — before the
    /// first assistant event (waiting) and during tool execution (running).
    pub(crate) fn phase_row_visible(&self) -> bool {
        (self.phase_waiting || self.agent_running) && !self.streaming_content
    }

    /// pi-web phaseLabel parity: running tool names derive from the last
    /// assistant message's unanswered tool calls; none pending = waiting.
    pub(crate) fn phase_label(&self) -> String {
        let tools: Vec<String> = self
            .messages
            .last()
            .filter(|m| m.role == Role::Assistant)
            .map(|m| {
                m.blocks
                    .iter()
                    .filter_map(|b| match b {
                        Block::ToolCall { name, result, .. }
                            if !name.is_empty() && result.is_empty() =>
                        {
                            Some(name.to_string())
                        }
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        match tools.len() {
            0 => {
                if self.phase_command {
                    // 斜杠命令在途（handler 还在跑：阻塞菜单/查询都算）：
                    // 语义与模型无关，不能谎报「正在等待模型」（#7）
                    tr("status.running_command").to_string()
                } else {
                    tr("status.waiting_model").to_string()
                }
            }
            1 => crate::i18n::tf("status.running_tool", &[("name", tools[0].clone())]),
            n if n <= 3 => crate::i18n::tf("status.running_tools", &[("names", tools.join(", "))]),
            n => crate::i18n::tf(
                "status.running_tools_with_extra",
                &[
                    ("names", tools[..2].join(", ")),
                    ("count", (n - 2).to_string()),
                ],
            ),
        }
    }

    /// 列表同步：结构手术（splice/reset）与翻页垫片结算全在 ChatList
    /// （chat_list.rs，pi-web useAgentSession 滚屏层的移植）。
    ///
    /// 带 33ms 节流门（2026-11-06 流式卡死修复 A2）：列内容类拍（pump 事
    /// 件 / bash 输出 / 外部追加观察 / 帧补账）统一最小间隔 ≈30fps 上限——
    /// 快流模型 100+ delta/s 时每条全窗失效会把前台队列塞满、输入饿死。
    /// 间隔未到置 pending，trailing timer 补一拍（事件停了最后一拍也能落
    /// 地）；pager.sync 按当前 messages 全量对账且幂等，推迟到补拍执行安
    /// 全。终端态（轮终/错误/进程死亡）不经本函数，照旧直拍。
    pub(crate) fn notify_list(&mut self, cx: &mut Context<Self>) {
        const NOTIFY_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(33);
        let now = std::time::Instant::now();
        if let Some(t) = self.notify_last {
            if now.duration_since(t) < NOTIFY_MIN_INTERVAL {
                if !self.notify_pending {
                    self.notify_pending = true;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(NOTIFY_MIN_INTERVAL).await;
                        let _ = this.update(cx, |rt, cx| {
                            rt.notify_pending = false;
                            rt.notify_last = Some(std::time::Instant::now());
                            rt.pager.set_agent_running(rt.agent_running);
                            rt.pager.sync(rt.messages.len(), rt.phase_row_visible());
                            rt.nav_dirty = true;
                            cx.notify();
                        });
                    })
                    .detach();
                }
                return;
            }
        }
        self.notify_last = Some(now);
        self.pager.set_agent_running(self.agent_running);
        self.pager
            .sync(self.messages.len(), self.phase_row_visible());
        // 消息变化（含流式 delta 路径）→ 导航摘要置脏，渲染帧惰性重建
        self.nav_dirty = true;
        cx.notify();
    }

    /// 清除复制反馈（032 恢复）：点亮 ~1.5s 后把 copy_flash 复位并重绘
    /// （pi-web copied-reset parity）。
    pub(crate) fn spawn_flash_clear(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |r, cx| {
                r.copy_flash = None;
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------- 034 状态项呈现时限

    /// 034 状态项呈现时限总开关（**模块内 const，默认关**——实测效果待定
    /// 2026-11-29；要开改 true）。关 = PF 原行为：全部非空条目常驻，无过滤
    /// 不排程（`arm_status_expiry` 首行即返，零 timer）；开 = 15s 呈现时限
    /// （渲染过滤 + 到点唤醒 timer，闲置会话准点消失）。
    pub(crate) const EXT_STATUS_TTL_ON: bool = false;

    /// 呈现时限窗长（`EXT_STATUS_TTL_ON` 开时生效）。
    pub(crate) const EXT_STATUS_TTL: std::time::Duration = std::time::Duration::from_secs(15);

    /// 渲染/自动化快照共用的可见状态项（开关关 = 全部非空条目原序返回；
    /// 开 = TTL 窗内非空条目。排序是各消费侧自己的事）。
    pub(crate) fn visible_ext_status(&self) -> Vec<(String, String)> {
        if !Self::EXT_STATUS_TTL_ON {
            return self
                .ext_status
                .iter()
                .filter(|(_, text, _)| !text.is_empty())
                .map(|(key, text, _)| (key.clone(), text.clone()))
                .collect();
        }
        ext_status_visible(
            &self.ext_status,
            std::time::Instant::now(),
            Self::EXT_STATUS_TTL,
        )
    }

    /// 状态项到点唤醒排程（**仅开关开启时生效**——off 首行即返，不产生任何
    /// timer）：只认未到期条目的最早 `写入+TTL`。过期条目留在数据面不摘，
    /// 排程若认它，min(at+TTL) 永远落在过去 → 0 延迟 timer → 醒来→notify→
    /// 重排→……busy 自旋把 app 钉死（首版事故 2026-11-29，修 =
    /// `next_status_expiry` 只排未来）。早于已排程才重排（SetStatus 落快照
    /// 后调用）；到点 notify 一次让渲染重过滤，随后重排；无未来到期即歇。
    /// 不存 Task 句柄——重复排程时旧 timer 照常醒来，凭
    /// `status_expiry_scheduled != Some(at)` 辨过期火警。持续刷新的键写入
    /// 本身触发渲染，timer 只是闲置会话准点消失的保险——同时至多一个存活
    /// timer，无轮询。
    pub(crate) fn arm_status_expiry(&mut self, cx: &mut Context<Self>) {
        if !Self::EXT_STATUS_TTL_ON {
            self.status_expiry_scheduled = None;
            return;
        }
        let Some(next) = next_status_expiry(
            &self.ext_status,
            std::time::Instant::now(),
            Self::EXT_STATUS_TTL,
        ) else {
            self.status_expiry_scheduled = None;
            return;
        };
        if self
            .status_expiry_scheduled
            .is_some_and(|scheduled| scheduled <= next)
        {
            return; // 已排的更早或相同：不动
        }
        self.status_expiry_scheduled = Some(next);
        let delay = next.saturating_duration_since(std::time::Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |r, cx| {
                if r.status_expiry_scheduled != Some(next) {
                    return; // 过期火警：更新的排程已接管
                }
                r.status_expiry_scheduled = None;
                if r.ext_status
                    .iter()
                    .any(|(_, _, at)| at.elapsed() >= Self::EXT_STATUS_TTL)
                {
                    cx.notify(); // 有条目过线：触发重绘让它消失
                }
                r.arm_status_expiry(cx); // 还有未到期条目 → 重排；没有 → 歇
            });
        })
        .detach();
    }
}
