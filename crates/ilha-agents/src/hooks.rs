//! Agent hook adapters used by the `ilha-hook` binary.
//!
//! Every adapter is **fail-open**: if the Ilha IPC server is unreachable or errors,
//! the agent receives a neutral/allow response so it never breaks when Ilha is closed.

use crate::http_wire::BlockingIpcClient;
use crate::risk::extract_command_from_args;
use crate::types::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io;
use std::time::Duration;

/// Exact Antigravity allow output.
pub const ANTIGRAVITY_ALLOW_JSON: &str = r#"{"decision":"allow"}"#;
/// Default deny reason shown to the agent.
pub const DENIED_VIA_ILHA: &str = "Denied via Ilha";
/// Neutral output for non-gating hooks.
pub const EMPTY_JSON: &str = "{}";

/// Env var overriding the IPC address (default `127.0.0.1:47821`).
pub const ENV_IPC_ADDR: &str = "ILHA_IPC_ADDR";
/// Env var: `1`/`true` gates every tool call in the island.
pub const ENV_ASK_ALL: &str = "ILHA_ASK_ALL";
/// Env var: seconds the hook waits for an island decision (default 330).
pub const ENV_PERMISSION_WAIT_SECS: &str = "ILHA_PERMISSION_WAIT_SECS";
/// Env var: TCP connect timeout in ms (default 250) — keeps offline fail-open fast.
pub const ENV_CONNECT_TIMEOUT_MS: &str = "ILHA_CONNECT_TIMEOUT_MS";

/// Transport abstraction so adapters can be tested without sockets.
pub trait HookTransport {
    fn send_event(&self, ev: &HookEventPayload) -> io::Result<()>;
    fn request_permission(
        &self,
        req: &PermissionRequestPayload,
    ) -> io::Result<PermissionResponsePayload>;
}

/// Real blocking HTTP transport to the Ilha IPC server.
pub struct IpcHookTransport {
    event_client: BlockingIpcClient,
    permission_client: BlockingIpcClient,
}

impl IpcHookTransport {
    pub fn new(addr: &str, connect_timeout: Duration, permission_wait: Duration) -> io::Result<Self> {
        Ok(Self {
            event_client: BlockingIpcClient::new(addr, connect_timeout, Duration::from_secs(5))?,
            permission_client: BlockingIpcClient::new(addr, connect_timeout, permission_wait)?,
        })
    }

    /// Builds a transport from `ILHA_IPC_ADDR`, `ILHA_CONNECT_TIMEOUT_MS`, `ILHA_PERMISSION_WAIT_SECS`.
    pub fn from_env() -> io::Result<Self> {
        let addr = std::env::var(ENV_IPC_ADDR)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_IPC_ADDR.to_string());
        let connect_ms = env_u64(ENV_CONNECT_TIMEOUT_MS).unwrap_or(250).max(10);
        let wait_secs = env_u64(ENV_PERMISSION_WAIT_SECS).unwrap_or(330).max(1);
        Self::new(
            addr.trim(),
            Duration::from_millis(connect_ms),
            Duration::from_secs(wait_secs),
        )
    }
}

impl HookTransport for IpcHookTransport {
    fn send_event(&self, ev: &HookEventPayload) -> io::Result<()> {
        let _: Value = self.event_client.post_json("/v1/hook/event", ev)?;
        Ok(())
    }

    fn request_permission(
        &self,
        req: &PermissionRequestPayload,
    ) -> io::Result<PermissionResponsePayload> {
        self.permission_client.post_json("/v1/hook/permission", req)
    }
}

/// Transport that is always offline (used when the address cannot be resolved).
pub struct OfflineTransport;

impl HookTransport for OfflineTransport {
    fn send_event(&self, _ev: &HookEventPayload) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::NotConnected, "ilha offline"))
    }
    fn request_permission(
        &self,
        _req: &PermissionRequestPayload,
    ) -> io::Result<PermissionResponsePayload> {
        Err(io::Error::new(io::ErrorKind::NotConnected, "ilha offline"))
    }
}

