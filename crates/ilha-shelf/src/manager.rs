use crate::bundle::create_zip_bundle;
use crate::error::{Result, ShelfError};
use crate::metadata::{
    classify_path, probe_image_dimensions, probe_image_dimensions_bytes, sanitize_file_name,
};
use crate::models::{PathFormat, ShelfCategory, ShelfIndex, ShelfItem, ShelfOrigin};
use crate::win32_hdrop::{write_hdrop_to_clipboard, write_text_to_clipboard};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Default expiration duration for unpinned managed temporary items (24 hours).
pub const DEFAULT_TEMP_EXPIRY_MS: u64 = 24 * 60 * 60 * 1000;

/// Manages the NotchNook-style temporary File Shelf backed by `<root>/index.json`
/// and `<root>/items/<id>/`.
#[derive(Debug)]
pub struct ShelfManager {
    root_dir: PathBuf,
    index: ShelfIndex,
}

impl ShelfManager {
    /// Returns the default shelf storage directory (`~/.ilha/shelf`).
    pub fn default_root_dir() -> Option<PathBuf> {
        ["USERPROFILE", "HOME"]
            .iter()
            .filter_map(|k| std::env::var_os(k))
            .map(PathBuf::from)
            .find(|p| !p.as_os_str().is_empty())
            .map(|home| home.join(".ilha").join("shelf"))
    }

    /// Opens the shelf at `~/.ilha/shelf`, creating directories if needed.
    pub fn open_default() -> Result<Self> {
        let root = Self::default_root_dir().ok_or_else(|| {
            ShelfError::InvalidInput("could not determine user home directory".into())
        })?;
        Self::open(root)
    }

    /// Opens or initializes a shelf rooted at `root_dir`.
    pub fn open(root_dir: impl Into<PathBuf>) -> Result<Self> {
        let root_dir = root_dir.into();
        fs::create_dir_all(root_dir.join("items"))?;

        let index_path = root_dir.join("index.json");
        let index = if index_path.is_file() {
            let raw = fs::read_to_string(&index_path)?;
            if raw.trim().is_empty() {
                ShelfIndex::empty()
            } else {
                serde_json::from_str(&raw)?
            }
        } else {
            ShelfIndex::empty()
        };

        let mut mgr = Self { root_dir, index };
        mgr.sort_items();
        Ok(mgr)
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Returns staged items ordered with pinned items first, then most recently staged.
    pub fn items(&self) -> &[ShelfItem] {
        &self.index.items
    }

    pub fn get(&self, id: &str) -> Option<&ShelfItem> {
        self.index.items.iter().find(|i| i.id == id)
    }

    /// Stages one or more existing local files/folders by **reference** (zero disk copy).
    /// Re-staging an already tracked path refreshes its timestamp and metadata in place.
    pub fn stage_files<P: AsRef<Path>>(&mut self, paths: &[P]) -> Result<Vec<ShelfItem>> {
        if paths.is_empty() {
            return Err(ShelfError::EmptySelection);
        }

        let mut staged = Vec::with_capacity(paths.len());
        let now = now_ms();

        for raw in paths {
            let path = raw.as_ref();
            if !path.exists() {
                return Err(ShelfError::MissingSourceFile(path.to_path_buf()));
            }
            let normalized = normalize_path(path);
            let meta = fs::metadata(&normalized)?;
            let byte_size = if meta.is_file() { meta.len() } else { 0 };
            let file_name = normalized
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| normalized.to_string_lossy().into_owned());
            let category = if meta.is_dir() {
                ShelfCategory::Other
            } else {
                classify_path(&normalized)
            };
            let image_dimensions = if category == ShelfCategory::Image && meta.is_file() {
                probe_image_dimensions(&normalized)
            } else {
                None
            };

            if let Some(existing) = self
                .index
                .items
                .iter_mut()
                .find(|i| i.origin == ShelfOrigin::ExternalReference && i.file_path == normalized)
            {
                existing.byte_size = byte_size;
                existing.image_dimensions = image_dimensions;
                existing.missing = false;
                existing.staged_at_ms = now;
                staged.push(existing.clone());
                continue;
            }

            let item = ShelfItem {
                id: next_id(),
                file_name,
                file_path: normalized,
                category,
                origin: ShelfOrigin::ExternalReference,
                byte_size,
                image_dimensions,
                pinned: false,
                missing: false,
                staged_at_ms: now,
            };
            staged.push(item.clone());
            self.index.items.push(item);
        }

        self.sort_items();
        self.save_index()?;
        Ok(staged)
    }

