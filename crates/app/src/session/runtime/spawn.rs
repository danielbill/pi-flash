//! pi 进程 spawn 参数装配：`--session`/工具预设/扩展挂载/模型思考旗标/
//! 执行域 shim 全在这一个函数收口；挂载源注册过滤（tc6）判定件同住。

use futures::channel::mpsc::UnboundedReceiver;
use pi_link::protocol::Event;
use std::path::Path;

use super::*;

/// 挂载源放行判定（tc6）：插件包源（`/plugins/<pkg>/…`）须注册在案且未停用；
/// 非插件包源（PF 扩展等）不过问。
pub(super) fn ext_source_allowed(src: &str, ledger: &[pi_link::pf_plugins::LedgerEntry]) -> bool {
    let norm = src.replace('\\', "/");
    if !norm.contains("/plugins/") {
        return true;
    }
    ext_source_registered(src, ledger)
}

/// 挂载源注册状态检查（90-9 §8 摘除面，tc6）：src 形如 `<…>/plugins/<pkg>/…`
/// → 包目录须有清单（未卸载）且台账未停用。清单两档布局都认（090-10 版本层
/// `<pkg>/<ver>/pf-plugin.toml` / 平铺 dev `<pkg>/pf-plugin.toml`）——只认顶层
/// 会把已装包误判成已卸载，ext 被 spawn 过滤。
pub(super) fn ext_source_registered(
    src: &str,
    ledger: &[pi_link::pf_plugins::LedgerEntry],
) -> bool {
    let norm = src.replace('\\', "/");
    let Some(idx) = norm.rfind("/plugins/") else {
        return false;
    };
    let rest = &norm[idx + "/plugins/".len()..];
    let Some(pkg) = rest.split(['/', '\\']).next() else {
        return false;
    };
    if pkg.is_empty() {
        return false;
    }
    let pkg_dir = std::path::Path::new(&norm[..idx + "/plugins/".len() + pkg.len()]);
    if pi_link::service_ext::pkg_manifest_path(pkg_dir).is_none() {
        return false; // 已卸载
    }
    // pkg 是**磁盘目录名**（`@scope__slug` 或 dev 平铺短名）；台账 name 是
    // scope 名（`@scope/slug`）。dir_aliases 只吃 scope 名（单向 /→__），
    // 喂目录名恒等返回、永不命中——market 插件 ext 全被这里过滤掉。双向口径都比一遍。
    ledger.iter().any(|l| {
        !l.disabled
            && (pi_link::pf_plugins::dir_name(&l.name) == pkg
                || l.name == pkg
                || l.name.rsplit('/').next() == Some(pkg))
    })
}

impl SessionRuntime {
    /// all-sessions 插件动态挂载源（契约 v5.1 pi_extensions[].scope）：启用中
    /// 且声明全会话生效的插件，其包内 ext 绝对路径逐个解析（两档布局）返回。
    /// 停用（ledger disabled 位）/卸载（清单消失）/清单损坏 = 不注入（不毒死
    /// spawn）。可单测（plugins_dir 注入）。
    pub(super) fn all_sessions_mounts(
        ledger: &[pi_link::pf_plugins::LedgerEntry],
        plugins_dir: &std::path::Path,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for entry in ledger.iter().filter(|l| !l.disabled) {
            let pkg_dir = plugins_dir.join(pi_link::pf_plugins::dir_name(&entry.name));
            let Some(manifest_path) = pi_link::service_ext::pkg_manifest_path(&pkg_dir) else {
                continue; // 已卸载
            };
            let Some(dir) = manifest_path.parent() else {
                continue;
            };
            if let Err(e) = crate::pf_plugin::manifest::parse_manifest(dir) {
                eprintln!(
                    "[session-ext] all-sessions 清单解析失败（{}）: {e}；跳过注入",
                    manifest_path.display()
                );
                continue; // 清单损坏
            }
            let m = crate::pf_plugin::manifest::parse_manifest(dir).expect("上方已验证可解析");
            if !m.pi_ext_all_sessions || m.pi_extensions.is_empty() {
                continue;
            }
            for rel in &m.pi_extensions {
                out.push(m.dir.join(rel).to_string_lossy().into_owned());
            }
        }
        out
    }

