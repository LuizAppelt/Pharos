use std::fs;
use std::path::Path;

use image::RgbaImage;

use crate::error::{CaptureError, Result};
use crate::types::{CapturableWindow, FrozenFrame, MonitorBounds, Rect};

/// Crops `rect` out of `image` (clamping partially out-of-bounds rectangles to `image` bounds).
///
/// Returns `CaptureError::InvalidRegion` if `rect` is empty or does not overlap `image`.
pub fn crop_region(image: &RgbaImage, rect: Rect) -> Result<RgbaImage> {
    if image.width() == 0 || image.height() == 0 {
        return Err(CaptureError::InvalidRegion {
            message: "source image has zero dimensions".into(),
        });
    }
    if rect.is_empty() {
        return Err(CaptureError::InvalidRegion {
            message: format!("requested crop region has zero area: {:?}", rect),
        });
    }
    let img_bounds = Rect::new(0, 0, image.width(), image.height());
    let Some(clamped) = rect.intersect(&img_bounds) else {
        return Err(CaptureError::InvalidRegion {
            message: format!(
                "requested crop region {:?} is outside image bounds {:?}",
                rect, img_bounds
            ),
        });
    };

    let x0 = clamped.x as u32;
    let y0 = clamped.y as u32;
    let mut out = RgbaImage::new(clamped.width, clamped.height);
    for dy in 0..clamped.height {
        for dx in 0..clamped.width {
            out.put_pixel(dx, dy, *image.get_pixel(x0 + dx, y0 + dy));
        }
    }
    Ok(out)
}

/// Saves `image` as a PNG file at `path`, creating parent directories automatically if needed.
pub fn save_png(image: &RgbaImage, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    image.save_with_format(path, image::ImageFormat::Png)?;
    Ok(())
}

/// Encodes `image` into a standard Win32 `CF_DIB` payload (40-byte `BITMAPINFOHEADER` + bottom-up 32-bpp BGRA).
pub fn encode_dib_bytes(image: &RgbaImage) -> Result<Vec<u8>> {
    let w = image.width();
    let h = image.height();
    if w == 0 || h == 0 {
        return Err(CaptureError::InvalidRegion {
            message: "cannot encode empty image as CF_DIB".into(),
        });
    }
    let w_i32 = i32::try_from(w).map_err(|_| CaptureError::InvalidRegion {
        message: "image width overflows i32".into(),
    })?;
    let h_i32 = i32::try_from(h).map_err(|_| CaptureError::InvalidRegion {
        message: "image height overflows i32".into(),
    })?;

    let pixel_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| CaptureError::InvalidRegion {
            message: "image byte size overflow".into(),
        })?;

    let header_size = 40usize;
    let mut buf = Vec::with_capacity(header_size + pixel_bytes);

    // BITMAPINFOHEADER (40 bytes, little-endian)
    buf.extend_from_slice(&(40u32).to_le_bytes()); // biSize
    buf.extend_from_slice(&w_i32.to_le_bytes()); // biWidth
    buf.extend_from_slice(&h_i32.to_le_bytes()); // biHeight (positive = bottom-up DIB for maximum app compatibility)
    buf.extend_from_slice(&(1u16).to_le_bytes()); // biPlanes
    buf.extend_from_slice(&(32u16).to_le_bytes()); // biBitCount
    buf.extend_from_slice(&(0u32).to_le_bytes()); // biCompression = BI_RGB (0)
    buf.extend_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage
    buf.extend_from_slice(&(3780i32).to_le_bytes()); // biXPelsPerMeter (~96 DPI)
    buf.extend_from_slice(&(3780i32).to_le_bytes()); // biYPelsPerMeter (~96 DPI)
    buf.extend_from_slice(&(0u32).to_le_bytes()); // biClrUsed
    buf.extend_from_slice(&(0u32).to_le_bytes()); // biClrImportant

    // Bottom-up 32-bit BGRA scanlines (premultiplied/composited over white if semi-transparent for legacy CF_DIB)
    for y in (0..h).rev() {
        for x in 0..w {
            let [r, g, b, a] = image.get_pixel(x, y).0;
            buf.extend_from_slice(&[b, g, r, a]);
        }
    }

    Ok(buf)
}

