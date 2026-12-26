use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Semantic category for files or snippets placed on the top-of-screen staging shelf.
/// Mirrors `ilha_core::domain::ShelfCategory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShelfCategory {
    Image,
    Document,
    Code,
    Archive,
    Media,
    Snippet,
    #[default]
    Other,
}

/// Distinguishes user-owned files referenced in place from temporary files created by the shelf.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShelfOrigin {
    /// Reference to an existing file on the user's machine; NEVER deleted by the shelf.
    ExternalReference,
    /// Temporary file written inside `~/.ilha/shelf/items/<id>/`; cleaned up on remove/expiry.
    ManagedTemp,
}

/// Formatting mode when copying staged item paths for terminals or AI agent prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathFormat {
    /// One absolute path per line (`C:\path\to\file.rs`).
    #[default]
    Lines,
    /// `@`-prefixed paths (`@C:\path\to\file.rs`), handy for Claude Code / Antigravity prompts.
    AtMentions,
    /// Space-separated, quoting paths that contain whitespace.
    QuotedSpaces,
}

/// A single item staged on the File Shelf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShelfItem {
    pub id: String,
    pub file_name: String,
    pub file_path: PathBuf,
    #[serde(default)]
    pub category: ShelfCategory,
    pub origin: ShelfOrigin,
    #[serde(default)]
    pub byte_size: u64,
    #[serde(default)]
    pub image_dimensions: Option<(u32, u32)>,
    #[serde(default)]
    pub pinned: bool,
    /// Set to `true` by integrity checks when an `ExternalReference` was moved or deleted.
    #[serde(default)]
    pub missing: bool,
    #[serde(default)]
    pub staged_at_ms: u64,
}

/// Persistent index written to `<shelf_root>/index.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShelfIndex {
    pub version: u32,
    pub items: Vec<ShelfItem>,
}

impl ShelfIndex {
    pub const CURRENT_VERSION: u32 = 1;

    pub fn empty() -> Self {
        Self {
            version: Self::CURRENT_VERSION,
            items: Vec::new(),
        }
    }
}
