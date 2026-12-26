use pico_core::error::{PicoError, Result};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Normalized single-utterance wake phrase for Pico.
pub const CANONICAL_WAKE_PHRASE: &str = "Pico";

/// Adaptive microphone gain controller targeting consistent speech RMS.
#[derive(Debug, Clone)]
pub struct AdaptiveGainControl {
    target_rms: f32,
    gain: f32,
    min_gain: f32,
    max_gain: f32,
}

impl Default for AdaptiveGainControl {
    fn default() -> Self {
        Self {
            target_rms: 0.12,
            gain: 1.0,
            min_gain: 0.25,
            max_gain: 8.0,
        }
    }
}

impl AdaptiveGainControl {
    pub fn process_in_place(&mut self, samples: &mut [f32]) -> f32 {
        if samples.is_empty() {
            return self.gain;
        }
        let rms = compute_rms(samples);
        if rms > 1e-4 {
            let desired = (self.target_rms / rms).clamp(self.min_gain, self.max_gain);
            self.gain = self.gain * 0.85 + desired * 0.15;
        }
        for s in samples.iter_mut() {
            *s = (*s * self.gain).clamp(-1.0, 1.0);
        }
        self.gain
    }
}

/// Adaptive noise floor tracker & soft noise gate.
#[derive(Debug, Clone)]
pub struct NoiseSuppressor {
    noise_floor_rms: f32,
}

impl Default for NoiseSuppressor {
    fn default() -> Self {
        Self {
            noise_floor_rms: 0.005,
        }
    }
}

impl NoiseSuppressor {
    pub fn process_in_place(&mut self, samples: &mut [f32]) -> f32 {
        let rms = compute_rms(samples);
        if rms < self.noise_floor_rms * 2.5 {
            self.noise_floor_rms = (self.noise_floor_rms * 0.95 + rms * 0.05).clamp(1e-4, 0.08);
        }
        let gate = self.noise_floor_rms * 1.4;
        for s in samples.iter_mut() {
            if s.abs() < gate {
                *s *= 0.15;
            }
        }
        self.noise_floor_rms
    }
}

/// Normalized Least-Mean-Squares (NLMS) Acoustic Echo Canceller referencing Pico's TTS output.
#[derive(Debug, Clone)]
pub struct AcousticEchoCanceller {
    taps: Vec<f32>,
    weights: Vec<f32>,
    head: usize,
    mu: f32,
}

impl AcousticEchoCanceller {
    pub fn new(filter_len: usize, mu: f32) -> Self {
        let len = filter_len.max(8);
        Self {
            taps: vec![0.0; len],
            weights: vec![0.0; len],
            head: 0,
            mu: mu.clamp(0.01, 0.9),
        }
    }

    /// Cancels echo from `mic` using `far_end_ref` (Pico TTS playback) sample-by-sample.
    pub fn cancel_echo(&mut self, mic: &[f32], far_end_ref: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(mic.len());
        let len = self.taps.len();
        for (idx, &m) in mic.iter().enumerate() {
            let r = far_end_ref.get(idx).copied().unwrap_or(0.0);
            self.head = if self.head == 0 {
                len - 1
            } else {
                self.head - 1
            };
            self.taps[self.head] = r;

            let mut est = 0.0f32;
            let mut energy = 1e-6f32;
            let mut tap_idx = self.head;
            for i in 0..len {
                let t = self.taps[tap_idx];
                est += self.weights[i] * t;
                energy += t * t;
                tap_idx += 1;
                if tap_idx == len {
                    tap_idx = 0;
                }
            }

            let err = (m - est).clamp(-1.0, 1.0);
            let step = self.mu * err / energy;
            let mut tap_idx = self.head;
            for i in 0..len {
                self.weights[i] = (self.weights[i] + step * self.taps[tap_idx]).clamp(-2.0, 2.0);
                tap_idx += 1;
                if tap_idx == len {
                    tap_idx = 0;
                }
            }
            out.push(err);
        }
        out
    }
}

/// Compact spectral-band voiceprint template for wake enrollment and speaker verification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoicePrint {
    pub speaker_id: String,
    pub bands: [f32; 8],
}

impl VoicePrint {
    const SAMPLE_RATE_HZ: f32 = 16_000.0;
    const MIN_FREQ_HZ: f32 = 150.0;
    const MAX_FREQ_HZ: f32 = 4_000.0;

