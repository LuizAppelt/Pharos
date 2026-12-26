use crate::lighthouse::LighthouseSweep;
use ilha_core::{
    AgentKind, AgentSessionView, AgentStatus, CaptureSnapshot, CiState, ClipboardContentKind,
    ClipboardItemView, ColorRgba, GithubNotificationView, GithubSnapshot, IslandSnapshot,
    IslandTab, LyricLineView, MediaSnapshot, MediaTrackView, ModuleId, ModulesConfig,
    OcrResultView, PermissionPromptView, PlaybackState, PullRequestView, RepoLocalStatus,
    RiskLevel, ShelfCategory, ShelfItemView, ThemeConfig, ThemeMode, UiAction,
};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Callback invoked whenever the user interacts with a control in Pharos.
pub type ActionSink = Arc<dyn Fn(UiAction) + Send + Sync>;

/// Filter pill selected inside the dedicated Clipboard tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClipboardFilter {
    #[default]
    All,
    Text,
    Images,
    Pinned,
}

/// Live mutable state held by the Pharos Rune window.
pub struct IslandUiState {
    pub snapshot: IslandSnapshot,
    pub theme: ThemeConfig,
    pub lighthouse: LighthouseSweep,
    /// Pointer position normalized to `[-1.0..1.0, -1.0..1.0]` for the 3D orb specular highlight.
    pub cursor_norm: [f32; 2],
    pub anim_time: f64,
    pub last_poll_t: f64,
    pub drop_hover: bool,
    pub clipboard_filter: ClipboardFilter,
    pub pinned_shelf_ids: HashSet<String>,
    pub last_toast: Option<String>,
    pub action_sink: Option<ActionSink>,
    pub live_snapshot: Option<Arc<Mutex<IslandSnapshot>>>,
}

impl Default for IslandUiState {
    fn default() -> Self {
        Self::new(IslandSnapshot::default(), ThemeConfig::default(), None)
    }
}

impl IslandUiState {
    pub fn new(
        mut snapshot: IslandSnapshot,
        theme: ThemeConfig,
        action_sink: Option<ActionSink>,
    ) -> Self {
        snapshot.normalize();
        let mut pinned_shelf_ids = HashSet::new();
        if let Some(first) = snapshot.shelf_items.first() {
            pinned_shelf_ids.insert(first.id.clone());
        }
        Self {
            snapshot,
            theme,
            lighthouse: LighthouseSweep::start(),
            cursor_norm: [0.32, -0.36],
            anim_time: 1.2,
            last_poll_t: 0.0,
            drop_hover: false,
            clipboard_filter: ClipboardFilter::All,
            pinned_shelf_ids,
            last_toast: None,
            action_sink,
            live_snapshot: None,
        }
    }

    /// Attaches a shared live snapshot updated by background threads in `ilha-app`.
    pub fn with_live_snapshot(mut self, shared: Arc<Mutex<IslandSnapshot>>) -> Self {
        self.live_snapshot = Some(shared);
        self
    }

