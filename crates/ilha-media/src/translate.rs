use std::time::Duration;

use crate::error::{MediaError, MediaResult};
use crate::lrc::LyricLine;

/// Default target language for Ilha lyric translation.
pub const DEFAULT_TARGET_LANG: &str = "pt-BR";

const DEFAULT_TRANSLATE_ENDPOINT: &str = "https://translate.googleapis.com/translate_a/single";
const TRANSLATE_USER_AGENT: &str = "Ilha/0.1";
const MAX_BATCH_CHARS: usize = 1_600;

/// Pluggable batch lyric translator trait.
pub trait LyricTranslator: Send + Sync {
    /// Batch-translates `lines` into `target_lang` (e.g. `"pt-BR"`), returning a vector
    /// of equal length where each element is `Some(translated_line)` or `None`.
    fn translate_batch(
        &self,
        lines: &[String],
        target_lang: &str,
    ) -> MediaResult<Vec<Option<String>>>;
}

/// Lightweight, pure-Rust heuristic detecting whether a lyric corpus is already in Portuguese
/// (`pt-BR` / `pt-PT`) so Portuguese songs skip translation.
pub fn is_portuguese_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }

    let lower = trimmed.to_lowercase();

    // Strong orthographic markers: `ã` and `õ` occur constantly in Portuguese
    // and do NOT occur in English, Spanish (which uses `ñ`), French, or German.
    let nasal_tilde_count = lower.chars().filter(|&c| c == 'ã' || c == 'õ').count();
    let cedilla_count = lower.chars().filter(|&c| c == 'ç').count();
    let spanish_exclusive_chars = lower
        .chars()
        .filter(|&c| c == 'ñ' || c == '¿' || c == '¡')
        .count();

    let mut total_words = 0_usize;
    let mut pt_strong_hits = 0_usize;
    let mut pt_common_hits = 0_usize;
    let mut pt_digraph_hits = 0_usize;
    let mut english_hits = 0_usize;
    let mut spanish_hits = 0_usize;

    for word in lower
        .split(|c: char| !c.is_alphabetic() && c != '\'')
        .filter(|w| !w.is_empty())
    {
        total_words += 1;

        if is_strong_portuguese_word(word) {
            pt_strong_hits += 1;
        } else if is_common_portuguese_word(word) {
            pt_common_hits += 1;
        }

        if word.contains("nh")
            || word.contains("lh")
            || word.ends_with("ção")
            || word.ends_with("ções")
            || word.ends_with("cao")
            || word.ends_with("coes")
        {
            pt_digraph_hits += 1;
        }

        if is_english_marker_word(word) {
            english_hits += 1;
        }
        if is_spanish_marker_word(word) {
            spanish_hits += 1;
        }
    }

    if total_words == 0 {
        return false;
    }

    let positive_score = (nasal_tilde_count * 4)
        + (cedilla_count * 2)
        + (pt_strong_hits * 4)
        + pt_common_hits
        + (pt_digraph_hits * 2);

    let negative_score = (english_hits * 3) + (spanish_hits * 4) + (spanish_exclusive_chars * 5);

    if positive_score <= negative_score {
        return false;
    }

    let net_score = positive_score - negative_score;
    if nasal_tilde_count >= 2 && spanish_exclusive_chars == 0 && english_hits == 0 {
        return true;
    }

    // Require proportional confidence relative to word count.
    let threshold = ((total_words / 5) + 3).max(4);
    net_score >= threshold && (pt_strong_hits > 0 || nasal_tilde_count > 0 || pt_digraph_hits >= 2)
}

/// Checks whether a slice of [`LyricLine`]s is already in Portuguese.
pub fn are_lyrics_portuguese(lines: &[LyricLine]) -> bool {
    let mut joined = String::new();
    for line in lines {
        if !line.text.trim().is_empty() {
            joined.push_str(&line.text);
            joined.push('\n');
        }
    }
    is_portuguese_text(&joined)
}

