use thiserror::Error;

#[derive(Debug, Error)]
pub enum ClipboardError {
    #[error("SQLite database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Clipboard entry with id {0} not found")]
    NotFound(i64),

    #[error("Invalid clipboard payload: {0}")]
    InvalidPayload(String),

    #[error("Invalid DIB bitmap data: {0}")]
    InvalidDib(String),

    #[error("PNG codec error: {0}")]
    Png(String),

    #[error("Win32 clipboard operation failed: {0}")]
    Win32(String),
}
