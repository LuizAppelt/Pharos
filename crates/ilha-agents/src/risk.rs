use crate::types::RiskLevel;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Result of classifying a tool invocation, shell command, or file operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskAssessment {
    pub level: RiskLevel,
    pub reason: String,
    pub preview: String,
    pub touched_files: Vec<String>,
}

impl RiskAssessment {
    fn new(
        level: RiskLevel,
        reason: impl Into<String>,
        preview: impl Into<String>,
        touched_files: Vec<String>,
    ) -> Self {
        Self {
            level,
            reason: reason.into(),
            preview: preview.into(),
            touched_files,
        }
    }
}

/// Classifies a raw shell command string into `Low`, `Medium`, `High`, or `Critical`.
pub fn classify_command(command: &str) -> RiskAssessment {
    let trimmed = command.trim();
    let lower = trimmed.to_ascii_lowercase();
    let tokens = tokenize_lower(&lower);

    // 1. CRITICAL checks
    if is_recursive_force_delete(&lower, &tokens) {
        return RiskAssessment::new(
            RiskLevel::Critical,
            "Recursive or forced destructive deletion",
            trimmed,
            Vec::new(),
        );
    }

    if is_git_force_or_hard_reset(&lower, &tokens) {
        return RiskAssessment::new(
            RiskLevel::Critical,
            "Destructive Git history rewrite or hard reset",
            trimmed,
            Vec::new(),
        );
    }

    if is_destructive_sql(&lower) {
        return RiskAssessment::new(
            RiskLevel::Critical,
            "Destructive SQL schema/table drop or truncate",
            trimmed,
            Vec::new(),
        );
    }

    if is_system_or_registry_write(&lower, &tokens) {
        return RiskAssessment::new(
            RiskLevel::Critical,
            "System path, registry mutation, or piped remote execution",
            trimmed,
            Vec::new(),
        );
    }

    // 2. HIGH checks
    if is_git_push_or_publish(&lower, &tokens) {
        return RiskAssessment::new(
            RiskLevel::High,
            "Remote push or package publish",
            trimmed,
            Vec::new(),
        );
    }

    if contains_secret_path(&lower) {
        return RiskAssessment::new(
            RiskLevel::High,
            "Accesses .env, key, or credential path",
            trimmed,
            Vec::new(),
        );
    }

    if is_file_delete_command(&lower, &tokens) {
        return RiskAssessment::new(
            RiskLevel::High,
            "Deletes files or terminates processes",
            trimmed,
            Vec::new(),
        );
    }

    // 3. MEDIUM checks
    if is_package_install(&lower, &tokens) {
        return RiskAssessment::new(
            RiskLevel::Medium,
            "Installs or mutates external packages",
            trimmed,
            Vec::new(),
        );
    }

    if is_network_command(&lower, &tokens) {
        return RiskAssessment::new(
            RiskLevel::Medium,
            "Performs outbound network transfer",
            trimmed,
            Vec::new(),
        );
    }

    // 4. LOW (test suites, builds, read-only inspection, local commands)
    RiskAssessment::new(
        RiskLevel::Low,
        "Local read-only, build, or test command",
        trimmed,
        Vec::new(),
    )
}

/// Classifies a file operation (`read`, `edit`, `write`, `delete`) on one or more paths.
pub fn classify_file_operation(tool_name: &str, paths: &[String], is_delete: bool) -> RiskAssessment {
    let preview = if paths.is_empty() {
        tool_name.to_string()
    } else {
        format!("{}: {}", tool_name, paths.join(", "))
    };

    for path in paths {
        let lower = path.to_ascii_lowercase();
        if is_critical_system_path(&lower) {
            return RiskAssessment::new(
                RiskLevel::Critical,
                format!("Modifies protected system path: {path}"),
                preview,
                if is_read_only_tool(tool_name) {
                    Vec::new()
                } else {
                    paths.to_vec()
                },
            );
        }
    }

    for path in paths {
        let lower = path.to_ascii_lowercase();
        if contains_secret_path(&lower) {
            return RiskAssessment::new(
                RiskLevel::High,
                format!("Touches sensitive secret/config path: {path}"),
                preview,
                if is_read_only_tool(tool_name) {
                    Vec::new()
                } else {
                    paths.to_vec()
                },
            );
        }
    }

    if is_delete {
        return RiskAssessment::new(
            RiskLevel::High,
            "Deletes workspace file",
            preview,
            paths.to_vec(),
        );
    }

    if is_read_only_tool(tool_name) {
        RiskAssessment::new(RiskLevel::Low, "Read-only workspace inspection", preview, Vec::new())
    } else {
        RiskAssessment::new(
            RiskLevel::Low,
            "Standard workspace file edit",
            preview,
            paths.to_vec(),
        )
    }
}

