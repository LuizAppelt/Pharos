use serde::{Deserialize, Serialize};

use crate::error::{MediaError, MediaResult};

/// Default fallback window (in ms) used to compute `current_progress_0_to_1`
/// for the final lyric line when total track duration is unknown.
const DEFAULT_LAST_LINE_DURATION_MS: u64 = 5_000;

/// Single time-synced lyric line paired with an optional translation (e.g. `pt-BR`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    /// Start timestamp in milliseconds from track start.
    pub start_ms: u64,
    /// Original lyric line text.
    pub text: String,
    /// Optional translated line text (e.g., Portuguese `pt-BR`), `None` if already Portuguese or unavailable.
    pub translated: Option<String>,
}

impl LyricLine {
    pub fn new(start_ms: u64, text: impl Into<String>) -> Self {
        Self {
            start_ms,
            text: text.into(),
            translated: None,
        }
    }

    pub fn with_translation(
        start_ms: u64,
        text: impl Into<String>,
        translated: Option<String>,
    ) -> Self {
        Self {
            start_ms,
            text: text.into(),
            translated,
        }
    }
}

/// Optional `.lrc` header metadata tags.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LrcMetadata {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// Global offset tag (`[offset:+/-ms]`) applied during parsing.
    pub offset_ms: i64,
}

/// Sliding active lyric view returned by [`SyncedLyrics::sync_at`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncedLyricWindow {
    pub previous: Option<LyricLine>,
    pub current: Option<LyricLine>,
    pub current_progress_0_to_1: f32,
    pub next: Option<LyricLine>,
}

impl Default for SyncedLyricWindow {
    fn default() -> Self {
        Self {
            previous: None,
            current: None,
            current_progress_0_to_1: 0.0,
            next: None,
        }
    }
}

/// Parsed, chronologically sorted `.lrc` document supporting `O(log n)` binary-search sync.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedLyrics {
    pub metadata: LrcMetadata,
    pub lines: Vec<LyricLine>,
    /// Optional known track duration in milliseconds for accurate progress on the final line.
    pub duration_ms: Option<u64>,
}

impl SyncedLyrics {
    /// Parses a complete `.lrc` text supporting `[mm:ss.xx]`, `[mm:ss.xxx]`, `[mm:ss]`,
    /// multi-timestamp lines (`[00:10.00][00:30.00]Chorus`), `[offset:+/-ms]`, metadata tags,
    /// and enhanced inline word timestamps (`<00:11.20>`).
    pub fn parse_lrc(input: &str) -> MediaResult<Self> {
        let mut metadata = LrcMetadata::default();
        let mut raw_entries: Vec<(usize, u64, String)> = Vec::new();
        let mut seq = 0_usize;

        for raw_line in input.lines() {
            let line = raw_line.trim_matches(|c| c == '\r' || c == '\u{feff}').trim();
            if line.is_empty() {
                continue;
            }

            let mut cursor = line;
            let mut timestamps: Vec<u64> = Vec::new();

            while let Some(rest) = cursor.strip_prefix('[') {
                let Some(close_idx) = rest.find(']') else {
                    break;
                };
                let tag_body = rest[..close_idx].trim();
                let after_bracket = &rest[close_idx + 1..];

                if let Some(ts_ms) = parse_timestamp_tag(tag_body) {
                    timestamps.push(ts_ms);
                    cursor = after_bracket;
                } else if timestamps.is_empty() && try_parse_metadata_tag(tag_body, &mut metadata)? {
                    cursor = after_bracket;
                } else {
                    break;
                }
            }

            if !timestamps.is_empty() {
                let cleaned_text = strip_inline_word_timestamps(cursor).trim().to_string();
                for ts in timestamps {
                    raw_entries.push((seq, ts, cleaned_text.clone()));
                    seq += 1;
                }
            }
        }

        let offset = metadata.offset_ms;
        let mut lines: Vec<(usize, LyricLine)> = raw_entries
            .into_iter()
            .map(|(ord, ts, text)| {
                let adjusted = (ts as i64).saturating_add(offset).max(0) as u64;
                (ord, LyricLine::new(adjusted, text))
            })
            .collect();

        // Sort chronologically while preserving original file order on identical timestamps.
        lines.sort_by(|(ord_a, a), (ord_b, b)| {
            a.start_ms.cmp(&b.start_ms).then_with(|| ord_a.cmp(ord_b))
        });

        Ok(Self {
            metadata,
            lines: lines.into_iter().map(|(_, line)| line).collect(),
            duration_ms: None,
        })
    }

