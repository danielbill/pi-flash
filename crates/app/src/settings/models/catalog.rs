//! 模型目录供给：共享目录读取、显示名、排序键、内置/自定义判别、
//! 内置目录 sweep。

use super::*;

impl Chat {
    /// Provider ids in available-models display order.
    pub(crate) fn mc_provider_ids(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        // 借用迭代（2026-11-05：原 catalog_for 整份克隆只为取 provider 去重）
        for m in self.catalog_slice_for(self.project()) {
            if !out.contains(&m.provider) {
                out.push(m.provider.clone());
            }
        }
        // auth.json 凭据 provider 也算一行（TypeSafe 奇偶校验：有 key、0 个
        // 可用模型也显示，pi-web activeApiKey parity）
        for (p, _) in &self.cfg.mc_creds {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }

    /// 042 显示名排序键：`Provider显示名/model` 小写——菜单与「无默认回落
    /// 取第一」用同一把尺（设置页合并列表展示为三档分组，回落仍用本键）。
    pub(crate) fn mc_sort_key(m: &pi_link::protocol::ModelInfo) -> String {
        format!("{}/{}", crate::ui::provider_display_name(&m.provider), m.id).to_lowercase()
    }

    /// Display name of one catalog model ("name", falling back to
    /// `provider/id` for models the catalog hasn't listed).
    pub(crate) fn model_display_name(&self, provider: &str, id: &str) -> String {
        self.catalog_for(self.project())
            .iter()
            .find(|m| m.provider == provider && m.id == id)
            .map(|m| m.label())
            .unwrap_or_else(|| format!("{provider}/{id}"))
    }

    /// Re-read the model-related defaults a new session starts with. 042：
    /// 默认模型只认 PF 自己的 app-settings.json（五角星写入，不读 pi
    /// settings.json 的同名键——系统 pi / pi-web 的地盘）；思考档仍读 pi。
    /// Cheap (one settings.json read) — also called at startup.
    pub(crate) fn reload_model_defaults(&mut self) {
        let settings_path = pi_link::config::settings_path();
        self.cfg.mc_patterns =
            pi_link::config::read_enabled_models(&settings_path).unwrap_or_else(|_| None);
        let project = self
            .ws
            .cwd
            .as_deref()
            .map(pi_link::config::project_settings_path);
        self.cfg.mc_project_scope = project
            .and_then(|p| pi_link::config::read_enabled_models(&p).unwrap_or_else(|_| None))
            .is_some();
        self.cfg.mc_default_model = services::workspace::default_model_pref();
        // pi 自己的默认模型：仅草稿 pill 无星标时的显示兜底（见 CfgUi 注释）
        self.cfg.mc_pi_default_model = pi_link::config::read_default_model(&settings_path);
        // 凭据清单随默认项一起装（2026-12-10）：new_session_default 的 ②链
        // （pi settings 默认模型需该商有凭据）在草稿期依赖它——此前只在设置页
        // reload_settings_panel 里装，启动后首个会话前链 ② 恒失败，草稿 pill
        // 直接跌到「显示名序第一」。auth.json 小文件，三处调用点都是启动/设置路径
        self.cfg.mc_creds = pi_link::auth_json::kinds().unwrap_or_default();
        self.cfg.mc_default_thinking = pi_link::config::read_default_thinking_level(&settings_path);
        self.cfg.mc_model_thinking = pi_link::config::read_model_thinking_levels(&settings_path);
        self.cfg.mc_state =
            models_config::compute_state(self.cfg.mc_patterns.as_ref(), &self.mc_refs());
    }

    pub(crate) fn new_session_default(&self) -> (Option<(String, String)>, Option<String>) {
        let catalog = self.catalog_for(self.project());
        let in_scope = |m: &pi_link::protocol::ModelInfo| {
            self.cfg.mc_state.all_enabled || {
                let r = format!("{}/{}", m.provider, m.id);
                self.cfg.mc_state.enabled.iter().any(|e| e == &r)
            }
        };
        // pi: patterns that resolve to nothing fall back to every model
        let scope: Vec<&pi_link::protocol::ModelInfo> = {
            let scoped: Vec<_> = catalog.iter().filter(|m| in_scope(m)).collect();
            if scoped.is_empty() {
                catalog.iter().collect()
            } else {
                scoped
            }
        };
        // 兜底链（2026-11-02 定稿，镜像 pi findInitialModel：PF 不传 --models，
        // 其第 1 步恒空）：① PF 星标在 scope 内 → ② pi settings.json 默认——在
        // scope 内 ∧ 该商有凭据（auth.json 口径，对应 pi hasConfiguredAuth）
        // → ③ 显示名序第一个（与下列表同一把尺子）。无星标时 spawn 不传
        // --model，pi 真会选 ②，草稿 pill 先显示它才不会在进程起来后跳一下。
        // 残差（已知不镜像）：pi 第 3 步的内置 defaultModelPerProvider 表；
        // models.json 手写 apiKey 这种凭据 PF 不算——这两种情形仍可能跳
        let find_in_scope = |p: &str, id: &str| {
            scope
                .iter()
                .find(|m| m.provider == p && m.id == id)
                .map(|m| (m.provider.clone(), m.id.clone()))
        };
        let default = self
            .cfg
            .mc_default_model
            .as_ref()
            .and_then(|(p, id)| find_in_scope(p, id))
            .or_else(|| {
                let (p, id) = self.cfg.mc_pi_default_model.as_ref()?;
                let has_cred = self.cfg.mc_creds.iter().any(|(prov, _)| prov == p);
                has_cred.then(|| find_in_scope(p, id)).flatten()
            })
            .or_else(|| {
                scope
                    .iter()
                    .min_by_key(|m| Self::mc_sort_key(m))
                    .map(|m| (m.provider.clone(), m.id.clone()))
            });
        let thinking = default
            .as_ref()
            .and_then(|(p, id)| {
                let r = format!("{p}/{id}");
                self.cfg
                    .mc_state
                    .pins
                    .iter()
                    .find(|(pr, _)| pr == &r)
                    .map(|(_, l)| l.clone())
                    .or_else(|| {
                        self.cfg
                            .mc_model_thinking
                            .iter()
                            .find(|(pr, _)| pr == &r)
                            .map(|(_, l)| l.clone())
                    })
            })
            .or_else(|| self.cfg.mc_default_thinking.clone());
        (default, thinking)
    }
}
impl Chat {
    /// 归属判定：该商是否「自定义商」（models.json 条目 + 注册表不认 = 用户
    /// 自建）。勾选物化 / 详情页可编辑 / 存量对账三处同一把尺子。
    pub(crate) fn mc_is_custom_provider(&self, prov: &str) -> bool {
        let in_ledger = pi_link::models_json::provider_entry(&Self::mj_doc(), prov).is_some();
        self.mc_source_is_custom(prov, in_ledger)
    }