fn env_u64(key: &str) -> Option<u64> {
    std::env::var(key).ok().and_then(|v| v.trim().parse().ok())
}

/// `true` if `ILHA_ASK_ALL` is `1`/`true`/`yes`.
pub fn env_ask_all() -> bool {
    std::env::var(ENV_ASK_ALL)
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

/// Adapter options.
#[derive(Debug, Clone, Default)]
pub struct HookOptions {
    /// Gate every tool call in the island regardless of risk.
    pub ask_all: bool,
    /// Override the event name read from the payload.
    pub event_override: Option<String>,
}

/// Text to print on stdout and process exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookOutput {
    pub stdout: String,
    pub exit_code: i32,
}

impl HookOutput {
    fn ok(stdout: impl Into<String>) -> Self {
        Self {
            stdout: stdout.into(),
            exit_code: 0,
        }
    }
}

fn deny_reason(resp: &PermissionResponsePayload) -> String {
    match resp.reason.as_deref().map(str::trim) {
        None | Some("") => DENIED_VIA_ILHA.to_string(),
        Some(r) if r == DENIED_VIA_ILHA => DENIED_VIA_ILHA.to_string(),
        Some(r) => format!("{DENIED_VIA_ILHA}: {r}"),
    }
}

fn strip_bom(raw: &str) -> &str {
    raw.trim_start_matches('\u{feff}').trim()
}

fn basename(path: &str) -> Option<&str> {
    path.trim_end_matches(&['/', '\\'][..])
        .rsplit(&['/', '\\'][..])
        .next()
        .filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------------------
// Antigravity
// ---------------------------------------------------------------------------------------

/// Antigravity hook `toolCall`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AntigravityToolCall {
    pub id: Option<String>,
    pub name: String,
    pub args: Option<Value>,
}

/// Antigravity camelCase protojson hook payload.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AntigravityHookInput {
    pub conversation_id: String,
    pub workspace_paths: Vec<String>,
    pub transcript_path: Option<String>,
    pub artifact_directory_path: Option<String>,
    pub model_name: Option<String>,
    pub last_user_input: Option<String>,
    pub hook_event_name: String,
    pub cwd: Option<String>,
    pub tool_call: Option<AntigravityToolCall>,
    pub step_idx: Option<Value>,
    pub termination_reason: Option<String>,
    pub error: Option<String>,
}

fn antigravity_stop_status(reason: Option<&str>, error: Option<&str>) -> (AgentStatus, Option<String>) {
    let err = error.map(str::trim).filter(|e| !e.is_empty());
    match reason.unwrap_or("").trim().to_ascii_uppercase().as_str() {
        "ERROR" => (
            AgentStatus::Error,
            Some(err.unwrap_or("Agent execution error").to_string()),
        ),
        "MAX_TOKEN_BUDGET_EXCEEDED" => (AgentStatus::Error, Some("Token budget exceeded".into())),
        "USER_CANCELED" => (AgentStatus::Idle, None),
        _ => match err {
            Some(e) => (AgentStatus::Error, Some(e.to_string())),
            None => (AgentStatus::Completed, None),
        },
    }
}

