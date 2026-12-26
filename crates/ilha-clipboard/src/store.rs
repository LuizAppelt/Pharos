use crate::dib::read_png_dimensions;
use crate::error::ClipboardError;
use crate::privacy::{PrivacyBlockReason, PrivacyShield, SourceAppInfo};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Default cap on unpinned clipboard items retained in SQLite.
/// Pinned items are preserved indefinitely and never count against this cap.
pub const DEFAULT_MAX_UNPINNED_ITEMS: usize = 500;

/// Kind of stored clipboard entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClipboardKind {
    Text,
    ImagePng,
    FileList,
}

impl ClipboardKind {
    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::ImagePng => "ImagePng",
            Self::FileList => "FileList",
        }
    }

    pub fn from_db_str(raw: &str) -> Result<Self, ClipboardError> {
        match raw {
            "Text" => Ok(Self::Text),
            "ImagePng" => Ok(Self::ImagePng),
            "FileList" => Ok(Self::FileList),
            other => Err(ClipboardError::InvalidPayload(format!(
                "Unknown clipboard kind in DB: {other}"
            ))),
        }
    }
}

/// Input payload to be hashed, deduplicated, and persisted in [`ClipboardStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardPayload {
    Text(String),
    ImagePng {
        png_bytes: Vec<u8>,
        width: u32,
        height: u32,
    },
    FileList(Vec<String>),
}

impl ClipboardPayload {
    /// Constructs an `ImagePng` payload, automatically reading PNG dimensions from the IHDR chunk.
    pub fn from_png_bytes(png_bytes: Vec<u8>) -> Result<Self, ClipboardError> {
        let (width, height) = read_png_dimensions(&png_bytes)?;
        Ok(Self::ImagePng {
            png_bytes,
            width,
            height,
        })
    }

    pub fn kind(&self) -> ClipboardKind {
        match self {
            Self::Text(_) => ClipboardKind::Text,
            Self::ImagePng { .. } => ClipboardKind::ImagePng,
            Self::FileList(_) => ClipboardKind::FileList,
        }
    }

    /// Computes the canonical BLAKE3 hex content hash used for deduplication.
    pub fn content_hash(&self) -> String {
        let mut hasher = blake3::Hasher::new();
        match self {
            Self::Text(text) => {
                hasher.update(b"text:v1:");
                hasher.update(text.as_bytes());
            }
            Self::ImagePng { png_bytes, .. } => {
                hasher.update(b"image_png:v1:");
                hasher.update(png_bytes);
            }
            Self::FileList(paths) => {
                hasher.update(b"file_list:v1:");
                for p in paths {
                    hasher.update(p.trim().as_bytes());
                    hasher.update(b"\n");
                }
            }
        }
        hasher.finalize().to_hex().to_string()
    }
}

/// A persisted clipboard history item retrieved from SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardEntry {
    pub id: i64,
    pub kind: ClipboardKind,
    pub text_content: Option<String>,
    pub blob_data: Option<Vec<u8>>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub content_hash: String,
    pub source_app: Option<String>,
    pub pinned: bool,
    /// Unix epoch timestamp in milliseconds when first captured.
    pub created_at: i64,
    /// Unix epoch timestamp in milliseconds when most recently copied or pasted.
    pub last_used_at: i64,
}

