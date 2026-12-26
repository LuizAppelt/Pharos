use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{MediaError, MediaResult};

/// Playback transport state reported by a media session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    #[default]
    Stopped,
}

/// Raw snapshot of an active media session discovered via SMTC (or a mock provider).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSessionSnapshot {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source_app_id: String,
    pub playback_status: PlaybackStatus,
    pub duration_ms: u64,
    pub position_ms: u64,
    /// Optional encoded album cover thumbnail bytes (PNG/JPEG/etc.).
    pub cover_art: Option<Vec<u8>>,
}

/// Lightweight descriptor used to rank multiple concurrent SMTC sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCandidate {
    pub source_app_id: String,
    pub playback_status: PlaybackStatus,
    pub is_system_current: bool,
}

/// Returns `true` if `source_app_id` belongs to Spotify (`Spotify.exe`,
/// `SpotifyAB.SpotifyMusic...`, etc.).
pub fn is_spotify_app_id(source_app_id: &str) -> bool {
    let lower = source_app_id.trim().to_ascii_lowercase();
    lower.contains("spotify")
}

/// Selects the highest-priority session index when multiple media sessions exist:
/// 1. `Playing` Spotify session
/// 2. `Playing` other media player (preferring Windows `GetCurrentSession` on ties)
/// 3. `Paused` Spotify session
/// 4. `Paused` other media player
/// 5. `Stopped` Spotify session
/// 6. `Stopped` other media player
pub fn select_preferred_session_index(candidates: &[SessionCandidate]) -> Option<usize> {
    candidates
        .iter()
        .enumerate()
        .max_by_key(|(_, cand)| {
            let spotify = is_spotify_app_id(&cand.source_app_id);
            let base = match (cand.playback_status, spotify) {
                (PlaybackStatus::Playing, true) => 100_i32,
                (PlaybackStatus::Playing, false) => 80,
                (PlaybackStatus::Paused, true) => 60,
                (PlaybackStatus::Paused, false) => 40,
                (PlaybackStatus::Stopped, true) => 20,
                (PlaybackStatus::Stopped, false) => 10,
            };
            let current_bonus = if cand.is_system_current { 5 } else { 0 };
            base + current_bonus
        })
        .map(|(idx, _)| idx)
}

/// Local wall-clock playback interpolator providing smooth sub-millisecond `position_ms`
/// between SMTC polls while `playback_status == PlaybackStatus::Playing`.
#[derive(Debug, Clone)]
pub struct PlaybackClock {
    track_key: Option<(String, String, String, String)>,
    last_raw_reported_ms: u64,
    anchor_position_ms: u64,
    anchor_instant: Instant,
    duration_ms: u64,
    status: PlaybackStatus,
}

impl Default for PlaybackClock {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaybackClock {
    pub fn new() -> Self {
        Self {
            track_key: None,
            last_raw_reported_ms: 0,
            anchor_position_ms: 0,
            anchor_instant: Instant::now(),
            duration_ms: 0,
            status: PlaybackStatus::Stopped,
        }
    }

    /// Synchronizes the local wall-clock anchor with a newly polled [`MediaSessionSnapshot`] at `now`.
    ///
    /// Note: Windows SMTC sessions (including Spotify) often keep `TimelineProperties.Position`
    /// constant between seeks/state transitions. If the same track remains `Playing` and the
    /// raw reported position has not changed since the previous poll, we keep interpolating smoothly
    /// from the existing wall-clock anchor rather than snapping backward!
    pub fn observe_poll(&mut self, snapshot: &MediaSessionSnapshot, now: Instant) -> u64 {
        let key = (
            snapshot.source_app_id.clone(),
            snapshot.title.clone(),
            snapshot.artist.clone(),
            snapshot.album.clone(),
        );
        self.duration_ms = snapshot.duration_ms;

        let same_track = self.track_key.as_ref() == Some(&key);
        let unchanged_raw_while_playing = same_track
            && self.status == PlaybackStatus::Playing
            && snapshot.playback_status == PlaybackStatus::Playing
            && snapshot.position_ms == self.last_raw_reported_ms;

        self.track_key = Some(key);
        self.last_raw_reported_ms = snapshot.position_ms;

        if unchanged_raw_while_playing {
            return self.position_at(now);
        }

        // If playback just transitioned from Playing -> Paused with an unchanged raw SMTC position,
        // freeze at our interpolated position unless SMTC gave an explicit new position.
        if same_track
            && self.status == PlaybackStatus::Playing
            && snapshot.playback_status == PlaybackStatus::Paused
            && snapshot.position_ms == self.anchor_position_ms
        {
            let frozen = self.position_at(now);
            self.anchor_position_ms = frozen;
            self.anchor_instant = now;
            self.status = PlaybackStatus::Paused;
            return frozen;
        }

        self.anchor_position_ms = clamp_duration(snapshot.position_ms, snapshot.duration_ms);
        self.anchor_instant = now;
        self.status = snapshot.playback_status;
        self.anchor_position_ms
    }