/// Translates `lines` in-place into `target_lang` (default `"pt-BR"`) using `translator`:
/// - Automatically skips translation and returns `Ok(true)` (`skipped_as_portuguese = true`)
///   when `are_lyrics_portuguese(lines)` detects Portuguese lyrics.
/// - Gracefully degrades on offline/rate-limit errors by leaving `translated = None`
///   and returning `Ok(false)` instead of breaking lyric sync.
pub fn populate_translations_gracefully(
    lines: &mut [LyricLine],
    translator: &dyn LyricTranslator,
    target_lang: &str,
) -> bool {
    if lines.is_empty() || are_lyrics_portuguese(lines) {
        return true;
    }

    let mut non_empty_indices = Vec::new();
    let mut batch_inputs = Vec::new();

    for (idx, line) in lines.iter().enumerate() {
        if is_translatable_line(&line.text) {
            non_empty_indices.push(idx);
            batch_inputs.push(line.text.trim().to_string());
        }
    }

    if batch_inputs.is_empty() {
        return false;
    }

    if let Ok(translated_batch) = translator.translate_batch(&batch_inputs, target_lang) {
        for (line_idx, maybe_tr) in non_empty_indices.into_iter().zip(translated_batch) {
            if let Some(tr) = maybe_tr {
                let clean = tr.trim();
                if !clean.is_empty() && !clean.eq_ignore_ascii_case(lines[line_idx].text.trim()) {
                    lines[line_idx].translated = Some(clean.to_string());
                }
            }
        }
    }

    false
}

fn is_translatable_line(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty() && trimmed.chars().any(char::is_alphabetic)
}

/// Working free HTTP batch lyric translator (`translate.googleapis.com/translate_a/single`,
/// `client=gtx`, no API key required) with short timeout and graceful offline/rate-limit handling.
pub struct HttpLyricTranslator {
    endpoint_url: String,
    agent: ureq::Agent,
}

impl Default for HttpLyricTranslator {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpLyricTranslator {
    pub fn new() -> Self {
        Self::with_endpoint_and_timeout(DEFAULT_TRANSLATE_ENDPOINT, Duration::from_secs(5))
    }

    pub fn with_endpoint_and_timeout(endpoint_url: impl Into<String>, timeout: Duration) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(timeout.min(Duration::from_secs(3)))
            .timeout(timeout)
            .user_agent(TRANSLATE_USER_AGENT)
            .build();
        Self {
            endpoint_url: endpoint_url.into(),
            agent,
        }
    }

    fn translate_chunk(
        &self,
        chunk: &[String],
        target_lang: &str,
    ) -> MediaResult<Vec<Option<String>>> {
        if chunk.is_empty() {
            return Ok(Vec::new());
        }

        let joined = chunk.join("\n");
        let resp = self
            .agent
            .get(&self.endpoint_url)
            .set("User-Agent", TRANSLATE_USER_AGENT)
            .query("client", "gtx")
            .query("sl", "auto")
            .query("tl", target_lang)
            .query("dt", "t")
            .query("q", &joined)
            .call();

        let value: serde_json::Value = match resp {
            Ok(ok_resp) => ok_resp
                .into_json()
                .map_err(|e| MediaError::Json(e.to_string()))?,
            Err(ureq::Error::Status(code, _)) => {
                return Err(MediaError::Http(format!(
                    "translation endpoint returned HTTP {code}"
                )));
            }
            Err(ureq::Error::Transport(err)) => {
                return Err(MediaError::Http(err.to_string()));
            }
        };

        // If source language detected by endpoint is already Portuguese (`"pt"`), skip redundant translation.
        if value
            .get(2)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|lang| lang.eq_ignore_ascii_case("pt") || lang.starts_with("pt-"))
        {
            return Ok(vec![None; chunk.len()]);
        }

        let Some(segments) = value.get(0).and_then(serde_json::Value::as_array) else {
            return Err(MediaError::Json(
                "unexpected translation response structure".to_string(),
            ));
        };

        let mut combined = String::new();
        for seg in segments {
            if let Some(piece) = seg.get(0).and_then(serde_json::Value::as_str) {
                combined.push_str(piece);
            }
        }

        let split_lines: Vec<&str> = combined.split('\n').collect();
        if split_lines.len() == chunk.len() {
            return Ok(split_lines
                .into_iter()
                .map(|s| {
                    let t = s.trim();
                    (!t.is_empty()).then(|| t.to_string())
                })
                .collect());
        }

        // Defensive fallback if multi-line chunk collapsed a newline: translate line-by-line
        // only when chunk length > 1 so line alignment is guaranteed 100% accurate.
        if chunk.len() > 1 {
            let mut per_line = Vec::with_capacity(chunk.len());
            for single in chunk {
                let res = self.translate_chunk(std::slice::from_ref(single), target_lang)?;
                per_line.push(res.into_iter().next().flatten());
            }
            return Ok(per_line);
        }