    /// Stages a text snippet as a temporary managed file inside `<root>/items/<id>/`.
    pub fn stage_snippet(&mut self, title: &str, text: &str) -> Result<ShelfItem> {
        if text.is_empty() {
            return Err(ShelfError::InvalidInput("snippet text is empty".into()));
        }
        let id = next_id();
        let mut safe = sanitize_file_name(title, "snippet");
        if !safe.contains('.') {
            safe.push_str(".txt");
        }
        let dir = self.item_dir(&id);
        fs::create_dir_all(&dir)?;
        let file_path = dir.join(&safe);
        fs::write(&file_path, text.as_bytes())?;

        let item = ShelfItem {
            id,
            file_name: safe,
            file_path,
            category: ShelfCategory::Snippet,
            origin: ShelfOrigin::ManagedTemp,
            byte_size: text.len() as u64,
            image_dimensions: None,
            pinned: false,
            missing: false,
            staged_at_ms: now_ms(),
        };
        self.index.items.push(item.clone());
        self.sort_items();
        self.save_index()?;
        Ok(item)
    }

    /// Stages in-memory image bytes (e.g., PNG/JPEG screenshot) as a managed temp file.
    pub fn stage_image_bytes(&mut self, name: &str, bytes: &[u8]) -> Result<ShelfItem> {
        if bytes.is_empty() {
            return Err(ShelfError::InvalidInput("image payload is empty".into()));
        }
        let id = next_id();
        let mut safe = sanitize_file_name(name, "image");
        if Path::new(&safe).extension().is_none() {
            safe.push_str(".png");
        }
        let dir = self.item_dir(&id);
        fs::create_dir_all(&dir)?;
        let file_path = dir.join(&safe);
        fs::write(&file_path, bytes)?;

        let item = ShelfItem {
            id,
            file_name: safe,
            file_path,
            category: ShelfCategory::Image,
            origin: ShelfOrigin::ManagedTemp,
            byte_size: bytes.len() as u64,
            image_dimensions: probe_image_dimensions_bytes(bytes),
            pinned: false,
            missing: false,
            staged_at_ms: now_ms(),
        };
        self.index.items.push(item.clone());
        self.sort_items();
        self.save_index()?;
        Ok(item)
    }

    /// Pins or unpins an item. Pinned items survive `clear_unpinned` and `prune_expired`.
    pub fn set_pinned(&mut self, id: &str, pinned: bool) -> Result<ShelfItem> {
        let updated = {
            let item = self
                .index
                .items
                .iter_mut()
                .find(|i| i.id == id)
                .ok_or_else(|| ShelfError::ItemNotFound(id.to_string()))?;
            item.pinned = pinned;
            item.clone()
        };
        self.sort_items();
        self.save_index()?;
        Ok(updated)
    }

    /// Checks every staged item on disk, updating its `missing` flag.
    /// Returns the IDs of items currently missing from disk.
    pub fn refresh_integrity(&mut self) -> Result<Vec<String>> {
        let mut missing_ids = Vec::new();
        let mut changed = false;

        for item in &mut self.index.items {
            let is_missing = !item.file_path.exists();
            if item.missing != is_missing {
                item.missing = is_missing;
                changed = true;
            }
            if is_missing {
                missing_ids.push(item.id.clone());
            }
        }

        if changed {
            self.save_index()?;
        }
        Ok(missing_ids)
    }

    /// Removes all items whose underlying file no longer exists on disk.
    pub fn prune_missing(&mut self) -> Result<usize> {
        let before = self.index.items.len();
        let mut removed_managed = Vec::new();
        self.index.items.retain(|item| {
            let exists = item.file_path.exists();
            if !exists && item.origin == ShelfOrigin::ManagedTemp {
                removed_managed.push(item.id.clone());
            }
            exists
        });
        for id in removed_managed {
            self.cleanup_managed_dir(&id);
        }
        let removed = before - self.index.items.len();
        if removed > 0 {
            self.save_index()?;
        }
        Ok(removed)
    }