    pub fn on_play(&mut self, now: Instant) {
        if self.status != PlaybackStatus::Playing {
            self.anchor_instant = now;
            self.status = PlaybackStatus::Playing;
        }
    }

    pub fn on_pause(&mut self, now: Instant) {
        if self.status == PlaybackStatus::Playing {
            self.anchor_position_ms = self.position_at(now);
            self.anchor_instant = now;
            self.status = PlaybackStatus::Paused;
        }
    }

    pub fn on_seek(&mut self, position_ms: u64, now: Instant) {
        self.anchor_position_ms = clamp_duration(position_ms, self.duration_ms);
        self.last_raw_reported_ms = self.anchor_position_ms;
        self.anchor_instant = now;
    }

    pub fn status(&self) -> PlaybackStatus {
        self.status
    }

    pub fn position_now(&self) -> u64 {
        self.position_at(Instant::now())
    }

    pub fn position_at(&self, now: Instant) -> u64 {
        let pos = match self.status {
            PlaybackStatus::Playing => {
                let elapsed_ms = now
                    .checked_duration_since(self.anchor_instant)
                    .unwrap_or(Duration::ZERO)
                    .as_millis() as u64;
                self.anchor_position_ms.saturating_add(elapsed_ms)
            }
            PlaybackStatus::Paused | PlaybackStatus::Stopped => self.anchor_position_ms,
        };
        clamp_duration(pos, self.duration_ms)
    }
}

fn clamp_duration(pos_ms: u64, duration_ms: u64) -> u64 {
    if duration_ms > 0 {
        pos_ms.min(duration_ms)
    } else {
        pos_ms
    }
}

/// Clean transport & session discovery abstraction implemented by [`WindowsSmtcProvider`]
/// and [`MockMediaProvider`].
pub trait MediaProvider: Send + Sync {
    /// Polls the preferred active media session (`Ok(None)` if no media player session exists).
    fn poll_session(&self) -> MediaResult<Option<MediaSessionSnapshot>>;
    fn play(&self) -> MediaResult<()>;
    fn pause(&self) -> MediaResult<()>;
    fn toggle_play_pause(&self) -> MediaResult<()>;
    fn next(&self) -> MediaResult<()>;
    fn previous(&self) -> MediaResult<()>;
    fn seek_ms(&self, pos_ms: u64) -> MediaResult<()>;
}

// ============================================================================
// Windows WinRT GlobalSystemMediaTransportControlsSessionManager Implementation
// ============================================================================

/// Real Windows SMTC provider using `Windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager`.
///
/// Prioritizes Spotify (`Spotify.exe` / `SpotifyAB.SpotifyMusic`) when multiple sessions exist
/// and caches thumbnail cover art bytes across polls of the same track to minimize WinRT stream I/O.
#[derive(Default)]
pub struct WindowsSmtcProvider {
    cached_thumb: Mutex<Option<((String, String, String, String), Vec<u8>)>>,
}

impl WindowsSmtcProvider {
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(windows)]
mod winrt_impl {
    use super::*;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    /// Seconds between Windows FILETIME epoch (1601-01-01) and Unix epoch (1970-01-01).
    const WINDOWS_TO_UNIX_EPOCH_SECS: u64 = 11_644_473_600;
    const TICKS_PER_MS: i64 = 10_000;
    const MAX_THUMBNAIL_BYTES: u64 = 16 * 1024 * 1024;