    pub fn from_audio(speaker_id: impl Into<String>, samples: &[f32]) -> Result<Self> {
        if samples.len() < 64 {
            return Err(PicoError::Audio(
                "Enrollment audio too short (minimum 64 samples)".into(),
            ));
        }
        if compute_rms(samples) <= 1e-6 {
            return Err(PicoError::Audio(
                "Enrollment audio contains only silence".into(),
            ));
        }
        // 8 log-spaced Goertzel DFT bins across speech band for time-shift invariant spectrum.
        let mut bands = [0.0f32; 8];
        let ratio = Self::MAX_FREQ_HZ / Self::MIN_FREQ_HZ;
        for (b, slot) in bands.iter_mut().enumerate() {
            let freq = Self::MIN_FREQ_HZ * ratio.powf(b as f32 / 7.0);
            let mag = goertzel_magnitude(samples, freq, Self::SAMPLE_RATE_HZ);
            *slot = (1.0 + mag * 100.0).ln();
        }
        let norm: f32 = bands.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm <= 1e-6 {
            return Err(PicoError::Audio(
                "Enrollment audio contains only silence".into(),
            ));
        }
        for slot in &mut bands {
            *slot /= norm;
        }
        Ok(Self {
            speaker_id: speaker_id.into(),
            bands,
        })
    }

    pub fn cosine_similarity(&self, other: &Self) -> f32 {
        self.bands
            .iter()
            .zip(other.bands.iter())
            .map(|(a, b)| a * b)
            .sum::<f32>()
            .clamp(0.0, 1.0)
    }
}