impl ClipboardEntry {
    /// Returns the parsed list of file paths when `self.kind == ClipboardKind::FileList`.
    pub fn file_paths(&self) -> Vec<String> {
        if self.kind != ClipboardKind::FileList {
            return Vec::new();
        }
        self.text_content
            .as_deref()
            .map(|s| {
                s.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Concise single-line preview label suitable for rendering in a Dynamic Island list row.
    pub fn preview_label(&self, max_chars: usize) -> String {
        let raw = match self.kind {
            ClipboardKind::Text => self
                .text_content
                .as_deref()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            ClipboardKind::ImagePng => match (self.width, self.height) {
                (Some(w), Some(h)) => format!("Image ({w}x{h})"),
                _ => "Image (PNG)".to_string(),
            },
            ClipboardKind::FileList => {
                let files = self.file_paths();
                match files.len() {
                    0 => "Empty file list".to_string(),
                    1 => files[0].clone(),
                    n => format!("{n} files ({}, ...)", files[0]),
                }
            }
        };
        truncate_chars(&raw, max_chars)
    }
}

/// Result of attempting to store a clipboard capture through the privacy-aware pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreCaptureResult {
    Stored(ClipboardEntry),
    Blocked(PrivacyBlockReason),
}

/// Persistent SQLite store for clipboard history with BLAKE3 deduplication, search,
/// pinning, password-manager filtering, and automatic retention pruning.
pub struct ClipboardStore {
    conn: Connection,
    max_unpinned_items: usize,
    shield: PrivacyShield,
}

impl ClipboardStore {
    /// Opens or creates a SQLite clipboard store at `path` (supports `":memory:"` for tests).
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ClipboardError> {
        let path_ref = path.as_ref();
        let conn = if path_ref == Path::new(":memory:") {
            Connection::open_in_memory()?
        } else {
            if let Some(parent) = path_ref.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            Connection::open(path_ref)?
        };
        Self::from_connection(conn)
    }

    /// Opens an ephemeral in-memory SQLite clipboard store.
    pub fn open_in_memory() -> Result<Self, ClipboardError> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self, ClipboardError> {
        conn.busy_timeout(std::time::Duration::from_millis(2_500))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            CREATE TABLE IF NOT EXISTS clipboard_entries (
                id            INTEGER PRIMARY KEY AUTOINCREMENT,
                kind          TEXT NOT NULL,
                text_content  TEXT,
                blob_data     BLOB,
                width         INTEGER,
                height        INTEGER,
                content_hash  TEXT NOT NULL UNIQUE,
                source_app    TEXT,
                pinned        INTEGER NOT NULL DEFAULT 0,
                created_at    INTEGER NOT NULL,
                last_used_at  INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_clipboard_order
                ON clipboard_entries (pinned DESC, last_used_at DESC, id DESC);
            CREATE INDEX IF NOT EXISTS idx_clipboard_kind
                ON clipboard_entries (kind);
            ",
        )?;

        Ok(Self {
            conn,
            max_unpinned_items: DEFAULT_MAX_UNPINNED_ITEMS,
            shield: PrivacyShield::new(),
        })
    }

    /// Builder setter for the automatic retention cap on unpinned items.
    pub fn with_max_unpinned(mut self, max_unpinned_items: usize) -> Self {
        self.max_unpinned_items = max_unpinned_items;
        self
    }

    /// Updates the retention cap on unpinned items and immediately prunes excess unpinned rows.
    pub fn set_max_unpinned(&mut self, max_unpinned_items: usize) -> Result<usize, ClipboardError> {
        self.max_unpinned_items = max_unpinned_items;
        self.prune_unpinned(max_unpinned_items)
    }

    pub fn max_unpinned(&self) -> usize {
        self.max_unpinned_items
    }

    pub fn privacy_shield(&self) -> &PrivacyShield {
        &self.shield
    }

    pub fn privacy_shield_mut(&mut self) -> &mut PrivacyShield {
        &mut self.shield
    }

    /// Checks `source_app` against the password-manager [`PrivacyShield`] first, and if allowed,
    /// inserts or deduplicates the payload.
    pub fn capture_from_source(
        &self,
        payload: ClipboardPayload,
        source: Option<&SourceAppInfo>,
    ) -> Result<StoreCaptureResult, ClipboardError> {
        if let Some(src) = source {
            if let Some(proc_name) = src.process_name.as_deref() {
                if self.shield.is_blocked_process(proc_name) {
                    return Ok(StoreCaptureResult::Blocked(
                        PrivacyBlockReason::BlockedForegroundProcess(proc_name.to_string()),
                    ));
                }
            }
        }
        let label = source.and_then(SourceAppInfo::display_label);
        if let Some(lbl) = label.as_deref() {
            if self.shield.is_blocked_process(lbl) {
                return Ok(StoreCaptureResult::Blocked(
                    PrivacyBlockReason::BlockedForegroundProcess(lbl.to_string()),
                ));
            }
        }
        let entry = self.upsert(payload, label.as_deref())?;
        Ok(StoreCaptureResult::Stored(entry))
    }

    /// Inserts a clipboard payload or deduplicates by `content_hash`:
    /// - If `content_hash` already exists, bumps `last_used_at` (and updates `source_app` if provided)
    ///   instead of creating a duplicate row!
    /// - Enforces automatic retention pruning on unpinned entries while preserving all pinned items.
    /// - Rejects payloads whose `source_app` matches a blocked password manager as a defense-in-depth guard.
    pub fn upsert(
        &self,
        payload: ClipboardPayload,
        source_app: Option<&str>,
    ) -> Result<ClipboardEntry, ClipboardError> {
        if let Some(src) = source_app {
            if self.shield.is_blocked_process(src) {
                return Err(ClipboardError::InvalidPayload(format!(
                    "Refusing to store clipboard item from blocked password manager: {src}"
                )));
            }
        }

        let (kind, text_content, blob_data, width, height, content_hash) =
            prepare_payload_columns(&payload)?;
        let ts = self.next_monotonic_timestamp_ms()?;
        let clean_source = source_app.map(str::trim).filter(|s| !s.is_empty());

        let existing_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM clipboard_entries WHERE content_hash = ?1",
                params![content_hash],
                |row| row.get(0),
            )
            .optional()?;

        let entry_id = if let Some(id) = existing_id {
            self.conn.execute(
                "UPDATE clipboard_entries
                 SET last_used_at = ?1,
                     source_app = COALESCE(?2, source_app)
                 WHERE id = ?3",
                params![ts, clean_source, id],
            )?;
            id
        } else {
            self.conn.execute(
                "INSERT INTO clipboard_entries
                    (kind, text_content, blob_data, width, height, content_hash, source_app, pinned, created_at, last_used_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9)",
                params![
                    kind.as_db_str(),
                    text_content,
                    blob_data,
                    width,
                    height,
                    content_hash,
                    clean_source,
                    ts,
                    ts
                ],
            )?;
            self.conn.last_insert_rowid()
        };

        self.prune_unpinned_preserving_id(self.max_unpinned_items, Some(entry_id))?;

        self.get(entry_id)?
            .ok_or(ClipboardError::NotFound(entry_id))
    }

    /// Convenience helper for inserting/deduplicating plain text.
    pub fn upsert_text(
        &self,
        text: impl Into<String>,
        source_app: Option<&str>,
    ) -> Result<ClipboardEntry, ClipboardError> {
        self.upsert(ClipboardPayload::Text(text.into()), source_app)
    }

    /// Convenience helper for inserting/deduplicating PNG image bytes.
    pub fn upsert_image_png(
        &self,
        png_bytes: Vec<u8>,
        source_app: Option<&str>,
    ) -> Result<ClipboardEntry, ClipboardError> {
        let payload = ClipboardPayload::from_png_bytes(png_bytes)?;
        self.upsert(payload, source_app)
    }

    /// Convenience helper for inserting/deduplicating a file drop list.
    pub fn upsert_files(
        &self,
        paths: Vec<String>,
        source_app: Option<&str>,
    ) -> Result<ClipboardEntry, ClipboardError> {
        self.upsert(ClipboardPayload::FileList(paths), source_app)
    }

    /// Fetches a single entry by primary key `id`.
    pub fn get(&self, id: i64) -> Result<Option<ClipboardEntry>, ClipboardError> {
        self.conn
            .query_row(
                "SELECT id, kind, text_content, blob_data, width, height, content_hash,
                        source_app, pinned, created_at, last_used_at
                 FROM clipboard_entries
                 WHERE id = ?1",
                params![id],
                map_entry_row,
            )
            .optional()
            .map_err(ClipboardError::from)
    }

    /// Lists most recent entries (pinned first, then newest `last_used_at`).
    pub fn list_recent(&self, limit: usize) -> Result<Vec<ClipboardEntry>, ClipboardError> {
        self.search("", None, limit)
    }

    /// Fast search across clipboard history (`text_content` and `source_app`) with optional
    /// [`ClipboardKind`] filter and result limit. Pinned items appear first, followed by
    /// most recently used items.
    pub fn search(
        &self,
        query: &str,
        kind_filter: Option<ClipboardKind>,
        limit: usize,
    ) -> Result<Vec<ClipboardEntry>, ClipboardError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let trimmed = query.trim();
        let like_pattern = if trimmed.is_empty() {
            None
        } else {
            Some(format!("%{}%", escape_like_pattern(trimmed)))
        };
        let kind_str = kind_filter.map(ClipboardKind::as_db_str);
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);

