//! 095-1 台账在 PF 侧的**唯一投影**（2026-12 收敛：同一事实只准一条读路径）。
//!
//! 铁律（结构保证，非注释纪律）：`ledger::load` / `ledger::load_tail` 的可见性
//! 被收在 `tasks::agent` 内部，只有本文件能读台账——任何人想加第二条读盘
//! 路径都编译不过。消费者只能查投影：
//! - psp 会话行 / topbar 总数 → [`AgentTaskIndex::count`] / [`total_running`]；
//! - fn bar【任务】面板 → [`AgentTaskIndex::rows_of`]；
//! - 095-0-B 聚合视图 → [`AgentTaskIndex::entries`]。
//!
//! ## 会话标识 = 程序派生（宪法，2026-12 用户拍板）
//!
//! 任何查询的会话键都由程序从执行上下文推导：活动 runtime 的会话文件
//! →[`pi_link::paths::agent_task_ledger_path`]；跨会话发现靠文件系统扫描 /
//! watcher 反推台账文件名。**永不接受 agent/模型提供的 session id**——模型
//! 只提供 taskId（停任务用），会话归属与它无关。
//!
//! ## 刷新模型：事件置脏 + 1s 节拍拉取
//!
//! 事件面（S7 `task.*`）只做两件事：把清单外会话拉进观察圈、把该会话投影
//! 置脏（下拍必读）。真正取数永远走节拍里的 `stat →（签名变了才）读尾`：
//! 事件丢了下一拍照样自愈；watcher 挂了清单内会话也不受影响。
//!
//! ## 双圈口径
//!
//! - **清单圈** = psp `projects` 全部会话（含置顶副本，同 path）——每拍 stat；
//! - **观察圈** = 清单外会话（046 铸的 task 会话、隐藏会话等）。入口：启动
//!   扫描基线（[`stash_baseline`]）+ S7 事件 target（[`Chat::agent_tasks_note_session`]）。
//!   零计数且无动静连续 [`OBSERVED_TTL_PROBES`] 拍退休（防只增不减）。
//!
//! ## 深读
//!
//! 尾读 64KB 够判「还在跑」，但面板要历史（`shape` 保留 ≤30 行）。面板打开
//! 的属主会话由 [`AgentTaskIndex::set_deep`] 标记为深读（整文件，仍受
//! `MAX_READ_BYTES` 上限），标记粘在一个 `Entry` 上——一旦深读过就保持，
//! 不会因后续尾读把历史截断。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::ledger::{AgentCarrier, AgentTaskRow};
use crate::Chat;

/// 尾读上限：只判「还在跑」，不搬历史（与启动扫描同口径）
const TAIL_BYTES: u64 = 64 * 1024;
/// 探测节拍（mtime 门控）
const PROBE_MS: i64 = 1000;
/// 观察集退休阈值：零计数且无动静连续这么多拍（≈30s）即撤
const OBSERVED_TTL_PROBES: u32 = 30;

/// 启动扫描基线的中转槽：`pf-scan-tasks` 线程写一次，UI 泵取走。
static BASELINE: OnceLock<Mutex<Option<Vec<PathBuf>>>> = OnceLock::new();

fn baseline_slot() -> &'static Mutex<Option<Vec<PathBuf>>> {
    BASELINE.get_or_init(|| Mutex::new(None))
}

/// 启动扫描顺手上交「见过的台账 → 会话路径」清单（后台线程调用）。
pub(crate) fn stash_baseline(sessions: Vec<PathBuf>) {
    if sessions.is_empty() {
        return;
    }
    if let Ok(mut slot) = baseline_slot().lock() {
        match slot.take() {
            Some(mut old) => {
                old.extend(sessions);
                *slot = Some(old);
            }
            None => *slot = Some(sessions),
        }
    }
}

/// 一次节拍的结果：`count_changed` 供 psp 行 / topbar 重绘，`rows_changed`
/// 供面板（内容变了才刷，不看计数）；两者都为 false = 静止帧。
#[derive(Clone, Copy, Default)]
pub(crate) struct TickOutcome {
    pub(crate) count_changed: bool,
    pub(crate) rows_changed: bool,
}

impl TickOutcome {
    const NONE: Self = Self {
        count_changed: false,
        rows_changed: false,
    };
    #[cfg(test)]
    fn any(self) -> bool {
        self.count_changed || self.rows_changed
    }
}

/// 一个会话的投影：台账签名 + 视图行。
#[derive(Default)]
struct Entry {
    sig: Option<(u64, i64)>,
    rows: Vec<AgentTaskRow>,
    /// 深读过（面板属主）：后续读取保持整文件口径，历史不被尾读截断
    deep: bool,
    /// 观察圈退休计数（清单圈条目恒 0）
    stable: u32,
}

impl Entry {
    fn running(&self) -> usize {
        self.rows.iter().filter(|r| r.status.is_running()).count()
    }

    fn running_by(&self, carrier: AgentCarrier) -> usize {
        self.rows
            .iter()
            .filter(|r| r.status.is_running() && r.carrier == carrier)
            .count()
    }
}

/// 会话路径 → 台账视图（唯一投影；渲染层是 O(1) 查表，零 IO）
#[derive(Default)]
pub(crate) struct AgentTaskIndex {
    map: HashMap<PathBuf, Entry>,
    /// 清单外观察圈（psp 清单会话不需要——每拍都探）
    observed: HashSet<PathBuf>,
    /// 面板属主会话（深读目标；程序派生，见模块注释宪法）
    deep: Option<PathBuf>,
    last_probe_ms: i64,
}

