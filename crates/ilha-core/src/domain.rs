use crate::config::{ModuleId, ModulesConfig, ThemeConfig, ThemeMode};
use crate::physics::ColorRgba;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Pluggable service contract implemented by Ilha feature modules.
pub trait IlhaModule: Send + Sync {
    /// Returns which module this implementation backs.
    fn id(&self) -> ModuleId;

    /// Human-readable display title for tabs and settings.
    fn display_name(&self) -> &'static str {
        self.id().display_name()
    }

    /// Health probe used by the island status indicator.
    fn is_healthy(&self) -> bool {
        true
    }

    /// Writes this module's latest view state into the shared `IslandSnapshot`.
    fn apply_snapshot(&self, snapshot: &mut IslandSnapshot);

    /// Dispatches a `UiAction` emitted by the UI. Returns `Ok(true)` if consumed.
    fn handle_action(&self, action: &UiAction) -> Result<bool, String> {
        let _ = action;
        Ok(false)
    }
}

// ============================================================================
// AI Agents Domain
// ============================================================================

/// First-class and generic coding agent families tracked by Ilha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    ClaudeCode,
    Antigravity,
    Codex,
    GeminiCli,
    Cursor,
    OpenCode,
    Custom,
}

impl AgentKind {
    pub const fn display_name(self) -> &'static str {
        match self {
            AgentKind::ClaudeCode => "Claude Code",
            AgentKind::Antigravity => "Antigravity",
            AgentKind::Codex => "Codex",
            AgentKind::GeminiCli => "Gemini CLI",
            AgentKind::Cursor => "Cursor",
            AgentKind::OpenCode => "OpenCode",
            AgentKind::Custom => "Custom Agent",
        }
    }

    /// Parses common CLI / IDE identifiers into an `AgentKind`.
    pub fn from_identifier(name: &str) -> Self {
        let normalized: String = name
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match normalized.as_str() {
            "claude" | "claudecode" => AgentKind::ClaudeCode,
            "antigravity" | "agy" => AgentKind::Antigravity,
            "codex" | "openaicodex" => AgentKind::Codex,
            "gemini" | "geminicli" => AgentKind::GeminiCli,
            "cursor" => AgentKind::Cursor,
            "opencode" => AgentKind::OpenCode,
            _ => AgentKind::Custom,
        }
    }
}

/// Session lifecycle & urgency state.
///
/// Ordered from lowest urgency (`Idle`) to highest urgency (`WaitingApproval`) so
/// `WaitingApproval > Error > Completed > Working > Idle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Idle = 0,
    Working = 1,
    Completed = 2,
    Error = 3,
    WaitingApproval = 4,
}

impl AgentStatus {
    /// Higher score means higher visual priority in the Dynamic Island queue.
    pub const fn urgency_score(self) -> u8 {
        match self {
            AgentStatus::WaitingApproval => 5,
            AgentStatus::Error => 4,
            AgentStatus::Completed => 3,
            AgentStatus::Working => 2,
            AgentStatus::Idle => 1,
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            AgentStatus::WaitingApproval => "Waiting Approval",
            AgentStatus::Error => "Error",
            AgentStatus::Completed => "Completed",
            AgentStatus::Working => "Working",
            AgentStatus::Idle => "Idle",
        }
    }
}

/// Security risk classification for tool calls and shell commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low = 0,
    Medium = 1,
    High = 2,
    Critical = 3,
}

impl RiskLevel {
    pub const fn display_name(self) -> &'static str {
        match self {
            RiskLevel::Low => "LOW",
            RiskLevel::Medium => "MEDIUM",
            RiskLevel::High => "HIGH",
            RiskLevel::Critical => "CRITICAL",
        }
    }

    pub const fn badge_color(self) -> ColorRgba {
        match self {
            RiskLevel::Low => ColorRgba::EMERALD,
            RiskLevel::Medium => ColorRgba::AMBER,
            RiskLevel::High => ColorRgba::rgb(0xF9, 0x73, 0x16),
            RiskLevel::Critical => ColorRgba::CORAL,
        }
    }
}

/// Interactive tool/command permission gate awaiting user decision in the island.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionPromptView {
    pub request_id: String,
    pub session_id: String,
    pub tool_name: String,
    pub command_preview: String,
    pub risk: RiskLevel,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub requested_at_ms: u64,
    #[serde(default)]
    pub timeout_secs: Option<u32>,
}

/// Live view-model for a single AI coding agent session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSessionView {
    pub session_id: String,
    pub kind: AgentKind,
    #[serde(default)]
    pub agent_label: String,
    pub status: AgentStatus,
    pub workspace: String,
    #[serde(default)]
    pub model: Option<String>,
    pub tokens: u64,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    /// Context window fill percentage (`0.0..=100.0`).
    pub context_pct: f32,
    pub cost_usd: f64,
    pub summary: String,
    #[serde(default)]
    pub pending_permission: Option<PermissionPromptView>,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub pid: Option<u32>,
}

