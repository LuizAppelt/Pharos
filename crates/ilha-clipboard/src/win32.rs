use crate::dib::{dib_to_png, png_to_dib};
use crate::error::ClipboardError;
use crate::privacy::{
    ClipboardPrivacySnapshot, PrivacyBlockReason, PrivacyDecision, SourceAppInfo,
    FMT_CAN_INCLUDE_IN_CLIPBOARD_HISTORY, FMT_CLIPBOARD_VIEWER_IGNORE,
    FMT_EXCLUDE_MONITOR_PROCESSING,
};
use crate::store::{ClipboardEntry, ClipboardKind, ClipboardPayload, ClipboardStore};

/// Standard Win32 clipboard format IDs.
pub const CF_DIB_FORMAT: u32 = 8;
pub const CF_UNICODETEXT_FORMAT: u32 = 13;
pub const CF_HDROP_FORMAT: u32 = 15;

/// Encodes a Rust UTF-8 string into a NUL-terminated UTF-16LE byte buffer for `CF_UNICODETEXT`.
pub fn encode_unicodetext_bytes(text: &str) -> Vec<u8> {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let mut bytes = Vec::with_capacity(units.len() * 2);
    for u in units {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    bytes
}

/// Decodes a UTF-16LE `CF_UNICODETEXT` byte slice up to the first NUL code unit.
pub fn decode_unicodetext_bytes(raw: &[u8]) -> String {
    let unit_count = raw.len() / 2;
    let mut units = Vec::with_capacity(unit_count);
    for i in 0..unit_count {
        let u = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units)
}

/// Builds a standard Win32 `CF_HDROP` (`DROPFILES` 20-byte header + UTF-16LE double-NUL file list) buffer.
pub fn encode_hdrop_bytes(paths: &[String]) -> Result<Vec<u8>, ClipboardError> {
    if paths.is_empty() {
        return Err(ClipboardError::InvalidPayload(
            "Cannot build CF_HDROP from empty file list".to_string(),
        ));
    }
    let mut utf16_units: Vec<u16> = Vec::new();
    for path in paths {
        let trimmed = path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(ClipboardError::InvalidPayload(
                "Invalid empty or NUL-containing path in CF_HDROP list".to_string(),
            ));
        }
        utf16_units.extend(trimmed.encode_utf16());
        utf16_units.push(0);
    }
    // Trailing extra NUL terminator marking end of list
    utf16_units.push(0);

    let mut buf = Vec::with_capacity(20 + utf16_units.len() * 2);
    buf.extend_from_slice(&20u32.to_le_bytes()); // pFiles = sizeof(DROPFILES) = 20
    buf.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    buf.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    buf.extend_from_slice(&0i32.to_le_bytes()); // fNC = FALSE
    buf.extend_from_slice(&1i32.to_le_bytes()); // fWide = TRUE (UTF-16LE)
    for u in utf16_units {
        buf.extend_from_slice(&u.to_le_bytes());
    }
    Ok(buf)
}

/// Parses a Win32 `CF_HDROP` (`DROPFILES`) byte buffer back into file path strings.
pub fn decode_hdrop_bytes(buf: &[u8]) -> Result<Vec<String>, ClipboardError> {
    if buf.len() < 20 {
        return Err(ClipboardError::InvalidPayload(
            "CF_HDROP buffer shorter than 20-byte DROPFILES header".to_string(),
        ));
    }
    let p_files = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let f_wide = i32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]) != 0;
    if p_files < 20 || p_files >= buf.len() {
        return Err(ClipboardError::InvalidPayload(format!(
            "Invalid DROPFILES pFiles offset: {p_files}"
        )));
    }

    let tail = &buf[p_files..];
    let mut paths = Vec::new();
    if f_wide {
        let mut current = Vec::new();
        for chunk in tail.chunks_exact(2) {
            let u = u16::from_le_bytes([chunk[0], chunk[1]]);
            if u == 0 {
                if current.is_empty() {
                    break;
                }
                paths.push(String::from_utf16_lossy(&current));
                current.clear();
            } else {
                current.push(u);
            }
        }
    } else {
        for part in tail.split(|&b| b == 0) {
            if part.is_empty() {
                break;
            }
            paths.push(String::from_utf8_lossy(part).into_owned());
        }
    }
    Ok(paths)
}