    /// 同上，但账本成员资格由调用方给（已持有 doc 时免再读盘——启动路径用）。
    pub(crate) fn mc_source_is_custom(&self, prov: &str, in_ledger: bool) -> bool {
        match self.cfg.provider_registry.as_deref() {
            Some(dump) => dump.source(prov, in_ledger) == pi_link::registry::ProviderSource::Custom,
            None => {
                pi_link::registry::source_without_registry(in_ledger)
                    == pi_link::registry::ProviderSource::Custom
            }
        }
    }
}
impl Chat {
    /// 内置商「获取模型」端点（注册表 SDK 派生，[`pi_link::registry::models_list_target`]）。
    /// 拿不到 = SDK 没给 baseUrl 或注册表未装载。仅供隐藏中的拉取 UI
    /// （[`Self::BUILTIN_FETCH_UI`]）与保存 key 后的连通检查使用。
    pub(super) fn builtin_catalog_target(
        &self,
        provider: &str,
    ) -> Option<(String, pi_link::probe::Auth)> {
        let dump = self.cfg.provider_registry.as_ref()?;
        pi_link::registry::models_list_target(dump, provider)
    }

    /// 启动装载全量注册表（2026-11-01 定稿）：揭幕后后台一次 dump（缓存按
    /// vendor VERSION 失效），装进 `cfg.provider_registry`——内置商罗列
    /// （[`Self::provider_models_for_list`] 并入静态目录）与归属判定从第一帧
    /// 起就有注册表答案。**不再探测/拉取任何目录**：内置商列表 = pi 自带，
    /// models.json 零写入。
    pub(crate) fn spawn_builtin_catalog_sweep(&mut self, cx: &mut Context<Self>) {
        if self.cfg.provider_registry.is_some() {
            return;
        }
        if let Some(d) = pi_link::registry::read_cache() {
            self.cfg.provider_registry = Some(std::sync::Arc::new(d));
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let dumped = cx
                .background_executor()
                .spawn(async move { pi_link::registry::dump_and_cache() })
                .await;
            if let Ok(d) = dumped {
                let _ = this.update(cx, |c, cx| {
                    c.cfg.provider_registry = Some(std::sync::Arc::new(d));
                    c.cfg.mc_state = services::models_config::compute_state(
                        c.cfg.mc_patterns.as_ref(),
                        &c.mc_refs(),
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// 启动期扩展目录 sweep（2026-12-10 freeflow 事故修复，替代废除的
    /// `purge_ghosts`）：起一个隐藏 pi 进程挂**全部启用全局包**，取一条
    /// `get_available_models` 答复作为扩展商条目的全量真值——并入全局态 +
    /// 按快照收敛扩展商桶 + 回写缓存 + 刷新设置页。与会话无关：启动后
    /// 1-2s 设置页恒有全局插件 Provider；停用/卸载包的残留条目同轮清除
    /// （purge 的原始职责以正确语义完成）。全程后台不碰首帧；进程失败/
    /// 超时 25s 静默放弃（宁旧勿误删，下轮启动再试）。实测 6 个启用包
    /// 装载 ~14s 才答复——Provider 出现的时间取决于包装载耗时，不是固定 1-2s。
    /// `-ne` 必须带：禁 agent 目录自动发现（真机 2026-12-10：显式 -e 的
    /// pi-web-access 与自动发现的两份装载同名工具冲突 → pi fatal exit；
    /// token_probe 同款先例）。
    pub(crate) fn spawn_ext_catalog_sweep(&mut self, cx: &mut Context<Self>) {
        let sources = pi_link::skills::enabled_sources_in_packages(&self.pool.globals.packages);
        if sources.is_empty() {
            return; // 无启用全局包：扩展商桶本就无供给，零新进程
        }
        let args: Vec<String> = std::iter::once("-ne".to_string())
            .chain(sources.iter().flat_map(|s| ["-e".to_string(), s.clone()]))
            .collect();
        pi_link::client::ext_trace(&format!("ext-sweep start sources={sources:?}"));
        cx.spawn(async move |this, cx| {
            let swept = cx
                .background_executor()
                .spawn(async move { ext_catalog_sweep_process(&args) })
                .await;
            let Some(sweep) = swept else {
                pi_link::client::ext_trace(
                    "ext-sweep FAILED: process none (spawn err / timeout / exited)",
                );
                return;
            };
            pi_link::client::ext_trace(&format!("ext-sweep reply: {} models", sweep.len()));
            let _ = this.update(cx, |c, cx| {
                // 注册表商佐证集：启动 dump sweep 正常已就绪；未就绪则磁盘
                // 缓存兜底；两者皆无 → 放弃替换只并入（内置商条目不可被误删）
                let registry: Option<std::collections::HashSet<String>> = c
                    .cfg
                    .provider_registry
                    .as_deref()
                    .map(|d| d.providers.iter().map(|p| p.id.clone()).collect())
                    .or_else(|| {
                        pi_link::registry::read_cache()
                            .map(|d| d.providers.iter().map(|p| p.id.clone()).collect())
                    });
                let Some(registry) = registry else {
                    pi_link::client::ext_trace("ext-sweep registry missing: merge-only (no write)");
                    crate::startup::merge_models(&mut c.pool.globals, &sweep);
                    return;
                };
                let doc = crate::Chat::mj_doc();
                let models_json: std::collections::HashSet<String> =
                    pi_link::models_json::providers(&doc)
                        .into_iter()
                        .map(|(p, _)| p)
                        .collect();
                let changed = crate::startup::replace_ext_provider_entries(
                    &mut c.pool.globals,
                    &sweep,
                    &registry,
                    &models_json,
                );
                if changed {
                    let written = crate::startup::write_cache(
                        &c.pool.globals.models,
                        &c.pool.globals.commands,
                    );
                    pi_link::client::ext_trace(&format!(
                        "ext-sweep changed → write_cache: {written:?}"
                    ));
                    c.cfg.mc_state =
                        models_config::compute_state(c.cfg.mc_patterns.as_ref(), &c.mc_refs());
                    cx.notify();
                } else {
                    pi_link::client::ext_trace("ext-sweep no change");
                }
            });
        })
        .detach();
    }
}

impl Chat {
    /// Whether the provider has an api_key credential（detail 头部状态点用；
    /// 侧栏已改 provider logo，不再用凭据状态点缀行）。
    pub(crate) fn mc_configured(&self, provider: &str) -> bool {
        // api_key 与 oauth 都算「该商在用」（列表成员资格 = 有凭据）
        self.cfg.mc_creds.iter().any(|(p, _)| p == provider)
    }
}

/// sweep 阻塞体（后台线程跑）：拉隐藏 pi RPC 进程（`-e` 全部启用全局包）→
/// 发 `get_available_models` → 等一条成功答复即返回；超时 15s / 进程死亡 /
/// spawn 失败返回 None（调用方不动缓存）。PiSession Drop 即杀进程树。
fn ext_catalog_sweep_process(args: &[String]) -> Option<Vec<pi_link::protocol::ModelInfo>> {
    use std::time::{Duration, Instant};
    let workdir = pi_link::paths::ensure_dir()?;
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (session, mut rx) =
        pi_link::client::spawn(&workdir, &arg_refs, &[], false, false, false).ok()?;
    if session
        .send(&pi_link::protocol::Command::GetAvailableModels)
        .is_err()
    {
        return None;
    }
    let deadline = Instant::now() + Duration::from_secs(25); // 实测 6 包装载 ~14s，留并发余量
    let mut result = None;
    loop {
        if Instant::now() >= deadline {
            break;
        }
        match rx.try_recv() {
            Ok(pi_link::protocol::Event::Response {
                command,
                success,
                data,
                ..
            }) if command == "get_available_models" => {
                if success {
                    result = data.as_ref().map(pi_link::protocol::parse_model_list);
                }
                break;
            }
            Ok(pi_link::protocol::Event::ProcessExited { .. }) => break,
            Ok(_) => {}
            Err(e) if e.is_closed() => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    drop(session);
    result
}

#[cfg(test)]
mod sweep_probe_tests {
    /// 直连验证 sweep 阻塞体：pi 进程能起、答复能回、freeflow 在列。
    /// （2026-12-10 真机"设置页无 freeflow"排障——命令行探针 5s 通，
    /// Rust 链路必须同样通。）
    #[test]
    fn ext_sweep_process_reaches_pi() {
        // 与真机 spawn_ext_catalog_sweep 同形状：-ne（禁自动发现）+ 显式 -e
        let args = vec![
            "-ne".to_string(),
            "-e".to_string(),
            "npm:pi-freeflow".to_string(),
        ];
        let r = crate::settings::models::catalog::ext_catalog_sweep_process(&args);
        let models = r.expect("sweep 15s 内没拿到答复（进程/协议链路断）");
        assert!(
            models.iter().any(|m| m.provider == "freeflow"),
            "答复缺 freeflow：providers={:?}",
            models
                .iter()
                .map(|m| m.provider.clone())
                .collect::<std::collections::BTreeSet<_>>()
        );
    }
}
