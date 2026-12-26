use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

/// Default loopback host for the local Ilha multi-agent IPC server.
pub const DEFAULT_IPC_HOST: &str = "127.0.0.1";
/// Default TCP port for the local Ilha multi-agent IPC server.
pub const DEFAULT_IPC_PORT: u16 = 47821;
/// Default `host:port` socket address for the local Ilha multi-agent IPC server.
pub const DEFAULT_IPC_ADDR: &str = "127.0.0.1:47821";

/// Returns current Unix epoch timestamp in milliseconds.
pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Supported coding agents (24 built-in presets + arbitrary `Custom` adapter).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "name", rename_all = "snake_case")]
pub enum AgentKind {
    Antigravity,
    ClaudeCode,
    Codex,
    GeminiCli,
    Cursor,
    Windsurf,
    OpenCode,
    Aider,
    Cline,
    Roo,
    Amp,
    Goose,
    CopilotCli,
    KiloCode,
    Continue,
    ZedAi,
    Augment,
    Devin,
    Droid,
    Crush,
    AmazonQ,
    Junie,
    WarpAi,
    Trae,
    Custom(String),
}

impl AgentKind {
    /// Parses a CLI/JSON slug or human label into a known `AgentKind` preset,
    /// falling back to `AgentKind::Custom`.
    pub fn from_slug(raw: &str) -> Self {
        let norm: String = raw
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();

        match norm.as_str() {
            "antigravity" | "agy" | "googleantigravity" => Self::Antigravity,
            "claudecode" | "claude" | "anthropic" => Self::ClaudeCode,
            "codex" | "openaicodex" | "codexcli" => Self::Codex,
            "geminicli" | "gemini" => Self::GeminiCli,
            "cursor" | "cursoragent" => Self::Cursor,
            "windsurf" | "cascade" | "codeium" => Self::Windsurf,
            "opencode" => Self::OpenCode,
            "aider" => Self::Aider,
            "cline" => Self::Cline,
            "roo" | "roocode" | "roocline" => Self::Roo,
            "amp" | "sourcegraphamp" => Self::Amp,
            "goose" | "blockgoose" => Self::Goose,
            "copilot" | "copilotcli" | "ghcopilot" | "githubcopilot" => Self::CopilotCli,
            "kilocode" | "kilo" => Self::KiloCode,
            "continue" | "continuedev" => Self::Continue,
            "zed" | "zedai" => Self::ZedAi,
            "augment" | "augmentcode" => Self::Augment,
            "devin" => Self::Devin,
            "droid" | "factory" | "factorydroid" => Self::Droid,
            "crush" | "charmcrush" => Self::Crush,
            "amazonq" | "qdeveloper" | "qcli" => Self::AmazonQ,
            "junie" | "jetbrainsjunie" => Self::Junie,
            "warp" | "warpai" => Self::WarpAi,
            "trae" => Self::Trae,
            _ => Self::Custom(raw.trim().to_string()),
        }
    }

    /// Canonical lowercase slug identifier.
    pub fn slug(&self) -> String {
        match self {
            Self::Antigravity => "antigravity".to_string(),
            Self::ClaudeCode => "claude-code".to_string(),
            Self::Codex => "codex".to_string(),
            Self::GeminiCli => "gemini-cli".to_string(),
            Self::Cursor => "cursor".to_string(),
            Self::Windsurf => "windsurf".to_string(),
            Self::OpenCode => "opencode".to_string(),
            Self::Aider => "aider".to_string(),
            Self::Cline => "cline".to_string(),
            Self::Roo => "roo".to_string(),
            Self::Amp => "amp".to_string(),
            Self::Goose => "goose".to_string(),
            Self::CopilotCli => "copilot-cli".to_string(),
            Self::KiloCode => "kilo-code".to_string(),
            Self::Continue => "continue".to_string(),
            Self::ZedAi => "zed-ai".to_string(),
            Self::Augment => "augment".to_string(),
            Self::Devin => "devin".to_string(),
            Self::Droid => "droid".to_string(),
            Self::Crush => "crush".to_string(),
            Self::AmazonQ => "amazon-q".to_string(),
            Self::Junie => "junie".to_string(),
            Self::WarpAi => "warp-ai".to_string(),
            Self::Trae => "trae".to_string(),
            Self::Custom(name) => name.to_ascii_lowercase(),
        }
    }