/// Encodes `image` into a Win32 `CF_DIBV5` payload (124-byte `BITMAPV5HEADER` with `BI_BITFIELDS` + sRGB + alpha channel + bottom-up 32-bpp BGRA).
pub fn encode_dibv5_bytes(image: &RgbaImage) -> Result<Vec<u8>> {
    let w = image.width();
    let h = image.height();
    if w == 0 || h == 0 {
        return Err(CaptureError::InvalidRegion {
            message: "cannot encode empty image as CF_DIBV5".into(),
        });
    }
    let w_i32 = i32::try_from(w).map_err(|_| CaptureError::InvalidRegion {
        message: "image width overflows i32".into(),
    })?;
    let h_i32 = i32::try_from(h).map_err(|_| CaptureError::InvalidRegion {
        message: "image height overflows i32".into(),
    })?;

    let pixel_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| CaptureError::InvalidRegion {
            message: "image byte size overflow".into(),
        })?;

    let header_size = 124usize;
    let mut buf = Vec::with_capacity(header_size + pixel_bytes);

    // BITMAPV5HEADER (124 bytes, little-endian)
    buf.extend_from_slice(&(124u32).to_le_bytes()); // bV5Size
    buf.extend_from_slice(&w_i32.to_le_bytes()); // bV5Width
    buf.extend_from_slice(&h_i32.to_le_bytes()); // bV5Height (bottom-up)
    buf.extend_from_slice(&(1u16).to_le_bytes()); // bV5Planes
    buf.extend_from_slice(&(32u16).to_le_bytes()); // bV5BitCount
    buf.extend_from_slice(&(3u32).to_le_bytes()); // bV5Compression = BI_BITFIELDS (3)
    buf.extend_from_slice(&(pixel_bytes as u32).to_le_bytes()); // bV5SizeImage
    buf.extend_from_slice(&(3780i32).to_le_bytes()); // bV5XPelsPerMeter
    buf.extend_from_slice(&(3780i32).to_le_bytes()); // bV5YPelsPerMeter
    buf.extend_from_slice(&(0u32).to_le_bytes()); // bV5ClrUsed
    buf.extend_from_slice(&(0u32).to_le_bytes()); // bV5ClrImportant
    buf.extend_from_slice(&(0x00FF_0000u32).to_le_bytes()); // bV5RedMask
    buf.extend_from_slice(&(0x0000_FF00u32).to_le_bytes()); // bV5GreenMask
    buf.extend_from_slice(&(0x0000_00FFu32).to_le_bytes()); // bV5BlueMask
    buf.extend_from_slice(&(0xFF00_0000u32).to_le_bytes()); // bV5AlphaMask
    buf.extend_from_slice(&(0x7352_4742u32).to_le_bytes()); // bV5CSType = LCS_sRGB ('sRGB')
    buf.extend_from_slice(&[0u8; 36]); // bV5Endpoints (CIEXYZTRIPLE)
    buf.extend_from_slice(&(0u32).to_le_bytes()); // bV5GammaRed
    buf.extend_from_slice(&(0u32).to_le_bytes()); // bV5GammaGreen
    buf.extend_from_slice(&(0u32).to_le_bytes()); // bV5GammaBlue
    buf.extend_from_slice(&(4u32).to_le_bytes()); // bV5Intent = LCS_GM_IMAGES
    buf.extend_from_slice(&(0u32).to_le_bytes()); // bV5ProfileData
    buf.extend_from_slice(&(0u32).to_le_bytes()); // bV5ProfileSize
    buf.extend_from_slice(&(0u32).to_le_bytes()); // bV5Reserved
    debug_assert_eq!(buf.len(), header_size);

    for y in (0..h).rev() {
        for x in 0..w {
            let [r, g, b, a] = image.get_pixel(x, y).0;
            buf.extend_from_slice(&[b, g, r, a]);
        }
    }

    Ok(buf)
}

#[cfg(windows)]
mod win32 {
    use super::*;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr::copy_nonoverlapping;
    use std::thread;
    use std::time::Duration;