        let mut stmt = self.conn.prepare(
            "SELECT id, kind, text_content, blob_data, width, height, content_hash,
                    source_app, pinned, created_at, last_used_at
             FROM clipboard_entries
             WHERE (?1 IS NULL OR kind = ?1)
               AND (?2 IS NULL
                    OR COALESCE(text_content, '') LIKE ?2 ESCAPE '\\'
                    OR COALESCE(source_app, '') LIKE ?2 ESCAPE '\\')
             ORDER BY pinned DESC, last_used_at DESC, id DESC
             LIMIT ?3",
        )?;

        let rows = stmt.query_map(params![kind_str, like_pattern, limit_i64], map_entry_row)?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        Ok(entries)
    }

    /// Pins or unpins an entry by `id`. Pinned items are preserved across `clear_unpinned()`
    /// and automatic retention pruning.
    pub fn pin(&self, id: i64, pinned: bool) -> Result<bool, ClipboardError> {
        let updated = self.conn.execute(
            "UPDATE clipboard_entries SET pinned = ?1 WHERE id = ?2",
            params![i32::from(pinned), id],
        )?;
        Ok(updated > 0)
    }

    /// Updates `last_used_at` on `id` when an item is re-selected from history.
    pub fn touch(&self, id: i64) -> Result<bool, ClipboardError> {
        let ts = self.next_monotonic_timestamp_ms()?;
        let updated = self.conn.execute(
            "UPDATE clipboard_entries SET last_used_at = ?1 WHERE id = ?2",
            params![ts, id],
        )?;
        Ok(updated > 0)
    }

    /// Deletes a single entry by `id` (regardless of pin state).
    pub fn delete(&self, id: i64) -> Result<bool, ClipboardError> {
        let deleted = self.conn.execute(
            "DELETE FROM clipboard_entries WHERE id = ?1",
            params![id],
        )?;
        Ok(deleted > 0)
    }

    /// Deletes all unpinned entries while keeping every pinned entry intact.
    pub fn clear_unpinned(&self) -> Result<usize, ClipboardError> {
        let deleted = self
            .conn
            .execute("DELETE FROM clipboard_entries WHERE pinned = 0", [])?;
        Ok(deleted)
    }

    /// Retains at most `max_unpinned` most-recently-used unpinned items and deletes older
    /// unpinned items. **All pinned items are preserved forever.**
    pub fn prune_unpinned(&self, max_unpinned: usize) -> Result<usize, ClipboardError> {
        self.prune_unpinned_preserving_id(max_unpinned, None)
    }

    fn prune_unpinned_preserving_id(
        &self,
        max_unpinned: usize,
        keep_id_if_nonzero_cap: Option<i64>,
    ) -> Result<usize, ClipboardError> {
        if max_unpinned == 0 {
            let _ = keep_id_if_nonzero_cap;
            return self.clear_unpinned();
        }
        let keep_limit = i64::try_from(max_unpinned).unwrap_or(i64::MAX);
        let deleted = self.conn.execute(
            "DELETE FROM clipboard_entries
             WHERE pinned = 0
               AND id NOT IN (
                   SELECT id FROM clipboard_entries
                   WHERE pinned = 0
                   ORDER BY last_used_at DESC, id DESC
                   LIMIT ?1
               )",
            params![keep_limit],
        )?;
        Ok(deleted)
    }

    /// Total number of entries (pinned + unpinned) currently stored.
    pub fn count(&self) -> Result<usize, ClipboardError> {
        let n: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM clipboard_entries", [], |r| r.get(0))?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// Total number of pinned entries currently stored.
    pub fn count_pinned(&self) -> Result<usize, ClipboardError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM clipboard_entries WHERE pinned = 1",
            [],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    fn next_monotonic_timestamp_ms(&self) -> Result<i64, ClipboardError> {
        let wall_ms = current_unix_ms();
        let max_db_ts: Option<i64> = self
            .conn
            .query_row(
                "SELECT MAX(last_used_at) FROM clipboard_entries",
                [],
                |row| row.get(0),
            )?;
        let next = match max_db_ts {
            Some(prev) => wall_ms.max(prev.saturating_add(1)),
            None => wall_ms,
        };
        Ok(next)
    }
}