    /// Emits a `UiAction` to the attached host callback and applies immediate local UI feedback.
    pub fn dispatch(&mut self, action: UiAction) {
        match &action {
            UiAction::SetExpanded { expanded } => {
                if self.snapshot.expanded != *expanded {
                    self.lighthouse.retrigger();
                }
                self.snapshot.expanded = *expanded;
                if *expanded && self.snapshot.active_tab == IslandTab::Collapsed {
                    self.snapshot.active_tab = self.first_enabled_tab();
                } else if !*expanded {
                    self.snapshot.active_tab = IslandTab::Collapsed;
                }
            }
            UiAction::SelectTab { tab } => {
                if !self.snapshot.expanded && *tab != IslandTab::Collapsed {
                    self.lighthouse.retrigger();
                }
                self.snapshot.active_tab = *tab;
                self.snapshot.expanded = *tab != IslandTab::Collapsed;
            }
            UiAction::ToggleModule { module, enabled } => {
                let next = enabled.unwrap_or(!self.snapshot.enabled_modules.is_enabled(*module));
                self.snapshot.enabled_modules.set_enabled(*module, next);
                self.last_toast = Some(format!(
                    "{}: {}",
                    module.display_name(),
                    if next { "ativado" } else { "desativado" }
                ));
            }
            UiAction::SetThemeMode { mode } => {
                self.theme.mode = *mode;
                self.lighthouse.retrigger();
                self.last_toast = Some(match mode {
                    ThemeMode::OledDark => "Tema: OLED Escuro (#000000)".into(),
                    ThemeMode::Light => "Tema: Modo Claro".into(),
                    ThemeMode::System => "Tema: Seguir Windows".into(),
                });
            }
            UiAction::ApprovePermission { session_id, .. } => {
                if let Some(agent) = self
                    .snapshot
                    .agents
                    .iter_mut()
                    .find(|a| a.session_id == *session_id)
                {
                    agent.pending_permission = None;
                    agent.status = AgentStatus::Working;
                    agent.summary = "Permissão aprovada no Pharos".to_string();
                }
                self.snapshot.normalize();
                self.lighthouse.retrigger();
                self.last_toast = Some("Permissão aprovada".to_string());
            }
            UiAction::DenyPermission { session_id, .. } => {
                if let Some(agent) = self
                    .snapshot
                    .agents
                    .iter_mut()
                    .find(|a| a.session_id == *session_id)
                {
                    agent.pending_permission = None;
                    agent.status = AgentStatus::Idle;
                    agent.summary = "Comando negado no Pharos".to_string();
                }
                self.snapshot.normalize();
                self.lighthouse.retrigger();
                self.last_toast = Some("Comando negado".to_string());
            }
            UiAction::MediaControl(cmd) => {
                if let Some(track) = &mut self.snapshot.media.track {
                    match cmd {
                        ilha_core::MediaControlCmd::TogglePlayPause => {
                            track.playback = if track.playback == PlaybackState::Playing {
                                PlaybackState::Paused
                            } else {
                                PlaybackState::Playing
                            };
                        }
                        ilha_core::MediaControlCmd::Play => track.playback = PlaybackState::Playing,
                        ilha_core::MediaControlCmd::Pause => track.playback = PlaybackState::Paused,
                        ilha_core::MediaControlCmd::Next => {
                            self.last_toast = Some("Próxima faixa".to_string());
                        }
                        ilha_core::MediaControlCmd::Previous => {
                            self.last_toast = Some("Faixa anterior".to_string());
                        }
                        ilha_core::MediaControlCmd::SeekMs(ms) => {
                            track.position_ms = *ms;
                        }
                    }
                }
            }
            UiAction::StageShelfFile { path } => {
                let name = std::path::Path::new(path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone());
                self.snapshot.shelf_items.insert(
                    0,
                    ShelfItemView {
                        id: format!("sh_{}", self.snapshot.shelf_items.len() + 1),
                        file_name: name.clone(),
                        file_path: path.clone(),
                        category: ShelfCategory::Other,
                        byte_size: 0,
                        image_dimensions: None,
                        staged_at_ms: 0,
                    },
                );
                self.lighthouse.retrigger();
                self.last_toast = Some(format!("Na bandeja: {name}"));
            }
            UiAction::RemoveShelfItem { id } => {
                self.snapshot.shelf_items.retain(|i| i.id != *id);
                self.pinned_shelf_ids.remove(id);
            }
            UiAction::PinShelfItem { id, pinned } => {
                if *pinned {
                    self.pinned_shelf_ids.insert(id.clone());
                } else {
                    self.pinned_shelf_ids.remove(id);
                }
            }
            UiAction::CopyClipboardItem { id } => {
                self.last_toast = Some(format!("Copiado item #{id}"));
            }
            UiAction::CopyShelfFiles { ids } => {
                self.last_toast = Some(format!("{} arquivo(s) no clipboard", ids.len()));
            }
            UiAction::CopyShelfPaths { ids } => {
                self.last_toast = Some(format!("{} @path(s) copiados", ids.len()));
            }
            UiAction::BundleShelfZip { ids } => {
                self.last_toast = Some(format!("Empacotando {} arquivo(s) em .zip…", ids.len()));
            }
            UiAction::ClearShelf => {
                let pinned = &self.pinned_shelf_ids;
                self.snapshot.shelf_items.retain(|i| pinned.contains(&i.id));
                self.last_toast = Some("Bandeja limpa (fixados mantidos)".to_string());
            }
            UiAction::TriggerCapture { mode } => {
                self.last_toast = Some(format!("Captura: {mode:?}"));
            }
            UiAction::RefreshGithub => {
                self.last_toast = Some("Atualizando GitHub…".to_string());
            }
            UiAction::FocusAgentWindow { session_id } => {
                self.last_toast = Some(format!("Focando janela ({session_id})"));
            }
            UiAction::PinClipboardItem { id, pinned } => {
                if let Some(item) = self.snapshot.clipboard_items.iter_mut().find(|i| i.id == *id) {
                    item.pinned = *pinned;
                }
            }
            UiAction::OpenUrl { url } => {
                self.last_toast = Some(format!("Abrindo {url}"));
            }
        }

        if let Some(sink) = &self.action_sink {
            sink(action);
        }
    }

