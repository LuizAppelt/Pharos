use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

/// Official Microsoft / community Windows clipboard format names used by password managers
/// and security-sensitive applications to opt out of clipboard monitors & history.
pub const FMT_EXCLUDE_MONITOR_PROCESSING: &str = "ExcludeClipboardContentFromMonitorProcessing";
pub const FMT_CAN_INCLUDE_IN_CLIPBOARD_HISTORY: &str = "CanIncludeInClipboardHistory";
pub const FMT_CLIPBOARD_VIEWER_IGNORE: &str = "Clipboard Viewer Ignore";

/// Default password manager and credential broker executable names (lowercased)
/// whose clipboard writes must never be stored in history.
pub const DEFAULT_BLOCKED_PROCESSES: &[&str] = &[
    "1password.exe",
    "bitwarden.exe",
    "keepass.exe",
    "keepassxc.exe",
    "dashlane.exe",
    "protonpass.exe",
    "enpass.exe",
    "nordpass.exe",
    "roboform.exe",
    "lastpass.exe",
    "credentialuibroker.exe",
];

/// Metadata identifying the foreground or clipboard-owner application.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAppInfo {
    /// Executable file name or full path (e.g. `"Code.exe"` or `"C:\\...\\1Password.exe"`).
    pub process_name: Option<String>,
    /// Optional window title of the foreground/owner window.
    pub window_title: Option<String>,
}

impl SourceAppInfo {
    pub fn new(process_name: Option<String>, window_title: Option<String>) -> Self {
        Self {
            process_name: process_name.filter(|s| !s.trim().is_empty()),
            window_title: window_title.filter(|s| !s.trim().is_empty()),
        }
    }

    pub fn from_process(process_name: impl Into<String>) -> Self {
        Self::new(Some(process_name.into()), None)
    }

    /// Formats a concise human-readable label for storage in SQLite (`source_app` column),
    /// e.g. `"Code.exe — lib.rs"` or `"notepad.exe"`.
    pub fn display_label(&self) -> Option<String> {
        let proc_base = self
            .process_name
            .as_deref()
            .and_then(extract_process_basename)
            .filter(|s| !s.is_empty());

        match (proc_base, self.window_title.as_deref()) {
            (Some(p), Some(t)) => Some(format!("{p} — {t}")),
            (Some(p), None) => Some(p.to_string()),
            (None, Some(t)) => Some(t.to_string()),
            (None, None) => None,
        }
    }
}

/// Snapshot of privacy markers observed on the Windows clipboard + active processes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardPrivacySnapshot {
    /// True if `ExcludeClipboardContentFromMonitorProcessing` format is present on clipboard.
    pub has_exclude_monitor_processing: bool,
    /// Value of `CanIncludeInClipboardHistory` DWORD format if present (`Some(0)` means exclude).
    pub can_include_in_history: Option<u32>,
    /// True if `Clipboard Viewer Ignore` format is present on clipboard.
    pub has_clipboard_viewer_ignore: bool,
    /// Executable name or path of `GetClipboardOwner()` window's process.
    pub owner_process: Option<String>,
    /// Executable name or path of `GetForegroundWindow()` window's process.
    pub foreground_process: Option<String>,
}

/// Reason why a clipboard update was rejected by the [`PrivacyShield`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrivacyBlockReason {
    ExcludeMonitorProcessingFormat,
    CanIncludeInHistoryZero,
    ClipboardViewerIgnoreFormat,
    BlockedOwnerProcess(String),
    BlockedForegroundProcess(String),
}

/// Verdict returned by [`PrivacyShield::evaluate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrivacyDecision {
    Allowed,
    Blocked(PrivacyBlockReason),
}

impl PrivacyDecision {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }

    pub fn is_blocked(&self) -> bool {
        !self.is_allowed()
    }
}

/// Configurable privacy filter blocking sensitive clipboard formats and password managers.
#[derive(Debug, Clone)]
pub struct PrivacyShield {
    blocked_processes_lower: HashSet<String>,
}