/// Classifies a structured agent tool call (Antigravity, Claude Code, Codex, MCP, etc.).
pub fn classify_tool_call(
    tool_name: &str,
    explicit_command: Option<&str>,
    args: Option<&Value>,
) -> RiskAssessment {
    let tool_lower = tool_name.trim().to_ascii_lowercase();

    // Extract shell command if present in explicit_command or tool args.
    let extracted_cmd = explicit_command
        .map(str::to_string)
        .or_else(|| args.and_then(extract_command_from_args));

    let is_shell_tool = matches!(
        tool_lower.as_str(),
        "run_command"
            | "bash"
            | "shell"
            | "powershell"
            | "cmd"
            | "exec_command"
            | "execute_command"
            | "terminal"
    );

    if let Some(cmd) = extracted_cmd {
        if is_shell_tool || !cmd.trim().is_empty() {
            return classify_command(&cmd);
        }
    }

    let paths = args.map(extract_file_paths_from_args).unwrap_or_default();
    let is_delete = tool_lower.contains("delete")
        || tool_lower.contains("remove")
        || tool_lower == "unlink";

    if !paths.is_empty() || is_delete || is_file_tool(&tool_lower) || is_read_only_tool(&tool_lower) {
        return classify_file_operation(tool_name, &paths, is_delete);
    }

    if tool_lower.contains("web") || tool_lower.contains("fetch") || tool_lower.contains("http") {
        return RiskAssessment::new(
            RiskLevel::Medium,
            "External network/web tool invocation",
            tool_name,
            Vec::new(),
        );
    }

    RiskAssessment::new(
        RiskLevel::Low,
        "Standard agent tool call",
        tool_name,
        Vec::new(),
    )
}

/// Extracts command string from common agent hook JSON payloads.
pub fn extract_command_from_args(args: &Value) -> Option<String> {
    if let Some(s) = args.as_str() {
        // Some hook producers send `args` as a JSON-encoded string.
        return match serde_json::from_str::<Value>(s) {
            Ok(v) if v.is_object() => extract_command_from_args(&v),
            _ => None,
        };
    }
    let obj = args.as_object()?;
    for key in [
        "CommandLine",
        "command_line",
        "command",
        "cmd",
        "script",
        "raw_command",
    ] {
        if let Some(val) = obj.get(key) {
            if let Some(s) = val.as_str() {
                let clean = unquote_embedded_string(s);
                if !clean.trim().is_empty() {
                    return Some(clean);
                }
            } else if let Some(arr) = val.as_array() {
                let joined: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
                if !joined.is_empty() {
                    return Some(joined.join(" "));
                }
            }
        }
    }
    None
}

/// Extracts file paths from common file-editing/reading tool arguments.
pub fn extract_file_paths_from_args(args: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(s) = args.as_str() {
        if let Ok(v) = serde_json::from_str::<Value>(s) {
            if v.is_object() {
                return extract_file_paths_from_args(&v);
            }
        }
        return out;
    }
    let Some(obj) = args.as_object() else {
        return out;
    };

    for key in [
        "Path",
        "path",
        "file_path",
        "filePath",
        "target_file",
        "targetFile",
        "notebook_path",
        "TargetFile",
    ] {
        if let Some(s) = obj.get(key).and_then(|v| v.as_str()) {
            let clean = unquote_embedded_string(s);
            if !clean.is_empty() && !out.contains(&clean) {
                out.push(clean);
            }
        }
    }

    for array_key in ["paths", "Paths", "files", "file_paths"] {
        if let Some(arr) = obj.get(array_key).and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let clean = unquote_embedded_string(s);
                    if !clean.is_empty() && !out.contains(&clean) {
                        out.push(clean);
                    }
                }
            }
        }
    }

    out
}

