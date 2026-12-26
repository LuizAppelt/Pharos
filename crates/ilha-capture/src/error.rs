use thiserror::Error;

/// Unified error type for screen capture, clipboard, OCR, and GIF recording operations.
#[derive(Debug, Error)]
pub enum CaptureError {
    /// Requested region is empty, inverted, or completely outside source bounds.
    #[error("invalid capture region: {message}")]
    InvalidRegion { message: String },

    /// Target window handle does not exist or is no longer valid.
    #[error("window not found or invalid HWND: {0:#x}")]
    WindowNotFound(isize),

    /// Win32 / GDI / DWM subsystem failure.
    #[error("Win32 error during {context}: {detail}")]
    Win32 {
        context: &'static str,
        detail: String,
    },

    /// Clipboard lock, allocation, or format registration error.
    #[error("clipboard operation failed: {0}")]
    Clipboard(String),

    /// Standard filesystem / stream I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// PNG or raster image encoding/decoding error.
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),

    /// Animated GIF encoding or recorder lifecycle error.
    #[error("GIF error: {0}")]
    Gif(String),

    /// Windows OCR engine or language pack is missing / unavailable on this host.
    #[error("Windows OCR unavailable: {0}")]
    OcrUnavailable(String),

    /// Windows OCR execution or bitmap conversion failure.
    #[error("Windows OCR failed: {0}")]
    OcrFailed(String),

    /// Unsupported platform when running Windows-specific APIs on non-Windows targets.
    #[error("operation unsupported on non-Windows platform: {0}")]
    UnsupportedPlatform(&'static str),
}

/// Convenience result alias for `ilha-capture`.
pub type Result<T> = std::result::Result<T, CaptureError>;
