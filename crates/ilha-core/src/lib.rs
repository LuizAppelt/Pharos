//! `ilha-core` — Shared configuration, damped spring physics, adaptive color utilities,
//! and domain view/action types for **Ilha**, the pure-Rust Windows Dynamic Island.

pub mod config;
pub mod domain;
pub mod physics;

pub use config::{
    ConfigError, HotkeysConfig, IlhaConfig, IslandDimensions, ModuleId, ModulesConfig, ThemeConfig,
    ThemeMode,
};
pub use domain::{
    sort_sessions_by_urgency, AgentKind, AgentSessionView, AgentStatus, AnnotationOp, CaptureMode,
    CaptureRect, CaptureSnapshot, CiState, ClipboardContentKind, ClipboardItemView,
    GithubNotificationView, GithubSnapshot, IlhaModule, IslandSnapshot, IslandTab, LyricLineView,
    MascotMood, MediaControlCmd, MediaSnapshot, MediaTrackView, OcrResultView,
    PermissionPromptView, PlaybackState, PullRequestView, RepoLocalStatus, RiskLevel,
    ShelfCategory, ShelfItemView, UiAction,
};
pub use physics::{ColorRgba, Spring1D, Spring2D};
