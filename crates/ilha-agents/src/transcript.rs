use crate::risk::{extract_file_paths_from_args, is_mutating_file_tool};
use crate::types::{AgentKind, SessionTokenMetrics};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Context limit and USD per-1M-token pricing specification for a model family.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPricingSpec {
    pub context_limit_tokens: u64,
    pub input_per_million_usd: f64,
    pub output_per_million_usd: f64,
    pub cache_write_per_million_usd: f64,
    pub cache_read_per_million_usd: f64,
}

/// Resolves context window capacity (e.g. `200_000` or `1_000_000`) and USD pricing
/// for a given model identifier and `AgentKind`.
pub fn resolve_model_spec(model_name: Option<&str>, agent: &AgentKind) -> ModelPricingSpec {
    let lower = model_name.unwrap_or("").trim().to_ascii_lowercase();
    let explicit_1m = lower.contains("1m") || lower.contains("1000k");

    // Claude Opus 4.5 / 4.6 ($5 / $25) vs Claude Opus 4 / 3 ($15 / $75)
    if lower.contains("opus") {
        let (inp, out) = if lower.contains("4-5")
            || lower.contains("4.5")
            || lower.contains("4-6")
            || lower.contains("4.6")
        {
            (5.0, 25.0)
        } else {
            (15.0, 75.0)
        };
        return ModelPricingSpec {
            context_limit_tokens: if explicit_1m { 1_000_000 } else { 200_000 },
            input_per_million_usd: inp,
            output_per_million_usd: out,
            cache_write_per_million_usd: inp * 1.25,
            cache_read_per_million_usd: inp * 0.10,
        };
    }

    // Claude Sonnet family ($3 / $15, 200k or 1M)
    if lower.contains("sonnet") {
        return ModelPricingSpec {
            context_limit_tokens: if explicit_1m { 1_000_000 } else { 200_000 },
            input_per_million_usd: 3.0,
            output_per_million_usd: 15.0,
            cache_write_per_million_usd: 3.75,
            cache_read_per_million_usd: 0.30,
        };
    }

    // Claude Haiku family ($1 / $5, 200k)
    if lower.contains("haiku") {
        return ModelPricingSpec {
            context_limit_tokens: 200_000,
            input_per_million_usd: 1.0,
            output_per_million_usd: 5.0,
            cache_write_per_million_usd: 1.25,
            cache_read_per_million_usd: 0.10,
        };
    }

    // Gemini / Antigravity Flash / Hydrogen ($0.30 / $2.50, 1M)
    if lower.contains("flash") || lower.contains("hydrogen") {
        return ModelPricingSpec {
            context_limit_tokens: 1_000_000,
            input_per_million_usd: 0.30,
            output_per_million_usd: 2.50,
            cache_write_per_million_usd: 0.30,
            cache_read_per_million_usd: 0.075,
        };
    }

    // Gemini Pro / Antigravity Carbon / Neon (1M context window)
    if lower.contains("gemini") || lower.contains("carbon") || lower.contains("neon") {
        return ModelPricingSpec {
            context_limit_tokens: 1_000_000,
            input_per_million_usd: 1.25,
            output_per_million_usd: 10.0,
            cache_write_per_million_usd: 1.25,
            cache_read_per_million_usd: 0.3125,
        };
    }

    // OpenAI GPT-5 / Codex / o3 / GPT-4o
    if lower.contains("gpt-4o") {
        return ModelPricingSpec {
            context_limit_tokens: 128_000,
            input_per_million_usd: 2.50,
            output_per_million_usd: 10.0,
            cache_write_per_million_usd: 2.50,
            cache_read_per_million_usd: 1.25,
        };
    }

    if lower.contains("gpt-5") || lower.contains("codex") || lower.contains("o3") || lower.contains("o4") {
        return ModelPricingSpec {
            context_limit_tokens: if lower.contains("gpt-5") { 400_000 } else { 200_000 },
            input_per_million_usd: 2.00,
            output_per_million_usd: 8.00,
            cache_write_per_million_usd: 2.00,
            cache_read_per_million_usd: 0.50,
        };
    }

    // Fallback by agent preset
    ModelPricingSpec {
        context_limit_tokens: if explicit_1m {
            1_000_000
        } else {
            agent.default_context_window()
        },
        input_per_million_usd: 3.0,
        output_per_million_usd: 15.0,
        cache_write_per_million_usd: 3.75,
        cache_read_per_million_usd: 0.30,
    }
}

