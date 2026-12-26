//! Shared multi-agent session registry + interactive permission gate.

use crate::risk::{
    classify_tool_call, extract_command_from_args, extract_file_paths_from_args,
    is_mutating_file_tool,
};
use crate::transcript::{format_completion_summary, IncrementalTranscriptParser};
use crate::types::*;
use crate::win32_focus::{focus_agent_window, FocusError, WindowMatch};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

/// What happens when the island produces no decision before `permission_timeout`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeoutFallback {
    /// Auto-allow the tool call.
    Allow,
    /// Deny the tool call.
    Deny,
    /// Defer to the agent's own native permission prompt (Antigravity `"ask"`, Claude default flow).
    AskAgent,
}

/// Hub behaviour configuration.
#[derive(Debug, Clone)]
pub struct HubConfig {
    /// How long a gated permission request waits for an island decision.
    pub permission_timeout: Duration,
    /// Policy applied when `permission_timeout` elapses.
    pub timeout_fallback: TimeoutFallback,
    /// Tool calls classified at or above this risk are gated in the island.
    pub gate_min_risk: RiskLevel,
    /// Gate every tool call regardless of risk.
    pub ask_all: bool,
    /// Parse transcript JSONL files for token/context/cost metrics.
    pub parse_transcripts: bool,
}

impl Default for HubConfig {
    fn default() -> Self {
        Self {
            permission_timeout: Duration::from_secs(300),
            timeout_fallback: TimeoutFallback::AskAgent,
            gate_min_risk: RiskLevel::High,
            ask_all: false,
            parse_transcripts: true,
        }
    }
}

struct PendingEntry {
    prompt: PermissionPrompt,
    tx: oneshot::Sender<PermissionDecision>,
}

#[derive(Default)]
struct HubInner {
    sessions: HashMap<String, AgentSession>,
    pending: Vec<PendingEntry>,
    parsers: HashMap<String, IncrementalTranscriptParser>,
    seq: u64,
}

/// Cheaply clonable handle to the shared multi-agent state.
///
/// The UI reads [`AgentHub::sessions`] / [`AgentHub::pending_permissions`], waits on
/// [`AgentHub::subscribe`] for change notifications, and answers prompts with
/// [`AgentHub::resolve_permission`].
#[derive(Clone)]
pub struct AgentHub {
    inner: Arc<Mutex<HubInner>>,
    config: Arc<HubConfig>,
    revision: Arc<watch::Sender<u64>>,
}

impl Default for AgentHub {
    fn default() -> Self {
        Self::new(HubConfig::default())
    }
}

struct ContextFields<'a> {
    workspace: Option<&'a str>,
    cwd: Option<&'a str>,
    model_name: Option<&'a str>,
    transcript_path: Option<&'a str>,
    last_user_input: Option<&'a str>,
    pid: Option<u32>,
}

fn non_empty(v: Option<&str>) -> Option<&str> {
    v.filter(|s| !s.trim().is_empty())
}

fn merge_context(s: &mut AgentSession, c: ContextFields<'_>) {
    if let Some(v) = non_empty(c.workspace) {
        s.workspace = Some(v.to_string());
    }
    if let Some(v) = non_empty(c.cwd) {
        s.cwd = Some(v.to_string());
        if s.workspace.is_none() {
            s.workspace = Some(v.to_string());
        }
    }
    if let Some(v) = non_empty(c.model_name) {
        let keep_specific = v.eq_ignore_ascii_case("auto")
            && s.model_name.as_deref().map(|m| !m.eq_ignore_ascii_case("auto")).unwrap_or(false);
        if !keep_specific {
            s.model_name = Some(v.to_string());
        }
    }
    if let Some(v) = non_empty(c.transcript_path) {
        s.transcript_path = Some(v.to_string());
    }
    if let Some(v) = non_empty(c.last_user_input) {
        s.last_user_input = Some(v.to_string());
    }
    if let Some(pid) = c.pid.filter(|p| *p != 0) {
        s.pid = Some(pid);
    }
}

fn upsert<'a>(
    sessions: &'a mut HashMap<String, AgentSession>,
    session_id: &str,
    agent: &AgentKind,
    now: u64,
) -> &'a mut AgentSession {
    let s = sessions
        .entry(session_id.to_string())
        .or_insert_with(|| AgentSession {
            session_id: session_id.to_string(),
            agent: agent.clone(),
            status: AgentStatus::Idle,
            workspace: None,
            cwd: None,
            model_name: None,
            transcript_path: None,
            last_user_input: None,
            active_tool: None,
            last_command: None,
            last_risk: RiskLevel::Low,
            pending_permission: None,
            metrics: SessionTokenMetrics::default(),
            files_changed: Vec::new(),
            summary: None,
            error_message: None,
            pid: None,
            started_at_ms: now,
            updated_at_ms: now,
        });
    if matches!(s.agent, AgentKind::Custom(_)) && !matches!(agent, AgentKind::Custom(_)) {
        s.agent = agent.clone();
    }
    s.updated_at_ms = now;
    s
}

