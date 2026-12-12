use crate::stt::PlatformSpeechRecognizer;
use crate::tts::{PlatformSpeechSynthesizer, SpeechPreprocessor};
use crate::vad::{VadProcessor, VadState};
use crate::wake_word::{strip_wake_phrase, WakeWordSpotter};
use chrono::Utc;
use pico_audio::{AudioCapture, AudioPlayback, PlaybackHandle};
use pico_core::config::VoiceConfig;
use pico_core::error::{PicoError, Result};
use pico_core::events::PicoEvent;
use pico_core::session::SessionId;
use pico_core::traits::{SpeechRecognizer, SpeechSynthesizer, VoiceInfo};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, Mutex as AsyncMutex, Notify};
use tracing::{debug, info, warn};

type SessionGenerationMap = Arc<Mutex<HashMap<SessionId, Arc<AtomicU64>>>>;
type ActiveSpeechState = Arc<Mutex<Option<(Option<SessionId>, Arc<AtomicBool>)>>>;

struct SessionSpeechGenerationGuard {
    session_id: SessionId,
    generation: Arc<AtomicU64>,
    generations: SessionGenerationMap,
    captured: u64,
}

impl Drop for SessionSpeechGenerationGuard {
    fn drop(&mut self) {
        let mut generations = self.generations.lock().unwrap_or_else(|e| e.into_inner());
        if Arc::strong_count(&self.generation) == 2
            && generations
                .get(&self.session_id)
                .is_some_and(|current| Arc::ptr_eq(current, &self.generation))
        {
            generations.remove(&self.session_id);
        }
    }
}

struct ActiveSpeechGuard {
    active: ActiveSpeechState,
    token: Arc<AtomicBool>,
}

impl Drop for ActiveSpeechGuard {
    fn drop(&mut self) {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if active
            .as_ref()
            .is_some_and(|(_, token)| Arc::ptr_eq(token, &self.token))
        {
            *active = None;
        }
    }
}

fn session_generation_guard(
    session_id: SessionId,
    generations: &SessionGenerationMap,
) -> SessionSpeechGenerationGuard {
    let (generation, captured) = {
        let mut map = generations.lock().unwrap_or_else(|e| e.into_inner());
        let generation = Arc::clone(
            map.entry(session_id)
                .or_insert_with(|| Arc::new(AtomicU64::new(0))),
        );
        let captured = generation.load(Ordering::Acquire);
        (generation, captured)
    };
    SessionSpeechGenerationGuard {
        session_id,
        generation,
        generations: Arc::clone(generations),
        captured,
    }
}

fn cancel_speech_state(
    session_id: Option<SessionId>,
    generations: &SessionGenerationMap,
    global_generation: &AtomicU64,
    active_speech: &ActiveSpeechState,
    speak_cancelled: &AtomicBool,
    playback_handle: &PlaybackHandle,
) {
    match session_id {
        Some(session_id) => {
            {
                let mut map = generations.lock().unwrap_or_else(|e| e.into_inner());
                let generation = Arc::clone(
                    map.entry(session_id)
                        .or_insert_with(|| Arc::new(AtomicU64::new(0))),
                );
                generation.fetch_add(1, Ordering::AcqRel);
                if Arc::strong_count(&generation) == 2
                    && map
                        .get(&session_id)
                        .is_some_and(|current| Arc::ptr_eq(current, &generation))
                {
                    map.remove(&session_id);
                }
            }
            let active_token = {
                let active = active_speech.lock().unwrap_or_else(|e| e.into_inner());
                active.as_ref().and_then(|(active_session, token)| {
                    (*active_session == Some(session_id)).then(|| Arc::clone(token))
                })
            };
            if let Some(token) = active_token {
                token.store(true, Ordering::Release);
                playback_handle.interrupt();
            }
        }
        None => {
            global_generation.fetch_add(1, Ordering::AcqRel);
            speak_cancelled.store(true, Ordering::Release);
            let active_token = {
                let active = active_speech.lock().unwrap_or_else(|e| e.into_inner());
                active.as_ref().map(|(_, token)| Arc::clone(token))
            };
            if let Some(token) = active_token {
                token.store(true, Ordering::Release);
            }
            playback_handle.interrupt();
        }
    }
}