#[derive(Debug, Clone, Default)]
struct TurnUsage {
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    context_tokens: u64,
}

/// Incremental JSONL transcript parser maintaining a byte cursor so repeated polls
/// only parse newly appended JSONL lines.
#[derive(Debug, Clone)]
pub struct IncrementalTranscriptParser {
    path: PathBuf,
    byte_offset: u64,
    line_seq: u64,
    turns: BTreeMap<String, TurnUsage>,
    latest_context_tokens: u64,
    detected_model: Option<String>,
    files_changed: BTreeSet<String>,
    first_timestamp_ms: Option<u64>,
    last_timestamp_ms: Option<u64>,
}

/// Aggregated result from syncing a transcript file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TranscriptAnalysis {
    pub metrics: SessionTokenMetrics,
    pub detected_model: Option<String>,
    pub files_changed: Vec<String>,
    pub duration_ms: Option<u64>,
    pub summary_line: String,
}

impl IncrementalTranscriptParser {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            byte_offset: 0,
            line_seq: 0,
            turns: BTreeMap::new(),
            latest_context_tokens: 0,
            detected_model: None,
            files_changed: BTreeSet::new(),
            first_timestamp_ms: None,
            last_timestamp_ms: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn byte_offset(&self) -> u64 {
        self.byte_offset
    }

    /// Reads only newly appended bytes from the JSONL file and returns updated metrics.
    /// If the file does not exist yet, returns empty/zeroed metrics without failing.
    pub fn sync(
        &mut self,
        agent: &AgentKind,
        fallback_model: Option<&str>,
        fallback_duration_ms: Option<u64>,
        extra_files: &[String],
    ) -> TranscriptAnalysis {
        for f in extra_files {
            if !f.trim().is_empty() {
                self.files_changed.insert(f.clone());
            }
        }

        if let Ok(mut file) = File::open(&self.path) {
            if let Ok(meta) = file.metadata() {
                if meta.len() < self.byte_offset {
                    // File was truncated/rotated; reset state cleanly.
                    self.byte_offset = 0;
                    self.line_seq = 0;
                    self.turns.clear();
                    self.latest_context_tokens = 0;
                }
            }

            if file.seek(SeekFrom::Start(self.byte_offset)).is_ok() {
                let mut buf = Vec::new();
                if file.read_to_end(&mut buf).is_ok() && !buf.is_empty() {
                    let consumed = self.ingest_bytes(&buf);
                    self.byte_offset += consumed as u64;
                }
            }
        }

        self.snapshot(agent, fallback_model, fallback_duration_ms)
    }

    /// Ingests an in-memory JSONL slice (useful for direct unit testing or stream chunks)
    /// and returns the number of bytes consumed.
    pub fn ingest_bytes(&mut self, bytes: &[u8]) -> usize {
        let mut consumed = 0usize;
        let mut start = 0usize;

        while let Some(rel_nl) = bytes[start..].iter().position(|&b| b == b'\n') {
            let end = start + rel_nl;
            let line = &bytes[start..end];
            self.process_complete_line(line);
            start = end + 1;
            consumed = start;
        }

        // Trailing slice without `\n`: consume it ONLY if it is already valid complete JSON.
        if start < bytes.len() {
            let trailing = &bytes[start..];
            let trimmed = trim_ascii_whitespace(trailing);
            if !trimmed.is_empty() {
                if let Ok(val) = serde_json::from_slice::<Value>(trimmed) {
                    self.process_json_record(&val);
                    consumed = bytes.len();
                }
            } else {
                consumed = bytes.len();
            }
        }

        consumed
    }

    fn process_complete_line(&mut self, raw_line: &[u8]) {
        let trimmed = trim_ascii_whitespace(raw_line);
        if trimmed.is_empty() {
            return;
        }
        if let Ok(val) = serde_json::from_slice::<Value>(trimmed) {
            self.process_json_record(&val);
        }
    }