    pub(super) fn ensure_com_initialized() {
        // Safe to call repeatedly per thread: returns S_OK, S_FALSE, or RPC_E_CHANGED_MODE (if STA).
        // All three mean COM is usable for WinRT activation on this thread.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
    }

    pub(super) fn map_status(
        status: GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    ) -> PlaybackStatus {
        if status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing {
            PlaybackStatus::Playing
        } else if status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused {
            PlaybackStatus::Paused
        } else {
            PlaybackStatus::Stopped
        }
    }

    pub(super) fn resolve_best_session()
    -> MediaResult<Option<(GlobalSystemMediaTransportControlsSession, SessionCandidate)>> {
        ensure_com_initialized();
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;

        let current_app_id = manager
            .GetCurrentSession()
            .ok()
            .and_then(|s| s.SourceAppUserModelId().ok())
            .map(|h| h.to_string_lossy());

        let sessions_view = manager.GetSessions()?;
        let count = sessions_view.Size()?;
        if count == 0 {
            if let Ok(curr) = manager.GetCurrentSession() {
                let app_id = curr
                    .SourceAppUserModelId()
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_default();
                let status = curr
                    .GetPlaybackInfo()
                    .and_then(|info| info.PlaybackStatus())
                    .map(map_status)
                    .unwrap_or(PlaybackStatus::Stopped);
                return Ok(Some((
                    curr,
                    SessionCandidate {
                        source_app_id: app_id,
                        playback_status: status,
                        is_system_current: true,
                    },
                )));
            }
            return Ok(None);
        }

        let mut sessions = Vec::with_capacity(count as usize);
        let mut candidates = Vec::with_capacity(count as usize);

        for i in 0..count {
            if let Ok(session) = sessions_view.GetAt(i) {
                let app_id = session
                    .SourceAppUserModelId()
                    .map(|h| h.to_string_lossy())
                    .unwrap_or_default();
                let status = session
                    .GetPlaybackInfo()
                    .and_then(|info| info.PlaybackStatus())
                    .map(map_status)
                    .unwrap_or(PlaybackStatus::Stopped);
                let is_current = current_app_id.as_deref() == Some(app_id.as_str());

                sessions.push(session);
                candidates.push(SessionCandidate {
                    source_app_id: app_id,
                    playback_status: status,
                    is_system_current: is_current,
                });
            }
        }

        let Some(best_idx) = select_preferred_session_index(&candidates) else {
            return Ok(None);
        };

        let cand = candidates.swap_remove(best_idx);
        let sess = sessions.swap_remove(best_idx);
        Ok(Some((sess, cand)))
    }

    pub(super) fn read_timeline(
        session: &GlobalSystemMediaTransportControlsSession,
        status: PlaybackStatus,
    ) -> (u64, u64) {
        let Ok(timeline) = session.GetTimelineProperties() else {
            return (0, 0);
        };
        let start_ticks = timeline.StartTime().map(|t| t.Duration).unwrap_or(0);
        let end_ticks = timeline.EndTime().map(|t| t.Duration).unwrap_or(0);
        let pos_ticks = timeline.Position().map(|t| t.Duration).unwrap_or(0);

        let duration_ms = ((end_ticks - start_ticks).max(0) / TICKS_PER_MS) as u64;
        let mut position_ms = ((pos_ticks - start_ticks).max(0) / TICKS_PER_MS) as u64;

        // Advance using SMTC's `LastUpdatedTime` wall-clock anchor while playing.
        if status == PlaybackStatus::Playing {
            if let Ok(last_updated) = timeline.LastUpdatedTime() {
                if last_updated.UniversalTime > 0 {
                    if let Some(now_ft_ticks) = current_windows_filetime_ticks() {
                        let delta_ticks = now_ft_ticks - last_updated.UniversalTime;
                        // Sanity bound: >= 0 and < 12 hours.
                        if (0..432_000_000_000).contains(&delta_ticks) {
                            let elapsed_ms = (delta_ticks / TICKS_PER_MS) as u64;
                            position_ms = position_ms.saturating_add(elapsed_ms);
                        }
                    }
                }
            }
        }

        (duration_ms, clamp_duration(position_ms, duration_ms))
    }