    /// Spawn (or respawn) the pi process for this session. `background`
    /// callers wrap this on the background executor; returns the event
    /// receiver for the pump.
    pub(crate) fn spawn(&mut self) -> Option<UnboundedReceiver<Event>> {
        // 只读观察窗永不 spawn（044-0）：子会话的驱动权归父 pi 进程，这里
        // 再起一个进程 = 第二驱动（分叉账本/双花 token）。所有 spawn 入口
        // （open 预热/ensure_spawned/发送链）都汇到这一道闸。
        if self.observer {
            return None;
        }
        let mut extra: Vec<String> = Vec::new();
        if let Some(f) = &self.file {
            extra.push("--session".into());
            extra.push(f.to_string_lossy().into());
        }
        // tc6：挂载源注册过滤的台账（custom 档 ext_sources + store 清单共用）
        let ledger = pi_link::pf_plugins::load_ledger();
        // 090-10 版本层自愈：ext_sources 里的挂载路径可能指着上一版本的
        // 目录（运行中升级插件 / 台账自愈前的存量）——先重解析再拼参数，
        // 免得两段（custom 档 / 台账段）各挂一份或挂上死的 `-e`
        let (healed_ext, ext_changed) = pi_link::session_ext::resolve_sources(&self.ext_sources);
        if ext_changed {
            self.ext_sources = healed_ext;
        }
        // 工具档位（034 R7，2026-12-07 架构重做）：三档**单一 spawn 形状**，
        // 不再按档位发 `--tools` / `--no-tools` 差异参数——旧路每次切档 =
        // kill + 新开 + resume 文件末条，池化 fire-and-forget 下交接失败即
        // 分叉树（13:06 事故）。档位是会话状态：gate 扩展
        // （assets/full_activate.ts，全档位恒挂载）把 active 集对齐到档位表，
        // 切档 = `/pf-preset <key>` 命令——进程不重启、会话不 resume、树
        // 不分叉（pi-web 同款 in-process setActiveToolsByName）。
        //
        // 配方 = 全量+ 档原配方对三档统一生效：`-ne` 精确集 + 会话级插件
        // 清单（031 session-ext：清单按会话保存，pi 自发现是全局/项目级、
        // 表达不了「这个会话勾了 A 没勾 B」，所以必须 PF 显式拼）+ 内置扩展
        // + gate。只读/默认档下插件与 MCP 照常装载（会话级开关是插件的，
        // 不是档位的），但 gate 只声明档位表内的工具——MCP/插件工具对模型
        // 不可见不可调（用户裁决 2026-12-07：只读/默认不得读 MCP）。
        {
            let ext_sources: Vec<String> = {
                let mut v = self.ext_sources.clone();
                v.retain(|src| ext_source_allowed(src, &ledger));
                v
            };
            extra.extend(crate::session::tools_recipe::preset_args(
                &ext_sources,
                &self.cwd,
            ));
        }
        // 外部委派面与 `agent` 撞车（2026-11-08 真机）：billion-context 扩展会注册
        // `acp_delegate` / `_wait` / `_cancel`（默认异步 + runId，与 PF 的
        // dispatch-and-return 语义相反）。模型拿 childId 去 `acp_delegate_wait`
        // 报错、再把 `subagent({ action: "list" })` 当状态轮询，最后 `bash sleep 30`。
        // 关它靠 `pi.subagents.enabled=false`（044-5 §4.7），但那份配置会被
        // bili 自己的 web UI 整份重写成它的 schema（已实测丢键），所以这里在
        // spawn 参数上再钉一次：denylist 对扩展工具同样生效。
        // 会话级 MCP 显式集（2026-12-01 二段式 + 快照）并入同一 denylist：--exclude-tools
        // 是 last-wins（pi cli args.js 赋值语义），重复 push 会覆盖 acp 段——
        // 必须单参数合并。名单外 enabled server 用 `mcp__<名>__*` 通配排除
        // （denylist 对 MCP 工具生效，pi Pattern `*` 匹配）；None = 不干预。
        // 普通会话与任务会话同口径（session_mcp_servers：任务配方或会话内勾选）。
        let mut denied: Vec<String> = vec![
            "acp_delegate".into(),
            "acp_delegate_wait".into(),
            "acp_delegate_cancel".into(),
        ];
        if let Some(want) = &self.session_mcp_servers {
            let (entries, _) = pi_link::mcp::load(Some(&self.cwd));
            // 会话级 MCP 开关快照（2026-12-01）：pi 装载期只认文件里的
            // `enabled`、CLI 无开关，但 pi-mcp-adapter 认 `--mcp-config <文件>`
            // 作为本进程的 config 源（pi 本体把未知长选项存进 unknownFlags，
            // 不报错）。快照只写开关位 `disabled`，按字段合并在全局定义之上
            // ——配方的“全局关但点选”的 server 能连上，且**不往用户项目里
            // 落 `.pi/mcp.json`**（实测：写 enabled:true 无效，adapter 只认
            // 自己的 disabled）。
            // 2026-12-04 回归补丁：合并后定义含 `disabled:false`，而 adapter
            // 项目 server 信任门按**合并后定义**算哈希 ⇒ 与历史批准记录（裸
            // 定义）失配；可信项目 + RPC 非交互（无法弹审批框）下一律
            // "approval-required" 封禁。快照落盘成功即同传
            // `--mcp-project-servers allow`（仅本进程）：会话菜单勾选即知情
            // 同意；项目不受信时仍按 "untrusted" 封禁，信任边界不变。
            let mut enable: Vec<String> = Vec::new();
            let mut disable: Vec<String> = Vec::new();
            // 写**完整**开关表（选中 disabled:false / 未选中 disabled:true）：
            // 快照自描述，不依赖全局态；会话区 MCP 菜单也读这张表。
            for e in &entries {
                if want.contains(&e.name) {
                    enable.push(e.name.clone());
                } else {
                    disable.push(e.name.clone());
                }
            }
            let unknown: Vec<String> = want
                .iter()
                .filter(|w| !entries.iter().any(|e| &e.name == *w))
                .cloned()
                .collect();
            match pi_link::paths::session_mcp_config_file(&self.key) {
                Some(path) => {
                    match pi_link::mcp::write_session_mcp_config(&path, &enable, &disable) {
                        Ok(()) => {
                            crate::tasks::tasks_log(&format!(
                                "会话 MCP 快照：开 [{}] 关 [{}] → {}",
                                enable.join(", "),
                                disable.join(", "),
                                path.display()
                            ));
                            extra.push("--mcp-config".into());
                            extra.push(path.to_string_lossy().into_owned());
                            extra.push("--mcp-project-servers".into());
                            extra.push("allow".into());
                        }
                        Err(e) => crate::tasks::tasks_log(&format!(
                            "会话 MCP 快照写入失败（{e}），退回 denylist 口径"
                        )),
                    }
                }
                None => crate::tasks::tasks_log("会话 MCP 快照：数据目录不可用，跳过"),
            }
            if !unknown.is_empty() {
                crate::tasks::tasks_log(&format!(
                    "任务 MCP 配方含未配置的 server（已忽略）: {}",
                    unknown.join(", ")
                ));
            }
            // denylist 依旧兼存：adapter 之外的源（~/.agents、mcp-adapter.json
            // 等）里的 server 不认识，按名字排除它们的工具。
            let mut mcp_denied: Vec<String> = entries
                .iter()
                .filter(|e| e.enabled && !want.contains(&e.name))
                .map(|e| format!("mcp__{}__*", e.name))
                .collect();
            mcp_denied.sort();
            mcp_denied.dedup();
            denied.extend(mcp_denied);
        }
        extra.push("--exclude-tools".into());
        extra.push(denied.join(","));
        // 会话级扩展清单（031 session-ext.json；契约 v2.4/v3 pi_extensions
        // 的挂载通道）：**所有档位统一消费**——此前只有 custom 档读它，
        // 插件 ext 在 full/default 档下永远挂不上（-e 缺席，出码/收发无人
        // 执行）。已挂过的（custom 档经 ext_sources）不重复。
        let mut spawned_mounts: Vec<String> = Vec::new();
        if let Some(store) = pi_link::session_ext::store_path() {
            // 停用/卸载后的残留挂载条目必须失效（store 只增不减，spawn 前按注册状态
            // 过滤）。版本换代同样自愈 + 回写（090-10）：台账里
            // 的绝对路径带版本目录，插件升级后旧目录被删 → 死 `-e` 让 pi 起
            // 不来
            let raw = pi_link::session_ext::read_for(&store, &self.key);
            let (mounts, changed) = pi_link::session_ext::resolve_sources(&raw);
            if changed && let Err(e) = pi_link::session_ext::write_for(&store, &self.key, &mounts) {
                eprintln!("[session-ext] 挂载台账自愈回写失败（{}）: {e}", self.key);
            }
            // custom 档已挂集（换算形态）：ext_sources 存的是 npm: scheme 源，
            // 与下方换算后的 managed 路径不同形，字符串级 same_source 会漏判
            // → 同一包 custom 档挂路径、台账段挂 npm: 各一份（pi 里双开 →
            // 工具冲突 error）。两边统一到换算形态再比。
            let ext_mounted =
                crate::session::tools_recipe::resolve_ext_sources(&self.ext_sources, &self.cwd);
            for src in mounts {
                // 契约 v4：插件的 pi/*.mjs 是执行域入口，再当扩展挂载会整批 -e 失败
                if pi_link::service_ext::is_exec_entry(std::path::Path::new(&src)) {
                    continue;
                }
                if !ext_source_allowed(&src, &ledger) {
                    continue;
                }
                // npm: 源换 managed 安装路径（custom 档 resolve_ext_sources 同
                // 口径）：`-e npm:x` 在 pi 按 temporary scope 解析，每次 reload
                // 都对 registry 查更新（串行 `npm view`，弱网 10s/包）——插件
                // 尾部（usage/footer）迟到 10s+ 的元凶；换本地目录后走 local
                // 分支：零网络、零临时安装。未装时原样回退，pi 临时安装兼做
                // 兜底（2026-12-12 048 会话转圈 3-4s 调查）。
                let src = crate::session::tools_recipe::resolve_ext_sources_at(
                    std::slice::from_ref(&src),
                    &pi_link::config::agent_dir(),
                    &self.cwd,
                )
                .pop()
                .unwrap_or(src);
                // 记账：过了过滤的挂载源 = 本次进程会带着的 ext（custom 档经
                // ext_sources 传的也算——它们同样在 -e 里）
                spawned_mounts.push(src.clone());
                if !ext_mounted
                    .iter()
                    .any(|e| pi_link::session_ext::same_source(e, &src))
                {
                    extra.push("-e".into());
                    extra.push(src);
                }
            }
        }
        // all-sessions 挂载（契约 v5.1 pi_extensions[].scope）：hook 型插件声明
        // 全会话生效——不落会话台账（台账只管 bound 绑定），spawn 时按启用清单
        // 动态并入；停用/卸载即不再注入。已带的（台账段/ext_sources）不重复挂。
        if let Some(plugins_dir) = pi_link::paths::plugins_dir() {
            for src in Self::all_sessions_mounts(&ledger, &plugins_dir) {
                // 契约 v4：执行域入口不再当扩展挂载（同台账段口径）
                if pi_link::service_ext::is_exec_entry(std::path::Path::new(&src)) {
                    continue;
                }
                if spawned_mounts
                    .iter()
                    .chain(self.ext_sources.iter())
                    .any(|e| pi_link::session_ext::same_source(e, &src))
                {
                    continue;
                }
                spawned_mounts.push(src.clone());
                extra.push("-e".into());
                extra.push(src);
            }
        }
        // 计划模式扩展（031-1 P0）：全档位 `-e` 挂载——闸门在 pi 进程内
        // （tool_call 打回写操作，无工具集切换），机制与定位见 crate::mode。
        extra.extend(crate::mode::mount_args());
        // 会话类型标记扩展（046）：全档位 `-e` 挂载，自身按 env 无值零动作
        // ——task 会话（PF_SESSION_TYPE=task）落 pf/session-type entry，
        // 见 crate::tasks::session_type。
        extra.extend(crate::tasks::session_type::mount_args());
        // 对话内建任务扩展（046-S6）：全档位 `-e` 挂载，自身按 env 无值
        // 零注册——注册门在扩展头部（PF_TASK_ENDPOINT/TOKEN 缺席即返），
        // 见 crate::tasks::schedule_task。
        extra.extend(crate::tasks::schedule_task::mount_args());
        // 模型就地切换扩展（全档位 `-e` 恒挂，自身零注册门）：set_model 被拒时
        // 同进程重读目录再切，不重绑进程——重绑会杀掉在跑的后台任务。恒挂
        // 是硬约束：-e 清单进共车池键，条件挂载会让池键漂移。
        extra.extend(crate::session::model_switch::mount_args());
        // pi 原则：不逐次审批工具调用（vendor security.md），任何档位都
        // 不挂 permission 门禁；扩展自己的 ctx.ui.* 请求仍照常呈现（060 翻案）。
        // draft picks made before the process existed ride the spawn flags
        // (pi CLI parity: --model provider/id, --thinking level)
        // 042-3：无手选时落默认模型（唯一真相源 = pi settings.json，星标同源）
        // ——只在全新 draft（`file` 空）生效，重绑/恢复的会话不强行切模型。
        // 用户手选（pending_model）优先于默认。
        // clone 不 take（2026-11-10 真机割裂）：pi 冷启动 1-3s+，首个
        // get_state 到达前标签三段链（pending → state → 新会话默认）会跌进
        // 默认模型、state 一到又跳回手选——挑中模型必须撑满这段窗口。清账
        // 在 get_state 响应臂（response.rs）：state 即真值源，pi 解析失败
        // 回落默认时也不被旧手选遮蔽。
        let model = match self.pending_model.clone() {
            Some(m) => Some(m),
            None if self.file.is_none() => self.default_model.clone(),
            None => None,
        };
        if let Some((provider, id)) = model {
            extra.push("--model".into());
            extra.push(format!("{provider}/{id}"));
        }
        if let Some(level) = self.thinking_override.clone() {
            extra.push("--thinking".into());
            extra.push(level);
        }
        // 执行域挂载（90-6）：存在实例配置 → 挂宿主自带 shim + 交付配置指针。
        // 配置由 Chat 侧随插件装/卸同步（svc_sync_configs）；spawn 只消费。
        let mut envs: Vec<(String, String)> = Vec::new();
        // 005 §② 身份注入：ext 的会话身份由宿主给定（= 挂载台账键 / 命令
        // env session.key 规范键），插件不再用 uuid/getSessionFile/argv 猜
        // （首条消息前 undefined + uuid 随重启漂移，门控必失配——真机
        // 2026-11-03）。所有 pi 扩展通用。
        envs.push(("PF_SESSION_KEY".into(), self.key.clone()));
        // 001-4：PF 数据目录（路径类白名单，001-2 §5）——pfctx_manager 扩展
        // 靠它定位 app-settings.json（query）与 pfctx.log。子进程继承父 env，
        // 这里补的是「父进程未显式设置 = 默认目录」情形。
        if let Some(dir) = pi_link::paths::dir() {
            envs.push(("PI_FLASH_DIR".into(), dir.to_string_lossy().into_owned()));
        }
        // 044-0 模块设置传导：并发/深度从设置页到 pf-subagents（env 覆盖
        // 扩展默认值；模块开关关着 = 空 vec，委派停用无意义）。
        envs.extend(crate::services::workspace::subagent_envs());
        // 界面语言传导：pf-runaway-guard 等扩展的用户可见文案（重试消息/通知）
        // 靠它选语言（zh-CN/zh-TW/en，缺省 zh-CN）。spawn 参数语义：切换语言后
        // 新起进程生效（同模块开关），已存活进程不变。
        envs.push(("PI_FLASH_LANG".into(), crate::i18n::pi_lang_env().into()));
        // 046 会话 type（2026-11-22 拍板 user/sub/task）：session_type.ts
        // 扩展据此落 pf/session-type custom entry；None = user 不传 env。
        if let Some(t) = self.session_type {
            envs.push(("PF_SESSION_TYPE".into(), t.to_string()));
        }
        // 046-S6 计划任务工具回调（127.0.0.1 + token）：task 会话不注入
        // =（递归硬门）任务会话里工具因无 env 不注册；端点未起（auto_tasks
        // 关）同样不注入。user/sub 会话拿到后，schedule_task 工具才可用。
        if self.session_type != Some("task") {
            if let Some((url, token)) = crate::services::task_endpoint::spawn_env() {
                envs.push(("PF_TASK_ENDPOINT".into(), url));
                envs.push(("PF_TASK_TOKEN".into(), token));
            }
        }
        if let Some(base) = pi_link::paths::dir() {
            if let Some(cfg) = pi_link::service_ext::config_path_if_any(&base, &self.key) {
                if cfg.is_file() {
                    match pi_link::service_ext::shim_path() {
                        Some(shim) => {
                            extra.push("-e".into());
                            extra.push(shim.to_string_lossy().into_owned());
                            // 信箱残留清零：上一轮已消费事件不得重放（至多一次）
                            if let Some(token) =
                                pi_link::service_ext::token_if_any(&base, &self.key)
                            {
                                pi_link::service_ext::reset_spools(&base, &token);
                            }
                            pi_link::service_ext::note_shim(
                                &base,
                                &format!("挂载 shim={} cfg={}", shim.display(), cfg.display()),
                            );
                            envs.push(("PF_SVC_CONFIG".into(), cfg.to_string_lossy().into_owned()));
                        }
                        None => {
                            eprintln!("[pf-svc] 本构建缺执行域 shim，service 落空（{}）", self.key);
                            pi_link::service_ext::note_shim(
                                &base,
                                &format!("shim 定位失败 key={}", self.key),
                            );
                        }
                    }
                }
            }
        }
        // 本次进程实际携带的挂载源快照（存活判定用，见字段注释）
        self.spawned_mounts = spawned_mounts;
        // 046/044/001 模块运行时开关（三个布尔值两条路径共用）——
        // 开发旗标 && 用户面；关着就不挂对应扩展。
        let mount_subagents = crate::services::workspace::subagent_module_active();
        let mount_pfctx_manager = crate::services::workspace::agent_self_debug();
        // 095-1：任务模块开关（设置页未接，恒 true）——实际可见性由
        // 默认开、可显式关停的开发旗标 `taskrunner` 把守。
        let mount_taskrunner = true;

        // 048 P2b：共车池路径（dev-flags `multiplex_pool`，2026-12-03 起默认开；
        // 回滚 PI_FLASH_MULTIPLEX_POOL=0）。装配
        // 逻辑共用（extra/envs 同源同序），出口分叉：params 化 mux 会话
        // （3 会话共 1 进程）或 args 化单进程（现状）。池路径失败不静默
        // 回退单进程——spawn 失败语义与现状一致（用户重试），避免"旗标
        // 开了但悄悄走老路"的误导。
        if pi_link::dev_flags::enabled("multiplex_pool") {
            // 宿主托管扩展（subagents/pfctx/taskrunner）：solo 路径由
            // `client::spawn` 拼 `-e`，池化不经过它——必须在这里补上同源
            // 清单，否则共车会话静默丢 `subagent`/`pfctx_*`/`schedule_task`
            // （2026-12-03 真机实录：重启后派发工具 not found）。
            for ext in pi_link::client::host_mount_extensions(
                mount_subagents,
                mount_pfctx_manager,
                mount_taskrunner,
            ) {
                extra.push("-e".into());
                extra.push(ext.to_string_lossy().into_owned());
            }
            let params = spawn_params(&self.cwd, &extra, &envs);
            // 预热模式（2026-12-10 启动预热）：装配到此为止，不建会话。
            // ⚠ 归因修正（当日实测）：只把池进程拉起来不够——node 运行 45s
            // 后首个 session_new 仍要 3.3s。贵的是进程内**首次扩展装载**
            // （转译 + 模块图求值 2.5~2.8s，一次性；同清单第二次 0.08s）。
            // 所以用草稿同款清单跑一次深度预热（不建会话、不跑 session_start）
            // 把这笔钱在启动期付掉。不出下面的 sid= 日志（key=prewarm 非真会话）。
            if self.prewarm_only {
                let exts: Vec<String> = params["extensions"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let t0 = std::time::Instant::now();
                let warm = serde_json::json!({
                    "cwd": params["cwd"],
                    "extensions": params["extensions"],
                    "noExtensions": params["noExtensions"],
                });
                let r = pi_link::multiplex_pool::pool_for(&exts, &envs)
                    .and_then(|p| p.prewarm_deep_wait(&warm, std::time::Duration::from_secs(30)));
                match r {
                    Ok((pid, Ok(mux_ms))) => pi_link::client::ext_trace(&format!(
                        "[perf] pool prewarm deep ok pid={pid} exts={} mux_ms={mux_ms} total={:?}",
                        exts.len(),
                        t0.elapsed()
                    )),
                    Ok((pid, Err(e))) => pi_link::client::ext_trace(&format!(
                        "[perf] pool prewarm deep incomplete pid={pid}: {e} (took={:?})",
                        t0.elapsed()
                    )),
                    Err(e) => pi_link::client::ext_trace(&format!(
                        "[perf] pool prewarm failed: {e} (took={:?})",
                        t0.elapsed()
                    )),
                }
                return None;
            }
            // 048 P2b 验收排查：池化会话的扩展面/档位可见化（-e 清单短名），
            // 「重启后 footer/工具面缺失」类问题第一现场就是这行。
            {
                let exts = params["extensions"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str())
                            .map(|s| {
                                std::path::Path::new(s)
                                    .file_stem()
                                    .map(|x| x.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| s.to_string())
                            })
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .unwrap_or_default();
                pi_link::client::ext_trace(&format!(
                    "[multiplex-pool] sid={} params: preset={} exts=[{}] noExt={} model={}",
                    self.key, self.tools_preset, exts, params["noExtensions"], params["model"]
                ));
            }
            let ev = self.agent.spawn_pooled_with(&self.key, &params, &envs);
            if ev.is_some() {
                // 验收可查：同一 pid 出现在多条日志里＝多会话共车（048 P2）。
                let pid = self
                    .agent
                    .session
                    .as_ref()
                    .and_then(|s| s.id())
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "?".into());
                pi_link::client::ext_trace(&format!(
                    "[multiplex-pool] sid={} pooled spawn ok pid={} epoch={}",
                    self.key, pid, self.agent.epoch
                ));
            }
            return ev;
        }
        self.agent.spawn_with(
            &self.cwd,
            &extra,
            &envs,
            mount_subagents,
            mount_pfctx_manager,
            mount_taskrunner,
        )
    }
}

