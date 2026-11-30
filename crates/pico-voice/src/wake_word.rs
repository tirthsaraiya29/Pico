//! Low-resource, entirely local wake-phrase detection and user enrollment.
//! Audio is processed in the voice pipeline's existing 16 kHz capture worker.

use pico_core::config::WakeWordConfig;
use pico_core::error::{PicoError, Result};
use rustpotter::{
    Endianness, Rustpotter, RustpotterConfig, SampleFormat, ScoreMode, VADMode, WakewordRef,
    WakewordRefBuildFromFiles, WakewordSave,
};
use std::fs;
use std::path::{Path, PathBuf};

const SAMPLE_RATE: usize = 16_000;
const MIN_ENROLLMENT_SAMPLES: usize = 3;
const MAX_ENROLLMENT_SAMPLES: usize = 8;
const MAX_SAMPLE_BYTES: u64 = 20 * 1024 * 1024;
const MFCC_SIZE: u16 = 16;

/// A confirmed local wake-phrase match.
#[derive(Debug, Clone, PartialEq)]
pub struct WakeWordMatch {
    pub phrase: String,
    pub score: f32,
}

/// Stateful streaming detector. RustPotter consumes fixed 30 ms frames at
/// 16 kHz mono; partial microphone chunks are buffered between calls.
pub struct WakeWordSpotter {
    detector: Rustpotter,
    frame_samples: usize,
    pending: Vec<i16>,
    phrase: String,
}

impl WakeWordSpotter {
    fn detector_config(config: &WakeWordConfig) -> RustpotterConfig {
        let mut cfg = RustpotterConfig::default();
        cfg.fmt.sample_rate = SAMPLE_RATE;
        cfg.fmt.sample_format = SampleFormat::I16;
        cfg.fmt.channels = 1;
        cfg.fmt.endianness = Endianness::Little;

        cfg.detector.threshold = config.threshold;
        cfg.detector.avg_threshold = config.averaged_threshold;
        // Multiple partial matches prevent a single noisy frame from opening
        // the speech gate. Averaging is less permissive than taking the max.
        cfg.detector.min_scores = 3;
        cfg.detector.eager = false;
        cfg.detector.score_mode = ScoreMode::Average;
        cfg.detector.vad_mode = Some(VADMode::Hard);
        cfg
    }

    /// Loads a locally enrolled reference file. No network or remote model
    /// download is performed by this component.
    pub fn load(config: &WakeWordConfig) -> Result<Self> {
        config.validate()?;
        let path = resolve_model_path(&config.model_path);
        if !path.is_file() {
            return Err(PicoError::NotFound(format!(
                "Wake-word reference is not enrolled: {}",
                path.display()
            )));
        }

        let mut detector = Rustpotter::new(&Self::detector_config(config)).map_err(|e| {
            PicoError::Audio(format!("Could not initialize wake-word detector: {e}"))
        })?;
        detector
            .add_wakeword_from_file(&config.phrase, &path.to_string_lossy())
            .map_err(|e| PicoError::Audio(format!("Could not load wake-word reference: {e}")))?;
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

    /// Builds a personal reference from 3-8 recordings of the configured phrase.
    /// The reference is stored locally and protected with user-only permissions
    /// on Unix-like systems.
    pub fn enroll_from_wav_samples(
        config: &WakeWordConfig,
        sample_paths: &[PathBuf],
    ) -> Result<PathBuf> {
        config.validate()?;
        if !(MIN_ENROLLMENT_SAMPLES..=MAX_ENROLLMENT_SAMPLES).contains(&sample_paths.len()) {
            return Err(PicoError::Config(format!(
                "Record between {MIN_ENROLLMENT_SAMPLES} and {MAX_ENROLLMENT_SAMPLES} separate wake-phrase WAV samples"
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
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
            {
                return Err(PicoError::Config(format!(
                    "Enrollment sample must use WAV format: {}",
                    path.display()
                )));
            }
        }

        let output = resolve_model_path(&config.model_path);
        let parent = output.parent().ok_or_else(|| {
            PicoError::Config("Wake-word reference path must have a parent directory".into())
        })?;
        fs::create_dir_all(parent)?;

        let paths = sample_paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let reference = WakewordRef::new_from_sample_files(
            config.phrase.clone(),
            Some(config.threshold),
            Some(config.averaged_threshold),
            paths,
            MFCC_SIZE,
        )
        .map_err(|e| PicoError::Audio(format!("Could not build wake-word reference: {e}")))?;

        let output_string = output.to_string_lossy().into_owned();
        reference
            .save_to_file(&output_string)
            .map_err(|e| PicoError::Audio(format!("Could not write wake-word reference: {e}")))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&output, fs::Permissions::from_mode(0o600))?;
        }

        // Re-open the file and construct the exact streaming detector used at
        // runtime. A successful serialization alone is not considered enrolment.
        Self::load(config)?;
        Ok(output)
    }

    /// Returns at most one match while accepting arbitrary upstream chunk boundaries.
    pub fn process(&mut self, samples: &[i16]) -> Option<WakeWordMatch> {
        if samples.is_empty() {
            return None;
        }
        self.pending.extend_from_slice(samples);

        // Bound this queue in case an upstream producer violates its usual
        // 10-20 ms chunk contract.
        let max_pending = self.frame_samples.saturating_mul(8);
        if self.pending.len() > max_pending {
            let excess = self.pending.len() - max_pending;
            self.pending.drain(..excess);
        }

        while self.pending.len() >= self.frame_samples {
            let frame = self.pending[..self.frame_samples].to_vec();
            self.pending.drain(..self.frame_samples);
            if let Some(hit) = self.detector.process_samples(frame) {
                return Some(WakeWordMatch {
                    phrase: hit.name,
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
