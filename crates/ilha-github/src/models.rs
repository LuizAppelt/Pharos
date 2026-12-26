use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Authentication and connectivity state for the `gh` CLI integration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AuthStatus {
    /// Authenticated with `github.com` as `login`.
    Authenticated { login: String },
    /// `gh` is installed, but no valid active session is configured.
    #[default]
    Unauthenticated,
    /// `gh` CLI executable is missing from `PATH`.
    GhMissing,
    /// Network or `api.github.com` is currently unreachable.
    Offline,
}

impl AuthStatus {
    pub fn is_authenticated(&self) -> bool {
        matches!(self, Self::Authenticated { .. })
    }

    pub fn login(&self) -> Option<&str> {
        match self {
            Self::Authenticated { login } => Some(login.as_str()),
            _ => None,
        }
    }
}

/// Snapshot of a local Git working tree inspected via `git`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalRepoStatus {
    /// Canonical or top-level working tree directory (`git rev-parse --show-toplevel`).
    pub git_root: PathBuf,
    /// Current branch name (or `"(detached)"` when HEAD is detached).
    pub branch: String,
    /// Whether HEAD is currently detached.
    pub is_detached: bool,
    /// Configured upstream tracking branch (e.g. `"origin/main"`), if any.
    pub upstream: Option<String>,
    /// Number of commits local branch is ahead of upstream.
    pub ahead: u32,
    /// Number of commits local branch is behind upstream.
    pub behind: u32,
    /// Number of files with staged index changes.
    pub staged_count: u32,
    /// Number of tracked files with unstaged working-tree modifications or merge conflicts.
    pub modified_count: u32,
    /// Number of untracked files.
    pub untracked_count: u32,
    /// Number of unmerged/conflicted entries.
    pub conflicted_count: u32,
    /// Full 40-character SHA-1 / SHA-256 of `HEAD`, if repository has at least one commit.
    pub latest_commit_hash: Option<String>,
    /// Abbreviated 7-character commit hash of `HEAD`, if available.
    pub latest_commit_short_hash: Option<String>,
    /// Single-line subject of the latest commit on `HEAD`, if available.
    pub latest_commit_subject: Option<String>,
    /// Raw `remote.origin.url` configured in Git, if present.
    pub remote_url: Option<String>,
    /// Parsed GitHub `owner/repo` slug if `remote.origin.url` points to GitHub.
    pub repo_slug: Option<String>,
}

impl LocalRepoStatus {
    /// Returns `true` when there are no staged, modified, untracked, or conflicted files.
    pub fn is_clean(&self) -> bool {
        self.staged_count == 0
            && self.modified_count == 0
            && self.untracked_count == 0
            && self.conflicted_count == 0
    }

    /// Total count of staged + modified + untracked observations.
    pub fn total_dirty_count(&self) -> u32 {
        self.staged_count
            .saturating_add(self.modified_count)
            .saturating_add(self.untracked_count)
    }
}

/// Review decision reported by GitHub for a Pull Request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
    #[default]
    None,
}

impl ReviewDecision {
    pub fn from_gh_str(raw: Option<&str>) -> Self {
        match raw.unwrap_or("").trim().to_ascii_uppercase().as_str() {
            "APPROVED" => Self::Approved,
            "CHANGES_REQUESTED" => Self::ChangesRequested,
            "REVIEW_REQUIRED" => Self::ReviewRequired,
            _ => Self::None,
        }
    }
}

/// Aggregated CI / GitHub Actions check status for a Pull Request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CiCheckState {
    Passing,
    Failing,
    Pending,
    #[default]
    None,
}

/// Rollup of individual check runs and commit status contexts on a Pull Request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CiRollup {
    pub state: CiCheckState,
    pub pass_count: u32,
    pub fail_count: u32,
    pub pending_count: u32,
    pub total_count: u32,
}

