//! Local, streaming neural keyword spotting over Pico's existing 16 kHz microphone path.
//!
//! The pretrained Sherpa-ONNX model recognises the configured English phrase without
//! per-user recordings. The Python/native inference runtime is isolated in a child
//! process so a native-extension fault cannot terminate Pico's Rust daemon.
use pico_core::config::WakeWordConfig;
use pico_core::error::{PicoError, Result};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const MAX_PCM_SAMPLES: usize = 8_192;
const PCM_QUEUE_CAPACITY: usize = 32;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(180);

/// A confirmed keyword event. The score is retained for IPC compatibility and is a
/// binary match marker (1.0), not a confidence or calibrated probability.
#[derive(Debug, Clone, PartialEq)]
pub struct WakeWordMatch {
    pub phrase: String,
    pub score: f32,
}

enum WorkerEvent {
    Ready,
    Match(String),
    Error(String),
}

/// Stateful streaming detector. It forwards bounded PCM frames to a supervised
/// local Sherpa-ONNX worker and never blocks the microphone-processing task.
pub struct WakeWordSpotter {
    child: Child,
    pcm_tx: SyncSender<Vec<i16>>,
    event_rx: Receiver<WorkerEvent>,
    phrase: String,
    alive: Arc<AtomicBool>,
}

impl WakeWordSpotter {
    /// Starts the local neural spotter, downloading the pinned model on first use.
    /// Audio remains in-process/local; only model files are downloaded over HTTPS.
    pub fn load(config: &WakeWordConfig) -> Result<Self> {
        config.validate()?;
        validate_phrase(&config.phrase)?;

        let phrase = config
            .phrase
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let model_path = resolve_model_path(&config.model_path);
        let script_path = resolve_worker_script()?;
        let python = resolve_python();

        let mut command = Command::new(&python);
        command
            .arg(&script_path)
            .arg("--model-dir")
            .arg(&model_path)
            .arg("--phrase")
            .arg(&phrase)
            .arg("--threshold")
            .arg(config.threshold.to_string())
            .arg("--threads")
            .arg("1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONUTF8", "1")
            .env("PYTHONNOUSERSITE", "1");

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }

        let mut child = command.spawn().map_err(|error| {
            PicoError::Audio(format!(
                "Could not start the local wake-word runtime ({}): {error}",
                python.display()
            ))
        })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            PicoError::Audio("Wake-word worker did not expose its PCM input pipe.".into())
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            PicoError::Audio("Wake-word worker did not expose its status pipe.".into())
        })?;

        let (pcm_tx, pcm_rx) = mpsc::sync_channel::<Vec<i16>>(PCM_QUEUE_CAPACITY);
        thread::Builder::new()
            .name("pico-wake-pcm".into())
            .spawn(move || write_pcm_frames(stdin, pcm_rx))
            .map_err(|error| PicoError::Audio(format!("Could not start PCM bridge: {error}")))?;

        let (event_tx, event_rx) = mpsc::sync_channel::<WorkerEvent>(16);
        let alive = Arc::new(AtomicBool::new(true));
        let reader_alive = Arc::clone(&alive);
        thread::Builder::new()
            .name("pico-wake-events".into())
            .spawn(move || read_worker_events(stdout, event_tx, reader_alive))
            .map_err(|error| {
                PicoError::Audio(format!("Could not start wake event reader: {error}"))
            })?;

        match event_rx.recv_timeout(STARTUP_TIMEOUT) {
            Ok(WorkerEvent::Ready) => Ok(Self {
                child,
                pcm_tx,
                event_rx,
                phrase,
                alive,
            }),
            Ok(WorkerEvent::Error(message)) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(PicoError::Audio(format!(
                    "Local wake-word runtime failed: {message}"
                )))
            }
            Ok(WorkerEvent::Match(_)) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(PicoError::Audio(
                    "Wake-word worker emitted a match before initialization.".into(),
                ))
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(PicoError::Audio(format!(
                    "Wake-word runtime did not become ready within {} seconds: {error}",
                    STARTUP_TIMEOUT.as_secs()
                )))
            }
        }
    }

    /// Queues audio without blocking. A full queue drops the newest frame rather
    /// than allowing unbounded latency to accumulate behind the neural worker.
    pub fn process(&mut self, samples: &[i16]) -> Option<WakeWordMatch> {
        if samples.is_empty() || !self.alive.load(Ordering::Acquire) {
            return None;
        }
        if samples.len() > MAX_PCM_SAMPLES {
            tracing::warn!(
                samples = samples.len(),
                "Discarded oversized wake-word PCM frame"
            );
            return None;
        }
        match self.pcm_tx.try_send(samples.to_vec()) {
            Ok(()) | Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => {
                self.alive.store(false, Ordering::Release);
                return None;
            }
        }

        loop {
            match self.event_rx.try_recv() {
                Ok(WorkerEvent::Match(_keyword)) => {
                    return Some(WakeWordMatch {
                        phrase: self.phrase.clone(),
                        score: 1.0,
                    });
                }
                Ok(WorkerEvent::Error(message)) => {
                    self.alive.store(false, Ordering::Release);
                    tracing::error!(error = %message, "Wake-word worker stopped");
                    return None;
                }
                Ok(WorkerEvent::Ready) => continue,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    self.alive.store(false, Ordering::Release);
                    return None;
                }
            }
        }
    }

    pub fn phrase(&self) -> &str {
        &self.phrase
    }

    pub fn is_healthy(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub fn model_path(config: &WakeWordConfig) -> PathBuf {
        resolve_model_path(&config.model_path)
    }
}

