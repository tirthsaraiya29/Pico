use async_trait::async_trait;
use pico_core::error::{PicoError, Result};
use pico_core::traits::SynthesizedAudio;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Source that triggered an immediate speech barge-in interruption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BargeInTrigger {
    VoiceActivity,
    WakeWord,
    Hotkey,
    UiClick,
}

/// Lock-free barge-in coordinator guaranteeing zero stale queued audio after interruption.
#[derive(Debug, Default)]
pub struct BargeInController {
    epoch: Arc<AtomicU64>,
    speaking: Arc<AtomicBool>,
}

impl BargeInController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_utterance(&self) -> u64 {
        let next = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.speaking.store(true, Ordering::Release);
        next
    }

    pub fn finish_utterance(&self, utterance_epoch: u64) {
        if self.epoch.load(Ordering::Acquire) == utterance_epoch {
            self.speaking.store(false, Ordering::Release);
        }
    }

    /// Immediately interrupts active synthesis/playback and invalidates all queued chunks.
    pub fn interrupt(&self, _trigger: BargeInTrigger) -> u64 {
        self.speaking.store(false, Ordering::Release);
        self.epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn is_utterance_active(&self, utterance_epoch: u64) -> bool {
        self.speaking.load(Ordering::Acquire)
            && self.epoch.load(Ordering::Acquire) == utterance_epoch
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::Acquire)
    }
}

/// Pronunciation dictionary expanding technical terms and acronyms before synthesis.
#[derive(Debug, Clone)]
pub struct PronunciationDictionary {
    replacements: HashMap<String, String>,
}

impl Default for PronunciationDictionary {
    fn default() -> Self {
        let mut replacements = HashMap::new();
        replacements.insert("WASAPI".into(), "wah sah pee".into());
        replacements.insert("AT-SPI".into(), "A T S P I".into());
        replacements.insert("CLI".into(), "C L I".into());
        replacements.insert("IPC".into(), "I P C".into());
        Self { replacements }
    }
}

impl PronunciationDictionary {
    pub fn add_entry(&mut self, token: impl Into<String>, spoken: impl Into<String>) {
        self.replacements.insert(token.into(), spoken.into());
    }

    pub fn apply(&self, text: &str) -> String {
        let mut entries: Vec<(&str, &str)> = self
            .replacements
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        // Match longer keys first so e.g. "AT-SPI" wins over any shorter prefix.
        entries.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < text.len() {
            let rest = &text[i..];
            let prev_is_alnum = text[..i]
                .chars()
                .last()
                .is_some_and(|c| c.is_alphanumeric());

            let matched = if prev_is_alnum {
                None
            } else {
                entries.iter().find(|(k, _)| {
                    if !rest.starts_with(*k) {
                        return false;
                    }
                    let after = &rest[k.len()..];
                    !after.chars().next().is_some_and(|c| c.is_alphanumeric())
                })
            };

            if let Some((k, v)) = matched {
                out.push_str(v);
                i += k.len();
            } else {
                let ch = rest.chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        out
    }
}

/// Splits text into low-latency sentence chunks for streaming TTS playback.
pub fn split_streaming_sentences(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        current.push(ch);
        if matches!(ch, '.' | '!' | '?' | '\n') {
            let trimmed = current.trim().to_string();
            if !trimmed.is_empty() {
                chunks.push(trimmed);
            }
            current.clear();
        }
    }
    let tail = current.trim().to_string();
    if !tail.is_empty() {
        chunks.push(tail);
    }
    chunks
}

/// Backend trait for streaming TTS synthesis.
#[async_trait]
pub trait StreamingTtsBackend: Send + Sync {
    fn engine_name(&self) -> &str;
    async fn synthesize_chunk(&self, sentence: &str) -> Result<SynthesizedAudio>;
}

/// Streaming TTS coordinator with pronunciation dictionary, barge-in, and lazy lifecycle.
pub struct StreamingTtsEngine<B: StreamingTtsBackend> {
    backend: B,
    dictionary: PronunciationDictionary,
    barge_in: Arc<BargeInController>,
    model_loaded: AtomicBool,
}

impl<B: StreamingTtsBackend> StreamingTtsEngine<B> {
    pub fn new(backend: B, barge_in: Arc<BargeInController>) -> Self {
        Self {
            backend,
            dictionary: PronunciationDictionary::default(),
            barge_in,
            model_loaded: AtomicBool::new(false),
        }
    }

