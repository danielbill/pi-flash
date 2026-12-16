//! Pi 扩展更新检测（082-扩展更新.md）：Rust 移植 pi-web `lib/plugin-updates.ts`。
//!
//! 为什么不用 pi 的 SDK `checkForAvailableUpdates()`：那是进程内 API，PF 是
//! RPC 消费方吃不到（RPC 协议无此方法，`pi update` CLI 也没有 --check 旗标）。
//! 检测本质 = 「读包清单 + 探最新版」，照 pi-web 逻辑纯 Rust 实现：
//! - npm：实装版本（`<install>/package.json`）vs **registry `dist-tags.latest`**
//!   （来源带 `^` 范围时取 maxSatisfying）；
//! - git：本地 HEAD vs `git ls-remote origin <upstream>`。
//! 检测零写入、不碰 node_modules。
//!
//! 为什么不用 `npm view` 子进程（v1 已删，见 082 文档「检测 v2」）：npm 最新版
//! 的取法只需要一个 HTTP GET，而 spawn `npm` 要 node 目录里带着
//! `node_modules/npm`——release 布局（`dist/pi-flash/`）只带 `node.exe`，于是
//! 整条链在发布版静默失败（每包 error → n=0 → 新会话页按安静原则不渲染），
//! 表现为「调试有提示、发布版没有」。改 `ureq` 直连 registry：零额外产物、
//! 无 Windows spawn 陷阱。registry base 与执行侧同源解析（`PI_FLASH_NPM_REGISTRY`
//! 覆盖 / env / `.npmrc`，见 [`npm::resolve_registry_base`]）；
//! 私有源鉴权不解析，包落 error（需 UI 显性展示）。
//!
//! 执行侧不在这：单包更新 = `cli.js update --extension <src>`，走
//! settings/pi_extensions.rs 的 `mc_cli_op` 管道（与安装/卸载同路，op 泵收尾）；
//! 更新全部（v4）逐包循环同款命令，见 `mc_update_all_packages`（`--extensions`
//! 合批会被单个平台不符包 EBADPLATFORM 全灭，已废）。检测侧 v4.1：registry
//! 裁剪文档含每版本 `os`，latest 平台不符（如 pi-agent-browser-native 0.9.49
//! 弃 win32）→ 不提示（`npm::os_compatible`）。
//!
//! v1 边界：只查全局 settings.json `packages`（与扩展页 global only 对齐）；
//! npm 钉精确版本 / git 钉 ref / 本地路径 → unsupported；`PI_OFFLINE=1` 全
//! 部 error；读不到实装版本按 error 容错。
//!
//! v3（2026-11-29）：检测 registry base 与执行侧 npm 同源（v2 恒打 npmjs，
//! 用户 npm 配置了滞后镜像时形成「提示→更新成功→提示又回来」永动，见
//! [`npm::resolve_registry_base`]）。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::Chat;
use crate::i18n::tr;
use crate::market::pf_market::{index_snapshot, min_pf_satisfied, pf_updatable_entry, store_index};

mod npm;

pub(crate) use npm::*;

// ---------------------------------------------------------------------------
// 状态与结果类型
// ---------------------------------------------------------------------------

/// 单包检测状态（pi-web PluginUpdateState 同名四态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PkgUpdateState {
    /// 有新版
    UpdateAvailable,
    /// 已是最新
    UpToDate,
    /// 钉死版本/ref 或本地路径，无法自动检测
    Unsupported,
    /// 检测失败（未安装/网络/命令错误）
    Error,
}

/// 检测状态（`aux.pi_extension_updates`）：checking=true 时 results 是上一轮旧值。
#[derive(Debug, Clone, Default)]
pub(crate) struct UpdatesState {
    pub(crate) results: Vec<PkgUpdateResult>,
    pub(crate) checking: bool,
    /// 090-10 混排：PF 插件可更新行（PF 恒排卡内末尾）。预取泵 / PF op 完成
    /// 闭包刷新，渲染路径零磁盘（market.md 陷阱：渲染每帧禁重活）。
    pub(crate) pf_rows: Vec<PfUpdateRow>,
    /// PF 索引预取单飞（pf_scan N+2 串行 HTTP 稍慢；失败安静）
    pub(crate) pf_checking: bool,
}

impl UpdatesState {
    /// 可更新包数（新会话页通知与「更新全部(n)」的 n）。
    pub(crate) fn available(&self) -> usize {
        self.results
            .iter()
            .filter(|r| r.state == PkgUpdateState::UpdateAvailable)
            .count()
    }

