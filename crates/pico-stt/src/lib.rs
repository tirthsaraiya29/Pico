use async_trait::async_trait;
use pico_core::error::{PicoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Incremental partial hypothesis emitted during streaming STT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartialTranscript {
    pub text: String,
    pub language: String,
    pub is_endpoint: bool,
}

/// Finalized, punctuated transcript after endpoint detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinalTranscript {
    pub text: String,
    pub language: String,
    pub duration_ms: u64,
}

/// Tracks lazy model loading and idle unloading to keep background RAM bounded.
#[derive(Debug)]
pub struct LazyModelLifecycle {
    loaded: AtomicBool,
    last_used_ms: AtomicU64,
    idle_unload_ms: u64,
}

impl LazyModelLifecycle {
    pub fn new(idle_unload_ms: u64) -> Self {
        Self {
            loaded: AtomicBool::new(false),
            last_used_ms: AtomicU64::new(0),
            idle_unload_ms: idle_unload_ms.max(1000),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded.load(Ordering::Acquire)
    }

    pub fn mark_used(&self, now_ms: u64) {
        self.loaded.store(true, Ordering::Release);
        self.last_used_ms.store(now_ms, Ordering::Release);
    }

    pub fn maybe_unload_idle(&self, now_ms: u64) -> bool {
        if !self.is_loaded() {
            return false;
        }
        let last = self.last_used_ms.load(Ordering::Acquire);
        if now_ms.saturating_sub(last) >= self.idle_unload_ms {
            self.loaded.store(false, Ordering::Release);
            return true;
        }
        false
    }
}

/// Bounded trailing audio window decoded for partial streaming hypotheses (4s at 16 kHz).
const PARTIAL_DECODE_WINDOW_SAMPLES: usize = 64_000;

/// Deterministic local dictation cleanup (zero LLM): fillers, self-corrections, and enumerations.
pub struct DictationCleanup;

impl DictationCleanup {
    const SELF_CORRECTION_MARKERS: &'static [&'static str] = &[
        "oh actually no,",
        "actually no,",
        "wait no,",
        "no wait,",
        "sorry i meant",
        "no i mean",
        "actually no",
        "wait no",
    ];