impl AgentTaskIndex {
    /// 单会话按载体计数（psp 状态槽区分后台任务/子代理；决策 #22）
    pub(crate) fn count_by(&self, session: &Path, carrier: AgentCarrier) -> usize {
        self.map.get(session).map_or(0, |e| e.running_by(carrier))
    }

    /// 全 PF 按载体运行总数（topbar 双指示各自的数据源；清单圈 ∪ 观察圈）
    pub(crate) fn total_running_by(&self, carrier: AgentCarrier) -> usize {
        self.map.values().map(|e| e.running_by(carrier)).sum()
    }

    /// 单会话视图行（fn bar 面板；无投影 = 空切片）
    pub(crate) fn rows_of(&self, session: &Path) -> &[AgentTaskRow] {
        self.map.get(session).map_or(&[], |e| e.rows.as_slice())
    }

    /// 全投影遍历（095-0-B 聚合视图派生 095-1 行；`(会话路径, 行)`）
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&Path, &[AgentTaskRow])> {
        self.map
            .iter()
            .map(|(p, e)| (p.as_path(), e.rows.as_slice()))
            .filter(|(_, rows)| !rows.is_empty())
    }

    /// S7 `task.*` 事件的 target 会话进观察圈 + 置脏（下拍必读，不等 mtime
    /// 差异）。幂等：已在圈内只是再置一次脏。
    pub(crate) fn note_session(&mut self, session: &Path) {
        self.observed.insert(session.to_path_buf());
        if let Some(e) = self.map.get_mut(session) {
            e.sig = None;
            e.stable = 0;
        }
    }

    /// 面板属主切换（`None` = 面板关）。深读标记粘在 Entry 上，这里只换目标。
    pub(crate) fn set_deep(&mut self, session: Option<&Path>) {
        let next = session.map(Path::to_path_buf);
        if next == self.deep {
            return;
        }
        // 新属主立刻置脏：切会话后面板内容不能等 mtime 差异
        if let Some(p) = next.as_deref() {
            if let Some(e) = self.map.get_mut(p) {
                e.sig = None;
            }
        }
        self.deep = next;
    }

    /// 1s 节拍：刷新清单圈 + 观察圈。`force` 跳过门控（面板打开 / 事件后
    /// 立刻取数，泵 120ms 内生效）。`live` = 本 PF 实例的活会话文件清单
    /// （裁决即标记的守卫：活会话不动台账，见 `mark_lost_tasks`）。
    pub(crate) fn tick(
        &mut self,
        sessions: &[PathBuf],
        now_ms: i64,
        force: bool,
        live: &[PathBuf],
    ) -> TickOutcome {
        if !force && now_ms - self.last_probe_ms < PROBE_MS {
            return TickOutcome::NONE;
        }
        self.last_probe_ms = now_ms;
        self.absorb_baseline();

        let listed: HashSet<&Path> = sessions.iter().map(|p| p.as_path()).collect();
        // GC：不在清单圈也不在观察圈的条目作废
        self.map
            .retain(|p, _| listed.contains(p.as_path()) || self.observed.contains(p));

        let mut out = TickOutcome::NONE;
        for path in sessions {
            let r = self.probe_entry(path, live);
            out.count_changed |= r.0;
            out.rows_changed |= r.1;
        }
        // 观察圈：逐个探 + 退休计数（mem::take 自持，防迭代中改集合）
        for path in std::mem::take(&mut self.observed) {
            if listed.contains(path.as_path()) {
                // 清单圈会话由上面那轮管养，观察保护不再需要
                continue;
            }
            let (c, r) = self.probe_entry(&path, live);
            out.count_changed |= c;
            out.rows_changed |= r;
            let entry = self.map.entry(path.clone()).or_default();
            if entry.running() > 0 || c || r {
                entry.stable = 0;
            } else {
                entry.stable += 1;
            }
            if entry.stable >= OBSERVED_TTL_PROBES && entry.running() == 0 {
                // 清单外 + 没活 + 长期无动静：撤投影撤观察（有新事件会再进）
                self.map.remove(&path);
            } else {
                self.observed.insert(path);
            }
        }
        out
    }

    /// 吸收启动扫描基线（并进观察圈；首见 Entry 默认 sig=None，下轮必读）
    fn absorb_baseline(&mut self) {
        let Ok(mut slot) = baseline_slot().lock() else {
            return;
        };
        if let Some(list) = slot.take() {
            self.observed.extend(list);
        }
    }

    /// 单会话探测：stat 签名 →（变了或深读）读文件重投影；没变但有常驻行
    /// 则孤儿探活。返回 `(计数是否变化, 行是否变化)`。
    fn probe_entry(&mut self, path: &Path, live: &[PathBuf]) -> (bool, bool) {
        let __t = std::time::Instant::now();
        let sig = super::ledger_sig(&pi_link::paths::agent_task_ledger_path(path));
        let deep_wanted = self.deep.as_deref() == Some(path);
        let entry = self.map.entry(path.to_path_buf()).or_default();

        if entry.sig == sig && entry.rows.is_empty() {
            return (false, false); // 没任务也没动静（含台账尚不存在的会话）
        }
        if entry.sig == sig && !(deep_wanted && !entry.deep) {
            // 签名没变但还有活：孤儿探活（pid 死了台账未必补 settled）
            let lost = super::orphan::apply(&mut entry.rows);
            if !lost.is_empty() {
                mark_lost_tasks(path, &lost, live);
                return (true, true);
            }
            return (false, false);
        }

        // 签名变了 / 首见有台账 / 深读升级：唯一读盘点
        entry.sig = sig;
        let ledger = pi_link::paths::agent_task_ledger_path(path);
        let mut rows = match sig {
            Some(_) if entry.deep || deep_wanted => super::ledger::load(&ledger),
            Some(_) => super::ledger::load_tail(&ledger, TAIL_BYTES),
            None => Vec::new(),
        };
        if deep_wanted {
            entry.deep = true;
        }
        let lost = super::orphan::apply(&mut rows);
        if !lost.is_empty() {
            pf_context::log(
                "agent_tasks",
                &format!("orphan adjudication: {} task(s) marked lost", lost.len()),
            );
            mark_lost_tasks(path, &lost, live);
        }
        let was = entry.running();
        // 结算行也留着：聚合视图（095-0-B）要历史；`shape` 已把每会话历史
        // 封在 HISTORY_LIMIT 内，条目又随清单/观察圈 GC，内存可控。
        entry.rows = rows;
        crate::perf_span("tasks.index_probe", __t);
        (entry.running() != was, true)
    }
}