    /// 单包当前检测状态（设置页行内箭头 / 详情按钮提示用）。
    pub(crate) fn state_of(&self, source: &str) -> Option<PkgUpdateState> {
        self.results
            .iter()
            .find(|r| r.source == source)
            .map(|r| r.state)
    }
}

/// 单包结果（pi-web PluginUpdateResult 对应）。
#[derive(Debug, Clone)]
pub(crate) struct PkgUpdateResult {
    pub(crate) source: String,
    pub(crate) display_name: String,
    pub(crate) state: PkgUpdateState,
    /// 实装版本（新会话更新卡行左展示用；npm 行有值，git/本地/错误态 None）。
    pub(crate) current_version: Option<String>,
    /// registry 最新版（新会话更新卡行右展示用；同上仅 npm 行有值）。
    pub(crate) latest_version: Option<String>,
    /// 仅 error 态填：失败原因。**不进 UI**（用户不需要看检测失败），
    /// 只供开发构建的 trace 打印定位（release 静默）。
    pub(crate) detail: Option<String>,
}

fn mk(source: &str, state: PkgUpdateState) -> PkgUpdateResult {
    PkgUpdateResult {
        source: source.to_string(),
        display_name: pi_link::skills::display_source(source).to_string(),
        state,
        current_version: None,
        latest_version: None,
        detail: None,
    }
}

/// 从 CLI 合并输出（stdout+stderr）里挑一条可读错误进状态栏：npm 的真因
/// （EBADPLATFORM / EBADENGINE…）都在 `npm error` 行，末行只有 pi 自己的
/// `Error: npm install … failed with code 1`（无因）；取 code 行 + 第一条
/// notsup 行拼合，非 npm 输出兜底最后一个非空行。截到 240 字符防撑爆状态栏。
/// mc_cli_op（settings/custom_models）共用。
pub(crate) fn compact_cli_err(e: &str) -> String {
    let npm_errs: Vec<String> = e
        .lines()
        .filter(|l| l.trim_start().starts_with("npm error"))
        .map(|l| {
            l.trim()
                .strip_prefix("npm error")
                .unwrap_or(l)
                .trim()
                .to_string()
        })
        .filter(|l| !l.starts_with("A complete log"))
        .collect();
    let raw: String = if npm_errs.is_empty() {
        e.lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string()
    } else {
        let code = npm_errs[0].as_str();
        match npm_errs.iter().find(|l| l.contains("notsup")) {
            Some(d) if d.as_str() != code => format!("{code}: {d}"),
            _ => code.to_string(),
        }
    };
    if raw.chars().count() > 240 {
        raw.chars().take(240).collect()
    } else {
        raw
    }
}

/// error 态带原因（只用于开发构建 trace）。
fn mk_err(source: &str, detail: impl ToString) -> PkgUpdateResult {
    PkgUpdateResult {
        detail: Some(detail.to_string()),
        ..mk(source, PkgUpdateState::Error)
    }
}

// ---------------------------------------------------------------------------
// PF 插件更新行（090-10 × 082 v2 混排）
// ---------------------------------------------------------------------------

/// PF 插件可更新行：混排卡里 PF 恒排 pi 行之后，display 带前缀区分。
#[derive(Debug, Clone)]
pub(crate) struct PfUpdateRow {
    pub(crate) name: String,
    pub(crate) display: String,
    /// 实装版本（台账）：新会话更新卡行左展示用。
    pub(crate) current_version: String,
    /// 索引最新版：行右展示用。
    pub(crate) latest_version: String,
}

/// PF 行前缀（用户定稿 2026-11-28，形如 `Pi-Flash · 扩展显示名`）：
/// 产品名三语同形，硬编码不进 i18n。
const PF_ROW_TAG: &str = "Pi-Flash · ";

