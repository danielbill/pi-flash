//! 扩展 UI 协议动作（P2 归并自 ext_ui_actions.rs，自 ext_ui.rs 外移）：
//! on_ext_ui 分派 / 队列 / 应答 / 发送。

use crate::*;

impl Chat {
    // 034 ext notice 队列参数（pi-web NoticeShelf parity）：在屏上限 5 条、
    // 每条自成为队首起计 5s（NOTICE_VISIBLE_MS）。悬停暂停/退场动画 PF 无。
    const EXT_NOTICE_MAX_VISIBLE: usize = 5;
    const EXT_NOTICE_VISIBLE: std::time::Duration = std::time::Duration::from_millis(5000);

    /// 034 ext notice 入队（`ctx.ui.notify`）：右上向下堆叠，超出
    /// [`EXT_NOTICE_MAX_VISIBLE`] 即弹掉队首腾位（pi-web 满时把最老一条标
    /// 退场、新条进 pending——净效果同款 FIFO 牺牲最老一条，PF 无动画
    /// 直接弹）。
    pub(crate) fn ext_notice_push(&mut self, message: String, ty: u8, cx: &mut Context<Self>) {
        self.aux.ext_notice_seq += 1;
        if self.aux.ext_notices.len() >= Self::EXT_NOTICE_MAX_VISIBLE {
            self.aux.ext_notices.remove(0);
        }
        self.aux.ext_notices.push(crate::ext_ui::ExtNotice {
            id: self.aux.ext_notice_seq,
            message,
            ty,
            deadline: std::time::Instant::now() + Self::EXT_NOTICE_VISIBLE,
        });
        cx.notify();
    }

    /// 034 ext notice 队首到期 tick（120ms 泵驱动，不新增常驻 timer）：
    /// pi-web 只对最老一条计时同款——到期弹队首，下一条从现在重新计满 5s
    /// （「从成为队首起算」，堆叠越深活得越久）。返回有变动供泵合 dirty。
    pub(crate) fn ext_notice_tick(&mut self) -> bool {
        let mut dirty = false;
        while self
            .aux
            .ext_notices
            .first()
            .is_some_and(|n| n.deadline <= std::time::Instant::now())
        {
            self.aux.ext_notices.remove(0);
            if let Some(next) = self.aux.ext_notices.first_mut() {
                next.deadline = std::time::Instant::now() + Self::EXT_NOTICE_VISIBLE;
            }
            dirty = true;
        }
        dirty
    }

    // -----------------------------------------------------------------------
    // extension UI protocol (rpc-mode extension_ui_request surface)
    // -----------------------------------------------------------------------

