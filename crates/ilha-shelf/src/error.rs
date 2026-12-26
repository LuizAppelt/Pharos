use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, ShelfError>;

#[derive(Debug, Error)]
pub enum ShelfError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("shelf item not found: {0}")]
    ItemNotFound(String),

    #[error("source file does not exist: {}", .0.display())]
    MissingSourceFile(PathBuf),

    #[error("no valid existing items selected for this operation")]
    EmptySelection,

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("Windows clipboard error: {0}")]
    Clipboard(String),
}