/// 纯推导（可测）：台账条目在索引有同名包且 [`pf_updatable_entry`]（索引
/// 版本更高 **且** 新版 min_pf 满足，082 v2 定稿：提示算法不只比版本号，
/// 要求了装不上的版本 = 白提示）→ 更新行。含停用包（与市场已装页检测
/// 口径一致——更新后台账回 enabled 是现有单更行为）；display 取索引
/// zh 名，空则回落包名。
pub(crate) fn pf_update_rows(
    ledger: &[pi_link::pf_plugins::LedgerEntry],
    index: &pi_link::pf_plugins::MarketIndex,
) -> Vec<PfUpdateRow> {
    ledger
        .iter()
        .filter_map(|l| {
            let e = index.entry(&l.name)?;
            pf_updatable_entry(&l.version, e).then(|| PfUpdateRow {
                name: l.name.clone(),
                display: format!(
                    "{PF_ROW_TAG}{}",
                    if e.display.zh.is_empty() {
                        l.name.clone()
                    } else {
                        e.display.zh.clone()
                    }
                ),
                current_version: l.version.clone(),
                latest_version: e.version.clone(),
            })
        })
        .collect()
}

/// 从磁盘台账 + 当前索引快照现算（预取泵 / PF op 完成闭包用；台账是小
/// JSON、索引是 Arc 快照，不在渲染热路径）。
fn collect_pf_rows() -> Vec<PfUpdateRow> {
    pf_update_rows(&pi_link::pf_plugins::load_ledger(), &index_snapshot())
}

// ---------------------------------------------------------------------------
// 检测主体（同步，跑后台线程）
// ---------------------------------------------------------------------------