impl Drop for WakeWordSpotter {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn validate_phrase(phrase: &str) -> Result<()> {
    let value = phrase.trim();
    if value.is_empty()
        || value.len() > 64
        || !value.is_ascii()
        || !value
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        || value
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || " '-".contains(c)))
        || value.split_whitespace().count() > 5
    {
        return Err(PicoError::Config(
            "The bundled wake model supports English ASCII words and phrases of up to five words."
                .into(),
        ));
    }
    Ok(())
}

fn write_pcm_frames(mut stdin: std::process::ChildStdin, rx: Receiver<Vec<i16>>) {
    while let Ok(samples) = rx.recv() {
        if samples.is_empty() || samples.len() > MAX_PCM_SAMPLES {
            continue;
        }
        if stdin
            .write_all(&(samples.len() as u32).to_le_bytes())
            .is_err()
        {
            break;
        }
        let mut pcm = Vec::with_capacity(samples.len() * 2);
        for sample in &samples {
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
        if stdin.write_all(&pcm).is_err() {
            break;
        }
    }
}

fn read_worker_events(
    stdout: std::process::ChildStdout,
    tx: SyncSender<WorkerEvent>,
    alive: Arc<AtomicBool>,
) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            let _ = tx.try_send(WorkerEvent::Error(
                "Wake-word worker emitted an invalid status frame.".into(),
            ));
            break;
        };
        match value.get("type").and_then(Value::as_str) {
            Some("ready") => {
                if tx.send(WorkerEvent::Ready).is_err() {
                    break;
                }
            }
            Some("wake") => {
                if tx
                    .try_send(WorkerEvent::Match(
                        value
                            .get("keyword")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    ))
                    .is_err()
                {
                    tracing::warn!("Wake-word event queue is full; dropping duplicate event");
                }
            }
            Some("error") => {
                let message = value
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Unknown wake-word worker error")
                    .to_string();
                let _ = tx.try_send(WorkerEvent::Error(message));
                break;
            }
            _ => {}
        }
    }
    alive.store(false, Ordering::Release);
    let _ = tx.try_send(WorkerEvent::Error(
        "Wake-word worker exited unexpectedly.".into(),
    ));
}

fn resolve_python() -> PathBuf {
    if let Some(value) = std::env::var_os("PICO_WAKEWORD_PYTHON") {
        return PathBuf::from(value);
    }
    let runtime = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));
    if let Some(root) = runtime {
        #[cfg(windows)]
        let candidate = root.join(".runtime").join("Scripts").join("python.exe");
        #[cfg(not(windows))]
        let candidate = root.join(".runtime").join("bin").join("python");
        if candidate.is_file() {
            return candidate;
        }
    }
    if cfg!(windows) {
        PathBuf::from("python")
    } else {
        PathBuf::from("python3")
    }
}

fn resolve_worker_script() -> Result<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("pico-wakeword.py"));
        }
    }
    if let Ok(current) = std::env::current_dir() {
        candidates.push(current.join("scripts").join("wakeword_service.py"));
    }
    candidates
        .push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/wakeword_service.py"));
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| {
            PicoError::NotFound(
                "pico-wakeword.py is missing. Reinstall Pico or run from a complete source checkout."
                    .into(),
            )
        })
}

fn resolve_model_path(path: &Path) -> PathBuf {
    // Migrate legacy config paths such as data/wakeword/pico.rpw without touching
    // the user's old personal-reference file.
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rpw"))
    {
        let parent = path.parent().unwrap_or_else(|| Path::new("data/wakeword"));
        let model_dir = parent.join("sherpa-kws");
        return if model_dir.is_absolute() {
            model_dir
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(model_dir)
        };
    }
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
    fn model_path_migrates_legacy_reference_without_overwriting_it() {
        let legacy = PathBuf::from("data/wakeword/pico.rpw");
        let path = resolve_model_path(&legacy);
        assert!(path.is_absolute());
        assert!(path.ends_with("data/wakeword/sherpa-kws"));
    }

    #[test]
    fn worker_phrase_is_limited_to_english() {
        assert!(validate_phrase("Pico").is_ok());
        assert!(validate_phrase("Hey Pico").is_ok());
        assert!(validate_phrase("हेलो Pico").is_err());
        assert!(validate_phrase("Pico/../../bad").is_err());
        assert!(validate_phrase("").is_err());
        assert!(validate_phrase("One two three four five six").is_err());
    }
}
