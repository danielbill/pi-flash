//! 会话打开/删除与页签管理：open_session（普通会话，transcript 回放挂接）、
//! open_subagent_session_window（子代理观察窗唯一入口）、delete_session、
//! 主 tab 激活与观察窗关闭。

use super::*;

impl Chat {
    /// 子会话 tab 标题（044-0：任务名）。pi-flash-9eck：descriptor/catalog
    /// 已删——标题从主会话消息反查（agent 调用 args 的 label → profile →
    /// prompt 首行），查不到给占位名「子代理」（零读盘、零后台任务）。
    /// 任务会话（046）先走 run 台账反查（session_path → def 标题；任务名
    /// 即会话名，2026-11-22 用户令）——台账随启动 tasks_refresh 常驻内存，
    /// 存量 run 也覆盖；查不到再走子代理 label 反查。
    pub(crate) fn subagent_tab_label(
        &mut self,
        child: &Path,
        _key: &str,
        cx: &mut Context<Self>,
    ) -> String {
        let placeholder = || tr("subagent.tab").to_string();
        // 台账 session_path 是逐 run 落库的原始串（pi FileBound 原样），与
        // 入参各自 canon 归一后比（防历史形态分裂）
        let canon_path = pi_link::sessions::canonical_session_path(child);
        let canon = canon_path.to_string_lossy();
        let title = self
            .tasks
            .runs
            .iter()
            .find(|r| {
                r.session_path
                    .as_deref()
                    .map(|p| {
                        pi_link::sessions::canonical_session_path(Path::new(p)).to_string_lossy()
                            == canon
                    })
                    .unwrap_or(false)
            })
            .and_then(|r| self.tasks.defs.iter().find(|d| d.def.id == r.def_id))
            .map(|d| d.def.title.clone());
        if let Some(title) = title {
            return title;
        }
        self.label_for_child(cx, child).unwrap_or_else(placeholder)
    }