const CMD_TIMEOUT: Duration = Duration::from_secs(10);
/// 检测全局 settings.json `packages` 全部条目，结果顺序与清单一致。
/// `cwd` = pi CLI 更新时的工作目录（npm 项目级 `.npmrc` 取源对齐用；无则跳过）。
pub(crate) fn check_all(cwd: Option<&Path>) -> Vec<PkgUpdateResult> {
    let sources: Vec<String> = pi_link::config::read_packages(&pi_link::config::settings_path())
        .unwrap_or_default()
        .iter()
        .map(|e| pi_link::skills::entry_source(e))
        .collect();
    if sources.is_empty() {
        return Vec::new();
    }
    if offline() {
        return sources
            .iter()
            .map(|s| mk(s, PkgUpdateState::Error))
            .collect();
    }
    let agent_dir = pi_link::config::agent_dir();
    let registry = npm::resolve_registry_base(cwd);
    let results: Vec<PkgUpdateResult> = std::thread::scope(|scope| {
        let handles: Vec<_> = sources
            .iter()
            .map(|s| scope.spawn(|| check_one(&agent_dir, &registry, s)))
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    // 失败不进 UI（082 定稿：升级检测失败对用户不重要），但开发构建留 trace，
    // 免得再出现「release 静默失效、事后只能读源码」那种排查成本。
    if cfg!(debug_assertions) {
        for r in results.iter().filter(|r| r.state == PkgUpdateState::Error) {
            eprintln!(
                "[ext-updates] error {}: {}",
                r.source,
                r.detail.as_deref().unwrap_or("unknown")
            );
        }
    }
    results
}

fn check_one(agent_dir: &Path, registry: &str, source: &str) -> PkgUpdateResult {
    if let Some(npm) = parse_npm_source(source) {
        // 钉死精确版本 → 无法自动检测（pi-web isPluginSourceCheckable 同判）
        if npm
            .version
            .as_deref()
            .is_some_and(|v| semver::Version::parse(v).is_ok())
        {
            return mk(source, PkgUpdateState::Unsupported);
        }
        return check_npm(agent_dir, registry, source, npm);
    }
    if is_git_source(source) {
        if has_git_ref(source) {
            return mk(source, PkgUpdateState::Unsupported);
        }
        return check_git(source);
    }
    // 本地路径等：原地目录，没有「更新」概念
    mk(source, PkgUpdateState::Unsupported)
}

fn check_npm(agent_dir: &Path, registry: &str, source: &str, npm: NpmSource) -> PkgUpdateResult {
    let installed = pi_link::skills::package_install_dir_in(agent_dir, source);
    let current = match read_installed_version(&installed) {
        Ok(v) => v,
        Err(e) => return mk_err(source, e),
    };
    let doc = match registry_doc(registry, &npm.name, REGISTRY_TIMEOUT) {
        Ok(d) => d,
        Err(e) => return mk_err(source, e),
    };
    match latest_from_registry(&doc, npm.version.as_deref()) {
        Ok(latest) => {
            // 082 v4.1：latest 平台不符（manifest.os 不含当前平台，如 0.9.49
            // 起的 pi-agent-browser-native 弃 win32）→ 装不上的更新不提示
            // （提示了执行侧 npm 也 EBADPLATFORM；钉住当前版继续用，安静
            // 同 082 error 态），开发构建留 trace 可诊断。
            let manifest_os = doc
                .get("versions")
                .and_then(|v| v.get(&latest.to_string()))
                .and_then(|m| m.get("os"));
            if !npm::os_compatible(manifest_os, npm::npm_platform()) {
                if cfg!(debug_assertions) {
                    eprintln!(
                        "[ext-updates] platform-blocked {source}: latest {latest} 不支持 {}，按无可更处理",
                        npm::npm_platform()
                    );
                }
                return mk(source, PkgUpdateState::UpToDate);
            }
            let state = if latest > current {
                PkgUpdateState::UpdateAvailable
            } else {
                PkgUpdateState::UpToDate
            };
            let mut res = mk(source, state);
            // 版本对进 UI（新会话更新卡行：名+现版 … 新版↑）
            res.current_version = Some(current.to_string());
            res.latest_version = Some(latest.to_string());
            res
        }
        Err(e) => mk_err(source, e),
    }
}

fn check_git(source: &str) -> PkgUpdateResult {
    let dir = pi_link::skills::package_install_dir(source);
    if !dir.is_dir() {
        return mk(source, PkgUpdateState::Error);
    }
    let git = |args: &[&str]| {
        // 基座走 git.rs::git_command（CREATE_NO_WINDOW + GIT_TERMINAL_PROMPT=0）
        let mut cmd = crate::services::git::git_command();
        cmd.args(args).current_dir(&dir);
        run_timeout(cmd, CMD_TIMEOUT)
    };
    // 本地 HEAD vs 上游：先解析 @{upstream}，解析不到退 HEAD（pi-web 同款）
    let local = match git(&["rev-parse", "HEAD"]) {
        Ok(o) => o.trim().to_string(),
        Err(_) => return mk(source, PkgUpdateState::Error),
    };
    let upstream = git(&["rev-parse", "--abbrev-ref", "@{upstream}"])
        .map(|o| o.trim().to_string())
        .unwrap_or_default();
    let head = match upstream.strip_prefix("origin/") {
        Some(branch) => format!("refs/heads/{branch}"),
        None => "HEAD".to_string(),
    };
    let remote = match git(&["ls-remote", "origin", &head]) {
        Ok(o) => o,
        Err(_) => return mk(source, PkgUpdateState::Error),
    };
    match first_commit_hash(&remote) {
        Some(hash) => {
            let state = if hash.eq_ignore_ascii_case(&local) {
                PkgUpdateState::UpToDate
            } else {
                PkgUpdateState::UpdateAvailable
            };
            let mut res = mk(source, state);
            // git 源无「新版号」语义（HEAD 对 HEAD）；实装包 package.json
            // 的 version 可读则作现版号进 UI（右侧仍只有 ↑）
            if let Ok(v) = read_installed_version(&dir) {
                res.current_version = Some(v.to_string());
            }
            res
        }
        None => mk(source, PkgUpdateState::Error),
    }
}

// ---------------------------------------------------------------------------
/// git 来源：`git:` 前缀或 https?/ssh/git:// URL。
fn is_git_source(source: &str) -> bool {
    if source.starts_with("git:") {
        return true;
    }
    let lower = source.to_ascii_lowercase();
    ["https://", "http://", "ssh://", "git://"]
        .iter()
        .any(|p| lower.starts_with(p))
}

/// 来源串是否钉了 ref/commit（钉死 → 不检测；pi-web hasGitRef 手写版）。
fn has_git_ref(source: &str) -> bool {
    let value = source.strip_prefix("git:").unwrap_or(source).trim();
    if let Some(rest) = value.strip_prefix("git@") {
        // scp 形式 git@host:path：path 段含 '@' 即钉 ref
        if let Some(i) = rest.find(':') {
            return rest[i + 1..].contains('@');
        }
    }
    if let Some(i) = value.find("://") {
        let host_end = i + 3;
        return match value[host_end..].find('/') {
            Some(s) => value[host_end + s + 1..].contains('@'),
            None => false,
        };
    }
    // 短形式 host/path
    match value.find('/') {
        Some(i) => value[i + 1..].contains('@'),
        None => false,
    }
}

// ---------------------------------------------------------------------------
// 子进程辅助（git 探测）
// ---------------------------------------------------------------------------

/// 带超时的子进程执行：输出小（版本串/hash），管道不会写满，轮询 try_wait
/// 到退出或超时强杀。Windows 下不弹控制台窗（CREATE_NO_WINDOW）。
fn run_timeout(mut cmd: Command, timeout: Duration) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("timed out".to_string());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(if err.trim().is_empty() {
            format!("exited with {status}")
        } else {
            err.into_owned()
        })
    }
}

