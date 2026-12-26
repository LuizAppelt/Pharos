use crate::error::{classify_gh_failure, GithubError};
use crate::git_local::validate_repo_slug;
use crate::runner::{CommandRunner, CommandSpec, ProcessCommandRunner};
use std::path::Path;

const GITHUB_HTTPS_PREFIX: &str = "https://github.com/";

/// Validates that `url` is strictly an `https://github.com/...` web URL free of
/// control characters, whitespace, or shell-injection metacharacters.
pub fn validate_github_url(url: &str) -> Result<String, GithubError> {
    if url.is_empty() {
        return Err(GithubError::UnsafeUrl {
            url: url.to_string(),
            reason: "URL is empty".to_string(),
        });
    }

    // Do not auto-trim: leading/trailing whitespace or newlines are rejected outright.
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(GithubError::UnsafeUrl {
            url: url.to_string(),
            reason: "URL contains whitespace or control characters".to_string(),
        });
    }

    // Only allow `https://github.com` or `https://github.com/...`.
    // Requiring `/` immediately after `github.com` guarantees no userinfo (`@`),
    // no alternate port (`:8443`), and no lookalike domain (`github.com.evil.com`).
    let normalized = if url == "https://github.com" {
        GITHUB_HTTPS_PREFIX.to_string()
    } else if url.starts_with(GITHUB_HTTPS_PREFIX) {
        url.to_string()
    } else {
        return Err(GithubError::UnsafeUrl {
            url: url.to_string(),
            reason: "only https://github.com/... URLs are permitted".to_string(),
        });
    };

    // Reject dangerous shell / URI characters that have no legitimate unencoded
    // presence in a GitHub browser URL.
    const FORBIDDEN_CHARS: &[char] = &['\\', '"', '\'', '`', '<', '>', '|', '^', ';', '{', '}'];
    if let Some(bad) = normalized.chars().find(|c| FORBIDDEN_CHARS.contains(c)) {
        return Err(GithubError::UnsafeUrl {
            url: url.to_string(),
            reason: format!("URL contains disallowed character '{bad}'"),
        });
    }

    // Reject `/..` path traversal segments.
    let path_part = &normalized[GITHUB_HTTPS_PREFIX.len()..];
    let path_only = path_part
        .split(['?', '#'])
        .next()
        .unwrap_or(path_part);
    if path_only.split('/').any(|seg| seg == "..") {
        return Err(GithubError::UnsafeUrl {
            url: url.to_string(),
            reason: "URL contains '..' path traversal segment".to_string(),
        });
    }

    Ok(normalized)
}

/// Approves an open Pull Request on GitHub (`gh pr review <pr_number> -R <repo> --approve`).
pub fn approve_pr(
    runner: &dyn CommandRunner,
    repo: &str,
    pr_number: u64,
    comment: Option<&str>,
) -> Result<(), GithubError> {
    let valid_repo = validate_repo_slug(repo)?;
    if pr_number == 0 {
        return Err(GithubError::InvalidArgument {
            message: "pr_number must be greater than 0".to_string(),
        });
    }

    let pr_str = pr_number.to_string();
    let mut args = vec![
        "pr".to_string(),
        "review".to_string(),
        pr_str,
        "-R".to_string(),
        valid_repo,
        "--approve".to_string(),
    ];

    if let Some(body) = comment {
        if !body.trim().is_empty() {
            args.push("--body".to_string());
            args.push(body.to_string());
        }
    }

    let out = runner.run(&CommandSpec::new("gh", args))?;
    if !out.is_success() {
        return Err(classify_gh_failure(out.exit_code, &out.stdout, &out.stderr));
    }
    Ok(())
}

/// Reruns failed jobs of a GitHub Actions workflow run (`gh run rerun <run_id> -R <repo> --failed`).
pub fn rerun_failed_checks(
    runner: &dyn CommandRunner,
    repo: &str,
    run_id: u64,
) -> Result<(), GithubError> {
    let valid_repo = validate_repo_slug(repo)?;
    if run_id == 0 {
        return Err(GithubError::InvalidArgument {
            message: "run_id must be greater than 0".to_string(),
        });
    }

    let out = runner.run(&CommandSpec::new(
        "gh",
        [
            "run",
            "rerun",
            run_id.to_string().as_str(),
            "-R",
            valid_repo.as_str(),
            "--failed",
        ],
    ))?;

    if !out.is_success() {
        return Err(classify_gh_failure(out.exit_code, &out.stdout, &out.stderr));
    }
    Ok(())
}

/// Checks out a Pull Request branch in a local Git repository (`gh pr checkout <pr_number>`).
pub fn checkout_pr_locally(
    runner: &dyn CommandRunner,
    repo_path: &Path,
    pr_number: u64,
) -> Result<(), GithubError> {
    if pr_number == 0 {
        return Err(GithubError::InvalidArgument {
            message: "pr_number must be greater than 0".to_string(),
        });
    }

    let spec = CommandSpec::new("gh", ["pr", "checkout", pr_number.to_string().as_str()])
        .with_cwd(repo_path);

    let out = runner.run(&spec)?;
    if !out.is_success() {
        return Err(classify_gh_failure(out.exit_code, &out.stdout, &out.stderr));
    }
    Ok(())
}

/// Validates that `url` begins with `https://github.com/...` and opens it in the
/// system browser via `runner` (avoiding `cmd.exe` shell expansion on Windows).
pub fn open_in_browser_with_runner(
    runner: &dyn CommandRunner,
    url: &str,
) -> Result<(), GithubError> {
    let validated = validate_github_url(url)?;

    #[cfg(windows)]
    let spec = CommandSpec::new(
        "rundll32.exe",
        ["url.dll,FileProtocolHandler", validated.as_str()],
    );

    #[cfg(target_os = "macos")]
    let spec = CommandSpec::new("open", [validated.as_str()]);

    #[cfg(all(unix, not(target_os = "macos")))]
    let spec = CommandSpec::new("xdg-open", [validated.as_str()]);

    let out = runner.run(&spec)?;
    if !out.is_success() {
        return Err(GithubError::CommandFailed {
            program: spec.program,
            exit_code: out.exit_code,
            stderr: out.stderr,
        });
    }
    Ok(())
}

/// Validates that `url` begins with `https://github.com/...` and launches it in the
/// default OS browser without flashing a console window (`CREATE_NO_WINDOW`).
pub fn open_in_browser(url: &str) -> Result<(), GithubError> {
    let runner = ProcessCommandRunner::default();
    open_in_browser_with_runner(&runner, url)
}
