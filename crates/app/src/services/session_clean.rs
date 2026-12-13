//! 052 会话自动清理：启动延迟加载的后排任务（docs/模块设计/052-会话管理.md）。
//!
//! 「其他」页的【自动清理会话】天数（`auto_clean_days`，默认 3，0 = 关闭，
//! 钳制 [0,100]）生效处：揭幕后扫描 `~/.pi/agent/sessions` 里最后活动
//! （mtime，与 recents/加载窗口同口径）超出天数的会话，**移入回收站**
//! （项目铁律：删除须进回收站防误删——自动删除无人确认，更要可恢复）。
//!
//! 线程纪律：扫描只是 read_dir + stat、删除走 trash crate，全在后台线程；
//! 主线程收尾只做内存状态摘除（清单/缓存/置顶/插件清单/recents），
//! 不碰 IO、绝不阻塞。
//!
//! 保护名单（永不清理）：
//! - 置顶会话（设计明文：pin 的意义就是老会话常驻）
//! - 本进程所有 runtime 持有的会话——活跃那个正被用户看着；后台 runtime
//!   还握着 jsonl 追加句柄，Windows 上回收站搬运也必失败，干脆不挑起
//! - 非用户会话（stale_session_files 只选 User）：Sub（子代理子会话）跟随
//!   主会话生死（主删时由 collect_subagent_session_files 级联进回收站），
//!   否则 pin 老主会话的子会话会被先清掉（观察窗/续跑断链）；Task 归
//!   046 任务域

use std::path::PathBuf;

use crate::Chat;
use crate::services::workspace::same_path;

impl Chat {
    /// 会话文件没了后的纯台账摘除（无 runtime 语义）：052 自动清理与
    /// pool::delete_session / 级联子会话共用一份清单，防两处漂移。
    /// runtime 拆卸 / tab 摘牌 / pin 确定性摘除等删除方自留动作不在此。
    pub(crate) fn purge_session_state(&mut self, path: &std::path::Path) {
        // 会话没了，它的自定义插件清单也清掉（034）
        if let Some(store) = pi_link::session_ext::store_path() {
            let _ = pi_link::session_ext::remove_for(&store, &path.to_string_lossy());
        }
        // 会话级 MCP 开关快照（tmp/mcp/<key>.json，下文 052 附属清扫的同一处）：
        // 会话没了就别留；draft-N 期的另一份由 `spawn_tmp_sweep` 按 mtime 兼底
        if let Some(snap) = pi_link::paths::session_mcp_config_file(&path.to_string_lossy()) {
            let _ = std::fs::remove_file(snap);
        }
        // recents（003-session管理）/ PF 名台账（session_names/pi-flash-pkhr）
        pi_link::recents::remove_recent(path);
        pi_link::session_names::remove(path);
        self.psp.unread.remove(path);
        self.psp.turn_errors.remove(path);
        self.psp.turn_warnings.remove(path);
        // 置顶清册兜底（保护名单/确认弹窗已挡，理论上是 no-op）；pin_keys
        // 与 session_pins 平行，随删随重算（键表只在 pin 写点维护）
        self.psp.session_pins.retain(|p| !same_path(p, path));
        self.psp.pin_keys = self
            .psp
            .session_pins
            .iter()
            .map(|p| crate::services::workspace::path_key(p))
            .collect();
        // 030-1 收藏清册同步摘除；mark_keys 与 session_marks 平行
        self.psp.session_marks.retain(|p| !same_path(p, path));
        self.psp.mark_keys = self
            .psp
            .session_marks
            .iter()
            .map(|p| crate::services::workspace::path_key(p))
            .collect();
        self.pool.sessions.retain(|s| &s.path != path);
        self.pool.session_tail_cache.remove(path);
        // 非当前项目的会话也要从各组缓存摘掉，否则列表一直显示
        for g in &mut self.psp.projects {
            g.sessions.retain(|s| &s.path != path);
            g.session_keys = g
                .sessions
                .iter()
                .map(|p| crate::services::workspace::path_key(&p.path))
                .collect();
        }
    }