    /// Clean UI display name for the Dynamic Island pill & session card.
    pub fn display_name(&self) -> &str {
        match self {
            Self::Antigravity => "Antigravity",
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::GeminiCli => "Gemini CLI",
            Self::Cursor => "Cursor",
            Self::Windsurf => "Windsurf",
            Self::OpenCode => "OpenCode",
            Self::Aider => "Aider",
            Self::Cline => "Cline",
            Self::Roo => "Roo Code",
            Self::Amp => "Amp",
            Self::Goose => "Goose",
            Self::CopilotCli => "Copilot CLI",
            Self::KiloCode => "Kilo Code",
            Self::Continue => "Continue",
            Self::ZedAi => "Zed AI",
            Self::Augment => "Augment",
            Self::Devin => "Devin",
            Self::Droid => "Factory Droid",
            Self::Crush => "Crush",
            Self::AmazonQ => "Amazon Q",
            Self::Junie => "Junie",
            Self::WarpAi => "Warp AI",
            Self::Trae => "Trae",
            Self::Custom(name) => name.as_str(),
        }
    }

    /// Default context window capacity when model string is omitted or `"auto"`.
    pub fn default_context_window(&self) -> u64 {
        match self {
            Self::Antigravity | Self::GeminiCli => 1_000_000,
            _ => 200_000,
        }
    }

    /// Candidate window title substrings used by the Win32 terminal/IDE jumper.
    pub fn window_title_keywords(&self) -> &'static [&'static str] {
        match self {
            Self::Antigravity => &["antigravity", "agy", "gemini", "powershell", "terminal"],
            Self::ClaudeCode => &["claude", "windows terminal", "powershell", "pwsh", "wezterm", "alacritty"],
            Self::Codex => &["codex", "windows terminal", "powershell", "pwsh", "wezterm"],
            Self::GeminiCli => &["gemini", "windows terminal", "powershell", "pwsh"],
            Self::Cursor => &["cursor"],
            Self::Windsurf => &["windsurf"],
            Self::OpenCode => &["opencode", "windows terminal", "wezterm", "alacritty", "powershell"],
            Self::Aider => &["aider", "windows terminal", "powershell", "wezterm"],
            Self::Cline => &["visual studio code", "vscode", "cline"],
            Self::Roo => &["visual studio code", "vscode", "roo"],
            Self::Amp => &["amp", "visual studio code", "windows terminal"],
            Self::Goose => &["goose", "windows terminal", "powershell"],
            Self::CopilotCli => &["copilot", "windows terminal", "powershell", "visual studio code"],
            Self::KiloCode => &["kilo", "visual studio code"],
            Self::Continue => &["continue", "visual studio code", "intellij", "idea"],
            Self::ZedAi => &["zed"],
            Self::Augment => &["augment", "visual studio code", "intellij"],
            Self::Devin => &["devin", "chrome", "edge"],
            Self::Droid => &["droid", "factory", "windows terminal"],
            Self::Crush => &["crush", "windows terminal", "wezterm"],
            Self::AmazonQ => &["amazon q", "q ", "windows terminal", "visual studio code"],
            Self::Junie => &["intellij", "idea", "rustrover", "pycharm", "webstorm", "clion"],
            Self::WarpAi => &["warp"],
            Self::Trae => &["trae"],
            Self::Custom(_) => &["windows terminal", "visual studio code", "powershell", "pwsh", "wezterm"],
        }
    }
}

/// Static descriptor for a built-in coding agent preset.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentPreset {
    pub kind: AgentKind,
    pub slug: &'static str,
    pub display_name: &'static str,
    pub first_class_hook: bool,
    pub default_context_limit: u64,
}

