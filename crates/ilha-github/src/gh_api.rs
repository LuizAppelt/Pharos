use crate::actions::validate_github_url;
use crate::error::{
    classify_gh_failure, is_gh_program, is_offline_message, is_unauthenticated_message,
    GithubError, RunnerError,
};
use crate::git_local::validate_repo_slug;
use crate::models::{
    AuthStatus, CiCheckState, CiRollup, NotificationItem, NotificationReason, PullRequestSummary,
    RepoDashboard, ReviewDecision, UserInbox, WorkflowRunSummary,
};
use crate::runner::{CommandOutput, CommandRunner, CommandSpec};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// JSON field list passed to `gh pr list --json`.
pub const GH_PR_JSON_FIELDS: &str = "number,title,author,headRefName,baseRefName,isDraft,additions,deletions,reviewDecision,statusCheckRollup,url,updatedAt";

/// JSON field list passed to `gh run list --json`.
pub const GH_RUN_JSON_FIELDS: &str =
    "databaseId,workflowName,name,displayTitle,headBranch,status,conclusion,url,updatedAt";

/// Probes `gh auth status --json hosts --no-refresh` and returns a non-panicking [`AuthStatus`].
pub fn check_auth_status(runner: &dyn CommandRunner) -> AuthStatus {
    let spec = CommandSpec::new("gh", ["auth", "status", "--json", "hosts", "--no-refresh"]);
    match runner.run(&spec) {
        Ok(output) => parse_auth_status_output(&output),
        Err(RunnerError::ProgramNotFound { program }) if is_gh_program(&program) => {
            AuthStatus::GhMissing
        }
        Err(RunnerError::Timeout { .. }) => AuthStatus::Offline,
        Err(RunnerError::Io { message, .. }) if is_offline_message(&message) => AuthStatus::Offline,
        Err(_) => AuthStatus::Unauthenticated,
    }
}

#[derive(Debug, Deserialize)]
struct GhAuthHostsEnvelope {
    #[serde(default)]
    hosts: HashMap<String, Vec<GhAuthAccount>>,
}

#[derive(Debug, Deserialize)]
struct GhAuthAccount {
    #[serde(default)]
    state: String,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    login: String,
    #[serde(default)]
    error: Option<String>,
}

/// Parses `gh auth status` output (supporting both `--json hosts` and plain-text output).
pub fn parse_auth_status_output(output: &CommandOutput) -> AuthStatus {
    let trimmed_stdout = output.stdout.trim();

    if trimmed_stdout.starts_with('{') {
        if let Ok(parsed) = serde_json::from_str::<GhAuthHostsEnvelope>(trimmed_stdout) {
            if let Some(accounts) = parsed.hosts.get("github.com") {
                // Prefer active account on github.com; fall back to first entry.
                let candidate = accounts
                    .iter()
                    .find(|a| a.active)
                    .or_else(|| accounts.first());

                if let Some(acc) = candidate {
                    if acc.state.eq_ignore_ascii_case("success") && !acc.login.trim().is_empty() {
                        return AuthStatus::Authenticated {
                            login: acc.login.trim().to_string(),
                        };
                    }
                    if let Some(err_msg) = &acc.error {
                        if is_offline_message(err_msg) {
                            return AuthStatus::Offline;
                        }
                    }
                    if is_offline_message(&output.stderr) {
                        return AuthStatus::Offline;
                    }
                    return AuthStatus::Unauthenticated;
                }
            }
            if is_offline_message(&output.stderr) {
                return AuthStatus::Offline;
            }
            return AuthStatus::Unauthenticated;
        }
    }

    let combined = format!("{}\n{}", output.stdout, output.stderr);
    if is_offline_message(&combined) {
        return AuthStatus::Offline;
    }
    if is_unauthenticated_message(&combined) {
        return AuthStatus::Unauthenticated;
    }

    if output.is_success() {
        if let Some(login) = extract_plaintext_auth_login(&combined) {
            return AuthStatus::Authenticated { login };
        }
    }

    AuthStatus::Unauthenticated
}

fn extract_plaintext_auth_login(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        for marker in [
            "Logged in to github.com account ",
            "Logged in to github.com as ",
        ] {
            if let Some(idx) = trimmed.find(marker) {
                let after = &trimmed[idx + marker.len()..];
                let login = after
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
                if !login.is_empty() {
                    return Some(login.to_string());
                }
            }
        }
    }
    None
}