    /// Builds an evenly spaced fallback `SyncedLyrics` from plain unsynced lyrics
    /// when a song has `plainLyrics` on LRCLIB without `syncedLyrics`.
    pub fn from_plain_lyrics(plain: &str, duration_ms: u64) -> Self {
        let raw_lines: Vec<String> = plain
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .map(ToOwned::to_owned)
            .collect();

        if raw_lines.is_empty() {
            return Self {
                metadata: LrcMetadata::default(),
                lines: Vec::new(),
                duration_ms: (duration_ms > 0).then_some(duration_ms),
            };
        }

        let effective_duration = if duration_ms > 0 {
            duration_ms
        } else {
            (raw_lines.len() as u64).saturating_mul(3_500)
        };
        let step = (effective_duration / (raw_lines.len() as u64).max(1)).max(1);

        let lines = raw_lines
            .into_iter()
            .enumerate()
            .map(|(idx, text)| LyricLine::new((idx as u64).saturating_mul(step), text))
            .collect();

        Self {
            metadata: LrcMetadata::default(),
            lines,
            duration_ms: Some(effective_duration),
        }
    }

    /// Attaches a known track duration (in ms) used to compute progress on the final lyric line.
    pub fn with_duration_ms(mut self, duration_ms: u64) -> Self {
        if duration_ms > 0 {
            self.duration_ms = Some(duration_ms);
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Returns the index of the currently active lyric line at `position_ms` via binary search.
    pub fn active_index_at(&self, position_ms: u64) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let upper = self.lines.partition_point(|line| line.start_ms <= position_ms);
        upper.checked_sub(1)
    }

    /// Binary-searches the active lyric window (`previous`, `current`, `current_progress_0_to_1`, `next`)
    /// at `position_ms`.
    pub fn sync_at(&self, position_ms: u64) -> SyncedLyricWindow {
        self.sync_at_with_duration(position_ms, self.duration_ms)
    }

    /// Binary-searches the active lyric window using an explicit track `duration_ms` override
    /// for computing progress on the last line.
    pub fn sync_at_with_duration(
        &self,
        position_ms: u64,
        duration_ms: Option<u64>,
    ) -> SyncedLyricWindow {
        if self.lines.is_empty() {
            return SyncedLyricWindow::default();
        }

        let Some(curr_idx) = self.active_index_at(position_ms) else {
            // Playback is in the intro before the first timestamped line.
            return SyncedLyricWindow {
                previous: None,
                current: None,
                current_progress_0_to_1: 0.0,
                next: self.lines.first().cloned(),
            };
        };

        let current_line = &self.lines[curr_idx];
        let previous = curr_idx
            .checked_sub(1)
            .and_then(|idx| self.lines.get(idx).cloned());
        let next_line = self.lines.get(curr_idx + 1).cloned();

        let start_ms = current_line.start_ms;
        let end_ms = if let Some(ref next) = next_line {
            next.start_ms
        } else {
            duration_ms
                .or(self.duration_ms)
                .filter(|&d| d > start_ms)
                .unwrap_or_else(|| start_ms.saturating_add(DEFAULT_LAST_LINE_DURATION_MS))
        };

        let progress = if end_ms <= start_ms {
            1.0
        } else {
            let elapsed = position_ms.saturating_sub(start_ms);
            let span = end_ms - start_ms;
            ((elapsed as f64) / (span as f64)).clamp(0.0, 1.0) as f32
        };

        SyncedLyricWindow {
            previous,
            current: Some(current_line.clone()),
            current_progress_0_to_1: progress,
            next: next_line,
        }
    }
}

/// Parses `mm:ss`, `mm:ss.x`, `mm:ss.xx`, `mm:ss.xxx`, or `mm:ss:xx` into milliseconds.
fn parse_timestamp_tag(tag: &str) -> Option<u64> {
    let colon_pos = tag.find(':')?;
    let mins_str = &tag[..colon_pos];
    if mins_str.is_empty() || !mins_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let minutes: u64 = mins_str.parse().ok()?;

    let rest = &tag[colon_pos + 1..];
    let (secs_str, frac_opt) = if let Some(dot_pos) = rest.find(['.', ':']) {
        (&rest[..dot_pos], Some(&rest[dot_pos + 1..]))
    } else {
        (rest, None)
    };

    if secs_str.is_empty() || !secs_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds: u64 = secs_str.parse().ok()?;
    if seconds >= 60 && frac_opt.is_none() && mins_str.len() > 3 {
        return None;
    }

    let frac_ms: u64 = match frac_opt {
        None => 0,
        Some(f) if f.is_empty() => 0,
        Some(f) => {
            if !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            match f.len() {
                1 => f.parse::<u64>().ok()?.saturating_mul(100),
                2 => f.parse::<u64>().ok()?.saturating_mul(10),
                3 => f.parse::<u64>().ok()?,
                _ => f[..3].parse::<u64>().ok()?,
            }
        }
    };

    Some(
        minutes
            .saturating_mul(60_000)
            .saturating_add(seconds.saturating_mul(1_000))
            .saturating_add(frac_ms),
    )
}

fn try_parse_metadata_tag(tag: &str, metadata: &mut LrcMetadata) -> MediaResult<bool> {
    let Some(colon_pos) = tag.find(':') else {
        return Ok(false);
    };
    let key = tag[..colon_pos].trim();
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_') {
        return Ok(false);
    }
    let value = tag[colon_pos + 1..].trim();

