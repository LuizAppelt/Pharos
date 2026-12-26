//! `ilha-hook` — ultra-fast local hook CLI for the Ilha Dynamic Island.
//!
//! Subcommands:
//! - `ilha-hook antigravity [--event <name>] [--ask-all]`
//! - `ilha-hook claude [--event <name>] [--ask-all]`
//! - `ilha-hook generic --agent <name> [--event <start|work|ask|stop|error|idle|end>] ...`
//! - `ilha-hook install [--target-dir <dir>] [--dry-run] [--antigravity-only|--claude-only]`
//! - `ilha-hook uninstall [--target-dir <dir>] [--dry-run]`
//!
//! Always fails open when the Ilha IPC server is offline so user agents never stall.

use ilha_agents::hooks::{
    env_ask_all, run_antigravity_hook, run_claude_hook, run_generic_hook, GenericHookArgs,
    HookOptions, HookTransport, IpcHookTransport, OfflineTransport,
};
use ilha_agents::installer::{default_home_dir, install_hooks, uninstall_hooks, InstallOptions};
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

fn read_stdin_all() -> String {
    let mut buf = String::new();
    let _ = std::io::stdin().read_to_string(&mut buf);
    buf
}

fn build_transport() -> Box<dyn HookTransport> {
    match IpcHookTransport::from_env() {
        Ok(t) => Box::new(t),
        Err(_) => Box::new(OfflineTransport),
    }
}

fn take_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn parse_hook_options(args: &[String]) -> Result<HookOptions, String> {
    let mut opts = HookOptions {
        ask_all: env_ask_all(),
        event_override: None,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ask-all" => opts.ask_all = true,
            "--event" => opts.event_override = Some(take_value(args, &mut i, "--event")?),
            _ => {}
        }
        i += 1;
    }
    Ok(opts)
}

fn parse_generic(args: &[String]) -> Result<(GenericHookArgs, HookOptions), String> {
    let mut g = GenericHookArgs::default();
    let mut opts = HookOptions {
        ask_all: env_ask_all(),
        event_override: None,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--agent" => g.agent = take_value(args, &mut i, "--agent")?,
            "--event" => g.event = Some(take_value(args, &mut i, "--event")?),
            "--session-id" | "--session" => g.session_id = Some(take_value(args, &mut i, "--session-id")?),
            "--cwd" => g.cwd = Some(take_value(args, &mut i, "--cwd")?),
            "--command" => g.command = Some(take_value(args, &mut i, "--command")?),
            "--tool" => g.tool = Some(take_value(args, &mut i, "--tool")?),
            "--message" => g.message = Some(take_value(args, &mut i, "--message")?),
            "--model" => g.model = Some(take_value(args, &mut i, "--model")?),
            "--transcript" => g.transcript = Some(take_value(args, &mut i, "--transcript")?),
            "--ask-all" => opts.ask_all = true,
            other if !other.starts_with('-') && g.payload.is_none() => {
                g.payload = Some(other.to_string());
            }
            _ => {}
        }
        i += 1;
    }
    if g.agent.trim().is_empty() {
        g.agent = "custom".to_string();
    }
    Ok((g, opts))
}

fn parse_install_options(args: &[String]) -> Result<InstallOptions, String> {
    let mut home_dir: Option<PathBuf> = None;
    let mut hook_exe: Option<PathBuf> = None;
    let mut dry_run = false;
    let mut antigravity = true;
    let mut claude = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--target-dir" | "--home" => {
                home_dir = Some(PathBuf::from(take_value(args, &mut i, "--target-dir")?));
            }
            "--hook-exe" => {
                hook_exe = Some(PathBuf::from(take_value(args, &mut i, "--hook-exe")?));
            }
            "--dry-run" => dry_run = true,
            "--antigravity-only" => {
                antigravity = true;
                claude = false;
            }
            "--claude-only" => {
                antigravity = false;
                claude = true;
            }
            other => return Err(format!("unknown flag: {other}")),
        }
        i += 1;
    }
    let home_dir = home_dir
        .or_else(default_home_dir)
        .ok_or_else(|| "could not determine home directory; pass --target-dir".to_string())?;
    let hook_exe = hook_exe
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("ilha-hook"));
    Ok(InstallOptions {
        home_dir,
        hook_exe,
        dry_run,
        antigravity,
        claude,
    })
}

