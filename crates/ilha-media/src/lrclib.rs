use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{MediaError, MediaResult};

/// Required User-Agent header when querying LRCLIB.
pub const LRCLIB_USER_AGENT: &str = "Ilha/0.1";

/// Default LRCLIB base URL.
pub const LRCLIB_DEFAULT_BASE_URL: &str = "https://lrclib.net";

/// Track lookup parameters for LRCLIB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsQuery {
    pub track_name: String,
    pub artist_name: String,
    pub album_name: String,
    pub duration_ms: u64,
}

impl LyricsQuery {
    pub fn new(
        track_name: impl Into<String>,
        artist_name: impl Into<String>,
        album_name: impl Into<String>,
        duration_ms: u64,
    ) -> Self {
        Self {
            track_name: track_name.into(),
            artist_name: artist_name.into(),
            album_name: album_name.into(),
            duration_ms,
        }
    }
}

/// Lyrics payload fetched from LRCLIB (or a mock source).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FetchedLyrics {
    pub synced_lyrics: Option<String>,
    pub plain_lyrics: Option<String>,
    pub instrumental: bool,
    pub matched_track: Option<String>,
    pub matched_artist: Option<String>,
}

/// Trait abstracting lyric fetching (LRCLIB in production, mockable in unit tests).
pub trait LyricsFetcher: Send + Sync {
    fn fetch_lyrics(&self, query: &LyricsQuery) -> MediaResult<Option<FetchedLyrics>>;
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibApiRecord {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    album_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    plain_lyrics: Option<String>,
    #[serde(default)]
    synced_lyrics: Option<String>,
}

impl LrcLibApiRecord {
    fn has_usable_content(&self) -> bool {
        self.instrumental
            || self
                .synced_lyrics
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || self
                .plain_lyrics
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }

    fn into_fetched(self) -> FetchedLyrics {
        FetchedLyrics {
            synced_lyrics: self.synced_lyrics.filter(|s| !s.trim().is_empty()),
            plain_lyrics: self.plain_lyrics.filter(|s| !s.trim().is_empty()),
            instrumental: self.instrumental,
            matched_track: self.track_name,
            matched_artist: self.artist_name,
        }
    }
}

/// Pure-Rust LRCLIB HTTP client (`https://lrclib.net/api/get` + `/api/search` fallback)
/// sending `User-Agent: Ilha/0.1`.
pub struct LrcLibClient {
    base_url: String,
    agent: ureq::Agent,
}

impl Default for LrcLibClient {
    fn default() -> Self {
        Self::new()
    }
}

impl LrcLibClient {
    pub fn new() -> Self {
        Self::with_base_url_and_timeout(LRCLIB_DEFAULT_BASE_URL, Duration::from_secs(6))
    }