    use windows::core::BOOL;
    use windows::Win32::Foundation::{
        GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, POINT, RECT,
    };
    use windows::Win32::Graphics::Dwm::{
        DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
    };
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
        GetDIBits, GetMonitorInfoW, GetWindowDC, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFO,
        MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        SetThreadDpiAwarenessContext,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CURSOR_SHOWING, CURSORINFO, EnumWindows, GWL_EXSTYLE, GetClassNameW, GetCursorInfo,
        GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
        GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
        SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };
    use windows::core::BOOL as WinBool;

    const MONITORINFOF_PRIMARY_FLAG: u32 = 1;
    const PW_RENDERFULLCONTENT_FLAG: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    const CF_DIB_ID: u32 = 8;
    const CF_DIBV5_ID: u32 = 17;

    /// Scoped per-thread Per-Monitor-V2 DPI awareness guard that restores the prior context on drop.
    pub(crate) struct DpiAwarenessGuard {
        prev: DPI_AWARENESS_CONTEXT,
    }

    impl DpiAwarenessGuard {
        pub(crate) fn enter() -> Self {
            let prev = unsafe {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            };
            Self { prev }
        }
    }

    impl Drop for DpiAwarenessGuard {
        fn drop(&mut self) {
            if !self.prev.0.is_null() {
                unsafe {
                    let _ = SetThreadDpiAwarenessContext(self.prev);
                }
            }
        }
    }

    struct WindowDcGuard {
        hwnd: Option<HWND>,
        hdc: HDC,
    }

    impl Drop for WindowDcGuard {
        fn drop(&mut self) {
            if !self.hdc.is_invalid() {
                unsafe {
                    let _ = ReleaseDC(self.hwnd, self.hdc);
                }
            }
        }
    }

    struct MemDcGuard(HDC);

    impl Drop for MemDcGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteDC(self.0);
                }
            }
        }
    }

    struct BitmapGuard(HBITMAP);

    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(self.0.0));
                }
            }
        }
    }

    struct SelectObjGuard {
        hdc: HDC,
        prev: HGDIOBJ,
    }

    impl Drop for SelectObjGuard {
        fn drop(&mut self) {
            if !self.prev.is_invalid() {
                unsafe {
                    let _ = SelectObject(self.hdc, self.prev);
                }
            }
        }
    }

    struct ClipboardGuard;

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    #[inline]
    fn win_rect_to_rect(r: RECT) -> Option<Rect> {
        let w = i64::from(r.right) - i64::from(r.left);
        let h = i64::from(r.bottom) - i64::from(r.top);
        if w <= 0 || h <= 0 {
            return None;
        }
        let width = u32::try_from(w).ok()?;
        let height = u32::try_from(h).ok()?;
        Some(Rect::new(r.left, r.top, width, height))
    }

    fn utf16_nul_trimmed(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end]).trim().to_string()
    }

    unsafe extern "system" fn monitor_enum_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _lprect: *mut RECT,
        lparam: LPARAM,
    ) -> WinBool {
        if lparam.0 == 0 {
            return BOOL(0);
        }
        let out = unsafe { &mut *(lparam.0 as *mut Vec<MonitorBounds>) };
        let mut info: MONITORINFOEXW = unsafe { zeroed() };
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let ok = unsafe {
            GetMonitorInfoW(
                hmonitor,
                (&mut info.monitorInfo) as *mut MONITORINFO,
            )
        };
        if ok.as_bool()
            && let Some(bounds) = win_rect_to_rect(info.monitorInfo.rcMonitor)
        {
            let work_area = win_rect_to_rect(info.monitorInfo.rcWork).unwrap_or(bounds);
            let is_primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0;
            let name = utf16_nul_trimmed(&info.szDevice);
            out.push(MonitorBounds {
                name,
                bounds,
                work_area,
                is_primary,
            });
        }
        BOOL(1)
    }

    pub fn enumerate_monitors_impl() -> Result<Vec<MonitorBounds>> {
        let _dpi = DpiAwarenessGuard::enter();
        let mut monitors: Vec<MonitorBounds> = Vec::new();
        let lparam = LPARAM((&mut monitors as *mut Vec<MonitorBounds>) as isize);
        let ok = unsafe { EnumDisplayMonitors(None, None, Some(monitor_enum_proc), lparam) };
        if !ok.as_bool() && monitors.is_empty() {
            return Err(CaptureError::Win32 {
                context: "EnumDisplayMonitors",
                detail: "EnumDisplayMonitors returned FALSE with zero monitors".into(),
            });
        }
        Ok(monitors)
    }

    fn read_bitmap_rgba(hdc: HDC, hbmp: HBITMAP, width: u32, height: u32, force_opaque: bool) -> Result<RgbaImage> {
        let w_i32 = i32::try_from(width).map_err(|_| CaptureError::InvalidRegion {
            message: "capture width overflows i32".into(),
        })?;
        let h_i32 = i32::try_from(height).map_err(|_| CaptureError::InvalidRegion {
            message: "capture height overflows i32".into(),
        })?;

        let byte_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| CaptureError::InvalidRegion {
                message: "capture pixel buffer size overflow".into(),
            })?;

        let mut bmi: BITMAPINFO = unsafe { zeroed() };
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w_i32,
            biHeight: -h_i32, // Negative height requests top-down scanlines directly
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: byte_len as u32,
            ..Default::default()
        };

        let mut raw = vec![0u8; byte_len];
        let lines = unsafe {
            GetDIBits(
                hdc,
                hbmp,
                0,
                height,
                Some(raw.as_mut_ptr().cast::<c_void>()),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        if lines == 0 {
            return Err(CaptureError::Win32 {
                context: "GetDIBits",
                detail: "GetDIBits returned 0 scanlines".into(),
            });
        }

        // Swizzle BGRA -> RGBA in place
        for px in raw.chunks_exact_mut(4) {
            px.swap(0, 2);
            if force_opaque || px[3] == 0 {
                px[3] = 255;
            }
        }

        RgbaImage::from_raw(width, height, raw).ok_or_else(|| CaptureError::Win32 {
            context: "RgbaImage::from_raw",
            detail: "buffer length mismatch constructing RgbaImage".into(),
        })
    }

    pub fn capture_screen_rect_impl(rect: Rect) -> Result<RgbaImage> {
        if rect.is_empty() {
            return Err(CaptureError::InvalidRegion {
                message: format!("cannot capture empty screen rect: {:?}", rect),
            });
        }
        let _dpi = DpiAwarenessGuard::enter();

        let w_i32 = i32::try_from(rect.width).map_err(|_| CaptureError::InvalidRegion {
            message: "capture width overflows i32".into(),
        })?;
        let h_i32 = i32::try_from(rect.height).map_err(|_| CaptureError::InvalidRegion {
            message: "capture height overflows i32".into(),
        })?;

        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.is_invalid() {
            return Err(CaptureError::Win32 {
                context: "GetDC(None)",
                detail: "failed to acquire screen device context".into(),
            });
        }
        let _screen_guard = WindowDcGuard {
            hwnd: None,
            hdc: screen_dc,
        };

        let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        if mem_dc.is_invalid() {
            return Err(CaptureError::Win32 {
                context: "CreateCompatibleDC",
                detail: "failed to create memory DC".into(),
            });
        }
        let _mem_guard = MemDcGuard(mem_dc);

        let hbmp = unsafe { CreateCompatibleBitmap(screen_dc, w_i32, h_i32) };
        if hbmp.is_invalid() {
            return Err(CaptureError::Win32 {
                context: "CreateCompatibleBitmap",
                detail: format!("failed to allocate {}x{} GDI bitmap", w_i32, h_i32),
            });
        }
        let _bmp_guard = BitmapGuard(hbmp);

        let prev_obj = unsafe { SelectObject(mem_dc, HGDIOBJ(hbmp.0)) };
        if prev_obj.is_invalid() {
            return Err(CaptureError::Win32 {
                context: "SelectObject",
                detail: "failed to select bitmap into memory DC".into(),
            });
        }
        let _sel_guard = SelectObjGuard {
            hdc: mem_dc,
            prev: prev_obj,
        };

        unsafe {
            BitBlt(
                mem_dc,
                0,
                0,
                w_i32,
                h_i32,
                Some(screen_dc),
                rect.x,
                rect.y,
                SRCCOPY | CAPTUREBLT,
            )
            .map_err(|e| CaptureError::Win32 {
                context: "BitBlt(screen)",
                detail: e.to_string(),
            })?;
        }

        read_bitmap_rgba(mem_dc, hbmp, rect.width, rect.height, true)
    }

    pub fn capture_virtual_screen_impl() -> Result<FrozenFrame> {
        let _dpi = DpiAwarenessGuard::enter();
        let monitors = enumerate_monitors_impl().unwrap_or_default();

        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };

        let bounds = if vw > 0 && vh > 0 {
            Rect::new(vx, vy, vw as u32, vh as u32)
        } else if let Some(first) = monitors.first() {
            first.bounds
        } else {
            return Err(CaptureError::Win32 {
                context: "GetSystemMetrics(VIRTUALSCREEN)",
                detail: format!("invalid virtual screen dimensions {}x{}", vw, vh),
            });
        };

        let image = capture_screen_rect_impl(bounds)?;
        Ok(FrozenFrame {
            image,
            bounds,
            monitors,
        })
    }

    pub fn capture_primary_monitor_impl() -> Result<FrozenFrame> {
        let _dpi = DpiAwarenessGuard::enter();
        let monitors = enumerate_monitors_impl().unwrap_or_default();

        let primary = monitors
            .iter()
            .find(|m| m.is_primary)
            .cloned()
            .or_else(|| monitors.first().cloned())
            .or_else(|| {
                let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
                let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
                if sw > 0 && sh > 0 {
                    let b = Rect::new(0, 0, sw as u32, sh as u32);
                    Some(MonitorBounds {
                        name: "PRIMARY".into(),
                        bounds: b,
                        work_area: b,
                        is_primary: true,
                    })
                } else {
                    None
                }
            })
            .ok_or_else(|| CaptureError::Win32 {
                context: "capture_primary_monitor",
                detail: "no primary monitor detected".into(),
            })?;

        let image = capture_screen_rect_impl(primary.bounds)?;
        Ok(FrozenFrame {
            image,
            bounds: primary.bounds,
            monitors: vec![primary],
        })
    }

    fn query_visible_window_rect(hwnd: HWND) -> Option<Rect> {
        let mut ext_rect: RECT = unsafe { zeroed() };
        let hr = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut ext_rect as *mut RECT).cast::<c_void>(),
                size_of::<RECT>() as u32,
            )
        };
        if hr.is_ok()
            && let Some(r) = win_rect_to_rect(ext_rect)
        {
            return Some(r);
        }

        let mut win_rect: RECT = unsafe { zeroed() };
        if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_ok() {
            win_rect_to_rect(win_rect)
        } else {
            None
        }
    }

    unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> WinBool {
        if lparam.0 == 0 {
            return BOOL(0);
        }
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
            return BOOL(1);
        }

        // Skip DWM-cloaked background UWP/Shell surfaces
        let mut cloaked: u32 = 0;
        if unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast::<c_void>(),
                size_of::<u32>() as u32,
            )
        }
        .is_ok()
            && cloaked != 0
        {
            return BOOL(1);
        }

        // Skip floating tool windows unless explicitly marked WS_EX_APPWINDOW
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
            return BOOL(1);
        }

        let title_len = unsafe { GetWindowTextLengthW(hwnd) };
        if title_len <= 0 {
            return BOOL(1);
        }
        let mut title_buf = vec![0u16; (title_len as usize) + 1];
        let copied = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
        if copied <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&title_buf[..copied as usize])
            .trim()
            .to_string();
        if title.is_empty() {
            return BOOL(1);
        }

        let mut class_buf = [0u16; 256];
        let class_len = unsafe { GetClassNameW(hwnd, &mut class_buf) };
        let class_name = if class_len > 0 {
            String::from_utf16_lossy(&class_buf[..class_len as usize])
        } else {
            String::new()
        };
        if matches!(class_name.as_str(), "Progman" | "WorkerW" | "Windows.UI.Core.CoreWindow") {
            return BOOL(1);
        }

        let Some(rect) = query_visible_window_rect(hwnd) else {
            return BOOL(1);
        };
        if rect.width < 8 || rect.height < 8 {
            return BOOL(1);
        }

        let mut pid: u32 = 0;
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }

        let list = unsafe { &mut *(lparam.0 as *mut Vec<CapturableWindow>) };
        list.push(CapturableWindow {
            hwnd: hwnd.0 as isize,
            title,
            class_name,
            rect,
            process_id: pid,
        });
        BOOL(1)
    }

    pub fn list_capturable_windows_impl() -> Result<Vec<CapturableWindow>> {
        let _dpi = DpiAwarenessGuard::enter();
        let mut windows: Vec<CapturableWindow> = Vec::new();
        let lparam = LPARAM((&mut windows as *mut Vec<CapturableWindow>) as isize);
        unsafe {
            EnumWindows(Some(enum_windows_proc), lparam).map_err(|e| CaptureError::Win32 {
                context: "EnumWindows",
                detail: e.to_string(),
            })?;
        }
        Ok(windows)
    }

    pub fn capture_clean_window_impl(hwnd_raw: isize) -> Result<RgbaImage> {
        if hwnd_raw == 0 {
            return Err(CaptureError::WindowNotFound(0));
        }
        let _dpi = DpiAwarenessGuard::enter();
        let hwnd = HWND(hwnd_raw as *mut c_void);
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return Err(CaptureError::WindowNotFound(hwnd_raw));
        }

        let mut raw_win_rect: RECT = unsafe { zeroed() };
        unsafe {
            GetWindowRect(hwnd, &mut raw_win_rect).map_err(|e| CaptureError::Win32 {
                context: "GetWindowRect",
                detail: e.to_string(),
            })?;
        }
        let full_rect = win_rect_to_rect(raw_win_rect).ok_or_else(|| CaptureError::InvalidRegion {
            message: format!("window {:#x} has degenerate bounds", hwnd_raw),
        })?;
        let ext_rect = query_visible_window_rect(hwnd).unwrap_or(full_rect);

        let w_i32 = i32::try_from(full_rect.width).map_err(|_| CaptureError::InvalidRegion {
            message: "window width overflows i32".into(),
        })?;
        let h_i32 = i32::try_from(full_rect.height).map_err(|_| CaptureError::InvalidRegion {
            message: "window height overflows i32".into(),
        })?;

        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.is_invalid() {
            return Err(CaptureError::Win32 {
                context: "GetDC(None)",
                detail: "failed to acquire screen DC for window capture".into(),
            });
        }
        let _screen_guard = WindowDcGuard {
            hwnd: None,
            hdc: screen_dc,
        };

        let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        if mem_dc.is_invalid() {
            return Err(CaptureError::Win32 {
                context: "CreateCompatibleDC",
                detail: "failed to create memory DC".into(),
            });
        }
        let _mem_guard = MemDcGuard(mem_dc);

        let hbmp = unsafe { CreateCompatibleBitmap(screen_dc, w_i32, h_i32) };
        if hbmp.is_invalid() {
            return Err(CaptureError::Win32 {
                context: "CreateCompatibleBitmap",
                detail: "failed to create compatible window bitmap".into(),
            });
        }
        let _bmp_guard = BitmapGuard(hbmp);

        let prev_obj = unsafe { SelectObject(mem_dc, HGDIOBJ(hbmp.0)) };
        if prev_obj.is_invalid() {
            return Err(CaptureError::Win32 {
                context: "SelectObject",
                detail: "failed to select window bitmap".into(),
            });
        }
        let _sel_guard = SelectObjGuard {
            hdc: mem_dc,
            prev: prev_obj,
        };

        // 1) Primary strategy: clean isolated PrintWindow with PW_RENDERFULLCONTENT
        let printed = unsafe { PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT_FLAG) }.as_bool();
        if printed
            && let Ok(img) = read_bitmap_rgba(mem_dc, hbmp, full_rect.width, full_rect.height, true)
        {
            // Verify PrintWindow did not produce a completely empty all-black swapchain buffer
            let has_non_black = img
                .as_raw()
                .chunks_exact(4)
                .any(|p| p[0] != 0 || p[1] != 0 || p[2] != 0);
            if has_non_black {
                // Trim invisible DWM resize borders if DWMWA_EXTENDED_FRAME_BOUNDS is strictly inside GetWindowRect
                if ext_rect != full_rect
                    && ext_rect.x >= full_rect.x
                    && ext_rect.y >= full_rect.y
                {
                    let local_crop = Rect::new(
                        ext_rect.x - full_rect.x,
                        ext_rect.y - full_rect.y,
                        ext_rect.width,
                        ext_rect.height,
                    );
                    if let Ok(trimmed) = crop_region(&img, local_crop) {
                        return Ok(trimmed);
                    }
                }
                return Ok(img);
            }
        }

        // 2) Fallback: BitBlt from Window DC, then screen DC if Window DC fails
        let win_dc = unsafe { GetWindowDC(Some(hwnd)) };
        if !win_dc.is_invalid() {
            let _win_dc_guard = WindowDcGuard {
                hwnd: Some(hwnd),
                hdc: win_dc,
            };
            if unsafe {
                BitBlt(
                    mem_dc,
                    0,
                    0,
                    w_i32,
                    h_i32,
                    Some(win_dc),
                    0,
                    0,
                    SRCCOPY | CAPTUREBLT,
                )
            }
            .is_ok()
                && let Ok(img) =
                    read_bitmap_rgba(mem_dc, hbmp, full_rect.width, full_rect.height, true)
            {
                let has_non_black = img
                    .as_raw()
                    .chunks_exact(4)
                    .any(|p| p[0] != 0 || p[1] != 0 || p[2] != 0);
                if has_non_black {
                    return Ok(img);
                }
            }
        }

        capture_screen_rect_impl(ext_rect)
    }

    fn alloc_hglobal_with_bytes(bytes: &[u8]) -> Result<HGLOBAL> {
        let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }
            .map_err(|e| CaptureError::Clipboard(format!("GlobalAlloc failed: {e}")))?;
        let ptr = unsafe { GlobalLock(hmem) };
        if ptr.is_null() {
            unsafe {
                let _ = GlobalFree(Some(hmem));
            }
            return Err(CaptureError::Clipboard("GlobalLock returned null".into()));
        }
        unsafe {
            copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
            let _ = GlobalUnlock(hmem);
        }
        Ok(hmem)
    }

    pub fn copy_image_to_clipboard_impl(image: &RgbaImage) -> Result<()> {
        let dibv5 = encode_dibv5_bytes(image)?;
        let dib = encode_dib_bytes(image)?;

        // Retry OpenClipboard briefly in case another clipboard monitor holds it for a few ms
        let mut opened = false;
        let mut last_err = String::new();
        for attempt in 0..5 {
            match unsafe { OpenClipboard(None) } {
                Ok(()) => {
                    opened = true;
                    break;
                }
                Err(e) => {
                    last_err = e.to_string();
                    if attempt < 4 {
                        thread::sleep(Duration::from_millis(12));
                    }
                }
            }
        }
        if !opened {
            return Err(CaptureError::Clipboard(format!(
                "OpenClipboard failed after retries: {last_err}"
            )));
        }
        let _clip_guard = ClipboardGuard;

        unsafe {
            EmptyClipboard()
                .map_err(|e| CaptureError::Clipboard(format!("EmptyClipboard failed: {e}")))?;
        }

        // Publish CF_DIBV5 (full 32-bit sRGB + alpha) AND CF_DIB for universal paste compatibility
        let hmem_v5 = alloc_hglobal_with_bytes(&dibv5)?;
        if let Err(e) = unsafe { SetClipboardData(CF_DIBV5_ID, Some(HANDLE(hmem_v5.0))) } {
            unsafe {
                let _ = GlobalFree(Some(hmem_v5));
            }
            return Err(CaptureError::Clipboard(format!(
                "SetClipboardData(CF_DIBV5) failed: {e}"
            )));
        }

        if let Ok(hmem_dib) = alloc_hglobal_with_bytes(&dib)
            && unsafe { SetClipboardData(CF_DIB_ID, Some(HANDLE(hmem_dib.0))) }.is_err()
        {
            unsafe {
                let _ = GlobalFree(Some(hmem_dib));
            }
        }

        Ok(())
    }

    /// Queries the current global screen cursor position if the cursor is currently visible.
    pub(crate) fn current_visible_cursor_pos() -> Option<(i32, i32)> {
        let _dpi = DpiAwarenessGuard::enter();
        let mut ci: CURSORINFO = unsafe { zeroed() };
        ci.cbSize = size_of::<CURSORINFO>() as u32;
        if unsafe { GetCursorInfo(&mut ci) }.is_ok() {
            if (ci.flags.0 & CURSOR_SHOWING.0) == 0 {
                return None;
            }
            return Some((ci.ptScreenPos.x, ci.ptScreenPos.y));
        }

        let mut pt: POINT = unsafe { zeroed() };
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

/// Enumerates all active physical monitors and their DPI-aware bounds.
pub fn enumerate_monitors() -> Result<Vec<MonitorBounds>> {
    #[cfg(windows)]
    {
        win32::enumerate_monitors_impl()
    }
    #[cfg(not(windows))]
    {
        Err(CaptureError::UnsupportedPlatform("enumerate_monitors"))
    }
}

/// Captures an arbitrary virtual-screen `rect` via DPI-aware Win32 GDI `BitBlt`.
pub fn capture_screen_rect(rect: Rect) -> Result<RgbaImage> {
    #[cfg(windows)]
    {
        win32::capture_screen_rect_impl(rect)
    }
    #[cfg(not(windows))]
    {
        let _ = rect;
        Err(CaptureError::UnsupportedPlatform("capture_screen_rect"))
    }
}

/// Freezes and captures the entire multi-monitor virtual desktop along with monitor bounds.
pub fn capture_virtual_screen() -> Result<FrozenFrame> {
    #[cfg(windows)]
    {
        win32::capture_virtual_screen_impl()
    }
    #[cfg(not(windows))]
    {
        Err(CaptureError::UnsupportedPlatform("capture_virtual_screen"))
    }
}

/// Freezes and captures the primary monitor in native physical pixel resolution.
pub fn capture_primary_monitor() -> Result<FrozenFrame> {
    #[cfg(windows)]
    {
        win32::capture_primary_monitor_impl()
    }
    #[cfg(not(windows))]
    {
        Err(CaptureError::UnsupportedPlatform("capture_primary_monitor"))
    }
}

/// Enumerates visible, non-minimized, non-cloaked top-level application windows.
pub fn list_capturable_windows() -> Result<Vec<CapturableWindow>> {
    #[cfg(windows)]
    {
        win32::list_capturable_windows_impl()
    }
    #[cfg(not(windows))]
    {
        Err(CaptureError::UnsupportedPlatform("list_capturable_windows"))
    }
}

/// Captures a clean image of top-level window `hwnd` (`PrintWindow` with `PW_RENDERFULLCONTENT`, falling back to `BitBlt`).
pub fn capture_clean_window(hwnd: isize) -> Result<RgbaImage> {
    #[cfg(windows)]
    {
        win32::capture_clean_window_impl(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        Err(CaptureError::UnsupportedPlatform("capture_clean_window"))
    }
}

/// Copies `image` onto the Windows clipboard in `CF_DIBV5` + `CF_DIB` formats.
pub fn copy_image_to_clipboard(image: &RgbaImage) -> Result<()> {
    #[cfg(windows)]
    {
        win32::copy_image_to_clipboard_impl(image)
    }
    #[cfg(not(windows))]
    {
        let _ = image;
        Err(CaptureError::UnsupportedPlatform("copy_image_to_clipboard"))
    }
}

#[cfg(windows)]
pub(crate) fn query_cursor_position() -> Option<(i32, i32)> {
    win32::current_visible_cursor_pos()
}

#[cfg(not(windows))]
pub(crate) fn query_cursor_position() -> Option<(i32, i32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::rgb;
    use image::Rgba;

    #[test]
    fn crop_region_extracts_exact_subimage_and_clamps_partial_overhang() {
        let mut src = RgbaImage::new(20, 16);
        for y in 0..16u32 {
            for x in 0..20u32 {
                src.put_pixel(x, y, Rgba([x as u8, y as u8, 128, 255]));
            }
        }

        let cropped = crop_region(&src, Rect::new(4, 3, 6, 5)).expect("valid crop");
        assert_eq!(cropped.dimensions(), (6, 5));
        assert_eq!(cropped.get_pixel(0, 0).0, [4, 3, 128, 255]);
        assert_eq!(cropped.get_pixel(5, 4).0, [9, 7, 128, 255]);

        // Overhanging rect clamps cleanly to image boundary
        let clamped = crop_region(&src, Rect::new(15, 12, 10, 10)).expect("clamped crop");
        assert_eq!(clamped.dimensions(), (5, 4));
        assert_eq!(clamped.get_pixel(4, 3).0, [19, 15, 128, 255]);

        // Completely disjoint or empty rect returns InvalidRegion error
        assert!(matches!(
            crop_region(&src, Rect::new(50, 50, 10, 10)),
            Err(CaptureError::InvalidRegion { .. })
        ));
        assert!(matches!(
            crop_region(&src, Rect::new(0, 0, 0, 10)),
            Err(CaptureError::InvalidRegion { .. })
        ));
    }

    #[test]
    fn frozen_frame_crop_translates_negative_virtual_screen_coordinates() {
        let mut img = RgbaImage::from_pixel(100, 80, Rgba(rgb(10, 20, 30)));
        img.put_pixel(25, 15, Rgba(rgb(200, 100, 50)));

        let frozen = FrozenFrame {
            image: img,
            bounds: Rect::new(-1920, -100, 100, 80),
            monitors: vec![],
        };
        let sub = frozen
            .crop_screen_rect(Rect::new(-1895, -85, 10, 10))
            .expect("virtual screen crop");
        assert_eq!(sub.dimensions(), (10, 10));
        assert_eq!(sub.get_pixel(0, 0).0, rgb(200, 100, 50));
    }

    #[test]
    fn dib_and_dibv5_encoders_produce_valid_headers_and_bottom_up_bgra_pixels() {
        let mut img = RgbaImage::new(2, 2);
        // Top-left: Red; Bottom-left: Blue
        img.put_pixel(0, 0, Rgba([250, 10, 20, 255]));
        img.put_pixel(1, 0, Rgba([0, 255, 0, 255]));
        img.put_pixel(0, 1, Rgba([30, 40, 210, 128]));
        img.put_pixel(1, 1, Rgba([255, 255, 255, 255]));

        let dib = encode_dib_bytes(&img).expect("dib");
        assert_eq!(dib.len(), 40 + 16);
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        // First pixel stored in bottom-up DIB is bottom-left (0, 1) in BGRA order -> [210, 40, 30, 128]
        assert_eq!(&dib[40..44], &[210, 40, 30, 128]);
        // Second row first pixel is top-left (0, 0) in BGRA order -> [20, 10, 250, 255]
        assert_eq!(&dib[48..52], &[20, 10, 250, 255]);

        let dibv5 = encode_dibv5_bytes(&img).expect("dibv5");
        assert_eq!(dibv5.len(), 124 + 16);
        assert_eq!(u32::from_le_bytes(dibv5[0..4].try_into().unwrap()), 124);
        assert_eq!(
            u32::from_le_bytes(dibv5[40..44].try_into().unwrap()),
            0x00FF_0000
        );
        assert_eq!(
            u32::from_le_bytes(dibv5[52..56].try_into().unwrap()),
            0xFF00_0000
        );
        assert_eq!(&dibv5[124..128], &[210, 40, 30, 128]);
    }

    #[test]
    fn save_png_writes_valid_png_file_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ilha_capture_png_{}", std::process::id()));
        let file = dir.join("nested").join("shot.png");
        let mut img = RgbaImage::from_pixel(12, 8, Rgba([12, 34, 56, 255]));
        img.put_pixel(3, 4, Rgba([200, 150, 100, 255]));

        save_png(&img, &file).expect("save png");
        let reloaded = image::open(&file).expect("reload png").to_rgba8();
        assert_eq!(reloaded.dimensions(), (12, 8));
        assert_eq!(reloaded.get_pixel(3, 4).0, [200, 150, 100, 255]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_screen_and_window_enumeration_smoke() {
        let monitors = enumerate_monitors().expect("enumerate monitors");
        assert!(!monitors.is_empty(), "expected at least one display monitor");

        let primary = capture_primary_monitor().expect("capture primary monitor");
        assert_eq!(primary.image.width(), primary.bounds.width);
        assert_eq!(primary.image.height(), primary.bounds.height);

        let virtual_frame = capture_virtual_screen().expect("capture virtual screen");
        assert!(virtual_frame.image.width() >= primary.image.width());

        // Invalid window handle returns WindowNotFound instead of panicking
        assert!(matches!(
            capture_clean_window(0),
            Err(CaptureError::WindowNotFound(0))
        ));

        let windows = list_capturable_windows().expect("list capturable windows");
        if let Some(win) = windows.first() {
            let shot = capture_clean_window(win.hwnd).expect("capture clean window");
            assert!(shot.width() > 0 && shot.height() > 0);
        }
    }
}
