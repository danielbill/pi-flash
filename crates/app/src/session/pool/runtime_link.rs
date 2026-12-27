//! pi 子进程挂接与池内切换：subscribe_runtime（RPC 事件泵→Chat 状态回
//! 灌主路）、switch_to（运行时换绑与焦点/键位迁移）。

use super::*;

impl Chat {
    pub(crate) fn subscribe_runtime(
        &mut self,
        rt: &gpui::Entity<session::runtime::SessionRuntime>,
        cx: &mut Context<Self>,
    ) {
        // 执行域实例配置随会话挂册同步（90-6；新会话铸造 token + 写实例配置）
        crate::pf_plugin::svc::svc_sync_configs(self);
        cx.subscribe(rt, |chat, rt, ev: &session::runtime::SessionEvent, cx| {
            use session::runtime::SessionEvent;
            let is_active = rt.read(cx).key == chat.pool.active_key;
            match ev {
                SessionEvent::Changed => {
                    // 101 远程APP：订阅中的会话状态变了 → 标脏，由节拍合并推送
                    crate::remote::note_runtime_changed(rt.entity_id());
                    // recents (003-session管理): message-level activity on
                    // this runtime is "recently updated" — promote its file
                    // in the recent-activity list (persist throttled)
                    // 任务会话（046）不进最近活动台账（2026-11-22 拍板：
                    // 不出现在用户会话口径；task_owned 守卫）
                    if let Some(f) = (!rt.read(cx).task_owned)
                        .then(|| rt.read(cx).file.clone())
                        .flatten()
                    {
                        pi_link::recents::touch_recent(&f);
                    }
                    if !is_active {
                        // v54 未读绿点：非活跃会话在跑/在流式 → 记未读，
                        // 切换到它时清除
                        let (file, running) = {
                            let r = rt.read(cx);
                            (
                                r.file.clone(),
                                r.agent_running || r.state.as_ref().is_some_and(|s| s.is_streaming),
                            )
                        };
                        if let Some(f) = file {
                            if running && !chat.psp.unread.contains(&f) {
                                chat.psp.unread.insert(f);
                            }
                        }
                    }
                    cx.notify();
                }
                SessionEvent::TurnSettled => {
                    crate::remote::note_runtime_changed(rt.entity_id());
                    // 轮终提示音（闩与旗都在 runtime，选音在这里）：本会话
                    // 仍有后台任务（044 子代理 / 095-1 异步任务）在跑 →
                    // 短促首拍【agent空闲】「还有活」；彻底无后台 → 完整
                    // 双音收工音。统一口径见
                    // `Chat::session_has_background_work`。
                    if rt.read(cx).take_turn_sound() {
                        let has_bg = chat.session_has_background_work(&rt.read(cx).key, cx);
                        if has_bg {
                            crate::services::workspace::play_idle_sound();
                        } else {
                            crate::services::workspace::play_notify_sound();
                        }
                    }
                    // 轮次终点（2026-10-10 规则修订）：agent 结束时**窗口没
                    // 焦点、或本会话已转后台**（用户切到同一窗口的别的对话）
                    // 就给点——三色分类：外部错误/崩溃 → 红；内部中断
                    // （length/aborted）→ 黄；正常完成 → 青蓝。在场看见不给。
                    // is_active = 该 runtime key vs 当前活跃 key，结算时刻
                    // 现算即前台/后台判定
                    if !chat.psp.window_active || !is_active {
                        let (file, turn_error, turn_interrupted) = {
                            let r = rt.read(cx);
                            (r.file.clone(), r.turn_error, r.turn_interrupted)
                        };
                        if let Some(f) = file {
                            // 通知点只表达**最近一轮**的结局：先摘掉上一轮的
                            // 档位再挂新点——否则旧红点（优先级最高）会盖住
                            // 新一轮的完成通知，反之亦然
                            chat.psp.unread.remove(&f);
                            chat.psp.turn_errors.remove(&f);
                            chat.psp.turn_warnings.remove(&f);
                            if turn_error {
                                chat.psp.turn_errors.insert(f);
                            } else if turn_interrupted {
                                chat.psp.turn_warnings.insert(f);
                            } else {
                                chat.psp.unread.insert(f);
                            }
                        }
                    }
                    // 046 任务派发链：在途任务上下文 → run 台账结算（非任务
                    // 会话 pending 无条目，钩子零成本返回）
                    crate::tasks::run::on_turn_settled(chat, &rt, cx);
                    cx.notify();
                }
                SessionEvent::ListDirty => {
                    // 扫触发会话自己的项目（2026-12-19 m00001）：ListDirty 的
                    // 语义是「本会话文件有新变化，清单该更新了」——本项目
                    // 口径，与 ws.cwd（注意力所在）无关；用户在草稿跑轮期间
                    // 切回别的项目时，ws.cwd 口径的四重刷新全扫错家，新会话
                    // 在侧栏永不出现（Flat/Grouped 双盲）。
                    let cwd = rt.read(cx).cwd.clone();
                    chat.refresh_sessions_in(cwd, cx);
                    cx.notify();
                }
                SessionEvent::PendingTab(preview) => {
                    // 伪标签生命周期（draft 首条消息乐观上侧栏）：挂/刷新按
                    // key 幂等，撤按 key 摘除。真标签由 FileBound 落地。
                    let key = rt.read(cx).key.clone();
                    match preview {
                        Some(p) => {
                            // 任务会话（046）不进用户会话口径——伪标签同样
                            // 不挂（2026-11-22 用户报障：任务运行先闪现一条
                            // 伪标签，FileBound 真标签被 type 过滤撤下后又
                            // 「消失」；伪标签机制不知 task_owned，守卫挂这里）。
                            // 撤路径照常幂等（本就挂不上）。
                            if !rt.read(cx).task_owned {
                                let p = p.clone();
                                let cwd = rt.read(cx).cwd.to_string_lossy().to_string();
                                if let Some(e) =
                                    chat.psp.pending_tabs.iter_mut().find(|e| e.key == key)
                                {
                                    e.preview = p;
                                } else {
                                    chat.psp.pending_tabs.push(PendingTab {
                                        key,
                                        preview: p,
                                        cwd,
                                    });
                                }
                            }
                        }
                        None => {
                            chat.psp.pending_tabs.retain(|e| e.key != key);
                        }
                    }
                    cx.notify();
                }
                SessionEvent::ExtUi(req) => {
                    // **只接远程插件线自己的请求**（与下面 Assistant 同一条闸）。
                    // 扩展的 ui 广播是全局的：任何会话里任何扩展调
                    // `ui.notify` / `setStatus` / `setTitle` 都走这条事件，
                    if is_active {
                        pi_link::client::ext_trace(&format!(
                            "route: id={} key={}",
                            req.id,
                            rt.read(cx).key
                        ));
                        let req = req.clone();
                        chat.on_ext_ui(req, cx);
                    } else {
                        // parked session asks for permission: queue it, the
                        // badge surfaces it; popped when user switches there
                        // #问题卡不弹： parked 期间的积压请求在此兑现，留痕对账
                        // 阻塞判定收口到 protocol::ExtUiMethod::is_blocking——
                        // 侧栏橙点徽标（psp_row_views awaiting）与这里必须同一
                        // 口径：fire-and-forget（notify/setStatus/…）不叫人、
                        // 不亮点，只入队等切回时重放（轮询/监控类服务会话 park 期间猛发 setStatus，
                        // 全被当阻塞件排队，橙点常亮且切回不清）
                        let blocking = req.method.is_blocking();
                        pi_link::client::ext_trace(&format!(
                            "PARKED: id={} key={} blocking={blocking} (active_key={})",
                            req.id,
                            rt.read(cx).key,
                            chat.pool.active_key
                        ));
                        rt.update(cx, |r, _| {
                            r.ext_queue.push(crate::session::runtime::ExtPending {
                                at: std::time::Instant::now(),
                                req: req.clone(),
                            })
                        });
                        if blocking {
                            // 每请求只叫一次（claimExtensionAttentionNotification
                            // parity）；切回兑现后不再打扰
                            let fresh =
                                rt.update(cx, |r, _| r.notified_ext_ids.insert(req.id.clone()));
                            if fresh {
                                let label = Self::session_label_of(chat, &rt.read(cx).key);
                                chat.set_status(format!("后台会话「{label}」在等你回答问题"), cx);
                            }
                        }
                        cx.notify();
                    }
                }
                SessionEvent::Toast(msg) => {
                    // runtime 层用户动作终局的可见出口（compact 完成/失败等；
                    // r.status 无渲染点）。仅活跃会话弹 toast，后台会话的
                    // 状态变化等切换时从状态行看。
                    if is_active {
                        chat.set_status(msg.clone(), cx);
                    }
                }
                SessionEvent::StreamStalled => {
                    // 流看门狗 fire（2026-12-16 用户令）：活跃会话 toast + 轮末
                    // 黄字行双通道；非活跃会话 toast 被上面闸掉，点 psp 未读点
                    // （plan_present 同款）——切回后 runtime.messages 里的黄字
                    // 行自然可见，不再「静默断」。
                    if !is_active {
                        if let Some(f) = rt.read(cx).file.clone() {
                            chat.psp.unread.insert(f);
                        }
                        cx.notify();
                    }
                }
                SessionEvent::ExtUiDied => {
                    // pi 进程死亡（zi2s.3）：在屏扩展弹窗/问卷卡清空并对死管道
                    // 逐个回 cancelled（handler promise 落地）。弹窗只会来自
                    // 活跃会话（ExtUi 同一闸），后台会话死亡无需动 aux。
                    if is_active {
                        chat.ext_cancel_all(cx);
                    }
                }
                SessionEvent::PlanPresent { plan } => {
                    // 031-1 P3：present_plan 到达（pi-flash-tahr 三分，替换
                    // 旧「弹窗开着丢弃 + 后台静默丢弃且永不重放」——
                    // 2026-12-04 真机「计划卡住没发出来」根因即后者）：
                    // 活跃 → 开卡（卡在屏则换内容：同一时刻仅一个挂起
                    // 裁决，前一份已随工具结果落账）；非活跃 → 存 runtime
                    // 挂起（plan_pending）+ 未读点 + toast 召回，切回由
                    // switch_to 重水合——对齐 ext_queue 后台姿态。
                    // 在屏时切走另经 switch_to 浮层寄存换手（
                    // session::runtime::SessionOverlay）收进出场 runtime，
                    // 切回自动复位——与后台到达的挂起路径互补。
                    if is_active {
                        chat.plan_card_open(plan.clone(), cx);
                    } else {
                        rt.update(cx, |r, _| r.plan_pending = Some(plan.clone()));
                        if let Some(f) = rt.read(cx).file.clone() {
                            chat.psp.unread.insert(f);
                        }
                        let label = Self::session_label_of(chat, &rt.read(cx).key);
                        chat.set_status(format!("后台会话「{label}」有计划待裁决"), cx);
                        cx.notify();
                    }
                }
                SessionEvent::Models(models) => {
                    // 进程答案写项目槽（pi-web /api/models parity：每个 runtime 只写
                    // 自己 cwd 的条目），同时**并进全局态并回写自有缓存**
                    // （010-启动.md §2/§4.1：包内联 provider 只有进程答得到，
                    // 存下来下次冷启动就有真名字）。
                    let cwd_key = rt.read(cx).cwd.to_string_lossy().to_string();
                    chat.pool.models_by_cwd.insert(cwd_key, models.clone());
                    // 会话答复只增不删（010-启动.md §4.1）：单个会话的 ext 清单
                    // 是局部的，拿它当全量真值清洗全局缓存必然误杀扩展注册商
                    // （2026-12-10 freeflow 事故，purge_ghosts 已废除）——缓存
                    // 淘汰由启动期扩展目录 sweep（挂全部启用包的专用进程）
                    // 以全量真值执行，见 startup::replace_ext_provider_entries。
                    if crate::startup::merge_models(&mut chat.pool.globals, &models) {
                        let _ = crate::startup::write_cache(
                            &chat.pool.globals.models,
                            &chat.pool.globals.commands,
                        );
                    }
                    chat.cfg.mc_state = models_config::compute_state(
                        chat.cfg.mc_patterns.as_ref(),
                        &chat.mc_refs(),
                    );
                    cx.notify();
                }
                SessionEvent::Commands(commands) => {
                    // 扩展命令（包内注册，磁盘没有数据文件）：并进全局清单 + 回写缓存。
                    // `skill:` 前缀不入全局（skill 走磁盘派生，见 startup::merge_commands）。
                    if crate::startup::merge_commands(&mut chat.pool.globals, &commands) {
                        let _ = crate::startup::write_cache(
                            &chat.pool.globals.models,
                            &chat.pool.globals.commands,
                        );
                    }
                    cx.notify();
                }
                SessionEvent::FileBound(path) => {
                    chat.on_file_bound(&rt, path.clone(), cx);
                }
                SessionEvent::RenameReady(prefill) => {
                    if is_active {
                        if let Some(f) = rt.read(cx).file.clone() {
                            chat.start_rename(f, prefill.clone(), cx);
                        }
                    }
                }
                SessionEvent::RecallInput { text, images } => {
                    // abort 撤回的排队消息回填输入框（pi-web restoring-to-editor
                    // parity）：文本置于已有草稿之前（撤回的比正在写的旧）。
                    // 活跃会话以 composer 为真值源回填可见输入框；后台会话
                    // 没有 composer 镜像，吞进 runtime 草稿，切回时随
                    // switch_to 带回。images = 090 本地队列撤回的附件（pi 侧
                    // 撤回恒空）——runtime 已吞，活跃会话把 composer 附件条
                    // 也拼上（前置，不清用户已有）。
                    rt.update(cx, |r, _| {
                        if !text.is_empty() {
                            r.input = if r.input.is_empty() {
                                text.clone()
                            } else {
                                format!("{text}\n\n{}", r.input)
                            };
                        }
                    });
                    if is_active {
                        if !text.is_empty() {
                            let draft = chat.composer.input.clone();
                            let merged = if draft.is_empty() {
                                text.clone()
                            } else {
                                format!("{text}\n\n{draft}")
                            };
                            chat.set_input(merged, cx);
                        }
                        if !images.is_empty() {
                            let mut imgs = images.clone();
                            imgs.extend(chat.composer.pending_images.drain(..));
                            chat.composer.pending_images = imgs;
                        }
                    }
                }
            }
        })
        .detach();
    }