    pub fn with_base_url_and_timeout(base_url: impl Into<String>, timeout: Duration) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(timeout.min(Duration::from_secs(4)))
            .timeout(timeout)
            .user_agent(LRCLIB_USER_AGENT)
            .build();
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            agent,
        }
    }

    fn try_exact_get(&self, query: &LyricsQuery) -> MediaResult<Option<FetchedLyrics>> {
        let url = format!("{}/api/get", self.base_url);
        let mut req = self
            .agent
            .get(&url)
            .set("User-Agent", LRCLIB_USER_AGENT)
            .query("track_name", query.track_name.trim())
            .query("artist_name", query.artist_name.trim());

        if !query.album_name.trim().is_empty() {
            req = req.query("album_name", query.album_name.trim());
        }
        if query.duration_ms > 0 {
            let duration_secs = ((query.duration_ms as f64) / 1000.0).round() as u64;
            if duration_secs > 0 {
                req = req.query("duration", &duration_secs.to_string());
            }
        }

        match req.call() {
            Ok(resp) => {
                let record: LrcLibApiRecord = resp
                    .into_json()
                    .map_err(|e| MediaError::Json(e.to_string()))?;
                if record.has_usable_content() {
                    Ok(Some(record.into_fetched()))
                } else {
                    Ok(None)
                }
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(ureq::Error::Status(code, _)) => {
                Err(MediaError::Http(format!("LRCLIB /api/get HTTP {code}")))
            }
            Err(ureq::Error::Transport(err)) => Err(MediaError::Http(err.to_string())),
        }
    }

    fn try_search(
        &self,
        track_name: &str,
        artist_name: &str,
        album_name: &str,
        duration_ms: u64,
    ) -> MediaResult<Option<FetchedLyrics>> {
        let url = format!("{}/api/search", self.base_url);
        let req = self
            .agent
            .get(&url)
            .set("User-Agent", LRCLIB_USER_AGENT)
            .query("track_name", track_name.trim())
            .query("artist_name", artist_name.trim());

        let records: Vec<LrcLibApiRecord> = match req.call() {
            Ok(resp) => resp
                .into_json()
                .map_err(|e| MediaError::Json(e.to_string()))?,
            Err(ureq::Error::Status(404, _)) => return Ok(None),
            Err(ureq::Error::Status(code, _)) => {
                return Err(MediaError::Http(format!("LRCLIB /api/search HTTP {code}")));
            }
            Err(ureq::Error::Transport(err)) => return Err(MediaError::Http(err.to_string())),
        };

        let target_secs = (duration_ms > 0).then(|| (duration_ms as f64) / 1000.0);
        let norm_album = album_name.trim().to_lowercase();

        let best = records
            .into_iter()
            .filter(LrcLibApiRecord::has_usable_content)
            .max_by(|a, b| {
                score_search_candidate(a, target_secs, &norm_album)
                    .total_cmp(&score_search_candidate(b, target_secs, &norm_album))
            });

        Ok(best.map(LrcLibApiRecord::into_fetched))
    }
}

impl LyricsFetcher for LrcLibClient {
    fn fetch_lyrics(&self, query: &LyricsQuery) -> MediaResult<Option<FetchedLyrics>> {
        if query.track_name.trim().is_empty() {
            return Ok(None);
        }

        // 1. Exact `/api/get` lookup with track, artist, album, and duration.
        if !query.artist_name.trim().is_empty() {
            if let Ok(Some(exact)) = self.try_exact_get(query) {
                return Ok(Some(exact));
            }
        }

        // 2. Fallback to `/api/search` using exact track & artist.
        if let Some(found) = self.try_search(
            &query.track_name,
            &query.artist_name,
            &query.album_name,
            query.duration_ms,
        )? {
            return Ok(Some(found));
        }

        // 3. Secondary `/api/search` stripping common streaming suffixes like " - Remastered 2011"
        // or "(feat. ...)".
        let cleaned_title = strip_streaming_title_noise(&query.track_name);
        if cleaned_title != query.track_name.trim() && !cleaned_title.is_empty() {
            if let Some(found) = self.try_search(
                &cleaned_title,
                &query.artist_name,
                &query.album_name,
                query.duration_ms,
            )? {
                return Ok(Some(found));
            }
        }

        Ok(None)
    }
}

fn score_search_candidate(
    rec: &LrcLibApiRecord,
    target_secs: Option<f64>,
    norm_album: &str,
) -> f64 {
    let mut score = 0.0;
    if rec
        .synced_lyrics
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        score += 100.0;
    } else if rec
        .plain_lyrics
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        score += 40.0;
    } else if rec.instrumental {
        score += 20.0;
    }

    if let (Some(target), Some(cand_dur)) = (target_secs, rec.duration) {
        let diff = (target - cand_dur).abs();
        if diff <= 2.0 {
            score += 35.0 - diff;
        } else if diff <= 8.0 {
            score += 20.0 - diff;
        } else {
            score -= (diff * 0.5).min(25.0);
        }
    }

    if !norm_album.is_empty()
        && rec
            .album_name
            .as_deref()
            .is_some_and(|a| a.trim().to_lowercase() == norm_album)
    {
        score += 10.0;
    }

    score
}

