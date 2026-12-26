use crate::error::RunnerError;
use std::collections::VecDeque;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Win32 process creation flag `CREATE_NO_WINDOW` (`0x08000000`).
///
/// Always applied on Windows when spawning `gh`, `git`, or browser helpers so
/// background polling and island quick actions NEVER flash a console window.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Default per-command execution timeout (15 seconds) so a wedged `gh` or `git`
/// subprocess can never stall the background worker.
pub const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

/// Specification of a single external CLI invocation (`git`, `gh`, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub envs: Vec<(String, String)>,
}

impl CommandSpec {
    pub fn new(program: impl Into<String>, args: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            cwd: None,
            envs: Vec::new(),
        }
    }

    pub fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.envs.push((key.into(), value.into()));
        self
    }
}

/// Captured stdout, stderr, and exit code from a completed command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub fn success(stdout: impl Into<String>) -> Self {
        Self {
            exit_code: Some(0),
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    pub fn failure(exit_code: i32, stderr: impl Into<String>) -> Self {
        Self {
            exit_code: Some(exit_code),
            stdout: String::new(),
            stderr: stderr.into(),
        }
    }

    pub fn is_success(&self) -> bool {
        self.exit_code == Some(0)
    }
}

/// Abstraction over external CLI execution (`git`, `gh`, `rundll32`) enabling
/// 100% deterministic unit tests and safe `CREATE_NO_WINDOW` subprocess execution.
pub trait CommandRunner: Send + Sync {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunnerError>;
}

/// Production [`CommandRunner`] executing real OS processes without flashing
/// console windows on Windows (`CREATE_NO_WINDOW = 0x08000000`).
#[derive(Debug, Clone)]
pub struct ProcessCommandRunner {
    timeout: Duration,
}

impl Default for ProcessCommandRunner {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_COMMAND_TIMEOUT,
        }
    }
}

impl ProcessCommandRunner {
    pub fn new(timeout: Duration) -> Self {
        Self { timeout }
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Builds an OS [`Command`] configured with `CREATE_NO_WINDOW` on Windows
    /// and non-interactive Git/GitHub CLI environment variables.
    pub fn build_os_command(&self, spec: &CommandSpec) -> Command {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args);

        if let Some(cwd) = &spec.cwd {
            cmd.current_dir(cwd);
        }

        // Prevent `git` or `gh` from ever blocking on interactive credential prompts.
        cmd.env("GH_PROMPT_DISABLED", "1");
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.env("GCM_INTERACTIVE", "never");
        cmd.env("NO_COLOR", "1");

        for (k, v) in &spec.envs {
            cmd.env(k, v);
        }

        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        cmd
    }
}

impl CommandRunner for ProcessCommandRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunnerError> {
        let mut cmd = self.build_os_command(spec);

        let mut child = cmd.spawn().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                RunnerError::ProgramNotFound {
                    program: spec.program.clone(),
                }
            } else {
                RunnerError::Io {
                    program: spec.program.clone(),
                    message: err.to_string(),
                }
            }
        })?;

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let timeout = self.timeout;
        let program_name = spec.program.clone();

        std::thread::scope(|scope| {
            let stdout_handle = scope.spawn(move || -> Vec<u8> {
                let mut buf = Vec::new();
                if let Some(mut out) = stdout_pipe {
                    let _ = out.read_to_end(&mut buf);
                }
                buf
            });

            let stderr_handle = scope.spawn(move || -> Vec<u8> {
                let mut buf = Vec::new();
                if let Some(mut err_stream) = stderr_pipe {
                    let _ = err_stream.read_to_end(&mut buf);
                }
                buf
            });

            let deadline = Instant::now() + timeout;
            let status = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Ok(status),
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            break Err(RunnerError::Timeout {
                                program: program_name.clone(),
                                timeout_ms: timeout.as_millis() as u64,
                            });
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(err) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(RunnerError::Io {
                            program: program_name.clone(),
                            message: err.to_string(),
                        });
                    }
                }
            }?;

            let stdout_bytes = stdout_handle.join().unwrap_or_default();
            let stderr_bytes = stderr_handle.join().unwrap_or_default();

            Ok(CommandOutput {
                exit_code: status.code(),
                stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
                stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
            })
        })
    }
}

