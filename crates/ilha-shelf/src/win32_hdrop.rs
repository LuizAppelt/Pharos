use crate::error::{Result, ShelfError};
use std::path::{Path, PathBuf};

/// Size in bytes of Win32 `DROPFILES` struct:
/// `pFiles (u32)` + `pt.x (i32)` + `pt.y (i32)` + `fNC (i32)` + `fWide (i32)` = 20 bytes.
pub const DROPFILES_HEADER_LEN: usize = 20;

/// Encodes file paths into the exact binary payload expected by Windows `CF_HDROP`
/// (`DROPFILES` header with `fWide = 1` followed by UTF-16LE null-terminated paths and a
/// trailing null terminator).
pub fn encode_hdrop_bytes<P: AsRef<Path>>(paths: &[P]) -> Result<Vec<u8>> {
    if paths.is_empty() {
        return Err(ShelfError::EmptySelection);
    }

    let mut wide_units: Vec<u16> = Vec::new();
    for path in paths {
        let s = path.as_ref().to_string_lossy();
        if s.is_empty() {
            continue;
        }
        wide_units.extend(s.encode_utf16());
        wide_units.push(0);
    }
    if wide_units.is_empty() {
        return Err(ShelfError::EmptySelection);
    }
    // Double-null terminator at the end of the file list.
    wide_units.push(0);

    let mut buf = Vec::with_capacity(DROPFILES_HEADER_LEN + wide_units.len() * 2);
    buf.extend_from_slice(&(DROPFILES_HEADER_LEN as u32).to_le_bytes()); // pFiles
    buf.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    buf.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    buf.extend_from_slice(&0i32.to_le_bytes()); // fNC
    buf.extend_from_slice(&1i32.to_le_bytes()); // fWide = TRUE (UTF-16LE)
    for unit in wide_units {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
    Ok(buf)
}

/// Decodes a `CF_HDROP` UTF-16LE binary buffer back into file paths.
pub fn decode_hdrop_bytes(bytes: &[u8]) -> Result<Vec<PathBuf>> {
    if bytes.len() < DROPFILES_HEADER_LEN + 2 {
        return Err(ShelfError::InvalidInput("HDROP buffer too short".into()));
    }
    let p_files = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let f_wide = i32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    if f_wide == 0 {
        return Err(ShelfError::InvalidInput(
            "only wide (UTF-16LE) HDROP buffers are supported".into(),
        ));
    }
    if p_files > bytes.len() || !(bytes.len() - p_files).is_multiple_of(2) {
        return Err(ShelfError::InvalidInput(
            "malformed HDROP offset or alignment".into(),
        ));
    }

    let units: Vec<u16> = bytes[p_files..]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();

    let mut out = Vec::new();
    let mut start = 0usize;
    while start < units.len() {
        if units[start] == 0 {
            break;
        }
        let end = units[start..]
            .iter()
            .position(|&u| u == 0)
            .map(|rel| start + rel)
            .unwrap_or(units.len());
        let decoded = String::from_utf16_lossy(&units[start..end]);
        if !decoded.is_empty() {
            out.push(PathBuf::from(decoded));
        }
        start = end + 1;
    }
    Ok(out)
}

/// Encodes a Rust string into null-terminated UTF-16LE bytes for Windows `CF_UNICODETEXT`.
pub fn encode_utf16_text(text: &str) -> Vec<u8> {
    let mut buf = Vec::with_capacity((text.len() + 1) * 2);
    for unit in text.encode_utf16() {
        buf.extend_from_slice(&unit.to_le_bytes());
    }
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf
}

/// Writes a list of file paths to the Windows clipboard as `CF_HDROP`.
#[cfg(windows)]
pub fn write_hdrop_to_clipboard<P: AsRef<Path>>(paths: &[P]) -> Result<()> {
    let payload = encode_hdrop_bytes(paths)?;
    const CF_HDROP: u32 = 15;
    win32::set_clipboard_bytes(CF_HDROP, &payload)
}

#[cfg(not(windows))]
pub fn write_hdrop_to_clipboard<P: AsRef<Path>>(paths: &[P]) -> Result<()> {
    let _ = encode_hdrop_bytes(paths)?;
    Err(ShelfError::Clipboard(
        "clipboard writing is only supported on Windows".into(),
    ))
}

/// Writes UTF-16 text to the Windows clipboard as `CF_UNICODETEXT`.
#[cfg(windows)]
pub fn write_text_to_clipboard(text: &str) -> Result<()> {
    let payload = encode_utf16_text(text);
    const CF_UNICODETEXT: u32 = 13;
    win32::set_clipboard_bytes(CF_UNICODETEXT, &payload)
}

#[cfg(not(windows))]
pub fn write_text_to_clipboard(_text: &str) -> Result<()> {
    Err(ShelfError::Clipboard(
        "clipboard writing is only supported on Windows".into(),
    ))
}

#[cfg(windows)]
mod win32 {
    use crate::error::{Result, ShelfError};
    use std::ptr::{copy_nonoverlapping, null_mut};
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };

    pub fn set_clipboard_bytes(format: u32, payload: &[u8]) -> Result<()> {
        unsafe {
            let mut opened = false;
            for _ in 0..10 {
                if OpenClipboard(null_mut()) != 0 {
                    opened = true;
                    break;
                }
                thread::sleep(Duration::from_millis(12));
            }
            if !opened {
                return Err(ShelfError::Clipboard(
                    "failed to open Windows clipboard (locked by another app)".into(),
                ));
            }

            struct ClipboardGuard;
            impl Drop for ClipboardGuard {
                fn drop(&mut self) {
                    unsafe {
                        CloseClipboard();
                    }
                }
            }
            let _guard = ClipboardGuard;

            if EmptyClipboard() == 0 {
                return Err(ShelfError::Clipboard("EmptyClipboard failed".into()));
            }

            let hmem = GlobalAlloc(GMEM_MOVEABLE, payload.len());
            if hmem.is_null() {
                return Err(ShelfError::Clipboard("GlobalAlloc failed".into()));
            }

            let ptr = GlobalLock(hmem) as *mut u8;
            if ptr.is_null() {
                GlobalFree(hmem);
                return Err(ShelfError::Clipboard("GlobalLock failed".into()));
            }
            copy_nonoverlapping(payload.as_ptr(), ptr, payload.len());
            GlobalUnlock(hmem);

            if SetClipboardData(format, hmem).is_null() {
                GlobalFree(hmem);
                return Err(ShelfError::Clipboard(format!(
                    "SetClipboardData({format}) failed"
                )));
            }
            // Ownership of `hmem` now belongs to Windows; do NOT call GlobalFree.
            Ok(())
        }
    }
}