    fn current_windows_filetime_ticks() -> Option<i64> {
        let unix_dur = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let total_secs = unix_dur
            .as_secs()
            .checked_add(WINDOWS_TO_UNIX_EPOCH_SECS)?;
        let secs_ticks = (total_secs as i128).checked_mul(10_000_000)?;
        let subsec_ticks = i128::from(unix_dur.subsec_nanos() / 100);
        i64::try_from(secs_ticks + subsec_ticks).ok()
    }

    pub(super) fn read_thumbnail_bytes(
        thumb_ref: &IRandomAccessStreamReference,
    ) -> Option<Vec<u8>> {
        let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
        let size = stream.Size().ok()?;
        if size == 0 || size > MAX_THUMBNAIL_BYTES {
            return None;
        }

        let reader = DataReader::CreateDataReader(&stream).ok()?;
        let mut out = Vec::with_capacity(size as usize);
        let mut remaining = size as u32;

        while remaining > 0 {
            let loaded = reader.LoadAsync(remaining).ok()?.get().ok()?;
            if loaded == 0 {
                break;
            }
            let start = out.len();
            out.resize(start + loaded as usize, 0);
            if reader.ReadBytes(&mut out[start..]).is_err() {
                let _ = reader.Close();
                let _ = stream.Close();
                return None;
            }
            remaining = remaining.saturating_sub(loaded);
        }

        let _ = reader.Close();
        let _ = stream.Close();
        (!out.is_empty()).then_some(out)
    }

    pub(super) fn require_active_session() -> MediaResult<GlobalSystemMediaTransportControlsSession>
    {
        resolve_best_session()?
            .map(|(session, _)| session)
            .ok_or(MediaError::NoActiveSession)
    }
}

#[cfg(windows)]
impl MediaProvider for WindowsSmtcProvider {
    fn poll_session(&self) -> MediaResult<Option<MediaSessionSnapshot>> {
        let Some((session, candidate)) = winrt_impl::resolve_best_session()? else {
            return Ok(None);
        };

        let (title, artist, album, thumb_ref) = match session
            .TryGetMediaPropertiesAsync()
            .and_then(|op| op.get())
        {
            Ok(props) => {
                let title = props.Title().map(|s| s.to_string_lossy()).unwrap_or_default();
                let artist = props
                    .Artist()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default();
                let album = props
                    .AlbumTitle()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default();
                let thumb = props.Thumbnail().ok();
                (title, artist, album, thumb)
            }
            Err(_) => (String::new(), String::new(), String::new(), None),
        };

        // Ignore empty ghost shell sessions with no loaded track metadata and Stopped state.
        if title.trim().is_empty()
            && artist.trim().is_empty()
            && candidate.playback_status == PlaybackStatus::Stopped
        {
            return Ok(None);
        }

        let (duration_ms, position_ms) =
            winrt_impl::read_timeline(&session, candidate.playback_status);

        let track_key = (
            candidate.source_app_id.clone(),
            title.clone(),
            artist.clone(),
            album.clone(),
        );

        let cover_art = {
            let mut cache = self
                .cached_thumb
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((cached_key, bytes)) = cache.as_ref()
                && cached_key == &track_key
            {
                Some(bytes.clone())
            } else if let Some(ref thumb) = thumb_ref
                && let Some(bytes) = winrt_impl::read_thumbnail_bytes(thumb)
            {
                *cache = Some((track_key, bytes.clone()));
                Some(bytes)
            } else {
                None
            }
        };

        Ok(Some(MediaSessionSnapshot {
            title,
            artist,
            album,
            source_app_id: candidate.source_app_id,
            playback_status: candidate.playback_status,
            duration_ms,
            position_ms,
            cover_art,
        }))
    }

    fn play(&self) -> MediaResult<()> {
        let session = winrt_impl::require_active_session()?;
        let ok = session.TryPlayAsync()?.get()?;
        if ok {
            Ok(())
        } else {
            Err(MediaError::ControlRejected("play"))
        }
    }

    fn pause(&self) -> MediaResult<()> {
        let session = winrt_impl::require_active_session()?;
        let ok = session.TryPauseAsync()?.get()?;
        if ok {
            Ok(())
        } else {
            Err(MediaError::ControlRejected("pause"))
        }
    }