/// Handles one Antigravity hook invocation (`ilha-hook antigravity`).
pub fn run_antigravity_hook(
    raw_stdin: &str,
    transport: &dyn HookTransport,
    opts: &HookOptions,
) -> HookOutput {
    let input: AntigravityHookInput = match serde_json::from_str(strip_bom(raw_stdin)) {
        Ok(v) => v,
        Err(_) => {
            // Unparseable payload: never block the agent.
            let is_pre_tool = opts
                .event_override
                .as_deref()
                .map(|e| e.eq_ignore_ascii_case("PreToolUse"))
                .unwrap_or(false);
            return HookOutput::ok(if is_pre_tool { ANTIGRAVITY_ALLOW_JSON } else { EMPTY_JSON });
        }
    };
    let event = opts
        .event_override
        .clone()
        .unwrap_or_else(|| input.hook_event_name.clone());
    let session_id = if input.conversation_id.trim().is_empty() {
        format!(
            "antigravity:{}",
            input.cwd.as_deref().and_then(basename).unwrap_or("default")
        )
    } else {
        input.conversation_id.clone()
    };
    let workspace = input.workspace_paths.first().cloned().or_else(|| input.cwd.clone());
    let tool = input.tool_call.clone().unwrap_or_default();

    if event.eq_ignore_ascii_case("PreToolUse") {
        let req = PermissionRequestPayload {
            session_id,
            agent: AgentKind::Antigravity,
            tool_name: tool.name.clone(),
            command_preview: tool.args.as_ref().and_then(extract_command_from_args),
            tool_args: tool.args.clone(),
            workspace,
            cwd: input.cwd.clone(),
            model_name: input.model_name.clone(),
            transcript_path: input.transcript_path.clone(),
            last_user_input: input.last_user_input.clone(),
            pid: None,
            require_approval: opts.ask_all,
        };
        let out = match transport.request_permission(&req) {
            Ok(resp) if resp.allowed => ANTIGRAVITY_ALLOW_JSON.to_string(),
            Ok(resp) if resp.deferred => json!({
                "decision": "ask",
                "reason": resp.reason.unwrap_or_else(|| "Ilha: no decision; asking in agent".into())
            })
            .to_string(),
            Ok(resp) => json!({ "decision": "deny", "reason": deny_reason(&resp) }).to_string(),
            // FAIL-OPEN: Ilha closed / unreachable / error.
            Err(_) => ANTIGRAVITY_ALLOW_JSON.to_string(),
        };
        return HookOutput::ok(out);
    }

    let (status, error_message) = match event.as_str() {
        "SessionStart" => (Some(AgentStatus::Idle), None),
        "PreInvocation" | "PostInvocation" | "PostToolUse" => (Some(AgentStatus::Working), None),
        "Stop" => {
            let (s, e) = antigravity_stop_status(
                input.termination_reason.as_deref(),
                input.error.as_deref(),
            );
            (Some(s), e)
        }
        _ => (None, None),
    };
    let has_tool = !tool.name.is_empty();
    let ev = HookEventPayload {
        session_id,
        agent: AgentKind::Antigravity,
        status,
        event_name: Some(event.clone()),
        workspace,
        cwd: input.cwd.clone(),
        model_name: input.model_name.clone(),
        transcript_path: input.transcript_path.clone(),
        last_user_input: input.last_user_input.clone(),
        tool_name: has_tool.then(|| tool.name.clone()),
        command_preview: tool.args.as_ref().and_then(extract_command_from_args),
        tool_args: tool.args.clone(),
        touched_files: Vec::new(),
        error_message,
        custom_summary: None,
        pid: None,
    };
    let _ = transport.send_event(&ev);
    HookOutput::ok(EMPTY_JSON)
}

// ---------------------------------------------------------------------------------------
// Claude Code
// ---------------------------------------------------------------------------------------

/// Claude Code snake_case hook payload.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ClaudeHookInput {
    pub session_id: String,
    pub transcript_path: Option<String>,
    pub cwd: Option<String>,
    pub hook_event_name: String,
    pub tool_name: Option<String>,
    pub tool_input: Option<Value>,
    pub message: Option<String>,
    pub prompt: Option<String>,
    pub permission_mode: Option<String>,
    pub notification_type: Option<String>,
    pub model: Option<Value>,
}

fn claude_pretool_output(decision: &str, reason: Option<String>) -> String {
    let mut inner = json!({
        "hookEventName": "PreToolUse",
        "permissionDecision": decision,
    });
    if let Some(r) = reason {
        inner["permissionDecisionReason"] = Value::String(r);
    }
    json!({ "hookSpecificOutput": inner }).to_string()
}

