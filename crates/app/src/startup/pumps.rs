//! 启动阶段的后台任务与揭幕闸门（010-启动.md §9；从 startup.rs 外移）。

use gpui::AppContext as _;

use super::{MIN_SPLASH, SPLASH_TIMEOUT, splash_paint_age};
use crate::Chat;

// ---------------------------------------------------------------------------
// §9 启动阶段的后台任务与揭幕闸门（Chat::new 只调下面两个入口）
// ---------------------------------------------------------------------------

/// 启动期后台任务 + 揭幕闸门（010-启动.md §9）。`Chat::new` 只调这一个入口，
/// 启动阶段做了什么全在这一节里可见：
/// 1. 120ms 泵：悬停卡 / 导航 flyout / 状态条过期 + G6 派生节拍
///    （svc outbox 120ms / 插件弹窗 1s 自限 / 3s 外部追加退路 / 30s recents）
/// 2. 60s 空闲回收：非活动会话进程超 10 分钟未动就杀掉
/// 3. 启动页闸门：pi 附着（或恢复已定案/超时兜底）+ 最短展示 500ms → 揭幕
/// 6. 恢复最后会话 + 进入其项目 + 会话清单装载 = spawn_boot_restore
///    （010 重设计：进程附着随恢复路径走，无项目态零进程，不再有首帧附着）
pub(crate) fn spawn_boot_tasks(cx: &mut gpui::Context<Chat>) {
    // 001-S1：PFContext 初始化（一次读盘 + 单写者线程 + 外部改动监听，µs 级）。
    // 先于一切 settings 读取方；快照换新广播 → 重绘标记，由 120ms 泵消费。
    let hub = pf_context::init();
    hub.settings.subscribe(Box::new(|_| {
        crate::services::workspace::mark_settings_reload();
    }));
    // 051：pif-secret 入用户级 PATH + auth.json 标记去路径化（后台、毫秒级、
    // 幂等）。必须放所有后台任务**最前**——升级交接的 cleanup 线程可能先删
    // 旧版本载荷目录，标记迁移要抢先改写指向旧目录的条目（0.4.0→0.4.1 auth
    // 全崩事故的治本）。
    std::thread::spawn(|| {
        if pi_link::register_to_sys::ensure_installed() {
            match pi_link::auth_json::migrate_markers_pathless() {
                Ok(0) => {}
                Ok(n) => {
                    eprintln!("[startup] auth.json 标记去路径化：{n} 条 → !pif-secret 裸命令")
                }
                Err(e) => eprintln!("[startup] auth.json 标记迁移跳过（拒写）：{e}"),
            }
        }
        // 081：内置 pi 内核注册为系统全局 `pi`（release 默认开，debug 需
        // PI_FLASH_PI_SHIM=1）——指针自愈指向当前载荷（搬家/手装后也归位）。
        // 幂等成功是常态，成功行仅 debug 打（release 零输出门禁）。
        if let Some(cli) = pi_link::vendor::cli_path() {
            let node = pi_link::vendor::node_bin();
            if pi_link::register_to_sys::ensure_pi_shim(&node, &cli) {
                #[cfg(debug_assertions)]
                eprintln!("[startup] 全局 pi 已注册 → {cli:?}");
            }
        }
        // 044-0：`agents/config.json` 是容量事实源（扩展每次委派重读）。
        // 首次运行按 PF 设置补一份——否则扩展用 FALLBACK 8，设置页显示 3。
        // 已存在一律不碰（设置页每次改动实时写它）。
        if let Err(e) =
            pi_link::agents::ensure_module_config(crate::services::workspace::subagent_capacity())
        {
            eprintln!("[startup] agents/config.json 初始化失败: {e}");
        }
    });
    // 095-0 S2：外部会话追加走 fs watcher（只在真有人写时出信号）；
    // watcher 起不来就把 3s 轮询挂进 120ms 主泵——总线不能成为功能前置
    let s2_watch = crate::services::eventbus::sources::external_append::spawn();
    spawn_pump_120ms(cx, !s2_watch);
    // 095-1 S7：任务台账（`<会话>.tasks.jsonl`）尾部 → 总线 → Wake。台账即
    // 事件流（扩展零新增 RPC）；watcher 起不来只丢「完成唤醒」，视图仍读文件。
    // 与 S2 重复监听 sessions 根：两个 watcher 各自过滤自己的文件，收编进
    // 统一泵留给 095-0-D（现在合并会拆散 S2 的旧路径回退）。
    if !crate::services::eventbus::sources::task_file::spawn() {
        pf_context::log(
            "eventbus",
            "s7 watcher not started: task completion wake unavailable (views still read files)",
        );
    }
    // 095-0-B：跨会话任务台账扫描（后台一次；聚合视图不拖首帧）
    crate::tasks::registry::spawn_scan();
    // 空闲退役泵（047 内存削减）：机制本体在 session/retire.rs，启动只拉起
    crate::session::retire::spawn_idle_retire(cx);
    spawn_splash_gate(cx);
    spawn_fs_watch_pump(cx);
    // syntect 语法引擎冷加载 ~百 ms 挪出首个 md 渲染帧（第一次渲染卡顿）：
    // 后台线程预热 OnceLock，命中后首渲零成本
    std::thread::spawn(|| crate::editor::markdown::warm_up());
    // PF 插件清单扫描（beads 360 ①；02 §4：启动只承担清单，store/ctx 懒加载
    // ——微秒级/个，后台落位后状态栏 tab / 右键【插件】即出现）
    crate::pf_plugin::spawn_plugin_scan(cx);
    // 046-S2：定时调度共有泵——先注册 tasks source 再拉泵（泵先跑全部
    // source 的 recover 再开 20s timer；空注册表空转成本 ≈ 0，046-0）。
    // dev-flag `auto_tasks` 门住 register（source 注册三处同源之一），
    // 共有泵不受其管。
    if crate::services::workspace::auto_tasks_enabled() {
        crate::tasks::register();
        // 对话内建任务回调端点（127.0.0.1+token，tasks/schedule_tool.ts 经
        // env 回调）：同门拉起；绑定失败仅留痕，工具面随 env 缺席自动消失
        crate::services::task_endpoint::start();
    }
    crate::services::scheduler::spawn(cx);
    // 101 远程 APP：PF 侧远程服务外壳（`PI_FLASH_REMOTE=1` 才启动；未启用零开销）
    crate::remote::start(cx);
}

