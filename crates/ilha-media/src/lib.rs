//! `ilha-media`: Pure-Rust Windows SMTC / Spotify media controller, adaptive album
//! accent color extractor, LRCLIB `.lrc` time-synced lyrics engine, persistent JSON disk
//! cache, and Portuguese (`pt-BR`) lyric translation for the Ilha Dynamic Island.

pub mod accent;
pub mod cache;
pub mod error;
pub mod lrc;
pub mod lrclib;
pub mod smtc;
pub mod translate;

pub use accent::{RgbColor, extract_vibrant_accent, extract_vibrant_accent_from_rgba};
pub use cache::{CachedTrackLyrics, LyricsCache, compute_track_hash, default_lyrics_cache_dir};
pub use error::{MediaError, MediaResult};
pub use lrc::{LrcMetadata, LyricLine, SyncedLyricWindow, SyncedLyrics};
pub use lrclib::{
    FetchedLyrics, LRCLIB_DEFAULT_BASE_URL, LRCLIB_USER_AGENT, LrcLibClient, LyricsFetcher,
    LyricsQuery, MockLyricsFetcher, strip_streaming_title_noise,
};
pub use smtc::{
    MediaProvider, MediaSessionSnapshot, MockMediaProvider, PlaybackClock, PlaybackStatus,
    SessionCandidate, WindowsSmtcProvider, is_spotify_app_id, select_preferred_session_index,
};
pub use translate::{
    DEFAULT_TARGET_LANG, HttpLyricTranslator, LyricTranslator, MockLyricTranslator,
    are_lyrics_portuguese, is_portuguese_text, populate_translations_gracefully,
};

use std::time::Instant;

/// Complete, UI-ready snapshot combining media session state, interpolated playback position,
/// adaptive album glow accent RGB, and real-time synced + translated lyrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaNowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source_app_id: String,
    pub is_spotify: bool,
    pub playback_status: PlaybackStatus,
    pub duration_ms: u64,
    pub position_ms: u64,
    pub cover_art: Option<Vec<u8>>,
    pub accent_color: Option<RgbColor>,
    pub lyric_window: SyncedLyricWindow,
    pub has_lyrics: bool,
    pub is_portuguese_lyrics: bool,
}

use serde::{Deserialize, Serialize};

/// High-level lyrics resolver combining `~/.ilha/lyrics_cache/<track_hash>.json`,
/// LRCLIB `.lrc` lookup, and `pt-BR` batch translation.
pub struct LyricsEngine {
    cache: LyricsCache,
    fetcher: Box<dyn LyricsFetcher>,
    translator: Option<Box<dyn LyricTranslator>>,
    target_lang: String,
}

impl LyricsEngine {
    pub fn new(
        cache: LyricsCache,
        fetcher: Box<dyn LyricsFetcher>,
        translator: Option<Box<dyn LyricTranslator>>,
    ) -> Self {
        Self {
            cache,
            fetcher,
            translator,
            target_lang: DEFAULT_TARGET_LANG.to_string(),
        }
    }

    /// Creates a production [`LyricsEngine`] wired to `~/.ilha/lyrics_cache`, [`LrcLibClient`],
    /// and [`HttpLyricTranslator`] (`pt-BR`).
    pub fn new_default() -> Self {
        Self::new(
            LyricsCache::with_default_dir(),
            Box::new(LrcLibClient::new()),
            Some(Box::new(HttpLyricTranslator::new())),
        )
    }

    pub fn set_target_lang(&mut self, target_lang: impl Into<String>) {
        self.target_lang = target_lang.into();
    }

    pub fn cache(&self) -> &LyricsCache {
        &self.cache
    }