fn claude_permission_request_output(allow: bool, message: Option<String>) -> String {
    let decision = if allow {
        json!({ "behavior": "allow" })
    } else {
        json!({ "behavior": "deny", "message": message.unwrap_or_else(|| DENIED_VIA_ILHA.into()) })
    };
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } })
        .to_string()
}

/// Handles one Claude Code hook invocation (`ilha-hook claude`).
pub fn run_claude_hook(
    raw_stdin: &str,
    transport: &dyn HookTransport,
    opts: &HookOptions,
) -> HookOutput {
    let input: ClaudeHookInput = match serde_json::from_str(strip_bom(raw_stdin)) {
        Ok(v) => v,
        Err(_) => return HookOutput::ok(EMPTY_JSON),
    };
    let event = opts
        .event_override
        .clone()
        .unwrap_or_else(|| input.hook_event_name.clone());
    let session_id = if input.session_id.trim().is_empty() {
        format!(
            "claude-code:{}",
            input.cwd.as_deref().and_then(basename).unwrap_or("default")
        )
    } else {
        input.session_id.clone()
    };
    let model_name = input.model.as_ref().and_then(|m| {
        m.as_str()
            .map(str::to_string)
            .or_else(|| m.get("id").and_then(|v| v.as_str()).map(str::to_string))
    });
    let tool_name = input.tool_name.clone().unwrap_or_default();

    let is_pre = event == "PreToolUse";
    let is_perm = event == "PermissionRequest";
    if is_pre || is_perm {
        let req = PermissionRequestPayload {
            session_id,
            agent: AgentKind::ClaudeCode,
            tool_name: tool_name.clone(),
            command_preview: input.tool_input.as_ref().and_then(extract_command_from_args),
            tool_args: input.tool_input.clone(),
            workspace: input.cwd.clone(),
            cwd: input.cwd.clone(),
            model_name,
            transcript_path: input.transcript_path.clone(),
            last_user_input: None,
            pid: None,
            require_approval: is_perm || opts.ask_all,
        };
        let out = match transport.request_permission(&req) {
            // FAIL-OPEN: `{}` lets Claude continue with its normal permission flow.
            Err(_) => EMPTY_JSON.to_string(),
            Ok(resp) if !resp.gated => EMPTY_JSON.to_string(),
            Ok(resp) if resp.deferred => {
                if is_pre {
                    claude_pretool_output("ask", resp.reason)
                } else {
                    EMPTY_JSON.to_string()
                }
            }
            Ok(resp) if resp.allowed => {
                if is_pre {
                    claude_pretool_output("allow", Some("Approved via Ilha".into()))
                } else {
                    claude_permission_request_output(true, None)
                }
            }
            Ok(resp) => {
                let reason = deny_reason(&resp);
                if is_pre {
                    claude_pretool_output("deny", Some(reason))
                } else {
                    claude_permission_request_output(false, Some(reason))
                }
            }
        };
        return HookOutput::ok(out);
    }

    let status = match event.as_str() {
        "SessionStart" => Some(AgentStatus::Idle),
        "UserPromptSubmit" | "PostToolUse" | "PreCompact" => Some(AgentStatus::Working),
        "Notification" => {
            let msg = input.message.as_deref().unwrap_or("").to_ascii_lowercase();
            let kind = input.notification_type.as_deref().unwrap_or("");
            if msg.contains("permission") || kind == "permission_prompt" {
                Some(AgentStatus::WaitingApproval)
            } else {
                None
            }
        }
        "Stop" => Some(AgentStatus::Completed),
        _ => None,
    };
    let ev = HookEventPayload {
        session_id,
        agent: AgentKind::ClaudeCode,
        status,
        event_name: Some(event.clone()),
        workspace: input.cwd.clone(),
        cwd: input.cwd.clone(),
        model_name,
        transcript_path: input.transcript_path.clone(),
        last_user_input: input.prompt.clone(),
        tool_name: (!tool_name.is_empty()).then(|| tool_name.clone()),
        command_preview: input.tool_input.as_ref().and_then(extract_command_from_args),
        tool_args: input.tool_input.clone(),
        touched_files: Vec::new(),
        error_message: None,
        custom_summary: None,
        pid: None,
    };
    let _ = transport.send_event(&ev);
    HookOutput::ok(EMPTY_JSON)
}