    pub(crate) fn on_ext_ui(
        &mut self,
        req: pi_link::protocol::ExtensionUiRequest,
        cx: &mut Context<Self>,
    ) {
        use pi_link::protocol::ExtUiMethod;
        // 问卷流接管：ask_user_question 的整卷卡（ask_card.rs）。
        // 只拦截阻塞原语；未命中（无进行中问卷 / 题目不匹配）才落到下面的原 match。
        if matches!(
            req.method,
            ExtUiMethod::Select { .. } | ExtUiMethod::Input { .. }
        ) && self.ask_route_request(req.clone(), cx)
        {
            cx.notify();
            return;
        }
        match req.method {
            // 未知 method（zi2s.2）：不入阻塞队列、不弹窗——立刻回 cancelled
            // 让扩展 handler 的 await 落地（否则 pi 升级新增 UI 方法即永久
            // 阻塞，#7 同型卡死且界面零痕迹），eprintln 留痕到 app.log。
            ExtUiMethod::Unknown { method } => {
                eprintln!(
                    "[ext-ui] unknown extension ui method={method:?} id={} —— 已回 cancelled",
                    req.id
                );
                self.ext_send(
                    &pi_link::protocol::ExtensionUiRequest {
                        id: req.id.clone(),
                        method: ExtUiMethod::Unknown { method },
                    },
                    None,
                    None,
                    true,
                    cx,
                );
            }
            // 031-1 计划模式广播（必须在通用 SetStatus 之前拦下）：不入
            // 状态带（用户裁决：唯一 UI 指示 = 工具菜单条目，状态栏零额外
            // 信息），只投影到 runtime record；菜单勾选/弹窗数据都读它。
            ExtUiMethod::SetStatus {
                ref status_key,
                ref status_text,
            } if status_key == crate::mode::STATUS_KEY => {
                if let Some(b) = status_text
                    .as_deref()
                    .and_then(crate::mode::parse_plan_broadcast)
                {
                    self.rt().update(cx, |r, _| {
                        // 031-1 同步窗口期（草稿勾选意图未获扩展确认前）：
                        // 与意图相反的广播忽略（session_start 的 false 不能
                        // 覆盖用户勾选），意图由 spawn_attached 的同步命令
                        // 兑现，其广播与意图一致时在此收口。
                        if r.plan_sync_pending && b.enabled != r.plan_enabled {
                            return;
                        }
                        r.plan_sync_pending = false;
                        r.plan_enabled = b.enabled;
                        r.plan_pending = b.pending.filter(|s| !s.is_empty());
                    });
                    cx.notify();
                }
            }
            // 模型就地切换的结果广播（session/model_switch.rs）：必须在通用
            // SetStatus 之前拦下（JSON 载荷不入状态带）。只投影给在途的那一次
            // （provider/model 都匹配才算），其他来源的同名广播当没看见。
            ExtUiMethod::SetStatus {
                ref status_key,
                ref status_text,
            } if status_key == crate::session::model_switch::STATUS_KEY => {
                if let Some((provider, model, outcome)) = status_text
                    .as_deref()
                    .and_then(crate::session::model_switch::parse_outcome)
                {
                    self.rt().update(cx, |r, cx| {
                        let settle = r
                            .model_switch_inflight
                            .as_mut()
                            .filter(|f| f.matches(&provider, &model))
                            .map(|f| f.note_outcome(outcome));
                        match settle {
                            Some(s) => r.settle_model_switch(s, cx),
                            None => cx.notify(), // 不匹配或在途已清：当没看见
                        }
                    });
                    cx.notify();
                }
            }
            // 034 R7 档位广播（同上：不入状态带，只投影 runtime record）：gate
            // 扩展 session_start/切档后广播当前档位键——重启后 runtime 默认
            // custom，会话里存的可能是只读，以广播为准。草稿同步窗口期同
            // plan：与意图不同的广播忽略。
            ExtUiMethod::SetStatus {
                ref status_key,
                ref status_text,
            } if status_key == crate::session::tools_recipe::PRESET_STATUS_KEY => {
                if let Some(key) = status_text
                    .as_deref()
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                {
                    self.rt().update(cx, |r, cx| {
                        if r.preset_sync_pending && key != r.tools_preset {
                            return;
                        }
                        r.preset_sync_pending = false;
                        r.tools_preset = key.to_string();
                        cx.emit(session::runtime::SessionEvent::Changed);
                    });
                    cx.notify();
                }
            }
            ExtUiMethod::SetStatus {
                status_key,
                status_text,
            } => {
                // ANSI 剥离（zi2s.8）：rpc-mode 扩展拿真彩色主题，状态文本常
                // 带 SGR 序列，原样渲染是碎渣（pi-web PlainTextTheme parity）
                let status_text = status_text.map(|t| pi_link::protocol::strip_ansi(&t));
                // 034：状态项存**运行时**（per-session），漫染兜底走 retain
                // （空文本 = pi 的 setStatus(key, undefined) = 摘除）。
                match status_text {
                    Some(text) if !text.is_empty() => {
                        self.rt().update(cx, |r, cx| {
                            if let Some(item) =
                                r.ext_status.iter_mut().find(|(k, _, _)| *k == status_key)
                            {
                                item.1 = text;
                                // 034 呈现时限：写入即续命——持续刷新的键重计时
                                // 恒常驻，一次性通知从末次写入起算
                                item.2 = std::time::Instant::now();
                            } else {
                                r.ext_status
                                    .push((status_key, text, std::time::Instant::now()));
                            }
                            r.arm_status_expiry(cx); // 到点唤醒排程（只排未来到期）
                        });
                    }
                    _ => self
                        .rt()
                        .update(cx, |r, _| r.ext_status.retain(|(k, _, _)| *k != status_key)),
                }
                cx.notify();
            }
            ExtUiMethod::SetWidget {
                widget_key,
                widget_lines,
                placement,
            } => {
                let above = placement.as_deref() != Some("belowEditor");
                // ANSI 剥离同 setStatus（zi2s.8）
                let widget_lines: Option<Vec<String>> = widget_lines.map(|ls| {
                    ls.iter()
                        .map(|l| pi_link::protocol::strip_ansi(l))
                        .collect()
                });
                match widget_lines {
                    Some(lines) if !lines.is_empty() => {
                        if let Some(w) = self
                            .aux
                            .ext_widgets
                            .iter_mut()
                            .find(|(k, _, _)| *k == widget_key)
                        {
                            w.1 = lines;
                            w.2 = above;
                        } else {
                            self.aux.ext_widgets.push((widget_key, lines, above));
                        }
                    }
                    _ => self.aux.ext_widgets.retain(|(k, _, _)| *k != widget_key),
                }
                cx.notify();
            }
            ExtUiMethod::Notify {
                message,
                notify_type,
            } => {
                let ty = match notify_type.as_deref() {
                    Some("warning") => 1,
                    Some("error") => 2,
                    _ => 0,
                };
                // 034 通知队列（pi-web NoticeShelf parity）：入队即绘，到期
                // 由 120ms 泵收（见 ext_notice_push/tick）——此前单槽覆盖 +
                // 每次 push 各起独立 4s timer 互杀，多条只活最后一条，已废
                self.ext_notice_push(message, ty, cx);
            }
            ExtUiMethod::SetTitle { title } => {
                // 窗口标题映射（zi2s.9，pi-web document.title parity）：render
                // 帧 apply-diff 落 OS 标题（on_ext_ui 无 window 访问权）
                if self.aux.ext_title.as_deref() != Some(title.as_str()) {
                    self.aux.ext_title = Some(title);
                    cx.notify();
                }
            }
            ExtUiMethod::SetEditorText { text } => {
                self.composer.input = text;
                cx.notify();
            }
            blocking => {
                // Editor prefill / Input placeholder 由 `ext_show` 落进输入框
                self.ext_enqueue(
                    pi_link::protocol::ExtensionUiRequest {
                        id: req.id,
                        method: blocking,
                    },
                    cx,
                );
                cx.notify();
            }
        }
    }