    /// Resolves synced + translated lyrics for `query`, loading instantaneously from
    /// disk cache on repeat plays and persisting newly fetched/translated tracks.
    pub fn resolve(&self, query: &LyricsQuery) -> MediaResult<Option<CachedTrackLyrics>> {
        if query.track_name.trim().is_empty() {
            return Ok(None);
        }

        // 1. Check persistent JSON disk cache first.
        if let Ok(Some(mut cached)) = self.cache.get(&query.artist_name, &query.track_name) {
            // If cached offline earlier without translations (and not Portuguese/instrumental),
            // attempt a translation upgrade when a translator is configured.
            let needs_translation_upgrade = !cached.is_portuguese
                && !cached.instrumental
                && !cached.has_translations()
                && cached.target_lang == self.target_lang
                && self.translator.is_some();

            if needs_translation_upgrade
                && let (Some(translator), Some(synced)) =
                    (self.translator.as_deref(), cached.synced.as_mut())
            {
                let skipped_pt = populate_translations_gracefully(
                    &mut synced.lines,
                    translator,
                    &self.target_lang,
                );
                cached.is_portuguese = skipped_pt;
                if skipped_pt || cached.has_translations() {
                    let _ = self.cache.put(&cached);
                }
            }
            return Ok(Some(cached));
        }

        // 2. Fetch from LRCLIB (gracefully returning Ok(None) if offline or not found).
        let fetched = match self.fetcher.fetch_lyrics(query) {
            Ok(Some(f)) => f,
            Ok(None) | Err(_) => return Ok(None),
        };

        let mut synced_opt = if let Some(ref raw_lrc) = fetched.synced_lyrics {
            SyncedLyrics::parse_lrc(raw_lrc)
                .ok()
                .map(|s| s.with_duration_ms(query.duration_ms))
        } else if let Some(ref plain) = fetched.plain_lyrics {
            Some(SyncedLyrics::from_plain_lyrics(plain, query.duration_ms))
        } else {
            None
        };

        let mut is_pt = false;
        if let Some(ref mut synced) = synced_opt {
            if let Some(translator) = self.translator.as_deref() {
                is_pt = populate_translations_gracefully(
                    &mut synced.lines,
                    translator,
                    &self.target_lang,
                );
            } else {
                is_pt = are_lyrics_portuguese(&synced.lines);
            }
        }

        let entry = CachedTrackLyrics {
            track_title: query.track_name.clone(),
            artist: query.artist_name.clone(),
            album: query.album_name.clone(),
            duration_ms: query.duration_ms,
            target_lang: self.target_lang.clone(),
            is_portuguese: is_pt,
            instrumental: fetched.instrumental,
            plain_lyrics: fetched.plain_lyrics,
            raw_lrc: fetched.synced_lyrics,
            synced: synced_opt,
            cached_at_unix_secs: cache::current_unix_secs(),
        };

        let _ = self.cache.put(&entry);
        Ok(Some(entry))
    }
}

/// All-in-one media & lyrics controller combining `MediaProvider` (SMTC / Spotify),
/// local wall-clock playback interpolation, album cover accent color extraction, and
/// time-synced + `pt-BR` translated lyrics.
pub struct MediaLyricsController {
    provider: Box<dyn MediaProvider>,
    lyrics_engine: LyricsEngine,
    clock: PlaybackClock,
    last_session: Option<MediaSessionSnapshot>,
    current_track_key: Option<(String, String)>,
    current_accent: Option<RgbColor>,
    accent_computed_for_art: bool,
    current_lyrics: Option<CachedTrackLyrics>,
    lyrics_attempted_for_track: bool,
}

impl MediaLyricsController {
    /// Creates a production controller wired to Windows SMTC (`WindowsSmtcProvider`),
    /// LRCLIB, `pt-BR` translation, and `~/.ilha/lyrics_cache`.
    pub fn new_windows() -> Self {
        Self::with_components(
            Box::new(WindowsSmtcProvider::new()),
            LyricsEngine::new_default(),
        )
    }

    /// Creates a controller with custom / mock provider and lyrics engine.
    pub fn with_components(provider: Box<dyn MediaProvider>, lyrics_engine: LyricsEngine) -> Self {
        Self {
            provider,
            lyrics_engine,
            clock: PlaybackClock::new(),
            last_session: None,
            current_track_key: None,
            current_accent: None,
            accent_computed_for_art: false,
            current_lyrics: None,
            lyrics_attempted_for_track: false,
        }
    }

    /// Polls the underlying [`MediaProvider`], updates wall-clock position interpolation,
    /// extracts dominant vibrant RGB accent color when album cover bytes arrive, and resolves
    /// cached/LRCLIB synced + translated lyrics on track change.
    pub fn poll(&mut self) -> MediaResult<Option<MediaNowPlaying>> {
        let Some(session) = self.provider.poll_session()? else {
            self.last_session = None;
            self.current_track_key = None;
            self.current_accent = None;
            self.accent_computed_for_art = false;
            self.current_lyrics = None;
            self.lyrics_attempted_for_track = false;
            return Ok(None);
        };

        let now = Instant::now();
        let pos_ms = self.clock.observe_poll(&session, now);

        let track_key = (
            session.artist.trim().to_lowercase(),
            session.title.trim().to_lowercase(),
        );

        if self.current_track_key.as_ref() != Some(&track_key) {
            self.current_track_key = Some(track_key);
            self.current_accent = None;
            self.accent_computed_for_art = false;
            self.current_lyrics = None;
            self.lyrics_attempted_for_track = false;
        }

        if !self.accent_computed_for_art
            && let Some(ref art_bytes) = session.cover_art
        {
            self.current_accent = extract_vibrant_accent(art_bytes);
            self.accent_computed_for_art = true;
        }

        if !self.lyrics_attempted_for_track && !session.title.trim().is_empty() {
            let query = LyricsQuery::new(
                &session.title,
                &session.artist,
                &session.album,
                session.duration_ms,
            );
            self.current_lyrics = self.lyrics_engine.resolve(&query).ok().flatten();
            self.lyrics_attempted_for_track = true;
        }

        self.last_session = Some(session);
        Ok(self.build_snapshot_at_pos(pos_ms))
    }

