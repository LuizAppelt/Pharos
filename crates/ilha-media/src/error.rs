use std::fmt;

/// Unified error type for `ilha-media` operations.
#[derive(Debug)]
pub enum MediaError {
    /// No active media session is currently available.
    NoActiveSession,
    /// Windows SMTC / WinRT operation failed.
    WinRt(String),
    /// Media transport control command was rejected by the target player.
    ControlRejected(&'static str),
    /// HTTP request (LRCLIB or lyric translation) failed.
    Http(String),
    /// JSON serialization/deserialization failed.
    Json(String),
    /// Disk cache IO failure.
    Io(std::io::Error),
    /// Image decoding or color extraction failure.
    Image(String),
    /// LRC format parse error.
    Parse(String),
    /// Operation unsupported on the current platform.
    Unsupported(&'static str),
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoActiveSession => write!(f, "no active media session available"),
            Self::WinRt(msg) => write!(f, "Windows Media Control error: {msg}"),
            Self::ControlRejected(cmd) => {
                write!(f, "media player rejected transport command: {cmd}")
            }
            Self::Http(msg) => write!(f, "HTTP error: {msg}"),
            Self::Json(msg) => write!(f, "JSON error: {msg}"),
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Image(msg) => write!(f, "image decode error: {msg}"),
            Self::Parse(msg) => write!(f, "LRC parse error: {msg}"),
            Self::Unsupported(msg) => write!(f, "unsupported operation: {msg}"),
        }
    }
}

impl std::error::Error for MediaError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for MediaError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<serde_json::Error> for MediaError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value.to_string())
    }
}

impl From<image::ImageError> for MediaError {
    fn from(value: image::ImageError) -> Self {
        Self::Image(value.to_string())
    }
}

#[cfg(windows)]
impl From<windows::core::Error> for MediaError {
    fn from(value: windows::core::Error) -> Self {
        Self::WinRt(value.to_string())
    }
}

/// Convenience result alias for `ilha-media`.
pub type MediaResult<T> = Result<T, MediaError>;