    pub fn first_enabled_tab(&self) -> IslandTab {
        let m = &self.snapshot.enabled_modules;
        if m.agents {
            IslandTab::Agents
        } else if m.github {
            IslandTab::Github
        } else if m.clipboard {
            IslandTab::Clipboard
        } else if m.shelf {
            IslandTab::Shelf
        } else if m.media {
            IslandTab::Media
        } else if m.capture {
            IslandTab::Capture
        } else {
            IslandTab::Settings
        }
    }

    /// Rich realistic snapshot for demos, tests, and `--snap` headless previews.
    pub fn demo_snapshot(tab: IslandTab) -> IslandSnapshot {
        let mut snap = IslandSnapshot {
            active_tab: tab,
            expanded: tab != IslandTab::Collapsed,
            hidden_for_fullscreen: false,
            enabled_modules: ModulesConfig::default(),
            agents: vec![
                AgentSessionView {
                    session_id: "claude-pharos-1".into(),
                    kind: AgentKind::ClaudeCode,
                    agent_label: "Claude Code".into(),
                    status: AgentStatus::WaitingApproval,
                    workspace: "pharos".into(),
                    model: Some("claude-opus-4".into()),
                    tokens: 64_200,
                    input_tokens: 52_000,
                    output_tokens: 12_200,
                    context_pct: 68.0,
                    cost_usd: 0.42,
                    summary: "Aguardando aprovação para rodar git push --force".into(),
                    pending_permission: Some(PermissionPromptView {
                        request_id: "req-901".into(),
                        session_id: "claude-pharos-1".into(),
                        tool_name: "Bash".into(),
                        command_preview: "git push --force origin feat/pharos-ui".into(),
                        risk: RiskLevel::Critical,
                        reason: Some("Push forçado pode sobrescrever histórico remoto".into()),
                        requested_at_ms: 1_735_230_000_000,
                        timeout_secs: Some(120),
                    }),
                    updated_at_ms: 1_735_230_000_000,
                    pid: Some(14200),
                },
                AgentSessionView {
                    session_id: "agy-pharos-2".into(),
                    kind: AgentKind::Antigravity,
                    agent_label: "Antigravity".into(),
                    status: AgentStatus::Working,
                    workspace: "pharos".into(),
                    model: Some("gemini-neon".into()),
                    tokens: 38_450,
                    input_tokens: 31_200,
                    output_tokens: 7_250,
                    context_pct: 24.0,
                    cost_usd: 0.09,
                    summary: "Compilando crates/ilha-ui com Rune GPU".into(),
                    pending_permission: None,
                    updated_at_ms: 1_735_229_990_000,
                    pid: Some(14810),
                },
                AgentSessionView {
                    session_id: "codex-api-3".into(),
                    kind: AgentKind::Codex,
                    agent_label: "Codex".into(),
                    status: AgentStatus::Completed,
                    workspace: "api-gateway".into(),
                    model: Some("codex-1".into()),
                    tokens: 21_900,
                    input_tokens: 18_100,
                    output_tokens: 3_800,
                    context_pct: 14.0,
                    cost_usd: 0.06,
                    summary: "4 arquivos editados · 18/18 testes ok · 1m12s".into(),
                    pending_permission: None,
                    updated_at_ms: 1_735_229_950_000,
                    pid: None,
                },
            ],
            github: GithubSnapshot {
                authenticated_user: Some("dev".into()),
                is_online: true,
                local_repo: Some(RepoLocalStatus {
                    repo_path: r"C:\Users\user\IdeaProjects\ilha".into(),
                    repo_slug: Some("user/pharos".into()),
                    branch: "feat/pharos-ui".into(),
                    ahead: 2,
                    behind: 0,
                    staged_count: 1,
                    modified_count: 3,
                    untracked_count: 2,
                    last_commit_hash: Some("a4f8c21".into()),
                    last_commit_subject: Some("feat(shelf): add zip bundle and CF_HDROP".into()),
                }),
                open_prs: vec![
                    PullRequestView {
                        number: 42,
                        repo: "user/pharos".into(),
                        title: "feat: Pharos Dynamic Island in pure Rust + Rune".into(),
                        author: "dev".into(),
                        head_branch: "feat/pharos-ui".into(),
                        is_draft: false,
                        ci_state: CiState::Passing,
                        checks_passed: 6,
                        checks_failed: 0,
                        review_decision: Some("APPROVED".into()),
                        additions: 840,
                        deletions: 42,
                        url: "https://github.com/user/pharos/pull/42".into(),
                    },
                    PullRequestView {
                        number: 39,
                        repo: "user/pharos".into(),
                        title: "fix(agents): fail-open timeout handling in ilha-hook".into(),
                        author: "teammate".into(),
                        head_branch: "fix/hook-timeout".into(),
                        is_draft: false,
                        ci_state: CiState::Failing,
                        checks_passed: 4,
                        checks_failed: 1,
                        review_decision: Some("REVIEW_REQUIRED".into()),
                        additions: 112,
                        deletions: 19,
                        url: "https://github.com/user/pharos/pull/39".into(),
                    },
                ],
                review_requests_count: 1,
                unread_notifications: vec![GithubNotificationView {
                    id: "n1".into(),
                    repo: "user/pharos".into(),
                    title: "Review requested on #39".into(),
                    reason: "review_requested".into(),
                    updated_at: "2m atrás".into(),
                    url: Some("https://github.com/user/pharos/pull/39".into()),
                }],
                status_message: None,
                last_refreshed_ms: 1_735_230_000_000,
            },
            clipboard_items: vec![
                ClipboardItemView {
                    id: 101,
                    kind: ClipboardContentKind::Text,
                    preview_text: "cargo test --manifest-path crates/ilha-shelf/Cargo.toml".into(),
                    source_app: Some("WindowsTerminal.exe".into()),
                    pinned: true,
                    byte_size: 55,
                    image_dimensions: None,
                    created_at_ms: 1_735_229_900_000,
                    last_used_at_ms: 1_735_230_000_000,
                },
                ClipboardItemView {
                    id: 102,
                    kind: ClipboardContentKind::ImagePng,
                    preview_text: "Screenshot 1920×1080 · PNG".into(),
                    source_app: Some("pharos.exe".into()),
                    pinned: false,
                    byte_size: 384_120,
                    image_dimensions: Some((1920, 1080)),
                    created_at_ms: 1_735_229_800_000,
                    last_used_at_ms: 1_735_229_800_000,
                },
                ClipboardItemView {
                    id: 103,
                    kind: ClipboardContentKind::Text,
                    preview_text: "https://github.com/anomalyco/rune".into(),
                    source_app: Some("chrome.exe".into()),
                    pinned: false,
                    byte_size: 33,
                    image_dimensions: None,
                    created_at_ms: 1_735_229_700_000,
                    last_used_at_ms: 1_735_229_700_000,
                },
            ],
            clipboard_query: String::new(),
            shelf_items: vec![
                ShelfItemView {
                    id: "sh_1".into(),
                    file_name: "mockup-pharos.jxl".into(),
                    file_path: r"C:\Users\user\Desktop\mockup-pharos.jxl".into(),
                    category: ShelfCategory::Image,
                    byte_size: 184_320,
                    image_dimensions: Some((1440, 900)),
                    staged_at_ms: 1_735_229_900_000,
                },
                ShelfItemView {
                    id: "sh_2".into(),
                    file_name: "release-pack.zip".into(),
                    file_path: r"C:\Users\user\.ilha\shelf\items\sh_2\release-pack.zip".into(),
                    category: ShelfCategory::Archive,
                    byte_size: 2_450_000,
                    image_dimensions: None,
                    staged_at_ms: 1_735_229_850_000,
                },
                ShelfItemView {
                    id: "sh_3".into(),
                    file_name: "schema.rs".into(),
                    file_path: r"C:\Users\user\IdeaProjects\ilha\crates\ilha-core\src\domain.rs".into(),
                    category: ShelfCategory::Code,
                    byte_size: 12_400,
                    image_dimensions: None,
                    staged_at_ms: 1_735_229_800_000,
                },
            ],
            media: MediaSnapshot {
                track: Some(MediaTrackView {
                    title: "Midnight City".into(),
                    artist: "M83".into(),
                    album: "Hurry Up, We're Dreaming".into(),
                    source_app: "Spotify".into(),
                    playback: PlaybackState::Playing,
                    position_ms: 112_000,
                    duration_ms: 243_000,
                    accent_color: Some(ColorRgba::rgb(0xA8, 0x55, 0xF7)),
                }),
                previous_lyric: Some(LyricLineView {
                    timestamp_ms: 106_000,
                    original: "Waiting in a car".into(),
                    translated: Some("Esperando em um carro".into()),
                }),
                current_lyric: Some(LyricLineView {
                    timestamp_ms: 111_000,
                    original: "Waiting for a ride in the dark".into(),
                    translated: Some("Esperando uma carona no escuro".into()),
                }),
                next_lyric: Some(LyricLineView {
                    timestamp_ms: 117_000,
                    original: "The night city grows".into(),
                    translated: Some("A cidade noturna cresce".into()),
                }),
                lyric_line_progress: 0.45,
                all_lyrics: Vec::new(),
                translation_lang: "pt-BR".into(),
            },
            capture: CaptureSnapshot {
                is_recording_gif: false,
                recording_elapsed_ms: 0,
                last_ocr: Some(OcrResultView {
                    full_text: "test result: ok. 104 passed; 0 failed".into(),
                    line_count: 1,
                    language: Some("en-US".into()),
                    captured_at_ms: 1_735_229_900_000,
                }),
                last_capture_path: Some(r"C:\Users\user\Pictures\pharos-2026-12-26.png".into()),
            },
        };
        snap.normalize();
        snap
    }
}

/// Ordered list of all toggleable modules for the Settings tab.
pub const ALL_MODULES: [ModuleId; 6] = [
    ModuleId::Agents,
    ModuleId::Github,
    ModuleId::Clipboard,
    ModuleId::Shelf,
    ModuleId::Media,
    ModuleId::Capture,
];