    /// Removes unpinned `ManagedTemp` items older than `max_age_ms`, deleting their temp files.
    /// Pinned items and `ExternalReference` items are NEVER deleted by expiration.
    pub fn prune_expired(&mut self, max_age_ms: u64) -> Result<usize> {
        self.prune_expired_at(now_ms(), max_age_ms)
    }

    /// Deterministic clock variant of [`Self::prune_expired`] for unit testing.
    pub fn prune_expired_at(&mut self, now_ms: u64, max_age_ms: u64) -> Result<usize> {
        let mut expired_ids = Vec::new();
        self.index.items.retain(|item| {
            let is_expired = item.origin == ShelfOrigin::ManagedTemp
                && !item.pinned
                && now_ms.saturating_sub(item.staged_at_ms) >= max_age_ms;
            if is_expired {
                expired_ids.push(item.id.clone());
                false
            } else {
                true
            }
        });
        for id in &expired_ids {
            self.cleanup_managed_dir(id);
        }
        if !expired_ids.is_empty() {
            self.save_index()?;
        }
        Ok(expired_ids.len())
    }

    /// Removes a single item by ID. Deletes temp storage ONLY if `ShelfOrigin::ManagedTemp`.
    pub fn remove_item(&mut self, id: &str) -> Result<ShelfItem> {
        let pos = self
            .index
            .items
            .iter()
            .position(|i| i.id == id)
            .ok_or_else(|| ShelfError::ItemNotFound(id.to_string()))?;
        let removed = self.index.items.remove(pos);
        if removed.origin == ShelfOrigin::ManagedTemp {
            self.cleanup_managed_dir(&removed.id);
        }
        self.save_index()?;
        Ok(removed)
    }

    /// Removes all unpinned items while preserving every pinned item.
    pub fn clear_unpinned(&mut self) -> Result<usize> {
        let before = self.index.items.len();
        let mut to_cleanup = Vec::new();
        self.index.items.retain(|item| {
            if item.pinned {
                true
            } else {
                if item.origin == ShelfOrigin::ManagedTemp {
                    to_cleanup.push(item.id.clone());
                }
                false
            }
        });
        for id in to_cleanup {
            self.cleanup_managed_dir(&id);
        }
        let removed = before - self.index.items.len();
        if removed > 0 {
            self.save_index()?;
        }
        Ok(removed)
    }

    /// Clears every item on the shelf (including pinned). External files on disk are NEVER deleted.
    pub fn clear_all(&mut self) -> Result<usize> {
        let count = self.index.items.len();
        let managed_ids: Vec<String> = self
            .index
            .items
            .iter()
            .filter(|i| i.origin == ShelfOrigin::ManagedTemp)
            .map(|i| i.id.clone())
            .collect();
        self.index.items.clear();
        for id in managed_ids {
            self.cleanup_managed_dir(&id);
        }
        if count > 0 {
            self.save_index()?;
        }
        Ok(count)
    }

    /// Formats selected (or all existing) item paths for pasting into terminals or AI prompts.
    pub fn format_paths(&self, ids: Option<&[&str]>, format: PathFormat) -> Result<String> {
        let selected = self.resolve_existing_items(ids)?;
        let formatted: Vec<String> = selected
            .iter()
            .map(|item| {
                let raw = item.file_path.to_string_lossy();
                match format {
                    PathFormat::Lines => raw.into_owned(),
                    PathFormat::AtMentions => {
                        if raw.contains(' ') {
                            format!("@\"{raw}\"")
                        } else {
                            format!("@{raw}")
                        }
                    }
                    PathFormat::QuotedSpaces => {
                        if raw.contains(' ') {
                            format!("\"{raw}\"")
                        } else {
                            raw.into_owned()
                        }
                    }
                }
            })
            .collect();

        let sep = match format {
            PathFormat::QuotedSpaces => " ",
            PathFormat::Lines | PathFormat::AtMentions => "\n",
        };
        Ok(formatted.join(sep))
    }