/// fs 监听泵（Zed worktree 扫描器的轻量对应物）：watcher 事件经后台
/// 去抖线程合批（FS_WATCH_LATENCY ≈ 100ms 静默期 + 批内一次抽干），
/// gpui 侧 150ms 轮询信号 → 重扫展开目录 + git 状态。线程与 executor
/// 各干各的活，互不阻塞。
fn spawn_fs_watch_pump(cx: &mut gpui::Context<Chat>) {
    cx.spawn(async move |this, cx| {
        let rx = match this.update(cx, |c, _| c.ws.fs_watch_rx.take()) {
            Ok(Some(rx)) => rx,
            _ => return,
        };
        let _ = this.update(cx, |c, _| c.attach_fs_watch());

        // 去抖线程：首批事件后进入静默期循环，静默 100ms 才放行一次信号
        let (ui_tx, ui_rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    let mut more = false;
                    while rx.try_recv().is_ok() {
                        more = true;
                    }
                    if !more {
                        break;
                    }
                }
                if ui_tx.send(()).is_err() {
                    break; // UI 侧已亡
                }
            }
        });

        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            if ui_rx.try_recv().is_err() {
                continue;
            }
            let ok = this
                .update(cx, |chat, cx| {
                    chat.refresh_git(cx);
                    // 039：diff 页开着时随同一信号重算（tab 关着时内部早退）
                    chat.refresh_diff(cx);
                    // 023：同一信号顺带做打开文件的外部改动检测
                    //（无未保存修改自动重载；有修改标冲突等用户裁决）
                    chat.check_external_file_changes(cx);
                    cx.notify();
                })
                .is_ok();
            if !ok {
                break;
            }
        }
    })
    .detach();
}

/// 首帧后的进程附着已退役（010 重设计）：附着随恢复路径走——open_session
/// 自带 spawn + GetMessages/anchors/refresh_state，无项目态零进程。