    fn process_json_record(&mut self, val: &Value) {
        let Some(obj) = val.as_object() else {
            return;
        };

        // 1. Timestamp extraction (`created_at`, `timestamp`)
        if let Some(ts_ms) = extract_timestamp_ms(obj) {
            self.first_timestamp_ms = Some(match self.first_timestamp_ms {
                Some(prev) => prev.min(ts_ms),
                None => ts_ms,
            });
            self.last_timestamp_ms = Some(match self.last_timestamp_ms {
                Some(prev) => prev.max(ts_ms),
                None => ts_ms,
            });
        }

        // 2. Model detection (`model`, `modelName`, `message.model`)
        if let Some(m) = obj
            .get("model")
            .and_then(|v| v.as_str())
            .or_else(|| obj.get("modelName").and_then(|v| v.as_str()))
            .or_else(|| {
                obj.get("message")
                    .and_then(|m| m.get("model"))
                    .and_then(|v| v.as_str())
            })
        {
            if !m.trim().is_empty() && m != "auto" {
                self.detected_model = Some(m.to_string());
            } else if self.detected_model.is_none() && !m.trim().is_empty() {
                self.detected_model = Some(m.to_string());
            }
        }

        // 3. Changed-file extraction from Antigravity `tool_calls` and Claude `message.content`
        if let Some(tool_calls) = obj.get("tool_calls").and_then(|v| v.as_array()) {
            for tc in tool_calls {
                if let Some(name) = tc.get("name").and_then(|v| v.as_str()) {
                    if is_mutating_file_tool(name) {
                        if let Some(args) = tc.get("args") {
                            for p in extract_file_paths_from_args(args) {
                                self.files_changed.insert(p);
                            }
                        }
                    }
                }
            }
        }

        if let Some(content) = obj
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(|v| v.as_array())
        {
            for block in content {
                if block.get("type").and_then(|v| v.as_str()) == Some("tool_use") {
                    if let Some(name) = block.get("name").and_then(|v| v.as_str()) {
                        if is_mutating_file_tool(name) {
                            if let Some(inp) = block.get("input") {
                                for p in extract_file_paths_from_args(inp) {
                                    self.files_changed.insert(p);
                                }
                            }
                        }
                    }
                }
            }
        }

        // 4. Token usage extraction (Antigravity top-level, Claude `message.usage`, OpenAI `usage`)
        if let Some(turn_usage) = extract_turn_usage(obj) {
            self.line_seq += 1;
            let turn_key = extract_turn_key(obj, self.line_seq);
            if turn_usage.context_tokens > 0 {
                self.latest_context_tokens = turn_usage.context_tokens;
            }
            let entry = self.turns.entry(turn_key).or_default();
            entry.input_tokens = entry.input_tokens.max(turn_usage.input_tokens);
            entry.output_tokens = entry.output_tokens.max(turn_usage.output_tokens);
            entry.cache_read_tokens = entry.cache_read_tokens.max(turn_usage.cache_read_tokens);
            entry.cache_write_tokens = entry.cache_write_tokens.max(turn_usage.cache_write_tokens);
            entry.context_tokens = entry.context_tokens.max(turn_usage.context_tokens);
        }
    }