/// Outcome of a single [`ClipboardMonitor::poll_once`] check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollOutcome {
    /// `GetClipboardSequenceNumber()` has not changed since the previous poll.
    Unchanged,
    /// Clipboard changed, but did not contain supported non-empty text/image/file data.
    EmptyOrUnsupported,
    /// Clipboard update was blocked by the password-manager / privacy shield.
    Blocked(PrivacyBlockReason),
    /// Clipboard content was captured (inserted or deduplicated) into SQLite.
    Captured(ClipboardEntry),
}

/// Stateful Win32 clipboard watcher backed by `GetClipboardSequenceNumber()` and [`ClipboardStore`].
pub struct ClipboardMonitor {
    store: ClipboardStore,
    last_sequence_number: u32,
}

impl ClipboardMonitor {
    /// Wraps a [`ClipboardStore`] and seeds `last_sequence_number` with the current OS sequence
    /// so pre-existing clipboard data is not spuriously re-ingested on startup unless changed.
    pub fn new(store: ClipboardStore) -> Self {
        Self {
            store,
            last_sequence_number: get_clipboard_sequence_number(),
        }
    }

    /// Creates a monitor with `last_sequence_number = 0` so the very first `poll_once()` inspects
    /// whatever is currently on the clipboard.
    pub fn new_capture_initial(store: ClipboardStore) -> Self {
        Self {
            store,
            last_sequence_number: 0,
        }
    }

