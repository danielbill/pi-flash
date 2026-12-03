//! AgentSession (阶段 E): owns the vendored-pi RPC process — spawn /
//! epoch / event-receiver lifecycle (ARCHITECTURE.md §3: RPC 会话归
//! AgentSession). Plain struct for now; becomes a headless entity when
//! panels subscribe to session events.

use std::path::Path;

use futures::channel::mpsc::UnboundedReceiver;

use pi_link::client::{PiSession, spawn as spawn_pi};
use pi_link::protocol::Event;

pub(crate) struct AgentSession {
    pub session: Option<PiSession>,
    pub epoch: u64,
}

impl AgentSession {
    pub(crate) fn new(epoch: u64) -> Self {
        Self {
            session: None,
            epoch,
        }
    }

    /// Spawn with raw CLI args (per-session tool presets etc. — the RPC
    /// surface has no live tool switching, so tools ride spawn flags).
    ///
    /// `mount_subagents`: 宿主是否允许挂 045 子代理扩展（设置页模块运行时
    /// 开关的取值）。工具面只在 spawn 时定，关掉开关要重绑进程才消失。
    ///
    /// `mount_taskrunner`: 同上，095-1 异步任务扩展（宿主意愿 ∧ 开发旗标）。
    pub(crate) fn spawn_with(
        &mut self,
        cwd: &Path,
        extra_args: &[String],
        envs: &[(String, String)],
        mount_subagents: bool,
        mount_pfctx_manager: bool,
        mount_taskrunner: bool,
    ) -> Option<UnboundedReceiver<Event>> {
        self.epoch += 1;
        let args: Vec<&str> = extra_args.iter().map(String::as_str).collect();
        // 扩展装载（pi-web parity，v70.3）：freeflow 等插件 provider 由此
        // 可用；隔离归工具预设档（full/full+ 自带 -ne 精确集）。全局开关
        // 已删（2026-10-10）。
        match spawn_pi(
            cwd,
            &args,
            envs,
            mount_subagents,
            mount_pfctx_manager,
            mount_taskrunner,
        ) {
            Ok((s, ev)) => {
                self.session = Some(s);
                Some(ev)
            }
            Err(e) => {
                eprintln!("{e}");
                self.session = None;
                None
            }
        }
    }

    /// 共车池路径 spawn（048 P2b）：装配产物以 mux session_new 形状建会话
    /// （MultiplexPool 单飞 + demux 路由），返回的 rx 与单进程同形状。
    /// `sid` = 会话台账键；同 sid 重入由池层幂等重建（先关旧实例再建新）。
    /// 失败回落 None（调用方视同 spawn 失败）。
    pub(crate) fn spawn_pooled_with(
        &mut self,
        sid: &str,
        params: &serde_json::Value,
        envs: &[(String, String)],
    ) -> Option<UnboundedReceiver<Event>> {
        self.epoch += 1;
        match pi_link::client::spawn_pooled(sid, params, envs) {
            Ok((s, ev)) => {
                self.session = Some(s);
                Some(ev)
            }
            Err(e) => {
                eprintln!("[multiplex-pool] spawn sid={sid}: {e}");
                self.session = None;
                None
            }
        }
    }
}