    fn toggle_play_pause(&self) -> MediaResult<()> {
        let session = winrt_impl::require_active_session()?;
        let ok = session.TryTogglePlayPauseAsync()?.get()?;
        if ok {
            Ok(())
        } else {
            Err(MediaError::ControlRejected("toggle_play_pause"))
        }
    }

    fn next(&self) -> MediaResult<()> {
        let session = winrt_impl::require_active_session()?;
        let ok = session.TrySkipNextAsync()?.get()?;
        if ok {
            Ok(())
        } else {
            Err(MediaError::ControlRejected("next"))
        }
    }

    fn previous(&self) -> MediaResult<()> {
        let session = winrt_impl::require_active_session()?;
        let ok = session.TrySkipPreviousAsync()?.get()?;
        if ok {
            Ok(())
        } else {
            Err(MediaError::ControlRejected("previous"))
        }
    }

    fn seek_ms(&self, pos_ms: u64) -> MediaResult<()> {
        let session = winrt_impl::require_active_session()?;
        let start_ticks = session
            .GetTimelineProperties()
            .ok()
            .and_then(|t| t.StartTime().ok())
            .map(|t| t.Duration)
            .unwrap_or(0);
        let target_ticks = start_ticks.saturating_add((pos_ms as i64).saturating_mul(10_000));
        let ok = session
            .TryChangePlaybackPositionAsync(target_ticks)?
            .get()?;
        if ok {
            Ok(())
        } else {
            Err(MediaError::ControlRejected("seek_ms"))
        }
    }
}

#[cfg(not(windows))]
impl MediaProvider for WindowsSmtcProvider {
    fn poll_session(&self) -> MediaResult<Option<MediaSessionSnapshot>> {
        Err(MediaError::Unsupported(
            "Windows SMTC is only available on Windows",
        ))
    }
    fn play(&self) -> MediaResult<()> {
        Err(MediaError::Unsupported(
            "Windows SMTC is only available on Windows",
        ))
    }
    fn pause(&self) -> MediaResult<()> {
        Err(MediaError::Unsupported(
            "Windows SMTC is only available on Windows",
        ))
    }
    fn toggle_play_pause(&self) -> MediaResult<()> {
        Err(MediaError::Unsupported(
            "Windows SMTC is only available on Windows",
        ))
    }
    fn next(&self) -> MediaResult<()> {
        Err(MediaError::Unsupported(
            "Windows SMTC is only available on Windows",
        ))
    }
    fn previous(&self) -> MediaResult<()> {
        Err(MediaError::Unsupported(
            "Windows SMTC is only available on Windows",
        ))
    }
    fn seek_ms(&self, _pos_ms: u64) -> MediaResult<()> {
        Err(MediaError::Unsupported(
            "Windows SMTC is only available on Windows",
        ))
    }
}

// ============================================================================
// MockMediaProvider for Unit Tests & Headless Demo
// ============================================================================

#[derive(Debug, Default)]
struct MockState {
    playlist: Vec<MediaSessionSnapshot>,
    current_index: usize,
    active: bool,
    play_calls: usize,
    pause_calls: usize,
    toggle_calls: usize,
    next_calls: usize,
    previous_calls: usize,
    seek_calls: Vec<u64>,
}

/// Thread-safe mock [`MediaProvider`] for deterministic unit tests and `--headless-demo`.
#[derive(Clone, Default)]
pub struct MockMediaProvider {
    state: Arc<Mutex<MockState>>,
}

impl MockMediaProvider {
    pub fn new_empty() -> Self {
        Self::default()
    }

    pub fn new_with_session(session: MediaSessionSnapshot) -> Self {
        Self::new_with_playlist(vec![session])
    }

    pub fn new_with_playlist(playlist: Vec<MediaSessionSnapshot>) -> Self {
        let active = !playlist.is_empty();
        Self {
            state: Arc::new(Mutex::new(MockState {
                playlist,
                current_index: 0,
                active,
                ..MockState::default()
            })),
        }
    }