impl AgentSessionView {
    /// Display name falling back to `self.kind.display_name()` when `agent_label` is empty.
    pub fn display_agent_name(&self) -> &str {
        if self.agent_label.trim().is_empty() {
            self.kind.display_name()
        } else {
            self.agent_label.as_str()
        }
    }

    /// Comparator placing highest-urgency sessions first:
    /// `WaitingApproval > Error > Completed > Working > Idle`, tie-breaking by
    /// pending permission risk level (descending), `updated_at_ms` (descending),
    /// and `session_id` (ascending) for deterministic ordering.
    pub fn urgency_cmp(&self, other: &Self) -> Ordering {
        other
            .status
            .urgency_score()
            .cmp(&self.status.urgency_score())
            .then_with(|| {
                let r_self = self.pending_permission.as_ref().map(|p| p.risk);
                let r_other = other.pending_permission.as_ref().map(|p| p.risk);
                r_other.cmp(&r_self)
            })
            .then_with(|| other.updated_at_ms.cmp(&self.updated_at_ms))
            .then_with(|| self.session_id.cmp(&other.session_id))
    }
}

/// Sorts agent sessions in-place from highest urgency (`WaitingApproval`) to lowest (`Idle`).
pub fn sort_sessions_by_urgency(sessions: &mut [AgentSessionView]) {
    sessions.sort_by(AgentSessionView::urgency_cmp);
}

// ============================================================================
// GitHub & Local Git Domain
// ============================================================================

/// Aggregated CI / GitHub Actions check status for a Pull Request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiState {
    Passing,
    Failing,
    Pending,
    #[default]
    None,
}

/// Summary view of an open GitHub Pull Request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestView {
    pub number: u64,
    pub repo: String,
    pub title: String,
    pub author: String,
    pub head_branch: String,
    #[serde(default)]
    pub is_draft: bool,
    #[serde(default)]
    pub ci_state: CiState,
    #[serde(default)]
    pub checks_passed: u32,
    #[serde(default)]
    pub checks_failed: u32,
    #[serde(default)]
    pub review_decision: Option<String>,
    #[serde(default)]
    pub additions: u32,
    #[serde(default)]
    pub deletions: u32,
    pub url: String,
}

/// Working tree & branch status of a tracked local Git repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoLocalStatus {
    pub repo_path: String,
    #[serde(default)]
    pub repo_slug: Option<String>,
    pub branch: String,
    #[serde(default)]
    pub ahead: u32,
    #[serde(default)]
    pub behind: u32,
    #[serde(default)]
    pub staged_count: u32,
    #[serde(default)]
    pub modified_count: u32,
    #[serde(default)]
    pub untracked_count: u32,
    #[serde(default)]
    pub last_commit_hash: Option<String>,
    #[serde(default)]
    pub last_commit_subject: Option<String>,
}

impl RepoLocalStatus {
    pub const fn dirty_count(&self) -> u32 {
        self.staged_count + self.modified_count + self.untracked_count
    }

    pub const fn is_clean(&self) -> bool {
        self.dirty_count() == 0
    }
}

/// Compact GitHub inbox notification item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubNotificationView {
    pub id: String,
    pub repo: String,
    pub title: String,
    pub reason: String,
    pub updated_at: String,
    #[serde(default)]
    pub url: Option<String>,
}

/// Complete GitHub module snapshot rendered in the island's GitHub tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GithubSnapshot {
    pub authenticated_user: Option<String>,
    pub is_online: bool,
    pub local_repo: Option<RepoLocalStatus>,
    pub open_prs: Vec<PullRequestView>,
    pub review_requests_count: u32,
    pub unread_notifications: Vec<GithubNotificationView>,
    pub status_message: Option<String>,
    pub last_refreshed_ms: u64,
}

impl Default for GithubSnapshot {
    fn default() -> Self {
        Self {
            authenticated_user: None,
            is_online: true,
            local_repo: None,
            open_prs: Vec::new(),
            review_requests_count: 0,
            unread_notifications: Vec::new(),
            status_message: None,
            last_refreshed_ms: 0,
        }
    }
}

// ============================================================================
// Clipboard & File Shelf Domain
// ============================================================================

/// Kind of historical clipboard payload stored in SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardContentKind {
    Text,
    ImagePng,
    FileList,
}

/// Card view for a single clipboard history item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardItemView {
    pub id: i64,
    pub kind: ClipboardContentKind,
    pub preview_text: String,
    #[serde(default)]
    pub source_app: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub byte_size: usize,
    #[serde(default)]
    pub image_dimensions: Option<(u32, u32)>,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub last_used_at_ms: u64,
}