    /// Zero-I/O 60/120fps frame update: uses local wall-clock interpolation while `Playing`
    /// and binary-searches `sync_at(position_ms)` for smooth lyric progress without calling WinRT/HTTP.
    pub fn tick(&self) -> Option<MediaNowPlaying> {
        self.tick_at(Instant::now())
    }

    pub fn tick_at(&self, now: Instant) -> Option<MediaNowPlaying> {
        let pos_ms = self.clock.position_at(now);
        self.build_snapshot_at_pos(pos_ms)
    }

    fn build_snapshot_at_pos(&self, pos_ms: u64) -> Option<MediaNowPlaying> {
        let session = self.last_session.as_ref()?;
        let (lyric_window, has_lyrics, is_pt) = match self.current_lyrics.as_ref() {
            Some(cached) => {
                let win = cached
                    .synced
                    .as_ref()
                    .map(|s| s.sync_at_with_duration(pos_ms, Some(session.duration_ms)))
                    .unwrap_or_default();
                let has = cached.synced.as_ref().is_some_and(|s| !s.is_empty());
                (win, has, cached.is_portuguese)
            }
            None => (SyncedLyricWindow::default(), false, false),
        };

        Some(MediaNowPlaying {
            title: session.title.clone(),
            artist: session.artist.clone(),
            album: session.album.clone(),
            source_app_id: session.source_app_id.clone(),
            is_spotify: is_spotify_app_id(&session.source_app_id),
            playback_status: self.clock.status(),
            duration_ms: session.duration_ms,
            position_ms: pos_ms,
            cover_art: session.cover_art.clone(),
            accent_color: self.current_accent,
            lyric_window,
            has_lyrics,
            is_portuguese_lyrics: is_pt,
        })
    }

    pub fn play(&mut self) -> MediaResult<()> {
        self.provider.play()?;
        self.clock.on_play(Instant::now());
        if let Some(ref mut s) = self.last_session {
            s.playback_status = PlaybackStatus::Playing;
        }
        Ok(())
    }

    pub fn pause(&mut self) -> MediaResult<()> {
        self.provider.pause()?;
        self.clock.on_pause(Instant::now());
        if let Some(ref mut s) = self.last_session {
            s.playback_status = PlaybackStatus::Paused;
        }
        Ok(())
    }

    pub fn toggle_play_pause(&mut self) -> MediaResult<()> {
        self.provider.toggle_play_pause()?;
        let now = Instant::now();
        match self.clock.status() {
            PlaybackStatus::Playing => {
                self.clock.on_pause(now);
                if let Some(ref mut s) = self.last_session {
                    s.playback_status = PlaybackStatus::Paused;
                }
            }
            PlaybackStatus::Paused | PlaybackStatus::Stopped => {
                self.clock.on_play(now);
                if let Some(ref mut s) = self.last_session {
                    s.playback_status = PlaybackStatus::Playing;
                }
            }
        }
        Ok(())
    }

    pub fn next(&mut self) -> MediaResult<()> {
        self.provider.next()
    }

    pub fn previous(&mut self) -> MediaResult<()> {
        self.provider.previous()
    }