/// Returns `true` if `tool_name` mutates files on disk (used for changed-file tracking).
pub fn is_mutating_file_tool(tool_name: &str) -> bool {
    let lower = tool_name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "write_file"
            | "edit_file"
            | "multi_edit"
            | "replace_file_content"
            | "multi_replace_file_content"
            | "create_file"
            | "delete_file"
            | "write"
            | "edit"
            | "multiedit"
            | "notebookedit"
            | "apply_patch"
            | "str_replace_editor"
    )
}

fn is_file_tool(tool_lower: &str) -> bool {
    is_mutating_file_tool(tool_lower)
}

fn is_read_only_tool(tool_name: &str) -> bool {
    let lower = tool_name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "read_file"
            | "view_file"
            | "view_file_outline"
            | "view_code_item"
            | "read"
            | "glob"
            | "grep"
            | "grep_search"
            | "find_by_name"
            | "list_dir"
            | "ls"
            | "read_board"
            | "update_focus"
    )
}

fn unquote_embedded_string(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        if let Ok(parsed) = serde_json::from_str::<String>(trimmed) {
            return parsed;
        }
    }
    trimmed.to_string()
}

fn tokenize_lower(lower: &str) -> Vec<&str> {
    lower
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')'))
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_recursive_force_delete(lower: &str, tokens: &[&str]) -> bool {
    // POSIX `rm -rf`, `rm -fr`, `rm -r -f`, `rm --recursive --force`
    if tokens.contains(&"rm") {
        let has_rf_combo = tokens.iter().any(|t| {
            t.starts_with('-')
                && !t.starts_with("--")
                && t.contains('r')
                && t.contains('f')
        });
        let has_r = tokens
            .iter()
            .any(|t| *t == "-r" || *t == "-R" || *t == "--recursive" || (t.starts_with('-') && !t.starts_with("--") && t.contains('r')));
        let has_f = tokens
            .iter()
            .any(|t| *t == "-f" || *t == "--force" || (t.starts_with('-') && !t.starts_with("--") && t.contains('f')));
        if has_rf_combo || (has_r && has_f) {
            return true;
        }
    }

    // PowerShell `Remove-Item ... -Recurse ... -Force` (or aliases `ri`, `rm`, `rmdir`, `del`)
    let has_ps_remove = tokens.iter().any(|t| {
        matches!(
            *t,
            "remove-item" | "ri" | "rmdir" | "rd" | "del" | "erase"
        )
    });
    if has_ps_remove {
        let has_recurse = tokens
            .iter()
            .any(|t| t.starts_with("-recurse") || *t == "-r" || *t == "/s");
        let has_force = tokens
            .iter()
            .any(|t| t.starts_with("-force") || *t == "-fo" || *t == "/q" || *t == "/f");
        if has_recurse && has_force {
            return true;
        }
    }

    // Disk formatting / raw block writes
    lower.contains("format-volume")
        || lower.starts_with("format ")
        || lower.contains("mkfs.")
        || lower.contains("dd if=")
}

fn is_git_force_or_hard_reset(lower: &str, tokens: &[&str]) -> bool {
    if !tokens.contains(&"git") {
        return false;
    }
    if tokens.contains(&"push")
        && tokens.iter().any(|t| {
            *t == "--force"
                || *t == "-f"
                || t.starts_with("--force-with-lease")
                || (*t != "--" && t.starts_with('+') && t.contains(':'))
        })
    {
        return true;
    }
    if tokens.contains(&"reset") && tokens.contains(&"--hard") {
        return true;
    }
    if tokens.contains(&"clean")
        && tokens.iter().any(|t| {
            t.starts_with('-')
                && !t.starts_with("--")
                && t.contains('f')
                && (t.contains('d') || t.contains('x'))
        })
    {
        return true;
    }
    let _ = lower;
    false
}