    /// 阻塞请求入队（pi-web extension-ui-queue parity）：队头在屏，其余按
    /// 到达序排队。同 id 重发 = 原位替换（SSE 重放语义，RPC 管道不该发生，
    /// 防御性保留）；否则新请求入队，队头空则直接上屏。
    fn ext_enqueue(&mut self, req: pi_link::protocol::ExtensionUiRequest, cx: &mut Context<Self>) {
        if self.aux.ext_dialog.as_ref().is_some_and(|h| h.id == req.id) {
            self.aux.ext_dialog = Some(req);
            return;
        }
        if let Some(w) = self
            .aux
            .ext_dialog_waiting
            .iter_mut()
            .find(|w| w.id == req.id)
        {
            *w = req;
            return;
        }
        if self.aux.ext_dialog.is_none() {
            self.ext_show(req, cx);
        } else {
            self.aux.ext_dialog_waiting.push(req);
        }
    }

    /// 队头上屏（含 Input 的输入框预填配置，pi-web 到达时同款）；晋升等待
    /// 项时复用。
    fn ext_show(&mut self, req: pi_link::protocol::ExtensionUiRequest, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        if let pi_link::protocol::ExtUiMethod::Input { placeholder, .. } = &req.method {
            let placeholder = placeholder.as_ref().map(|p| SharedString::from(p.clone()));
            let input = self.aux.ext_input.clone();
            let weak_ok = weak.clone();
            input.update(cx, |ti, cx| {
                ti.set_placeholder(placeholder);
                ti.set_value(String::new(), cx);
                // Enter 提交（zi2s.6，pi-web input 对话框同语义）
                ti.set_on_submit(Box::new(move |v, cx| {
                    let _ = weak_ok.update(cx, |c, cx| {
                        c.ext_respond(Some(v.to_string()), None, false, cx)
                    });
                }));
            });
        } else if let pi_link::protocol::ExtUiMethod::Editor { prefill, .. } = &req.method {
            // 多行编辑器（zi2s.6）：prefill 带真实换行——editor 语义本就多行，
            // 单行 TextInput 渲染遇 `\n` 直接 panic（GPUI text 契约），曾折行
            // 保命；换 multiline 组件后保留原样
            let prefill = prefill.clone().unwrap_or_default();
            let input = self.aux.ext_editor_input.clone();
            let weak_ok = weak.clone();
            input.update(cx, |ti, cx| {
                ti.set_value(prefill, cx);
                // Enter 提交：多行模式组件已自插 "\n" 再发 PressEnter
                //（composer_input 同款剥法）——剥尾部换行后按提交值应答
                ti.set_on_submit(Box::new(move |v, cx| {
                    let submitted = v.strip_suffix('\n').unwrap_or(v);
                    let _ = weak_ok.update(cx, |c, cx| {
                        c.ext_respond(Some(submitted.to_string()), None, false, cx)
                    });
                }));
            });
        }
        self.aux.ext_dialog = Some(req);
        // 键盘高亮从头开始（zi2s.7；晋升等待项时同款）
        self.aux.ext_sel_ix = 0;
        // 新请求从顶部开始看（旧滚动位置不属于这个面板）
        self.aux
            .ext_dialog_info_scroll
            .set_offset(gpui::point(px(0.), px(0.)));
        self.aux
            .ext_dialog_op_scroll
            .set_offset(gpui::point(px(0.), px(0.)));
    }