    pub(crate) fn open_session(&mut self, path: PathBuf, rename: bool, cx: &mut Context<Self>) {
        // 入参可能带历史字符串形态（recents/last-open 存过 pi 自拼的 group
        // 大小写）：先归一到扫描器形态再入池——pool key、侧栏行匹配、通知
        // 点集合共用同一条字符串身份，形态分裂就会点行重复 spawn runtime
        let path = pi_link::sessions::canonical_session_path(&path);
        // 防呆闸（唯一身份判定，只拦**未知来源**路径）：子会话文件永不做
        // 普通会话打开——驱动权归父 pi，这里 spawn 进程 = 两个 pi 同抢一份
        // 转录（分叉账本/双花 token）。已知意图入口（子代理卡点击 / 观察窗
        // tab 激活 / 搜索跳转）直达 [`Chat::open_subagent_session_window`]，
        // 不经过这里——它们不过判定，身份错不了（2026-11-10 挤占主会话
        // tab 教训：旧版把意图入口也交给嗅探，判否即抢占固定段）。
        if pi_link::sessions::is_subagent_session(&path) {
            self.open_subagent_session_window(path, cx);
            return;
        }
        // recents (003-session管理): opening is activity — promote to the
        // top of the recent-activity list (persist throttled)
        pi_link::recents::touch_recent(&path);
        let Some(cwd) = self.cwd_for_session(&path) else {
            return;
        };
        let key = path.to_string_lossy().to_string();
        // pool hit: switch attention — instant, all messages in place
        if let Some(rt) = self.pool.runtimes.get(&key).cloned() {
            self.dlg.renaming = None;
            self.dlg.rename_input = None;
            self.dlg.confirm_delete = None;
            if rename {
                rt.update(cx, |r, _| r.pending_rename = true);
            }
            self.switch_pool_rt(rt, cx);
            return;
        }
        // new runtime: tail render first (cache or disk), process spawns in
        // the background — the conversation is on screen before node exists
        let (tail, tail_recs) = self.session_tail(&path);
        // 2026-12-13 诊断：打开现场一行（尾窗条数 + 文件大小）——「加载页散
        // 了依旧空白」时要分清是尾窗空（等 RPC）还是尾窗满却没画。
        pi_link::client::ext_trace(&format!(
            "[open] {key} tail_msgs={} bytes={:?}",
            tail.len(),
            std::fs::metadata(&path).map(|m| m.len()).ok()
        ));
        let rt = cx.new(|_| {
            let mut r = session::runtime::SessionRuntime::new(key, cwd.clone(), Some(path.clone()));
            r.default_model = services::workspace::default_model_pref();
            r.messages = tail;
            r.custom_msgs = crate::session::messages::deduped(tail_recs);
            // tail 先装进内存：打开窗口（加载页）散去后即时接上，不等
            // get_messages 投影；窗口内**不再因 tail 非空绕过加载页**
            // （2026-12-10 用户令：会话打开直接给加载动画）。空尾窗（文件
            // 刚建 / 老洪泛会话尾段全是 custom 条目）仍由 messages_loaded
            // 等投影放行
            r.messages_loaded = !r.messages.is_empty();
            r.pager.reload(r.messages.len());
            r.status = "resuming".into();
            r.pending_rename = rename;
            // 打开窗口起点：加载页直出，3s 内未见 get_state 则强制散去
            // （硬上限）
            r.begin_open_wait();
            r
        });
        self.pool
            .runtimes
            .insert(rt.read(cx).key.clone(), rt.clone());
        self.subscribe_runtime(&rt, cx);
        // 005 预热：挂载台账里该会话名下有 pi 扩展 → 立即拉起进程。pi 只在
        // 发送时懒加载（input 层 ensure_spawned），重启后绑定会话进程不活 →
        // ext 无处安身，插件消息无人收。通用判据 = 台账
        // （session-ext.json），零插件知识。
        // 判据要过 090-10 版本层自愈：插件升级后台账里只剩旧版本的死路径，
        // 按原样判非空会为一个再也挂不上任何 ext 的会话白起进程（且 spawn
        // 时那条死 `-e` 还会让其立刻退出）。
        let key = rt.read(cx).key.clone();
        let has_ext = pi_link::session_ext::store_path()
            .map(|p| {
                let raw = pi_link::session_ext::read_for(&p, &key);
                !pi_link::session_ext::resolve_sources(&raw).0.is_empty()
            })
            .unwrap_or(false);
        if has_ext {
            rt.update(cx, |r, cx| {
                r.ensure_spawned(cx);
            });
        }
        // 秒开深度优化（pi-flash-2o92）：磁盘计数改后台——主线程全文件读
        // 是 O(会话大小) 的打开冻结源
        rt.update(cx, |r, cx| r.load_disk_msg_count(cx));
        // 2026-12-13：同时把磁盘历史直出（后台线程），RPC 还没回来前
        // 内容区/导航条先有内容可画——否则加载页散去后是空白假死。
        rt.update(cx, |r, cx| r.spawn_open_prefill(cx));
        if !self
            .ws
            .cwd
            .as_deref()
            .is_some_and(|cur| same_path(cur, &cwd))
        {
            self.ws.cwd = Some(cwd);
            self.remount_workspace(cx);
        }
        // 树根拽回会话目录（2026-12-02 解绑）：跨项目路径已随 remount 归位，
        // 同项目路径补树漂移兑底；已对齐时内部短路
        self.align_tree_to_cwd(cx);
        if let Some(cur) = &self.ws.cwd {
            // 插件认领线不进桌面恢复线（与远程功能线同口径）
            if !self.plugin_claimed(&path.to_string_lossy()) {
                set_last_open(&cur.to_string_lossy(), &path.to_string_lossy());
            }
        }
        self.dlg.renaming = None;
        self.dlg.rename_input = None;
        self.dlg.confirm_delete = None;
        self.switch_to(rt.clone(), cx);
        let rt_spawn = rt;
        cx.spawn(async move |_this, cx| {
            let _ = rt_spawn.update(cx, |r, cx| {
                if r.agent.session.is_none() {
                    if let Some(rx) = r.spawn() {
                        let epoch = r.agent.epoch;
                        session::runtime::SessionRuntime::attach_pump(&rt_spawn, rx, epoch, cx);
                    }
                }
                // 发送顺序（2026-12-10 用户令：打开不超过 3s）：小而关键的
                // 先发——get_state 点亮模型名/思考档真值，stats 点亮容量环，
                // 再拉消息投影，最后才是重活（entries/tree 在长会话上慢，
                // get_tree >1200 条会被 pi 拒答）。pi 端命令并发处理，顺序
                // 只决定入队优先级，但 mux 建会话期间是**按序暂存**的
                // （deferredBySid），排前面 = 建完第一时间被执行
                r.rpc(&Command::GetState);
                r.rpc(&Command::GetSessionStats);
                r.rpc(&Command::GetMessages);
                r.refresh_anchors();
                r.rpc(&Command::GetCommands);
                r.rpc(&Command::GetAvailableModels);
            });
            // 3s 硬闸：到点 rpc_ready 仍 false → 强制散去加载页（状态条留痕）
            cx.background_executor()
                .timer(session::runtime::SessionRuntime::OPEN_RPC_TIMEOUT)
                .await;
            let _ = rt_spawn.update(cx, |r, cx| {
                if !r.open_settled() {
                    r.rpc_wait_timeout = true;
                    r.status = crate::i18n::tr("session.open_slow").to_string();
                    cx.emit(session::runtime::SessionEvent::Changed);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 子代理观察窗**唯一入口**（044-0）：调用方（子代理卡点击 / 观察窗
    /// tab 激活 / 会话搜索跳转）本来就知道目标 = 子会话——身份由调用意图
    /// 携带，不从文件内容反推（2026-11-10「挤占主会话 tab」根因：旧版把
    /// 意图入口也交给嗅探判定，判否即按普通会话开 → 抢占固定段第一位、
    /// 侧栏/last-open 全被污染）。
    /// 只读：永不 spawn 进程（驱动权归父 pi）、无输入通道；不进最近列表、
    /// 不写 last-open（子会话不是恢复目标）。tab = 自由区**末尾**追加
    ///（044-0 验收②，不抢固定段第一位）；已开过只激活不重复 push。
    pub(crate) fn open_subagent_session_window(&mut self, child: PathBuf, cx: &mut Context<Self>) {
        let path = pi_link::sessions::canonical_session_path(&child);
        // 046-T：任务会话文件永不落观察窗（2026-11-24 拍板：任务页签恒可
        // 交互，退役后重开也走 [`Chat::open_task_session`]）——历史入口
        // （自动化/误调）一律改道，防下方「拆掉重建」臂杀运行中任务。
        if pi_link::sessions::session_kind(&path) == pi_link::sessions::SessionKind::Task {
            self.open_task_session(path, cx);
            return;
        }
        let key = path.to_string_lossy().to_string();
        let rt = match self.pool.runtimes.get(&key).cloned() {
            Some(rt) if rt.read(cx).observer => Some(rt),
            // 同 key 被当普通会话开着（进程内不应发生——open_session 有防
            // 呆闸改道；留着是防自动化/外部直开的历史态）：拆掉重建，保住
            // 「子会话文件 ⟹ 观察窗 runtime」不变量
            Some(rt) => {
                rt.update(cx, |r, _| {
                    r.rpc(&Command::Abort);
                    r.shutdown_process();
                });
                self.pool.runtimes.remove(&key);
                self.build_observer_rt(&path, cx)
            }
            None => self.build_observer_rt(&path, cx),
        };
        let Some(rt) = rt else { return };
        let new_key = rt.read(cx).key.clone();
        // tab：已开只激活，未开追加末尾；标题 = 任务名（044-0 验收：父会话
        // 消息反查 label → profile → prompt 首行，查不到占位「子代理」。
        // 父会话 = 当前激活会话，反查直读内存消息，零读盘）
        let ix = match self
            .ws
            .panel_tabs
            .iter()
            .position(|t| matches!(t, crate::PanelTab::Observer { key: k } if *k == new_key))
        {
            Some(ix) => ix,
            None => {
                let label = self.subagent_tab_label(&path, &new_key, cx);
                self.pool.tab_labels.insert(new_key.clone(), label);
                self.ws
                    .panel_tabs
                    .push(crate::PanelTab::Observer { key: new_key });
                self.ws.panel_tabs.len() - 1
            }
        };
        self.activate_panel_tab(ix, cx);
        self.switch_pool_rt(rt.clone(), cx);
        // 全量快照后台装载（tail 只是首帧），此后外部追加靠 3s tick 跟随
        cx.spawn(async move |_this, cx| {
            let _ = rt.update(cx, |r, cx| r.spawn_observer_snapshot(cx));
        })
        .detach();
    }

    /// 046-T 定时任务会话页签**唯一入口**（意图直达，不过嗅探——2026-11-10
    /// 挤占主会话 tab 同款纪律）：日志行名点击 / 任务页签激活 / 退役后重开。
    /// 任务会话 = 自由区一枚**可交互** tab（`PanelTab::Task`），内容区复用
    /// Chat 视图，composer 不隐藏——用户可插话（steering）、停止、结算后
    /// 继续聊；**永不降级只读**（2026-11-24 拍板）。固定段主会话指针不动
    /// （switch_to 的 task 姿态分支）。关闭页签仅摘牌不杀进程（任务后台
    /// 照跑，结算回写不受影响）。
    ///
    /// 三分：池中有活任务 runtime（FileBound 后 key = 会话路径，任务窗
    /// 退役前都在）→ 直连，tab 已开只激活不重复 push；同 key 被别的
    /// runtime 占着 → 拆掉重建（保「任务路径 ⟹ 可交互任务 runtime」
    /// 不变量，防双 pi 同抢一份转录）；无 runtime（已退役/跨实例）→ 铸
    /// task 姿态 runtime resume 该文件（tail 秒开 + 后台 spawn，与
    /// open_session 同一条路）。
    pub(crate) fn open_task_session(&mut self, child: PathBuf, cx: &mut Context<Self>) {
        let path = pi_link::sessions::canonical_session_path(&child);
        let key = path.to_string_lossy().to_string();
        let rt = match self.pool.runtimes.get(&key).cloned() {
            Some(rt) if !rt.read(cx).observer && rt.read(cx).task_owned => Some(rt),
            Some(rt) => {
                rt.update(cx, |r, _| {
                    r.rpc(&Command::Abort);
                    r.shutdown_process();
                });
                self.pool.runtimes.remove(&key);
                self.build_task_rt(&path, cx)
            }
            None => self.build_task_rt(&path, cx),
        };
        let Some(rt) = rt else { return };
        let new_key = rt.read(cx).key.clone();
        // tab：已开只激活，未开追加末尾（044-0 验收②同款，不抢固定段）；
        // 标题 = 任务名（subagent_tab_label 先走 run 台账反查，任务名即
        // 会话名，2026-11-22 用户令）
        let ix = match self
            .ws
            .panel_tabs
            .iter()
            .position(|t| matches!(t, crate::PanelTab::Task { key: k } if *k == new_key))
        {
            Some(ix) => ix,
            None => {
                let label = self.subagent_tab_label(&path, &new_key, cx);
                self.pool.tab_labels.insert(new_key.clone(), label);
                self.ws
                    .panel_tabs
                    .push(crate::PanelTab::Task { key: new_key });
                self.ws.panel_tabs.len() - 1
            }
        };
        self.activate_panel_tab(ix, cx);
        self.switch_pool_rt(rt.clone(), cx);
        // 重建路（无进程）后台 spawn resume；活驱动路 session.is_some()
        // 守卫直接跳过（与 open_session 同款）
        cx.spawn(async move |_this, cx| {
            let _ = rt.update(cx, |r, cx| {
                if r.agent.session.is_none() {
                    if let Some(rx) = r.spawn() {
                        let epoch = r.agent.epoch;
                        session::runtime::SessionRuntime::attach_pump(&rt, rx, epoch, cx);
                    }
                }
                r.rpc(&Command::GetMessages);
                r.refresh_anchors();
                r.refresh_state();
            });
        })
        .detach();
    }

    /// 任务页签 runtime 铸造（[`Chat::open_task_session`] 退役/跨实例重开
    /// 专用）：tail 秒开 + task 姿态（task_owned/session_type 随文件
    /// marker）入池挂泵。扩展清单由 `SessionRuntime::new` 按 key 自台账
    /// 恢复（FileBound 时已从 draft 键迁到会话键）；tools/thinking 模型
    /// 覆盖不追认（继续聊走当前默认，会话连续性在转录不在 spawn 旗标）。
    /// 不进最近列表/不写 last-open/不挂伪标签（task_owned 护栏接管，
    /// 与派发路同一口径）。
    fn build_task_rt(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Entity<session::runtime::SessionRuntime>> {
        let Some(cwd) = self.cwd_for_session(path) else {
            return None;
        };
        let key = path.to_string_lossy().to_string();
        let (tail, tail_recs) = self.session_tail(path);
        let rt = cx.new(|_| {
            let mut r = session::runtime::SessionRuntime::new(
                key.clone(),
                cwd.clone(),
                Some(path.to_path_buf()),
            );
            r.default_model = services::workspace::default_model_pref();
            r.task_owned = true;
            r.session_type = match pi_link::sessions::session_kind(path) {
                pi_link::sessions::SessionKind::Task => Some("task"),
                _ => None,
            };
            r.messages = tail;
            r.custom_msgs = crate::session::messages::deduped(tail_recs);
            r.messages_loaded = !r.messages.is_empty();
            r.pager.reload(r.messages.len());
            r.status = "resuming".into();
            r
        });
        self.pool
            .runtimes
            .insert(rt.read(cx).key.clone(), rt.clone());
        self.subscribe_runtime(&rt, cx);
        Some(rt)
    }

    /// 关一枚任务页签（自由区 × / 右键菜单 Close 同源）：**仅摘牌不杀
    /// 进程**——运行中任务后台照跑，结算回写不受影响；静置 runtime 留池
    /// 由退役泵按任务窗清账（tab 关了即无消费者）。tab 摘除走
    /// close_panel_tab（激活位下标平移）。被关的是前台时落点按邻位补位
    /// 结果裁决（reseat_front_after_pool_tab_close，与文件 tab 关闭同语义
    /// ——2026-11-25 用户指出的不一致：旧版无条件回主会话，跳过左邻）。
    pub(crate) fn close_task_tab(&mut self, key: &str, cx: &mut Context<Self>) {
        while let Some(ix) = self
            .ws
            .panel_tabs
            .iter()
            .position(|t| matches!(t, crate::PanelTab::Task { key: k } if k == key))
        {
            self.close_panel_tab(ix, cx);
        }
        self.pool.tab_labels.remove(key);
        if self.pool.active_key == key {
            self.reseat_front_after_pool_tab_close(cx);
        }
        cx.notify();
    }

    /// 观察窗 runtime 铸造（[`Chat::open_subagent_session_window`] 专用）：
    /// tail 秒开、observer 姿态、入池、挂事件泵。空尾窗（文件刚落盘、
    /// 尾段全是 custom 条目）等全量快照投影放行。
    fn build_observer_rt(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Entity<session::runtime::SessionRuntime>> {
        let Some(cwd) = self.cwd_for_session(path) else {
            return None;
        };
        let key = path.to_string_lossy().to_string();
        let (tail, tail_recs) = self.session_tail(path);
        let rt = cx.new(|_| {
            let mut r = session::runtime::SessionRuntime::new(
                key.clone(),
                cwd.clone(),
                Some(path.to_path_buf()),
            );
            r.default_model = services::workspace::default_model_pref();
            r.observer = true;
            // 会话类型随文件判（任务日志行点名开任务会话 2026-11-22：观察
            // 窗提示条按类型措辞）；user 落 None 同默认
            r.session_type = match pi_link::sessions::session_kind(path) {
                pi_link::sessions::SessionKind::Task => Some("task"),
                pi_link::sessions::SessionKind::Sub => Some("sub"),
                pi_link::sessions::SessionKind::User => None,
            };
            r.messages = tail;
            r.custom_msgs = crate::session::messages::deduped(tail_recs);
            r.messages_loaded = !r.messages.is_empty();
            r.pager.reload(r.messages.len());
            r.status = "observer".into();
            r
        });
        self.pool
            .runtimes
            .insert(rt.read(cx).key.clone(), rt.clone());
        self.subscribe_runtime(&rt, cx);
        Some(rt)
    }

    /// 会话文件的项目 cwd 兜底链：池内现值 → 项目组索引（v54 跨项目）→
    /// 当前项目。三处皆无（无项目态孤儿会话）→ None（不开）。
    /// open_session 与 build_observer_rt 共用。
    fn cwd_for_session(&self, path: &Path) -> Option<PathBuf> {
        self.pool
            .sessions
            .iter()
            .find(|s| s.path == path)
            .map(|s| PathBuf::from(s.cwd.clone()))
            .or_else(|| {
                self.psp
                    .projects
                    .iter()
                    .find(|g| g.sessions.iter().any(|s| s.path == path))
                    .map(|g| g.path.clone())
            })
            .or_else(|| self.ws.cwd.clone())
            // 046（2026-11-22）：任务会话按 type 从 psp 组滤掉，日志行开话
            // 时上面三路全落空（无项目态 ws.cwd=None）——直接读文件头部 cwd
            .or_else(|| pi_link::sessions::session_header_cwd(path).map(PathBuf::from))
    }

    /// 尾段秒开素材：缓存命中直取，未命中读盘入缓存。空 tail 不入缓存
    ///（pi-flash-9eck）：老洪泛会话尾段垃圾行读空时缓存空 Vec 会让每次
    /// 重开都复用空投影、永远走慢放行链；扩窗（read_tail_messages 内建）
    /// 读空说明确实真空。
    fn session_tail(
        &mut self,
        path: &Path,
    ) -> (Vec<Msg>, Vec<crate::session::messages::CustomMsgRec>) {
        match self.pool.session_tail_cache.get(path).cloned() {
            Some(t) => t,
            None => {
                let values = read_tail_messages(path, 256 * 1024, 100);
                // 095-2 面板拦截：尾窗信封同步铸面板条目
                let recs: Vec<crate::session::messages::CustomMsgRec> = values
                    .iter()
                    .filter_map(|v| {
                        crate::session::messages::custom_msg_rec_from_json(
                            v.get("message").unwrap_or(v),
                        )
                    })
                    .collect();
                let msgs = msgs_from_tail(values);
                if !msgs.is_empty() {
                    if self.pool.session_tail_cache.len()
                        >= crate::services::workspace::TAIL_PRELOAD * 2
                    {
                        self.pool.session_tail_cache.clear();
                    }
                    self.pool
                        .session_tail_cache
                        .insert(path.to_path_buf(), (msgs.clone(), recs.clone()));
                }
                (msgs, recs)
            }
        }
    }

    /// pi-web DELETE /api/sessions/{id}：live（活跃）会话先 abort + shut
    /// down，shell 重置为同 cwd 的新草稿。pi-web 端主文件 unlink；PF
    /// **主会话本体也进回收站**（2026-12-11：铁律「删除须进回收站防误删」
    /// 对齐 052 自动清理，手动删除可恢复）。
    ///
    /// 级联（2026-11-30）：主会话 transcript 里引用的子代理子会话随删
    /// （回收站；引用只活在主文件里，**先扫后删**——收集器读原文件抽
    /// `session_file` 字段，pi-link sessions::cascade）。Sub 不入自动清理
    /// （同日收窄），这里是子会话的唯一常规退役通道。
    pub(crate) fn delete_session(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.dlg.confirm_delete = None;
        let key = path.to_string_lossy().to_string();
        // 级联清单必须在主文件删除前构建：引用源就是主文件本身
        //（sessions = 主+子会话；artifacts = 各会话旁的脚本任务台账/输出，095-1）
        let targets = pi_link::sessions::cascade_delete_targets(&path);
        let was_active = self
            .pool
            .runtimes
            .get(&self.pool.active_key)
            .map(|rt| {
                rt.read(cx)
                    .file
                    .as_deref()
                    .is_some_and(|f| same_path(f, &path))
            })
            .unwrap_or(false);
        // tear down the runtime (abort + process kill; dropping the entity
        // clears the file handle on Windows before trash)
        if let Some(rt) = self.pool.runtimes.remove(&key) {
            rt.update(cx, |r, _| {
                r.rpc(&Command::Abort);
                r.shutdown_process();
            });
        }
        // 会话没了：tab 摘牌——标题快照、主会话指针（was_active 分支的
        // new_session 会 switch 进新草稿并接管 primary）、自由区观察窗 tab
        //（close_panel_tab 负责激活位下标平移）
        self.pool.tab_labels.remove(&key);
        if self.pool.primary_key == key {
            self.pool.primary_key.clear();
        }
        while let Some(ix) = self.ws.panel_tabs.iter().position(|t| {
            matches!(t, crate::PanelTab::Observer { key: k } if *k == key)
                || matches!(t, crate::PanelTab::Task { key: k } if *k == key)
        }) {
            self.close_panel_tab(ix, cx);
        }
        self.purge_session_state(&path);
        if was_active {
            self.psp.active_file = None;
            // 被删会话的在屏浮层就地弃（2026-12-18 浮层寄存配套）：runtime
            // 已从池里摘除，switch_to 无出场实体可寄存——不弃就漂进新会话
            // 页；挂起阻塞件随进程死亡，无需 cancelled 应答。寄存机制见
            // session::runtime::SessionOverlay。
            self.aux.ask = None;
            self.aux.ext_dialog = None;
            self.aux.ext_dialog_waiting.clear();
            self.aux.ext_sel_ix = 0;
            self.dlg.plan.approval = None;
            self.new_session(cx);
        }
        // 主会话本体 + 级联子会话 + 脚本任务产物：统一后台回收站搬运。
        // 级联无人确认，更要可恢复；trash 失败——句柄占用等——只跳过该
        // 文件不中断：主失败报 remove_failed 且子/产物不跟删（维持旧
        // unlink 失败语义：磁盘上什么都没少），子失败不回滚主删除。台账
        // 摘除与主会话同源（purge_session_state，只对会话文件）。
        // **回收站搬运必须在后台线程**（engineering.md「trash 禁上
        // 主线程」）：UI 线程被 gpui OleInitialize 成 STA，trash 的
        // thread_local CoInitializeEx(MTA)（Cargo.toml 定的
        // coinit_multithreaded，后台池线程必须）在 STA 上必返
        // RPC_E_CHANGED_MODE → trash panic → unwind 撞 gpui WndProc
        // nounwind 边界 → 整 app abort（真机事故 2026-11-30 两连崩，
        // 73ec5e91 引入违规点）。tree_delete_commit 同款范式：后台
        // spawn + catch_unwind 双保险 + 回主线程收尾；purge 仅对
        // trash 成功的子会话执行，保住「trash 失败该子会话留在列表」
        // 的旧语义。重扫（refresh_sessions）也放回收站落地之后——扫描
        // 早于搬运会把未删净的行复活（见 refresh_sessions 在飞合并注释）。
        fn trash_one(p: &std::path::Path) -> Result<(), trash::Error> {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| trash::delete(p)))
                .unwrap_or_else(|_| {
                    Err(trash::Error::Unknown {
                        description: "trash::delete panicked".into(),
                    })
                })
        }
        let children: Vec<PathBuf> = targets.sessions.iter().skip(1).cloned().collect();
        let artifacts = targets.artifacts.clone();
        let main = path.clone();
        cx.spawn(async move |this, cx| {
            let (main_err, trashed) = cx
                .background_spawn(async move {
                    let main_err = trash_one(&main).err().map(|e| e.to_string());
                    let mut ok = Vec::with_capacity(children.len());
                    if main_err.is_none() {
                        for child in &children {
                            if trash_one(child).is_ok() {
                                ok.push(child.clone());
                            }
                        }
                        for artifact in &artifacts {
                            let _ = trash_one(artifact);
                        }
                    }
                    (main_err, ok)
                })
                .await;
            let _ = this.update(cx, |c, cx| {
                match main_err {
                    Some(e) => {
                        c.set_status(crate::i18n::tf("extensions.remove_failed", &[("e", e)]), cx)
                    }
                    None => c.set_status("session deleted".into(), cx),
                }
                for child in &trashed {
                    c.purge_session_state(child);
                }
                c.refresh_sessions(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 点固定段主会话 tab：回到主会话/新会话（primary）。runtime 驻留 →
    /// switch_pool_rt（切注意力，switch_to 顺带清自由区激活位）；空闲退役
    /// 被摘的 → open_session 秒开重开（primary 即会话文件路径；draft 不退役）。
    pub(crate) fn activate_primary_tab(&mut self, cx: &mut Context<Self>) {
        let key = self.pool.primary_key.clone();
        match self.pool.runtimes.get(&key).cloned() {
            Some(rt) => self.switch_pool_rt(rt, cx),
            None if !key.is_empty() => self.open_session(PathBuf::from(&key), false, cx),
            None => {
                // 无 primary（空档/新会话草稿）：清自由区激活位——固定段
                // 高亮判据是「chat 前台 && 无激活位」，不清则内容已回会话
                // 页、tab 不亮（Ctrl+← 报障同源）
                self.ws.active_panel_tab = None;
                self.set_content_view(crate::ContentView::Chat);
                cx.notify();
            }
        }
    }

    /// 关一枚观察窗 tab（自由区 × / 右键菜单 Close 同源）：observer 无进程，
    /// runtime 纯 drop 即可（不 abort 不 shutdown）。tab 摘除走
    /// close_panel_tab（激活位下标平移）。被关的是前台时落点按邻位补位
    /// 结果裁决（reseat_front_after_pool_tab_close，与任务页签/文件 tab
    /// 关闭同语义）。tail cache 不动——再点面板行秒开重开。
    pub(crate) fn close_observer_tab(&mut self, key: &str, cx: &mut Context<Self>) {
        let is_observer = self
            .pool
            .runtimes
            .get(key)
            .map(|rt| rt.read(cx).observer)
            .unwrap_or(false);
        if !is_observer {
            return;
        }
        self.pool.runtimes.remove(key);
        self.pool.tab_labels.remove(key);
        while let Some(ix) = self
            .ws
            .panel_tabs
            .iter()
            .position(|t| matches!(t, crate::PanelTab::Observer { key: k } if k == key))
        {
            self.close_panel_tab(ix, cx);
        }
        if self.pool.active_key == key {
            self.reseat_front_after_pool_tab_close(cx);
        }
        cx.notify();
    }
}