/// Semantic category for files or snippets placed on the top-of-screen staging shelf.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShelfCategory {
    Image,
    Document,
    Code,
    Archive,
    Media,
    Snippet,
    #[default]
    Other,
}

/// View-model for an item staged on the NotchNook-style File Shelf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShelfItemView {
    pub id: String,
    pub file_name: String,
    pub file_path: String,
    #[serde(default)]
    pub category: ShelfCategory,
    #[serde(default)]
    pub byte_size: u64,
    #[serde(default)]
    pub image_dimensions: Option<(u32, u32)>,
    #[serde(default)]
    pub staged_at_ms: u64,
}

// ============================================================================
// Media & Time-Synced Translated Lyrics Domain
// ============================================================================

/// Transport state of the active Windows SMTC / Spotify session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    Playing,
    Paused,
    #[default]
    Stopped,
}

/// Transport control command issued from the Dynamic Island media view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaControlCmd {
    Play,
    Pause,
    TogglePlayPause,
    Next,
    Previous,
    SeekMs(u64),
}

/// Active media session metadata & adaptive album accent color.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaTrackView {
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub source_app: String,
    #[serde(default)]
    pub playback: PlaybackState,
    #[serde(default)]
    pub position_ms: u64,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub accent_color: Option<ColorRgba>,
}

impl MediaTrackView {
    pub fn progress_0_to_1(&self) -> f32 {
        if self.duration_ms == 0 {
            0.0
        } else {
            (self.position_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0)
        }
    }
}

/// Single time-synced `.lrc` lyric line paired with optional translation (e.g. `pt-BR`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLineView {
    pub timestamp_ms: u64,
    pub original: String,
    #[serde(default)]
    pub translated: Option<String>,
}

/// Complete Media & Lyrics module snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaSnapshot {
    pub track: Option<MediaTrackView>,
    pub previous_lyric: Option<LyricLineView>,
    pub current_lyric: Option<LyricLineView>,
    pub next_lyric: Option<LyricLineView>,
    pub lyric_line_progress: f32,
    pub all_lyrics: Vec<LyricLineView>,
    pub translation_lang: String,
}

impl Default for MediaSnapshot {
    fn default() -> Self {
        Self {
            track: None,
            previous_lyric: None,
            current_lyric: None,
            next_lyric: None,
            lyric_line_progress: 0.0,
            all_lyrics: Vec::new(),
            translation_lang: "pt-BR".to_string(),
        }
    }
}

// ============================================================================
// Screen Capture, Markup & Native OCR Domain
// ============================================================================

/// Screen capture workflow triggered from the island or global hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    RegionFreeze,
    CleanWindow,
    OcrRegion,
    GifRecord,
}

/// Integer pixel rectangle used by capture regions and markup operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CaptureRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Pure-Rust screenshot markup operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AnnotationOp {
    RectOutline {
        rect: CaptureRect,
        color: ColorRgba,
        thickness: u32,
    },
    Arrow {
        from: (i32, i32),
        to: (i32, i32),
        color: ColorRgba,
        thickness: u32,
    },
    Highlight {
        rect: CaptureRect,
        color: ColorRgba,
    },
    NumberMarker {
        center: (i32, i32),
        number: u32,
        color: ColorRgba,
        radius: u32,
    },
    Pixelate {
        rect: CaptureRect,
        block_size: u32,
    },
}

/// Summary of the most recent offline Windows OCR extraction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OcrResultView {
    pub full_text: String,
    #[serde(default)]
    pub line_count: usize,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub captured_at_ms: u64,
}

/// Capture & GIF recording status displayed in the Capture tab.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureSnapshot {
    pub is_recording_gif: bool,
    pub recording_elapsed_ms: u64,
    pub last_ocr: Option<OcrResultView>,
    pub last_capture_path: Option<String>,
}

// ============================================================================
// Unified Dynamic Island Snapshot & UI Actions
// ============================================================================

/// Expressive glowing-eyes mascot mood (Bugio-inspired).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MascotMood {
    #[default]
    Idle,
    Working,
    Attention,
    Happy,
    Sleeping,
}

/// Active view tab inside the expanded Dynamic Island.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IslandTab {
    #[default]
    Collapsed,
    Agents,
    Github,
    Clipboard,
    Shelf,
    /// Legacy combined tab kept for backwards compatibility.
    ClipboardShelf,
    Media,
    Capture,
    Settings,
}

/// Complete immutable-friendly frame state rendered by `ilha-ui`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IslandSnapshot {
    pub active_tab: IslandTab,
    pub expanded: bool,
    pub hidden_for_fullscreen: bool,
    pub enabled_modules: ModulesConfig,
    pub agents: Vec<AgentSessionView>,
    pub github: GithubSnapshot,
    pub clipboard_items: Vec<ClipboardItemView>,
    pub clipboard_query: String,
    pub shelf_items: Vec<ShelfItemView>,
    pub media: MediaSnapshot,
    pub capture: CaptureSnapshot,
}