fn is_destructive_sql(lower: &str) -> bool {
    lower.contains("drop table")
        || lower.contains("drop database")
        || lower.contains("drop schema")
        || lower.contains("truncate table")
}

fn is_system_or_registry_write(lower: &str, tokens: &[&str]) -> bool {
    // Windows Registry CLI & PowerShell registry providers
    if tokens.windows(2).any(|w| {
        w[0] == "reg" && matches!(w[1], "add" | "delete" | "import" | "restore" | "load")
    }) {
        return true;
    }

    let touches_reg_hive = lower.contains("hklm:")
        || lower.contains("hkcu:")
        || lower.contains("hkcr:")
        || lower.contains("hkey_local_machine")
        || lower.contains("hkey_current_user");
    let ps_reg_mutation = lower.contains("set-itemproperty")
        || lower.contains("new-itemproperty")
        || lower.contains("remove-itemproperty")
        || lower.contains("new-item ")
        || lower.contains("remove-item ");
    if touches_reg_hive && ps_reg_mutation {
        return true;
    }

    // Boot / disk / service / ACL system mutations
    if tokens
        .iter()
        .any(|t| matches!(*t, "bcdedit" | "diskpart" | "regedit"))
    {
        return true;
    }
    if tokens
        .windows(2)
        .any(|w| w[0] == "sc" && matches!(w[1], "delete" | "stop" | "config" | "create"))
    {
        return true;
    }

    // Remote script piped straight into shell interpreter
    if (lower.contains("curl ") || lower.contains("wget ") || lower.contains("iwr ") || lower.contains("invoke-webrequest"))
        && (lower.contains("| sh")
            || lower.contains("| bash")
            || lower.contains("| pwsh")
            || lower.contains("| powershell")
            || lower.contains("| iex")
            || lower.contains("| invoke-expression"))
    {
        return true;
    }

    // Writes targeting OS directories
    let has_redirect_or_write = lower.contains('>')
        || lower.contains("set-content")
        || lower.contains("out-file")
        || lower.contains("copy-item")
        || lower.contains("move-item")
        || tokens.contains(&"cp")
        || tokens.contains(&"mv")
        || tokens.contains(&"tee");
    if has_redirect_or_write && is_critical_system_path(lower) {
        return true;
    }

    false
}

fn is_critical_system_path(lower: &str) -> bool {
    let norm = lower.replace('/', "\\");
    norm.contains("c:\\windows\\")
        || norm.ends_with("c:\\windows")
        || norm.contains("\\system32\\")
        || norm.contains("\\syswow64\\")
        || lower.starts_with("/etc/")
        || lower.contains(" /etc/")
        || lower.starts_with("/boot/")
        || lower.contains(" /boot/")
        || lower.starts_with("/usr/bin/")
        || lower.starts_with("/sbin/")
}

fn is_git_push_or_publish(lower: &str, tokens: &[&str]) -> bool {
    if tokens.contains(&"git") && tokens.contains(&"push") {
        return true;
    }
    if tokens.windows(2).any(|w| {
        (w[0] == "cargo" && w[1] == "publish")
            || (w[0] == "npm" && w[1] == "publish")
            || (w[0] == "pnpm" && w[1] == "publish")
            || (w[0] == "yarn" && w[1] == "publish")
            || (w[0] == "gh" && w[1] == "repo" ) && lower.contains("delete")
    }) {
        return true;
    }
    false
}

fn contains_secret_path(lower: &str) -> bool {
    for segment in lower.split(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '/' | '\\' | ';' | ',' | '=')
    }) {
        if segment.is_empty() {
            continue;
        }
        if segment == ".env"
            || (segment.starts_with(".env.") && segment != ".env.example" && segment != ".env.sample" && segment != ".env.template")
            || segment.ends_with(".pem")
            || segment.ends_with(".key")
            || segment.ends_with(".pfx")
            || segment.ends_with(".p12")
            || segment == "id_rsa"
            || segment == "id_ed25519"
            || segment == "id_ecdsa"
            || segment == "credentials.json"
            || segment == "secrets.json"
            || segment == "secrets.yaml"
            || segment == "secrets.yml"
            || segment == ".npmrc"
            || segment == ".pypirc"
            || segment == ".netrc"
        {
            return true;
        }
    }
    lower.contains(".aws/credentials")
        || lower.contains(".aws\\credentials")
        || lower.contains("/.ssh/")
        || lower.contains("\\.ssh\\")
}