/// 裁决即标记：孤儿翻 lost 后给台账补 settled(lost) 收口行（内存视图已同
/// 步翻失，下拍重读投影收口，计数无回弹；被标记行从显示面隐藏）。
///
/// 活会话守卫：属主还在本 PF 的 runtime 池里就不动盘——扩展的 registry
/// 里还持着这些任务的恢复快照，quit 时 stopAll 会补 settled 自愈；PF 若
/// 在此刻追加行会跟扩展追加行交错。死会话无写者，追加安全；标记行与扩展
/// 同为 append-only 单行写，即便两 PF 实例同扩同库也只是重复标记，重放幂等。
fn mark_lost_tasks(path: &Path, tasks: &[(String, super::ledger::AgentCarrier)], live: &[PathBuf]) {
    if tasks.is_empty() {
        return;
    }
    if live.iter().any(|p| p == path) {
        pf_context::log(
            "agent_tasks",
            &format!(
                "orphan mark skipped (session live, quit 自愈): {}",
                path.display()
            ),
        );
        return;
    }
    let ledger = pi_link::paths::agent_task_ledger_path(path);
    match super::ledger::append_lost_markers(&ledger, tasks) {
        Ok(n) if n > 0 => pf_context::log(
            "agent_tasks",
            &format!(
                "orphan mark: {} settled(lost) row(s) for {} zombie task(s) in {}",
                n,
                tasks.len(),
                ledger.display()
            ),
        ),
        Ok(_) => {}
        Err(e) => pf_context::log(
            "agent_tasks",
            &format!("orphan mark failed ({e}): {}", ledger.display()),
        ),
    }
}

impl Chat {
    /// 当前活跃会话文件（程序派生：活动 runtime 的会话；不来自任何输入）
    pub(crate) fn agent_tasks_session(&self, cx: &gpui::Context<Self>) -> Option<PathBuf> {
        self.pool
            .runtimes
            .get(&self.pool.active_key)
            .and_then(|rt| rt.read(cx).file.clone())
    }

    /// 本 PF 实例的活会话清单（`mark_lost_tasks` 的守卫输入）
    fn agent_tasks_live(&self, cx: &gpui::Context<Self>) -> Vec<PathBuf> {
        self.pool
            .runtimes
            .values()
            .filter_map(|rt| rt.read(cx).file.clone())
            .collect()
    }

    /// 探测清单 = psp 全部会话 ∪ 当前会话（面板属主可能不在 psp 清单里，
    /// 如隐藏会话被直接打开）
    fn agent_tasks_probe_set(&mut self) -> Vec<PathBuf> {
        let mut sessions: Vec<PathBuf> = self
            .psp
            .projects
            .iter()
            .flat_map(|g| g.sessions.iter().map(|s| s.path.clone()))
            .collect();
        if let Some(owner) = self.agent_tasks.owner.clone() {
            if !sessions.contains(&owner) {
                sessions.push(owner);
            }
        }
        sessions
    }

    /// 唯一的「现在重读」入口：同步属主 + 深读目标 + 强制节拍。
    /// 面板打开、pif-ui 操作、切会话、事件驱动都走这里。
    pub(crate) fn agent_tasks_sync(&mut self, cx: &mut gpui::Context<Self>) {
        let live = self.agent_tasks_live(cx);
        self.agent_tasks.owner = self.agent_tasks_session(cx);
        // 系统提示词面板开着也算“深读属主”：它的 running_tasks 桶读同一
        // 投影（实况口径，2026-12-10 用户令）
        let want_deep = self.agent_tasks.open || self.session_info_open(crate::TopPanel::System);
        let deep = if want_deep {
            self.agent_tasks.owner.clone()
        } else {
            None
        };
        self.agent_tasks.index.set_deep(deep.as_deref());
        let sessions = self.agent_tasks_probe_set();
        let now = crate::services::format::now_ms();
        let _ = self.agent_tasks.index.tick(&sessions, now, true, &live);
        cx.notify();
    }