fn print_report(action: &str, report: &ilha_agents::InstallReport) {
    let prefix = if report.dry_run { " [dry-run]" } else { "" };
    for file in &report.files {
        let status = if !file.changed {
            "unchanged"
        } else if report.dry_run {
            "would update"
        } else if file.existed {
            "updated"
        } else {
            "created"
        };
        println!("{action}{prefix}: {status} {}", file.path.display());
        if let Some(bak) = &file.backup_path {
            println!("  backup: {}", bak.display());
        }
    }
}

fn print_usage() {
    eprintln!(
        "usage:\n  \
         ilha-hook antigravity [--event <name>] [--ask-all]\n  \
         ilha-hook claude [--event <name>] [--ask-all]\n  \
         ilha-hook generic --agent <name> [--event <start|work|ask|stop|error|idle|end>] [options] [json]\n  \
         ilha-hook install [--target-dir <dir>] [--dry-run] [--antigravity-only|--claude-only]\n  \
         ilha-hook uninstall [--target-dir <dir>] [--dry-run]"
    );
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((cmd, rest)) = args.split_first() else {
        print_usage();
        return ExitCode::from(1);
    };

    match cmd.as_str() {
        "antigravity" => {
            let opts = match parse_hook_options(rest) {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("ilha-hook: {e}");
                    println!("{}", ilha_agents::hooks::ANTIGRAVITY_ALLOW_JSON);
                    return ExitCode::SUCCESS;
                }
            };
            let stdin = read_stdin_all();
            let transport = build_transport();
            let out = run_antigravity_hook(&stdin, transport.as_ref(), &opts);
            println!("{}", out.stdout);
            ExitCode::from(out.exit_code as u8)
        }
        "claude" => {
            let opts = match parse_hook_options(rest) {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("ilha-hook: {e}");
                    println!("{}", ilha_agents::hooks::EMPTY_JSON);
                    return ExitCode::SUCCESS;
                }
            };
            let stdin = read_stdin_all();
            let transport = build_transport();
            let out = run_claude_hook(&stdin, transport.as_ref(), &opts);
            println!("{}", out.stdout);
            ExitCode::from(out.exit_code as u8)
        }
        "generic" => {
            let (g, opts) = match parse_generic(rest) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("ilha-hook: {e}");
                    return ExitCode::from(1);
                }
            };
            let transport = build_transport();
            let out = run_generic_hook(&g, transport.as_ref(), &opts);
            println!("{}", out.stdout);
            ExitCode::from(out.exit_code as u8)
        }
        "install" => {
            let opts = match parse_install_options(rest) {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("ilha-hook: {e}");
                    return ExitCode::from(1);
                }
            };
            match install_hooks(&opts) {
                Ok(report) => {
                    print_report("install", &report);
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("ilha-hook install failed: {e}");
                    ExitCode::from(1)
                }
            }
        }
        "uninstall" => {
            let opts = match parse_install_options(rest) {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("ilha-hook: {e}");
                    return ExitCode::from(1);
                }
            };
            match uninstall_hooks(&opts) {
                Ok(report) => {
                    print_report("uninstall", &report);
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("ilha-hook uninstall failed: {e}");
                    ExitCode::from(1)
                }
            }
        }
        "-h" | "--help" | "help" => {
            print_usage();
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("ilha-hook: unknown subcommand '{other}'");
            print_usage();
            ExitCode::from(1)
        }
    }
}
