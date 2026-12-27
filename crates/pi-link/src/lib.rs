//! pi-link: typed bridge to a vendored, version-pinned `pi` coding agent.
//!
//! Contract (see PORT_PLAN.md 「内置 pi」):
//! - the ONLY supported runtime is the vendored pi under `vendor/pi`
//!   (`vendor/pi/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js`),
//!   spawned as `node <cli> --mode rpc ...` — never resolved from PATH.
//! - bumping the pin (vendor/pi/package.json + VERSION) is a deliberate release
//!   act gated by the protocol conformance tests in this crate.

pub mod agents;
pub mod auth_json;
pub mod automation;
pub mod autostart;
pub mod catalog;
pub mod client;
pub mod config;
pub mod credentials;
pub mod dev_flags;
pub mod drafts;
pub mod estimate;
pub mod extensions;
pub mod fs_lock;
pub mod hidden_sessions;
pub mod json;
pub mod market;
pub mod mcp;
pub mod migrate_0421;
pub mod migrate_default_model;
pub mod model_price;
pub mod model_ref;
pub mod model_test;
pub mod models_json;
pub mod multiplex;
pub mod multiplex_pool;
pub mod paths;
pub mod pf_plugins;
pub mod pfctx_manager;
pub mod probe;
pub mod proc_alive;
pub mod projects;
pub mod protocol;
pub mod recents;
pub mod register_to_sys;
pub mod registry;
pub mod remoting;
pub mod runaway_guard;
pub mod service_ext;
pub mod session_ext;
pub mod session_names;
pub mod sessions;
pub mod skills;
pub mod subagents;
pub mod taskrunner;
pub mod transcript;
pub mod vendor;

/// Vendored pi version this crate's types/tests are written against.
/// Single source of truth is `vendor/pi/VERSION`; keep both in lockstep.
pub const PI_VENDOR_VERSION: &str = "1.12.0";

#[cfg(test)]
mod test_support;