impl Default for PrivacyShield {
    fn default() -> Self {
        Self::new()
    }
}

impl PrivacyShield {
    /// Creates a `PrivacyShield` preloaded with [`DEFAULT_BLOCKED_PROCESSES`]
    /// (`1Password.exe`, `Bitwarden.exe`, `KeePass.exe`, `KeePassXC.exe`, `Dashlane.exe`, etc.).
    pub fn new() -> Self {
        let mut set = HashSet::with_capacity(DEFAULT_BLOCKED_PROCESSES.len() * 2);
        for proc_name in DEFAULT_BLOCKED_PROCESSES {
            Self::insert_normalized(&mut set, proc_name);
        }
        Self {
            blocked_processes_lower: set,
        }
    }

    /// Adds an additional process executable name to the blocklist (case-insensitive).
    pub fn block_process(&mut self, process_name: impl AsRef<str>) {
        Self::insert_normalized(&mut self.blocked_processes_lower, process_name.as_ref());
    }

    fn insert_normalized(set: &mut HashSet<String>, raw: &str) {
        if let Some(base) = extract_process_basename(raw) {
            let lower = base.to_ascii_lowercase();
            if !lower.is_empty() {
                let stem = lower.strip_suffix(".exe").unwrap_or(&lower).to_string();
                set.insert(lower.clone());
                set.insert(format!("{stem}.exe"));
                set.insert(stem);
            }
        }
    }

    /// Checks whether a process path, executable name, or formatted `"Process.exe — Window Title"`
    /// label belongs to a blocked password manager.
    pub fn is_blocked_process(&self, process_or_label: &str) -> bool {
        let candidate = process_or_label
            .split(" — ")
            .next()
            .unwrap_or(process_or_label)
            .trim();
        let Some(base) = extract_process_basename(candidate) else {
            return false;
        };
        let lower = base.to_ascii_lowercase();
        if lower.is_empty() {
            return false;
        }
        if self.blocked_processes_lower.contains(&lower) {
            return true;
        }
        let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
        self.blocked_processes_lower.contains(stem)
    }

    /// Evaluates clipboard privacy markers and source processes.
    pub fn evaluate(&self, snapshot: &ClipboardPrivacySnapshot) -> PrivacyDecision {
        if snapshot.has_exclude_monitor_processing {
            return PrivacyDecision::Blocked(PrivacyBlockReason::ExcludeMonitorProcessingFormat);
        }
        if snapshot.can_include_in_history == Some(0) {
            return PrivacyDecision::Blocked(PrivacyBlockReason::CanIncludeInHistoryZero);
        }
        if snapshot.has_clipboard_viewer_ignore {
            return PrivacyDecision::Blocked(PrivacyBlockReason::ClipboardViewerIgnoreFormat);
        }
        if let Some(owner) = snapshot.owner_process.as_deref() {
            if self.is_blocked_process(owner) {
                return PrivacyDecision::Blocked(PrivacyBlockReason::BlockedOwnerProcess(
                    extract_process_basename(owner)
                        .unwrap_or(owner)
                        .to_string(),
                ));
            }
        }
        if let Some(fg) = snapshot.foreground_process.as_deref() {
            if self.is_blocked_process(fg) {
                return PrivacyDecision::Blocked(PrivacyBlockReason::BlockedForegroundProcess(
                    extract_process_basename(fg).unwrap_or(fg).to_string(),
                ));
            }
        }
        PrivacyDecision::Allowed
    }
}

/// Extracts the filename component from either Windows (`\`) or POSIX (`/`) process paths.
pub fn extract_process_basename(raw_path: &str) -> Option<&str> {
    let trimmed = raw_path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let after_backslash = trimmed.rsplit('\\').next().unwrap_or(trimmed);
    let base = Path::new(after_backslash)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(after_backslash);
    if base.is_empty() {
        None
    } else {
        Some(base)
    }
}