    match key.to_ascii_lowercase().as_str() {
        "ti" | "title" => {
            if !value.is_empty() {
                metadata.title = Some(value.to_string());
            }
            Ok(true)
        }
        "ar" | "artist" => {
            if !value.is_empty() {
                metadata.artist = Some(value.to_string());
            }
            Ok(true)
        }
        "al" | "album" => {
            if !value.is_empty() {
                metadata.album = Some(value.to_string());
            }
            Ok(true)
        }
        "offset" => {
            if !value.is_empty() {
                let cleaned = value.trim_end_matches("ms").trim();
                let parsed = cleaned.parse::<i64>().map_err(|_| {
                    MediaError::Parse(format!("invalid [offset:...] value: '{value}'"))
                })?;
                metadata.offset_ms = parsed;
            }
            Ok(true)
        }
        // Standard ignored metadata headers (`by`, `au`, `length`, `re`, `ve`, `id`, `tool`).
        _ => Ok(true),
    }
}

/// Removes inline enhanced LRC karaoke word tags like `<00:14.25>` while leaving normal `<text>` untouched.
fn strip_inline_word_timestamps(text: &str) -> String {
    if !text.contains('<') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open_idx) = rest.find('<') {
        out.push_str(&rest[..open_idx]);
        let after_open = &rest[open_idx + 1..];
        if let Some(close_idx) = after_open.find('>') {
            let candidate = &after_open[..close_idx];
            if parse_timestamp_tag(candidate).is_some() {
                rest = &after_open[close_idx + 1..];
                continue;
            }
        }
        out.push('<');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_centiseconds_milliseconds_metadata_and_multi_timestamps() {
        let raw = "\u{feff}[ti: Waters of March ]\r\n\
                   [ar: Elis Regina & Tom Jobim]\n\
                   [al: Elis & Tom]\n\
                   [00:05.50]A stick, a stone\n\
                   [00:10.125][00:30.25]It's the end of the road\n\
                   [00:20.05]It's the rest of a stump\n";

        let parsed = SyncedLyrics::parse_lrc(raw).expect("valid LRC should parse");
        assert_eq!(parsed.metadata.title.as_deref(), Some("Waters of March"));
        assert_eq!(
            parsed.metadata.artist.as_deref(),
            Some("Elis Regina & Tom Jobim")
        );
        assert_eq!(parsed.metadata.album.as_deref(), Some("Elis & Tom"));
        assert_eq!(parsed.lines.len(), 4);

        assert_eq!(parsed.lines[0].start_ms, 5_500);
        assert_eq!(parsed.lines[0].text, "A stick, a stone");

        assert_eq!(parsed.lines[1].start_ms, 10_125);
        assert_eq!(parsed.lines[1].text, "It's the end of the road");

        assert_eq!(parsed.lines[2].start_ms, 20_050);
        assert_eq!(parsed.lines[2].text, "It's the rest of a stump");

        assert_eq!(parsed.lines[3].start_ms, 30_250);
        assert_eq!(parsed.lines[3].text, "It's the end of the road");
    }

    #[test]
    fn applies_positive_and_negative_offsets_with_zero_floor() {
        let pos_lrc = "[offset:+400]\n[00:01.00]First\n[00:02.500]Second";
        let pos = SyncedLyrics::parse_lrc(pos_lrc).expect("positive offset LRC");
        assert_eq!(pos.metadata.offset_ms, 400);
        assert_eq!(pos.lines[0].start_ms, 1_400);
        assert_eq!(pos.lines[1].start_ms, 2_900);

        let neg_lrc = "[OFFSET: -750]\n[00:00.30]Clamped to zero\n[00:05.00]Shifted back";
        let neg = SyncedLyrics::parse_lrc(neg_lrc).expect("negative offset LRC");
        assert_eq!(neg.metadata.offset_ms, -750);
        assert_eq!(neg.lines[0].start_ms, 0);
        assert_eq!(neg.lines[1].start_ms, 4_250);
    }

    #[test]
    fn strips_enhanced_lrc_inline_word_tags_and_preserves_brackets_in_lyrics() {
        let raw = "[01:02.30]<01:02.30>Hello <01:02.80>world [live]";
        let parsed = SyncedLyrics::parse_lrc(raw).expect("enhanced LRC should parse");
        assert_eq!(parsed.lines.len(), 1);
        assert_eq!(parsed.lines[0].start_ms, 62_300);
        assert_eq!(parsed.lines[0].text, "Hello world [live]");
    }

    #[test]
    fn sync_at_computes_window_and_progress_accurately() {
        let raw = "[00:10.00]Line One\n[00:20.00]Line Two\n[00:30.00]Line Three";
        let lyrics = SyncedLyrics::parse_lrc(raw)
            .expect("parse LRC")
            .with_duration_ms(40_000);

        // Intro (before 10s)
        let intro = lyrics.sync_at(4_000);
        assert!(intro.previous.is_none());
        assert!(intro.current.is_none());
        assert_eq!(intro.current_progress_0_to_1, 0.0);
        assert_eq!(intro.next.as_ref().map(|l| l.text.as_str()), Some("Line One"));

        // Exactly halfway through Line One (15s between 10s and 20s)
        let mid_first = lyrics.sync_at(15_000);
        assert!(mid_first.previous.is_none());
        assert_eq!(
            mid_first.current.as_ref().map(|l| l.text.as_str()),
            Some("Line One")
        );
        assert!((mid_first.current_progress_0_to_1 - 0.5).abs() < 1e-5);
        assert_eq!(
            mid_first.next.as_ref().map(|l| l.text.as_str()),
            Some("Line Two")
        );

        // 25% through Line Two (22.5s between 20s and 30s)
        let qtr_second = lyrics.sync_at(22_500);
        assert_eq!(
            qtr_second.previous.as_ref().map(|l| l.text.as_str()),
            Some("Line One")
        );
        assert_eq!(
            qtr_second.current.as_ref().map(|l| l.text.as_str()),
            Some("Line Two")
        );
        assert!((qtr_second.current_progress_0_to_1 - 0.25).abs() < 1e-5);
        assert_eq!(
            qtr_second.next.as_ref().map(|l| l.text.as_str()),
            Some("Line Three")
        );

        // 75% through final line using track duration 40s (37.5s between 30s and 40s)
        let last = lyrics.sync_at(37_500);
        assert_eq!(
            last.previous.as_ref().map(|l| l.text.as_str()),
            Some("Line Two")
        );
        assert_eq!(
            last.current.as_ref().map(|l| l.text.as_str()),
            Some("Line Three")
        );
        assert!((last.current_progress_0_to_1 - 0.75).abs() < 1e-5);
        assert!(last.next.is_none());

        // Past track duration clamps cleanly to 1.0
        let overtime = lyrics.sync_at(55_000);
        assert_eq!(overtime.current_progress_0_to_1, 1.0);
    }
}