/// Returns all 24 built-in coding agent presets supported out of the box.
pub fn builtin_agent_presets() -> Vec<AgentPreset> {
    let kinds = [
        (AgentKind::Antigravity, "antigravity", "Antigravity", true),
        (AgentKind::ClaudeCode, "claude-code", "Claude Code", true),
        (AgentKind::Codex, "codex", "Codex", false),
        (AgentKind::GeminiCli, "gemini-cli", "Gemini CLI", false),
        (AgentKind::Cursor, "cursor", "Cursor", false),
        (AgentKind::Windsurf, "windsurf", "Windsurf", false),
        (AgentKind::OpenCode, "opencode", "OpenCode", false),
        (AgentKind::Aider, "aider", "Aider", false),
        (AgentKind::Cline, "cline", "Cline", false),
        (AgentKind::Roo, "roo", "Roo Code", false),
        (AgentKind::Amp, "amp", "Amp", false),
        (AgentKind::Goose, "goose", "Goose", false),
        (AgentKind::CopilotCli, "copilot-cli", "Copilot CLI", false),
        (AgentKind::KiloCode, "kilo-code", "Kilo Code", false),
        (AgentKind::Continue, "continue", "Continue", false),
        (AgentKind::ZedAi, "zed-ai", "Zed AI", false),
        (AgentKind::Augment, "augment", "Augment", false),
        (AgentKind::Devin, "devin", "Devin", false),
        (AgentKind::Droid, "droid", "Factory Droid", false),
        (AgentKind::Crush, "crush", "Crush", false),
        (AgentKind::AmazonQ, "amazon-q", "Amazon Q", false),
        (AgentKind::Junie, "junie", "Junie", false),
        (AgentKind::WarpAi, "warp-ai", "Warp AI", false),
        (AgentKind::Trae, "trae", "Trae", false),
    ];

    kinds
        .into_iter()
        .map(|(kind, slug, display_name, first_class_hook)| {
            let default_context_limit = kind.default_context_window();
            AgentPreset {
                kind,
                slug,
                display_name,
                first_class_hook,
                default_context_limit,
            }
        })
        .collect()
}

/// Lifecycle state of an active coding agent session.
///
/// Urgency priority: `WaitingApproval > Error > Completed > Working > Idle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    WaitingApproval,
    Error,
    Completed,
    Working,
    Idle,
}

impl AgentStatus {
    /// Higher score means higher urgency in the Dynamic Island queue.
    pub const fn urgency_score(self) -> u8 {
        match self {
            Self::WaitingApproval => 5,
            Self::Error => 4,
            Self::Completed => 3,
            Self::Working => 2,
            Self::Idle => 1,
        }
    }
}

/// Command or file-edit risk tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

impl RiskLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Critical => "Critical",
        }
    }
}

/// Interactive permission decision returned by the Dynamic Island UI or fallback policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum PermissionDecision {
    Allow,
    Deny { reason: String },
}

impl PermissionDecision {
    pub fn allow() -> Self {
        Self::Allow
    }

    pub fn deny(reason: impl Into<String>) -> Self {
        Self::Deny {
            reason: reason.into(),
        }
    }

    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }

    pub fn deny_reason(&self) -> Option<&str> {
        match self {
            Self::Allow => None,
            Self::Deny { reason } => Some(reason.as_str()),
        }
    }
}

/// Active permission approval prompt rendered in the Dynamic Island.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionPrompt {
    pub request_id: String,
    pub session_id: String,
    pub agent: AgentKind,
    pub tool_name: String,
    pub command_preview: String,
    pub risk: RiskLevel,
    pub risk_reason: String,
    pub cwd: Option<String>,
    pub created_at_ms: u64,
}

/// Token, context fill, and cost telemetry for an agent session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionTokenMetrics {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
    pub active_context_tokens: u64,
    pub context_limit_tokens: u64,
    pub context_pct: f32,
    pub cost_usd: f64,
}