    pub fn snapshot(
        &self,
        agent: &AgentKind,
        fallback_model: Option<&str>,
        fallback_duration_ms: Option<u64>,
    ) -> TranscriptAnalysis {
        let effective_model = self.detected_model.as_deref().or(fallback_model);
        let spec = resolve_model_spec(effective_model, agent);

        let mut input_tokens = 0u64;
        let mut output_tokens = 0u64;
        let mut cache_read_tokens = 0u64;
        let mut cache_write_tokens = 0u64;

        for t in self.turns.values() {
            input_tokens = input_tokens.saturating_add(t.input_tokens);
            output_tokens = output_tokens.saturating_add(t.output_tokens);
            cache_read_tokens = cache_read_tokens.saturating_add(t.cache_read_tokens);
            cache_write_tokens = cache_write_tokens.saturating_add(t.cache_write_tokens);
        }

        let total_tokens = input_tokens
            .saturating_add(output_tokens)
            .saturating_add(cache_read_tokens)
            .saturating_add(cache_write_tokens);

        let active_context_tokens = if self.latest_context_tokens > 0 {
            self.latest_context_tokens
        } else {
            input_tokens
                .saturating_add(cache_read_tokens)
                .saturating_add(cache_write_tokens)
        };

        let context_pct = if spec.context_limit_tokens > 0 {
            ((active_context_tokens as f64 / spec.context_limit_tokens as f64) * 100.0)
                .clamp(0.0, 100.0) as f32
        } else {
            0.0
        };

        let cost_usd = ((input_tokens as f64) * spec.input_per_million_usd
            + (output_tokens as f64) * spec.output_per_million_usd
            + (cache_write_tokens as f64) * spec.cache_write_per_million_usd
            + (cache_read_tokens as f64) * spec.cache_read_per_million_usd)
            / 1_000_000.0;

        let transcript_duration = match (self.first_timestamp_ms, self.last_timestamp_ms) {
            (Some(a), Some(b)) if b >= a => Some(b - a),
            _ => None,
        };
        let duration_ms = match (transcript_duration, fallback_duration_ms) {
            (Some(td), Some(fd)) => Some(td.max(fd)),
            (Some(td), None) => Some(td),
            (None, Some(fd)) => Some(fd),
            (None, None) => None,
        };

        let files_changed: Vec<String> = self.files_changed.iter().cloned().collect();
        let summary_line = format_completion_summary(
            files_changed.len(),
            duration_ms.unwrap_or(0),
            total_tokens,
        );

        TranscriptAnalysis {
            metrics: SessionTokenMetrics {
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_write_tokens,
                total_tokens,
                active_context_tokens,
                context_limit_tokens: spec.context_limit_tokens,
                context_pct,
                cost_usd,
            },
            detected_model: effective_model.map(str::to_string),
            files_changed,
            duration_ms,
            summary_line,
        }
    }
}

/// Formats the 1-line completion summary: `files changed · duration · tokens`.
pub fn format_completion_summary(files_count: usize, duration_ms: u64, total_tokens: u64) -> String {
    let files_part = if files_count == 1 {
        "1 file changed".to_string()
    } else {
        format!("{files_count} files changed")
    };
    let duration_part = format_duration_compact(duration_ms);
    let tokens_part = format!("{} tokens", format_tokens_compact(total_tokens));
    format!("{files_part} \u{00b7} {duration_part} \u{00b7} {tokens_part}")
}

/// Formats milliseconds into a compact human string (`0s`, `18s`, `1m 24s`, `1h 05m`).
pub fn format_duration_compact(duration_ms: u64) -> String {
    let total_secs = duration_ms / 1000;
    if total_secs < 60 {
        format!("{total_secs}s")
    } else if total_secs < 3600 {
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        if secs == 0 {
            format!("{mins}m")
        } else {
            format!("{mins}m {secs}s")
        }
    } else {
        let hours = total_secs / 3600;
        let mins = (total_secs % 3600) / 60;
        format!("{hours}h {mins:02}m")
    }
}

/// Formats token counts compactly (`850`, `14.2k`, `1.25M`).
pub fn format_tokens_compact(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.2}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