    /// Copies formatted file paths of selected (or all) existing items to the Windows clipboard.
    pub fn copy_paths_to_clipboard(
        &self,
        ids: Option<&[&str]>,
        format: PathFormat,
    ) -> Result<String> {
        let text = self.format_paths(ids, format)?;
        write_text_to_clipboard(&text)?;
        Ok(text)
    }

    /// Copies selected (or all) existing shelf items to the Windows clipboard as `CF_HDROP`
    /// so they can be pasted directly into Explorer, browsers, Discord, Slack, or IDEs.
    pub fn copy_to_clipboard_hdrop(&self, ids: Option<&[&str]>) -> Result<Vec<PathBuf>> {
        let selected = self.resolve_existing_items(ids)?;
        let paths: Vec<PathBuf> = selected.iter().map(|i| i.file_path.clone()).collect();
        write_hdrop_to_clipboard(&paths)?;
        Ok(paths)
    }

    /// Bundles selected (or all) existing shelf items into a single `.zip` archive staged on
    /// the shelf as a `ManagedTemp` `Archive` item.
    pub fn bundle_to_zip(
        &mut self,
        ids: Option<&[&str]>,
        zip_name: Option<&str>,
    ) -> Result<ShelfItem> {
        let selected: Vec<ShelfItem> = self
            .resolve_existing_items(ids)?
            .into_iter()
            .cloned()
            .collect();
        let refs: Vec<&ShelfItem> = selected.iter().collect();

        let id = next_id();
        let mut safe_name = sanitize_file_name(zip_name.unwrap_or("ilha-bundle.zip"), "ilha-bundle.zip");
        if !safe_name.to_ascii_lowercase().ends_with(".zip") {
            safe_name.push_str(".zip");
        }
        let dir = self.item_dir(&id);
        fs::create_dir_all(&dir)?;
        let dest_zip = dir.join(&safe_name);

        let byte_size = match create_zip_bundle(&refs, &dest_zip) {
            Ok(size) => size,
            Err(e) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(e);
            }
        };

        let item = ShelfItem {
            id,
            file_name: safe_name,
            file_path: dest_zip,
            category: ShelfCategory::Archive,
            origin: ShelfOrigin::ManagedTemp,
            byte_size,
            image_dimensions: None,
            pinned: false,
            missing: false,
            staged_at_ms: now_ms(),
        };
        self.index.items.push(item.clone());
        self.sort_items();
        self.save_index()?;
        Ok(item)
    }

    fn resolve_existing_items(&self, ids: Option<&[&str]>) -> Result<Vec<&ShelfItem>> {
        let picked: Vec<&ShelfItem> = match ids {
            Some(list) => {
                let mut out = Vec::with_capacity(list.len());
                for id in list {
                    let item = self
                        .get(id)
                        .ok_or_else(|| ShelfError::ItemNotFound((*id).to_string()))?;
                    if item.file_path.exists() {
                        out.push(item);
                    }
                }
                out
            }
            None => self
                .index
                .items
                .iter()
                .filter(|item| item.file_path.exists())
                .collect(),
        };
        if picked.is_empty() {
            return Err(ShelfError::EmptySelection);
        }
        Ok(picked)
    }

    fn item_dir(&self, id: &str) -> PathBuf {
        self.root_dir.join("items").join(id)
    }

    fn cleanup_managed_dir(&self, id: &str) {
        let dir = self.item_dir(id);
        let _ = fs::remove_dir_all(dir);
    }

    fn sort_items(&mut self) {
        self.index.items.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.staged_at_ms.cmp(&a.staged_at_ms))
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    fn save_index(&self) -> Result<()> {
        fs::create_dir_all(&self.root_dir)?;
        let index_path = self.root_dir.join("index.json");
        let tmp_path = self.root_dir.join("index.json.tmp");
        let json = serde_json::to_string_pretty(&self.index)?;
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, &index_path)?;
        Ok(())
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // Strip Windows extended-length prefix `\\?\` so Explorer, CF_HDROP, and prompts receive clean paths.
    let s = canonical.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        canonical
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn next_id() -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("sh_{}_{}", now_ms(), seq)
}