    /// 052 附属：临时件清扫（揭幕后一次性后台线程，**不挂 dev-flag**）。
    /// 只删 PF 自己生成的会话 MCP 快照（`<数据目录>/tmp/mcp/*.json`，丢了
    /// 随时重建），不碰任何用户数据，所以 dev/release 都跑——dev 实例才是
    /// 这类孤儿的主要产地。保留 7 天：覆盖「draft-N 首写 → 首轮落盘后按会话
    /// 路径重写」的正常双写窗口，比这更旧的必是孤儿。
    pub(crate) fn spawn_tmp_sweep(&mut self) {
        std::thread::spawn(|| {
            pi_link::mcp::sweep_session_mcp_configs();
        });
    }

    /// 052 延迟加载入口：揭幕后调用（spawn_splash_gate 揭幕帧，与
    /// token_probe / 更新检查同批）。days = 0 直接返回。
    ///
    /// **debug 构建默认不做自动清理**（dev-flag `session_auto_clean`，
    /// pi-flash-0caq）：052 是全应用唯一的自动删除器，而 dev/release 两
    /// 个实例共用同一 sessions 目录、各自只护本 home 的 pin 清单——dev
    /// 实例清一轮就把 release 置顶的老会话扔进回收站（反之亦然，两 home
    /// 合计 10 条被 pin 文件实锤消失），且 HEAD 实验代码不该对真实数据
    /// 做破坏性回收。release 侧旗标默认开，行为不变；dev 上要测 052
    /// 本身时 `PI_FLASH_SESSION_AUTO_CLEAN=1`（或 dev-flags.json）强开。
    pub(crate) fn spawn_session_auto_clean(&mut self, cx: &mut gpui::Context<Self>) {
        if !pi_link::dev_flags::enabled("session_auto_clean") {
            return;
        }
        let days = crate::services::workspace::auto_clean_days();
        if days == 0 {
            return;
        }
        // 保护名单快照（pin + 收藏 + 全部 runtime 持有的会话文件）：pin 和
        // mark 的意义都是老会话常驻（030-1：自动清理跳过 marked session）
        let mut protect: Vec<PathBuf> = self.psp.session_pins.clone();
        protect.extend(self.psp.session_marks.iter().cloned());
        for rt in self.pool.runtimes.values() {
            if let Some(f) = rt.read(cx).file.clone() {
                protect.push(f);
            }
        }
        if let Some(f) = self.psp.active_file.clone() {
            protect.push(f);
        }
        cx.spawn(async move |this, cx| {
            let (removed, mains) = cx
                .background_executor()
                .spawn(async move {
                    let mut removed = Vec::new(); // 删除成功的会话文件（主 + 级联子），主线程摘状态
                    let mut mains = 0usize;
                    let Some(root) = pi_link::sessions::sessions_root() else {
                        return (removed, mains);
                    };
                    let cutoff = std::time::SystemTime::now()
                        - std::time::Duration::from_secs(days * 86_400);
                    for path in pi_link::sessions::stale_session_files(&root, cutoff) {
                        if protect.iter().any(|p| same_path(p, &path)) {
                            continue;
                        }
                        // 级联清单必须在主文件删除前构建：引用源就是主文件本
                        // 身（与手动删除同源 cascade_delete_targets，否则主被
                        // 清后子会话/脚本任务产物永成孤儿）
                        let targets = pi_link::sessions::cascade_delete_targets(&path);
                        // 单文件失败（句柄被占等）只跳过该会话，不中断整批
                        if trash::delete(&path).is_ok() {
                            for p in targets.sessions.iter().skip(1) {
                                let _ = trash::delete(p);
                            }
                            for artifact in &targets.artifacts {
                                let _ = trash::delete(artifact);
                            }
                            mains += 1;
                            removed.extend(targets.sessions);
                        }
                    }
                    (removed, mains)
                })
                .await;
            if removed.is_empty() {
                return;
            }
            let n = mains;
            let _ = this.update(cx, |c, cx| {
                for path in &removed {
                    // 状态摘除清单统一走 purge_session_state（与
                    // pool::delete_session / 级联子会话同源；被保护名单挡住，
                    // 绝不删活的，runtime 拆卸不涉及）
                    c.purge_session_state(path);
                }
                c.set_status(
                    crate::i18n::tf("session.autoclean_done", &[("n", n.to_string())]),
                    cx,
                );
                c.refresh_sessions(cx);
                cx.notify();
            });
        })
        .detach();
    }
}