/// 120ms 泵：导航 flyout / 状态条过期（光标闪烁由输入组件自管，
/// 不再需要 2Hz 切换；会话详情卡 2026-10-15 起改右键召唤，无定时逻辑）。
fn spawn_pump_120ms(cx: &mut gpui::Context<Chat>, poll_external: bool) {
    cx.spawn(async move |this, cx| {
        // G6 统一节拍（095-0-D）：常驻 timer 只留这一条长跑循环。
        // 120ms 一拍 = UI 侧精度基准；3s / 30s 由拍数派生（25 / 250 拍），
        // 语义与原先各自的 timer 相同。**不新增任何常驻 timer**。
        const TICKS_PER_3S: u64 = 25;
        const TICKS_PER_30S: u64 = 250;
        let mut tick: u64 = 0;
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(120))
                .await;
            tick = tick.wrapping_add(1);
            // 执行域 outbox 泵（90-6）：120ms 一拍（设计 §4-D：svc 信箱
            // 120ms 优先——此前借 %3 抽到 ~360ms，远程消息呈现延迟偏大）
            let _ = this.update(cx, |c, cx| crate::pf_plugin::svc::svc_pump(c, cx));
            // 101 远程 APP：订阅会话变化推送（未启用/未订阅时零成本返回）
            let _ = this.update(cx, |c, cx| crate::remote::tick(c, cx));
            // 插件弹窗 1s 重取（超时白遮/新码/开关态）：内部 1s 自限
            let _ = this.update(cx, |c, cx| c.plugin_popup_tick(cx));
            // 095-0-A：事件总线批次抽干 + 唤醒投递（正常 0 批，微秒级）
            let _ = this.update(cx, |c, cx| c.bus_pump(cx));
            // S2 退路：watcher 起不来时，外部追加观察由本循环每 3s 派生
            //（pi-web session-revision parity；有 watcher 时这段零成本）
            if poll_external && tick % TICKS_PER_3S == 0 {
                let _ = this.update(cx, |chat, cx| {
                    let keys: Vec<_> = chat.pool.runtimes.keys().cloned().collect();
                    for key in keys {
                        if let Some(rt) = chat.pool.runtimes.get(&key) {
                            rt.update(cx, |r, cx| r.check_external_append(cx));
                        }
                    }
                });
            }
            // 流看门狗巡检（031 卡死修复，2026-11-30）：与 watcher 退路无关，
            // 无条件 3s 一拍——模型流活跃窗内 wire 静默超阈 → abort(+重发)
            if tick % TICKS_PER_3S == 0 {
                let _ = this.update(cx, |chat, cx| {
                    let keys: Vec<_> = chat.pool.runtimes.keys().cloned().collect();
                    for key in keys {
                        if let Some(rt) = chat.pool.runtimes.get(&key) {
                            rt.update(cx, |r, cx| r.check_stream_stall(cx));
                        }
                    }
                });
            }
            // 30s recents 对账（003）：外部写入者的活跃时间回灌清单
            if tick % TICKS_PER_30S == 0 {
                let exclude = match this.update(cx, |chat, cx| {
                    chat.pool
                        .runtimes
                        .values()
                        .filter_map(|rt| rt.read(cx).file.clone())
                        .collect::<Vec<_>>()
                }) {
                    Ok(v) => v,
                    Err(_) => break,
                };
                let changed = cx
                    .background_spawn(
                        async move { pi_link::recents::poll_recent_sessions(&exclude) },
                    )
                    .await;
                if changed {
                    let _ = this.update(cx, |_chat, cx| cx.notify());
                }
            }
            let ok = this
                .update(cx, |c, cx| {
                    let mut dirty = false;
                    // 001-S1：settings 快照换新（watcher 外部重载 / hub.set 广播）
                    // → 全局重绘，外部编辑器改 app-settings.json 2s 内生效
                    if crate::services::workspace::take_settings_reload() {
                        dirty = true;
                    }
                    // 001-4：pfctx_manager 设置 op（agent 经扩展条目投递）→
                    // 设置页同链执行（含 theme token 重映射/子代理重绑等副作用）
                    crate::services::pfctx_ops::execute_pending(c, cx);
                    // 导航 flyout 250ms 离开宽限（pi-web PREVIEW_HIDE_DELAY parity）
                    if c.layout.nav_open {
                        if let Some(at) = c.layout.nav_hide_at {
                            if at.elapsed() > std::time::Duration::from_millis(250) {
                                c.layout.nav_open = false;
                                c.layout.nav_flyout_hovered = false;
                                c.layout.nav_hover_turn = None;
                                // 悬停预览块随面板关闭作废：没点就不固化，
                                // 选中块（真实位置）原封不动，下次打开先
                                // 看选中段
                                c.layout.nav_preview_tick = None;
                                c.layout.nav_hide_at = None;
                                dirty = true;
                            }
                        }
                    }
                    if let Some((_, at)) = &c.dlg.status_toast {
                        if at.elapsed() > std::time::Duration::from_millis(2500) {
                            c.dlg.status_toast = None;
                            dirty = true;
                        }
                    }
                    // 034 ext notice 队首倒计时（pi-web NoticeShelf parity）
                    if c.ext_notice_tick() {
                        dirty = true;
                    }
                    if dirty {
                        cx.notify();
                    }
                })
                .is_ok();
            if !ok {
                break;
            }
        }
    })
    .detach();
}