    pub fn seek_ms(&mut self, pos_ms: u64) -> MediaResult<()> {
        self.provider.seek_ms(pos_ms)?;
        self.clock.on_seek(pos_ms, Instant::now());
        if let Some(ref mut s) = self.last_session {
            s.position_ms = pos_ms;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;
    use std::sync::Arc;
    use std::time::Duration;

    fn make_cover_png() -> Vec<u8> {
        let mut img = RgbaImage::from_pixel(16, 16, Rgba([10, 10, 14, 255]));
        for y in 4..12 {
            for x in 4..12 {
                img.put_pixel(x, y, Rgba([168, 72, 245, 255])); // vibrant violet
            }
        }
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("encode cover");
        out
    }

    struct SharedFetcher(Arc<MockLyricsFetcher>);
    impl LyricsFetcher for SharedFetcher {
        fn fetch_lyrics(&self, query: &LyricsQuery) -> MediaResult<Option<FetchedLyrics>> {
            self.0.fetch_lyrics(query)
        }
    }

    struct SharedTranslator(Arc<MockLyricTranslator>);
    impl LyricTranslator for SharedTranslator {
        fn translate_batch(
            &self,
            lines: &[String],
            target_lang: &str,
        ) -> MediaResult<Vec<Option<String>>> {
            self.0.translate_batch(lines, target_lang)
        }
    }

    #[test]
    fn end_to_end_controller_syncs_interpolates_translates_and_hits_disk_cache() {
        let cache_dir = std::env::temp_dir().join(format!(
            "ilha_media_e2e_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&cache_dir);

        let fetcher = Arc::new(MockLyricsFetcher::new(Some(FetchedLyrics {
            synced_lyrics: Some(
                "[00:05.00]Around the world, around the world\n[00:15.00]One more time, celebrate"
                    .into(),
            ),
            plain_lyrics: None,
            instrumental: false,
            matched_track: Some("One More Time".into()),
            matched_artist: Some("Daft Punk".into()),
        })));
        let translator = Arc::new(MockLyricTranslator::new());

        let engine = LyricsEngine::new(
            LyricsCache::new(&cache_dir),
            Box::new(SharedFetcher(Arc::clone(&fetcher))),
            Some(Box::new(SharedTranslator(Arc::clone(&translator)))),
        );

        let session = MediaSessionSnapshot {
            title: "One More Time".into(),
            artist: "Daft Punk".into(),
            album: "Discovery".into(),
            source_app_id: "Spotify.exe".into(),
            playback_status: PlaybackStatus::Playing,
            duration_ms: 30_000,
            position_ms: 10_000,
            cover_art: Some(make_cover_png()),
        };
        let provider = MockMediaProvider::new_with_session(session.clone());
        let mut controller =
            MediaLyricsController::with_components(Box::new(provider), engine);

        let snap = controller
            .poll()
            .expect("poll ok")
            .expect("active session");
        assert!(snap.is_spotify);
        assert!(snap.has_lyrics);
        assert!(!snap.is_portuguese_lyrics);
        let accent = snap.accent_color.expect("vibrant violet accent extracted");
        assert!(accent.b > 160 && accent.r > 100);

        let current = snap.lyric_window.current.expect("active line at 10s");
        assert_eq!(current.text, "Around the world, around the world");
        assert_eq!(
            current.translated.as_deref(),
            Some("[pt-BR] Around the world, around the world")
        );
        assert!((snap.lyric_window.current_progress_0_to_1 - 0.5).abs() < 0.05);

        // Seek to 20s -> jumps immediately into second line!
        controller.seek_ms(20_000).expect("seek");
        let after_seek = controller
            .tick_at(Instant::now() + Duration::from_millis(2_500))
            .expect("tick");
        assert_eq!(after_seek.position_ms, 22_500);
        assert_eq!(
            after_seek
                .lyric_window
                .current
                .as_ref()
                .map(|l| l.text.as_str()),
            Some("One more time, celebrate")
        );

        assert_eq!(fetcher.call_count(), 1);
        assert_eq!(translator.call_count(), 1);

        // Second controller instance with the same cache dir must load instantaneously
        // from disk cache without invoking LRCLIB or translator!
        let engine2 = LyricsEngine::new(
            LyricsCache::new(&cache_dir),
            Box::new(SharedFetcher(Arc::clone(&fetcher))),
            Some(Box::new(SharedTranslator(Arc::clone(&translator)))),
        );
        let mut controller2 = MediaLyricsController::with_components(
            Box::new(MockMediaProvider::new_with_session(session)),
            engine2,
        );
        let cached_snap = controller2.poll().expect("poll2").expect("snap2");
        assert!(cached_snap.has_lyrics);
        assert_eq!(
            cached_snap
                .lyric_window
                .current
                .and_then(|l| l.translated)
                .as_deref(),
            Some("[pt-BR] Around the world, around the world")
        );
        assert_eq!(fetcher.call_count(), 1, "must hit JSON disk cache");
        assert_eq!(translator.call_count(), 1, "must reuse cached translation");

        let _ = std::fs::remove_dir_all(&cache_dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_smtc_provider_smoke_poll_never_panics() {
        let provider = WindowsSmtcProvider::new();
        // Whether or not a live media player is open on the host machine, polling SMTC
        // must complete cleanly without panicking.
        let _ = provider.poll_session();
    }
}
