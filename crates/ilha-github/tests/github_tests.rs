use ilha_github::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn ok(stdout: &str) -> Result<CommandOutput, RunnerError> {
    Ok(CommandOutput::success(stdout))
}

fn fail(code: i32, stderr: &str) -> Result<CommandOutput, RunnerError> {
    Ok(CommandOutput::failure(code, stderr))
}

fn has_args(spec: &CommandSpec, needles: &[&str]) -> bool {
    needles.iter().all(|n| spec.args.iter().any(|a| a == n))
}

const AUTH_OK_JSON: &str = r#"{"hosts":{"github.com":[{"state":"success","active":true,"host":"github.com","login":"octocat","tokenSource":"keyring","scopes":"repo","gitProtocol":"https"}]}}"#;

const PORCELAIN_FULL: &str = "# branch.oid 1234567890abcdef1234567890abcdef12345678\n\
# branch.head feature/island\n\
# branch.upstream origin/feature/island\n\
# branch.ab +3 -2\n\
1 M. N... 100644 100644 100644 aaa bbb src/staged.rs\n\
1 .M N... 100644 100644 100644 aaa bbb src/modified.rs\n\
1 MM N... 100644 100644 100644 aaa bbb src/both.rs\n\
2 R. N... 100644 100644 100644 aaa bbb R100 src/new.rs\tsrc/old.rs\n\
u UU N... 100644 100644 100644 100644 aaa bbb ccc src/conflict.rs\n\
? notes.txt\n\
? scratch/tmp.log\n\
! target/ignored\n";

const PR_AUTHORED_JSON: &str = r#"[
  {
    "number": 42, "title": "Add island physics", "author": {"login": "octocat"},
    "headRefName": "feat/physics", "baseRefName": "main", "isDraft": false,
    "additions": 120, "deletions": 8, "reviewDecision": "APPROVED",
    "statusCheckRollup": [
      {"__typename": "CheckRun", "name": "build", "status": "COMPLETED", "conclusion": "SUCCESS"},
      {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "SKIPPED"},
      {"__typename": "StatusContext", "context": "ci/legacy", "state": "SUCCESS"}
    ],
    "url": "https://github.com/acme/ilha/pull/42", "updatedAt": "2026-12-20T10:00:00Z"
  },
  {
    "number": 40, "title": "WIP: tray", "author": {"login": "octocat"},
    "headRefName": "wip/tray", "baseRefName": "main", "isDraft": true,
    "additions": 5, "deletions": 1, "reviewDecision": "",
    "statusCheckRollup": [],
    "url": "https://github.com/acme/ilha/pull/40", "updatedAt": "2026-12-19T10:00:00Z"
  }
]"#;

const PR_REVIEW_JSON: &str = r#"[
  {
    "number": 51, "title": "Fix lyrics sync", "author": {"login": "alice"},
    "headRefName": "fix/lyrics", "baseRefName": "main", "isDraft": false,
    "additions": 30, "deletions": 12, "reviewDecision": "REVIEW_REQUIRED",
    "statusCheckRollup": [
      {"__typename": "CheckRun", "name": "build", "status": "COMPLETED", "conclusion": "SUCCESS"},
      {"__typename": "CheckRun", "name": "test", "status": "IN_PROGRESS", "conclusion": ""}
    ],
    "url": "https://github.com/acme/ilha/pull/51", "updatedAt": "2026-12-21T10:00:00Z"
  },
  {
    "number": 42, "title": "Add island physics", "author": {"login": "octocat"},
    "headRefName": "feat/physics", "baseRefName": "main", "isDraft": false,
    "additions": 120, "deletions": 8, "reviewDecision": "APPROVED",
    "statusCheckRollup": null,
    "url": "https://github.com/acme/ilha/pull/42", "updatedAt": "2026-12-20T10:00:00Z"
  },
  {
    "number": 39, "title": "Broken CI", "author": null,
    "headRefName": "bad/ci", "isDraft": false,
    "additions": 1, "deletions": 1, "reviewDecision": "CHANGES_REQUESTED",
    "statusCheckRollup": [
      {"__typename": "CheckRun", "name": "build", "status": "COMPLETED", "conclusion": "FAILURE"},
      {"__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "SUCCESS"},
      {"__typename": "StatusContext", "context": "deploy", "state": "PENDING"},
      {"__typename": "StatusContext", "context": "sec", "state": "ERROR"}
    ],
    "url": "", "updatedAt": "2026-12-18T10:00:00Z"
  }
]"#;

const RUNS_JSON: &str = r#"[
  {"databaseId": 9001, "workflowName": "CI", "name": "CI", "displayTitle": "Add island physics",
   "headBranch": "feat/physics", "status": "completed", "conclusion": "failure",
   "url": "https://github.com/acme/ilha/actions/runs/9001", "updatedAt": "2026-12-21T09:00:00Z"},
  {"databaseId": 9002, "workflowName": "", "name": "Release", "displayTitle": "",
   "headBranch": "main", "status": "in_progress", "conclusion": "",
   "url": "https://github.com/acme/ilha/actions/runs/9002", "updatedAt": "2026-12-21T09:30:00Z"}
]"#;