/// 启动页闸门（010-启动.md §6 第 7 步）：pi 附着（或 `SPLASH_TIMEOUT` 兜底）
/// 且最短展示 `MIN_SPLASH` 之后揭幕；揭幕帧由 render 的 `pending_zoom` 补最大化。
fn spawn_splash_gate(cx: &mut gpui::Context<Chat>) {
    cx.spawn(async move |this, cx| {
        let t0 = std::time::Instant::now();
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(60))
                .await;
            let (attached, boot_resolved) = this
                .update(cx, |c, cx| {
                    let attached = c
                        .pool
                        .runtimes
                        .get(&c.pool.active_key)
                        .is_some_and(|r| r.read(cx).agent.session.is_some());
                    (attached, c.pool.boot_resolved)
                })
                .unwrap_or((true, true)); // 实体已亡（窗口关闭）：停止闸门
            let elapsed = t0.elapsed();
            // MIN_SPLASH 从启动页首帧起算（忙机首帧可能晚于 pi 附着）
            let splash_shown = splash_paint_age().is_some_and(|age| age >= MIN_SPLASH);
            // 无项目态没有可附着的进程：boot_resolved 直接放行，不等超时
            if ((attached || boot_resolved) && splash_shown) || elapsed >= SPLASH_TIMEOUT {
                break;
            }
        }
        let _ = this.update(cx, |c, cx| {
            c.pool.booted = true;
            c.pool.pending_zoom = true;
            // 2026-12-10 会话打开加速：深度预热共车池——进程内**首次扩展
            // 装载**（实测 2.5~2.8s，一次性；node 启动只是小头）从首开会话
            // 挂到启动期。装配 + 预热全在后台线程；清单与池键同首个真实
            // 草稿会话（prewarm_pool 走 spawn 同一段装配）。cwd 不入池键，
            // 无项目态拿 agent 目录兜底即可
            {
                let cwd =
                    c.ws.cwd
                        .clone()
                        .or_else(|| Some(pi_link::config::agent_dir()))
                        .unwrap_or_else(|| std::path::PathBuf::from("."));
                std::thread::spawn(move || {
                    crate::session::runtime::SessionRuntime::prewarm_pool(&cwd)
                });
            }
            // 040 延迟加载：揭幕（切换启动页）后才开始测扩展/skill 说明
            // token——非关键数据，不对启动造成任何负担
            c.spawn_token_probe(cx);
            // 010-启动.md §4.1（2026-11-01 恢复）：启动后台 sweep 已配置 key
            // 的内置商模型目录 → 并进全局态 + 回写 catalog-cache（重启仍在）。
            // 网络探测走后台线程，失败静默，不阻塞揭幕后的任何交互
            c.spawn_builtin_catalog_sweep(cx);
            // 010-启动.md §4.1（2026-12-10 freeflow 修复）：启动后台 sweep 全部
            // 启用全局包的隐藏 pi 进程拿模型目录全量真值 → 替代废除的
            // purge_ghosts；启动后 1-2s 设置页恒有全局插件 Provider
            c.spawn_ext_catalog_sweep(cx);
            // 081 延迟加载：新版本首启开「更新日志」tab + 后台检查更新
            // （timeout 30s、失败重试 2 次间隔 10min，全程后台线程不阻塞）
            c.spawn_startup_update_hooks(cx);
            // 082 延迟加载：Pi 扩展更新检测（只读 + 网络，零写入；结果进
            // aux.plugin_updates，新会话页通知与设置·扩展页消费）
            c.spawn_pi_extension_updates_check(cx);
            // 082 v2 混排：PF 市场索引预取（pf_scan N+2 串行 HTTP 稍慢，
            // 后台线程 + 完成才把 PF 行追加进扩展更新卡；零阻塞揭幕与新会话页）
            c.spawn_pf_updates_check(cx);
            // 040-1 延迟加载：Pi 扩展市场预热——只预取首页，且**只在已有
            // 首页快照时**才发请求（从没用过市场页 = 零请求），见
            // market/prefetch.rs
            // 052 延迟加载：会话自动清理（后排任务——扫描+回收站搬运全在
            // 后台线程，主线程只做状态摘除；0 天 = 关闭）
            c.spawn_session_auto_clean(cx);
            // 052 附属：临时件清扫（会话 MCP 快照孤儿，不挂旗标、只删 PF 自产
            // 临时文件；7 天内有活会话可能还在用，故按 mtime 留窗）
            c.spawn_tmp_sweep();
            if crate::PERF.load(std::sync::atomic::Ordering::Relaxed) {
                eprintln!("[perf] splash reveal: {:?}", t0.elapsed());
            }
            cx.notify();
        });
    })
    .detach();
}
