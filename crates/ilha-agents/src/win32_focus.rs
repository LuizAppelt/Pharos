use crate::types::{AgentKind, AgentSession};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Metadata about a top-level visible OS window discovered during enumeration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowCandidate {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
}

/// Successful match chosen for focusing an agent's terminal or IDE window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowMatch {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub score: u32,
}

/// Search query constructed from an `AgentSession` to locate its terminal/IDE window.
#[derive(Debug, Clone)]
pub struct WindowSearchQuery {
    pub agent: AgentKind,
    pub workspace_name: Option<String>,
    pub pid: Option<u32>,
}

impl WindowSearchQuery {
    pub fn from_session(session: &AgentSession) -> Self {
        Self {
            agent: session.agent.clone(),
            workspace_name: session.workspace_name().map(str::to_string),
            pid: session.pid,
        }
    }
}

/// Typed errors returned by the Win32 terminal/IDE jumper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusError {
    SessionNotFound(String),
    NoMatchingWindow,
    InvalidWindowHandle(isize),
    Win32ActivationFailed(isize),
    UnsupportedPlatform,
}

impl fmt::Display for FocusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SessionNotFound(id) => write!(f, "agent session '{id}' not found"),
            Self::NoMatchingWindow => write!(f, "no visible terminal or IDE window matched session"),
            Self::InvalidWindowHandle(h) => write!(f, "window handle {h} is no longer valid"),
            Self::Win32ActivationFailed(h) => write!(f, "failed to foreground window handle {h}"),
            Self::UnsupportedPlatform => write!(f, "Win32 focus is only supported on Windows"),
        }
    }
}

impl std::error::Error for FocusError {}

/// Pure-Rust deterministic scorer picking the best candidate window for a session.
pub fn select_best_window(
    candidates: &[WindowCandidate],
    query: &WindowSearchQuery,
) -> Option<WindowMatch> {
    let ws_lower = query
        .workspace_name
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let keywords = query.agent.window_title_keywords();
    let mut best: Option<WindowMatch> = None;

    for cand in candidates {
        let title_lower = cand.title.trim().to_ascii_lowercase();
        if title_lower.is_empty() {
            continue;
        }

        let mut score = 0u32;

        // 1. Direct PID match is strongest signal
        if let Some(target_pid) = query.pid {
            if target_pid != 0 && cand.pid == target_pid {
                score += 100;
            }
        }

        // 2. Workspace folder basename match in title (e.g. "ilha - Visual Studio Code")
        if let Some(ref ws) = ws_lower {
            if title_contains_word_or_segment(&title_lower, ws) {
                score += 60;
            } else if title_lower.contains(ws.as_str()) {
                score += 40;
            }
        }

        // 3. Agent-specific IDE / terminal title keywords
        for (idx, kw) in keywords.iter().enumerate() {
            if title_lower.contains(kw) {
                // Earlier keywords in the preset list are more specific to the agent
                let bonus = 30u32.saturating_sub((idx as u32) * 3).max(10);
                score += bonus;
                break;
            }
        }

        if score == 0 {
            continue;
        }

        let replace = match &best {
            None => true,
            Some(curr) => score > curr.score,
        };
        if replace {
            best = Some(WindowMatch {
                hwnd: cand.hwnd,
                pid: cand.pid,
                title: cand.title.clone(),
                score,
            });
        }
    }

    best
}

fn title_contains_word_or_segment(title_lower: &str, needle: &str) -> bool {
    title_lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .any(|seg| seg == needle)
}

/// Enumerates all visible top-level windows with non-empty titles (excluding Ilha's own PID).
#[cfg(windows)]
pub fn enumerate_visible_windows() -> Vec<WindowCandidate> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible,
    };

    struct EnumContext {
        self_pid: u32,
        out: Vec<WindowCandidate>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if lparam == 0 {
                return 0;
            }
            // SAFETY: `lparam` points to `EnumContext` alive on the caller's stack for the
            // synchronous duration of `EnumWindows`, and `hwnd` is supplied by the OS.
            unsafe {
                if IsWindowVisible(hwnd) == 0 {
                    return 1;
                }
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, &mut pid);
                let ctx = &mut *(lparam as *mut EnumContext);
                if pid == ctx.self_pid {
                    return 1;
                }

                let len = GetWindowTextLengthW(hwnd);
                if len <= 0 {
                    return 1;
                }

                let mut buf = vec![0u16; (len as usize) + 1];
                let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
                if copied > 0 {
                    let title = String::from_utf16_lossy(&buf[..copied as usize])
                        .trim()
                        .to_string();
                    if !title.is_empty() {
                        ctx.out.push(WindowCandidate {
                            hwnd: hwnd as isize,
                            pid,
                            title,
                        });
                    }
                }
                1
            }
        }));
        res.unwrap_or(0)
    }

    let mut ctx = EnumContext {
        self_pid: std::process::id(),
        out: Vec::new(),
    };
    let ptr = (&mut ctx as *mut EnumContext) as LPARAM;
    // SAFETY: `enum_proc` catches panics and only mutates `ctx` synchronously on this thread.
    unsafe {
        let _ = EnumWindows(Some(enum_proc), ptr);
    }
    ctx.out
}