#[derive(Debug, Deserialize)]
struct RawGhPr {
    number: u64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    author: Option<RawGhAuthor>,
    #[serde(rename = "headRefName", default)]
    head_ref_name: String,
    #[serde(rename = "baseRefName", default)]
    base_ref_name: Option<String>,
    #[serde(rename = "isDraft", default)]
    is_draft: bool,
    #[serde(default)]
    additions: u64,
    #[serde(default)]
    deletions: u64,
    #[serde(rename = "reviewDecision", default)]
    review_decision: Option<String>,
    #[serde(rename = "statusCheckRollup", default)]
    status_check_rollup: Option<Vec<RawStatusCheckNode>>,
    #[serde(default)]
    url: String,
    #[serde(rename = "updatedAt", default)]
    updated_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawGhAuthor {
    #[serde(default)]
    login: String,
}

#[derive(Debug, Deserialize)]
struct RawStatusCheckNode {
    #[serde(rename = "__typename", default)]
    typename: Option<String>,
    /// Present on `CheckRun`.
    #[serde(default)]
    status: Option<String>,
    /// Present on `CheckRun`.
    #[serde(default)]
    conclusion: Option<String>,
    /// Present on `StatusContext`.
    #[serde(default)]
    state: Option<String>,
}

fn aggregate_ci_nodes(nodes: Option<&[RawStatusCheckNode]>) -> CiRollup {
    let Some(items) = nodes else {
        return CiRollup::default();
    };
    if items.is_empty() {
        return CiRollup::default();
    }

    let mut pass_count: u32 = 0;
    let mut fail_count: u32 = 0;
    let mut pending_count: u32 = 0;

    for node in items {
        let is_status_context = node
            .typename
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("StatusContext"))
            .unwrap_or(false)
            || (node.state.is_some() && node.status.is_none());

        if is_status_context {
            match node
                .state
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase()
                .as_str()
            {
                "SUCCESS" => pass_count = pass_count.saturating_add(1),
                "FAILURE" | "ERROR" => fail_count = fail_count.saturating_add(1),
                _ => pending_count = pending_count.saturating_add(1),
            }
        } else {
            let status_upper = node
                .status
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase();

            if !status_upper.is_empty() && status_upper != "COMPLETED" {
                pending_count = pending_count.saturating_add(1);
            } else {
                match node
                    .conclusion
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_uppercase()
                    .as_str()
                {
                    "SUCCESS" | "NEUTRAL" | "SKIPPED" => {
                        pass_count = pass_count.saturating_add(1);
                    }
                    "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
                    | "STARTUP_FAILURE" => {
                        fail_count = fail_count.saturating_add(1);
                    }
                    _ => {
                        pending_count = pending_count.saturating_add(1);
                    }
                }
            }
        }
    }

    let total_count = pass_count
        .saturating_add(fail_count)
        .saturating_add(pending_count);

    let state = if total_count == 0 {
        CiCheckState::None
    } else if fail_count > 0 {
        CiCheckState::Failing
    } else if pending_count > 0 {
        CiCheckState::Pending
    } else {
        CiCheckState::Passing
    };

    CiRollup {
        state,
        pass_count,
        fail_count,
        pending_count,
        total_count,
    }
}

/// Parses `gh pr list --json ...` JSON output into [`PullRequestSummary`] items.
pub fn parse_pr_list_json(
    repo: &str,
    raw_json: &str,
    authored_by_me: bool,
    review_requested_from_me: bool,
) -> Result<Vec<PullRequestSummary>, GithubError> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let raw_prs: Vec<RawGhPr> =
        serde_json::from_str(trimmed).map_err(|err| GithubError::ParseError {
            context: format!("gh pr list JSON for {repo}"),
            message: err.to_string(),
        })?;

    let summaries = raw_prs
        .into_iter()
        .map(|pr| {
            let author_login = pr
                .author
                .map(|a| a.login)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "ghost".to_string());
            let ci = aggregate_ci_nodes(pr.status_check_rollup.as_deref());
            let review_decision = ReviewDecision::from_gh_str(pr.review_decision.as_deref());
            let url = if pr.url.trim().is_empty() {
                format!("https://github.com/{repo}/pull/{}", pr.number)
            } else {
                pr.url
            };

            PullRequestSummary {
                repo: repo.to_string(),
                number: pr.number,
                title: pr.title,
                author: author_login,
                head_branch: pr.head_ref_name,
                base_branch: pr.base_ref_name.filter(|s| !s.trim().is_empty()),
                is_draft: pr.is_draft,
                additions: pr.additions,
                deletions: pr.deletions,
                review_decision,
                ci,
                url,
                updated_at: pr.updated_at.filter(|s| !s.trim().is_empty()),
                authored_by_me,
                review_requested_from_me,
            }
        })
        .collect();

    Ok(summaries)
}