    /// fn bar【任务】按钮：开/关面板。
    ///
    /// 无内容时按钮是 disable 态，这里也兼底：空台账不开面板。
    pub(crate) fn agent_tasks_toggle(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.agent_tasks.open && self.agent_tasks.rows().is_empty() {
            return;
        }
        self.agent_tasks.open = !self.agent_tasks.open;
        if self.agent_tasks.open {
            // fn bar 两个面板互斥：同一时刻只锚一个
            self.subagent_list.open = false;
        }
        self.agent_tasks_sync(cx);
    }

    /// 任务行【停止】：扩展命令 `/pf-task-stop <taskId>`（pf-taskrunner 的
    /// `bash_bg_task` stop 同一实现——先标 stopped 再杀进程树，自然退出抢不过）。
    /// 扩展没装/没注册 → 不发（否则会变成一轮用户消息）。
    pub(crate) fn agent_task_stop(&mut self, task_id: &str, cx: &mut gpui::Context<Self>) {
        let cmd = super::panel::STOP_COMMAND;
        let Some(rt) = self.pool.runtimes.get(&self.pool.active_key).cloned() else {
            pf_context::log(
                "agent_tasks",
                &format!("stop skipped: no runtime ({task_id})"),
            );
            return;
        };
        let sent = {
            let r = rt.read(cx);
            if r.commands.iter().any(|c| c.name == cmd) {
                r.rpc(&pi_link::protocol::Command::Prompt {
                    message: format!("/{cmd} {task_id}"),
                    images: Vec::new(),
                    streaming_behavior: None,
                })
            } else {
                false
            }
        };
        if !sent {
            pf_context::log(
                "agent_tasks",
                &format!("stop skipped: /{cmd} unavailable ({task_id})"),
            );
        }
        cx.notify();
    }

    /// 泵调用（120ms 一拍）：属主跟随 + 统一节拍。返回是否 notify。
    /// - psp 行 / topbar：计数变化才重绘；
    /// - 面板开着：行变化重绘，并在有运行中任务时 1s 刷 elapsed。
    pub(crate) fn agent_tasks_tick(&mut self, now_ms: i64, cx: &mut gpui::Context<Self>) -> bool {
        let live = self.agent_tasks_live(cx);
        let session = self.agent_tasks_session(cx);
        let mut dirty = false;
        if session != self.agent_tasks.owner {
            self.agent_tasks.owner = session;
            self.agent_tasks.index.set_deep(None);
            dirty = true;
        }
        if self.agent_tasks.open {
            let owner = self.agent_tasks.owner.clone();
            self.agent_tasks.index.set_deep(owner.as_deref());
        }
        // 系统提示词面板开着也深读属主 + 行变化重绘（实况块，2026-12-10；
        // 095-2 2026-12-12：实况块迁到面板第二页 tab「定制消息」，
        // sysinfo_open 口径不变）。tab=1 时另带定制消息列表：mtime 门控
        // 后台重扫（节流 2s，扫盘中不重入）——live 新 custom 消息 2s 内
        // 进列表，面板关着/tab≠1 零开销。
        let sysinfo_open = self.session_info_open(crate::TopPanel::System);
        if sysinfo_open && !self.agent_tasks.open {
            let owner = self.agent_tasks.owner.clone();
            self.agent_tasks.index.set_deep(owner.as_deref());
        }
        if sysinfo_open
            && self.aux.sysprompt_tab == 1
            && !self.aux.custom_msgs_scanning
            && now_ms - self.aux.custom_msgs_scan_ms >= 2000
        {
            self.aux.custom_msgs_scan_ms = now_ms;
            if let Some(f) = self.rt().read(cx).file.clone() {
                if self.aux.custom_msgs_session.as_deref() == Some(f.as_path()) {
                    let mtime = std::fs::metadata(&f)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    if mtime != self.aux.custom_msgs_mtime {
                        self.aux.custom_msgs_mtime = mtime;
                        self.scan_custom_msgs(cx);
                    }
                }
            }
        }
        let sessions = self.agent_tasks_probe_set();
        let out = self.agent_tasks.index.tick(&sessions, now_ms, false, &live);
        if out.count_changed
            || (self.agent_tasks.open && out.rows_changed)
            || (sysinfo_open && out.rows_changed)
        {
            dirty = true;
        }
        if self.agent_tasks.open
            && self.agent_tasks.running_count() > 0
            && now_ms - self.agent_tasks.last_tick_ms >= 1000
        {
            self.agent_tasks.last_tick_ms = now_ms;
            dirty = true;
        }
        if dirty {
            cx.notify();
        }
        dirty
    }

    /// 切会话 / 事件到达时调用：属主与深读目标跟随（面板关着也要刷按钮
    /// 数字——那是查投影，不是读盘）。
    pub(crate) fn agent_tasks_on_session_change(&mut self, cx: &mut gpui::Context<Self>) {
        let session = self.agent_tasks_session(cx);
        if session != self.agent_tasks.owner {
            self.agent_tasks.owner = session;
            self.agent_tasks.index.set_deep(None);
            cx.notify();
        }
    }