fn trim_ascii_whitespace(mut slice: &[u8]) -> &[u8] {
    while let Some(&first) = slice.first() {
        if first.is_ascii_whitespace() {
            slice = &slice[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = slice.last() {
        if last.is_ascii_whitespace() {
            slice = &slice[..slice.len() - 1];
        } else {
            break;
        }
    }
    slice
}

fn extract_turn_key(obj: &serde_json::Map<String, Value>, seq: u64) -> String {
    if let Some(msg_id) = obj
        .get("message")
        .and_then(|m| m.get("id"))
        .and_then(|v| v.as_str())
    {
        if !msg_id.is_empty() {
            return format!("msg:{msg_id}");
        }
    }
    if let Some(step_idx) = obj.get("step_index").and_then(|v| v.as_u64()) {
        return format!("step:{step_idx}");
    }
    if let Some(uuid) = obj.get("uuid").and_then(|v| v.as_str()) {
        if !uuid.is_empty() {
            return format!("uuid:{uuid}");
        }
    }
    format!("seq:{seq}")
}

fn extract_turn_usage(obj: &serde_json::Map<String, Value>) -> Option<TurnUsage> {
    let usage_obj = obj
        .get("message")
        .and_then(|m| m.get("usage"))
        .and_then(|u| u.as_object())
        .or_else(|| obj.get("usage").and_then(|u| u.as_object()))
        .unwrap_or(obj);

    let has_anthropic_or_agy = usage_obj.contains_key("input_tokens")
        || usage_obj.contains_key("output_tokens")
        || usage_obj.contains_key("cache_read_tokens")
        || usage_obj.contains_key("cache_read_input_tokens");

    if has_anthropic_or_agy {
        let input_tokens = usage_obj
            .get("input_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let output_tokens = usage_obj
            .get("output_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let cache_read_tokens = usage_obj
            .get("cache_read_input_tokens")
            .or_else(|| usage_obj.get("cache_read_tokens"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let cache_write_tokens = usage_obj
            .get("cache_creation_input_tokens")
            .or_else(|| usage_obj.get("cache_creation_tokens"))
            .or_else(|| usage_obj.get("cache_write_tokens"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        if input_tokens == 0
            && output_tokens == 0
            && cache_read_tokens == 0
            && cache_write_tokens == 0
        {
            return None;
        }

        let context_tokens = input_tokens
            .saturating_add(cache_read_tokens)
            .saturating_add(cache_write_tokens);

        return Some(TurnUsage {
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            context_tokens,
        });
    }

    // OpenAI / Codex `prompt_tokens` + `completion_tokens`
    if usage_obj.contains_key("prompt_tokens") || usage_obj.contains_key("completion_tokens") {
        let prompt_tokens = usage_obj
            .get("prompt_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let output_tokens = usage_obj
            .get("completion_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let cached = usage_obj
            .get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .or_else(|| usage_obj.get("cached_tokens"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let input_tokens = prompt_tokens.saturating_sub(cached);
        if prompt_tokens == 0 && output_tokens == 0 {
            return None;
        }
        return Some(TurnUsage {
            input_tokens,
            output_tokens,
            cache_read_tokens: cached,
            cache_write_tokens: 0,
            context_tokens: prompt_tokens,
        });
    }

    None
}

fn extract_timestamp_ms(obj: &serde_json::Map<String, Value>) -> Option<u64> {
    for key in ["created_at", "timestamp", "time", "createdAt"] {
        if let Some(val) = obj.get(key) {
            if let Some(n) = val.as_u64() {
                // Distinguish epoch seconds vs milliseconds
                return Some(if n < 10_000_000_000 { n * 1000 } else { n });
            }
            if let Some(s) = val.as_str() {
                if let Some(ms) = parse_iso8601_to_epoch_ms(s) {
                    return Some(ms);
                }
            }
        }
    }
    None
}

/// Pure-Rust minimal RFC3339 / ISO-8601 UTC/offset timestamp parser (`YYYY-MM-DDTHH:MM:SS[.sss](Z|+HH:MM|-HH:MM)`).
pub fn parse_iso8601_to_epoch_ms(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: u32 = s.get(5..7)?.parse().ok()?;
    let day: u32 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let min: i64 = s.get(14..16)?.parse().ok()?;
    let sec: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let rest = &s[19..];
    let (millis, tz_part) = if let Some(after_dot) = rest.strip_prefix('.') {
        let digits_len = after_dot
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let frac_str = &after_dot[..digits_len];
        let mut ms = 0i64;
        for (i, ch) in frac_str.bytes().take(3).enumerate() {
            let d = (ch - b'0') as i64;
            ms += d * match i {
                0 => 100,
                1 => 10,
                _ => 1,
            };
        }
        (ms, &after_dot[digits_len..])
    } else {
        (0i64, rest)
    };

    let offset_secs: i64 = if tz_part.is_empty() || tz_part == "Z" || tz_part == "z" {
        0
    } else if (tz_part.starts_with('+') || tz_part.starts_with('-')) && tz_part.len() >= 6 {
        let sign = if tz_part.starts_with('+') { 1i64 } else { -1i64 };
        let oh: i64 = tz_part.get(1..3)?.parse().ok()?;
        let om: i64 = tz_part.get(4..6)?.parse().ok()?;
        sign * (oh * 3600 + om * 60)
    } else {
        0
    };

    // Howard Hinnant civil-from-days formula
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month as i64) + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + (day as i64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;

    let utc_secs = days * 86400 + hour * 3600 + min * 60 + sec - offset_secs;
    if utc_secs < 0 {
        return None;
    }
    Some((utc_secs as u64) * 1000 + (millis as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parses_antigravity_and_claude_jsonl_incrementally() {
        let tmp_path = std::env::temp_dir().join(format!(
            "ilha_transcript_test_{}_{}.jsonl",
            std::process::id(),
            crate::types::now_epoch_ms()
        ));

        {
            let mut f = File::create(&tmp_path).expect("create temp transcript");
            writeln!(
                f,
                r#"{{"step_index":1,"created_at":"2026-12-22T02:55:00Z","model":"claude-sonnet-4-6","input_tokens":10000,"cache_read_tokens":40000,"output_tokens":1000,"tool_calls":[{{"name":"write_file","args":{{"Path":"src/main.rs"}}}}]}}"#
            )
            .expect("write line 1");
        }

        let mut parser = IncrementalTranscriptParser::new(&tmp_path);
        let snap1 = parser.sync(&AgentKind::Antigravity, None, None, &[]);
        assert_eq!(snap1.metrics.input_tokens, 10_000);
        assert_eq!(snap1.metrics.cache_read_tokens, 40_000);
        assert_eq!(snap1.metrics.output_tokens, 1_000);
        assert_eq!(snap1.metrics.active_context_tokens, 50_000);
        assert_eq!(snap1.metrics.context_limit_tokens, 200_000);
        assert!((snap1.metrics.context_pct - 25.0).abs() < 0.01);
        // Sonnet cost: 10k * $3/1M ($0.03) + 40k * $0.30/1M ($0.012) + 1k * $15/1M ($0.015) = $0.057
        assert!((snap1.metrics.cost_usd - 0.057).abs() < 1e-6);
        assert_eq!(snap1.files_changed, vec!["src/main.rs".to_string()]);
        let first_offset = parser.byte_offset();
        assert!(first_offset > 0);

        // Append a second turn (Claude Code schema) + verify incremental offset read
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&tmp_path)
                .expect("append temp transcript");
            writeln!(
                f,
                r#"{{"type":"assistant","timestamp":"2026-12-22T02:56:15Z","message":{{"id":"msg_2","model":"claude-sonnet-4-6","usage":{{"input_tokens":20000,"cache_read_input_tokens":80000,"output_tokens":2000}},"content":[{{"type":"tool_use","name":"Edit","input":{{"file_path":"src/lib.rs"}}}}]}}}}"#
            )
            .expect("write line 2");
        }

        let snap2 = parser.sync(&AgentKind::ClaudeCode, None, None, &[]);
        assert!(parser.byte_offset() > first_offset);
        assert_eq!(snap2.metrics.input_tokens, 30_000);
        assert_eq!(snap2.metrics.cache_read_tokens, 120_000);
        assert_eq!(snap2.metrics.output_tokens, 3_000);
        // Latest turn context = 20k + 80k = 100k / 200k = 50%
        assert_eq!(snap2.metrics.active_context_tokens, 100_000);
        assert!((snap2.metrics.context_pct - 50.0).abs() < 0.01);
        assert_eq!(snap2.files_changed.len(), 2);
        assert_eq!(snap2.duration_ms, Some(75_000));
        assert_eq!(snap2.summary_line, "2 files changed \u{00b7} 1m 15s \u{00b7} 153.0k tokens");

        let _ = std::fs::remove_file(&tmp_path);
    }

    #[test]
    fn gemini_1m_context_window_fill_math() {
        let mut parser = IncrementalTranscriptParser::new("in_memory.jsonl");
        let line = br#"{"step_index":1,"model":"gemini-4-carbon-high","input_tokens":50000,"cache_read_tokens":200000,"output_tokens":5000}"#;
        parser.ingest_bytes(line);
        let snap = parser.snapshot(&AgentKind::Antigravity, None, Some(12_000));
        assert_eq!(snap.metrics.context_limit_tokens, 1_000_000);
        assert_eq!(snap.metrics.active_context_tokens, 250_000);
        assert!((snap.metrics.context_pct - 25.0).abs() < 0.01);
        assert_eq!(snap.summary_line, "0 files changed \u{00b7} 12s \u{00b7} 255.0k tokens");
    }
}