fn prepare_payload_columns(
    payload: &ClipboardPayload,
) -> Result<
    (
        ClipboardKind,
        Option<String>,
        Option<Vec<u8>>,
        Option<u32>,
        Option<u32>,
        String,
    ),
    ClipboardError,
> {
    match payload {
        ClipboardPayload::Text(text) => {
            if text.is_empty() {
                return Err(ClipboardError::InvalidPayload(
                    "Empty text payload".to_string(),
                ));
            }
            let hash = payload.content_hash();
            Ok((
                ClipboardKind::Text,
                Some(text.clone()),
                None,
                None,
                None,
                hash,
            ))
        }
        ClipboardPayload::ImagePng {
            png_bytes,
            width,
            height,
        } => {
            if png_bytes.is_empty() || *width == 0 || *height == 0 {
                return Err(ClipboardError::InvalidPayload(
                    "Empty or zero-dimension PNG payload".to_string(),
                ));
            }
            let hash = payload.content_hash();
            Ok((
                ClipboardKind::ImagePng,
                None,
                Some(png_bytes.clone()),
                Some(*width),
                Some(*height),
                hash,
            ))
        }
        ClipboardPayload::FileList(paths) => {
            let cleaned: Vec<String> = paths
                .iter()
                .map(|p| p.trim())
                .filter(|p| !p.is_empty())
                .map(ToOwned::to_owned)
                .collect();
            if cleaned.is_empty() {
                return Err(ClipboardError::InvalidPayload(
                    "Empty file list payload".to_string(),
                ));
            }
            let normalized = ClipboardPayload::FileList(cleaned.clone());
            let hash = normalized.content_hash();
            let joined = cleaned.join("\n");
            Ok((
                ClipboardKind::FileList,
                Some(joined),
                None,
                None,
                None,
                hash,
            ))
        }
    }
}

fn map_entry_row(row: &Row<'_>) -> rusqlite::Result<ClipboardEntry> {
    let kind_raw: String = row.get(1)?;
    let kind = ClipboardKind::from_db_str(&kind_raw).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            Box::new(e),
        )
    })?;
    let pinned_int: i64 = row.get(8)?;

    Ok(ClipboardEntry {
        id: row.get(0)?,
        kind,
        text_content: row.get(2)?,
        blob_data: row.get(3)?,
        width: row.get(4)?,
        height: row.get(5)?,
        content_hash: row.get(6)?,
        source_app: row.get(7)?,
        pinned: pinned_int != 0,
        created_at: row.get(9)?,
        last_used_at: row.get(10)?,
    })
}

fn escape_like_pattern(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

fn current_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