        let trimmed = combined.trim();
        Ok(vec![(!trimmed.is_empty()).then(|| trimmed.to_string())])
    }
}

impl LyricTranslator for HttpLyricTranslator {
    fn translate_batch(
        &self,
        lines: &[String],
        target_lang: &str,
    ) -> MediaResult<Vec<Option<String>>> {
        if lines.is_empty() {
            return Ok(Vec::new());
        }

        let lang = if target_lang.trim().is_empty() {
            DEFAULT_TARGET_LANG
        } else {
            target_lang.trim()
        };

        let mut results = Vec::with_capacity(lines.len());
        let mut chunk: Vec<String> = Vec::new();
        let mut chunk_chars = 0_usize;

        for line in lines {
            let sanitized = line.replace('\n', " ").trim().to_string();
            if !chunk.is_empty() && chunk_chars + sanitized.len() + 1 > MAX_BATCH_CHARS {
                results.extend(self.translate_chunk(&chunk, lang)?);
                chunk.clear();
                chunk_chars = 0;
            }
            chunk_chars += sanitized.len() + 1;
            chunk.push(sanitized);
        }

        if !chunk.is_empty() {
            results.extend(self.translate_chunk(&chunk, lang)?);
        }

        Ok(results)
    }
}

/// Deterministic mock translator for unit testing and offline demos.
pub struct MockLyricTranslator {
    should_fail: bool,
    calls: std::sync::Mutex<usize>,
}

impl MockLyricTranslator {
    pub fn new() -> Self {
        Self {
            should_fail: false,
            calls: std::sync::Mutex::new(0),
        }
    }