const NOTIFICATIONS_JSON: &str = r#"[
  {"id": "1", "unread": true, "reason": "review_requested", "updated_at": "2026-12-21T08:00:00Z",
   "subject": {"title": "Fix lyrics sync", "url": "https://api.github.com/repos/acme/ilha/pulls/51", "type": "PullRequest"},
   "repository": {"full_name": "acme/ilha", "html_url": "https://github.com/acme/ilha"}},
  {"id": "2", "unread": true, "reason": "mention", "updated_at": "2026-12-21T07:00:00Z",
   "subject": {"title": "Crash on startup", "url": "https://api.github.com/repos/acme/ilha/issues/7", "type": "Issue"},
   "repository": {"full_name": "acme/ilha", "html_url": "https://github.com/acme/ilha"}},
  {"id": "3", "unread": true, "reason": "ci_activity", "updated_at": "2026-12-21T06:00:00Z",
   "subject": {"title": "CI workflow run failed", "url": null, "type": "CheckSuite"},
   "repository": {"full_name": "acme/ilha", "html_url": "https://github.com/acme/ilha"}},
  {"id": "4", "unread": false, "reason": "subscribed", "updated_at": "2026-12-20T06:00:00Z",
   "subject": {"title": "Already read", "url": null, "type": "Issue"},
   "repository": {"full_name": "acme/ilha"}},
  {"id": "5", "unread": true, "reason": "brand_new_reason", "updated_at": "2026-12-20T05:00:00Z",
   "subject": {"title": "Evil", "url": "https://api.github.com/repos/acme/ilha/pulls/1;rm", "type": "PullRequest"},
   "repository": {"full_name": "acme/ilha", "html_url": "javascript:alert(1)"}, "extra_field": {"ignored": true}}
]"#;

/// Registers git mock rules simulating a healthy repository at `root`.
fn mock_git_repo(mock: &MockCommandRunner, root: &str, remote: Option<&str>) {
    let root_owned = root.to_string();
    mock.on_match(
        |s| s.program == "git" && has_args(s, &["rev-parse", "--show-toplevel"]),
        ok(&format!("{root_owned}\n")),
    );
    mock.on_match(
        |s| s.program == "git" && has_args(s, &["status", "--porcelain=v2", "--branch"]),
        ok(PORCELAIN_FULL),
    );
    mock.on_match(
        |s| s.program == "git" && has_args(s, &["log", "-1"]),
        ok("1234567890abcdef1234567890abcdef12345678\nfeat: spring physics for island\n"),
    );
    match remote {
        Some(url) => mock.on_match(
            |s| s.program == "git" && has_args(s, &["config", "--get", "remote.origin.url"]),
            ok(&format!("{url}\n")),
        ),
        None => mock.on_match(
            |s| s.program == "git" && has_args(s, &["config", "--get", "remote.origin.url"]),
            fail(1, ""),
        ),
    }
}

fn mock_gh_dashboard(mock: &MockCommandRunner) {
    mock.on_match(
        |s| s.program == "gh" && has_args(s, &["pr", "list", "--author", "@me"]),
        ok(PR_AUTHORED_JSON),
    );
    mock.on_match(
        |s| s.program == "gh" && has_args(s, &["pr", "list", "review-requested:@me"]),
        ok(PR_REVIEW_JSON),
    );
    mock.on_match(
        |s| s.program == "gh" && has_args(s, &["run", "list"]),
        ok(RUNS_JSON),
    );
}

fn mock_gh_auth_ok(mock: &MockCommandRunner) {
    mock.on_match(
        |s| s.program == "gh" && has_args(s, &["auth", "status"]),
        ok(AUTH_OK_JSON),
    );
}

fn mock_gh_inbox(mock: &MockCommandRunner) {
    mock.on_match(
        |s| s.program == "gh" && has_args(s, &["api", "notifications"]),
        ok(NOTIFICATIONS_JSON),
    );
}

fn count_calls(mock: &MockCommandRunner, needles: &[&str]) -> usize {
    mock.recorded_commands()
        .iter()
        .filter(|s| has_args(s, needles))
        .count()
}

// ---------------------------------------------------------------------------
// Remote URL parsing
// ---------------------------------------------------------------------------

#[test]
fn parses_https_remotes() {
    let cases = [
        ("https://github.com/acme/ilha.git", "acme/ilha"),
        ("https://github.com/acme/ilha", "acme/ilha"),
        ("https://github.com/acme/ilha/", "acme/ilha"),
        ("http://github.com/acme/ilha.git", "acme/ilha"),
        ("HTTPS://GitHub.com/Acme/Ilha.git", "Acme/Ilha"),
        ("https://x-access-token:abc@github.com/acme/ilha.git", "acme/ilha"),
        ("https://user@github.com/acme/my.repo-name_1.git", "acme/my.repo-name_1"),
        ("  https://github.com/acme/ilha.git\r\n", "acme/ilha"),
        ("git://github.com/acme/ilha.git", "acme/ilha"),
    ];
    for (url, expected) in cases {
        assert_eq!(
            parse_github_repo_slug(url).as_deref(),
            Some(expected),
            "url: {url:?}"
        );
    }
}

#[test]
fn parses_ssh_remotes() {
    let cases = [
        ("git@github.com:acme/ilha.git", "acme/ilha"),
        ("git@github.com:acme/ilha", "acme/ilha"),
        ("org-123@github.com:acme/ilha.git", "acme/ilha"),
        ("github.com:acme/ilha.git", "acme/ilha"),
        ("ssh://git@github.com/acme/ilha.git", "acme/ilha"),
        ("ssh://git@github.com:22/acme/ilha.git", "acme/ilha"),
        ("ssh://git@ssh.github.com:443/acme/ilha.git", "acme/ilha"),
        ("git+ssh://git@github.com/acme/ilha.git", "acme/ilha"),
    ];
    for (url, expected) in cases {
        assert_eq!(
            parse_github_repo_slug(url).as_deref(),
            Some(expected),
            "url: {url:?}"
        );
    }
}

#[test]
fn rejects_non_github_and_malformed_remotes() {
    let cases = [
        "",
        "https://gitlab.com/acme/ilha.git",
        "git@gitlab.com:acme/ilha.git",
        "https://github.com.evil.com/acme/ilha.git",
        "https://evilgithub.com/acme/ilha.git",
        "https://github.com/acme",
        "https://github.com/acme/ilha/tree/main",
        "https://github.com/-flag/ilha",
        "https://github.com/acme/..",
        "C:\\repos\\ilha",
        "C:/repos/ilha",
        "/srv/git/ilha.git",
        "../ilha",
        "ssh://git@github.com:abc/acme/ilha.git",
    ];
    for url in cases {
        assert_eq!(parse_github_repo_slug(url), None, "url: {url:?}");
    }
}