#[derive(Debug, Deserialize)]
struct RawGhRun {
    #[serde(rename = "databaseId")]
    database_id: u64,
    #[serde(rename = "workflowName", default)]
    workflow_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "displayTitle", default)]
    display_title: Option<String>,
    #[serde(rename = "headBranch", default)]
    head_branch: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    url: String,
    #[serde(rename = "updatedAt", default)]
    updated_at: Option<String>,
}

/// Parses `gh run list --json ...` JSON output into [`WorkflowRunSummary`] items.
pub fn parse_workflow_runs_json(raw_json: &str) -> Result<Vec<WorkflowRunSummary>, GithubError> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let raw_runs: Vec<RawGhRun> =
        serde_json::from_str(trimmed).map_err(|err| GithubError::ParseError {
            context: "gh run list JSON".to_string(),
            message: err.to_string(),
        })?;

    let runs = raw_runs
        .into_iter()
        .map(|run| {
            let display_title = run
                .display_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| run.name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                .unwrap_or("Workflow Run")
                .to_string();

            let workflow_name = run
                .workflow_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| run.name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                .unwrap_or(display_title.as_str())
                .to_string();

            let conclusion = run
                .conclusion
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty());

            WorkflowRunSummary {
                run_id: run.database_id,
                workflow_name,
                display_title,
                branch: run.head_branch,
                status: run.status,
                conclusion,
                url: run.url,
                updated_at: run.updated_at.filter(|s| !s.trim().is_empty()),
            }
        })
        .collect();

    Ok(runs)
}

/// Fetches the embedded GitHub dashboard for a specific `owner/repo` slug:
/// - Open PRs authored by `@me` and open PRs requesting review from `@me` (deduplicated)
/// - Recent GitHub Actions workflow runs
pub fn fetch_repo_dashboard(
    runner: &dyn CommandRunner,
    repo_slug: &str,
) -> Result<RepoDashboard, GithubError> {
    let repo = validate_repo_slug(repo_slug)?;

    let authored_out = runner.run(&CommandSpec::new(
        "gh",
        [
            "pr",
            "list",
            "-R",
            repo.as_str(),
            "--state",
            "open",
            "--author",
            "@me",
            "--limit",
            "25",
            "--json",
            GH_PR_JSON_FIELDS,
        ],
    ))?;
    if !authored_out.is_success() {
        return Err(classify_gh_failure(
            authored_out.exit_code,
            &authored_out.stdout,
            &authored_out.stderr,
        ));
    }

    let review_req_out = runner.run(&CommandSpec::new(
        "gh",
        [
            "pr",
            "list",
            "-R",
            repo.as_str(),
            "--state",
            "open",
            "--search",
            "review-requested:@me",
            "--limit",
            "25",
            "--json",
            GH_PR_JSON_FIELDS,
        ],
    ))?;
    if !review_req_out.is_success() {
        return Err(classify_gh_failure(
            review_req_out.exit_code,
            &review_req_out.stdout,
            &review_req_out.stderr,
        ));
    }

    let runs_out = runner.run(&CommandSpec::new(
        "gh",
        [
            "run",
            "list",
            "-R",
            repo.as_str(),
            "--limit",
            "15",
            "--json",
            GH_RUN_JSON_FIELDS,
        ],
    ))?;
    if !runs_out.is_success() {
        return Err(classify_gh_failure(
            runs_out.exit_code,
            &runs_out.stdout,
            &runs_out.stderr,
        ));
    }

    let authored_prs = parse_pr_list_json(&repo, &authored_out.stdout, true, false)?;
    let review_prs = parse_pr_list_json(&repo, &review_req_out.stdout, false, true)?;

    // Merge & deduplicate by PR number, ordering review-requested PRs first, then descending PR number.
    let mut by_number: BTreeMap<u64, PullRequestSummary> = BTreeMap::new();
    for pr in authored_prs.into_iter().chain(review_prs) {
        if let Some(existing) = by_number.get_mut(&pr.number) {
            existing.authored_by_me |= pr.authored_by_me;
            existing.review_requested_from_me |= pr.review_requested_from_me;
        } else {
            by_number.insert(pr.number, pr);
        }
    }

    let mut pull_requests: Vec<PullRequestSummary> = by_number.into_values().collect();
    pull_requests.sort_by(|a, b| {
        b.review_requested_from_me
            .cmp(&a.review_requested_from_me)
            .then_with(|| b.number.cmp(&a.number))
    });

    let workflow_runs = parse_workflow_runs_json(&runs_out.stdout)?;

    Ok(RepoDashboard {
        repo,
        pull_requests,
        workflow_runs,
        fetched_at_ms: now_epoch_ms(),
    })
}