    pub fn set_session(&self, session: Option<MediaSessionSnapshot>) {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match session {
            Some(s) => {
                st.playlist = vec![s];
                st.current_index = 0;
                st.active = true;
            }
            None => {
                st.playlist.clear();
                st.current_index = 0;
                st.active = false;
            }
        }
    }

    pub fn control_counts(&self) -> (usize, usize, usize, usize, usize) {
        let st = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            st.play_calls,
            st.pause_calls,
            st.toggle_calls,
            st.next_calls,
            st.previous_calls,
        )
    }

    pub fn seek_history(&self) -> Vec<u64> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .seek_calls
            .clone()
    }
}

impl MediaProvider for MockMediaProvider {
    fn poll_session(&self) -> MediaResult<Option<MediaSessionSnapshot>> {
        let st = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !st.active || st.playlist.is_empty() {
            return Ok(None);
        }
        Ok(st.playlist.get(st.current_index).cloned())
    }

    fn play(&self) -> MediaResult<()> {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !st.active || st.playlist.is_empty() {
            return Err(MediaError::NoActiveSession);
        }
        st.play_calls += 1;
        let idx = st.current_index;
        st.playlist[idx].playback_status = PlaybackStatus::Playing;
        Ok(())
    }

    fn pause(&self) -> MediaResult<()> {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !st.active || st.playlist.is_empty() {
            return Err(MediaError::NoActiveSession);
        }
        st.pause_calls += 1;
        let idx = st.current_index;
        st.playlist[idx].playback_status = PlaybackStatus::Paused;
        Ok(())
    }

    fn toggle_play_pause(&self) -> MediaResult<()> {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !st.active || st.playlist.is_empty() {
            return Err(MediaError::NoActiveSession);
        }
        st.toggle_calls += 1;
        let idx = st.current_index;
        st.playlist[idx].playback_status = match st.playlist[idx].playback_status {
            PlaybackStatus::Playing => PlaybackStatus::Paused,
            PlaybackStatus::Paused | PlaybackStatus::Stopped => PlaybackStatus::Playing,
        };
        Ok(())
    }

    fn next(&self) -> MediaResult<()> {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !st.active || st.playlist.is_empty() {
            return Err(MediaError::NoActiveSession);
        }
        st.next_calls += 1;
        st.current_index = (st.current_index + 1) % st.playlist.len();
        let idx = st.current_index;
        st.playlist[idx].position_ms = 0;
        Ok(())
    }

    fn previous(&self) -> MediaResult<()> {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !st.active || st.playlist.is_empty() {
            return Err(MediaError::NoActiveSession);
        }
        st.previous_calls += 1;
        st.current_index = if st.current_index == 0 {
            st.playlist.len() - 1
        } else {
            st.current_index - 1
        };
        let idx = st.current_index;
        st.playlist[idx].position_ms = 0;
        Ok(())
    }

