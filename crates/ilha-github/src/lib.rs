//! `ilha-github` — Embedded GitHub & local Git workspace integration module for Ilha.
//!
//! Features:
//! - Non-blocking subprocess execution (`CommandRunner` + `ProcessCommandRunner`) using
//!   `CREATE_NO_WINDOW` (`0x08000000`) on Windows so background polling never flashes console windows.
//! - Local Git working tree inspection (`inspect_local_repo`) via `git status --porcelain=v2 --branch`.
//! - Embedded GitHub repository dashboard (`fetch_repo_dashboard`) & user inbox (`fetch_user_inbox`).
//! - Dynamic Island quick actions (`approve_pr`, `rerun_failed_checks`, `checkout_pr_locally`,
//!   and strict `https://github.com/...`-validated `open_in_browser`).
//! - Resilient auth/offline detection (`AuthStatus`), TTL caching (`TtlCache`), tracked workspaces
//!   registry (`WorkspaceRegistry`), and non-blocking background worker (`GithubPoller`).

pub mod actions;
pub mod error;
pub mod gh_api;
pub mod git_local;
pub mod models;
pub mod runner;
pub mod service;

pub use actions::{
    approve_pr, checkout_pr_locally, open_in_browser, open_in_browser_with_runner,
    rerun_failed_checks, validate_github_url,
};
pub use error::{is_offline_message, is_unauthenticated_message, GithubError, RunnerError};
pub use gh_api::{
    api_subject_url_to_web_url, check_auth_status, fetch_repo_dashboard, fetch_user_inbox,
    parse_auth_status_output, parse_notifications_json, parse_pr_list_json,
    parse_workflow_runs_json, GH_PR_JSON_FIELDS, GH_RUN_JSON_FIELDS,
};
pub use git_local::{
    inspect_local_repo, parse_github_repo_slug, parse_porcelain_v2_status, validate_repo_slug,
    ParsedPorcelainStatus,
};
pub use models::{
    AuthStatus, CiCheckState, CiRollup, GithubModuleSnapshot, LocalRepoStatus, NotificationItem,
    NotificationReason, PullRequestSummary, QuickActionOutcome, RepoDashboard, ReviewDecision,
    TrackSource, TrackedWorkspace, UserInbox, WorkflowRunSummary,
};
pub use runner::{
    CommandOutput, CommandRunner, CommandSpec, MockCommandRunner, ProcessCommandRunner,
    CREATE_NO_WINDOW, DEFAULT_COMMAND_TIMEOUT,
};
pub use service::{CacheConfig, GithubClient, GithubPoller, GithubService, TtlCache, WorkspaceRegistry};
