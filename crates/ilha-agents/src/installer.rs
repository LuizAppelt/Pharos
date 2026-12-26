//! Non-destructive installer for Antigravity `hooks.json` and Claude Code `settings.json`.
//!
//! - Antigravity: adds/replaces only the top-level `"ilha"` named hook in
//!   `<home>/.gemini/config/hooks.json`; all other named hooks are untouched.
//! - Claude Code: in `<home>/.claude/settings.json`, removes previous `ilha-hook` groups
//!   and appends fresh ones per event; all other settings and hooks are untouched.
//! - Existing files are backed up to `<file>.bak` before writing; invalid JSON is never overwritten.

use serde_json::{json, Map, Value};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Top-level named hook key used in Antigravity `hooks.json`.
pub const ANTIGRAVITY_HOOK_KEY: &str = "ilha";
/// Substring identifying Ilha hook commands.
pub const HOOK_MARKER: &str = "ilha-hook";
/// Hook timeout (seconds) for gating events (must exceed the island permission timeout).
pub const GATE_HOOK_TIMEOUT_SECS: u64 = 600;
/// Hook timeout (seconds) for telemetry events.
pub const EVENT_HOOK_TIMEOUT_SECS: u64 = 10;

#[derive(Debug, Clone)]
pub struct InstallOptions {
    /// Home-like root. Files go to `<home>/.gemini/config/hooks.json` and `<home>/.claude/settings.json`.
    pub home_dir: PathBuf,
    /// Path to the `ilha-hook` executable referenced by the hook commands.
    pub hook_exe: PathBuf,
    pub dry_run: bool,
    pub antigravity: bool,
    pub claude: bool,
}

#[derive(Debug, Clone)]
pub struct InstalledFile {
    pub path: PathBuf,
    pub existed: bool,
    pub changed: bool,
    pub written: bool,
    pub backup_path: Option<PathBuf>,
    pub contents: String,
}

#[derive(Debug, Clone)]
pub struct InstallReport {
    pub dry_run: bool,
    pub files: Vec<InstalledFile>,
}

/// User home directory from `USERPROFILE` (Windows) or `HOME`.
pub fn default_home_dir() -> Option<PathBuf> {
    ["USERPROFILE", "HOME"]
        .iter()
        .filter_map(|k| std::env::var_os(k))
        .map(PathBuf::from)
        .find(|p| !p.as_os_str().is_empty())
}

pub fn antigravity_hooks_path(home: &Path) -> PathBuf {
    home.join(".gemini").join("config").join("hooks.json")
}

pub fn claude_settings_path(home: &Path) -> PathBuf {
    home.join(".claude").join("settings.json")
}

/// Quoted, forward-slash executable path usable from both `cmd /c` and bash.
pub fn hook_command_base(exe: &Path) -> String {
    format!("\"{}\"", exe.to_string_lossy().replace('\\', "/"))
}

fn handler(cmd: &str, timeout: u64) -> Value {
    json!({ "type": "command", "command": cmd, "timeout": timeout })
}

/// The Antigravity named-hook spec installed under `"ilha"`.
pub fn build_antigravity_hook_spec(base: &str) -> Value {
    let cmd = format!("{base} antigravity");
    let flat = |t: u64| json!([handler(&cmd, t)]);
    let grouped = |t: u64| json!([{ "matcher": "*", "hooks": [handler(&cmd, t)] }]);
    json!({
        "SessionStart": flat(EVENT_HOOK_TIMEOUT_SECS),
        "PreInvocation": flat(EVENT_HOOK_TIMEOUT_SECS),
        "PostInvocation": flat(EVENT_HOOK_TIMEOUT_SECS),
        "PreToolUse": grouped(GATE_HOOK_TIMEOUT_SECS),
        "PostToolUse": grouped(EVENT_HOOK_TIMEOUT_SECS),
        "Stop": flat(EVENT_HOOK_TIMEOUT_SECS),
    })
}