/// Summary of an open GitHub Pull Request for display in the Dynamic Island.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestSummary {
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    pub head_branch: String,
    pub base_branch: Option<String>,
    pub is_draft: bool,
    pub additions: u64,
    pub deletions: u64,
    pub review_decision: ReviewDecision,
    pub ci: CiRollup,
    pub url: String,
    pub updated_at: Option<String>,
    pub authored_by_me: bool,
    pub review_requested_from_me: bool,
}

/// Summary of a recent GitHub Actions workflow run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowRunSummary {
    pub run_id: u64,
    pub workflow_name: String,
    pub display_title: String,
    pub branch: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub url: String,
    pub updated_at: Option<String>,
}

impl WorkflowRunSummary {
    /// Returns `true` when the workflow run completed with a failure conclusion
    /// eligible for `rerun_failed_checks`.
    pub fn is_failed(&self) -> bool {
        matches!(
            self.conclusion
                .as_deref()
                .map(|c| c.to_ascii_lowercase())
                .as_deref(),
            Some("failure" | "timed_out" | "startup_failure" | "action_required")
        )
    }

    /// Returns `true` when the workflow run is queued, waiting, or in progress.
    pub fn is_in_progress(&self) -> bool {
        !self.status.eq_ignore_ascii_case("completed")
    }
}

/// Repository-scoped GitHub dashboard data (`fetch_repo_dashboard(repo_slug)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RepoDashboard {
    pub repo: String,
    pub pull_requests: Vec<PullRequestSummary>,
    pub workflow_runs: Vec<WorkflowRunSummary>,
    pub fetched_at_ms: u64,
}

/// Parsed reason for a GitHub notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationReason {
    ReviewRequested,
    Mention,
    TeamMention,
    CiActivity,
    Author,
    Assign,
    Comment,
    StateChange,
    Subscribed,
    ApprovalRequested,
    Other(String),
}

impl NotificationReason {
    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "review_requested" => Self::ReviewRequested,
            "mention" => Self::Mention,
            "team_mention" => Self::TeamMention,
            "ci_activity" => Self::CiActivity,
            "author" => Self::Author,
            "assign" => Self::Assign,
            "comment" => Self::Comment,
            "state_change" => Self::StateChange,
            "subscribed" => Self::Subscribed,
            "approval_requested" => Self::ApprovalRequested,
            other => Self::Other(other.to_string()),
        }
    }
}

/// Single unread GitHub notification item (`gh api notifications`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationItem {
    pub id: String,
    pub title: String,
    pub reason: NotificationReason,
    pub reason_raw: String,
    pub subject_type: Option<String>,
    pub repo: String,
    pub updated_at: String,
    pub web_url: Option<String>,
}

/// User-wide unread notifications & mentions inbox (`fetch_user_inbox()`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UserInbox {
    pub notifications: Vec<NotificationItem>,
    pub unread_count: usize,
    pub review_requested_count: usize,
    pub mention_count: usize,
    pub ci_activity_count: usize,
    pub fetched_at_ms: u64,
}

/// How a workspace or repository came to be tracked by Ilha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackSource {
    /// Automatically discovered from an active AI coding agent session.
    AgentSession,
    /// Explicitly pinned by the user.
    UserPinned,
    /// Both pinned by the user and currently active in an AI agent session.
    Both,
}

/// Entry in the tracked workspaces & repositories registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedWorkspace {
    pub local_path: Option<PathBuf>,
    pub repo_slug: Option<String>,
    pub source: TrackSource,
}

/// Outcome of an asynchronous quick action executed by [`crate::service::GithubPoller`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickActionOutcome {
    pub action: String,
    pub success: bool,
    pub message: String,
}

/// Complete, UI-ready non-blocking snapshot of all GitHub & local Git state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GithubModuleSnapshot {
    pub auth_status: AuthStatus,
    pub tracked_workspaces: Vec<TrackedWorkspace>,
    pub local_repos: Vec<LocalRepoStatus>,
    pub repo_dashboards: Vec<RepoDashboard>,
    pub inbox: UserInbox,
    pub using_stale_cache: bool,
    pub last_error: Option<String>,
    pub updated_at_ms: u64,
}