/// Snapshot of a tracked coding agent session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSession {
    pub session_id: String,
    pub agent: AgentKind,
    pub status: AgentStatus,
    pub workspace: Option<String>,
    pub cwd: Option<String>,
    pub model_name: Option<String>,
    pub transcript_path: Option<String>,
    pub last_user_input: Option<String>,
    pub active_tool: Option<String>,
    pub last_command: Option<String>,
    pub last_risk: RiskLevel,
    pub pending_permission: Option<PermissionPrompt>,
    pub metrics: SessionTokenMetrics,
    pub files_changed: Vec<String>,
    pub summary: Option<String>,
    pub error_message: Option<String>,
    pub pid: Option<u32>,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
}

impl AgentSession {
    /// Workspace basename (e.g. `"ilha"` from `"c:\\Users\\user\\IdeaProjects\\ilha"`).
    pub fn workspace_name(&self) -> Option<&str> {
        let path = self.workspace.as_deref().or(self.cwd.as_deref())?;
        path.trim_end_matches(&['/', '\\'][..])
            .rsplit(&['/', '\\'][..])
            .next()
            .filter(|s| !s.is_empty())
    }
}

/// Compares two sessions by urgency (`WaitingApproval > Error > Completed > Working > Idle`),
/// breaking ties by most recently updated first, then deterministic `session_id`.
pub fn compare_session_urgency(a: &AgentSession, b: &AgentSession) -> Ordering {
    b.status
        .urgency_score()
        .cmp(&a.status.urgency_score())
        .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
        .then_with(|| a.session_id.cmp(&b.session_id))
}

/// Sorts sessions in-place from highest urgency to lowest urgency.
pub fn sort_sessions_by_urgency(sessions: &mut [AgentSession]) {
    sessions.sort_by(compare_session_urgency);
}

/// Lifecycle/progress event sent to `POST /v1/hook/event`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookEventPayload {
    pub session_id: String,
    pub agent: AgentKind,
    /// New lifecycle status; `None` keeps the current status (pure telemetry/progress update).
    #[serde(default)]
    pub status: Option<AgentStatus>,
    #[serde(default)]
    pub event_name: Option<String>,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub model_name: Option<String>,
    #[serde(default)]
    pub transcript_path: Option<String>,
    #[serde(default)]
    pub last_user_input: Option<String>,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub tool_args: Option<serde_json::Value>,
    #[serde(default)]
    pub command_preview: Option<String>,
    #[serde(default)]
    pub touched_files: Vec<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub custom_summary: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
}

/// Synchronous permission gate payload sent to `POST /v1/hook/permission`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionRequestPayload {
    pub session_id: String,
    pub agent: AgentKind,
    pub tool_name: String,
    #[serde(default)]
    pub tool_args: Option<serde_json::Value>,
    #[serde(default)]
    pub command_preview: Option<String>,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub model_name: Option<String>,
    #[serde(default)]
    pub transcript_path: Option<String>,
    #[serde(default)]
    pub last_user_input: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    /// When `true` (e.g. Claude `PermissionRequest`, generic `ask`, or `--ask-all`),
    /// always prompt in the Dynamic Island regardless of classified risk tier.
    #[serde(default)]
    pub require_approval: bool,
}

/// Response returned by `POST /v1/hook/permission`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionResponsePayload {
    pub request_id: String,
    pub allowed: bool,
    /// `true` when the island produced no decision before the timeout and the
    /// configured fallback is to defer to the agent's own native permission prompt.
    #[serde(default)]
    pub deferred: bool,
    #[serde(default)]
    pub reason: Option<String>,
    pub risk: RiskLevel,
    #[serde(default)]
    pub risk_reason: String,
    pub gated: bool,
}

/// Request sent to `POST /v1/sessions/resolve` to approve or deny a pending prompt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvePermissionPayload {
    /// Either the `request_id` of the pending prompt or the `session_id` awaiting approval.
    pub request_id: String,
    /// `"allow"` or `"deny"`.
    pub decision: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Request body for `POST /v1/sessions/focus` and `POST /v1/sessions/dismiss`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionIdPayload {
    pub session_id: String,
}

/// Response returned by `GET /v1/sessions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionsListResponse {
    pub sessions: Vec<AgentSession>,
}