    const TAIL_PREPOSITIONS: &'static [&'static str] =
        &["for", "to", "at", "on", "in", "by", "with", "from"];

    pub fn clean(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let corrected = Self::resolve_self_corrections(trimmed);
        let stripped = Self::strip_fillers(&corrected);
        Self::format_enumerations(&stripped)
    }

    fn resolve_self_corrections(input: &str) -> String {
        let mut current = input.to_string();
        loop {
            let lower = current.to_lowercase();
            let found = Self::SELF_CORRECTION_MARKERS
                .iter()
                .filter_map(|marker| lower.find(marker).map(|pos| (pos, marker.len())))
                .min_by_key(|(pos, len)| (*pos, std::cmp::Reverse(*len)));

            let Some((pos, len)) = found else {
                break;
            };
            // Ensure marker starts on a word boundary so substrings inside words never trigger.
            if pos > 0
                && current[..pos]
                    .chars()
                    .last()
                    .is_some_and(|c| c.is_alphanumeric())
            {
                break;
            }
            let prefix = current[..pos].trim_end_matches(|c: char| c.is_whitespace() || c == ',');
            let correction =
                current[pos + len..].trim_start_matches(|c: char| c.is_whitespace() || c == ',');
            if correction.is_empty() {
                current = prefix.to_string();
                break;
            }

            let prefix_words: Vec<&str> = prefix.split_whitespace().collect();
            let kept = if prefix_words.len() <= 1 {
                String::new()
            } else if let Some(prep_idx) = prefix_words
                .iter()
                .enumerate()
                .rev()
                .take(4)
                .skip(1)
                .find(|(_, w)| {
                    let clean = w
                        .trim_matches(|c: char| !c.is_alphanumeric())
                        .to_lowercase();
                    Self::TAIL_PREPOSITIONS.contains(&clean.as_str())
                })
                .map(|(idx, _)| idx)
            {
                prefix_words[..=prep_idx].join(" ")
            } else {
                let drop_count = correction
                    .split_whitespace()
                    .count()
                    .min(prefix_words.len() - 1)
                    .max(1);
                prefix_words[..prefix_words.len() - drop_count].join(" ")
            };

            current = if kept.is_empty() {
                correction.to_string()
            } else {
                format!("{} {}", kept, correction)
            };
        }
        current
    }

    fn strip_fillers(input: &str) -> String {
        let mut tokens: Vec<&str> = input.split_whitespace().collect();
        let mut kept: Vec<String> = Vec::with_capacity(tokens.len());
        let mut i = 0;

        while i < tokens.len() {
            let tok = tokens[i];
            let lower_clean = tok
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            let at_start = kept.is_empty();
            let ends_clause = tok.ends_with(',') || tok.ends_with(';') || tok.ends_with(':');
            let prev_ends_clause = kept.last().is_some_and(|w| {
                w.ends_with(',') || w.ends_with('.') || w.ends_with('!') || w.ends_with('?')
            });

            // Strip standalone "you know" at clause boundaries.
            if lower_clean == "you" && i + 1 < tokens.len() {
                let next_tok = tokens[i + 1];
                let next_clean = next_tok
                    .trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase();
                let next_ends_clause =
                    next_tok.ends_with(',') || next_tok.ends_with('.') || next_tok.ends_with('!');
                if next_clean == "know" && (at_start || prev_ends_clause || next_ends_clause) {
                    i += 2;
                    continue;
                }
            }

            // Strip standalone hesitation "like" only at clause boundaries to preserve verb usage.
            if lower_clean == "like"
                && (at_start || (prev_ends_clause && ends_clause) || tok == "like,")
            {
                i += 1;
                continue;
            }

            // Preserve code tokens (underscores, flags, mixed-case identifiers).
            if matches!(
                lower_clean.as_str(),
                "um" | "uh" | "er" | "err" | "ah" | "hmm"
            ) && !tok.contains('_')
                && !tok.contains('-')
            {
                i += 1;
                continue;
            }

            kept.push(tok.to_string());
            i += 1;
        }
        // Remove dangling commas left immediately before terminal punctuation or end.
        tokens.clear();
        let joined = kept.join(" ");
        joined
            .replace(" ,", ",")
            .replace(" .", ".")
            .replace(" ?", "?")
            .replace(" !", "!")
            .replace(",,", ",")
            .trim_matches(|c: char| c == ',' || c == ' ')
            .to_string()
    }

    fn format_enumerations(input: &str) -> String {
        const ORDINAL_SETS: &[&[&str]] = &[
            &["first", "second", "third", "fourth", "fifth"],
            &[
                "bullet one",
                "bullet two",
                "bullet three",
                "bullet four",
                "bullet five",
            ],
            &[
                "number one",
                "number two",
                "number three",
                "number four",
                "number five",
            ],
        ];

        let lower = input.to_lowercase();
        for markers in ORDINAL_SETS {
            let mut hits: Vec<(usize, usize)> = Vec::new();
            let mut search_from = 0usize;
            for marker in *markers {
                if let Some(pos) = find_word_boundary(&lower, marker, search_from) {
                    hits.push((pos, pos + marker.len()));
                    search_from = pos + marker.len();
                } else {
                    break;
                }
            }
            if hits.len() < 2 {
                continue;
            }

            let preamble = input[..hits[0].0]
                .trim_end_matches(|c: char| c.is_whitespace() || c == ',' || c == ':')
                .trim();
            let mut lines = Vec::with_capacity(hits.len() + 1);
            if !preamble.is_empty() {
                lines.push(preamble.to_string());
            }
            for (idx, (_, end)) in hits.iter().enumerate() {
                let next_start = hits.get(idx + 1).map(|(s, _)| *s).unwrap_or(input.len());
                let item = input[*end..next_start]
                    .trim_matches(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == ':')
                    .trim_end_matches('.')
                    .trim();
                if !item.is_empty() {
                    lines.push(format!("- {}", item));
                }
            }
            if lines.iter().filter(|l| l.starts_with("- ")).count() >= 2 {
                return lines.join("\n");
            }
        }
        input.to_string()
    }
}