/// ls-remote 输出首个 `<40..64 位 hex>\s` 行的 hash（pi-web 同款判定）。
fn first_commit_hash(out: &str) -> Option<&str> {
    out.lines().map(str::trim).find_map(|line| {
        let hash = line.split_whitespace().next()?;
        (hash.len() >= 40 && hash.len() <= 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
            .then_some(hash)
    })
}

fn offline() -> bool {
    std::env::var("PI_OFFLINE")
        .map(|v| {
            v.eq_ignore_ascii_case("1")
                || v.eq_ignore_ascii_case("true")
                || v.eq_ignore_ascii_case("yes")
        })
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Chat 接线
// ---------------------------------------------------------------------------

impl Chat {
    /// 揭幕后延迟加载（startup.rs 钩子）：后台检测全部扩展更新，结果进
    /// `aux.pi_extension_updates`。只读 + 网络，零写入，不阻塞揭幕；op 泵收尾
    ///（装/卸/更后）也会再调一次刷新。
    pub(crate) fn spawn_pi_extension_updates_check(&mut self, cx: &mut gpui::Context<Self>) {
        if self.aux.pi_extension_updates.checking {
            return;
        }
        self.aux.pi_extension_updates.checking = true;
        cx.notify();
        // cwd 对齐 mc_cli_op（执行侧 npm 的项目级 .npmrc 取源口径，v3 同源）
        let cwd = self.ws.cwd.clone();
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { check_all(cwd.as_deref()) })
                .await;
            let _ = this.update(cx, |c, cx| {
                c.aux.pi_extension_updates.results = results;
                c.aux.pi_extension_updates.checking = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// 更新单个扩展（详情 panel 按钮）。注意 `--extension` 不能与
    /// `--extensions` 同用（pi 解析期互斥，单给 `--extension` 即扩展目标）。
    pub(crate) fn mc_update_package(&mut self, source: String, cx: &mut gpui::Context<Self>) {
        if self.cfg.pkg_op.is_some() {
            return;
        }
        self.mc_clear_error(cx);
        self.cfg.pkg_op = Some(crate::settings::pi_extensions::PkgOp::Update(Some(
            source.clone(),
        )));
        self.mc_cli_op(
            vec!["update".into(), "--extension".into(), source],
            tr("extensions.updated_one").to_string(),
            cx,
        );
    }

    /// 更新全部扩展（新会话页通知 + 扩展页列表 title 按钮）。082 v4：**逐包**跑
    /// `update --extension`，不再一枪 `--extensions`——pi 会把全部过期包合成
    /// 一条 `npm install a@latest b@latest …`，任何一个包平台不符（实测：
    /// pi-agent-browser-native 0.9.49 起声明 os 不含 win32）npm 直接
    /// EBADPLATFORM 整批失败，表现为「更新全部永远失败」。逐包容错：单个
    /// 包失败不拖累其余；结束统一发一条消息（op 泵一次收尾），部分失败报
    /// 包名，全灭时带首包可读错误。
    pub(crate) fn mc_update_all_packages(&mut self, cx: &mut gpui::Context<Self>) {
        if self.cfg.pkg_op.is_some() {
            return;
        }
        self.mc_clear_error(cx);
        let rows: Vec<(String, String)> = self
            .aux
            .pi_extension_updates
            .results
            .iter()
            .filter(|r| r.state == PkgUpdateState::UpdateAvailable)
            .map(|r| (r.source.clone(), r.display_name.clone()))
            .collect();
        if rows.is_empty() {
            return;
        }
        // tx 先取：置 pkg_op 后再退出会永远转圈（op 泵等一条永远不来的消息）
        let Some(tx) = self.cfg.op_tx.clone() else {
            return;
        };
        self.cfg.pkg_op = Some(crate::settings::pi_extensions::PkgOp::Update(None));
        // 无项目态：与 mc_cli_op 同款，CLI cwd 落用户主目录
        let cwd = self.ws.cwd.clone().unwrap_or_else(|| {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("."))
        });
        std::thread::spawn(move || {
            let total = rows.len();
            let mut ok = 0usize;
            let mut failed: Vec<String> = Vec::new();
            let mut first_err = String::new();
            for (src, display) in &rows {
                match pi_link::vendor::run_cli(&cwd, &["update", "--extension", src.as_str()]) {
                    Ok(_) => ok += 1,
                    Err(e) => {
                        if first_err.is_empty() {
                            first_err = compact_cli_err(&e);
                        }
                        failed.push(display.clone());
                    }
                }
            }
            let msg = if failed.is_empty() {
                tr("extensions.updated_all").to_string()
            } else if ok == 0 {
                // 全灭：给首包的可读错误（含 EBADPLATFORM 真因）
                crate::i18n::tf(
                    tr("extensions.pi_failed"),
                    &[
                        ("cmd", format!("update --extension {}", rows[0].0)),
                        ("err", first_err),
                    ],
                )
            } else {
                crate::i18n::tf(
                    tr("extensions.updated_partial"),
                    &[
                        ("ok", ok.to_string()),
                        ("total", total.to_string()),
                        ("names", failed.join(", ")),
                    ],
                )
            };
            let _ = tx.unbounded_send(msg);
        });
        cx.notify();
    }

    /// 090-10 混排：PF 市场索引预取（splash-gate 延迟泵调，揭幕后才跑）。
    /// pf_scan 是 N+2 串行 HTTP（比 082 检测稍慢），后台线程 + 完成才把 PF
    /// 行追加进卡——绝不阻塞启动与新会话页首帧；失败安静（debug stderr），
    /// 索引缺位时 PF 行静默缺席（安静原则同 082）。单飞防重入。
    pub(crate) fn spawn_pf_updates_check(&mut self, cx: &mut gpui::Context<Self>) {
        if self.aux.pi_extension_updates.pf_checking {
            return;
        }
        self.aux.pi_extension_updates.pf_checking = true;
        cx.spawn(async move |this, cx| {
            let scanned = cx
                .background_executor()
                .spawn(async move { pi_link::market::pf_scan::fetch() })
                .await;
            let _ = this.update(cx, |c, cx| {
                c.aux.pi_extension_updates.pf_checking = false;
                match scanned {
                    Ok(ix) => {
                        store_index(ix);
                        c.aux.pi_extension_updates.pf_rows = collect_pf_rows();
                    }
                    Err(e) => {
                        if cfg!(debug_assertions) {
                            eprintln!("[ext-updates] pf index fetch failed: {e}");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// PF op（装/更/卸）或索引变化后的行刷新（PF 完成闭包调用；同步算，
    /// 见 [`collect_pf_rows`] 的成本说明）。
    pub(crate) fn refresh_pf_update_rows(&mut self, cx: &mut gpui::Context<Self>) {
        self.aux.pi_extension_updates.pf_rows = collect_pf_rows();
        cx.notify();
    }

    /// 更新全部（新会话页混排卡专用，标题【扩展更新】）：先 PF 批量（链条
    /// 挂 pf_install 完成闭包，见 pf_market::pf_install；min_pf 拒载在设
    /// pending 之前 return、不触发完成闭包，播种必须预过滤防卡死），队列
    /// 耗尽后接 pi CLI 更新（op 泵自动重检 082）。设置·扩展页按钮保持
    /// pi-only，不走这里。
    pub(crate) fn mc_update_all_ext_and_pf(&mut self, cx: &mut gpui::Context<Self>) {
        if self.cfg.pkg_op.is_some()
            || self.aux.market.pf.pending.is_some()
            || self.aux.market.pf.mixed_batch
        {
            return;
        }
        self.mc_clear_error(cx);
        let mut queue: VecDeque<String> = self
            .aux
            .pi_extension_updates
            .pf_rows
            .iter()
            .filter(|r| {
                index_snapshot()
                    .entry(&r.name)
                    .is_some_and(min_pf_satisfied)
            })
            .map(|r| r.name.clone())
            .collect();
        if queue.is_empty() {
            // 无可更 PF 插件（或全部 min_pf 不满足）：退化 pi-only（原 082 路径）
            if self.aux.pi_extension_updates.available() > 0 {
                self.mc_update_all_packages(cx);
            }
            return;
        }
        let first = queue.pop_front().expect("queue 非空");
        self.aux.market.pf.mixed_batch = true;
        self.aux.market.pf.update_queue = queue;
        self.pf_update(first, cx);
    }
}

#[cfg(test)]
mod tests;