// ---------------------------------------------------------------------------------------
// Generic (Codex, Gemini CLI, Cursor, Aider, custom scripts...)
// ---------------------------------------------------------------------------------------

/// Arguments for `ilha-hook generic`.
#[derive(Debug, Clone, Default)]
pub struct GenericHookArgs {
    pub agent: String,
    /// `start|work|ask|stop|error|idle|end`. Optional when `payload` is a Codex notify JSON.
    pub event: Option<String>,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub command: Option<String>,
    pub tool: Option<String>,
    pub message: Option<String>,
    pub model: Option<String>,
    pub transcript: Option<String>,
    /// Optional trailing JSON argument (e.g. Codex `notify` payload).
    pub payload: Option<String>,
}

/// Exit code for a generic `ask` denied in the island.
pub const GENERIC_EXIT_DENIED: i32 = 2;
/// Exit code for a generic `ask` that timed out with the `AskAgent` fallback.
pub const GENERIC_EXIT_DEFERRED: i32 = 3;

/// Handles `ilha-hook generic ...`. For `ask`, prints `{"decision":...}` and exits
/// 0 (allow / Ilha offline), 2 (denied) or 3 (deferred).
pub fn run_generic_hook(
    args: &GenericHookArgs,
    transport: &dyn HookTransport,
    opts: &HookOptions,
) -> HookOutput {
    let kind = AgentKind::from_slug(if args.agent.trim().is_empty() { "custom" } else { &args.agent });
    let payload: Option<Value> = args
        .payload
        .as_deref()
        .and_then(|p| serde_json::from_str(strip_bom(p)).ok());

    let payload_type = payload
        .as_ref()
        .and_then(|p| p.get("type"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let event = args
        .event
        .clone()
        .or_else(|| opts.event_override.clone())
        .unwrap_or_else(|| match payload_type {
            "agent-turn-complete" => "stop".into(),
            _ => "work".into(),
        })
        .to_ascii_lowercase();

    let cwd = args
        .cwd
        .clone()
        .or_else(|| payload.as_ref().and_then(|p| p.get("cwd")).and_then(|v| v.as_str()).map(str::to_string))
        .or_else(|| std::env::current_dir().ok().map(|p| p.to_string_lossy().into_owned()));
    let session_id = args
        .session_id
        .clone()
        .or_else(|| {
            payload.as_ref().and_then(|p| {
                ["thread-id", "session_id", "sessionId", "conversation_id"]
                    .iter()
                    .find_map(|k| p.get(*k).and_then(|v| v.as_str()).map(str::to_string))
            })
        })
        .unwrap_or_else(|| {
            format!(
                "{}:{}",
                kind.slug(),
                cwd.as_deref().and_then(basename).unwrap_or("default")
            )
        });
    let summary = args.message.clone().or_else(|| {
        payload
            .as_ref()
            .and_then(|p| p.get("last-assistant-message"))
            .and_then(|v| v.as_str())
            .map(|s| s.lines().next().unwrap_or("").chars().take(160).collect())
    });

    if event == "ask" {
        let req = PermissionRequestPayload {
            session_id,
            agent: kind,
            tool_name: args.tool.clone().unwrap_or_else(|| "shell".into()),
            tool_args: args.command.as_ref().map(|c| json!({ "command": c })),
            command_preview: args.command.clone(),
            workspace: cwd.clone(),
            cwd,
            model_name: args.model.clone(),
            transcript_path: args.transcript.clone(),
            last_user_input: None,
            pid: None,
            require_approval: true,
        };
        return match transport.request_permission(&req) {
            Err(_) => HookOutput::ok(ANTIGRAVITY_ALLOW_JSON),
            Ok(r) if r.allowed => HookOutput::ok(ANTIGRAVITY_ALLOW_JSON),
            Ok(r) if r.deferred => HookOutput {
                stdout: json!({ "decision": "ask" }).to_string(),
                exit_code: GENERIC_EXIT_DEFERRED,
            },
            Ok(r) => HookOutput {
                stdout: json!({ "decision": "deny", "reason": deny_reason(&r) }).to_string(),
                exit_code: GENERIC_EXIT_DENIED,
            },
        };
    }

    let (status, event_name, error_message) = match event.as_str() {
        "start" | "work" | "working" | "busy" => (Some(AgentStatus::Working), "work", None),
        "stop" | "done" | "complete" | "completed" => (Some(AgentStatus::Completed), "stop", None),
        "error" | "fail" | "failed" => (
            Some(AgentStatus::Error),
            "error",
            Some(args.message.clone().unwrap_or_else(|| "Agent reported an error".into())),
        ),
        "idle" => (Some(AgentStatus::Idle), "idle", None),
        "end" | "exit" | "session-end" => (Some(AgentStatus::Idle), "SessionEnd", None),
        _ => (None, "progress", None),
    };
    let ev = HookEventPayload {
        session_id,
        agent: kind,
        status,
        event_name: Some(event_name.to_string()),
        workspace: cwd.clone(),
        cwd,
        model_name: args.model.clone(),
        transcript_path: args.transcript.clone(),
        last_user_input: None,
        tool_name: args.tool.clone(),
        tool_args: None,
        command_preview: args.command.clone(),
        touched_files: Vec::new(),
        error_message,
        custom_summary: if status == Some(AgentStatus::Completed) { summary } else { None },
        pid: None,
    };
    let _ = transport.send_event(&ev);
    HookOutput::ok(EMPTY_JSON)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct MockTransport {
        response: Option<PermissionResponsePayload>,
        events: RefCell<Vec<HookEventPayload>>,
        perms: RefCell<Vec<PermissionRequestPayload>>,
    }

    impl MockTransport {
        fn new(response: Option<PermissionResponsePayload>) -> Self {
            Self { response, events: RefCell::default(), perms: RefCell::default() }
        }
    }

    impl HookTransport for MockTransport {
        fn send_event(&self, ev: &HookEventPayload) -> io::Result<()> {
            self.events.borrow_mut().push(ev.clone());
            Ok(())
        }
        fn request_permission(&self, req: &PermissionRequestPayload) -> io::Result<PermissionResponsePayload> {
            self.perms.borrow_mut().push(req.clone());
            self.response
                .clone()
                .ok_or_else(|| io::Error::new(io::ErrorKind::ConnectionRefused, "offline"))
        }
    }

    fn resp(allowed: bool, gated: bool, deferred: bool) -> PermissionResponsePayload {
        PermissionResponsePayload {
            request_id: "r".into(),
            allowed,
            deferred,
            reason: None,
            risk: RiskLevel::Critical,
            risk_reason: String::new(),
            gated,
        }
    }

    const AGY_PRE: &str = r#"{"conversationId":"c1","workspacePaths":["C:/w/ilha"],"hookEventName":"PreToolUse","cwd":"C:/w/ilha","toolCall":{"id":"t1","name":"run_command","args":{"CommandLine":"rm -rf target"}},"stepIdx":3}"#;

    #[test]
    fn antigravity_pretool_outputs() {
        let o = HookOptions::default();
        assert_eq!(run_antigravity_hook(AGY_PRE, &MockTransport::new(Some(resp(true, true, false))), &o).stdout, ANTIGRAVITY_ALLOW_JSON);
        assert_eq!(
            run_antigravity_hook(AGY_PRE, &MockTransport::new(Some(resp(false, true, false))), &o).stdout,
            r#"{"decision":"deny","reason":"Denied via Ilha"}"#
        );
        assert!(run_antigravity_hook(AGY_PRE, &MockTransport::new(Some(resp(false, true, true))), &o).stdout.contains(r#""decision":"ask""#));
        let offline = MockTransport::new(None);
        assert_eq!(run_antigravity_hook(AGY_PRE, &offline, &o).stdout, ANTIGRAVITY_ALLOW_JSON);
        assert_eq!(offline.perms.borrow()[0].command_preview.as_deref(), Some("rm -rf target"));
        // Garbage input never blocks.
        assert_eq!(run_antigravity_hook("not json", &offline, &o).stdout, EMPTY_JSON);
    }

    #[test]
    fn antigravity_stop_maps_status() {
        let t = MockTransport::new(None);
        let out = run_antigravity_hook(
            r#"{"conversationId":"c1","hookEventName":"Stop","terminationReason":"NO_TOOL_CALL"}"#,
            &t,
            &HookOptions::default(),
        );
        assert_eq!(out.stdout, "{}");
        assert_eq!(t.events.borrow()[0].status, Some(AgentStatus::Completed));
        run_antigravity_hook(
            r#"{"conversationId":"c1","hookEventName":"Stop","terminationReason":"ERROR","error":"boom"}"#,
            &t,
            &HookOptions::default(),
        );
        assert_eq!(t.events.borrow()[1].status, Some(AgentStatus::Error));
        assert_eq!(t.events.borrow()[1].error_message.as_deref(), Some("boom"));
    }

    #[test]
    fn claude_outputs_and_fail_open() {
        let pre = r#"{"session_id":"s","cwd":"C:/w","hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"git push --force"}}"#;
        let perm = r#"{"session_id":"s","cwd":"C:/w","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"}}"#;
        let o = HookOptions::default();
        let deny: Value = serde_json::from_str(&run_claude_hook(pre, &MockTransport::new(Some(resp(false, true, false))), &o).stdout).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["permissionDecision"], "deny");
        assert_eq!(deny["hookSpecificOutput"]["permissionDecisionReason"], DENIED_VIA_ILHA);
        assert_eq!(run_claude_hook(pre, &MockTransport::new(Some(resp(true, false, false))), &o).stdout, "{}");
        let t = MockTransport::new(Some(resp(true, true, false)));
        let allow: Value = serde_json::from_str(&run_claude_hook(perm, &t, &o).stdout).unwrap();
        assert_eq!(allow["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert!(t.perms.borrow()[0].require_approval);
        assert_eq!(run_claude_hook(pre, &MockTransport::new(None), &o).stdout, "{}");
        assert_eq!(run_claude_hook(perm, &MockTransport::new(None), &o).stdout, "{}");
    }

    #[test]
    fn generic_adapter() {
        let t = MockTransport::new(Some(resp(false, true, false)));
        let args = GenericHookArgs {
            agent: "codex".into(),
            event: Some("ask".into()),
            command: Some("rm -rf x".into()),
            cwd: Some("C:/w/proj".into()),
            ..Default::default()
        };
        let out = run_generic_hook(&args, &t, &HookOptions::default());
        assert_eq!(out.exit_code, GENERIC_EXIT_DENIED);
        assert_eq!(t.perms.borrow()[0].session_id, "codex:proj");
        assert_eq!(t.perms.borrow()[0].agent, AgentKind::Codex);
        assert_eq!(run_generic_hook(&args, &MockTransport::new(None), &HookOptions::default()).exit_code, 0);

        let codex_notify = GenericHookArgs {
            agent: "codex".into(),
            payload: Some(r#"{"type":"agent-turn-complete","thread-id":"th1","last-assistant-message":"Fixed the bug\nmore"}"#.into()),
            ..Default::default()
        };
        let t2 = MockTransport::new(None);
        run_generic_hook(&codex_notify, &t2, &HookOptions::default());
        let e = &t2.events.borrow()[0];
        assert_eq!(e.status, Some(AgentStatus::Completed));
        assert_eq!(e.session_id, "th1");
        assert_eq!(e.custom_summary.as_deref(), Some("Fixed the bug"));
    }
}