fn find_word_boundary(haystack_lower: &str, needle: &str, from: usize) -> Option<usize> {
    let mut offset = from;
    while offset < haystack_lower.len() {
        let rel = haystack_lower[offset..].find(needle)?;
        let start = offset + rel;
        let end = start + needle.len();
        let left_ok = start == 0
            || !haystack_lower[..start]
                .chars()
                .last()
                .is_some_and(|c| c.is_alphanumeric());
        let right_ok = end == haystack_lower.len()
            || !haystack_lower[end..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric());
        if left_ok && right_ok {
            return Some(start);
        }
        offset = start + needle.len();
    }
    None
}

/// Custom dictionary & punctuation/casing post-processor for STT output.
#[derive(Debug, Clone)]
pub struct TranscriptPostProcessor {
    proper_nouns: HashMap<String, String>,
}

impl Default for TranscriptPostProcessor {
    fn default() -> Self {
        let mut proper_nouns = HashMap::new();
        for term in [
            "Pico", "Firefox", "GitHub", "Linux", "Windows", "PipeWire", "WASAPI",
        ] {
            proper_nouns.insert(term.to_lowercase(), term.to_string());
        }
        Self { proper_nouns }
    }
}

impl TranscriptPostProcessor {
    pub fn add_term(&mut self, spoken_lower: impl Into<String>, canonical: impl Into<String>) {
        self.proper_nouns
            .insert(spoken_lower.into().to_lowercase(), canonical.into());
    }