/// Strips common Spotify/Apple Music title suffixes (`" - Remastered..."`, `" (Deluxe...)"`, `" (feat. ...)"`).
pub fn strip_streaming_title_noise(title: &str) -> String {
    let trimmed = title.trim();
    let base = if let Some((left, right)) = trimmed.split_once(" - ") {
        let r_low = right.to_lowercase();
        if r_low.contains("remaster")
            || r_low.contains("live")
            || r_low.contains("mono")
            || r_low.contains("stereo")
            || r_low.contains("version")
            || r_low.contains("edit")
        {
            left
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    let cleaned = if let Some(idx) = base.find(" (") {
        let suffix = base[idx..].to_lowercase();
        if suffix.contains("feat")
            || suffix.contains("ft.")
            || suffix.contains("remaster")
            || suffix.contains("deluxe")
            || suffix.contains("bonus")
        {
            &base[..idx]
        } else {
            base
        }
    } else {
        base
    };

    cleaned.trim().to_string()
}

/// Deterministic in-memory [`LyricsFetcher`] for offline unit testing and headless demos.
#[derive(Default)]
pub struct MockLyricsFetcher {
    response: std::sync::Mutex<Option<FetchedLyrics>>,
    calls: std::sync::Mutex<usize>,
}

impl MockLyricsFetcher {
    pub fn new(response: Option<FetchedLyrics>) -> Self {
        Self {
            response: std::sync::Mutex::new(response),
            calls: std::sync::Mutex::new(0),
        }
    }

    pub fn call_count(&self) -> usize {
        *self
            .calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl LyricsFetcher for MockLyricsFetcher {
    fn fetch_lyrics(&self, _query: &LyricsQuery) -> MediaResult<Option<FetchedLyrics>> {
        let mut calls = self
            .calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *calls += 1;
        let resp = self
            .response
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(resp.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn lrclib_client_sends_user_agent_and_falls_back_from_get_404_to_search() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");

        let server = thread::spawn(move || {
            // Request 1: /api/get -> return 404
            let (mut stream1, _) = listener.accept().expect("accept 1");
            let mut buf1 = [0u8; 2048];
            let n1 = stream1.read(&mut buf1).expect("read 1");
            let req1 = String::from_utf8_lossy(&buf1[..n1]);
            assert!(
                req1.contains("GET /api/get?"),
                "expected /api/get first, got: {req1}"
            );
            assert!(
                req1.to_ascii_lowercase().contains("user-agent: ilha/0.1"),
                "expected User-Agent: Ilha/0.1, got: {req1}"
            );
            stream1
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .expect("write 404");

            // Request 2: /api/search -> return JSON array with plain-only and synced candidate
            let (mut stream2, _) = listener.accept().expect("accept 2");
            let mut buf2 = [0u8; 2048];
            let n2 = stream2.read(&mut buf2).expect("read 2");
            let req2 = String::from_utf8_lossy(&buf2[..n2]);
            assert!(
                req2.contains("GET /api/search?"),
                "expected /api/search fallback, got: {req2}"
            );
            let body = r#"[
                {"trackName":"Starboy","artistName":"The Weeknd","duration":230.0,"plainLyrics":"Plain only","syncedLyrics":null},
                {"trackName":"Starboy","artistName":"The Weeknd","duration":230.0,"plainLyrics":"Plain","syncedLyrics":"[00:10.00]I'm tryna put you in the worst mood"}
            ]"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream2.write_all(resp.as_bytes()).expect("write 200");
        });

        let client = LrcLibClient::with_base_url_and_timeout(
            format!("http://{addr}"),
            Duration::from_secs(3),
        );
        let query = LyricsQuery::new("Starboy", "The Weeknd", "Starboy (Deluxe)", 230_000);
        let fetched = client
            .fetch_lyrics(&query)
            .expect("client should succeed")
            .expect("should return best search match");

        assert_eq!(
            fetched.synced_lyrics.as_deref(),
            Some("[00:10.00]I'm tryna put you in the worst mood")
        );
        server.join().expect("server thread cleanly finished");
    }

    #[test]
    fn strips_spotify_remaster_and_feat_suffixes() {
        assert_eq!(
            strip_streaming_title_noise("Heroes - 2017 Remaster"),
            "Heroes"
        );
        assert_eq!(
            strip_streaming_title_noise("Get Lucky (feat. Pharrell Williams)"),
            "Get Lucky"
        );
    }
}