    /// 会话浮层寄存恢复（switch_to 换手 · 放臂的扩展阻塞件分臂；寄存结构
    /// 见 session::runtime::SessionOverlay）：队头走 ext_enqueue 原路上屏
    /// （ext_show 重布防 Input placeholder / Editor prefill / Enter 提交
    /// 链），其余按原序回等待队。ext_show 有「sel_ix 归零 + 输入清零/
    /// prefill 覆盖」语义，所以键盘高亮与用户半截输入最后回灌。取走后
    /// 各槽置空态（调用方就地复用剩余字段）。
    pub(crate) fn ext_overlay_restore(
        &mut self,
        o: &mut crate::session::runtime::SessionOverlay,
        cx: &mut Context<Self>,
    ) {
        if let Some(head) = o.ext_dialog.take() {
            self.ext_enqueue(head, cx);
        }
        for w in std::mem::take(&mut o.ext_dialog_waiting) {
            self.ext_enqueue(w, cx);
        }
        let ext_input = std::mem::take(&mut o.ext_input);
        if !ext_input.is_empty() {
            let v = ext_input;
            self.aux.ext_input.update(cx, |ti, cx| ti.set_value(v, cx));
        }
        let editor = std::mem::take(&mut o.ext_editor_input);
        if !editor.is_empty() {
            self.aux
                .ext_editor_input
                .update(cx, |ti, cx| ti.set_value(editor, cx));
        }
        self.aux.ext_sel_ix = o.ext_sel_ix;
    }

    /// 停止/中止时取消全部在途扩展 UI（pi-web `rpc-manager abort` 的
    /// `extensionUiAbortController.abort()` parity）：阻塞请求逐个回
    /// `cancelled`，pi 侧 select/confirm/input 的 promise 立即落地，扩展
    /// handler 得以继续/退出。否则 handler 永久阻塞在弹窗上，prompt 的
    /// handled 回执永远不来——等待行挂到天荒地老（#7 的另一条尾巴）。
    pub(crate) fn ext_cancel_all(&mut self, cx: &mut Context<Self>) {
        let mut pending: Vec<pi_link::protocol::ExtensionUiRequest> = Vec::new();
        if let Some(req) = self.aux.ext_dialog.take() {
            pending.push(req);
        }
        pending.append(&mut self.aux.ext_dialog_waiting);
        // 问卷卡自身也持有阻塞请求（ask_user_question 整卷流）
        if let Some(card) = self.aux.ask.as_mut() {
            if let Some((_, req)) = card.pending.take() {
                pending.push(req);
            }
        }
        self.aux.ask = None;
        if pending.is_empty() {
            return;
        }
        for req in &pending {
            self.ext_send(req, None, None, true, cx);
        }
        cx.notify();
    }

    /// 应答队头并晋升下一个等待项（pi-web respondToExtensionUi：先摘队头
    /// 再发送；队列后续项依次上屏）。每个请求都最终被应答——handler 不会
    /// 因单槽位覆盖而永久阻塞，prompt 回执（相位收场）也就不会丢失（#7）。
    pub(crate) fn ext_respond(
        &mut self,
        value: Option<String>,
        confirmed: Option<bool>,
        cancelled: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(req) = self.aux.ext_dialog.take() {
            self.ext_send(&req, value, confirmed, cancelled, cx);
        }
        if self.aux.ext_dialog.is_none() {
            if let Some(next) = self.aux.ext_dialog_waiting.first().cloned() {
                self.aux.ext_dialog_waiting.remove(0);
                self.ext_show(next, cx);
            }
        }
        cx.notify();
    }

    /// 底层应答：桌面端先应答 → 远程端放弃同一请求（060 §8 档 2 不重复消费）
    /// → 发 extension_ui_response。ext_respond 与问卷卡（ask_card）共用。
    pub(crate) fn ext_send(
        &mut self,
        req: &pi_link::protocol::ExtensionUiRequest,
        value: Option<String>,
        confirmed: Option<bool>,
        cancelled: bool,
        cx: &mut Context<Self>,
    ) {
        self.rt()
            .read(cx)
            .rpc(&pi_link::protocol::Command::ExtensionUiResponse {
                id: req.id.clone(),
                value,
                confirmed,
                cancelled,
            });
        cx.notify();
    }
}