/// 装配产物（args/envs）→ mux session_new params（048 P2b）。
///
/// 纯追加解析器：extra 是规整的 flag/value 交替序列（spawn 装配函数的
/// push 语义保证），逐对读出；未知 flag 忽略（保守）。池键由
/// `spawn_pooled` 内部从 params.extensions 读出参与，envs 白名单在
/// pool_for 内过滤——本函数只做形状翻译。
fn spawn_params(cwd: &Path, extra: &[String], envs: &[(String, String)]) -> serde_json::Value {
    use serde_json::json;
    let mut p = json!({ "cwd": cwd.to_string_lossy() });
    let mut extensions: Vec<String> = Vec::new();
    // adapter 私有旗标统一走 unknownFlags 成对数组（见 --mcp-config 分支
    // 注释）；多条旗标累积成对数组，禁止整表覆盖。
    let mut unknown_flags: Vec<Vec<String>> = Vec::new();
    let mut i = 0;
    while i < extra.len() {
        let flag = extra[i].as_str();
        let value = extra.get(i + 1);
        match flag {
            "--session" => {
                if let Some(v) = value {
                    p["sessionFile"] = json!(v);
                }
                i += 2;
            }
            "-e" => {
                if let Some(v) = value {
                    extensions.push(v.clone());
                }
                i += 2;
            }
            "--tools" => {
                if let Some(v) = value {
                    p["tools"] = json!(v.split(',').filter(|s| !s.is_empty()).collect::<Vec<_>>());
                }
                i += 2;
            }
            "--no-tools" => {
                p["noTools"] = json!("all");
                i += 1;
            }
            // 档位语义：`-ne` = 不装默认/用户全局扩展，只装显式 `-e`
            // （full/full+ 档 tools_recipe 恒定带）。池化路径不走 CLI 参数
            // 解析，必须显式映射，否则共车会话会额外吞进用户全局扩展与
            // npm 包，工具面与单进程形状不一致。
            "-ne" | "--no-extensions" => {
                p["noExtensions"] = json!(true);
                i += 1;
            }
            "--exclude-tools" => {
                if let Some(v) = value {
                    p["excludeTools"] =
                        json!(v.split(',').filter(|s| !s.is_empty()).collect::<Vec<_>>());
                }
                i += 2;
            }
            "--mcp-config" | "--mcp-project-servers" => {
                // pi 本体 applyExtensionFlagValues 把该可迭代按 `[名, 值]`
                // **成对解构**（solo 路径 parseArgs 把 `--x` 去连字符存 Map）。
                // mux 无 CLI 解析，这里必须手造成对数组且名字去掉 `--`
                // （pi-mcp-adapter registerFlag("mcp-config")/
                // registerFlag("mcp-project-servers") 的注册键）——
                // 曾发扁平 ["--mcp-config", v]：解构出 "-"/首字符当名字，
                // 旗标落 unknown 被丢弃，adapter 回落全局 mcp.json（全关）
                // ⇒ 共车会话内勾选 MCP 静默失效（2026-12-03 真机回归）。
                if let Some(v) = value {
                    unknown_flags.push(vec![flag.trim_start_matches('-').to_string(), v.clone()]);
                }
                i += 2;
            }
            "--model" => {
                // pi CLI parity：provider/id 斜杠拆（mux L241-244 同口径）
                if let Some(v) = value {
                    let mut it = v.splitn(2, '/');
                    if let (Some(provider), Some(id)) = (it.next(), it.next()) {
                        p["provider"] = json!(provider);
                        p["model"] = json!(id);
                    }
                }
                i += 2;
            }
            "--thinking" => {
                if let Some(v) = value {
                    p["thinking"] = json!(v);
                }
                i += 2;
            }
            // tools_recipe 的 -ne / --extension-dir 等装配细节 flag：
            // -ne 的语义由 extensions 非空承载（mux 侧 extensionFlagValues），
            // 未知 flag 保守忽略
            _ => i += 1,
        }
    }
    if !unknown_flags.is_empty() {
        p["unknownFlags"] = json!(unknown_flags);
    }
    if !extensions.is_empty() {
        p["extensions"] = json!(extensions);
    }
    let env_obj: serde_json::Map<String, serde_json::Value> =
        envs.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    p["env"] = serde_json::Value::Object(env_obj);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 共车回归（2026-12-03）：--mcp-config 必须译成 **成对数组** 且名字
    /// 不带 `--`（pi applyExtensionFlagValues 逐对解构 + registerFlag
    /// 注册键 "mcp-config"）。扁平数组/带连字符都会 miss 注册表，旗标被
    /// 当未知选项丢弃 → 会话级 MCP 开启静默失效。
    #[test]
    fn mcp_config_flag_maps_to_pair_shape_without_dashes() {
        let p = spawn_params(
            std::path::Path::new("D:/proj"),
            &[
                "--mcp-config".into(),
                "D:/tmp/mcp/s1.json".into(),
                // 2026-12-04 回归：快照落盘必同传 project-servers allow，
                // 否则合并定义哈希与历史批准失配 ⇒ 可信项目 RPC 会话被
                // "approval-required" 封禁（见 spawn 装配处注释）。
                "--mcp-project-servers".into(),
                "allow".into(),
            ],
            &[],
        );
        let flags = p["unknownFlags"].as_array().expect("unknownFlags 数组");
        assert_eq!(flags.len(), 2, "两条旗标各一对，且不互相整表覆盖");
        let pair = flags[0].as_array().expect("成对（数组套数组）");
        assert_eq!(pair.len(), 2);
        assert_eq!(pair[0], serde_json::json!("mcp-config"), "名字去掉 --");
        assert_eq!(pair[1], serde_json::json!("D:/tmp/mcp/s1.json"));
        let pair2 = flags[1].as_array().expect("成对（数组套数组）");
        assert_eq!(pair2[0], serde_json::json!("mcp-project-servers"));
        assert_eq!(pair2[1], serde_json::json!("allow"));
        // mux 透传给 extensionFlagValues 后 for-of 逐对解构必须命中：
        // 形状上等价于 pi solo 路径 parseArgs 产出的 Map 条目。
    }
}
