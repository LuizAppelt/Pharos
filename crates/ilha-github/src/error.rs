use std::fmt;
use std::path::PathBuf;

/// Low-level error returned by a [`crate::runner::CommandRunner`] execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunnerError {
    /// The target executable (`gh`, `git`, etc.) could not be found on `PATH`.
    ProgramNotFound { program: String },
    /// Process creation or pipe I/O failed.
    Io { program: String, message: String },
    /// The command exceeded its configured execution timeout and was terminated.
    Timeout { program: String, timeout_ms: u64 },
}

impl fmt::Display for RunnerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProgramNotFound { program } => {
                write!(f, "executable '{program}' was not found on PATH")
            }
            Self::Io { program, message } => {
                write!(f, "failed executing '{program}': {message}")
            }
            Self::Timeout {
                program,
                timeout_ms,
            } => {
                write!(
                    f,
                    "command '{program}' timed out after {timeout_ms} ms"
                )
            }
        }
    }
}

impl std::error::Error for RunnerError {}

/// High-level error returned by `ilha-github` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GithubError {
    /// `gh` CLI is not installed or not found on `PATH`.
    GhMissing,
    /// `git` CLI is not installed or not found on `PATH`.
    GitMissing,
    /// User is not authenticated in `gh` CLI (`gh auth login` needed).
    Unauthenticated { details: String },
    /// Network or GitHub API connectivity is unavailable.
    Offline { details: String },
    /// The provided path is not inside a Git working tree.
    NotAGitRepository { path: PathBuf },
    /// Invalid `owner/repo` slug format.
    InvalidRepoSlug { slug: String },
    /// Invalid argument (e.g. PR number `0`, run ID `0`).
    InvalidArgument { message: String },
    /// URL failed strict `https://github.com/...` safety validation.
    UnsafeUrl { url: String, reason: String },
    /// Subprocess exited with a non-zero status code.
    CommandFailed {
        program: String,
        exit_code: Option<i32>,
        stderr: String,
    },
    /// Output from `gh` or `git` could not be parsed.
    ParseError { context: String, message: String },
    /// Underlying runner failure.
    Runner(RunnerError),
}

impl fmt::Display for GithubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GhMissing => write!(f, "GitHub CLI (gh) is not installed or not on PATH"),
            Self::GitMissing => write!(f, "Git CLI (git) is not installed or not on PATH"),
            Self::Unauthenticated { details } => {
                write!(f, "GitHub CLI is not authenticated: {details}")
            }
            Self::Offline { details } => {
                write!(f, "GitHub is unreachable (offline): {details}")
            }
            Self::NotAGitRepository { path } => {
                write!(f, "'{}' is not a Git repository", path.display())
            }
            Self::InvalidRepoSlug { slug } => {
                write!(f, "invalid GitHub repository slug '{slug}' (expected 'owner/repo')")
            }
            Self::InvalidArgument { message } => write!(f, "invalid argument: {message}"),
            Self::UnsafeUrl { url, reason } => {
                write!(f, "refusing to open unsafe URL '{url}': {reason}")
            }
            Self::CommandFailed {
                program,
                exit_code,
                stderr,
            } => {
                write!(
                    f,
                    "'{program}' failed (exit {:?}): {}",
                    exit_code,
                    stderr.trim()
                )
            }
            Self::ParseError { context, message } => {
                write!(f, "failed to parse {context}: {message}")
            }
            Self::Runner(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for GithubError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Runner(err) => Some(err),
            _ => None,
        }
    }
}

impl From<RunnerError> for GithubError {
    fn from(err: RunnerError) -> Self {
        match &err {
            RunnerError::ProgramNotFound { program } if is_gh_program(program) => Self::GhMissing,
            RunnerError::ProgramNotFound { program } if is_git_program(program) => Self::GitMissing,
            RunnerError::Timeout { program, .. } if is_gh_program(program) => Self::Offline {
                details: err.to_string(),
            },
            _ => Self::Runner(err),
        }
    }
}

pub(crate) fn is_gh_program(program: &str) -> bool {
    let lower = program.to_ascii_lowercase();
    lower == "gh" || lower == "gh.exe" || lower.ends_with("\\gh.exe") || lower.ends_with("/gh")
}

pub(crate) fn is_git_program(program: &str) -> bool {
    let lower = program.to_ascii_lowercase();
    lower == "git" || lower == "git.exe" || lower.ends_with("\\git.exe") || lower.ends_with("/git")
}

/// Detects common `gh` / network error messages indicating no internet connectivity.
pub fn is_offline_message(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const OFFLINE_PATTERNS: &[&str] = &[
        "error connecting to api.github.com",
        "error connecting to github.com",
        "could not resolve host",
        "no such host",
        "dial tcp",
        "network is unreachable",
        "connection refused",
        "connection reset",
        "i/o timeout",
        "tls handshake timeout",
        "context deadline exceeded",
        "temporary failure in name resolution",
        "getaddrinfo",
        "wsarecv",
        "no internet",
    ];
    OFFLINE_PATTERNS.iter().any(|pat| lower.contains(pat))
}

/// Detects common `gh` error messages indicating missing or invalid authentication.
pub fn is_unauthenticated_message(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const UNAUTH_PATTERNS: &[&str] = &[
        "gh auth login",
        "not logged into any github hosts",
        "not logged into",
        "authentication failed",
        "bad credentials",
        "http 401",
        "requires authentication",
        "token is invalid",
        "token has expired",
        "authenticate with",
        "try authenticating with",
    ];
    UNAUTH_PATTERNS.iter().any(|pat| lower.contains(pat))
}

/// Classifies a non-zero `gh` CLI invocation into `Offline`, `Unauthenticated`, or `CommandFailed`.
pub(crate) fn classify_gh_failure(
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> GithubError {
    let combined = if stdout.is_empty() {
        stderr.to_string()
    } else if stderr.is_empty() {
        stdout.to_string()
    } else {
        format!("{stderr}\n{stdout}")
    };

    if is_offline_message(&combined) {
        GithubError::Offline {
            details: combined.trim().to_string(),
        }
    } else if is_unauthenticated_message(&combined) {
        GithubError::Unauthenticated {
            details: combined.trim().to_string(),
        }
    } else {
        GithubError::CommandFailed {
            program: "gh".to_string(),
            exit_code,
            stderr: combined.trim().to_string(),
        }
    }
}