    /// Applies dictation cleanup, proper-noun casing, sentence capitalization, and terminal punctuation.
    pub fn format(&self, raw: &str) -> String {
        let cleaned = DictationCleanup::clean(raw);
        if cleaned.is_empty() {
            return String::new();
        }
        if cleaned.contains('\n') {
            return cleaned
                .lines()
                .map(|line| {
                    if let Some(rest) = line.strip_prefix("- ") {
                        format!("- {}", self.apply_proper_nouns(rest))
                    } else {
                        self.format_sentence(line)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
        self.format_sentence(&cleaned)
    }

    fn apply_proper_nouns(&self, text: &str) -> String {
        text.split_whitespace()
            .map(|w| {
                let clean = w.trim_matches(|c: char| !c.is_alphanumeric());
                if let Some(canon) = self.proper_nouns.get(&clean.to_lowercase()) {
                    w.replacen(clean, canon, 1)
                } else {
                    w.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn format_sentence(&self, text: &str) -> String {
        let replaced = self.apply_proper_nouns(text);
        let mut words: Vec<String> = replaced.split_whitespace().map(str::to_string).collect();
        if words.is_empty() {
            return String::new();
        }
        if let Some(first) = words.first_mut() {
            let mut chars = first.chars();
            if let Some(c) = chars.next() {
                *first = format!("{}{}", c.to_uppercase(), chars.as_str());
            }
        }

        let mut joined = words.join(" ");
        if !joined.ends_with(['.', '!', '?']) {
            let lower = joined.to_lowercase();
            let is_question = lower.starts_with("what ")
                || lower.starts_with("who ")
                || lower.starts_with("where ")
                || lower.starts_with("when ")
                || lower.starts_with("why ")
                || lower.starts_with("how ");
            joined.push(if is_question { '?' } else { '.' });
        }
        joined
    }
}

/// Silence-based speech endpoint detector for streaming 16 kHz audio.
#[derive(Debug, Clone)]
pub struct SilenceEndpointDetector {
    silence_threshold_rms: f32,
    silence_hangover_ms: u64,
    speech_seen: bool,
    silence_accum_ms: u64,
}

impl SilenceEndpointDetector {
    pub fn new(silence_threshold_rms: f32, silence_hangover_ms: u64) -> Self {
        Self {
            silence_threshold_rms: silence_threshold_rms.max(1e-4),
            silence_hangover_ms: silence_hangover_ms.max(100),
            speech_seen: false,
            silence_accum_ms: 0,
        }
    }

    pub fn push_chunk(&mut self, samples_16k: &[f32]) -> bool {
        if samples_16k.is_empty() {
            return false;
        }
        let chunk_ms = ((samples_16k.len() as u64) * 1000) / 16_000;
        let rms =
            (samples_16k.iter().map(|s| s * s).sum::<f32>() / samples_16k.len() as f32).sqrt();
        if rms >= self.silence_threshold_rms {
            self.speech_seen = true;
            self.silence_accum_ms = 0;
            false
        } else if self.speech_seen {
            self.silence_accum_ms = self.silence_accum_ms.saturating_add(chunk_ms.max(1));
            self.silence_accum_ms >= self.silence_hangover_ms
        } else {
            false
        }
    }

    pub fn reset(&mut self) {
        self.speech_seen = false;
        self.silence_accum_ms = 0;
    }
}

/// Streaming speech-to-text provider contract.
#[async_trait]
pub trait StreamingSttBackend: Send + Sync {
    fn backend_name(&self) -> &str;
    fn supported_languages(&self) -> &[&str];
    async fn transcribe_chunk(&self, samples_16k: &[f32], language: &str) -> Result<String>;
}

/// Streaming STT session managing audio accumulation, endpointing, formatting, and lazy lifecycle.
pub struct StreamingSttSession<B: StreamingSttBackend> {
    backend: B,
    language: String,
    buffer: Vec<f32>,
    endpoint: SilenceEndpointDetector,
    post: TranscriptPostProcessor,
    lifecycle: LazyModelLifecycle,
}

impl<B: StreamingSttBackend> StreamingSttSession<B> {
    pub fn new(backend: B, language: impl Into<String>, idle_unload_ms: u64) -> Self {
        Self {
            backend,
            language: language.into(),
            buffer: Vec::new(),
            endpoint: SilenceEndpointDetector::new(0.015, 450),
            post: TranscriptPostProcessor::default(),
            lifecycle: LazyModelLifecycle::new(idle_unload_ms),
        }
    }

    pub fn is_model_loaded(&self) -> bool {
        self.lifecycle.is_loaded()
    }

    pub fn unload_if_idle(&self, now_ms: u64) -> bool {
        self.lifecycle.maybe_unload_idle(now_ms)
    }

    pub fn post_processor_mut(&mut self) -> &mut TranscriptPostProcessor {
        &mut self.post
    }

    pub async fn push_audio(
        &mut self,
        samples_16k: &[f32],
        now_ms: u64,
    ) -> Result<PartialTranscript> {
        if samples_16k.is_empty() {
            return Err(PicoError::SpeechRecognition("Empty audio chunk".into()));
        }
        self.lifecycle.mark_used(now_ms);
        self.buffer.extend_from_slice(samples_16k);
        let is_endpoint = self.endpoint.push_chunk(samples_16k);
        let window_start = self
            .buffer
            .len()
            .saturating_sub(PARTIAL_DECODE_WINDOW_SAMPLES);
        let raw = self
            .backend
            .transcribe_chunk(&self.buffer[window_start..], &self.language)
            .await?;
        Ok(PartialTranscript {
            text: raw,
            language: self.language.clone(),
            is_endpoint,
        })
    }

    pub async fn finalize(&mut self, now_ms: u64) -> Result<FinalTranscript> {
        if self.buffer.is_empty() {
            return Err(PicoError::SpeechRecognition(
                "Cannot finalize empty STT buffer".into(),
            ));
        }
        self.lifecycle.mark_used(now_ms);
        let raw = self
            .backend
            .transcribe_chunk(&self.buffer, &self.language)
            .await?;
        let duration_ms = ((self.buffer.len() as u64) * 1000) / 16_000;
        self.buffer.clear();
        self.endpoint.reset();
        Ok(FinalTranscript {
            text: self.post.format(&raw),
            language: self.language.clone(),
            duration_ms,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestSttBackend;

    #[async_trait]
    impl StreamingSttBackend for TestSttBackend {
        fn backend_name(&self) -> &str {
            "test-streaming-stt"
        }
        fn supported_languages(&self) -> &[&str] {
            &["en", "es", "fr"]
        }
        async fn transcribe_chunk(&self, _samples_16k: &[f32], _language: &str) -> Result<String> {
            Ok("what is pico running on linux".to_string())
        }
    }

    #[tokio::test]
    async fn streaming_stt_detects_endpoint_formats_and_unloads_idle() {
        let mut session = StreamingSttSession::new(TestSttBackend, "en", 5_000);
        assert!(!session.is_model_loaded());

        let speech = vec![0.1f32; 1600]; // 100ms speech
        let p1 = session.push_audio(&speech, 1000).await.unwrap();
        assert!(!p1.is_endpoint);
        assert!(session.is_model_loaded());

        let silence = vec![0.0f32; 8000]; // 500ms silence -> endpoint
        let p2 = session.push_audio(&silence, 1500).await.unwrap();
        assert!(p2.is_endpoint);

        let fin = session.finalize(1500).await.unwrap();
        assert_eq!(fin.text, "What is Pico running on Linux?");
        assert!(!session.unload_if_idle(2000));
        assert!(session.unload_if_idle(7000));
        assert!(!session.is_model_loaded());
    }

    #[test]
    fn dictation_cleanup_strips_fillers_resolves_corrections_and_formats_bullets() {
        let post = TranscriptPostProcessor::default();

        assert_eq!(
            post.format("um so, uh, run cargo_test --release hmm"),
            "So, run cargo_test --release."
        );
        assert_eq!(
            post.format("I like rust and camelCase identifiers"),
            "I like rust and camelCase identifiers."
        );
        assert_eq!(
            post.format("Book the flight for Monday, oh actually no, Tuesday morning"),
            "Book the flight for Tuesday morning."
        );
        assert_eq!(post.format("open firefox, wait no, github"), "Open GitHub.");
        assert_eq!(
            post.format("tasks first fix pico second test on linux third ship github"),
            "Tasks.\n- fix Pico\n- test on Linux\n- ship GitHub"
        );
        assert_eq!(
            post.format("bullet one check snake_case bullet two pass --verbose"),
            "- check snake_case\n- pass --verbose"
        );
    }

    #[tokio::test]
    async fn streaming_stt_bounds_partial_decode_window_but_finalizes_full_buffer() {
        use std::sync::{Arc, Mutex};

        struct RecordingBackend {
            seen_lens: Arc<Mutex<Vec<usize>>>,
        }

        #[async_trait]
        impl StreamingSttBackend for RecordingBackend {
            fn backend_name(&self) -> &str {
                "recording-stt"
            }
            fn supported_languages(&self) -> &[&str] {
                &["en"]
            }
            async fn transcribe_chunk(
                &self,
                samples_16k: &[f32],
                _language: &str,
            ) -> Result<String> {
                self.seen_lens.lock().unwrap().push(samples_16k.len());
                Ok("ok".to_string())
            }
        }

        let lens = Arc::new(Mutex::new(Vec::new()));
        let mut session = StreamingSttSession::new(
            RecordingBackend {
                seen_lens: lens.clone(),
            },
            "en",
            5_000,
        );

        let chunk = vec![0.1f32; 40_000];
        session.push_audio(&chunk, 1000).await.unwrap();
        session.push_audio(&chunk, 2000).await.unwrap();
        session.finalize(3000).await.unwrap();

        let recorded = lens.lock().unwrap().clone();
        assert_eq!(
            recorded,
            vec![40_000, PARTIAL_DECODE_WINDOW_SAMPLES, 80_000]
        );
    }
}