impl Default for IslandSnapshot {
    fn default() -> Self {
        Self {
            active_tab: IslandTab::Collapsed,
            expanded: false,
            hidden_for_fullscreen: false,
            enabled_modules: ModulesConfig::default(),
            agents: Vec::new(),
            github: GithubSnapshot::default(),
            clipboard_items: Vec::new(),
            clipboard_query: String::new(),
            shelf_items: Vec::new(),
            media: MediaSnapshot::default(),
            capture: CaptureSnapshot::default(),
        }
    }
}

impl IslandSnapshot {
    /// Sorts `self.agents` in-place according to urgency priority.
    pub fn normalize(&mut self) {
        sort_sessions_by_urgency(&mut self.agents);
    }

    /// Returns a cloned urgency-ordered agent session list.
    pub fn sorted_agents(&self) -> Vec<AgentSessionView> {
        let mut copy = self.agents.clone();
        sort_sessions_by_urgency(&mut copy);
        copy
    }

    pub fn pending_approval_count(&self) -> usize {
        self.agents
            .iter()
            .filter(|s| s.status == AgentStatus::WaitingApproval)
            .count()
    }

    pub fn active_agent_count(&self) -> usize {
        self.agents
            .iter()
            .filter(|s| s.status != AgentStatus::Idle)
            .count()
    }

    pub fn top_urgent_agent(&self) -> Option<&AgentSessionView> {
        self.agents.iter().min_by(|a, b| a.urgency_cmp(b))
    }

    /// Derives the mascot's eye expression from live agent & media activity.
    pub fn recommended_mascot_mood(&self) -> MascotMood {
        if self
            .agents
            .iter()
            .any(|s| matches!(s.status, AgentStatus::WaitingApproval | AgentStatus::Error))
        {
            MascotMood::Attention
        } else if self.agents.iter().any(|s| s.status == AgentStatus::Working) {
            MascotMood::Working
        } else if self
            .agents
            .iter()
            .any(|s| s.status == AgentStatus::Completed)
        {
            MascotMood::Happy
        } else if self.agents.is_empty()
            && self
                .media
                .track
                .as_ref()
                .map(|t| t.playback == PlaybackState::Stopped)
                .unwrap_or(true)
        {
            MascotMood::Idle
        } else {
            MascotMood::Idle
        }
    }

    /// Computes the active island glow/accent color from alert urgency, album art, or theme default.
    pub fn effective_accent_color(&self, theme: &ThemeConfig) -> ColorRgba {
        if self
            .agents
            .iter()
            .any(|s| s.status == AgentStatus::WaitingApproval)
        {
            return ColorRgba::AMBER;
        }
        if self.agents.iter().any(|s| s.status == AgentStatus::Error) {
            return ColorRgba::CORAL;
        }
        if theme.adaptive_media_tint && self.enabled_modules.media {
            if let Some(track) = &self.media.track {
                if track.playback == PlaybackState::Playing {
                    if let Some(accent) = track.accent_color {
                        let bg =
                            ColorRgba::from_hex(&theme.background_hex).unwrap_or(ColorRgba::OBSIDIAN);
                        return accent.ensure_min_contrast(bg, 3.5);
                    }
                }
            }
        }
        ColorRgba::from_hex(&theme.accent_hex).unwrap_or(ColorRgba::EMERALD)
    }
}

/// User actions emitted by `ilha-ui` and dispatched to background services by `ilha-app`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum UiAction {
    ApprovePermission {
        request_id: String,
        session_id: String,
    },
    DenyPermission {
        request_id: String,
        session_id: String,
        #[serde(default)]
        reason: Option<String>,
    },
    FocusAgentWindow {
        session_id: String,
    },
    ToggleModule {
        module: ModuleId,
        #[serde(default)]
        enabled: Option<bool>,
    },
    MediaControl(MediaControlCmd),
    CopyClipboardItem {
        id: i64,
    },
    StageShelfFile {
        path: String,
    },
    TriggerCapture {
        mode: CaptureMode,
    },
    RefreshGithub,
    OpenUrl {
        url: String,
    },
    SelectTab {
        tab: IslandTab,
    },
    SetExpanded {
        expanded: bool,
    },
    PinClipboardItem {
        id: i64,
        pinned: bool,
    },
    CopyShelfFiles {
        ids: Vec<String>,
    },
    CopyShelfPaths {
        ids: Vec<String>,
    },
    BundleShelfZip {
        ids: Vec<String>,
    },
    ClearShelf,
    PinShelfItem {
        id: String,
        pinned: bool,
    },
    RemoveShelfItem {
        id: String,
    },
    SetThemeMode {
        mode: ThemeMode,
    },
}