type MatcherFn = Box<dyn Fn(&CommandSpec) -> bool + Send + Sync>;

struct MockRule {
    matcher: MatcherFn,
    response: Result<CommandOutput, RunnerError>,
    remaining_uses: Option<usize>,
}

/// Deterministic mock [`CommandRunner`] for unit and integration testing.
///
/// Supports both FIFO queued responses and predicate-matched rules, while recording
/// every [`CommandSpec`] executed for assertion.
#[derive(Default)]
pub struct MockCommandRunner {
    state: Mutex<MockRunnerState>,
}

#[derive(Default)]
struct MockRunnerState {
    queued: VecDeque<Result<CommandOutput, RunnerError>>,
    rules: Vec<MockRule>,
    recorded: Vec<CommandSpec>,
}

impl MockCommandRunner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes a response onto the FIFO queue (consumed before predicate rules).
    pub fn push_response(&self, response: Result<CommandOutput, RunnerError>) {
        if let Ok(mut guard) = self.state.lock() {
            guard.queued.push_back(response);
        }
    }

    /// Registers a reusable rule matching `program` and a slice of expected `args` prefix/equality.
    pub fn on_command(
        &self,
        program: impl Into<String>,
        expected_args: impl IntoIterator<Item = impl Into<String>>,
        response: Result<CommandOutput, RunnerError>,
    ) {
        let prog = program.into();
        let args_vec: Vec<String> = expected_args.into_iter().map(Into::into).collect();
        self.on_match(
            move |spec| spec.program == prog && spec.args == args_vec,
            response,
        );
    }

    /// Registers a reusable rule using a custom predicate on [`CommandSpec`].
    pub fn on_match<F>(&self, predicate: F, response: Result<CommandOutput, RunnerError>)
    where
        F: Fn(&CommandSpec) -> bool + Send + Sync + 'static,
    {
        if let Ok(mut guard) = self.state.lock() {
            guard.rules.push(MockRule {
                matcher: Box::new(predicate),
                response,
                remaining_uses: None,
            });
        }
    }

    /// Registers a rule that matches at most `uses` times before falling through.
    pub fn on_match_times<F>(
        &self,
        uses: usize,
        predicate: F,
        response: Result<CommandOutput, RunnerError>,
    ) where
        F: Fn(&CommandSpec) -> bool + Send + Sync + 'static,
    {
        if let Ok(mut guard) = self.state.lock() {
            guard.rules.push(MockRule {
                matcher: Box::new(predicate),
                response,
                remaining_uses: Some(uses),
            });
        }
    }

    /// Returns a clone of all [`CommandSpec`]s invoked so far, in call order.
    pub fn recorded_commands(&self) -> Vec<CommandSpec> {
        self.state
            .lock()
            .map(|g| g.recorded.clone())
            .unwrap_or_default()
    }

    /// Clears recorded command history.
    pub fn clear_recorded(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.recorded.clear();
        }
    }
}

impl CommandRunner for MockCommandRunner {
    fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, RunnerError> {
        let mut guard = self.state.lock().map_err(|_| RunnerError::Io {
            program: spec.program.clone(),
            message: "mock runner mutex poisoned".to_string(),
        })?;

        guard.recorded.push(spec.clone());

        if let Some(queued) = guard.queued.pop_front() {
            return queued;
        }

        // Search rules in reverse registration order so newer overrides win.
        for rule in guard.rules.iter_mut().rev() {
            if rule.remaining_uses == Some(0) {
                continue;
            }
            if (rule.matcher)(spec) {
                if let Some(rem) = &mut rule.remaining_uses {
                    *rem = rem.saturating_sub(1);
                }
                return rule.response.clone();
            }
        }

        Err(RunnerError::Io {
            program: spec.program.clone(),
            message: format!(
                "unexpected mock command: {} {}",
                spec.program,
                spec.args.join(" ")
            ),
        })
    }
}