fn goertzel_magnitude(samples: &[f32], freq_hz: f32, sample_rate_hz: f32) -> f32 {
    let omega = 2.0 * std::f32::consts::PI * freq_hz / sample_rate_hz;
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0f32;
    let mut s_prev2 = 0.0f32;
    for &x in samples {
        let s = x + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = (s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2).max(0.0);
    power.sqrt() / samples.len() as f32
}

/// Optional speaker verification layer using enrolled voiceprints.
#[derive(Debug, Clone)]
pub struct SpeakerVerifier {
    enrolled: Option<VoicePrint>,
    threshold: f32,
}

impl SpeakerVerifier {
    pub fn new(threshold: f32) -> Self {
        Self {
            enrolled: None,
            threshold: threshold.clamp(0.5, 0.99),
        }
    }

    pub fn enroll(&mut self, print: VoicePrint) {
        self.enrolled = Some(print);
    }

    pub fn verify(&self, samples: &[f32]) -> Result<bool> {
        let Some(ref target) = self.enrolled else {
            return Ok(true);
        };
        let probe = VoicePrint::from_audio("probe", samples)?;
        Ok(target.cosine_similarity(&probe) >= self.threshold)
    }
}

/// False-activation guard enforcing single-utterance refractory period and SNR threshold.
#[derive(Debug, Clone)]
pub struct FalseActivationGuard {
    refractory_ms: u64,
    last_trigger_ms: Option<u64>,
    min_snr_ratio: f32,
    recent_rejections: VecDeque<u64>,
}

impl FalseActivationGuard {
    pub fn new(refractory_ms: u64, min_snr_ratio: f32) -> Self {
        Self {
            refractory_ms: refractory_ms.max(250),
            last_trigger_ms: None,
            min_snr_ratio: min_snr_ratio.max(1.2),
            recent_rejections: VecDeque::with_capacity(32),
        }
    }

    pub fn allow_trigger(&mut self, now_ms: u64, signal_rms: f32, noise_rms: f32) -> bool {
        if let Some(prev) = self.last_trigger_ms {
            if now_ms.saturating_sub(prev) < self.refractory_ms {
                self.record_rejection(now_ms);
                return false;
            }
        }
        let snr = signal_rms / noise_rms.max(1e-4);
        if snr < self.min_snr_ratio {
            self.record_rejection(now_ms);
            return false;
        }
        self.last_trigger_ms = Some(now_ms);
        true
    }

    fn record_rejection(&mut self, ts: u64) {
        if self.recent_rejections.len() >= 32 {
            self.recent_rejections.pop_front();
        }
        self.recent_rejections.push_back(ts);
    }

    pub fn rejection_count(&self) -> usize {
        self.recent_rejections.len()
    }
}

/// Wake detection outcome for a single utterance.
#[derive(Debug, Clone, PartialEq)]
pub struct WakeDetectionEvent {
    pub phrase: String,
    pub score: f32,
    pub speaker_verified: bool,
    pub single_utterance: bool,
    pub timestamp_ms: u64,
}

/// Validates that a transcript contains a single-utterance `Pico` wake trigger (no repetition required)
/// and strips only the leading wake token.
pub fn match_single_utterance_wake(transcript: &str) -> Option<String> {
    let trimmed = transcript.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let first = parts
        .next()?
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    if first != "pico" {
        return None;
    }
    let remainder = parts.next().unwrap_or("").trim().to_string();
    Some(remainder)
}

/// Integrated single-utterance wake-word frontend combining AEC, noise suppression, AGC,
/// false-activation rejection, and optional speaker verification.
pub struct PicoWakeFrontend {
    pub aec: AcousticEchoCanceller,
    pub noise: NoiseSuppressor,
    pub agc: AdaptiveGainControl,
    pub guard: FalseActivationGuard,
    pub verifier: SpeakerVerifier,
}

impl Default for PicoWakeFrontend {
    fn default() -> Self {
        Self {
            aec: AcousticEchoCanceller::new(256, 0.25),
            noise: NoiseSuppressor::default(),
            agc: AdaptiveGainControl::default(),
            guard: FalseActivationGuard::new(800, 1.5),
            verifier: SpeakerVerifier::new(0.80),
        }
    }
}

impl PicoWakeFrontend {
    pub fn process_frame(
        &mut self,
        mic: &[f32],
        tts_ref: &[f32],
        transcript_candidate: &str,
        now_ms: u64,
    ) -> Result<Option<(WakeDetectionEvent, String)>> {
        let mut cleaned = self.aec.cancel_echo(mic, tts_ref);
        let noise_rms = self.noise.process_in_place(&mut cleaned);
        self.agc.process_in_place(&mut cleaned);
        let signal_rms = compute_rms(&cleaned);

        let Some(remainder) = match_single_utterance_wake(transcript_candidate) else {
            return Ok(None);
        };
        if !self.guard.allow_trigger(now_ms, signal_rms, noise_rms) {
            return Ok(None);
        }
        let speaker_ok = self.verifier.verify(&cleaned)?;
        if !speaker_ok {
            return Ok(None);
        }

        Ok(Some((
            WakeDetectionEvent {
                phrase: CANONICAL_WAKE_PHRASE.to_string(),
                score: (signal_rms / noise_rms.max(1e-4)).min(10.0) / 10.0,
                speaker_verified: speaker_ok,
                single_utterance: true,
                timestamp_ms: now_ms,
            },
            remainder,
        )))
    }
}

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    (sum / samples.len() as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_utterance_pico_wake_activates_without_repetition() {
        assert_eq!(
            match_single_utterance_wake("Pico, open Firefox"),
            Some("open Firefox".to_string())
        );
        assert_eq!(match_single_utterance_wake("pico"), Some(String::new()));
        assert_eq!(match_single_utterance_wake("open Firefox"), None);
    }

    #[test]
    fn aec_reduces_tts_echo_and_false_activation_guard_enforces_refractory() {
        let mut frontend = PicoWakeFrontend::default();
        let tts_ref = vec![0.4f32; 256];
        let mic_echo_only = tts_ref.clone();
        let cleaned = frontend.aec.cancel_echo(&mic_echo_only, &tts_ref);
        assert!(compute_rms(&cleaned) < compute_rms(&mic_echo_only));

        let speech = vec![0.25f32; 256];
        let silence = vec![0.0f32; 256];
        let first = frontend
            .process_frame(&speech, &silence, "Pico mute microphone", 1000)
            .unwrap();
        assert!(first.is_some());
        // Second trigger within refractory window is rejected.
        let second = frontend
            .process_frame(&speech, &silence, "Pico mute microphone", 1200)
            .unwrap();
        assert!(second.is_none());
        assert_eq!(frontend.guard.rejection_count(), 1);
    }

    #[test]
    fn speaker_enrollment_and_verification_distinguishes_profiles() {
        let mut verifier = SpeakerVerifier::new(0.85);
        let low_freq = sine_wave(250.0, 1024);
        let shifted_low_freq = sine_wave_with_phase(250.0, 1024, 1.37);
        let high_freq = sine_wave(2800.0, 1024);

        let vp = VoicePrint::from_audio("owner", &low_freq).unwrap();
        verifier.enroll(vp);
        assert!(verifier.verify(&low_freq).unwrap());
        assert!(verifier.verify(&shifted_low_freq).unwrap());
        assert!(!verifier.verify(&high_freq).unwrap());
    }

    fn sine_wave(freq_hz: f32, len: usize) -> Vec<f32> {
        sine_wave_with_phase(freq_hz, len, 0.0)
    }

    fn sine_wave_with_phase(freq_hz: f32, len: usize, phase: f32) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                0.4 * (2.0 * std::f32::consts::PI * freq_hz * t + phase).sin()
            })
            .collect()
    }
}