    pub fn store(&self) -> &ClipboardStore {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut ClipboardStore {
        &mut self.store
    }

    pub fn into_store(self) -> ClipboardStore {
        self.store
    }

    pub fn last_sequence_number(&self) -> u32 {
        self.last_sequence_number
    }

    /// Polls `GetClipboardSequenceNumber()` and captures new clipboard data if changed and safe.
    pub fn poll_once(&mut self) -> Result<PollOutcome, ClipboardError> {
        let current_seq = get_clipboard_sequence_number();
        if current_seq == self.last_sequence_number {
            return Ok(PollOutcome::Unchanged);
        }
        self.last_sequence_number = current_seq;

        let snapshot = read_system_clipboard_snapshot()?;
        match self.store.privacy_shield().evaluate(&snapshot.privacy) {
            PrivacyDecision::Blocked(reason) => return Ok(PollOutcome::Blocked(reason)),
            PrivacyDecision::Allowed => {}
        }

        let Some(payload) = snapshot.payload else {
            return Ok(PollOutcome::EmptyOrUnsupported);
        };

        let label = snapshot.source_app.display_label();
        let entry = self.store.upsert(payload, label.as_deref())?;
        Ok(PollOutcome::Captured(entry))
    }

    /// Restores historical item `id` onto the Windows clipboard, updates `last_sequence_number`
    /// so the monitor will not re-capture its own write, bumps `last_used_at`, and optionally
    /// synthesizes `Ctrl+V` paste via `SendInput`.
    pub fn select_and_restore(
        &mut self,
        id: i64,
        trigger_paste: bool,
    ) -> Result<ClipboardEntry, ClipboardError> {
        let entry = self
            .store
            .get(id)?
            .ok_or(ClipboardError::NotFound(id))?;
        restore_entry_to_clipboard(&entry)?;
        self.last_sequence_number = get_clipboard_sequence_number();
        self.store.touch(id)?;
        let refreshed = self.store.get(id)?.unwrap_or(entry);
        if trigger_paste {
            send_ctrl_v_paste()?;
        }
        Ok(refreshed)
    }
}

/// Snapshot of a single atomic read of the Windows clipboard.
#[derive(Debug)]
pub struct SystemClipboardSnapshot {
    pub privacy: ClipboardPrivacySnapshot,
    pub source_app: SourceAppInfo,
    pub payload: Option<ClipboardPayload>,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, FALSE, HANDLE, HGLOBAL, HWND};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner,
        GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_V,
    };
    use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    };

    struct ClipboardSession;

    impl ClipboardSession {
        fn open() -> Result<Self, ClipboardError> {
            for attempt in 0..6 {
                let opened = unsafe { OpenClipboard(std::ptr::null_mut()) };
                if opened != FALSE {
                    return Ok(Self);
                }
                if attempt < 5 {
                    thread::sleep(Duration::from_millis(4));
                }
            }
            Err(ClipboardError::Win32(
                "OpenClipboard failed (clipboard busy)".to_string(),
            ))
        }
    }

    impl Drop for ClipboardSession {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    struct GlobalLockGuard {
        hglobal: HGLOBAL,
        ptr: *mut c_void,
        size: usize,
    }

    impl GlobalLockGuard {
        fn lock(hglobal: HGLOBAL) -> Option<Self> {
            if hglobal.is_null() {
                return None;
            }
            let size = unsafe { GlobalSize(hglobal) };
            if size == 0 {
                return None;
            }
            let ptr = unsafe { GlobalLock(hglobal) };
            if ptr.is_null() {
                return None;
            }
            Some(Self { hglobal, ptr, size })
        }

        fn as_bytes(&self) -> &[u8] {
            unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.size) }
        }
    }

    impl Drop for GlobalLockGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = GlobalUnlock(self.hglobal);
            }
        }
    }

    struct HandleGuard(HANDLE);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    pub fn get_clipboard_sequence_number() -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }

    fn register_format_id(name: &str) -> Option<u32> {
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        wide.push(0);
        let id = unsafe { RegisterClipboardFormatW(wide.as_ptr()) };
        if id == 0 {
            None
        } else {
            Some(id)
        }
    }

    fn is_format_available(fmt: u32) -> bool {
        unsafe { IsClipboardFormatAvailable(fmt) != FALSE }
    }

    fn query_window_process_and_title(hwnd: HWND) -> (Option<String>, Option<String>) {
        if hwnd.is_null() {
            return (None, None);
        }
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        let process_name = if pid != 0 {
            query_process_image_name(pid)
        } else {
            None
        };
        let title = query_window_title(hwnd);
        (process_name, title)
    }

    fn query_process_image_name(pid: u32) -> Option<String> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid) };
        if handle.is_null() {
            return None;
        }
        let _guard = HandleGuard(handle);
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
        if ok == FALSE || size == 0 || (size as usize) > buf.len() {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..size as usize]))
    }

    fn query_window_title(hwnd: HWND) -> Option<String> {
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return None;
        }
        let capped = (len as usize).min(512);
        let mut buf = vec![0u16; capped + 1];
        let copied = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if copied <= 0 {
            return None;
        }
        let s = String::from_utf16_lossy(&buf[..copied as usize])
            .trim()
            .to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    pub fn inspect_foreground_source_app() -> SourceAppInfo {
        let fg_hwnd = unsafe { GetForegroundWindow() };
        let (proc_name, title) = query_window_process_and_title(fg_hwnd);
        SourceAppInfo::new(proc_name, title)
    }

    pub fn read_system_clipboard_snapshot() -> Result<SystemClipboardSnapshot, ClipboardError> {
        let owner_hwnd = unsafe { GetClipboardOwner() };
        let fg_hwnd = unsafe { GetForegroundWindow() };
        let (owner_proc, owner_title) = query_window_process_and_title(owner_hwnd);
        let (fg_proc, fg_title) = query_window_process_and_title(fg_hwnd);

        let source_app = SourceAppInfo::new(
            fg_proc.clone().or_else(|| owner_proc.clone()),
            fg_title.or(owner_title),
        );

        let _session = ClipboardSession::open()?;

        let has_exclude = register_format_id(FMT_EXCLUDE_MONITOR_PROCESSING)
            .map(is_format_available)
            .unwrap_or(false);
        let has_viewer_ignore = register_format_id(FMT_CLIPBOARD_VIEWER_IGNORE)
            .map(is_format_available)
            .unwrap_or(false);

        let can_include_in_history = register_format_id(FMT_CAN_INCLUDE_IN_CLIPBOARD_HISTORY)
            .filter(|&fmt| is_format_available(fmt))
            .map(|fmt| {
                let handle = unsafe { GetClipboardData(fmt) };
                if let Some(lock) = GlobalLockGuard::lock(handle) {
                    let bytes = lock.as_bytes();
                    if bytes.len() >= 4 {
                        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
                    } else if !bytes.is_empty() {
                        u32::from(bytes[0])
                    } else {
                        0
                    }
                } else {
                    0
                }
            });

        let privacy = ClipboardPrivacySnapshot {
            has_exclude_monitor_processing: has_exclude,
            can_include_in_history,
            has_clipboard_viewer_ignore: has_viewer_ignore,
            owner_process: owner_proc,
            foreground_process: fg_proc,
        };

        // Short-circuit reading sensitive payloads when any format privacy flag is set!
        if privacy.has_exclude_monitor_processing
            || privacy.can_include_in_history == Some(0)
            || privacy.has_clipboard_viewer_ignore
        {
            return Ok(SystemClipboardSnapshot {
                privacy,
                source_app,
                payload: None,
            });
        }

        let payload = if is_format_available(CF_HDROP_FORMAT) {
            read_hdrop_payload()?
        } else if is_format_available(CF_DIB_FORMAT) {
            read_dib_payload()?
        } else if is_format_available(CF_UNICODETEXT_FORMAT) {
            read_unicodetext_payload()
        } else {
            None
        };

        Ok(SystemClipboardSnapshot {
            privacy,
            source_app,
            payload,
        })
    }

    fn read_unicodetext_payload() -> Option<ClipboardPayload> {
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT_FORMAT) };
        let lock = GlobalLockGuard::lock(handle)?;
        let decoded = decode_unicodetext_bytes(lock.as_bytes());
        if decoded.is_empty() {
            None
        } else {
            Some(ClipboardPayload::Text(decoded))
        }
    }

    fn read_dib_payload() -> Result<Option<ClipboardPayload>, ClipboardError> {
        let handle = unsafe { GetClipboardData(CF_DIB_FORMAT) };
        let Some(lock) = GlobalLockGuard::lock(handle) else {
            return Ok(None);
        };
        let encoded = dib_to_png(lock.as_bytes())?;
        Ok(Some(ClipboardPayload::ImagePng {
            png_bytes: encoded.png_bytes,
            width: encoded.width,
            height: encoded.height,
        }))
    }

    fn read_hdrop_payload() -> Result<Option<ClipboardPayload>, ClipboardError> {
        let handle = unsafe { GetClipboardData(CF_HDROP_FORMAT) };
        if handle.is_null() {
            return Ok(None);
        }
        let hdrop = handle as HDROP;
        let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, std::ptr::null_mut(), 0) };
        if count == 0 {
            return Ok(None);
        }
        let mut paths = Vec::with_capacity(count as usize);
        for idx in 0..count {
            let char_len = unsafe { DragQueryFileW(hdrop, idx, std::ptr::null_mut(), 0) };
            if char_len == 0 {
                continue;
            }
            let mut buf = vec![0u16; (char_len as usize) + 1];
            let copied =
                unsafe { DragQueryFileW(hdrop, idx, buf.as_mut_ptr(), buf.len() as u32) };
            if copied > 0 && (copied as usize) < buf.len() {
                let s = String::from_utf16_lossy(&buf[..copied as usize]);
                if !s.trim().is_empty() {
                    paths.push(s);
                }
            }
        }
        if paths.is_empty() {
            Ok(None)
        } else {
            Ok(Some(ClipboardPayload::FileList(paths)))
        }
    }

    fn write_clipboard_bytes(format: u32, bytes: &[u8]) -> Result<(), ClipboardError> {
        if bytes.is_empty() {
            return Err(ClipboardError::InvalidPayload(
                "Cannot write zero-length buffer to clipboard".to_string(),
            ));
        }
        let _session = ClipboardSession::open()?;
        if unsafe { EmptyClipboard() } == FALSE {
            return Err(ClipboardError::Win32("EmptyClipboard failed".to_string()));
        }

        let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
        if hmem.is_null() {
            return Err(ClipboardError::Win32("GlobalAlloc failed".to_string()));
        }

        let dst = unsafe { GlobalLock(hmem) };
        if dst.is_null() {
            unsafe {
                let _ = GlobalFree(hmem);
            }
            return Err(ClipboardError::Win32("GlobalLock failed".to_string()));
        }

        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst as *mut u8, bytes.len());
            let _ = GlobalUnlock(hmem);
        }

        let placed = unsafe { SetClipboardData(format, hmem) };
        if placed.is_null() {
            // SetClipboardData failed, so we still own `hmem` and must free it.
            unsafe {
                let _ = GlobalFree(hmem);
            }
            return Err(ClipboardError::Win32(format!(
                "SetClipboardData(format={format}) failed"
            )));
        }

        // On success, Windows owns `hmem` — never call GlobalFree here.
        Ok(())
    }

    pub fn restore_entry_to_clipboard(entry: &ClipboardEntry) -> Result<(), ClipboardError> {
        match entry.kind {
            ClipboardKind::Text => {
                let text = entry.text_content.as_deref().ok_or_else(|| {
                    ClipboardError::InvalidPayload("Text entry missing text_content".to_string())
                })?;
                let bytes = encode_unicodetext_bytes(text);
                write_clipboard_bytes(CF_UNICODETEXT_FORMAT, &bytes)
            }
            ClipboardKind::FileList => {
                let paths = entry.file_paths();
                let bytes = encode_hdrop_bytes(&paths)?;
                write_clipboard_bytes(CF_HDROP_FORMAT, &bytes)
            }
            ClipboardKind::ImagePng => {
                let png_bytes = entry.blob_data.as_deref().ok_or_else(|| {
                    ClipboardError::InvalidPayload("ImagePng entry missing blob_data".to_string())
                })?;
                let dib_bytes = png_to_dib(png_bytes)?;
                write_clipboard_bytes(CF_DIB_FORMAT, &dib_bytes)
            }
        }
    }

    pub fn send_ctrl_v_paste() -> Result<(), ClipboardError> {
        fn make_key_input(vk: u16, flags: u32) -> INPUT {
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }
        }

        let inputs = [
            make_key_input(VK_CONTROL, 0),
            make_key_input(VK_V, 0),
            make_key_input(VK_V, KEYEVENTF_KEYUP),
            make_key_input(VK_CONTROL, KEYEVENTF_KEYUP),
        ];

        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent != inputs.len() as u32 {
            return Err(ClipboardError::Win32(format!(
                "SendInput synthesized {sent}/{} events",
                inputs.len()
            )));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn get_clipboard_sequence_number() -> u32 {
        0
    }

    pub fn inspect_foreground_source_app() -> SourceAppInfo {
        SourceAppInfo::default()
    }

    pub fn read_system_clipboard_snapshot() -> Result<SystemClipboardSnapshot, ClipboardError> {
        Err(ClipboardError::Win32(
            "Win32 clipboard is only available on Windows".to_string(),
        ))
    }

    pub fn restore_entry_to_clipboard(_entry: &ClipboardEntry) -> Result<(), ClipboardError> {
        Err(ClipboardError::Win32(
            "Win32 clipboard is only available on Windows".to_string(),
        ))
    }

    pub fn send_ctrl_v_paste() -> Result<(), ClipboardError> {
        Err(ClipboardError::Win32(
            "Win32 SendInput is only available on Windows".to_string(),
        ))
    }
}

pub use imp::{
    get_clipboard_sequence_number, inspect_foreground_source_app, read_system_clipboard_snapshot,
    restore_entry_to_clipboard, send_ctrl_v_paste,
};