fn is_file_delete_command(_lower: &str, tokens: &[&str]) -> bool {
    tokens.iter().any(|t| {
        matches!(
            *t,
            "rm"
                | "remove-item"
                | "ri"
                | "del"
                | "erase"
                | "unlink"
                | "rmdir"
                | "rd"
                | "taskkill"
                | "stop-process"
                | "pkill"
                | "killall"
        )
    })
}

fn is_package_install(_lower: &str, tokens: &[&str]) -> bool {
    for pair in tokens.windows(2) {
        match (pair[0], pair[1]) {
            ("npm" | "pnpm" | "yarn" | "bun", "install" | "i" | "add" | "update") => return true,
            ("cargo", "install" | "add") => return true,
            ("pip" | "pip3", "install") => return true,
            ("uv", "add" | "pip") => return true,
            ("winget" | "choco" | "scoop" | "brew" | "apt" | "apt-get", "install") => return true,
            ("go", "install" | "get") => return true,
            _ => {}
        }
    }
    false
}

fn is_network_command(_lower: &str, tokens: &[&str]) -> bool {
    tokens.iter().any(|t| {
        matches!(
            *t,
            "curl"
                | "curl.exe"
                | "wget"
                | "invoke-webrequest"
                | "invoke-restmethod"
                | "iwr"
                | "irm"
                | "ssh"
                | "scp"
                | "sftp"
                | "rsync"
                | "nc"
                | "ncat"
                | "netcat"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_low_risk_commands_and_reads() {
        assert_eq!(classify_command("cargo test --all").level, RiskLevel::Low);
        assert_eq!(classify_command("npm test").level, RiskLevel::Low);
        assert_eq!(classify_command("git status").level, RiskLevel::Low);
        assert_eq!(
            classify_tool_call("read_file", None, Some(&json!({"Path": "src/lib.rs"}))).level,
            RiskLevel::Low
        );
    }

    #[test]
    fn classifies_medium_risk_installs_and_network() {
        assert_eq!(classify_command("npm install axios").level, RiskLevel::Medium);
        assert_eq!(classify_command("cargo add serde").level, RiskLevel::Medium);
        assert_eq!(
            classify_command("curl https://example.com/api").level,
            RiskLevel::Medium
        );
        assert_eq!(
            classify_command("Invoke-RestMethod https://example.com").level,
            RiskLevel::Medium
        );
    }

    #[test]
    fn classifies_high_risk_push_delete_and_secrets() {
        assert_eq!(classify_command("git push origin main").level, RiskLevel::High);
        assert_eq!(classify_command("rm temp.txt").level, RiskLevel::High);
        assert_eq!(classify_command("cat .env.production").level, RiskLevel::High);
        assert_eq!(
            classify_tool_call("edit_file", None, Some(&json!({"Path": "config/.env"}))).level,
            RiskLevel::High
        );
        // .env.example is safe documentation, not a real secret!
        assert_eq!(
            classify_tool_call("read_file", None, Some(&json!({"Path": ".env.example"}))).level,
            RiskLevel::Low
        );
    }

    #[test]
    fn classifies_critical_destructive_commands() {
        assert_eq!(classify_command("rm -rf ./build").level, RiskLevel::Critical);
        assert_eq!(
            classify_command("Remove-Item -Path ./dist -Recurse -Force").level,
            RiskLevel::Critical
        );
        assert_eq!(
            classify_command("git push --force origin main").level,
            RiskLevel::Critical
        );
        assert_eq!(
            classify_command("git reset --hard HEAD~1").level,
            RiskLevel::Critical
        );
        assert_eq!(
            classify_command("psql -c \"DROP TABLE users;\"").level,
            RiskLevel::Critical
        );
        assert_eq!(
            classify_command("reg add HKCU\\Software\\Test /v Foo /d Bar").level,
            RiskLevel::Critical
        );
    }
}