/// End-to-End Voice Pipeline coordinating hardware audio capture, sample-counted VAD with pre-roll,
/// multi-engine STT, sentence-segmented TTS with explicit audio format negotiation, and barge-in.
pub struct VoicePipeline {
    config: VoiceConfig,
    _playback_engine: Arc<AudioPlayback>,
    playback_handle: PlaybackHandle,
    synthesizer: Arc<PlatformSpeechSynthesizer>,
    recognizer: Arc<PlatformSpeechRecognizer>,
    event_tx: broadcast::Sender<PicoEvent>,
    speech_gate: AsyncMutex<()>,
    active_speech: ActiveSpeechState,
    session_speech_generations: SessionGenerationMap,
    global_speech_generation: Arc<AtomicU64>,
    speak_cancelled: Arc<AtomicBool>,
    shutdown_flag: Arc<AtomicBool>,
    shutdown_notify: Arc<Notify>,
    echo_guard_until_ms: Arc<AtomicU64>,
    wake_word_spotter: Arc<std::sync::Mutex<Option<WakeWordSpotter>>>,
    wake_word_enabled: bool,
    wake_word_ready: bool,
    wake_word_model_error: Option<String>,
    wake_word_active_until_ms: Arc<AtomicU64>,
    wake_word_event_sequence: Arc<AtomicU64>,
    wake_word_last_score_bits: Arc<AtomicU32>,
}

impl VoicePipeline {
    /// Initializes the voice pipeline using the host audio output device, falling back to
    /// headless playback on servers without an audio output endpoint.
    pub fn new(config: VoiceConfig, event_tx: broadcast::Sender<PicoEvent>) -> Result<Self> {
        config.validate()?;
        let playback_engine = match AudioPlayback::start(None) {
            Ok(engine) => Arc::new(engine),
            Err(e) => {
                warn!(error = %e, "Hardware audio output unavailable; falling back to headless playback");
                Arc::new(AudioPlayback::headless())
            }
        };
        Ok(Self::from_playback(config, playback_engine, event_tx))
    }

    /// Initializes the voice pipeline with headless audio playback (for CI and unit tests).
    pub fn new_headless(
        config: VoiceConfig,
        event_tx: broadcast::Sender<PicoEvent>,
    ) -> Result<Self> {
        config.validate()?;
        Ok(Self::from_playback(
            config,
            Arc::new(AudioPlayback::headless()),
            event_tx,
        ))
    }

    fn from_playback(
        config: VoiceConfig,
        playback_engine: Arc<AudioPlayback>,
        event_tx: broadcast::Sender<PicoEvent>,
    ) -> Self {
        let playback_handle = playback_engine.handle();
        let synthesizer = Arc::new(PlatformSpeechSynthesizer::from_config(&config));
        let recognizer = Arc::new(PlatformSpeechRecognizer::from_config(&config));
        let wake_word_enabled = config.wake_word.enabled;
        let (wake_word_spotter, wake_word_model_error) = if wake_word_enabled {
            match WakeWordSpotter::load(&config.wake_word) {
                Ok(spotter) => (Some(spotter), None),
                Err(error) => {
                    warn!(error = %error, "Wake-word model unavailable; speech transcription remains gated");
                    (None, Some(error.to_string()))
                }
            }
        } else {
            (None, None)
        };
        let wake_word_ready = wake_word_spotter.is_some();

        if wake_word_enabled {
            let model_path = WakeWordSpotter::model_path(&config.wake_word);
            let _ = event_tx.send(PicoEvent::WakeWordStatus {
                ready: wake_word_ready,
                phrase: config.wake_word.phrase.clone(),
                model_path: model_path.display().to_string(),
                error: wake_word_model_error.clone(),
            });
        }

        Self {
            config,
            _playback_engine: playback_engine,
            playback_handle,
            synthesizer,
            recognizer,
            event_tx,
            speak_cancelled: Arc::new(AtomicBool::new(false)),
            speech_gate: AsyncMutex::new(()),
            active_speech: Arc::new(Mutex::new(None)),
            session_speech_generations: Arc::new(Mutex::new(HashMap::new())),
            global_speech_generation: Arc::new(AtomicU64::new(0)),
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            shutdown_notify: Arc::new(Notify::new()),
            echo_guard_until_ms: Arc::new(AtomicU64::new(0)),
            wake_word_spotter: Arc::new(std::sync::Mutex::new(wake_word_spotter)),
            wake_word_enabled,
            wake_word_ready,
            wake_word_model_error,
            wake_word_active_until_ms: Arc::new(AtomicU64::new(0)),
            wake_word_event_sequence: Arc::new(AtomicU64::new(0)),
            wake_word_last_score_bits: Arc::new(AtomicU32::new(0.0f32.to_bits())),
        }
    }

    fn now_epoch_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    /// Starts asynchronous microphone capture wired into the sample-counted VAD, barge-in monitor,
    /// and local speech recognition engine, emitting finalized transcribed utterances.
    pub fn start_listening(&self, speech_tx: mpsc::Sender<String>) -> Result<AudioCapture> {
        self.start_listening_in_session(None, speech_tx)
    }

