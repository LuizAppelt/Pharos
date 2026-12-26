/// Detects whether the current foreground application on Windows is running fullscreen
/// (e.g. a fullscreen video player or game) so Pharos can auto-hide cleanly.
#[cfg(windows)]
pub fn is_foreground_fullscreen() -> bool {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowRect, IsIconic,
        IsWindowVisible,
    };

    unsafe {
        let fg: HWND = GetForegroundWindow();
        if fg.is_null() || fg == GetDesktopWindow() || fg == GetShellWindow() {
            return false;
        }
        if IsWindowVisible(fg) == 0 || IsIconic(fg) != 0 {
            return false;
        }

        let mut win_rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(fg, &mut win_rect) == 0 {
            return false;
        }

        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY);
        if mon.is_null() {
            return false;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dwFlags: 0,
        };
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return false;
        }

        let m = mi.rcMonitor;
        win_rect.left <= m.left
            && win_rect.top <= m.top
            && win_rect.right >= m.right
            && win_rect.bottom >= m.bottom
    }
}

#[cfg(not(windows))]
pub fn is_foreground_fullscreen() -> bool {
    false
}

/// Returns the global mouse cursor position normalized into `[-1.0..1.0, -1.0..1.0]` relative
/// to the top-center anchor of the primary monitor so the 3D Pharos orb subtly tracks the pointer
/// even as the cursor approaches the top of the screen.
#[cfg(windows)]
pub fn normalized_cursor_near_top_center() -> Option<[f32; 2]> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
    };

    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return None;
        }
        let screen_w = GetSystemMetrics(SM_CXSCREEN).max(1) as f32;
        let screen_h = GetSystemMetrics(SM_CYSCREEN).max(1) as f32;
        let anchor_x = screen_w * 0.5;
        let anchor_y = 24.0_f32;
        let dx = ((pt.x as f32 - anchor_x) / (screen_w * 0.35)).clamp(-1.0, 1.0);
        let dy = ((pt.y as f32 - anchor_y) / (screen_h * 0.35)).clamp(-1.0, 1.0);
        Some([dx, dy])
    }
}

#[cfg(not(windows))]
pub fn normalized_cursor_near_top_center() -> Option<[f32; 2]> {
    None
}
