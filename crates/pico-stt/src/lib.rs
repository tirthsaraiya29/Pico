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

    /// Applies proper-noun casing, sentence-initial capitalization, and terminal punctuation.
    pub fn format(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let mut words: Vec<String> = trimmed
            .split_whitespace()
            .map(|w| {
                let clean = w.trim_matches(|c: char| !c.is_alphanumeric());
                if let Some(canon) = self.proper_nouns.get(&clean.to_lowercase()) {
                    w.replacen(clean, canon, 1)
                } else {
                    w.to_string()
                }
            })
            .collect();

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
        let raw = self
            .backend
            .transcribe_chunk(&self.buffer, &self.language)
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
}