    /// Session-attributed variant of [`Self::start_listening`].
    pub fn start_listening_in_session(
        &self,
        session_id: Option<SessionId>,
        speech_tx: mpsc::Sender<String>,
    ) -> Result<AudioCapture> {
        let (pcm_tx, mut pcm_rx) = mpsc::channel::<Vec<i16>>(16);
        let capture = self.start_listening_pcm_in_session(session_id, pcm_tx)?;
        let recognizer = Arc::clone(&self.recognizer);
        recognizer.prewarm();
        let event_tx = self.event_tx.clone();
        let shutdown_flag = Arc::clone(&self.shutdown_flag);
        let shutdown_notify = Arc::clone(&self.shutdown_notify);
        let wake_word_enabled = self.wake_word_enabled;
        let wake_word_phrase = self.config.wake_word.phrase.clone();

        tokio::spawn(async move {
            loop {
                if shutdown_flag.load(Ordering::Relaxed) {
                    break;
                }
                let utterance_pcm = tokio::select! {
                    _ = shutdown_notify.notified() => break,
                    maybe_pcm = pcm_rx.recv() => match maybe_pcm {
                        Some(pcm) => pcm,
                        None => break,
                    }
                };
                let t0 = Instant::now();
                match recognizer.transcribe(&utterance_pcm).await {
                    Ok(text) => {
                        let recognized = text.trim();
                        let clean = if wake_word_enabled {
                            strip_wake_phrase(recognized, &wake_word_phrase)
                        } else {
                            recognized.to_string()
                        };
                        if !clean.is_empty() {
                            let _ = event_tx.send(PicoEvent::TranscriptionFinalized {
                                session_id,
                                text: clean.clone(),
                                latency_ms: t0.elapsed().as_millis() as u64,
                            });
                            if speech_tx.send(clean).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        warn!(error = %e, "ASR transcription failed for captured utterance");
                        let _ = event_tx.send(PicoEvent::Error {
                            session_id,
                            component: "stt".into(),
                            message: e.to_string(),
                        });
                    }
                }
            }
        });

        Ok(capture)
    }

    /// Starts asynchronous microphone capture wired into sample-counted VAD & barge-in monitor,
    /// emitting segmented 16 kHz mono PCM utterances.
    pub fn start_listening_pcm(&self, speech_tx: mpsc::Sender<Vec<i16>>) -> Result<AudioCapture> {
        self.start_listening_pcm_in_session(None, speech_tx)
    }

    /// Session-attributed variant of [`Self::start_listening_pcm`].
    pub fn start_listening_pcm_in_session(
        &self,
        session_id: Option<SessionId>,
        speech_tx: mpsc::Sender<Vec<i16>>,
    ) -> Result<AudioCapture> {
        let (raw_tx, mut raw_rx) = mpsc::channel::<Vec<i16>>(128);
        let capture = AudioCapture::start(None, raw_tx)?;

        let mut vad = VadProcessor::new(self.config.vad_threshold, self.config.silence_duration_ms);
        let enable_barge_in = self.config.enable_barge_in;
        let barge_in_threshold = (self.config.vad_threshold * 3.2).max(0.065);
        let playback_handle = self.playback_handle.clone();
        let speak_cancelled = self.speak_cancelled.clone();
        let active_speech = Arc::clone(&self.active_speech);
        let session_speech_generations = Arc::clone(&self.session_speech_generations);
        let global_speech_generation = Arc::clone(&self.global_speech_generation);
        let echo_guard_until_ms = self.echo_guard_until_ms.clone();
        let event_tx = self.event_tx.clone();
        let shutdown_flag = Arc::clone(&self.shutdown_flag);
        let shutdown_notify = Arc::clone(&self.shutdown_notify);
        let wake_word_enabled = self.wake_word_enabled;
        let wake_word_config = self.config.wake_word.clone();
        let wake_word_phrase = self.config.wake_word.phrase.clone();
        let wake_word_model_path = WakeWordSpotter::model_path(&self.config.wake_word)
            .display()
            .to_string();
        let wake_word_window_ms = self.config.wake_word.activation_window_seconds * 1000;
        let wake_word_spotter = Arc::clone(&self.wake_word_spotter);
        let wake_word_active_until_ms = Arc::clone(&self.wake_word_active_until_ms);
        let wake_word_event_sequence = Arc::clone(&self.wake_word_event_sequence);
        let wake_word_last_score_bits = Arc::clone(&self.wake_word_last_score_bits);

        tokio::spawn(async move {
            let mut speech_started_at: Option<Instant> = None;
            let mut barge_in_frames: usize = 0;
            let mut wake_restart_attempts: u32 = 0;
            let mut wake_next_restart_at: Option<Instant> = None;
            let mut pre_wake_ring: std::collections::VecDeque<i16> =
                std::collections::VecDeque::with_capacity(8_192);
            const PRE_WAKE_CAP: usize = 8_000;
            const MAX_WAKE_RESTARTS: u32 = 3;

            loop {
                if shutdown_flag.load(Ordering::Relaxed) {
                    break;
                }
                let chunk = tokio::select! {
                    _ = shutdown_notify.notified() => break,
                    maybe_chunk = raw_rx.recv() => match maybe_chunk {
                        Some(c) => c,
                        None => break,
                    }
                };
                let rms = VadProcessor::compute_rms(&chunk);
                let playing = playback_handle.is_playing();
                let playback_session = active_speech
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .and_then(|(active_session, _)| *active_session);
                let playback_belongs_to_listener =
                    session_id.is_none() || playback_session == session_id;
                let in_echo_tail =
                    !playing && Self::now_epoch_ms() < echo_guard_until_ms.load(Ordering::Relaxed);

                if (playing || in_echo_tail) && !playback_belongs_to_listener {
                    barge_in_frames = 0;
                    continue;
                }

                if playing || in_echo_tail {
                    if enable_barge_in && rms > barge_in_threshold {
                        barge_in_frames += 1;
                        if barge_in_frames >= 2 {
                            info!(
                                rms,
                                "Sustained barge-in detected; interrupting assistant speech"
                            );
                            cancel_speech_state(
                                session_id,
                                &session_speech_generations,
                                &global_speech_generation,
                                &active_speech,
                                &speak_cancelled,
                                &playback_handle,
                            );
                            let _ = event_tx.send(PicoEvent::PlaybackInterrupted {
                                session_id,
                                reason: "User barge-in".into(),
                            });
                            vad.reset();
                            barge_in_frames = 0;
                        }
                    } else {
                        barge_in_frames = 0;
                        continue;
                    }
                } else {
                    barge_in_frames = 0;
                }

                // Wake spotting consumes the existing 16 kHz stream. It is skipped
                // during playback/echo-tail windows to avoid self-triggering.
                if wake_word_enabled && !playing && !in_echo_tail {
                    let mut dead_err: Option<String> = None;
                    let mut should_restart = false;

                    if let Ok(mut guard) = wake_word_spotter.lock() {
                        if let Some(spotter) = guard.as_mut() {
                            if let Some(hit) = spotter.process(&chunk) {
                                let now = Self::now_epoch_ms();
                                let active_until = now.saturating_add(wake_word_window_ms);
                                let sequence =
                                    wake_word_event_sequence.fetch_add(1, Ordering::AcqRel) + 1;
                                wake_word_active_until_ms.store(active_until, Ordering::Release);
                                wake_word_last_score_bits
                                    .store(hit.score.to_bits(), Ordering::Relaxed);
                                info!(
                                    phrase = %hit.phrase,
                                    score = hit.score,
                                    sequence,
                                    "Local wake phrase detected"
                                );
                                let _ = event_tx.send(PicoEvent::WakeWordDetected {
                                    session_id,
                                    phrase: hit.phrase,
                                    score: hit.score,
                                    active_until_ms: active_until,
                                    sequence,
                                });
                                // Seed VAD with recent pre-wake audio so "Pico, open brave" flows cleanly.
                                if !pre_wake_ring.is_empty() {
                                    let seed: Vec<i16> = pre_wake_ring.drain(..).collect();
                                    let _ = vad.process_chunk(&seed);
                                }
                            } else if !spotter.is_healthy() {
                                dead_err = Some(
                                    spotter
                                        .last_error()
                                        .unwrap_or("Wake-word worker stopped unexpectedly")
                                        .to_string(),
                                );
                                *guard = None;
                            }
                        } else if wake_next_restart_at.is_some_and(|t| Instant::now() >= t) {
                            should_restart = true;
                        }
                    }

                    if let Some(err_msg) = dead_err {
                        let _ = event_tx.send(PicoEvent::WakeWordStatus {
                            ready: false,
                            phrase: wake_word_phrase.clone(),
                            model_path: wake_word_model_path.clone(),
                            error: Some(err_msg),
                        });
                        if wake_restart_attempts < MAX_WAKE_RESTARTS {
                            let delay = Duration::from_secs(2u64 << wake_restart_attempts);
                            wake_next_restart_at = Some(Instant::now() + delay);
                        } else {
                            wake_next_restart_at = None;
                        }
                    }

                    if should_restart {
                        wake_next_restart_at = None;
                        let cfg_clone = wake_word_config.clone();
                        match tokio::task::spawn_blocking(move || WakeWordSpotter::load(&cfg_clone))
                            .await
                        {
                            Ok(Ok(new_spotter)) => {
                                if let Ok(mut guard) = wake_word_spotter.lock() {
                                    *guard = Some(new_spotter);
                                }
                                wake_restart_attempts = 0;
                                let _ = event_tx.send(PicoEvent::WakeWordStatus {
                                    ready: true,
                                    phrase: wake_word_phrase.clone(),
                                    model_path: wake_word_model_path.clone(),
                                    error: None,
                                });
                            }
                            Ok(Err(e)) => {
                                wake_restart_attempts += 1;
                                let _ = event_tx.send(PicoEvent::WakeWordStatus {
                                    ready: false,
                                    phrase: wake_word_phrase.clone(),
                                    model_path: wake_word_model_path.clone(),
                                    error: Some(e.to_string()),
                                });
                                if wake_restart_attempts < MAX_WAKE_RESTARTS {
                                    let delay = Duration::from_secs(2u64 << wake_restart_attempts);
                                    wake_next_restart_at = Some(Instant::now() + delay);
                                }
                            }
                            Err(_) => {
                                wake_restart_attempts = MAX_WAKE_RESTARTS;
                            }
                        }
                    }
                }

                let wake_window_open = !wake_word_enabled
                    || Self::now_epoch_ms() < wake_word_active_until_ms.load(Ordering::Acquire);
                if !wake_window_open {
                    for &s in &chunk {
                        if pre_wake_ring.len() >= PRE_WAKE_CAP {
                            pre_wake_ring.pop_front();
                        }
                        pre_wake_ring.push_back(s);
                    }
                    continue;
                }

                let prev_state = vad.current_state();
                let completed_utterance = vad.process_chunk(&chunk);
                let new_state = vad.current_state();

                if prev_state == VadState::Silence && new_state == VadState::Speaking {
                    speech_started_at = Some(Instant::now());
                    let _ = event_tx.send(PicoEvent::VoiceActivityStarted {
                        session_id,
                        timestamp: Utc::now(),
                    });
                }

                if let Some(utterance_pcm) = completed_utterance {
                    let duration_ms = speech_started_at
                        .take()
                        .map(|s| s.elapsed().as_millis() as u64)
                        .unwrap_or_else(|| (utterance_pcm.len() as u64 * 1000) / 16_000);
                    let _ = event_tx.send(PicoEvent::VoiceActivityStopped {
                        session_id,
                        timestamp: Utc::now(),
                        duration_ms,
                    });
                    if speech_tx.send(utterance_pcm).await.is_err() {
                        break;
                    }
                }
            }
        });

        Ok(capture)
    }

    /// Synthesizes and streams spoken text sentence-by-sentence with proper sample-rate conversion
    /// and immediate cancellation support.
    pub async fn speak(&self, text: &str) -> Result<()> {
        self.speak_in_session(None, text).await
    }

    /// Session-attributed variant of [`Self::speak`].
    pub async fn speak_in_session(&self, session_id: Option<SessionId>, text: &str) -> Result<()> {
        let sentences = SpeechPreprocessor::split_sentences(text);
        if sentences.is_empty() {
            return Ok(());
        }

        let global_generation = self.global_speech_generation.load(Ordering::Acquire);
        let session_generation =
            session_id.map(|id| session_generation_guard(id, &self.session_speech_generations));
        let _speech_gate = self.speech_gate.lock().await;
        if global_generation != self.global_speech_generation.load(Ordering::Acquire)
            || session_generation
                .as_ref()
                .is_some_and(|guard| guard.captured != guard.generation.load(Ordering::Acquire))
        {
            return Ok(());
        }

        self.speak_cancelled.store(false, Ordering::Release);
        let cancel_token = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.active_speech.lock().unwrap_or_else(|e| e.into_inner());
            *active = Some((session_id, Arc::clone(&cancel_token)));
        }
        let _active_guard = ActiveSpeechGuard {
            active: Arc::clone(&self.active_speech),
            token: Arc::clone(&cancel_token),
        };
        if global_generation != self.global_speech_generation.load(Ordering::Acquire)
            || session_generation
                .as_ref()
                .is_some_and(|guard| guard.captured != guard.generation.load(Ordering::Acquire))
        {
            cancel_token.store(true, Ordering::Release);
            return Ok(());
        }

        let t0 = Instant::now();
        let _ = self.event_tx.send(PicoEvent::SpeechSynthesisStarted {
            session_id,
            text_length: text.len(),
        });

        let mut total_audio_ms: u64 = 0;
        let mut playback_started_sent = false;

        for (idx, sentence) in sentences.iter().enumerate() {
            if cancel_token.load(Ordering::Acquire)
                || self.speak_cancelled.load(Ordering::Acquire)
                || self.shutdown_flag.load(Ordering::Relaxed)
            {
                debug!(
                    "TTS halted before sentence {} due to cancellation/barge-in",
                    idx
                );
                break;
            }

            let audio = match self.synthesizer.synthesize_audio(sentence).await {
                Ok(audio) => audio,
                Err(error) => {
                    warn!(sentence = %sentence, error = %error, "TTS synthesis failed for sentence");
                    let _ = self.event_tx.send(PicoEvent::Error {
                        session_id,
                        component: "tts".into(),
                        message: error.to_string(),
                    });
                    return Err(error);
                }
            };

            if cancel_token.load(Ordering::Acquire)
                || self.speak_cancelled.load(Ordering::Acquire)
                || self.shutdown_flag.load(Ordering::Relaxed)
            {
                break;
            }

            let duration_ms = if audio.sample_rate > 0 && audio.channels > 0 {
                (audio.samples.len() as u64 * 1000)
                    / (audio.sample_rate as u64 * audio.channels as u64)
            } else {
                0
            };
            total_audio_ms += duration_ms;

            if !playback_started_sent {
                let _ = self
                    .event_tx
                    .send(PicoEvent::PlaybackStarted { session_id });
                playback_started_sent = true;
            }

            self.playback_handle
                .play_audio(&audio.samples, audio.sample_rate, audio.channels);

            if idx + 1 < sentences.len() && audio.sample_rate > 0 {
                let pause_samples =
                    (audio.sample_rate as usize / 9) * audio.channels.max(1) as usize;
                let silence = vec![0.0f32; pause_samples];
                self.playback_handle
                    .play_audio(&silence, audio.sample_rate, audio.channels);
            }
        }

        let _ = self.event_tx.send(PicoEvent::SpeechSynthesisFinished {
            session_id,
            audio_duration_ms: total_audio_ms,
            latency_ms: t0.elapsed().as_millis() as u64,
        });

        while self.playback_handle.is_playing() {
            if cancel_token.load(Ordering::Acquire)
                || self.speak_cancelled.load(Ordering::Acquire)
                || self.shutdown_flag.load(Ordering::Relaxed)
            {
                self.playback_handle.interrupt();
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        self.echo_guard_until_ms
            .store(Self::now_epoch_ms().saturating_add(180), Ordering::Relaxed);

        if playback_started_sent {
            let _ = self
                .event_tx
                .send(PicoEvent::PlaybackFinished { session_id });
        }

        Ok(())
    }

    /// Transcribes 16kHz mono PCM audio using the active speech recognizer.
    pub async fn transcribe(&self, pcm_samples: &[i16]) -> Result<String> {
        self.transcribe_in_session(None, pcm_samples).await
    }

    /// Session-attributed variant of [`Self::transcribe`].
    pub async fn transcribe_in_session(
        &self,
        session_id: Option<SessionId>,
        pcm_samples: &[i16],
    ) -> Result<String> {
        let t0 = Instant::now();
        let text = match self.recognizer.transcribe(pcm_samples).await {
            Ok(t) => t,
            Err(e) => {
                let _ = self.event_tx.send(PicoEvent::Error {
                    session_id,
                    component: "stt".into(),
                    message: e.to_string(),
                });
                return Err(e);
            }
        };
        let latency_ms = t0.elapsed().as_millis() as u64;
        if !text.is_empty() {
            let _ = self.event_tx.send(PicoEvent::TranscriptionFinalized {
                session_id,
                text: text.clone(),
                latency_ms,
            });
        }
        Ok(text)
    }

    /// Immediately halts active audio synthesis & clears pending playback samples in O(1).
    pub fn interrupt_playback(&self) {
        self.interrupt_playback_in_session(None);
    }

    /// Session-attributed variant of [`Self::interrupt_playback`].
    pub fn interrupt_playback_in_session(&self, session_id: Option<SessionId>) {
        cancel_speech_state(
            session_id,
            &self.session_speech_generations,
            &self.global_speech_generation,
            &self.active_speech,
            &self.speak_cancelled,
            &self.playback_handle,
        );
        let _ = self.event_tx.send(PicoEvent::PlaybackInterrupted {
            session_id,
            reason: "Explicit interruption".into(),
        });
    }

    /// Signals any active voice listener workers to exit and interrupts active playback.
    pub fn shutdown(&self) {
        self.shutdown_flag.store(true, Ordering::SeqCst);
        self.shutdown_notify.notify_waiters();
        self.interrupt_playback();
    }

    /// Returns whether audio samples remain queued for output.
    pub fn is_playing(&self) -> bool {
        self.playback_handle.is_playing()
    }

    /// Returns discovered voices for the active host platform.
    pub fn available_voices(&self) -> Vec<VoiceInfo> {
        self.synthesizer.list_voices()
    }

    pub fn tts_engine(&self) -> &str {
        self.synthesizer.engine_name()
    }

    pub fn stt_engine(&self) -> &str {
        self.recognizer.stt_engine()
    }

    pub fn wake_word_enabled(&self) -> bool {
        self.wake_word_enabled
    }

    pub fn wake_word_ready(&self) -> bool {
        self.wake_word_ready
            && self
                .wake_word_spotter
                .lock()
                .map(|guard| guard.as_ref().is_some_and(WakeWordSpotter::is_healthy))
                .unwrap_or(false)
    }

    pub fn wake_word_model_error(&self) -> Option<String> {
        if let Some(error) = &self.wake_word_model_error {
            return Some(error.clone());
        }
        if self.wake_word_ready && !self.wake_word_ready() {
            return Some(
                "The local wake-word worker exited. Restart Pico to reinitialise it.".into(),
            );
        }
        None
    }

    pub fn wake_word_phrase(&self) -> &str {
        &self.config.wake_word.phrase
    }

    pub fn wake_word_event_sequence(&self) -> u64 {
        self.wake_word_event_sequence.load(Ordering::Acquire)
    }

    pub fn wake_word_active_until_ms(&self) -> u64 {
        self.wake_word_active_until_ms.load(Ordering::Acquire)
    }

    pub fn wake_word_last_score(&self) -> f32 {
        f32::from_bits(self.wake_word_last_score_bits.load(Ordering::Relaxed))
    }

    /// Emits a `PicoEvent::VoiceBackendStatus` summarizing STT and TTS readiness and errors.
    pub fn emit_backend_status(&self) {
        let tts_voices = self.synthesizer.list_voices();
        let tts_ready = self.tts_engine() == "mock" || !tts_voices.is_empty();
        let tts_error = if tts_ready {
            None
        } else {
            Some(format!(
                "TTS engine '{}' has no discovered voices",
                self.tts_engine()
            ))
        };

        let stt_engine = self.stt_engine().to_string();
        let (stt_ready, stt_error) = match self
            .validate_config()
            .and_then(|_| self.recognizer.health_check())
        {
            Ok(()) => (true, None),
            Err(e) => (false, Some(e.to_string())),
        };

        let _ = self.event_tx.send(PicoEvent::VoiceBackendStatus {
            stt_engine,
            stt_ready,
            tts_engine: self.tts_engine().to_string(),
            tts_ready,
            stt_error,
            tts_error,
        });
    }

    /// Checks whether a configuration error prevents audio capture or voice validation.
    pub fn output_sample_rate(&self) -> u32 {
        self.playback_handle.output_sample_rate()
    }

    pub fn validate_config(&self) -> Result<()> {
        self.config
            .validate()
            .map_err(|e| PicoError::Config(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_another_session_does_not_interrupt_active_speech() {
        let active_session = SessionId::new();
        let other_session = SessionId::new();
        let token = Arc::new(AtomicBool::new(false));
        let active: ActiveSpeechState =
            Arc::new(Mutex::new(Some((Some(active_session), Arc::clone(&token)))));
        let generations: SessionGenerationMap = Arc::new(Mutex::new(HashMap::new()));
        let global_generation = AtomicU64::new(0);
        let speak_cancelled = AtomicBool::new(false);
        let (handle, _consumer) = PlaybackHandle::headless(48_000, 2);

        cancel_speech_state(
            Some(other_session),
            &generations,
            &global_generation,
            &active,
            &speak_cancelled,
            &handle,
        );

        assert!(!token.load(Ordering::Acquire));
        assert_eq!(global_generation.load(Ordering::Acquire), 0);
        assert!(!speak_cancelled.load(Ordering::Acquire));
    }

    #[test]
    fn cancelling_active_session_marks_only_its_token() {
        let session = SessionId::new();
        let token = Arc::new(AtomicBool::new(false));
        let active: ActiveSpeechState =
            Arc::new(Mutex::new(Some((Some(session), Arc::clone(&token)))));
        let generations: SessionGenerationMap = Arc::new(Mutex::new(HashMap::new()));
        let global_generation = AtomicU64::new(0);
        let speak_cancelled = AtomicBool::new(false);
        let (handle, _consumer) = PlaybackHandle::headless(48_000, 2);

        cancel_speech_state(
            Some(session),
            &generations,
            &global_generation,
            &active,
            &speak_cancelled,
            &handle,
        );

        assert!(token.load(Ordering::Acquire));
        assert_eq!(global_generation.load(Ordering::Acquire), 0);
        assert!(!speak_cancelled.load(Ordering::Acquire));
    }

    #[test]
    fn cancelling_session_invalidates_queued_speech_generation() {
        let session = SessionId::new();
        let generations: SessionGenerationMap = Arc::new(Mutex::new(HashMap::new()));
        let guard = session_generation_guard(session, &generations);
        let captured = guard.captured;
        let active: ActiveSpeechState = Arc::new(Mutex::new(None));
        let global_generation = AtomicU64::new(0);
        let speak_cancelled = AtomicBool::new(false);
        let (handle, _consumer) = PlaybackHandle::headless(48_000, 2);

        cancel_speech_state(
            Some(session),
            &generations,
            &global_generation,
            &active,
            &speak_cancelled,
            &handle,
        );
        assert_ne!(guard.generation.load(Ordering::Acquire), captured);
        drop(guard);
        assert!(!generations.lock().unwrap().contains_key(&session));
    }

    #[tokio::test]
    async fn test_headless_voice_pipeline_mock_speak_and_interrupt() {
        let (tx, _rx) = broadcast::channel(32);
        let cfg = VoiceConfig {
            stt_engine: "mock".into(),
            tts_engine: "mock".into(),
            speech_rate: 1.0,
            wake_word: pico_core::config::WakeWordConfig {
                enabled: false,
                ..Default::default()
            },
            ..VoiceConfig::default()
        };
        let pipeline = VoicePipeline::new_headless(cfg, tx).unwrap();
        assert_eq!(pipeline.tts_engine(), "mock");
        assert_eq!(pipeline.stt_engine(), "mock");
        assert!(!pipeline.available_voices().is_empty());

        pipeline
            .speak("Hello from headless pipeline. Check CPU at 42%.")
            .await
            .unwrap();
        assert!(!pipeline.is_playing());

        pipeline.interrupt_playback();
        assert!(!pipeline.is_playing());
    }

    #[tokio::test]
    async fn test_concurrent_session_voice_event_attribution() {
        let (tx, mut rx) = broadcast::channel(64);
        let cfg = VoiceConfig {
            stt_engine: "mock".into(),
            tts_engine: "mock".into(),
            speech_rate: 1.0,
            wake_word: pico_core::config::WakeWordConfig {
                enabled: false,
                ..Default::default()
            },
            ..VoiceConfig::default()
        };
        let pipeline = Arc::new(VoicePipeline::new_headless(cfg, tx).unwrap());
        let sid_a = SessionId::new();
        let sid_b = SessionId::new();

        let p1 = Arc::clone(&pipeline);
        let p2 = Arc::clone(&pipeline);
        let (r1, r2) = tokio::join!(
            p1.speak_in_session(Some(sid_a), "Session A speaking."),
            p2.speak_in_session(Some(sid_b), "Session B speaking."),
        );
        r1.unwrap();
        r2.unwrap();
        pipeline.interrupt_playback_in_session(Some(sid_a));

        let mut saw_a_synth = false;
        let mut saw_b_synth = false;
        let mut saw_a_interrupt = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                PicoEvent::SpeechSynthesisStarted { session_id, .. }
                | PicoEvent::SpeechSynthesisFinished { session_id, .. }
                | PicoEvent::PlaybackStarted { session_id }
                | PicoEvent::PlaybackFinished { session_id } => {
                    assert!(
                        session_id == Some(sid_a) || session_id == Some(sid_b),
                        "Unexpected session attribution: {:?}",
                        session_id
                    );
                    if session_id == Some(sid_a) {
                        saw_a_synth = true;
                    }
                    if session_id == Some(sid_b) {
                        saw_b_synth = true;
                    }
                }
                PicoEvent::PlaybackInterrupted { session_id, .. } => {
                    assert_eq!(session_id, Some(sid_a));
                    saw_a_interrupt = true;
                }
                _ => {}
            }
        }
        assert!(saw_a_synth && saw_b_synth && saw_a_interrupt);
    }
}