    pub fn failing() -> Self {
        Self {
            should_fail: true,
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

impl Default for MockLyricTranslator {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricTranslator for MockLyricTranslator {
    fn translate_batch(
        &self,
        lines: &[String],
        target_lang: &str,
    ) -> MediaResult<Vec<Option<String>>> {
        let mut calls = self
            .calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *calls += 1;

        if self.should_fail {
            return Err(MediaError::Http("simulated offline/rate-limit".to_string()));
        }

        Ok(lines
            .iter()
            .map(|l| {
                let t = l.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(format!("[{target_lang}] {t}"))
                }
            })
            .collect())
    }
}

fn is_strong_portuguese_word(word: &str) -> bool {
    matches!(
        word,
        "você"
            | "voce"
            | "vocês"
            | "voces"
            | "não"
            | "nao"
            | "então"
            | "entao"
            | "também"
            | "tambem"
            | "alguém"
            | "alguem"
            | "ninguém"
            | "ninguem"
            | "coração"
            | "coracao"
            | "paixão"
            | "paixao"
            | "canção"
            | "cancao"
            | "saudade"
            | "saudades"
            | "amanhã"
            | "amanha"
            | "manhã"
            | "manha"
            | "pra"
            | "pro"
            | "pros"
            | "pras"
            | "numa"
            | "dessa"
            | "desse"
            | "nessa"
            | "nesse"
            | "daqui"
            | "comigo"
            | "minha"
            | "minhas"
            | "nosso"
            | "nossa"
            | "olhar"
            | "olhos"
            | "jeito"
            | "assim"
            | "ainda"
            | "agora"
            | "estou"
            | "tudo"
            | "muito"
    )
}

fn is_common_portuguese_word(word: &str) -> bool {
    matches!(
        word,
        "meu"
            | "meus"
            | "teu"
            | "tua"
            | "seu"
            | "sua"
            | "sempre"
            | "nunca"
            | "hoje"
            | "ontem"
            | "onde"
            | "quando"
            | "porque"
            | "porquê"
            | "mais"
            | "mas"
            | "como"
            | "para"
            | "pelo"
            | "pela"
            | "uma"
            | "dos"
            | "das"
            | "nos"
            | "nas"
            | "vida"
            | "amor"
            | "noite"
            | "tempo"
            | "gente"
            | "fazer"
            | "dizer"
            | "querer"
            | "saber"
    )
}

fn is_english_marker_word(word: &str) -> bool {
    matches!(
        word,
        "the"
            | "and"
            | "you"
            | "that"
            | "with"
            | "your"
            | "from"
            | "have"
            | "this"
            | "what"
            | "when"
            | "where"
            | "never"
            | "gonna"
            | "wanna"
            | "don't"
            | "dont"
            | "i'm"
            | "can't"
            | "night"
            | "heart"
            | "know"
            | "down"
            | "away"
            | "through"
    )
}

fn is_spanish_marker_word(word: &str) -> bool {
    matches!(
        word,
        "pero"
            | "muy"
            | "siempre"
            | "también"
            | "corazón"
            | "usted"
            | "nosotros"
            | "quiero"
            | "puedo"
            | "tengo"
            | "eres"
            | "estás"
            | "donde"
            | "cuando"
            | "porque"
            | "noche"
            | "mirada"
            | "cuello"
            | "despacito"
            | "contigo"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn detects_accented_and_unaccented_portuguese_without_false_positives() {
        assert!(is_portuguese_text(
            "Não deixe o samba morrer, não deixe o samba acabar, o morro foi feito de samba"
        ));
        assert!(is_portuguese_text(
            "Voce nao sabe quanta saudade eu sinto do teu olhar pra minha vida agora"
        ));

        // English must return false
        assert!(!is_portuguese_text(
            "Never gonna give you up, never gonna let you down, never gonna run around"
        ));
        // Spanish must return false
        assert!(!is_portuguese_text(
            "Quiero respirar tu cuello despacito, pero siempre estás en mi corazón esta noche"
        ));
        // French / empty / instrumental must return false
        assert!(!is_portuguese_text(
            "Je ne regrette rien, ni le bien qu'on m'a fait, ni le mal"
        ));
        assert!(!is_portuguese_text("♪ ... ♪"));
        assert!(!is_portuguese_text(""));
    }

    #[test]
    fn skips_translator_call_when_lyrics_already_portuguese() {
        let mut lines = vec![
            LyricLine::new(1_000, "Meu coração não sabe por que"),
            LyricLine::new(4_000, "Você ainda mora dentro de mim"),
        ];
        let mock = MockLyricTranslator::new();
        let skipped = populate_translations_gracefully(&mut lines, &mock, DEFAULT_TARGET_LANG);
        assert!(skipped, "should skip translation for Portuguese lyrics");
        assert_eq!(mock.call_count(), 0);
        assert!(lines.iter().all(|l| l.translated.is_none()));
    }

    #[test]
    fn http_translator_batches_lines_and_falls_back_cleanly_on_rate_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind port");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            // 1. Successful batch response in gtx JSON array format
            let (mut s1, _) = listener.accept().expect("accept 1");
            let mut b1 = [0u8; 2048];
            let _ = s1.read(&mut b1).expect("read 1");
            let body = r#"[[["Olá mundo\n","Hello world\n",null,null,1],["Eu sinto sua falta","I miss you",null,null,1]],null,"en"]"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            s1.write_all(resp.as_bytes()).expect("write 200");

            // 2. Simulated HTTP 429 rate-limit response
            let (mut s2, _) = listener.accept().expect("accept 2");
            let mut b2 = [0u8; 2048];
            let _ = s2.read(&mut b2).expect("read 2");
            s2.write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .expect("write 429");
        });

        let translator = HttpLyricTranslator::with_endpoint_and_timeout(
            format!("http://{addr}/translate_a/single"),
            Duration::from_secs(3),
        );

        let mut lines = vec![
            LyricLine::new(1_000, "Hello world"),
            LyricLine::new(2_500, "♪"),
            LyricLine::new(4_000, "I miss you"),
        ];
        let skipped =
            populate_translations_gracefully(&mut lines, &translator, DEFAULT_TARGET_LANG);
        assert!(!skipped);
        assert_eq!(lines[0].translated.as_deref(), Some("Olá mundo"));
        assert_eq!(lines[1].translated, None);
        assert_eq!(lines[2].translated.as_deref(), Some("Eu sinto sua falta"));

        // Second call hits 429 -> populate_translations_gracefully degrades cleanly to None without error/panic!
        let mut rate_limited_lines = vec![
            LyricLine::new(1_000, "Lost in the night"),
            LyricLine::new(3_000, "Holding onto the light"),
        ];
        populate_translations_gracefully(
            &mut rate_limited_lines,
            &translator,
            DEFAULT_TARGET_LANG,
        );
        assert!(rate_limited_lines.iter().all(|l| l.translated.is_none()));

        server.join().expect("server thread finished");
    }
}