    fn seek_ms(&self, pos_ms: u64) -> MediaResult<()> {
        let mut st = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !st.active || st.playlist.is_empty() {
            return Err(MediaError::NoActiveSession);
        }
        st.seek_calls.push(pos_ms);
        let idx = st.current_index;
        let dur = st.playlist[idx].duration_ms;
        st.playlist[idx].position_ms = clamp_duration(pos_ms, dur);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prioritizes_spotify_over_browsers_and_falls_back_cleanly() {
        assert!(is_spotify_app_id("Spotify.exe"));
        assert!(is_spotify_app_id("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(!is_spotify_app_id("chrome.exe"));

        // Both Chrome and Spotify playing -> Spotify wins even if Chrome is Windows' system current!
        let cands = vec![
            SessionCandidate {
                source_app_id: "chrome.exe".into(),
                playback_status: PlaybackStatus::Playing,
                is_system_current: true,
            },
            SessionCandidate {
                source_app_id: "Spotify.exe".into(),
                playback_status: PlaybackStatus::Playing,
                is_system_current: false,
            },
        ];
        assert_eq!(select_preferred_session_index(&cands), Some(1));

        // Both VLC and Store Spotify paused -> Spotify wins
        let paused = vec![
            SessionCandidate {
                source_app_id: "vlc.exe".into(),
                playback_status: PlaybackStatus::Paused,
                is_system_current: true,
            },
            SessionCandidate {
                source_app_id: "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".into(),
                playback_status: PlaybackStatus::Paused,
                is_system_current: false,
            },
        ];
        assert_eq!(select_preferred_session_index(&paused), Some(1));

        // No Spotify running -> falls back to active browser / Apple Music / VLC
        let fallback = vec![
            SessionCandidate {
                source_app_id: "msedge.exe".into(),
                playback_status: PlaybackStatus::Paused,
                is_system_current: false,
            },
            SessionCandidate {
                source_app_id: "AppleMusic.exe".into(),
                playback_status: PlaybackStatus::Playing,
                is_system_current: false,
            },
        ];
        assert_eq!(select_preferred_session_index(&fallback), Some(1));
    }

    #[test]
    fn playback_clock_interpolates_while_playing_and_freezes_when_paused() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new();
        let snap = MediaSessionSnapshot {
            title: "Veridis Quo".into(),
            artist: "Daft Punk".into(),
            album: "Discovery".into(),
            source_app_id: "Spotify.exe".into(),
            playback_status: PlaybackStatus::Playing,
            duration_ms: 100_000,
            position_ms: 10_000,
            cover_art: None,
        };

        assert_eq!(clock.observe_poll(&snap, t0), 10_000);
        // 350ms later without polling -> smooth local interpolation
        assert_eq!(clock.position_at(t0 + Duration::from_millis(350)), 10_350);

        // Next SMTC poll at +600ms still reports stale raw position 10_000 (typical Spotify behavior) ->
        // clock must NOT snap backward to 10_000!
        assert_eq!(
            clock.observe_poll(&snap, t0 + Duration::from_millis(600)),
            10_600
        );

        // Pause at +1000ms -> freezes at 11_000
        clock.on_pause(t0 + Duration::from_millis(1_000));
        assert_eq!(clock.position_at(t0 + Duration::from_millis(5_000)), 11_000);

        // Seek to 42_000 and resume
        clock.on_seek(42_000, t0 + Duration::from_millis(5_000));
        clock.on_play(t0 + Duration::from_millis(5_000));
        assert_eq!(clock.position_at(t0 + Duration::from_millis(5_250)), 42_250);

        // Clamps to duration_ms
        assert_eq!(clock.position_at(t0 + Duration::from_secs(120)), 100_000);
    }

    #[test]
    fn mock_media_provider_executes_all_playback_controls() {
        let track1 = MediaSessionSnapshot {
            title: "Song A".into(),
            artist: "Artist A".into(),
            album: "Album A".into(),
            source_app_id: "Spotify.exe".into(),
            playback_status: PlaybackStatus::Paused,
            duration_ms: 180_000,
            position_ms: 5_000,
            cover_art: None,
        };
        let track2 = MediaSessionSnapshot {
            title: "Song B".into(),
            artist: "Artist B".into(),
            album: "Album B".into(),
            source_app_id: "Spotify.exe".into(),
            playback_status: PlaybackStatus::Playing,
            duration_ms: 200_000,
            position_ms: 0,
            cover_art: None,
        };

        let provider = MockMediaProvider::new_with_playlist(vec![track1, track2]);
        provider.play().expect("play");
        assert_eq!(
            provider.poll_session().expect("poll").expect("some").playback_status,
            PlaybackStatus::Playing
        );

        provider.pause().expect("pause");
        assert_eq!(
            provider.poll_session().expect("poll").expect("some").playback_status,
            PlaybackStatus::Paused
        );

        provider.toggle_play_pause().expect("toggle");
        assert_eq!(
            provider.poll_session().expect("poll").expect("some").playback_status,
            PlaybackStatus::Playing
        );

        provider.seek_ms(45_000).expect("seek");
        assert_eq!(
            provider.poll_session().expect("poll").expect("some").position_ms,
            45_000
        );

        provider.next().expect("next");
        assert_eq!(
            provider.poll_session().expect("poll").expect("some").title,
            "Song B"
        );

        provider.previous().expect("previous");
        assert_eq!(
            provider.poll_session().expect("poll").expect("some").title,
            "Song A"
        );
        assert_eq!(provider.control_counts(), (1, 1, 1, 1, 1));
        assert_eq!(provider.seek_history(), vec![45_000]);
    }
}