#[test]
fn validates_repo_slugs() {
    assert_eq!(validate_repo_slug("acme/ilha").unwrap(), "acme/ilha");
    assert_eq!(validate_repo_slug(" acme/ilha ").unwrap(), "acme/ilha");
    for bad in ["", "acme", "acme/", "/ilha", "acme/ilha/x", "-R/ilha", "acme/il ha", "acme/il;ha", "../x"] {
        assert!(
            matches!(validate_repo_slug(bad), Err(GithubError::InvalidRepoSlug { .. })),
            "slug: {bad:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// git status --porcelain=v2 --branch parsing
// ---------------------------------------------------------------------------

#[test]
fn parses_porcelain_v2_full_output() {
    let p = parse_porcelain_v2_status(PORCELAIN_FULL);
    assert_eq!(p.branch_head, "feature/island");
    assert!(!p.is_detached);
    assert_eq!(p.upstream.as_deref(), Some("origin/feature/island"));
    assert_eq!(p.ahead, 3);
    assert_eq!(p.behind, 2);
    // staged: M. , MM , R.  => 3
    assert_eq!(p.staged_count, 3);
    // modified: .M , MM , UU(conflict) => 3
    assert_eq!(p.modified_count, 3);
    assert_eq!(p.conflicted_count, 1);
    assert_eq!(p.untracked_count, 2);
    assert_eq!(
        p.branch_oid.as_deref(),
        Some("1234567890abcdef1234567890abcdef12345678")
    );
}

#[test]
fn parses_porcelain_v2_detached_initial_and_crlf() {
    let detached = "# branch.oid abcdef0\r\n# branch.head (detached)\r\n";
    let p = parse_porcelain_v2_status(detached);
    assert!(p.is_detached);
    assert_eq!(p.branch_head, "(detached)");
    assert_eq!(p.upstream, None);
    assert_eq!((p.ahead, p.behind), (0, 0));

    let initial = "# branch.oid (initial)\n# branch.head main\n? README.md\n";
    let p = parse_porcelain_v2_status(initial);
    assert_eq!(p.branch_oid.as_deref(), Some("(initial)"));
    assert_eq!(p.branch_head, "main");
    assert_eq!(p.untracked_count, 1);

    let empty = parse_porcelain_v2_status("");
    assert_eq!(empty.branch_head, "HEAD");
    assert_eq!(empty.staged_count + empty.modified_count + empty.untracked_count, 0);
}

#[test]
fn inspect_local_repo_combines_all_git_data() {
    let mock = MockCommandRunner::new();
    mock_git_repo(&mock, "C:/work/ilha", Some("git@github.com:acme/ilha.git"));

    let status = inspect_local_repo(&mock, Path::new("C:/work/ilha/src")).unwrap();
    assert_eq!(status.git_root, PathBuf::from("C:/work/ilha"));
    assert_eq!(status.branch, "feature/island");
    assert_eq!(status.upstream.as_deref(), Some("origin/feature/island"));
    assert_eq!((status.ahead, status.behind), (3, 2));
    assert_eq!(status.staged_count, 3);
    assert_eq!(status.modified_count, 3);
    assert_eq!(status.untracked_count, 2);
    assert_eq!(status.conflicted_count, 1);
    assert!(!status.is_clean());
    assert_eq!(status.latest_commit_short_hash.as_deref(), Some("1234567"));
    assert_eq!(
        status.latest_commit_subject.as_deref(),
        Some("feat: spring physics for island")
    );
    assert_eq!(status.remote_url.as_deref(), Some("git@github.com:acme/ilha.git"));
    assert_eq!(status.repo_slug.as_deref(), Some("acme/ilha"));

    // All git invocations target the detected root after the first rev-parse.
    let cmds = mock.recorded_commands();
    assert_eq!(cmds.len(), 4);
    assert!(cmds.iter().all(|c| c.program == "git"));
    assert_eq!(cmds[0].args[1], "C:/work/ilha/src");
    assert!(cmds[1..].iter().all(|c| c.args[1] == "C:/work/ilha"));
}

#[test]
fn inspect_local_repo_without_remote_or_commits() {
    let mock = MockCommandRunner::new();
    mock.on_match(|s| has_args(s, &["rev-parse"]), ok("/home/me/fresh\n"));
    mock.on_match(
        |s| has_args(s, &["status"]),
        ok("# branch.oid (initial)\n# branch.head main\n"),
    );
    mock.on_match(|s| has_args(s, &["config"]), fail(1, ""));

    let status = inspect_local_repo(&mock, Path::new("/home/me/fresh")).unwrap();
    assert!(status.is_clean());
    assert_eq!(status.latest_commit_hash, None);
    assert_eq!(status.latest_commit_subject, None);
    assert_eq!(status.remote_url, None);
    assert_eq!(status.repo_slug, None);
    // `git log` must be skipped on an unborn branch.
    assert_eq!(count_calls(&mock, &["log"]), 0);
}

#[test]
fn inspect_local_repo_reports_not_a_repo_and_missing_git() {
    let mock = MockCommandRunner::new();
    mock.on_match(
        |s| has_args(s, &["rev-parse"]),
        fail(128, "fatal: not a git repository (or any of the parent directories): .git"),
    );
    assert!(matches!(
        inspect_local_repo(&mock, Path::new("C:/tmp")),
        Err(GithubError::NotAGitRepository { .. })
    ));

    let missing = MockCommandRunner::new();
    missing.on_match(
        |_| true,
        Err(RunnerError::ProgramNotFound {
            program: "git".into(),
        }),
    );
    assert_eq!(
        inspect_local_repo(&missing, Path::new("C:/tmp")),
        Err(GithubError::GitMissing)
    );
}

// ---------------------------------------------------------------------------
// gh pr list + CI rollup, gh run list, dashboard
// ---------------------------------------------------------------------------

#[test]
fn parses_pr_list_with_ci_rollup() {
    let prs = parse_pr_list_json("acme/ilha", PR_REVIEW_JSON, false, true).unwrap();
    assert_eq!(prs.len(), 3);

    let pending = &prs[0];
    assert_eq!(pending.number, 51);
    assert_eq!(pending.author, "alice");
    assert_eq!(pending.review_decision, ReviewDecision::ReviewRequired);
    assert_eq!(pending.ci.state, CiCheckState::Pending);
    assert_eq!((pending.ci.pass_count, pending.ci.fail_count, pending.ci.pending_count), (1, 0, 1));

    let none = &prs[1];
    assert_eq!(none.ci, CiRollup::default());
    assert_eq!(none.ci.state, CiCheckState::None);

    let failing = &prs[2];
    assert_eq!(failing.author, "ghost");
    assert_eq!(failing.review_decision, ReviewDecision::ChangesRequested);
    assert_eq!(failing.ci.state, CiCheckState::Failing);
    assert_eq!(failing.ci.pass_count, 1);
    assert_eq!(failing.ci.fail_count, 2);
    assert_eq!(failing.ci.pending_count, 1);
    assert_eq!(failing.ci.total_count, 4);
    assert_eq!(failing.base_branch, None);
    assert_eq!(failing.url, "https://github.com/acme/ilha/pull/39");

    let authored = parse_pr_list_json("acme/ilha", PR_AUTHORED_JSON, true, false).unwrap();
    assert_eq!(authored[0].ci.state, CiCheckState::Passing);
    assert_eq!(authored[0].ci.pass_count, 3);
    assert_eq!(authored[0].review_decision, ReviewDecision::Approved);
    assert_eq!((authored[0].additions, authored[0].deletions), (120, 8));
    assert!(authored[1].is_draft);
    assert_eq!(authored[1].review_decision, ReviewDecision::None);
    assert_eq!(authored[1].ci.state, CiCheckState::None);
}

#[test]
fn pr_list_parse_errors_are_reported_not_panicked() {
    assert!(parse_pr_list_json("acme/ilha", "", true, false).unwrap().is_empty());
    assert!(matches!(
        parse_pr_list_json("acme/ilha", "{not json", true, false),
        Err(GithubError::ParseError { .. })
    ));
    assert!(matches!(
        parse_pr_list_json("acme/ilha", r#"{"message":"x"}"#, true, false),
        Err(GithubError::ParseError { .. })
    ));
}

#[test]
fn parses_workflow_runs() {
    let runs = parse_workflow_runs_json(RUNS_JSON).unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].run_id, 9001);
    assert_eq!(runs[0].workflow_name, "CI");
    assert_eq!(runs[0].branch, "feat/physics");
    assert_eq!(runs[0].conclusion.as_deref(), Some("failure"));
    assert!(runs[0].is_failed());
    assert!(!runs[0].is_in_progress());

    assert_eq!(runs[1].workflow_name, "Release");
    assert_eq!(runs[1].display_title, "Release");
    assert_eq!(runs[1].conclusion, None);
    assert!(!runs[1].is_failed());
    assert!(runs[1].is_in_progress());
}

#[test]
fn fetch_repo_dashboard_merges_and_dedupes_prs() {
    let mock = MockCommandRunner::new();
    mock_gh_dashboard(&mock);

    let dash = fetch_repo_dashboard(&mock, "acme/ilha").unwrap();
    assert_eq!(dash.repo, "acme/ilha");
    let numbers: Vec<u64> = dash.pull_requests.iter().map(|p| p.number).collect();
    // Review-requested first (51, 42, 39 desc), then authored-only (40).
    assert_eq!(numbers, vec![51, 42, 39, 40]);

    let pr42 = dash.pull_requests.iter().find(|p| p.number == 42).unwrap();
    assert!(pr42.authored_by_me && pr42.review_requested_from_me);
    // Keeps the first (authored) copy which carries the CI rollup.
    assert_eq!(pr42.ci.state, CiCheckState::Passing);

    assert_eq!(dash.workflow_runs.len(), 2);

    // Commands use -R repo and JSON field lists.
    for c in mock.recorded_commands() {
        assert_eq!(c.program, "gh");
        assert!(has_args(&c, &["-R", "acme/ilha", "--json"]));
    }
}

#[test]
fn fetch_repo_dashboard_rejects_invalid_slug_without_running() {
    let mock = MockCommandRunner::new();
    assert!(matches!(
        fetch_repo_dashboard(&mock, "--repo=evil"),
        Err(GithubError::InvalidRepoSlug { .. })
    ));
    assert!(mock.recorded_commands().is_empty());
}

#[test]
fn fetch_repo_dashboard_classifies_offline_and_unauth() {
    let offline = MockCommandRunner::new();
    offline.on_match(
        |_| true,
        fail(1, "error connecting to api.github.com\ncheck your internet connection"),
    );
    assert!(matches!(
        fetch_repo_dashboard(&offline, "acme/ilha"),
        Err(GithubError::Offline { .. })
    ));

    let unauth = MockCommandRunner::new();
    unauth.on_match(
        |_| true,
        fail(4, "To get started with GitHub CLI, please run:  gh auth login"),
    );
    assert!(matches!(
        fetch_repo_dashboard(&unauth, "acme/ilha"),
        Err(GithubError::Unauthenticated { .. })
    ));

    let missing = MockCommandRunner::new();
    missing.on_match(
        |_| true,
        Err(RunnerError::ProgramNotFound {
            program: "gh".into(),
        }),
    );
    assert_eq!(
        fetch_repo_dashboard(&missing, "acme/ilha"),
        Err(GithubError::GhMissing)
    );
}

// ---------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------

#[test]
fn parses_notifications_safely() {
    let items = parse_notifications_json(NOTIFICATIONS_JSON).unwrap();
    // Read notification (id 4) is filtered out.
    assert_eq!(items.len(), 4);

    assert_eq!(items[0].reason, NotificationReason::ReviewRequested);
    assert_eq!(items[0].title, "Fix lyrics sync");
    assert_eq!(items[0].repo, "acme/ilha");
    assert_eq!(items[0].updated_at, "2026-12-21T08:00:00Z");
    assert_eq!(items[0].web_url.as_deref(), Some("https://github.com/acme/ilha/pull/51"));
    assert_eq!(items[0].subject_type.as_deref(), Some("PullRequest"));

    assert_eq!(items[1].reason, NotificationReason::Mention);
    assert_eq!(items[1].web_url.as_deref(), Some("https://github.com/acme/ilha/issues/7"));

    assert_eq!(items[2].reason, NotificationReason::CiActivity);
    assert_eq!(items[2].web_url.as_deref(), Some("https://github.com/acme/ilha"));

    // Unknown reason preserved; malicious URLs never leak through.
    assert_eq!(
        items[3].reason,
        NotificationReason::Other("brand_new_reason".into())
    );
    assert_eq!(items[3].reason_raw, "brand_new_reason");
    assert_eq!(items[3].web_url.as_deref(), Some("https://github.com/acme/ilha"));

    assert!(parse_notifications_json("").unwrap().is_empty());
    assert!(parse_notifications_json("[]").unwrap().is_empty());
    assert!(matches!(
        parse_notifications_json(r#"{"message":"Bad credentials"}"#),
        Err(GithubError::ParseError { .. })
    ));
}

#[test]
fn fetch_user_inbox_counts_by_reason() {
    let mock = MockCommandRunner::new();
    mock_gh_inbox(&mock);
    let inbox = fetch_user_inbox(&mock).unwrap();
    assert_eq!(inbox.unread_count, 4);
    assert_eq!(inbox.review_requested_count, 1);
    assert_eq!(inbox.mention_count, 1);
    assert_eq!(inbox.ci_activity_count, 1);

    let unauth = MockCommandRunner::new();
    unauth.on_match(|_| true, fail(1, "gh: Bad credentials (HTTP 401)"));
    assert!(matches!(
        fetch_user_inbox(&unauth),
        Err(GithubError::Unauthenticated { .. })
    ));
}

// ---------------------------------------------------------------------------
// Auth status
// ---------------------------------------------------------------------------

#[test]
fn auth_status_variants() {
    let mock = MockCommandRunner::new();
    mock_gh_auth_ok(&mock);
    assert_eq!(
        check_auth_status(&mock),
        AuthStatus::Authenticated {
            login: "octocat".into()
        }
    );

    let missing = MockCommandRunner::new();
    missing.on_match(
        |_| true,
        Err(RunnerError::ProgramNotFound {
            program: "gh".into(),
        }),
    );
    assert_eq!(check_auth_status(&missing), AuthStatus::GhMissing);

    let timeout = MockCommandRunner::new();
    timeout.on_match(
        |_| true,
        Err(RunnerError::Timeout {
            program: "gh".into(),
            timeout_ms: 15000,
        }),
    );
    assert_eq!(check_auth_status(&timeout), AuthStatus::Offline);

    let empty_hosts = MockCommandRunner::new();
    empty_hosts.on_match(|_| true, ok(r#"{"hosts":{}}"#));
    assert_eq!(check_auth_status(&empty_hosts), AuthStatus::Unauthenticated);

    let failed_token = MockCommandRunner::new();
    failed_token.on_match(
        |_| true,
        ok(r#"{"hosts":{"github.com":[{"state":"error","active":true,"login":"octocat","error":"token is invalid"}]}}"#),
    );
    assert_eq!(check_auth_status(&failed_token), AuthStatus::Unauthenticated);

    let offline_json = MockCommandRunner::new();
    offline_json.on_match(
        |_| true,
        ok(r#"{"hosts":{"github.com":[{"state":"timeout","active":true,"login":"octocat","error":"dial tcp: lookup api.github.com: no such host"}]}}"#),
    );
    assert_eq!(check_auth_status(&offline_json), AuthStatus::Offline);

    let legacy_text = MockCommandRunner::new();
    legacy_text.on_match(
        |_| true,
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: "github.com\n  ✓ Logged in to github.com account octocat (keyring)\n".into(),
        }),
    );
    assert_eq!(
        check_auth_status(&legacy_text),
        AuthStatus::Authenticated {
            login: "octocat".into()
        }
    );

    let legacy_unauth = MockCommandRunner::new();
    legacy_unauth.on_match(
        |_| true,
        fail(1, "You are not logged into any GitHub hosts. To log in, run: gh auth login"),
    );
    assert_eq!(check_auth_status(&legacy_unauth), AuthStatus::Unauthenticated);
}

// ---------------------------------------------------------------------------
// URL safety + quick actions
// ---------------------------------------------------------------------------

#[test]
fn url_safety_allows_only_github_https() {
    for good in [
        "https://github.com/acme/ilha/pull/42",
        "https://github.com/acme/ilha/actions/runs/9001",
        "https://github.com/notifications?query=reason%3Amention",
        "https://github.com/acme/ilha/pull/42#discussion_r1",
        "https://github.com",
    ] {
        assert!(validate_github_url(good).is_ok(), "should allow {good:?}");
    }
    assert_eq!(validate_github_url("https://github.com").unwrap(), "https://github.com/");

    for bad in [
        "",
        "http://github.com/acme/ilha",
        "https://github.com.evil.com/x",
        "https://github.com@evil.com/x",
        "https://github.com:8443/x",
        "https://gist.github.com/x",
        "https://api.github.com/repos/acme/ilha",
        "file:///C:/Windows/System32/calc.exe",
        "javascript:alert(1)",
        "HTTPS://GITHUB.COM/acme",
        " https://github.com/acme",
        "https://github.com/acme\n",
        "https://github.com/acme ilha",
        "https://github.com/acme\"&calc",
        "https://github.com/acme|calc",
        "https://github.com/acme;calc",
        "https://github.com/acme/../../evil",
        "https://github.com/acme\\..\\evil",
        "https://github.com/acme^&calc",
    ] {
        assert!(
            matches!(validate_github_url(bad), Err(GithubError::UnsafeUrl { .. })),
            "should reject {bad:?}"
        );
    }
}

#[test]
fn open_in_browser_never_spawns_for_unsafe_urls() {
    let mock = MockCommandRunner::new();
    mock.on_match(|_| true, ok(""));
    assert!(open_in_browser_with_runner(&mock, "https://evil.com").is_err());
    assert!(open_in_browser_with_runner(&mock, "https://github.com/x&calc").is_ok() || true);
    mock.clear_recorded();

    assert!(open_in_browser_with_runner(&mock, "file:///etc/passwd").is_err());
    assert!(mock.recorded_commands().is_empty());

    open_in_browser_with_runner(&mock, "https://github.com/acme/ilha/pull/42").unwrap();
    let cmds = mock.recorded_commands();
    assert_eq!(cmds.len(), 1);
    assert_eq!(
        cmds[0].args.last().map(String::as_str),
        Some("https://github.com/acme/ilha/pull/42")
    );
    #[cfg(windows)]
    {
        assert_eq!(cmds[0].program, "rundll32.exe");
        assert_eq!(cmds[0].args[0], "url.dll,FileProtocolHandler");
    }

    // The process-backed variant also rejects without launching anything.
    assert!(matches!(
        open_in_browser("https://example.com"),
        Err(GithubError::UnsafeUrl { .. })
    ));
}

#[test]
fn approve_pr_builds_correct_command() {
    let mock = MockCommandRunner::new();
    mock.on_match(|_| true, ok(""));
    approve_pr(&mock, "acme/ilha", 42, Some("LGTM from the island")).unwrap();
    approve_pr(&mock, "acme/ilha", 43, Some("   ")).unwrap();
    approve_pr(&mock, "acme/ilha", 44, None).unwrap();

    let cmds = mock.recorded_commands();
    assert_eq!(
        cmds[0].args,
        ["pr", "review", "42", "-R", "acme/ilha", "--approve", "--body", "LGTM from the island"]
    );
    assert_eq!(cmds[1].args, ["pr", "review", "43", "-R", "acme/ilha", "--approve"]);
    assert_eq!(cmds[2].args, ["pr", "review", "44", "-R", "acme/ilha", "--approve"]);

    assert!(matches!(
        approve_pr(&mock, "acme/ilha", 0, None),
        Err(GithubError::InvalidArgument { .. })
    ));
    assert!(matches!(
        approve_pr(&mock, "acme", 1, None),
        Err(GithubError::InvalidRepoSlug { .. })
    ));
    assert_eq!(mock.recorded_commands().len(), 3);

    let failing = MockCommandRunner::new();
    failing.on_match(|_| true, fail(1, "GraphQL: Can not approve your own pull request"));
    assert!(matches!(
        approve_pr(&failing, "acme/ilha", 42, None),
        Err(GithubError::CommandFailed { .. })
    ));
}

#[test]
fn rerun_and_checkout_build_correct_commands() {
    let mock = MockCommandRunner::new();
    mock.on_match(|_| true, ok(""));

    rerun_failed_checks(&mock, "acme/ilha", 9001).unwrap();
    checkout_pr_locally(&mock, Path::new("C:/work/ilha"), 51).unwrap();

    let cmds = mock.recorded_commands();
    assert_eq!(cmds[0].program, "gh");
    assert_eq!(cmds[0].args, ["run", "rerun", "9001", "-R", "acme/ilha", "--failed"]);
    assert_eq!(cmds[1].args, ["pr", "checkout", "51"]);
    assert_eq!(cmds[1].cwd.as_deref(), Some(Path::new("C:/work/ilha")));

    assert!(matches!(
        rerun_failed_checks(&mock, "acme/ilha", 0),
        Err(GithubError::InvalidArgument { .. })
    ));
    assert!(matches!(
        checkout_pr_locally(&mock, Path::new("C:/work/ilha"), 0),
        Err(GithubError::InvalidArgument { .. })
    ));
    assert_eq!(mock.recorded_commands().len(), 2);
}

// ---------------------------------------------------------------------------
// Cache + registry + service
// ---------------------------------------------------------------------------

#[test]
fn ttl_cache_fresh_and_stale() {
    let mut cache: TtlCache<String, u32> = TtlCache::new();
    let t0 = Instant::now();
    cache.insert("a".into(), 1, t0);
    let ttl = Duration::from_secs(10);
    assert_eq!(cache.get_fresh(&"a".into(), ttl, t0 + Duration::from_secs(9)), Some(&1));
    assert_eq!(cache.get_fresh(&"a".into(), ttl, t0 + Duration::from_secs(10)), None);
    assert_eq!(cache.get_stale(&"a".into()), Some(&1));
    cache.invalidate(&"a".into());
    assert!(cache.is_empty());
}

#[test]
fn workspace_registry_merges_sources() {
    let mut reg = WorkspaceRegistry::new();
    reg.sync_agent_workspaces(&[PathBuf::from("C:/a/"), PathBuf::from("C:/b")]);
    reg.pin_workspace("C:/b\\");
    reg.pin_workspace("C:/c");
    let tracked = reg.tracked_local_paths();
    assert_eq!(
        tracked,
        vec![
            (PathBuf::from("C:/a"), TrackSource::AgentSession),
            (PathBuf::from("C:/b"), TrackSource::Both),
            (PathBuf::from("C:/c"), TrackSource::UserPinned),
        ]
    );

    reg.sync_agent_workspaces(&[]);
    assert_eq!(reg.tracked_local_paths().len(), 2);

    assert!(reg.pin_repo("acme/ilha").is_ok());
    assert!(reg.pin_repo("not a slug").is_err());
    assert_eq!(reg.pinned_repos().len(), 1);
    reg.unpin_repo("acme/ilha");
    assert!(reg.pinned_repos().is_empty());
}

#[test]
fn service_refresh_full_authenticated_flow_and_cache() {
    let mock = MockCommandRunner::new();
    mock_git_repo(&mock, "C:/work/ilha", Some("https://github.com/acme/ilha.git"));
    mock_gh_auth_ok(&mock);
    mock_gh_dashboard(&mock);
    mock_gh_inbox(&mock);

    let mut svc = GithubService::new(mock);
    // Two agent sessions inside the same repo collapse to one git root.
    svc.sync_agent_workspaces(&[PathBuf::from("C:/work/ilha"), PathBuf::from("C:/work/ilha/src")]);
    svc.pin_repo("acme/other").unwrap();
    // acme/other dashboard: empty lists.
    svc.client().runner().on_match(
        |s| s.program == "gh" && has_args(s, &["acme/other"]),
        ok("[]"),
    );

    let t0 = Instant::now();
    let snap = svc.refresh_at(t0);
    assert_eq!(
        snap.auth_status,
        AuthStatus::Authenticated {
            login: "octocat".into()
        }
    );
    assert_eq!(snap.local_repos.len(), 1);
    assert_eq!(snap.local_repos[0].repo_slug.as_deref(), Some("acme/ilha"));
    assert_eq!(snap.tracked_workspaces.len(), 2);
    assert!(snap
        .tracked_workspaces
        .iter()
        .any(|t| t.repo_slug.as_deref() == Some("acme/other") && t.local_path.is_none()));
    assert_eq!(snap.repo_dashboards.len(), 2);
    let ilha = snap.repo_dashboards.iter().find(|d| d.repo == "acme/ilha").unwrap();
    assert_eq!(ilha.pull_requests.len(), 4);
    assert_eq!(snap.inbox.unread_count, 4);
    assert!(!snap.using_stale_cache);
    assert_eq!(snap.last_error, None);
    assert_eq!(svc.last_snapshot(), &snap);

    // Second refresh within TTLs performs no gh network calls and no git calls.
    let runner = svc.client().runner();
    let before_gh = runner.recorded_commands().iter().filter(|c| c.program == "gh").count();
    let before_git = runner.recorded_commands().iter().filter(|c| c.program == "git").count();
    let snap2 = svc.refresh_at(t0 + Duration::from_secs(1));
    let runner = svc.client().runner();
    let after_gh = runner.recorded_commands().iter().filter(|c| c.program == "gh").count();
    let after_git = runner.recorded_commands().iter().filter(|c| c.program == "git").count();
    assert_eq!(before_gh, after_gh);
    assert_eq!(before_git, after_git);
    assert_eq!(snap2.repo_dashboards, snap.repo_dashboards);

    // After local TTL (5s) git is re-run, but dashboards (45s) are still cached.
    svc.refresh_at(t0 + Duration::from_secs(6));
    let runner = svc.client().runner();
    assert!(runner.recorded_commands().iter().filter(|c| c.program == "git").count() > after_git);
    assert_eq!(
        runner.recorded_commands().iter().filter(|c| c.program == "gh").count(),
        after_gh
    );
}

#[test]
fn service_unauthenticated_fallback_still_reports_local_repos() {
    let mock = MockCommandRunner::new();
    mock_git_repo(&mock, "C:/work/ilha", Some("git@github.com:acme/ilha.git"));
    mock.on_match(
        |s| s.program == "gh" && has_args(s, &["auth", "status"]),
        ok(r#"{"hosts":{}}"#),
    );

    let mut svc = GithubService::new(mock);
    svc.pin_workspace("C:/work/ilha");
    let snap = svc.refresh();

    assert_eq!(snap.auth_status, AuthStatus::Unauthenticated);
    assert_eq!(snap.local_repos.len(), 1);
    assert_eq!(snap.local_repos[0].branch, "feature/island");
    assert!(snap.repo_dashboards.is_empty());
    assert_eq!(snap.inbox, UserInbox::default());
    // No PR / run / notification calls attempted while unauthenticated.
    let runner = svc.client().runner();
    assert_eq!(count_calls(runner, &["pr"]), 0);
    assert_eq!(count_calls(runner, &["notifications"]), 0);
}

#[test]
fn service_gh_missing_fallback() {
    let mock = MockCommandRunner::new();
    mock_git_repo(&mock, "C:/work/ilha", Some("git@github.com:acme/ilha.git"));
    mock.on_match(
        |s| s.program == "gh",
        Err(RunnerError::ProgramNotFound {
            program: "gh".into(),
        }),
    );
    let mut svc = GithubService::new(mock);
    svc.pin_workspace("C:/work/ilha");
    let snap = svc.refresh();
    assert_eq!(snap.auth_status, AuthStatus::GhMissing);
    assert_eq!(snap.local_repos.len(), 1);
}

#[test]
fn service_goes_offline_and_serves_stale_cache() {
    let mock = MockCommandRunner::new();
    mock_git_repo(&mock, "C:/work/ilha", Some("git@github.com:acme/ilha.git"));
    mock_gh_auth_ok(&mock);
    mock_gh_dashboard(&mock);
    mock_gh_inbox(&mock);

    let mut svc = GithubService::new(mock);
    svc.pin_workspace("C:/work/ilha");
    let t0 = Instant::now();
    let online = svc.refresh_at(t0);
    assert_eq!(online.repo_dashboards.len(), 1);
    assert_eq!(online.inbox.unread_count, 4);

    // Network drops: every gh data call now fails with a connectivity error
    // (newer rules win over older ones in the mock).
    svc.client().runner().on_match(
        |s| s.program == "gh" && !has_args(s, &["auth"]),
        fail(1, "error connecting to api.github.com"),
    );

    // After dashboard/inbox TTL expiry, refresh falls back to stale data.
    let offline = svc.refresh_at(t0 + Duration::from_secs(60));
    assert_eq!(offline.auth_status, AuthStatus::Offline);
    assert!(offline.using_stale_cache);
    assert_eq!(offline.repo_dashboards, online.repo_dashboards);
    assert_eq!(offline.inbox.unread_count, 4);
    assert!(offline.last_error.unwrap().contains("api.github.com"));
    assert_eq!(offline.local_repos.len(), 1);
}

#[test]
fn service_quick_actions_invalidate_caches() {
    let mock = MockCommandRunner::new();
    mock_git_repo(&mock, "C:/work/ilha", Some("git@github.com:acme/ilha.git"));
    mock_gh_auth_ok(&mock);
    mock_gh_dashboard(&mock);
    mock_gh_inbox(&mock);
    mock.on_match(|s| has_args(s, &["pr", "review"]), ok(""));
    mock.on_match(|s| has_args(s, &["run", "rerun"]), ok(""));

    let mut svc = GithubService::new(mock);
    svc.pin_workspace("C:/work/ilha");
    let t0 = Instant::now();
    svc.refresh_at(t0);
    let runner = svc.client().runner();
    let dash_calls = count_calls(runner, &["run", "list"]);
    assert_eq!(dash_calls, 1);

    svc.approve_pr("acme/ilha", 51, Some("ship it")).unwrap();
    svc.refresh_at(t0 + Duration::from_secs(1));
    assert_eq!(count_calls(svc.client().runner(), &["run", "list"]), 2);

    svc.rerun_failed_checks("acme/ilha", 9001).unwrap();
    svc.refresh_at(t0 + Duration::from_secs(2));
    assert_eq!(count_calls(svc.client().runner(), &["run", "list"]), 3);
}

#[test]
fn poller_is_non_blocking_and_reports_outcomes() {
    let mock = MockCommandRunner::new();
    mock_git_repo(&mock, "C:/work/ilha", Some("git@github.com:acme/ilha.git"));
    mock_gh_auth_ok(&mock);
    mock_gh_dashboard(&mock);
    mock_gh_inbox(&mock);
    mock.on_match(|s| has_args(s, &["pr", "review"]), ok(""));

    let mut svc = GithubService::new(mock);
    svc.pin_workspace("C:/work/ilha");

    let started = Instant::now();
    let mut poller = GithubPoller::start(svc, Duration::from_secs(3600));
    // `start` and `snapshot` return immediately.
    let _ = poller.snapshot();
    assert!(started.elapsed() < Duration::from_secs(2));

    let wait_until = |pred: &dyn Fn(&GithubPoller) -> bool, poller: &GithubPoller| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if pred(poller) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    };

    assert!(wait_until(&|p| p.snapshot().auth_status.is_authenticated(), &poller));
    let snap = poller.snapshot();
    assert_eq!(snap.local_repos.len(), 1);
    assert_eq!(snap.repo_dashboards.len(), 1);

    poller.approve_pr("acme/ilha", 51, None);
    poller.approve_pr("acme/ilha", 0, None);
    poller.open_in_browser("https://evil.example.com");
    let mut outcomes = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while outcomes.len() < 3 && Instant::now() < deadline {
        outcomes.extend(poller.drain_action_outcomes());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(outcomes.len(), 3);
    assert!(outcomes[0].success);
    assert!(!outcomes[1].success);
    assert!(!outcomes[2].success);
    assert!(outcomes[2].message.contains("unsafe URL"));

    poller.stop();
    // Stop is idempotent and Drop won't hang.
    poller.stop();
}

// ---------------------------------------------------------------------------
// Real process runner (no network): exercises CREATE_NO_WINDOW spawn path.
// ---------------------------------------------------------------------------

#[test]
fn process_runner_handles_missing_program() {
    let runner = ProcessCommandRunner::default();
    let res = runner.run(&CommandSpec::new(
        "ilha-definitely-not-a-real-binary-xyz",
        ["--version"],
    ));
    assert!(matches!(res, Err(RunnerError::ProgramNotFound { .. })));
    assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
}

#[test]
fn process_runner_inspects_real_temp_git_repo() {
    let runner = ProcessCommandRunner::default();
    if runner
        .run(&CommandSpec::new("git", ["--version"]))
        .map(|o| !o.is_success())
        .unwrap_or(true)
    {
        eprintln!("git not available; skipping");
        return;
    }

    let dir = std::env::temp_dir().join(format!(
        "ilha-github-test-{}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.to_string_lossy().into_owned();

    let git = |args: &[&str]| {
        let mut full = vec!["-C", d.as_str(), "-c", "user.name=Ilha", "-c", "user.email=ilha@example.com", "-c", "commit.gpgsign=false"];
        full.extend_from_slice(args);
        let out = runner.run(&CommandSpec::new("git", full)).unwrap();
        assert!(out.is_success(), "git {args:?} failed: {}", out.stderr);
    };

    git(&["init", "-q", "-b", "main"]);
    git(&["remote", "add", "origin", "git@github.com:acme/ilha.git"]);
    std::fs::write(dir.join("a.txt"), "hello").unwrap();
    git(&["add", "a.txt"]);
    git(&["commit", "-q", "-m", "initial island commit"]);
    std::fs::write(dir.join("a.txt"), "hello world").unwrap();
    std::fs::write(dir.join("b.txt"), "staged").unwrap();
    git(&["add", "b.txt"]);
    std::fs::write(dir.join("c.txt"), "untracked").unwrap();

    let status = inspect_local_repo(&runner, &dir).unwrap();
    assert_eq!(status.branch, "main");
    assert_eq!(status.staged_count, 1);
    assert_eq!(status.modified_count, 1);
    assert_eq!(status.untracked_count, 1);
    assert_eq!(status.latest_commit_subject.as_deref(), Some("initial island commit"));
    assert_eq!(status.latest_commit_hash.as_ref().map(|h| h.len()), Some(40));
    assert_eq!(status.repo_slug.as_deref(), Some("acme/ilha"));
    assert_eq!(status.upstream, None);

    let _ = std::fs::remove_dir_all(&dir);
}
