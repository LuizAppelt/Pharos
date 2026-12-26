use crate::error::GithubError;
use crate::models::LocalRepoStatus;
use crate::runner::{CommandRunner, CommandSpec};
use std::path::{Path, PathBuf};

/// Validates that `slug` is a safe, well-formed `owner/repo` GitHub identifier.
///
/// Prevents CLI flag injection (e.g. leading `-`) and path/query traversal.
pub fn validate_repo_slug(slug: &str) -> Result<String, GithubError> {
    let trimmed = slug.trim();
    let Some((owner, repo)) = trimmed.split_once('/') else {
        return Err(GithubError::InvalidRepoSlug {
            slug: slug.to_string(),
        });
    };

    if repo.contains('/') || !is_valid_github_segment(owner) || !is_valid_github_segment(repo) {
        return Err(GithubError::InvalidRepoSlug {
            slug: slug.to_string(),
        });
    }

    Ok(format!("{owner}/{repo}"))
}

fn is_valid_github_segment(seg: &str) -> bool {
    if seg.is_empty() || seg == "." || seg == ".." || seg.starts_with('-') {
        return false;
    }
    seg.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn is_allowed_github_host(host_with_optional_port: &str) -> bool {
    // Strip optional `:port` (e.g. `github.com:22` or `ssh.github.com:443`).
    let host = match host_with_optional_port.split_once(':') {
        Some((h, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => h,
        Some(_) => return false,
        None => host_with_optional_port,
    };

    host.eq_ignore_ascii_case("github.com") || host.eq_ignore_ascii_case("ssh.github.com")
}

/// Parses a GitHub `owner/repo` slug from a `remote.origin.url` string.
///
/// Supports:
/// - HTTPS / HTTP (`https://github.com/owner/repo.git`, `https://token@github.com/owner/repo`)
/// - SCP-like SSH (`git@github.com:owner/repo.git`, `org@github.com:owner/repo`)
/// - SSH URLs (`ssh://git@github.com/owner/repo.git`, `ssh://git@ssh.github.com:443/owner/repo.git`)
/// - Git protocol (`git://github.com/owner/repo.git`)
///
/// Returns `None` for non-GitHub remotes (`gitlab.com`, `github.com.evil.com`, local paths, etc.).
pub fn parse_github_repo_slug(remote_url: &str) -> Option<String> {
    let trimmed = remote_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }

    let raw_path = if let Some(rest) = strip_url_scheme(trimmed) {
        // Standard URL form: `[user[:pass]@]host[:port]/owner/repo[.git]`
        let (authority, path) = rest.split_once('/')?;
        let host_port = match authority.rsplit_once('@') {
            Some((_, hp)) => hp,
            None => authority,
        };
        if !is_allowed_github_host(host_port) {
            return None;
        }
        path
    } else if let Some((left, right)) = trimmed.split_once(':') {
        // SCP-like SSH form: `[user@]github.com:owner/repo[.git]`
        // Reject Windows drive paths like `C:\repo` or `C:/repo`.
        if left.len() == 1 && left.chars().all(|c| c.is_ascii_alphabetic()) {
            return None;
        }
        if left.contains('/') || left.contains('\\') {
            return None;
        }
        let host = match left.rsplit_once('@') {
            Some((_, h)) => h,
            None => left,
        };
        if !host.eq_ignore_ascii_case("github.com") && !host.eq_ignore_ascii_case("ssh.github.com")
        {
            return None;
        }
        right.trim_start_matches('/')
    } else {
        return None;
    };

    let cleaned_path = raw_path.trim_matches('/');
    let (owner, repo_raw) = cleaned_path.split_once('/')?;
    if repo_raw.contains('/') {
        return None;
    }

    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
    if !is_valid_github_segment(owner) || !is_valid_github_segment(repo) {
        return None;
    }

    Some(format!("{owner}/{repo}"))
}

fn strip_url_scheme(url: &str) -> Option<&str> {
    const SCHEMES: &[&str] = &["https://", "http://", "ssh://", "git+ssh://", "git://"];
    let lower = url.to_ascii_lowercase();
    for scheme in SCHEMES {
        if lower.starts_with(scheme) {
            return Some(&url[scheme.len()..]);
        }
    }
    None
}

/// Parsed intermediate structure from `git status --porcelain=v2 --branch`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedPorcelainStatus {
    pub branch_oid: Option<String>,
    pub branch_head: String,
    pub is_detached: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged_count: u32,
    pub modified_count: u32,
    pub untracked_count: u32,
    pub conflicted_count: u32,
}

/// Parses the output of `git status --porcelain=v2 --branch`.
pub fn parse_porcelain_v2_status(output: &str) -> ParsedPorcelainStatus {
    let mut parsed = ParsedPorcelainStatus {
        branch_head: "HEAD".to_string(),
        ..Default::default()
    };

    for raw_line in output.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }

        if let Some(header) = line.strip_prefix("# ") {
            if let Some(oid) = header.strip_prefix("branch.oid ") {
                let oid_trimmed = oid.trim();
                if !oid_trimmed.is_empty() {
                    parsed.branch_oid = Some(oid_trimmed.to_string());
                }
            } else if let Some(head) = header.strip_prefix("branch.head ") {
                let head_trimmed = head.trim();
                parsed.is_detached = head_trimmed == "(detached)";
                parsed.branch_head = head_trimmed.to_string();
            } else if let Some(up) = header.strip_prefix("branch.upstream ") {
                let up_trimmed = up.trim();
                if !up_trimmed.is_empty() {
                    parsed.upstream = Some(up_trimmed.to_string());
                }
            } else if let Some(ab) = header.strip_prefix("branch.ab ") {
                for token in ab.split_whitespace() {
                    if let Some(a) = token.strip_prefix('+') {
                        if let Ok(val) = a.parse::<u32>() {
                            parsed.ahead = val;
                        }
                    } else if let Some(b) = token.strip_prefix('-') {
                        if let Ok(val) = b.parse::<u32>() {
                            parsed.behind = val;
                        }
                    }
                }
            }
            continue;
        }

        // Porcelain v2 file records:
        // `1 <XY> ...` (ordinary changed entry)
        // `2 <XY> ...` (renamed or copied entry)
        // `u <XY> ...` (unmerged entry)
        // `? <path>`   (untracked)
        // `! <path>`   (ignored)
        if line.starts_with("1 ") || line.starts_with("2 ") {
            if let Some(xy) = line.split_whitespace().nth(1) {
                let mut chars = xy.chars();
                let x = chars.next().unwrap_or('.');
                let y = chars.next().unwrap_or('.');
                if x != '.' {
                    parsed.staged_count = parsed.staged_count.saturating_add(1);
                }
                if y != '.' {
                    parsed.modified_count = parsed.modified_count.saturating_add(1);
                }
            }
        } else if line.starts_with("u ") {
            parsed.conflicted_count = parsed.conflicted_count.saturating_add(1);
            parsed.modified_count = parsed.modified_count.saturating_add(1);
        } else if line.starts_with("? ") {
            parsed.untracked_count = parsed.untracked_count.saturating_add(1);
        }
    }

    parsed
}