fn transition(s: &mut AgentSession, new: AgentStatus) {
    if matches!(new, AgentStatus::Working | AgentStatus::WaitingApproval)
        && matches!(
            s.status,
            AgentStatus::Completed | AgentStatus::Error | AgentStatus::Idle
        )
    {
        s.summary = None;
        s.error_message = None;
    }
    // While a permission prompt is open, only errors may replace the WaitingApproval state.
    if s.pending_permission.is_some()
        && !matches!(new, AgentStatus::WaitingApproval | AgentStatus::Error)
    {
        return;
    }
    s.status = new;
}

impl AgentHub {
    pub fn new(config: HubConfig) -> Self {
        let (tx, _rx) = watch::channel(0u64);
        Self {
            inner: Arc::new(Mutex::new(HubInner::default())),
            config: Arc::new(config),
            revision: Arc::new(tx),
        }
    }

    pub fn config(&self) -> &HubConfig {
        &self.config
    }

    /// Receiver whose value (a revision counter) changes on every state mutation.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.revision.subscribe()
    }

    /// Current state revision counter.
    pub fn revision(&self) -> u64 {
        *self.revision.borrow()
    }

    fn bump(&self) {
        self.revision.send_modify(|r| *r = r.wrapping_add(1));
    }

    fn lock(&self) -> MutexGuard<'_, HubInner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// All tracked sessions sorted by urgency (`WaitingApproval > Error > Completed > Working > Idle`).
    pub fn sessions(&self) -> Vec<AgentSession> {
        let mut out: Vec<AgentSession> = self.lock().sessions.values().cloned().collect();
        sort_sessions_by_urgency(&mut out);
        out
    }

    pub fn session(&self, session_id: &str) -> Option<AgentSession> {
        self.lock().sessions.get(session_id).cloned()
    }

    /// Open permission prompts, oldest first.
    pub fn pending_permissions(&self) -> Vec<PermissionPrompt> {
        self.lock().pending.iter().map(|p| p.prompt.clone()).collect()
    }

    /// Applies a lifecycle/progress event (synchronous; may read the transcript file).
    /// Returns the updated session, or `None` if the event ended/removed the session.
    pub fn apply_event(&self, ev: HookEventPayload) -> Option<AgentSession> {
        let now = now_epoch_ms();
        if ev
            .event_name
            .as_deref()
            .map(|e| e.eq_ignore_ascii_case("SessionEnd"))
            .unwrap_or(false)
        {
            self.remove_session(&ev.session_id);
            return None;
        }

        let (transcript, model_hint, started_at, files_snapshot) = {
            let mut inner = self.lock();
            let s = upsert(&mut inner.sessions, &ev.session_id, &ev.agent, now);
            merge_context(
                s,
                ContextFields {
                    workspace: ev.workspace.as_deref(),
                    cwd: ev.cwd.as_deref(),
                    model_name: ev.model_name.as_deref(),
                    transcript_path: ev.transcript_path.as_deref(),
                    last_user_input: ev.last_user_input.as_deref(),
                    pid: ev.pid,
                },
            );
            if let Some(t) = non_empty(ev.tool_name.as_deref()) {
                s.active_tool = Some(t.to_string());
            }
            let cmd = ev
                .command_preview
                .clone()
                .or_else(|| ev.tool_args.as_ref().and_then(extract_command_from_args));
            if let Some(c) = cmd.filter(|c| !c.trim().is_empty()) {
                s.last_command = Some(c);
            }
            let mut touched = ev.touched_files.clone();
            if let (Some(t), Some(args)) = (&ev.tool_name, &ev.tool_args) {
                if is_mutating_file_tool(t) {
                    touched.extend(extract_file_paths_from_args(args));
                }
            }
            for f in touched {
                if !f.trim().is_empty() && !s.files_changed.contains(&f) {
                    s.files_changed.push(f);
                }
            }
            if let Some(st) = ev.status {
                transition(s, st);
                if matches!(
                    st,
                    AgentStatus::Completed | AgentStatus::Error | AgentStatus::Idle
                ) {
                    s.active_tool = None;
                }
            }
            if let Some(e) = non_empty(ev.error_message.as_deref()) {
                s.error_message = Some(e.to_string());
            }
            (
                s.transcript_path.clone(),
                s.model_name.clone(),
                s.started_at_ms,
                s.files_changed.clone(),
            )
        };

        // Transcript parsing happens outside the lock.
        let analysis = match transcript {
            Some(path) if self.config.parse_transcripts => {
                let existing = self.lock().parsers.remove(&ev.session_id);
                let mut parser = existing
                    .filter(|p| p.path() == Path::new(&path))
                    .unwrap_or_else(|| IncrementalTranscriptParser::new(&path));
                let a = parser.sync(
                    &ev.agent,
                    model_hint.as_deref(),
                    Some(now.saturating_sub(started_at)),
                    &files_snapshot,
                );
                self.lock().parsers.insert(ev.session_id.clone(), parser);
                Some(a)
            }
            _ => None,
        };

        let out = {
            let mut inner = self.lock();
            let s = inner.sessions.get_mut(&ev.session_id)?;
            let mut duration_ms = now.saturating_sub(s.started_at_ms);
            if let Some(a) = &analysis {
                s.metrics = a.metrics.clone();
                for f in &a.files_changed {
                    if !s.files_changed.contains(f) {
                        s.files_changed.push(f.clone());
                    }
                }
                if let Some(m) = &a.detected_model {
                    let generic = s
                        .model_name
                        .as_deref()
                        .map(|x| x.is_empty() || x.eq_ignore_ascii_case("auto"))
                        .unwrap_or(true);
                    if generic {
                        s.model_name = Some(m.clone());
                    }
                }
                if let Some(d) = a.duration_ms {
                    duration_ms = duration_ms.max(d);
                }
            }
            if let Some(cs) = non_empty(ev.custom_summary.as_deref()) {
                s.summary = Some(cs.to_string());
            } else if ev.status == Some(AgentStatus::Completed) {
                s.summary = Some(format_completion_summary(
                    s.files_changed.len(),
                    duration_ms,
                    s.metrics.total_tokens,
                ));
            }
            s.clone()
        };
        self.bump();
        Some(out)
    }

    /// Classifies a tool call; if it is gated, opens a prompt in the island and waits
    /// (up to `permission_timeout`) for [`AgentHub::resolve_permission`].
    pub async fn request_permission(
        &self,
        req: PermissionRequestPayload,
    ) -> PermissionResponsePayload {
        let now = now_epoch_ms();
        let risk = classify_tool_call(
            &req.tool_name,
            req.command_preview.as_deref(),
            req.tool_args.as_ref(),
        );
        let gated =
            req.require_approval || self.config.ask_all || risk.level >= self.config.gate_min_risk;

        let (request_id, rx) = {
            let mut inner = self.lock();
            inner.seq += 1;
            let request_id = format!("perm-{now}-{}", inner.seq);
            let s = upsert(&mut inner.sessions, &req.session_id, &req.agent, now);
            merge_context(
                s,
                ContextFields {
                    workspace: req.workspace.as_deref(),
                    cwd: req.cwd.as_deref(),
                    model_name: req.model_name.as_deref(),
                    transcript_path: req.transcript_path.as_deref(),
                    last_user_input: req.last_user_input.as_deref(),
                    pid: req.pid,
                },
            );
            s.active_tool = Some(req.tool_name.clone());
            s.last_command = Some(risk.preview.clone());
            s.last_risk = risk.level;

            if !gated {
                transition(s, AgentStatus::Working);
                drop(inner);
                self.bump();
                return PermissionResponsePayload {
                    request_id,
                    allowed: true,
                    deferred: false,
                    reason: None,
                    risk: risk.level,
                    risk_reason: risk.reason,
                    gated: false,
                };
            }

            let prompt = PermissionPrompt {
                request_id: request_id.clone(),
                session_id: req.session_id.clone(),
                agent: req.agent.clone(),
                tool_name: req.tool_name.clone(),
                command_preview: risk.preview.clone(),
                risk: risk.level,
                risk_reason: risk.reason.clone(),
                cwd: s.cwd.clone(),
                created_at_ms: now,
            };
            transition(s, AgentStatus::WaitingApproval);
            if s.pending_permission.is_none() {
                s.pending_permission = Some(prompt.clone());
            }
            let (tx, rx) = oneshot::channel();
            inner.pending.push(PendingEntry { prompt, tx });
            (request_id, rx)
        };
        self.bump();

        let decision = match tokio::time::timeout(self.config.permission_timeout, rx).await {
            Ok(Ok(d)) => Some(d),
            _ => None,
        };
        self.finish_pending(&request_id);

        let base = PermissionResponsePayload {
            request_id,
            allowed: false,
            deferred: false,
            reason: None,
            risk: risk.level,
            risk_reason: risk.reason,
            gated: true,
        };
        match decision {
            Some(PermissionDecision::Allow) => PermissionResponsePayload {
                allowed: true,
                ..base
            },
            Some(PermissionDecision::Deny { reason }) => PermissionResponsePayload {
                reason: Some(reason),
                ..base
            },
            None => match self.config.timeout_fallback {
                TimeoutFallback::Allow => PermissionResponsePayload {
                    allowed: true,
                    reason: Some("No decision in Ilha before timeout; auto-allowed".into()),
                    ..base
                },
                TimeoutFallback::Deny => PermissionResponsePayload {
                    reason: Some("No decision in Ilha before timeout".into()),
                    ..base
                },
                TimeoutFallback::AskAgent => PermissionResponsePayload {
                    deferred: true,
                    reason: Some("No decision in Ilha before timeout; asking in agent".into()),
                    ..base
                },
            },
        }
    }

    fn refresh_session_pending(inner: &mut HubInner, session_id: &str) {
        let next = inner
            .pending
            .iter()
            .find(|p| p.prompt.session_id == session_id)
            .map(|p| p.prompt.clone());
        if let Some(s) = inner.sessions.get_mut(session_id) {
            match next {
                Some(p) => {
                    s.pending_permission = Some(p);
                    s.status = AgentStatus::WaitingApproval;
                }
                None => {
                    s.pending_permission = None;
                    if s.status == AgentStatus::WaitingApproval {
                        s.status = AgentStatus::Working;
                    }
                }
            }
            s.updated_at_ms = now_epoch_ms();
        }
    }

    fn finish_pending(&self, request_id: &str) {
        let mut inner = self.lock();
        if let Some(idx) = inner
            .pending
            .iter()
            .position(|p| p.prompt.request_id == request_id)
        {
            let entry = inner.pending.remove(idx);
            Self::refresh_session_pending(&mut inner, &entry.prompt.session_id);
            drop(inner);
            self.bump();
        }
    }

    /// Answers an open prompt. `id` may be a `request_id` or a `session_id`
    /// (resolves that session's oldest prompt). Returns `false` if nothing was pending.
    pub fn resolve_permission(&self, id: &str, decision: PermissionDecision) -> bool {
        let mut inner = self.lock();
        let idx = inner
            .pending
            .iter()
            .position(|p| p.prompt.request_id == id)
            .or_else(|| inner.pending.iter().position(|p| p.prompt.session_id == id));
        let Some(idx) = idx else {
            return false;
        };
        let entry = inner.pending.remove(idx);
        let session_id = entry.prompt.session_id.clone();
        let sent = entry.tx.send(decision).is_ok();
        Self::refresh_session_pending(&mut inner, &session_id);
        drop(inner);
        self.bump();
        sent
    }

    /// Removes a session (open prompts for it fall back to the timeout policy immediately).
    pub fn remove_session(&self, session_id: &str) -> bool {
        let mut inner = self.lock();
        let removed = inner.sessions.remove(session_id).is_some();
        inner.parsers.remove(session_id);
        inner.pending.retain(|p| p.prompt.session_id != session_id);
        drop(inner);
        if removed {
            self.bump();
        }
        removed
    }

    /// Acknowledges a `Completed`/`Error` session in the UI, returning it to `Idle`.
    pub fn dismiss_session(&self, session_id: &str) -> bool {
        let mut inner = self.lock();
        let changed = match inner.sessions.get_mut(session_id) {
            Some(s) if matches!(s.status, AgentStatus::Completed | AgentStatus::Error) => {
                s.status = AgentStatus::Idle;
                true
            }
            _ => false,
        };
        drop(inner);
        if changed {
            self.bump();
        }
        changed
    }

    /// Drops sessions with no activity for `max_idle` (never drops sessions awaiting approval).
    pub fn prune_inactive(&self, max_idle: Duration) -> usize {
        let cutoff = now_epoch_ms().saturating_sub(max_idle.as_millis() as u64);
        let mut inner = self.lock();
        let stale: Vec<String> = inner
            .sessions
            .values()
            .filter(|s| s.updated_at_ms < cutoff && s.pending_permission.is_none())
            .map(|s| s.session_id.clone())
            .collect();
        for id in &stale {
            inner.sessions.remove(id);
            inner.parsers.remove(id);
        }
        drop(inner);
        if !stale.is_empty() {
            self.bump();
        }
        stale.len()
    }

    /// Brings the terminal/IDE window of a session to the foreground (Win32).
    pub fn focus_session(&self, session_id: &str) -> Result<WindowMatch, FocusError> {
        let session = self
            .session(session_id)
            .ok_or_else(|| FocusError::SessionNotFound(session_id.to_string()))?;
        focus_agent_window(&session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn perm(session: &str, cmd: &str) -> PermissionRequestPayload {
        PermissionRequestPayload {
            session_id: session.into(),
            agent: AgentKind::Antigravity,
            tool_name: "run_command".into(),
            tool_args: Some(json!({ "CommandLine": cmd })),
            command_preview: None,
            workspace: Some("C:/work/ilha".into()),
            cwd: None,
            model_name: None,
            transcript_path: None,
            last_user_input: None,
            pid: None,
            require_approval: false,
        }
    }

    fn ev(session: &str, status: AgentStatus) -> HookEventPayload {
        HookEventPayload {
            session_id: session.into(),
            agent: AgentKind::ClaudeCode,
            status: Some(status),
            event_name: None,
            workspace: None,
            cwd: Some("C:/work/repo".into()),
            model_name: None,
            transcript_path: None,
            last_user_input: None,
            tool_name: None,
            tool_args: None,
            command_preview: None,
            touched_files: vec![],
            error_message: None,
            custom_summary: None,
            pid: None,
        }
    }

    #[test]
    fn urgency_queue_ordering() {
        let hub = AgentHub::default();
        hub.apply_event(ev("idle", AgentStatus::Idle));
        hub.apply_event(ev("work", AgentStatus::Working));
        hub.apply_event(ev("done", AgentStatus::Completed));
        hub.apply_event(ev("err", AgentStatus::Error));
        let order: Vec<_> = hub.sessions().into_iter().map(|s| s.session_id).collect();
        assert_eq!(order, vec!["err", "done", "work", "idle"]);
        let done = hub.session("done").unwrap();
        assert!(done.summary.unwrap().contains("files changed"));
    }

    #[tokio::test]
    async fn low_risk_is_not_gated() {
        let hub = AgentHub::default();
        let r = hub.request_permission(perm("s1", "cargo test")).await;
        assert!(r.allowed && !r.gated);
        assert_eq!(hub.session("s1").unwrap().status, AgentStatus::Working);
    }

    #[tokio::test]
    async fn gated_request_waits_for_ui_and_can_be_denied() {
        let hub = AgentHub::default();
        let h2 = hub.clone();
        let task = tokio::spawn(async move { h2.request_permission(perm("s1", "rm -rf /tmp/x")).await });
        let mut rx = hub.subscribe();
        loop {
            if !hub.pending_permissions().is_empty() {
                break;
            }
            rx.changed().await.unwrap();
        }
        let s = hub.session("s1").unwrap();
        assert_eq!(s.status, AgentStatus::WaitingApproval);
        assert_eq!(s.pending_permission.as_ref().unwrap().risk, RiskLevel::Critical);
        assert!(hub.resolve_permission("s1", PermissionDecision::deny("nope")));
        let r = task.await.unwrap();
        assert!(!r.allowed && r.gated);
        assert_eq!(r.reason.as_deref(), Some("nope"));
        assert_eq!(hub.session("s1").unwrap().status, AgentStatus::Working);
        assert!(hub.pending_permissions().is_empty());
        assert!(!hub.resolve_permission("s1", PermissionDecision::Allow));
    }

    #[tokio::test]
    async fn timeout_fallback_policies() {
        for (fb, allowed, deferred) in [
            (TimeoutFallback::Allow, true, false),
            (TimeoutFallback::Deny, false, false),
            (TimeoutFallback::AskAgent, false, true),
        ] {
            let hub = AgentHub::new(HubConfig {
                permission_timeout: Duration::from_millis(50),
                timeout_fallback: fb,
                ..HubConfig::default()
            });
            let r = hub.request_permission(perm("s", "git push --force")).await;
            assert_eq!((r.allowed, r.deferred), (allowed, deferred), "{fb:?}");
            assert!(hub.pending_permissions().is_empty());
        }
    }

    #[test]
    fn session_end_removes_and_dismiss_resets() {
        let hub = AgentHub::default();
        hub.apply_event(ev("a", AgentStatus::Completed));
        assert!(hub.dismiss_session("a"));
        assert_eq!(hub.session("a").unwrap().status, AgentStatus::Idle);
        let mut end = ev("a", AgentStatus::Idle);
        end.event_name = Some("SessionEnd".into());
        assert!(hub.apply_event(end).is_none());
        assert!(hub.session("a").is_none());
    }
}