    /// wake 泵挂钩：S7 `task.*` 事件的 target 会话进观察圈并置脏
    /// （全 PF 口径的增量入口；target 由 watcher 从台账文件名反推 = 程序派生）。
    pub(crate) fn agent_tasks_note_session(&mut self, target: &str) {
        self.agent_tasks
            .index
            .note_session(std::path::Path::new(target));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 独立临时目录（测试间互不串扰；进程退出后残留可忍）
    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "pf-idx-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 造「会话文件 + 台账」；body = 台账 JSONL 行
    fn session_with_ledger(dir: &Path, tag: &str, body: &str) -> PathBuf {
        let s = dir.join(format!("{tag}.jsonl"));
        std::fs::write(&s, "{}").unwrap();
        std::fs::write(pi_link::paths::agent_task_ledger_path(&s), body).unwrap();
        s
    }

    fn started_line(id: &str, pid: u32) -> String {
        format!(
            r#"{{"type":"started","taskId":"{id}","seq":1,"command":"cargo build","pid":{pid},"startedAt":4102444800000}}"#
        )
    }

    fn settled_line(id: &str, status: &str) -> String {
        format!(
            r#"{{"type":"settled","taskId":"{id}","seq":2,"status":"{status}","endedAt":2,"exitCode":0}}"#
        )
    }

    /// 测试别名：既有用例全部数 shell 行（决策 #22 后生产方按载体取数）
    fn count_by_shell(idx: &AgentTaskIndex, s: &Path) -> usize {
        use super::super::ledger::AgentCarrier;
        idx.count_by(s, AgentCarrier::Shell)
    }

    fn total_running_by_shell(idx: &AgentTaskIndex) -> usize {
        use super::super::ledger::AgentCarrier;
        idx.total_running_by(AgentCarrier::Shell)
    }

    fn sub_started_line(id: &str, pid: u32) -> String {
        format!(
            r#"{{"type":"started","taskId":"sub:{id}","seq":3,"carrier":"subagent","command":"","pid":{pid},"startedAt":4102444800000,"childId":"sub-1","childSessionFile":"/s/{id}","label":"调研","depth":1}}"#
        )
    }

    #[test]
    fn carrier_rows_are_separated_by_count_by() {
        let dir = tmpdir("carrier");
        let pid = std::process::id();
        let body = format!(
            "{}\n{}\n",
            started_line("t1", pid),
            sub_started_line("c1.jsonl", pid)
        );
        let s = session_with_ledger(&dir, "mix", &body);
        let mut idx = AgentTaskIndex::default();
        idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &[]);
        use super::super::ledger::AgentCarrier;
        // 同一张流水，载体分开计数
        assert_eq!(idx.count_by(&s, AgentCarrier::Shell), 1);
        assert_eq!(idx.count_by(&s, AgentCarrier::Subagent), 1);
        assert_eq!(idx.total_running_by(AgentCarrier::Shell), 1);
        assert_eq!(idx.total_running_by(AgentCarrier::Subagent), 1);
        // 旧行解析：缺省 carrier = shell；子代理行 task_id = sub:<子会话文件名>
        let rows = idx.rows_of(&s);
        assert_eq!(rows.len(), 2);
        let sub = rows
            .iter()
            .find(|r| r.carrier == AgentCarrier::Subagent)
            .unwrap();
        assert_eq!(sub.task_id, "sub:c1.jsonl");
        let shell = rows
            .iter()
            .find(|r| r.carrier == AgentCarrier::Shell)
            .unwrap();
        assert_eq!(shell.task_id, "t1");
    }

    #[test]
    fn psp_filter_via_mod_rows_only_shell() {
        // AgentTasksState::rows()（面板/快照）只回 shell 载体（决策 #22）
        let dir = tmpdir("carrier-panel");
        let pid = std::process::id();
        let body = format!(
            "{}\n{}\n",
            started_line("t1", pid),
            sub_started_line("c1.jsonl", pid)
        );
        let s = session_with_ledger(&dir, "panel", &body);
        let mut chat_state = crate::tasks::agent::AgentTasksState::default();
        chat_state.owner = Some(s.clone());
        chat_state
            .index
            .tick(std::slice::from_ref(&s), PROBE_MS, false, &[]);
        use super::super::ledger::AgentCarrier;
        let rows = chat_state.rows();
        assert_eq!(rows.len(), 1, "子代理行不进 095-1 面板");
        assert_eq!(rows[0].carrier, AgentCarrier::Shell);
        assert_eq!(chat_state.running_count(), 1);
    }