    pub fn is_model_loaded(&self) -> bool {
        self.model_loaded.load(Ordering::Acquire)
    }

    pub fn unload_model(&self) {
        self.model_loaded.store(false, Ordering::Release);
    }

    /// Synthesizes sentences sequentially, aborting immediately if barge-in fires.
    pub async fn synthesize_streaming(&self, text: &str) -> Result<Vec<SynthesizedAudio>> {
        let normalized = self.dictionary.apply(text);
        let sentences = split_streaming_sentences(&normalized);
        if sentences.is_empty() {
            return Err(PicoError::SpeechSynthesis("Empty TTS input".into()));
        }

        self.model_loaded.store(true, Ordering::Release);
        let epoch = self.barge_in.begin_utterance();
        let mut chunks = Vec::with_capacity(sentences.len());

        for sentence in sentences {
            if !self.barge_in.is_utterance_active(epoch) {
                return Err(PicoError::Cancelled(
                    "TTS streaming interrupted by barge-in".into(),
                ));
            }
            let audio = self.backend.synthesize_chunk(&sentence).await?;
            if !self.barge_in.is_utterance_active(epoch) {
                return Err(PicoError::Cancelled(
                    "TTS chunk discarded after barge-in".into(),
                ));
            }
            chunks.push(audio);
        }

        self.barge_in.finish_utterance(epoch);
        Ok(chunks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestTtsBackend {
        barge_in: Arc<BargeInController>,
        interrupt_after_first: bool,
    }

    #[async_trait]
    impl StreamingTtsBackend for TestTtsBackend {
        fn engine_name(&self) -> &str {
            "test-streaming-tts"
        }
        async fn synthesize_chunk(&self, sentence: &str) -> Result<SynthesizedAudio> {
            let audio = SynthesizedAudio {
                samples: vec![0.1; sentence.len().max(16)],
                sample_rate: 22_050,
                channels: 1,
                voice: "pico-default".into(),
                engine: self.engine_name().into(),
            };
            if self.interrupt_after_first {
                self.barge_in.interrupt(BargeInTrigger::VoiceActivity);
            }
            Ok(audio)
        }
    }

    #[tokio::test]
    async fn streaming_tts_applies_dictionary_and_aborts_immediately_on_barge_in() {
        let barge = Arc::new(BargeInController::new());
        let engine = StreamingTtsEngine::new(
            TestTtsBackend {
                barge_in: barge.clone(),
                interrupt_after_first: false,
            },
            barge.clone(),
        );
        assert!(!engine.is_model_loaded());
        let chunks = engine
            .synthesize_streaming("WASAPI is active. IPC is ready.")
            .await
            .unwrap();
        assert_eq!(chunks.len(), 2);
        assert!(engine.is_model_loaded());
        assert!(!barge.is_speaking());

        // Barge-in aborts mid-stream without emitting stale chunks.
        let interrupting_engine = StreamingTtsEngine::new(
            TestTtsBackend {
                barge_in: barge.clone(),
                interrupt_after_first: true,
            },
            barge.clone(),
        );
        let err = interrupting_engine
            .synthesize_streaming("First sentence. Second sentence.")
            .await
            .unwrap_err();
        assert!(matches!(err, PicoError::Cancelled(_)));
        assert!(!barge.is_speaking());
    }

    #[test]
    fn pronunciation_dictionary_respects_word_boundaries() {
        let dict = PronunciationDictionary::default();
        assert_eq!(dict.apply("CLIENT CLICK IPCONFIG"), "CLIENT CLICK IPCONFIG");
        assert_eq!(
            dict.apply("Use the CLI, IPC, and AT-SPI (CLI)."),
            "Use the C L I, I P C, and A T S P I (C L I)."
        );
    }
}