#[derive(Debug, Deserialize)]
struct RawGhNotification {
    #[serde(default)]
    id: String,
    #[serde(default = "default_true")]
    unread: bool,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    subject: Option<RawNotificationSubject>,
    #[serde(default)]
    repository: Option<RawNotificationRepo>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct RawNotificationSubject {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(rename = "type", default)]
    subject_type: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawNotificationRepo {
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    html_url: Option<String>,
}

/// Converts a GitHub REST API `subject.url` (e.g. `https://api.github.com/repos/o/r/pulls/42`)
/// into a safe `https://github.com/...` web URL suitable for `open_in_browser`.
pub fn api_subject_url_to_web_url(
    subject_url: Option<&str>,
    repo_full_name: &str,
    repo_html_url: Option<&str>,
) -> Option<String> {
    if let Some(api_url) = subject_url {
        if let Some(rest) = api_url.strip_prefix("https://api.github.com/repos/") {
            let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
            if parts.len() >= 4 {
                let owner = parts[0];
                let repo = parts[1];
                let resource = parts[2];
                let id = parts[3];
                let candidate = match resource {
                    "pulls" => Some(format!("https://github.com/{owner}/{repo}/pull/{id}")),
                    "issues" => Some(format!("https://github.com/{owner}/{repo}/issues/{id}")),
                    "commits" => Some(format!("https://github.com/{owner}/{repo}/commit/{id}")),
                    "discussions" => {
                        Some(format!("https://github.com/{owner}/{repo}/discussions/{id}"))
                    }
                    "releases" => Some(format!("https://github.com/{owner}/{repo}/releases")),
                    _ => None,
                };
                if let Some(url) = candidate {
                    if let Ok(valid) = validate_github_url(&url) {
                        return Some(valid);
                    }
                }
            }
        }
    }

    if let Some(html) = repo_html_url {
        if let Ok(valid) = validate_github_url(html) {
            return Some(valid);
        }
    }

    if validate_repo_slug(repo_full_name).is_ok() {
        let fallback = format!("https://github.com/{repo_full_name}");
        if let Ok(valid) = validate_github_url(&fallback) {
            return Some(valid);
        }
    }

    None
}

/// Safely parses `gh api notifications` JSON into unread [`NotificationItem`] entries.
pub fn parse_notifications_json(raw_json: &str) -> Result<Vec<NotificationItem>, GithubError> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let raw_items: Vec<RawGhNotification> =
        serde_json::from_str(trimmed).map_err(|err| GithubError::ParseError {
            context: "gh api notifications JSON".to_string(),
            message: err.to_string(),
        })?;

    let mut out = Vec::with_capacity(raw_items.len());
    for item in raw_items {
        if !item.unread {
            continue;
        }
        let subject = item.subject.unwrap_or(RawNotificationSubject {
            title: String::new(),
            url: None,
            subject_type: None,
        });
        let repo_obj = item.repository.unwrap_or(RawNotificationRepo {
            full_name: String::new(),
            html_url: None,
        });

        let web_url = api_subject_url_to_web_url(
            subject.url.as_deref(),
            &repo_obj.full_name,
            repo_obj.html_url.as_deref(),
        );
        let reason_raw = item.reason.trim().to_string();
        let reason = NotificationReason::from_raw(&reason_raw);

        out.push(NotificationItem {
            id: item.id,
            title: subject.title,
            reason,
            reason_raw,
            subject_type: subject.subject_type.filter(|s| !s.trim().is_empty()),
            repo: repo_obj.full_name,
            updated_at: item.updated_at,
            web_url,
        });
    }

    Ok(out)
}

/// Fetches unread GitHub notifications & mentions (`gh api notifications`).
pub fn fetch_user_inbox(runner: &dyn CommandRunner) -> Result<UserInbox, GithubError> {
    let out = runner.run(&CommandSpec::new("gh", ["api", "notifications"]))?;
    if !out.is_success() {
        return Err(classify_gh_failure(out.exit_code, &out.stdout, &out.stderr));
    }

    let notifications = parse_notifications_json(&out.stdout)?;
    let unread_count = notifications.len();
    let review_requested_count = notifications
        .iter()
        .filter(|n| n.reason == NotificationReason::ReviewRequested)
        .count();
    let mention_count = notifications
        .iter()
        .filter(|n| {
            matches!(
                n.reason,
                NotificationReason::Mention | NotificationReason::TeamMention
            )
        })
        .count();
    let ci_activity_count = notifications
        .iter()
        .filter(|n| n.reason == NotificationReason::CiActivity)
        .count();

    Ok(UserInbox {
        notifications,
        unread_count,
        review_requested_count,
        mention_count,
        ci_activity_count,
        fetched_at_ms: now_epoch_ms(),
    })
}