    #[test]
    fn subagent_settle_clears_only_subagent_count() {
        let dir = tmpdir("carrier-settle");
        let pid = std::process::id();
        let ledger_line = format!(
            r#"{{"type":"settled","taskId":"sub:c1.jsonl","seq":9,"carrier":"subagent","status":"cancelled","stopReason":"aborted","durationMs":5,"outputBytes":0}}"#
        );
        let body = format!("{}\n{}\n", sub_started_line("c1.jsonl", pid), ledger_line);
        let s = session_with_ledger(&dir, "cs", &body);
        let mut idx = AgentTaskIndex::default();
        idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &[]);
        use super::super::ledger::AgentCarrier;
        assert_eq!(
            idx.count_by(&s, AgentCarrier::Subagent),
            0,
            "settled 后子代理计数归零"
        );
        assert_eq!(idx.rows_of(&s).len(), 1, "终态行保留（历史）");
    }

    #[test]
    fn settled_only_subagent_row_keeps_carrier() {
        // 轮转剪掉 started 后的孤立 settled：最小史实仍标 subagent
        let dir = tmpdir("carrier-orphan");
        let body = r#"{"type":"settled","taskId":"sub:c9.jsonl","seq":4,"carrier":"subagent","status":"failed","outputBytes":0}"#;
        let s = session_with_ledger(&dir, "co", body);
        let mut idx = AgentTaskIndex::default();
        idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &[]);
        use super::super::ledger::AgentCarrier;
        let rows = idx.rows_of(&s);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].carrier, AgentCarrier::Subagent);
        assert!(!rows[0].status.is_running());
    }

    #[test]
    fn flags_running_then_clears_on_settle() {
        let dir = tmpdir("settle");
        let s = session_with_ledger(&dir, "a", &started_line("t1", std::process::id()));
        let mut idx = AgentTaskIndex::default();
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &[]);
        assert!(out.count_changed);
        assert_eq!(count_by_shell(&idx, &s), 1);
        assert_eq!(total_running_by_shell(&idx), 1);
        assert_eq!(idx.rows_of(&s).len(), 1);
        // 台账没变再拍：不变化（不 notify）
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS * 2, false, &[]);
        assert!(!out.any());
        // settled 落盘（len+mtime 变）：计数归零并通知
        let ledger = pi_link::paths::agent_task_ledger_path(&s);
        let mut body = std::fs::read_to_string(&ledger).unwrap();
        body.push('\n');
        body.push_str(&settled_line("t1", "completed"));
        std::fs::write(&ledger, body).unwrap();
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS * 3, false, &[]);
        assert!(out.count_changed);
        assert_eq!(count_by_shell(&idx, &s), 0);
        assert_eq!(total_running_by_shell(&idx), 0);
        // 结算行留下（聚合视图要历史），但不再计入运行数
        assert_eq!(idx.rows_of(&s).len(), 1);
        assert!(!idx.rows_of(&s)[0].status.is_running());
    }

    #[test]
    fn deep_read_keeps_history_after_settle() {
        let dir = tmpdir("deep");
        let s = session_with_ledger(&dir, "deep", &started_line("t1", std::process::id()));
        let mut idx = AgentTaskIndex::default();
        idx.set_deep(Some(&s));
        idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &[]);
        assert_eq!(idx.rows_of(&s).len(), 1);
        let ledger = pi_link::paths::agent_task_ledger_path(&s);
        let mut body = std::fs::read_to_string(&ledger).unwrap();
        body.push('\n');
        body.push_str(&settled_line("t1", "completed"));
        std::fs::write(&ledger, body).unwrap();
        idx.tick(std::slice::from_ref(&s), PROBE_MS * 2, false, &[]);
        assert_eq!(count_by_shell(&idx, &s), 0);
        // 深读入口保持历史行（面板要看结算记录），计数仍为 0
        assert_eq!(idx.rows_of(&s).len(), 1);
        assert_eq!(total_running_by_shell(&idx), 0);
    }

    #[test]
    fn orphan_decay_without_ledger_change() {
        let dir = tmpdir("orphan");
        let s = session_with_ledger(&dir, "b", &started_line("t1", std::process::id()));
        let mut idx = AgentTaskIndex::default();
        assert!(
            idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &[])
                .count_changed
        );
        assert_eq!(count_by_shell(&idx, &s), 1);
        // 模拟「进程死了但台账没写 settled」：把缓存行 pid 换成死号
        // （4_000_000，orphan.rs 同款死值）。签名未变，靠常驻行探活纠偏；
        // 容错窗：连续 PROBE_FAIL_GRACE 拍假才翻（活任务瞬时探活假不误标）
        let e = idx.map.get_mut(&s).unwrap();
        e.rows[0].pid = Some(4_000_000);
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS * 2, false, &[]);
        assert!(!out.any(), "容错窗内保持 running，静默无通知");
        assert_eq!(count_by_shell(&idx, &s), 1);
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS * 3, false, &[]);
        assert!(!out.any());
        assert_eq!(count_by_shell(&idx, &s), 1);
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS * 4, false, &[]);
        assert!(out.count_changed && out.rows_changed);
        assert_eq!(count_by_shell(&idx, &s), 0);
    }

    #[test]
    fn missing_ledger_and_gc() {
        let dir = tmpdir("gc");
        let bare = dir.join("c.jsonl");
        std::fs::write(&bare, "{}").unwrap();
        let s = session_with_ledger(&dir, "d", &started_line("t1", std::process::id()));
        let mut idx = AgentTaskIndex::default();
        let list = vec![bare.clone(), s.clone()];
        assert!(idx.tick(&list, PROBE_MS, false, &[]).count_changed);
        assert_eq!(count_by_shell(&idx, &bare), 0); // 无台账 = 恒 0
        assert_eq!(count_by_shell(&idx, &s), 1);
        // 清单收缩：条目被 GC，老键查表落空
        assert!(
            !idx.tick(std::slice::from_ref(&bare), PROBE_MS * 2, false, &[])
                .any()
        );
        assert!(idx.map.get(&s).is_none());
    }

    #[test]
    fn probe_gate_blocks_rapid_ticks_unless_forced() {
        let dir = tmpdir("gate");
        let s = session_with_ledger(&dir, "e", &started_line("t1", std::process::id()));
        let mut idx = AgentTaskIndex::default();
        // 同拍窗口内的第二次 tick 直接短路（哪怕台账已变）
        assert!(
            idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &[])
                .count_changed
        );
        let ledger = pi_link::paths::agent_task_ledger_path(&s);
        std::fs::write(&ledger, settled_line("t1", "failed")).unwrap();
        assert!(
            !idx.tick(std::slice::from_ref(&s), PROBE_MS + 100, false, &[])
                .any()
        );
        assert_eq!(count_by_shell(&idx, &s), 1); // 仍是旧投影
        // force 跳门控（面板打开/事件后立刻取数）
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS + 100, true, &[]);
        assert!(out.count_changed);
        assert_eq!(count_by_shell(&idx, &s), 0);
    }

    /// 死 pid 的 started 行过完容错窗才被裁决（读路径就过 orphan::apply）：
    /// 行留下（面板要看），窗内短暂点亮，窗口一过计数绝不点亮
    #[test]
    fn dead_pid_flags_only_after_grace() {
        let dir = tmpdir("dead");
        let s = session_with_ledger(&dir, "f", &started_line("t1", 4_000_000));
        let mut idx = AgentTaskIndex::default();
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &[]);
        assert!(out.count_changed, "首拍在容错窗内：短暂点亮");
        assert_eq!(count_by_shell(&idx, &s), 1);
        idx.tick(std::slice::from_ref(&s), PROBE_MS * 2, false, &[]);
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS * 3, false, &[]);
        assert!(out.count_changed && out.rows_changed, "第 3 拍翻 Lost");
        assert_eq!(count_by_shell(&idx, &s), 0);
        assert_eq!(total_running_by_shell(&idx), 0);
        assert_eq!(idx.rows_of(&s).len(), 1); // 视图留 Lost 行
        assert!(matches!(
            idx.rows_of(&s)[0].status,
            pf_context::domain::tasks::TaskStatus::Lost
        ));
    }

    /// 观察圈：清单外会话经 note 进圈，总数与清单内会话求和；事件置脏
    /// 可跨过「签名未变」短路
    #[test]
    fn observed_session_counts_and_total() {
        let dir = tmpdir("obs");
        let listed = session_with_ledger(&dir, "g", &started_line("t1", std::process::id()));
        let hidden = session_with_ledger(&dir, "h", &started_line("t2", std::process::id()));
        let mut idx = AgentTaskIndex::default();
        // 隐藏会话不在清单：只 tick 清单时看不见它
        assert!(
            idx.tick(std::slice::from_ref(&listed), PROBE_MS, false, &[])
                .count_changed
        );
        assert_eq!(count_by_shell(&idx, &hidden), 0);
        assert_eq!(total_running_by_shell(&idx), 1);
        // S7 事件到达：note 进观察圈 → 下拍即点亮，总数求和
        idx.note_session(&hidden);
        assert!(
            idx.tick(std::slice::from_ref(&listed), PROBE_MS * 2, false, &[])
                .count_changed
        );
        assert_eq!(count_by_shell(&idx, &hidden), 1);
        assert_eq!(total_running_by_shell(&idx), 2);
        // note 置脏跨过短路：台账追加 settled 后一拍归零
        let ledger = pi_link::paths::agent_task_ledger_path(&hidden);
        std::fs::write(&ledger, settled_line("t2", "completed")).unwrap();
        idx.note_session(&hidden);
        assert!(
            idx.tick(std::slice::from_ref(&listed), PROBE_MS * 3, false, &[])
                .count_changed
        );
        assert_eq!(count_by_shell(&idx, &hidden), 0);
        assert_eq!(total_running_by_shell(&idx), 1);
    }

    /// 观察圈退休：零计数且无动静连续 OBSERVED_TTL_PROBES 拍即撤
    #[test]
    fn observed_retires_after_quiet_probes() {
        let dir = tmpdir("retire");
        let listed = session_with_ledger(&dir, "i", &started_line("t1", std::process::id()));
        let quiet = session_with_ledger(&dir, "j", &settled_line("t9", "completed"));
        let mut idx = AgentTaskIndex::default();
        idx.note_session(&quiet);
        let mut now = PROBE_MS;
        // 首拍是「行变化」重置，之后连续 OBSERVED_TTL_PROBES 拍才算退休
        for _ in 0..OBSERVED_TTL_PROBES {
            now += PROBE_MS;
            idx.tick(std::slice::from_ref(&listed), now, false, &[]);
            assert!(idx.observed.contains(&quiet), "拍 {now} 不该撤");
        }
        now += PROBE_MS;
        idx.tick(std::slice::from_ref(&listed), now, false, &[]);
        assert!(!idx.observed.contains(&quiet));
        assert!(idx.map.get(&quiet).is_none());
        // 有活的观察条目不退休
        let hidden_live = session_with_ledger(&dir, "k", &started_line("t3", std::process::id()));
        idx.note_session(&hidden_live);
        for _ in 0..(OBSERVED_TTL_PROBES + 5) {
            now += PROBE_MS;
            idx.tick(std::slice::from_ref(&listed), now, false, &[]);
        }
        assert!(idx.observed.contains(&hidden_live));
        assert_eq!(count_by_shell(&idx, &hidden_live), 1);
    }

    /// 启动基线：stash 后首拍吸收进观察圈（首见必读）
    #[test]
    fn baseline_absorbed_into_observed() {
        let dir = tmpdir("baseline");
        let listed = session_with_ledger(&dir, "l", &started_line("t1", std::process::id()));
        let stale = session_with_ledger(&dir, "m", &started_line("t4", 4_000_000));
        stash_baseline(vec![stale.clone()]);
        let mut idx = AgentTaskIndex::default();
        assert!(
            idx.tick(std::slice::from_ref(&listed), PROBE_MS, false, &[])
                .count_changed
        );
        // 容错窗内死 pid 行短暂点亮，过窗（连续 3 拍）后裁决归零
        idx.tick(std::slice::from_ref(&listed), PROBE_MS * 2, false, &[]);
        idx.tick(std::slice::from_ref(&listed), PROBE_MS * 3, false, &[]);
        assert_eq!(count_by_shell(&idx, &stale), 0); // 死 pid 裁决，不点亮
        assert!(idx.observed.contains(&stale)); // 但进了观察圈
        stash_baseline(vec![]); // 空基线不炸不覆盖
        idx.tick(std::slice::from_ref(&listed), PROBE_MS * 4, false, &[]);
    }

    /// 聚合视图派生：entries() 给出全部非空投影（唯一数据面）
    #[test]
    fn entries_expose_all_projections() {
        let dir = tmpdir("entries");
        let a = session_with_ledger(&dir, "n", &started_line("t1", std::process::id()));
        let b = session_with_ledger(&dir, "o", &settled_line("t2", "completed"));
        let mut idx = AgentTaskIndex::default();
        idx.note_session(&b);
        idx.tick(&[a.clone(), b.clone()], PROBE_MS, false, &[]);
        let mut seen: Vec<&Path> = idx.entries().map(|(p, _)| p).collect();
        seen.sort();
        assert_eq!(seen.len(), 2, "两条投影都该在");
    }

    /// 裁决即标记：死 pid 僵尸组过完容错窗后，磁盘台账尾部追加
    /// settled(lost) 标记行（append-only，原行字节保真）；下一拍重读投影
    /// 收口为 Lost，运行计数不回弹
    #[test]
    fn zombie_rows_marked_in_ledger() {
        let dir = tmpdir("mark");
        let zomb = started_line("zomb", 4_000_000);
        let alive = started_line("alive", std::process::id());
        let fin = settled_line("fin", "completed");
        let s = session_with_ledger(&dir, "p", &format!("{zomb}\n{alive}\n{fin}\n"));
        let ledger = pi_link::paths::agent_task_ledger_path(&s);
        let mut idx = AgentTaskIndex::default();
        // 容错窗三拍（首拍读盘 + 两拍缓存探活）
        idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &[]);
        idx.tick(std::slice::from_ref(&s), PROBE_MS * 2, false, &[]);
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS * 3, false, &[]);
        assert!(out.count_changed && out.rows_changed, "第 3 拍翻 Lost");
        // 磁盘：原三行字节保真，尾部追加标记行（seq 续号）
        let on_disk = std::fs::read_to_string(&ledger).unwrap();
        let prefix = format!("{zomb}\n{alive}\n{fin}\n");
        assert!(on_disk.starts_with(&prefix), "append-only 不重写原行");
        let extra = &on_disk[prefix.len()..];
        assert!(
            extra.contains("\"taskId\":\"zomb\"") && extra.contains("\"status\":\"lost\""),
            "尾部应有 zomb 的 settled(lost) 标记行"
        );
        assert!(extra.contains("\"seq\":3"), "seq 续号（fin 用了 seq:2）");
        // 下一拍重读：投影收口为 Lost（不删行），运行计数不回弹
        idx.tick(std::slice::from_ref(&s), PROBE_MS * 4, false, &[]);
        let rows = idx.rows_of(&s);
        assert_eq!(rows.len(), 3);
        let zomb_row = rows.iter().find(|r| r.task_id == "zomb").unwrap();
        assert!(matches!(
            zomb_row.status,
            pf_context::domain::tasks::TaskStatus::Lost
        ));
        assert_eq!(count_by_shell(&idx, &s), 1);
        assert_eq!(total_running_by_shell(&idx), 1);
    }

    /// 被标记 lost 的行不再显示（面板 rows() 同时滤内存翻失与磁盘标记两来路）
    #[test]
    fn lost_rows_hidden_from_panel_rows() {
        let dir = tmpdir("hide");
        let s = session_with_ledger(&dir, "h", &started_line("zomb", 4_000_000));
        let mut st = crate::tasks::agent::AgentTasksState::default();
        st.owner = Some(s.clone());
        st.index
            .tick(std::slice::from_ref(&s), PROBE_MS, false, &[]);
        st.index
            .tick(std::slice::from_ref(&s), PROBE_MS * 2, false, &[]);
        st.index
            .tick(std::slice::from_ref(&s), PROBE_MS * 3, false, &[]);
        assert_eq!(st.running_count(), 0);
        assert!(st.rows().is_empty(), "翻 lost 即从面板隐藏");
    }

    /// 活会话守卫：属主在本 PF runtime 池里时只翻视图不写盘，磁盘原样
    #[test]
    fn live_session_zombies_not_marked() {
        let dir = tmpdir("mark-live");
        let zomb = started_line("zomb", 4_000_000);
        let s = session_with_ledger(&dir, "pl", &format!("{zomb}\n"));
        let ledger = pi_link::paths::agent_task_ledger_path(&s);
        let mut idx = AgentTaskIndex::default();
        let live = vec![s.clone()];
        idx.tick(std::slice::from_ref(&s), PROBE_MS, false, &live);
        idx.tick(std::slice::from_ref(&s), PROBE_MS * 2, false, &live);
        let out = idx.tick(std::slice::from_ref(&s), PROBE_MS * 3, false, &live);
        assert!(out.count_changed);
        // 视图已翻 Lost…
        assert_eq!(count_by_shell(&idx, &s), 0);
        // …但磁盘一字未动（扩展 quit stopAll 会补 settled 自愈）
        assert_eq!(
            std::fs::read_to_string(&ledger).unwrap(),
            format!("{zomb}\n")
        );
    }
}