/// Inspects a local directory with `git` to retrieve root path, branch, upstream
/// ahead/behind counts, staged/modified/untracked file counts, latest commit hash
/// & subject, and GitHub `owner/repo` slug.
pub fn inspect_local_repo(
    runner: &dyn CommandRunner,
    path: &Path,
) -> Result<LocalRepoStatus, GithubError> {
    let path_str = path.to_string_lossy().into_owned();

    // 1. Detect top-level git root.
    let rev_parse = runner.run(&CommandSpec::new(
        "git",
        ["-C", path_str.as_str(), "rev-parse", "--show-toplevel"],
    ))?;

    if !rev_parse.is_success() {
        let lower_err = rev_parse.stderr.to_ascii_lowercase();
        if lower_err.contains("not a git repository") {
            return Err(GithubError::NotAGitRepository {
                path: path.to_path_buf(),
            });
        }
        return Err(GithubError::CommandFailed {
            program: "git".to_string(),
            exit_code: rev_parse.exit_code,
            stderr: rev_parse.stderr,
        });
    }

    let root_trimmed = rev_parse.stdout.trim();
    if root_trimmed.is_empty() {
        return Err(GithubError::NotAGitRepository {
            path: path.to_path_buf(),
        });
    }
    let git_root = PathBuf::from(root_trimmed);
    let root_arg = git_root.to_string_lossy().into_owned();

    // 2. Branch, upstream ahead/behind, and working tree counts via porcelain v2.
    let status_out = runner.run(&CommandSpec::new(
        "git",
        [
            "-C",
            root_arg.as_str(),
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=normal",
        ],
    ))?;

    if !status_out.is_success() {
        return Err(GithubError::CommandFailed {
            program: "git".to_string(),
            exit_code: status_out.exit_code,
            stderr: status_out.stderr,
        });
    }

    let parsed = parse_porcelain_v2_status(&status_out.stdout);

    // 3. Latest commit hash & subject (gracefully skipped on unborn `(initial)` branch).
    let is_initial = parsed.branch_oid.as_deref() == Some("(initial)");
    let (latest_commit_hash, latest_commit_subject) = if is_initial {
        (None, None)
    } else {
        let log_out = runner.run(&CommandSpec::new(
            "git",
            ["-C", root_arg.as_str(), "log", "-1", "--format=%H%n%s"],
        ))?;

        if log_out.is_success() {
            parse_git_log_head(&log_out.stdout)
        } else {
            let fallback_oid = parsed
                .branch_oid
                .clone()
                .filter(|oid| oid != "(initial)" && !oid.is_empty());
            (fallback_oid, None)
        }
    };

    let latest_commit_short_hash = latest_commit_hash
        .as_deref()
        .map(|h| h.chars().take(7).collect::<String>())
        .filter(|s| !s.is_empty());

    // 4. Optional `remote.origin.url` -> `owner/repo` slug.
    let remote_out = runner.run(&CommandSpec::new(
        "git",
        ["-C", root_arg.as_str(), "config", "--get", "remote.origin.url"],
    ))?;

    let remote_url = if remote_out.is_success() {
        let u = remote_out.stdout.trim();
        if u.is_empty() {
            None
        } else {
            Some(u.to_string())
        }
    } else {
        None
    };

    let repo_slug = remote_url.as_deref().and_then(parse_github_repo_slug);

    Ok(LocalRepoStatus {
        git_root,
        branch: parsed.branch_head,
        is_detached: parsed.is_detached,
        upstream: parsed.upstream,
        ahead: parsed.ahead,
        behind: parsed.behind,
        staged_count: parsed.staged_count,
        modified_count: parsed.modified_count,
        untracked_count: parsed.untracked_count,
        conflicted_count: parsed.conflicted_count,
        latest_commit_hash,
        latest_commit_short_hash,
        latest_commit_subject,
        remote_url,
        repo_slug,
    })
}

fn parse_git_log_head(stdout: &str) -> (Option<String>, Option<String>) {
    let mut lines = stdout.lines().map(|l| l.trim_end_matches('\r'));
    let hash = lines
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let subject = lines
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    (hash, subject)
}