#[cfg(not(windows))]
pub fn enumerate_visible_windows() -> Vec<WindowCandidate> {
    Vec::new()
}

/// Restores (if minimized) and brings the target `hwnd` to the foreground on Windows.
#[cfg(windows)]
pub fn activate_window_hwnd(hwnd_val: isize) -> Result<(), FocusError> {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow,
        SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };

    if hwnd_val == 0 {
        return Err(FocusError::InvalidWindowHandle(0));
    }
    let hwnd = hwnd_val as HWND;

    // SAFETY: All Win32 window handle queries validate `IsWindow` first and ignore benign OS refusals.
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err(FocusError::InvalidWindowHandle(hwnd_val));
        }

        if IsIconic(hwnd) != 0 {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }

        let _ = BringWindowToTop(hwnd);
        if SetForegroundWindow(hwnd) != 0 {
            return Ok(());
        }

        // Fallback when Windows foreground lock restricts background window activation:
        let fg = GetForegroundWindow();
        if !fg.is_null() {
            let fg_tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
            let cur_tid = GetCurrentThreadId();
            if fg_tid != 0 && cur_tid != 0 && fg_tid != cur_tid {
                let attached = AttachThreadInput(cur_tid, fg_tid, 1) != 0;
                let _ = BringWindowToTop(hwnd);
                let ok = SetForegroundWindow(hwnd) != 0;
                if attached {
                    let _ = AttachThreadInput(cur_tid, fg_tid, 0);
                }
                if ok {
                    return Ok(());
                }
            }
        }
    }

    Err(FocusError::Win32ActivationFailed(hwnd_val))
}

#[cfg(not(windows))]
pub fn activate_window_hwnd(_hwnd_val: isize) -> Result<(), FocusError> {
    Err(FocusError::UnsupportedPlatform)
}

/// Finds the best visible OS window matching `session` and brings it to the foreground.
pub fn focus_agent_window(session: &AgentSession) -> Result<WindowMatch, FocusError> {
    let candidates = enumerate_visible_windows();
    let query = WindowSearchQuery::from_session(session);
    let matched = select_best_window(&candidates, &query).ok_or(FocusError::NoMatchingWindow)?;
    activate_window_hwnd(matched.hwnd)?;
    Ok(matched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_workspace_and_agent_window_accurately() {
        let candidates = vec![
            WindowCandidate {
                hwnd: 101,
                pid: 2000,
                title: "Spotify Premium".to_string(),
            },
            WindowCandidate {
                hwnd: 202,
                pid: 3050,
                title: "other-repo - Visual Studio Code".to_string(),
            },
            WindowCandidate {
                hwnd: 303,
                pid: 4100,
                title: "ilha - Antigravity".to_string(),
            },
        ];

        let query = WindowSearchQuery {
            agent: AgentKind::Antigravity,
            workspace_name: Some("ilha".to_string()),
            pid: None,
        };

        let best = select_best_window(&candidates, &query).expect("should match window");
        assert_eq!(best.hwnd, 303);
        assert!(best.score >= 80);
    }

    #[test]
    fn prioritizes_exact_pid_match() {
        let candidates = vec![
            WindowCandidate {
                hwnd: 10,
                pid: 8888,
                title: "Windows PowerShell".to_string(),
            },
            WindowCandidate {
                hwnd: 20,
                pid: 9999,
                title: "claude - Windows Terminal".to_string(),
            },
        ];

        let query = WindowSearchQuery {
            agent: AgentKind::ClaudeCode,
            workspace_name: None,
            pid: Some(8888),
        };

        let best = select_best_window(&candidates, &query).expect("should match pid");
        assert_eq!(best.hwnd, 10);
    }

    #[test]
    fn enumerates_windows_without_panicking() {
        let _windows = enumerate_visible_windows();
    }
}
