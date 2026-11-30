//! Low-resource, entirely local wake-phrase detection and user enrollment.
//! Audio is processed in the voice pipeline's existing 16 kHz capture worker.

use pico_core::config::WakeWordConfig;
use pico_core::error::{PicoError, Result};
use rustpotter::{SampleFormat, VadMode, WakewordDetector, WakewordDetectorBuilder};
use std::fs;
use std::path::{Path, PathBuf};

const SAMPLE_RATE: usize = 16_000;
const MIN_ENROLLMENT_SAMPLES: usize = 3;
const MAX_SAMPLE_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct WakeWordMatch {
    pub phrase: String,
    pub score: f32,
}

/// Stateful streaming detector. The detector consumes fixed-size frames and
/// keeps its feature state between calls; the caller does not need to align
/// microphone callback boundaries with the detector frame size.
pub struct WakeWordSpotter {
    detector: WakewordDetector,
    frame_samples: usize,
    pending: Vec<i16>,
    phrase: String,
}

impl WakeWordSpotter {
    fn builder(config: &WakeWordConfig) -> WakewordDetectorBuilder {
        let mut builder = WakewordDetectorBuilder::new();
        builder
            .set_sample_rate(SAMPLE_RATE)
            .set_sample_format(SampleFormat::Int)
            .set_bits_per_sample(16)
            .set_threshold(config.threshold)
            .set_averaged_threshold(config.averaged_threshold)
            .set_eager_mode(true)
            .set_single_thread(true)
            // RustPotter applies its VAD before feature comparison. This skips
            // most compute during silence while preserving streaming detection.
            .set_vad_mode(VadMode::Aggressive)
            .set_vad_sensitivity(0.58);
        builder
    }

    /// Loads a locally enrolled reference model. No network or remote model
    /// download is performed.
    pub fn load(config: &WakeWordConfig) -> Result<Self> {
        config.validate()?;
        let path = resolve_model_path(&config.model_path);
        if !path.is_file() {
            return Err(PicoError::NotFound(format!(
                "Wake-word model is not enrolled: {}",
                path.display()
            )));
        }

        let mut detector = Self::builder(config).build();
        detector
            .add_keyword_from_model_file(path.to_string_lossy().to_string(), true)
            .map_err(|e| PicoError::Audio(format!("Could not load wake-word model: {e}")))?;
        let frame_samples = detector.get_samples_per_frame();
        if frame_samples == 0 || frame_samples > 4096 {
            return Err(PicoError::Audio(format!(
                "Wake-word detector returned an invalid frame size: {frame_samples}"
            )));
        }

        Ok(Self {
            detector,
            frame_samples,
            pending: Vec::with_capacity(frame_samples * 4),
            phrase: config.phrase.clone(),
        })
    }

    /// Adds one or more 16 kHz mono/stereo WAV reference recordings to a local
    /// personal model. Three or more clean examples are required to reduce
    /// sensitivity to a single pronunciation or microphone position.
    pub fn enroll_from_wav_samples(
        config: &WakeWordConfig,
        sample_paths: &[PathBuf],
    ) -> Result<PathBuf> {
        config.validate()?;
        if sample_paths.len() < MIN_ENROLLMENT_SAMPLES {
            return Err(PicoError::Config(format!(
                "Record at least {MIN_ENROLLMENT_SAMPLES} separate wake-phrase samples"
            )));
        }

        for (index, path) in sample_paths.iter().enumerate() {
            let metadata = fs::metadata(path).map_err(|e| {
                PicoError::NotFound(format!(
                    "Enrollment sample {} ({}): {e}",
                    index + 1,
                    path.display()
                ))
            })?;
            if !metadata.is_file() || metadata.len() < 2048 || metadata.len() > MAX_SAMPLE_BYTES {
                return Err(PicoError::Config(format!(
                    "Enrollment sample {} must be a WAV file between 2 KB and 20 MB: {}",
                    index + 1,
                    path.display()
                )));
            }
            if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("wav")) {
                return Err(PicoError::Config(format!(
                    "Enrollment sample must use WAV format: {}",
                    path.display()
                )));
            }
        }

