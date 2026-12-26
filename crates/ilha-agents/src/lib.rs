//! # ilha-agents
//!
//! Local multi-agent monitor for the Ilha Dynamic Island:
//!
//! - [`state::AgentHub`]: shared session registry (24 agent presets), urgency queue and
//!   interactive permission gate (`tokio::sync::oneshot` + timeout fallback).
//! - [`server`]: loopback HTTP+JSON IPC server on `127.0.0.1:47821`.
//! - [`hooks`]: Antigravity / Claude Code / generic hook adapters used by the `ilha-hook`
//!   binary (always fail-open when Ilha is not running).
//! - [`risk`]: command / file-edit risk classifier (`Low`..`Critical`).
//! - [`transcript`]: incremental JSONL transcript parser (tokens, context fill %, USD cost, summary).
//! - [`win32_focus`]: Win32 terminal/IDE window jumper.
//! - [`installer`]: non-destructive `hooks.json` / `settings.json` installer.
//!
//! ```no_run
//! # async fn demo() -> std::io::Result<()> {
//! use ilha_agents::{AgentHub, HubConfig, PermissionDecision, start_default_ipc_server};
//! let hub = AgentHub::new(HubConfig::default());
//! let server = start_default_ipc_server(hub.clone()).await?;
//! let mut changes = hub.subscribe();
//! while changes.changed().await.is_ok() {
//!     for prompt in hub.pending_permissions() {
//!         // render prompt in the island; on click:
//!         hub.resolve_permission(&prompt.request_id, PermissionDecision::Allow);
//!     }
//! }
//! # drop(server); Ok(()) }
//! ```

pub mod hooks;
pub mod http_wire;
pub mod installer;
pub mod risk;
pub mod server;
pub mod state;
pub mod transcript;
pub mod types;
pub mod win32_focus;

pub use hooks::{
    run_antigravity_hook, run_claude_hook, run_generic_hook, GenericHookArgs, HookOptions,
    HookOutput, HookTransport, IpcHookTransport,
};
pub use http_wire::BlockingIpcClient;
pub use installer::{install_hooks, uninstall_hooks, InstallOptions, InstallReport};
pub use risk::{classify_command, classify_file_operation, classify_tool_call, RiskAssessment};
pub use server::{start_default_ipc_server, start_ipc_server, IpcServerHandle};
pub use state::{AgentHub, HubConfig, TimeoutFallback};
pub use transcript::{
    format_completion_summary, resolve_model_spec, IncrementalTranscriptParser,
    TranscriptAnalysis,
};
pub use types::*;
pub use win32_focus::{focus_agent_window, FocusError, WindowMatch};