/// Claude Code `(event, group)` pairs appended to `settings.json` `hooks`.
pub fn build_claude_hook_groups(base: &str) -> Vec<(&'static str, Value)> {
    let cmd = format!("{base} claude");
    let tool = |t: u64| json!({ "matcher": "*", "hooks": [handler(&cmd, t)] });
    let plain = |t: u64| json!({ "hooks": [handler(&cmd, t)] });
    vec![
        ("SessionStart", plain(EVENT_HOOK_TIMEOUT_SECS)),
        ("UserPromptSubmit", plain(EVENT_HOOK_TIMEOUT_SECS)),
        ("PreToolUse", tool(GATE_HOOK_TIMEOUT_SECS)),
        ("PermissionRequest", tool(GATE_HOOK_TIMEOUT_SECS)),
        ("PostToolUse", tool(EVENT_HOOK_TIMEOUT_SECS)),
        ("Notification", plain(EVENT_HOOK_TIMEOUT_SECS)),
        ("Stop", plain(EVENT_HOOK_TIMEOUT_SECS)),
        ("SessionEnd", plain(EVENT_HOOK_TIMEOUT_SECS)),
    ]
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn root_object(v: &mut Value) -> io::Result<&mut Map<String, Value>> {
    v.as_object_mut()
        .ok_or_else(|| invalid("config root must be a JSON object"))
}

pub fn merge_antigravity_hooks(mut root: Value, base: &str) -> io::Result<Value> {
    root_object(&mut root)?.insert(ANTIGRAVITY_HOOK_KEY.into(), build_antigravity_hook_spec(base));
    Ok(root)
}

pub fn strip_antigravity_hooks(mut root: Value) -> io::Result<Value> {
    root_object(&mut root)?.remove(ANTIGRAVITY_HOOK_KEY);
    Ok(root)
}

fn group_is_ilha(group: &Value, base: &str) -> bool {
    group
        .get("hooks")
        .and_then(|h| h.as_array())
        .map(|hs| {
            hs.iter().any(|h| {
                h.get("command")
                    .and_then(|c| c.as_str())
                    .map(|c| c.contains(HOOK_MARKER) || (!base.is_empty() && c.starts_with(base)))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn strip_claude_in_place(root: &mut Value, base: &str) -> io::Result<()> {
    let obj = root_object(root)?;
    let Some(hooks) = obj.get_mut("hooks") else {
        return Ok(());
    };
    let hooks_obj = hooks
        .as_object_mut()
        .ok_or_else(|| invalid("settings.json \"hooks\" must be an object"))?;
    let mut empty_events = Vec::new();
    for (event, groups) in hooks_obj.iter_mut() {
        if let Some(arr) = groups.as_array_mut() {
            arr.retain(|g| !group_is_ilha(g, base));
            if arr.is_empty() {
                empty_events.push(event.clone());
            }
        }
    }
    for e in empty_events {
        hooks_obj.remove(&e);
    }
    if hooks_obj.is_empty() {
        obj.remove("hooks");
    }
    Ok(())
}

pub fn merge_claude_settings(mut root: Value, base: &str) -> io::Result<Value> {
    strip_claude_in_place(&mut root, base)?;
    let obj = root_object(&mut root)?;
    let hooks = obj
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| invalid("settings.json \"hooks\" must be an object"))?;
    for (event, group) in build_claude_hook_groups(base) {
        let arr = hooks
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or_else(|| invalid(format!("settings.json hooks.{event} must be an array")))?;
        arr.push(group);
    }
    Ok(root)
}

pub fn strip_claude_settings(mut root: Value, base: &str) -> io::Result<Value> {
    strip_claude_in_place(&mut root, base)?;
    Ok(root)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn apply_file_change(
    path: &Path,
    create_if_missing: bool,
    dry_run: bool,
    transform: impl FnOnce(Value) -> io::Result<Value>,
) -> io::Result<Option<InstalledFile>> {
    let existed = path.is_file();
    if !existed && !create_if_missing {
        return Ok(None);
    }
    let original = if existed { fs::read_to_string(path)? } else { String::new() };
    let trimmed = original.trim_start_matches('\u{feff}').trim();
    let current: Value = if trimmed.is_empty() {
        json!({})
    } else {
        serde_json::from_str(trimmed).map_err(|e| {
            invalid(format!(
                "refusing to modify {}: existing file is not valid JSON ({e})",
                path.display()
            ))
        })?
    };
    let updated = transform(current.clone())?;
    let changed = !existed || updated != current;
    let contents = format!(
        "{}\n",
        serde_json::to_string_pretty(&updated).map_err(|e| invalid(e.to_string()))?
    );
    let mut backup_path = None;
    let mut written = false;
    if changed && !dry_run {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        if existed {
            let bak = with_suffix(path, ".bak");
            fs::copy(path, &bak)?;
            backup_path = Some(bak);
        }
        let tmp = with_suffix(path, ".ilha-tmp");
        fs::write(&tmp, &contents)?;
        fs::rename(&tmp, path)?;
        written = true;
    }
    Ok(Some(InstalledFile {
        path: path.to_path_buf(),
        existed,
        changed,
        written,
        backup_path,
        contents,
    }))
}

/// Installs (idempotently) the Ilha hooks.
pub fn install_hooks(opts: &InstallOptions) -> io::Result<InstallReport> {
    let base = hook_command_base(&opts.hook_exe);
    let mut files = Vec::new();
    if opts.antigravity {
        let p = antigravity_hooks_path(&opts.home_dir);
        files.extend(apply_file_change(&p, true, opts.dry_run, |v| merge_antigravity_hooks(v, &base))?);
    }
    if opts.claude {
        let p = claude_settings_path(&opts.home_dir);
        files.extend(apply_file_change(&p, true, opts.dry_run, |v| merge_claude_settings(v, &base))?);
    }
    Ok(InstallReport { dry_run: opts.dry_run, files })
}

/// Removes Ilha hooks, leaving every other entry intact.
pub fn uninstall_hooks(opts: &InstallOptions) -> io::Result<InstallReport> {
    let base = hook_command_base(&opts.hook_exe);
    let mut files = Vec::new();
    if opts.antigravity {
        let p = antigravity_hooks_path(&opts.home_dir);
        files.extend(apply_file_change(&p, false, opts.dry_run, strip_antigravity_hooks)?);
    }
    if opts.claude {
        let p = claude_settings_path(&opts.home_dir);
        files.extend(apply_file_change(&p, false, opts.dry_run, |v| strip_claude_settings(v, &base))?);
    }
    Ok(InstallReport { dry_run: opts.dry_run, files })
}