        let output = resolve_model_path(&config.model_path);
        let parent = output.parent().ok_or_else(|| {
            PicoError::Config("Wake-word model path must have a parent directory".into())
        })?;
        fs::create_dir_all(parent)?;

        let mut detector = Self::builder(config).build();
        detector.add_keyword(
            config.phrase.clone(),
            true,
            Some(config.averaged_threshold),
            Some(config.threshold),
            sample_paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
        );

        detector
            .generate_wakeword_model_file(config.phrase.clone(), output.to_string_lossy().to_string())
            .map_err(|e| PicoError::Audio(format!("Could not write wake-word model: {e}")))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&output, fs::Permissions::from_mode(0o600))?;
        }

        // Re-open the result immediately. A successful write is not enough:
        // fail enrolment if the serialized model cannot be loaded for runtime use.
        Self::load(config)?;
        Ok(output)
    }

    /// Returns one hit at a time while accepting arbitrary 16 kHz mono chunk
    /// boundaries from the existing audio worker.
    pub fn process(&mut self, samples: &[i16]) -> Option<WakeWordMatch> {
        if samples.is_empty() {
            return None;
        }
        self.pending.extend_from_slice(samples);

        // Bound the partial-frame queue in case an upstream producer violates
        // its normal 20 ms chunk contract.
        let max_pending = self.frame_samples.saturating_mul(8);
        if self.pending.len() > max_pending {
            let excess = self.pending.len() - max_pending;
            self.pending.drain(..excess);
        }

        while self.pending.len() >= self.frame_samples {
            let detection = self.detector.process_i16(&self.pending[..self.frame_samples]);
            self.pending.drain(..self.frame_samples);
            if let Some(hit) = detection {
                return Some(WakeWordMatch {
                    phrase: hit.wakeword,
                    score: hit.score.clamp(0.0, 1.0),
                });
            }
        }
        None
    }

    pub fn frame_samples(&self) -> usize {
        self.frame_samples
    }

    pub fn phrase(&self) -> &str {
        &self.phrase
    }

    pub fn model_path(config: &WakeWordConfig) -> PathBuf {
        resolve_model_path(&config.model_path)
    }
}

fn resolve_model_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

/// Removes a leading wake phrase when the recognizer returns it as part of the
/// spoken command. "Pico, open settings" becomes "open settings".
pub fn strip_wake_phrase(input: &str, phrase: &str) -> String {
    let trimmed = input.trim_start();
    if trimmed
        .get(..phrase.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(phrase))
    {
        let rest = &trimmed[phrase.len()..];
        let rest = rest.trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, ',' | ':' | ';' | '-' | '—' | '.')
        });
        return rest.trim().to_string();
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_only_a_leading_wake_phrase() {
        assert_eq!(
            strip_wake_phrase("Pico, open the browser", "Pico"),
            "open the browser"
        );
        assert_eq!(
            strip_wake_phrase("pico: set a timer", "Pico"),
            "set a timer"
        );
        assert_eq!(
            strip_wake_phrase("open Pico settings", "Pico"),
            "open Pico settings"
        );
        assert_eq!(strip_wake_phrase("Pico", "Pico"), "");
    }

    #[test]
    fn enrollment_requires_multiple_recordings() {
        let config = WakeWordConfig::default();
        let result = WakeWordSpotter::enroll_from_wav_samples(&config, &[]);
        assert!(result.is_err());
    }

    #[test]
    fn model_path_is_resolved_consistently() {
        let config = WakeWordConfig::default();
        let path = WakeWordSpotter::model_path(&config);
        assert!(path.is_absolute());
        assert!(path.ends_with("data/wakeword/pico.rpw"));
    }
}