    /// Attention switch: flush the editor mirrors into the outgoing
    /// session, load the incoming one's inputPanel state. Zero process
    /// operations, zero IO — this is the pi-web "switch" and it is instant.
    pub(crate) fn switch_to(
        &mut self,
        rt: gpui::Entity<session::runtime::SessionRuntime>,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = self.pool.runtimes.get(&self.pool.active_key).cloned() {
            if old != rt {
                pi_link::client::ext_trace(&format!(
                    "activate: key={} (prev={})",
                    rt.read(cx).key,
                    self.pool.active_key
                ));
                let (input, images, history) = (
                    std::mem::take(&mut self.composer.input),
                    std::mem::take(&mut self.composer.pending_images),
                    std::mem::take(&mut self.composer.history),
                );
                // 草稿页切走即落盘（持久化 flush 点，2026-11-07）：出场的
                // 未晋级草稿把刚换下去的输入写进草稿文件，重启不丢；
                // FileBound 会话不落（输入属会话本体，随文件走）；任务会
                // 话也不落——它 file=None 窗口的输入是任务 prompt/任务草
                // 稿，覆写用户同 cwd 草稿就是污染（046-T）
                let draft_out = {
                    let r = old.read(cx);
                    (r.file.is_none() && !r.observer && !r.task_owned)
                        .then(|| r.cwd.to_string_lossy().to_string())
                };
                if let Some(cwd) = draft_out {
                    pi_link::drafts::save(&cwd, &input);
                }
                old.update(cx, |r, _| {
                    r.input = input;
                    r.pending_images = images;
                    r.history = history;
                });
                // ── 会话浮层寄存·收（2026-12-18 用户报障）─────────────
                // ask 问卷卡/扩展阻塞弹窗/计划审批弹窗的数据壳在 Chat 全局
                // 槽（aux/dlg），渲染点在各会话 chat-wrap——不寄存就跟着
                // 切会话漂到新会话窗口上；且弹窗动作（ext_send /
                // mc_plan_approve）走 self.rt()=活跃会话，隔窗应答会发进
                // 别人的进程。全局槽只镜像活跃会话：在屏浮层收进出场
                // runtime（SessionOverlay；空手切走不落寄存）。
                let overlay = crate::session::runtime::SessionOverlay {
                    ask: self.aux.ask.take(),
                    ext_dialog: self.aux.ext_dialog.take(),
                    ext_dialog_waiting: std::mem::take(&mut self.aux.ext_dialog_waiting),
                    ext_sel_ix: std::mem::take(&mut self.aux.ext_sel_ix),
                    ext_input: self.aux.ext_input.read(cx).value().to_string(),
                    ext_editor_input: self.aux.ext_editor_input.read(cx).value().to_string(),
                    plan_approval: self.dlg.plan.approval.take(),
                };
                if overlay.ask.is_some()
                    || overlay.ext_dialog.is_some()
                    || !overlay.ext_dialog_waiting.is_empty()
                    || overlay.plan_approval.is_some()
                {
                    old.update(cx, |r, _| r.overlay_stash = Some(overlay));
                }
            }
        }
        let same_rt = self.pool.active_key == rt.read(cx).key;
        let (input, images, history, key, file) = rt.update(cx, |r, _| {
            (
                r.input.clone(),
                r.pending_images.clone(),
                r.history.clone(),
                r.key.clone(),
                r.file.clone(),
            )
        });
        // 幂等激活守卫（2026-11-19 用户报障）：打字只活在 composer 镜像，
        // r.input 只在跨会话切换/发送时同步——同会话再走 switch_to（终端/
        // 文件视图点回主会话 tab、列表重开活跃行）若照旧用 r.input 回灌
        // composer，就是拿旧值清掉用户未发送的输入。同 rt 时镜像即真值，
        // 不动。
        if !same_rt {
            self.composer.input = input;
            self.composer.pending_images = images;
            self.composer.history = history;
            self.composer.history_ix = None;
        }
        self.pool.active_key = key.clone();
        // ── 会话浮层寄存·放（收的镜像臂，见上；必须在尾部 ext_queue 兑现
        // 之前——恢复后的卡/弹窗要参与 ask_route 的同卷归并）─────────
        if let Some(mut o) = rt.update(cx, |r, _| r.overlay_stash.take()) {
            self.dlg.plan.approval = o.plan_approval.take();
            if let Some(card) = o.ask.take() {
                // 输入框对齐恢复卡 active 题的自定义文本（ask_switch_tab
                // 载入臂同款；打字镜像 on_change 常驻全局输入框实体）
                let load = card
                    .questions
                    .get(card.active)
                    .map(|q| q.other_text.clone())
                    .unwrap_or_default();
                self.aux
                    .ask_input
                    .update(cx, |ti, cx| ti.set_value(load, cx));
                self.aux.ask = Some(card);
            }
            self.ext_overlay_restore(&mut o, cx);
        }
        // ── 计划审批卡后台挂起重水合（pi-flash-tahr）─────────────
        // 非活跃期间到达的 present_plan 在此兑现（ext 浮层复位同位点，
        // 且已在 active_key 切换之后）：全局槽空 = 直接上屏；槽被占
        // （在屏浮层复位优先；双挂起理论不可达，防呆）则放弃——挂起体
        // 已 take 不回填（工具终局另有 ToolExecutionEnd 清账，不存在
        // 悬挂旧账）。
        if let Some(plan) = rt.update(cx, |r, _| r.plan_pending.take()) {
            if self.dlg.plan.approval.is_none() {
                self.plan_card_open(plan, cx);
            }
        }
        // tab 姿态（044-0 验收②；046-T 三态）：普通会话 = 主会话指针跟进 +
        // 标题快照刷新 + 自由区全灭（chat 前台高亮归固定段）；observer 观察
        // 窗/任务页签 = 激活自由区对应 tab（入口保证已在 panel_tabs），主
        // 会话指针不动——固定段永远显示用户主会话/新会话，任务会话永不
        // 抢位（2026-11-10 挤占教训的静态化：分流按姿态，不靠入口自觉）。
        let observer = rt.read(cx).observer;
        let task_tab = !observer && rt.read(cx).task_owned;
        if observer || task_tab {
            let ix = self.ws.panel_tabs.iter().position(|t| match t {
                crate::PanelTab::Observer { key: k } | crate::PanelTab::Task { key: k } => {
                    *k == key
                }
                _ => false,
            });
            if let Some(ix) = ix {
                self.ws.active_panel_tab = Some(ix);
            }
        } else {
            self.pool.primary_key = key.clone();
            // 标题快照只写真值，兜底词绝不入快照（与 sync_primary_tab_label
            // 同规）：启动恢复路 open_session→switch_to 时 psp 分组/清单尚
            // 未建，psp_title_of 取不到——旧代码把「新会话」写进快照钉死
            // tab，直到下一次 ListDirty（发消息）才有机会自愈（2026-11-07
            // 用户复发报障）。留空 → 渲染回落活值同词，清单重建后随时可被
            // sync 治愈。
            if let Some(raw) = file
                .as_deref()
                .and_then(|f| self.psp_title_of(std::path::Path::new(f)))
            {
                self.pool
                    .tab_labels
                    .insert(key.clone(), super::tab_title(&raw));
            }
            self.ws.active_panel_tab = None;
        }
        self.psp.active_file = file.clone();
        // 注意力切到会话 ⇒ 内容区必须回到 chat 前台：否则在终端/文件编辑
        // 视图里点会话列表行（或「新会话」）后，内容区还停在 Term/File，
        // 看着像「切了会话但窗口没切过来」。browse_last 不受影响，
        // statusbar 的 files tab 仍能回到终端/文件（set_content_view 只在
        // Term/File 时更新它）。
        if self.layout.content_view != crate::ContentView::Chat {
            self.set_content_view(crate::ContentView::Chat);
        }
        if let Some(f) = &file {
            // 无项目态不存在可切会话（switch_pool_rt 已先重挂），防御式取 Some。
            // observer 观察窗/任务页签不写 last-open：子会话不是恢复目标（044-0
            // 验收①教训——旧版污染后启动会恢复成子会话，父 catalog 无从解析），
            // 任务会话不进用户会话口径同理（046-T）
            if let Some(cwd) = &self.ws.cwd {
                if !observer && !task_tab && !self.plugin_claimed(&f.to_string_lossy()) {
                    set_last_open(&cwd.to_string_lossy(), &f.to_string_lossy());
                }
            }
            // v54: 切入会话清除未读/出错红点
            self.psp.unread.remove(f);
            self.psp.turn_errors.remove(f);
            self.psp.turn_warnings.remove(f);
        }
        self.dlg.pill_menu = None;
        self.composer.menu_ix = 0;
        // 「点外/Esc 收起」不能跨会话泄漏：否则上个会话收起过菜单，切过来
        // 后 / @ 永远弹不出（active_menu 第一行就短路）
        self.composer.menu_dismissed = false;
        // 气泡滚动句柄是 Chat 级共享 map，按渲染过的消息 id 只增不减——
        // 切会话即清（047-内存削减 P0-2）：回旧会话句柄按需重建（user_row
        // 的 or_insert_with），滚动位由 chat_list pager 锚点接管
        self.composer.bubble_scrolls.borrow_mut().clear();
        // surface queued permission requests of the incoming session
        let queued = rt.update(cx, |r, _| {
            let q = std::mem::take(&mut r.ext_queue);
            r.touch();
            q
        });
        if !queued.is_empty() {
            // #问题卡不弹： parked 期间的积压请求在此兑现，留痕对账。
            // 两段式兑现（2026-11-05 黄点修复）：fire-and-forget 立即全部
            // 落地（此刻 active_key 已切到本会话，on_ext_ui 写的 self.rt()
            // 就是本 runtime，不会污染别人）；阻塞件只浮出队首供作答，
            // 其余回队等逐个兑现。旧逻辑「只兑现队首、其余无差别回队」
            // 会把 fire-and-forget 永远留在队里——徽标常亮、空闲退役被卡。
            let (blocking, forget): (Vec<_>, Vec<_>) =
                queued.into_iter().partition(|q| q.req.method.is_blocking());
            pi_link::client::ext_trace(&format!(
                "switch flush: {} forget + {} blocking (first id={})",
                forget.len(),
                blocking.len(),
                blocking.first().map(|q| q.req.id.as_str()).unwrap_or("-")
            ));
            for q in forget {
                self.on_ext_ui(q.req, cx);
            }
            if let Some(first) = blocking.first() {
                let first = first.req.clone();
                cx.notify();
                self.on_ext_ui(first, cx);
            }
            let rest = blocking.into_iter().skip(1).collect::<Vec<_>>();
            if !rest.is_empty() {
                rt.update(cx, |r2, _| r2.ext_queue.extend(rest));
            }
            cx.notify();
        }
        // 095-1-T3：切会话重载新会话的台账视图（面板关着也刷按钮数字）
        self.agent_tasks_on_session_change(cx);
        // 044：子代理列表同样随会话切换重建
        self.subagent_list_tick(crate::services::format::now_ms(), cx);
        cx.notify();
    }
}
