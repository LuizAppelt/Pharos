use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::MediaResult;
use crate::lrc::SyncedLyrics;

/// Persistent disk-cached record stored at `~/.ilha/lyrics_cache/<track_hash>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedTrackLyrics {
    pub track_title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub target_lang: String,
    pub is_portuguese: bool,
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    pub raw_lrc: Option<String>,
    pub synced: Option<SyncedLyrics>,
    pub cached_at_unix_secs: u64,
}

impl CachedTrackLyrics {
    pub fn has_translations(&self) -> bool {
        self.synced.as_ref().is_some_and(|s| {
            s.lines
                .iter()
                .any(|l| l.translated.as_deref().is_some_and(|t| !t.is_empty()))
        })
    }
}

/// Computes a deterministic 32-hex-character SHA-256 hash key for `(artist, track_title)`.
pub fn compute_track_hash(artist: &str, track_title: &str) -> String {
    let norm_artist = artist.trim().to_lowercase();
    let norm_title = track_title.trim().to_lowercase();

    let mut hasher = Sha256::new();
    hasher.update(norm_artist.as_bytes());
    hasher.update([0u8]);
    hasher.update(norm_title.as_bytes());
    let digest = hasher.finalize();

    let mut hex = String::with_capacity(32);
    for byte in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Persistent JSON disk cache for synced + translated lyrics (`~/.ilha/lyrics_cache/<track_hash>.json`).
#[derive(Debug, Clone)]
pub struct LyricsCache {
    cache_dir: PathBuf,
}

impl LyricsCache {
    /// Creates a [`LyricsCache`] rooted at `cache_dir`.
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            cache_dir: cache_dir.into(),
        }
    }

    /// Creates a [`LyricsCache`] using `~/.ilha/lyrics_cache`.
    pub fn with_default_dir() -> Self {
        Self::new(default_lyrics_cache_dir())
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Computes the exact `<cache_dir>/<track_hash>.json` file path for a track.
    pub fn entry_path(&self, artist: &str, track_title: &str) -> PathBuf {
        let hash = compute_track_hash(artist, track_title);
        self.cache_dir.join(format!("{hash}.json"))
    }

    /// Loads cached lyrics for `(artist, track_title)` if present and valid JSON.
    pub fn get(&self, artist: &str, track_title: &str) -> MediaResult<Option<CachedTrackLyrics>> {
        let path = self.entry_path(artist, track_title);
        if !path.exists() {
            return Ok(None);
        }
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        // Treat corrupted partial cache files gracefully as a cache miss rather than crashing.
        match serde_json::from_slice::<CachedTrackLyrics>(&bytes) {
            Ok(entry) => Ok(Some(entry)),
            Err(_) => Ok(None),
        }
    }

    /// Atomically persists `entry` to `<cache_dir>/<track_hash>.json`.
    pub fn put(&self, entry: &CachedTrackLyrics) -> MediaResult<PathBuf> {
        fs::create_dir_all(&self.cache_dir)?;
        let final_path = self.entry_path(&entry.artist, &entry.track_title);
        let json = serde_json::to_vec_pretty(entry)?;

        let tmp_name = format!(
            "{}.tmp.{}",
            final_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("entry.json"),
            std::process::id()
        );
        let tmp_path = self.cache_dir.join(tmp_name);

        fs::write(&tmp_path, &json)?;
        if fs::rename(&tmp_path, &final_path).is_err() {
            fs::write(&final_path, &json)?;
            let _ = fs::remove_file(&tmp_path);
        }

        Ok(final_path)
    }
}

/// Resolves `~/.ilha/lyrics_cache` on Windows (`USERPROFILE`) and Unix (`HOME`).
pub fn default_lyrics_cache_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".ilha").join("lyrics_cache")
}

pub(crate) fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lrc::LyricLine;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new() -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ilha_media_cache_test_{}_{}",
                std::process::id(),
                id
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp test cache dir");
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn disk_cache_roundtrip_and_case_insensitive_hash() {
        let temp = TempDirGuard::new();
        let cache = LyricsCache::new(&temp.0);

        assert_eq!(
            compute_track_hash("  Daft Punk ", "Digital Love"),
            compute_track_hash("daft punk", "digital love ")
        );

        assert_eq!(
            cache.get("Daft Punk", "Digital Love").expect("miss ok"),
            None
        );

        let mut synced =
            SyncedLyrics::parse_lrc("[00:14.20]Last night I had a dream about you").expect("lrc");
        synced.lines[0].translated = Some("Ontem à noite tive um sonho com você".to_string());
        synced.lines.push(LyricLine::with_translation(
            18_500,
            "In this dream, I'm dancing right beside you",
            Some("Nesse sonho, estou dançando bem ao seu lado".to_string()),
        ));

        let record = CachedTrackLyrics {
            track_title: "Digital Love".to_string(),
            artist: "Daft Punk".to_string(),
            album: "Discovery".to_string(),
            duration_ms: 301_000,
            target_lang: "pt-BR".to_string(),
            is_portuguese: false,
            instrumental: false,
            plain_lyrics: None,
            raw_lrc: Some("[00:14.20]Last night I had a dream about you".to_string()),
            synced: Some(synced),
            cached_at_unix_secs: 1_700_000_000,
        };

        let saved_path = cache.put(&record).expect("put should succeed");
        assert!(saved_path.exists());

        // Lookup with different casing/whitespace hits the exact same cached JSON file.
        let loaded = cache
            .get("daft punk", "DIGITAL LOVE")
            .expect("get should succeed")
            .expect("cached entry should exist");

        assert_eq!(loaded, record);
        assert!(loaded.has_translations());
    }
}
