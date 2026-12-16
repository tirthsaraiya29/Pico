use async_trait::async_trait;
use pico_audio::resample_and_map_channels;
use pico_core::config::VoiceConfig;
use pico_core::error::{PicoError, Result};
use pico_core::traits::SpeechRecognizer;
use regex::Regex;
use sherpa_onnx::{
    OfflineModelConfig, OfflineMoonshineModelConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineTransducerModelConfig, OfflineWhisperModelConfig,
};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tracing::{debug, info};

/// Cleans transcribed speech: strips utterance-initial hesitation fillers, hyphenated stutters,
/// consecutive duplicates, and acoustic silence hallucinations while preserving operators and numbers.
pub struct SpeechNormalizer;

impl SpeechNormalizer {
    /// Cleans and normalizes raw recognized speech.
    pub fn normalize(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }

        static LEADING_LIKE_FILLER_RE: OnceLock<Regex> = OnceLock::new();
        static FILLER_RE: OnceLock<Regex> = OnceLock::new();

        // Only remove "like" when used as an utterance-initial filler, preserving "looks like notepad".
        let after_leading = LEADING_LIKE_FILLER_RE
            .get_or_init(|| Regex::new(r"(?i)^\s*like\b(?:\s+(?:uh|um|er|err|ah|hmm)\b)?").unwrap())
            .replace(trimmed, "");

        let filler_re =
            FILLER_RE.get_or_init(|| Regex::new(r"(?i)\b(uh|um|er|err|ah|hmm)\b").unwrap());
        let no_fillers = filler_re.replace_all(&after_leading, "");

        let raw_tokens: Vec<&str> = no_fillers.split_whitespace().collect();
        let mut deduplicated: Vec<String> = Vec::with_capacity(raw_tokens.len());

        for tok in raw_tokens {
            let mut word = tok;
            // Clean stutter prefix: "c-can" -> "can", "o-open" -> "open", while preserving math "-5".
            if let Some((prefix, rest)) = tok.split_once('-') {
                if !prefix.is_empty()
                    && prefix.chars().all(|c| c.is_ascii_alphabetic())
                    && rest.to_lowercase().starts_with(&prefix.to_lowercase())
                {
                    word = rest;
                }
            }

            // Preserve standalone math symbols (+, -, *, /, =, %, ^) and paths/decimals.
            let clean_tok = if word
                .chars()
                .all(|c| matches!(c, '+' | '-' | '*' | '/' | '=' | '%' | '^'))
            {
                word
            } else {
                // Trim only surrounding sentence/quote punctuation, keeping internal dots/slashes.
                word.trim_matches(|c: char| {
                    matches!(
                        c,
                        ',' | ';' | ':' | '"' | '\'' | '(' | ')' | '[' | ']' | '?' | '!'
                    )
                })
                .trim_end_matches('.')
            };

            if clean_tok.is_empty() {
                continue;
            }

            if let Some(last) = deduplicated.last() {
                if clean_tok.eq_ignore_ascii_case(last)
                    && !clean_tok.chars().all(|c| c.is_ascii_digit())
                {
                    continue;
                }
            }

            deduplicated.push(clean_tok.to_string());
        }

        // Collapse adjacent 2-word and 3-word stutters (e.g. "set the set the volume")
        // while preserving numeric sequences (e.g. "10 20 10 20").
        for n in [3usize, 2usize] {
            let mut i = 0;
            let mut next = Vec::with_capacity(deduplicated.len());
            while i < deduplicated.len() {
                if i + 2 * n <= deduplicated.len() {
                    let a = &deduplicated[i..i + n];
                    let b = &deduplicated[i + n..i + 2 * n];
                    let all_digits = a
                        .iter()
                        .all(|t| t.chars().all(|c| c.is_ascii_digit() || c == '.'));
                    if !all_digits
                        && a.iter()
                            .zip(b.iter())
                            .all(|(x, y)| x.eq_ignore_ascii_case(y))
                    {
                        next.extend(a.iter().cloned());
                        i += 2 * n;
                        continue;
                    }
                }
                next.push(deduplicated[i].clone());
                i += 1;
            }
            deduplicated = next;
        }

        let cleaned = deduplicated.join(" ").trim().to_string();
        if cleaned.is_empty() {
            return String::new();
        }

        let lower = cleaned.to_lowercase();
        let stripped = lower.trim_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
        let noise_artifacts = [
            "mm-hmm",
            "mm hmm",
            "mhm",
            "huh",
            "uh huh",
            "uh-huh",
            "thank you",
            "thanks for watching",
            "subscribe",
            "opening day of",
            "silence",
        ];
        if noise_artifacts.contains(&stripped) {
            return String::new();
        }

        cleaned
    }
}

/// RAII temporary WAV file guard ensuring files are always cleaned up on early exit or panic.
struct TempWavGuard(PathBuf);

impl TempWavGuard {
    fn create(wav_bytes: &[u8]) -> Result<Self> {
        let path =
            std::env::temp_dir().join(format!("pico_stt_{}.wav", uuid::Uuid::new_v4().simple()));
        std::fs::write(&path, wav_bytes).map_err(|e| {
            PicoError::SpeechRecognition(format!("Failed to write temporary WAV file: {}", e))
        })?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempWavGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Loads any standard uncompressed PCM or float WAV file as 16 kHz mono f32 samples.
pub fn load_wav_mono_16k(wav_path: &Path) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(wav_path).map_err(|e| {
        PicoError::SpeechRecognition(format!("Failed opening WAV {}: {e}", wav_path.display()))
    })?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;
    let src_rate = spec.sample_rate.max(1);

    let raw_f32: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => reader.samples::<f32>().map_while(|s| s.ok()).collect(),
        (hound::SampleFormat::Int, 8) => reader
            .samples::<i8>()
            .map_while(|s| s.ok().map(|v| v as f32 / 128.0))
            .collect(),
        (hound::SampleFormat::Int, 16) => reader
            .samples::<i16>()
            .map_while(|s| s.ok().map(|v| v as f32 / 32768.0))
            .collect(),
        (hound::SampleFormat::Int, 24) => reader
            .samples::<i32>()
            .map_while(|s| s.ok().map(|v| v as f32 / 8_388_608.0))
            .collect(),
        (hound::SampleFormat::Int, 32) => reader
            .samples::<i32>()
            .map_while(|s| s.ok().map(|v| v as f32 / 2_147_483_648.0))
            .collect(),
        (fmt, bits) => {
            return Err(PicoError::SpeechRecognition(format!(
                "Unsupported WAV format: {:?} {}-bit",
                fmt, bits
            )))
        }
    };

    let mono: Vec<f32> = if channels == 1 {
        raw_f32
    } else {
        raw_f32
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    };

    if src_rate == 16_000 || mono.is_empty() {
        return Ok(mono);
    }

    Ok(resample_and_map_channels(&mono, src_rate, 1, 16_000, 1))
}

struct NativeAsrEngine {
    recognizer: OfflineRecognizer,
    backend_name: &'static str,
}

impl NativeAsrEngine {
    fn find_model_dir(prefixes: &[&str]) -> Option<PathBuf> {
        let mut roots = vec![
            PathBuf::from("models"),
            PathBuf::from("../models"),
            PathBuf::from("../../models"),
        ];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                roots.push(parent.join("models"));
            }
        }
        for root in roots {
            if !root.is_dir() {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&root) else {
                continue;
            };
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();
            for prefix in prefixes {
                for dir in &dirs {
                    if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
                        if name.to_lowercase().contains(prefix) {
                            return Some(dir.clone());
                        }
                    }
                }
            }
        }
        None
    }

    fn find_first_matching(dir: &Path, needle: &str) -> Option<String> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        files.into_iter().find_map(|p| {
            let name = p.file_name()?.to_str()?;
            if name.contains(needle) && name.ends_with(".onnx") {
                Some(p.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }

    fn num_threads() -> i32 {
        let cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        (cpus / 2).clamp(1, 4) as i32
    }

    fn load_parakeet() -> std::result::Result<Self, String> {
        let dir = Self::find_model_dir(&["parakeet", "nemo"])
            .ok_or_else(|| "Parakeet model directory not found under models/".to_string())?;
        let encoder = Self::find_first_matching(&dir, "encoder")
            .ok_or_else(|| format!("Parakeet encoder*.onnx missing in {}", dir.display()))?;
        let decoder = Self::find_first_matching(&dir, "decoder")
            .ok_or_else(|| format!("Parakeet decoder*.onnx missing in {}", dir.display()))?;
        let joiner = Self::find_first_matching(&dir, "joiner")
            .ok_or_else(|| format!("Parakeet joiner*.onnx missing in {}", dir.display()))?;
        let tokens_path = dir.join("tokens.txt");
        if !tokens_path.is_file() {
            return Err(format!("Parakeet tokens.txt missing in {}", dir.display()));
        }

        let cfg = OfflineRecognizerConfig {
            model_config: OfflineModelConfig {
                transducer: OfflineTransducerModelConfig {
                    encoder: Some(encoder),
                    decoder: Some(decoder),
                    joiner: Some(joiner),
                },
                tokens: Some(tokens_path.to_string_lossy().into_owned()),
                num_threads: Self::num_threads(),
                provider: Some("cpu".into()),
                model_type: Some("nemo_transducer".into()),
                ..Default::default()
            },
            decoding_method: Some("greedy_search".into()),
            ..Default::default()
        };

        let recognizer = OfflineRecognizer::create(&cfg).ok_or_else(|| {
            format!(
                "Failed to initialize Sherpa-ONNX Parakeet recognizer from {}",
                dir.display()
            )
        })?;
        info!(model_dir = %dir.display(), "Initialized native Parakeet-TDT-0.6B ASR");
        Ok(Self {
            recognizer,
            backend_name: "Parakeet-TDT-0.6B",
        })
    }

    fn load_moonshine() -> std::result::Result<Self, String> {
        let dir = Self::find_model_dir(&["moonshine"])
            .ok_or_else(|| "Moonshine model directory not found under models/".to_string())?;
        let preprocessor = Self::find_first_matching(&dir, "preprocess")
            .ok_or_else(|| format!("Moonshine preprocess*.onnx missing in {}", dir.display()))?;
        let encoder = Self::find_first_matching(&dir, "encode")
            .ok_or_else(|| format!("Moonshine encode*.onnx missing in {}", dir.display()))?;
        let uncached_decoder =
            Self::find_first_matching(&dir, "uncached_decode").ok_or_else(|| {
                format!(
                    "Moonshine uncached_decode*.onnx missing in {}",
                    dir.display()
                )
            })?;
        let cached_decoder = Self::find_first_matching(&dir, "cached_decode")
            .ok_or_else(|| format!("Moonshine cached_decode*.onnx missing in {}", dir.display()))?;
        let tokens_path = dir.join("tokens.txt");
        if !tokens_path.is_file() {
            return Err(format!("Moonshine tokens.txt missing in {}", dir.display()));
        }

        let cfg = OfflineRecognizerConfig {
            model_config: OfflineModelConfig {
                moonshine: OfflineMoonshineModelConfig {
                    preprocessor: Some(preprocessor),
                    encoder: Some(encoder),
                    uncached_decoder: Some(uncached_decoder),
                    cached_decoder: Some(cached_decoder),
                    ..Default::default()
                },
                tokens: Some(tokens_path.to_string_lossy().into_owned()),
                num_threads: Self::num_threads(),
                provider: Some("cpu".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        let recognizer = OfflineRecognizer::create(&cfg).ok_or_else(|| {
            format!(
                "Failed to initialize Sherpa-ONNX Moonshine recognizer from {}",
                dir.display()
            )
        })?;
        info!(model_dir = %dir.display(), "Initialized native Moonshine-Tiny-ONNX ASR");
        Ok(Self {
            recognizer,
            backend_name: "Moonshine-Tiny-ONNX",
        })
    }

    fn load_whisper_onnx() -> std::result::Result<Self, String> {
        let dir = Self::find_model_dir(&["whisper"])
            .ok_or_else(|| "Whisper ONNX model directory not found under models/".to_string())?;
        let encoder = Self::find_first_matching(&dir, "encoder")
            .ok_or_else(|| format!("Whisper encoder*.onnx missing in {}", dir.display()))?;
        let decoder = Self::find_first_matching(&dir, "decoder")
            .ok_or_else(|| format!("Whisper decoder*.onnx missing in {}", dir.display()))?;
        let tokens_path = dir.join("tokens.txt");
        if !tokens_path.is_file() {
            return Err(format!("Whisper tokens.txt missing in {}", dir.display()));
        }

        let cfg = OfflineRecognizerConfig {
            model_config: OfflineModelConfig {
                whisper: OfflineWhisperModelConfig {
                    encoder: Some(encoder),
                    decoder: Some(decoder),
                    language: Some("en".into()),
                    task: Some("transcribe".into()),
                    ..Default::default()
                },
                tokens: Some(tokens_path.to_string_lossy().into_owned()),
                num_threads: Self::num_threads(),
                provider: Some("cpu".into()),
                ..Default::default()
            },
            ..Default::default()
        };

        let recognizer = OfflineRecognizer::create(&cfg).ok_or_else(|| {
            format!(
                "Failed to initialize Sherpa-ONNX Whisper recognizer from {}",
                dir.display()
            )
        })?;
        info!(model_dir = %dir.display(), "Initialized native Whisper-ONNX ASR");
        Ok(Self {
            recognizer,
            backend_name: "Whisper-ONNX",
        })
    }

    fn probe_parakeet_files() -> std::result::Result<&'static str, String> {
        let dir = Self::find_model_dir(&["parakeet", "nemo"])
            .ok_or_else(|| "Parakeet model directory not found under models/".to_string())?;
        let _ = Self::find_first_matching(&dir, "encoder")
            .ok_or_else(|| format!("Parakeet encoder*.onnx missing in {}", dir.display()))?;
        let _ = Self::find_first_matching(&dir, "decoder")
            .ok_or_else(|| format!("Parakeet decoder*.onnx missing in {}", dir.display()))?;
        let _ = Self::find_first_matching(&dir, "joiner")
            .ok_or_else(|| format!("Parakeet joiner*.onnx missing in {}", dir.display()))?;
        if !dir.join("tokens.txt").is_file() {
            return Err(format!("Parakeet tokens.txt missing in {}", dir.display()));
        }
        Ok("Parakeet-TDT-0.6B")
    }

    fn probe_moonshine_files() -> std::result::Result<&'static str, String> {
        let dir = Self::find_model_dir(&["moonshine"])
            .ok_or_else(|| "Moonshine model directory not found under models/".to_string())?;
        let _ = Self::find_first_matching(&dir, "preprocess")
            .ok_or_else(|| format!("Moonshine preprocess*.onnx missing in {}", dir.display()))?;
        let _ = Self::find_first_matching(&dir, "encode")
            .ok_or_else(|| format!("Moonshine encode*.onnx missing in {}", dir.display()))?;
        let _ = Self::find_first_matching(&dir, "uncached_decode").ok_or_else(|| {
            format!(
                "Moonshine uncached_decode*.onnx missing in {}",
                dir.display()
            )
        })?;
        let _ = Self::find_first_matching(&dir, "cached_decode")
            .ok_or_else(|| format!("Moonshine cached_decode*.onnx missing in {}", dir.display()))?;
        if !dir.join("tokens.txt").is_file() {
            return Err(format!("Moonshine tokens.txt missing in {}", dir.display()));
        }
        Ok("Moonshine-Tiny-ONNX")
    }

    fn probe_whisper_files() -> std::result::Result<&'static str, String> {
        let dir = Self::find_model_dir(&["whisper"])
            .ok_or_else(|| "Whisper ONNX model directory not found under models/".to_string())?;
        let _ = Self::find_first_matching(&dir, "encoder")
            .ok_or_else(|| format!("Whisper encoder*.onnx missing in {}", dir.display()))?;
        let _ = Self::find_first_matching(&dir, "decoder")
            .ok_or_else(|| format!("Whisper decoder*.onnx missing in {}", dir.display()))?;
        if !dir.join("tokens.txt").is_file() {
            return Err(format!("Whisper tokens.txt missing in {}", dir.display()));
        }
        Ok("Whisper-ONNX")
    }

    fn probe_available(engine: &str) -> std::result::Result<&'static str, String> {
        match engine.to_lowercase().as_str() {
            "parakeet" | "tdt" => Self::probe_parakeet_files(),
            "moonshine" => Self::probe_moonshine_files(),
            "whisper" => Self::probe_whisper_files(),
            "auto" | "local" | "system" | "native_sapi" => {
                if Self::probe_parakeet_files().is_ok() {
                    return Ok("Parakeet-TDT-0.6B");
                }
                if Self::probe_moonshine_files().is_ok() {
                    return Ok("Moonshine-Tiny-ONNX");
                }
                if Self::probe_whisper_files().is_ok() {
                    return Ok("Whisper-ONNX");
                }
                Err(
                    "No local ONNX ASR model (parakeet, moonshine, or whisper) found under models/"
                        .into(),
                )
            }
            other => Err(format!("Unsupported native ASR engine '{other}'")),
        }
    }

    fn load_for_engine(engine: &str) -> std::result::Result<Self, String> {
        match engine.to_lowercase().as_str() {
            "parakeet" | "tdt" => Self::load_parakeet(),
            "moonshine" => Self::load_moonshine(),
            "whisper" => Self::load_whisper_onnx(),
            "auto" | "local" | "system" | "native_sapi" => {
                // Deterministic accuracy-first selection: prefer Parakeet-TDT-0.6B when present.
                if Self::find_model_dir(&["parakeet", "nemo"]).is_some() {
                    return Self::load_parakeet();
                }
                if Self::find_model_dir(&["moonshine"]).is_some() {
                    return Self::load_moonshine();
                }
                if Self::find_model_dir(&["whisper"]).is_some() {
                    return Self::load_whisper_onnx();
                }
                Err(
                    "No local ONNX ASR model (parakeet, moonshine, or whisper) found under models/"
                        .into(),
                )
            }
            other => Err(format!("Unsupported native ASR engine '{other}'")),
        }
    }

    fn transcribe_f32(&self, samples: &[f32]) -> String {
        if samples.is_empty() {
            return String::new();
        }
        let stream = self.recognizer.create_stream();
        stream.accept_waveform(16_000, samples);
        self.recognizer.decode(&stream);
        stream
            .get_result()
            .map(|r| r.text.trim().to_string())
            .unwrap_or_default()
    }
}

const DEFAULT_STT_IDLE_UNLOAD_MS: u64 = 120_000;

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Cross-platform native Rust Speech Recognition Engine supporting Sherpa-ONNX
/// (Parakeet-TDT, Moonshine, Whisper-ONNX), whisper.cpp CLI, and Mock mode.
///
/// Heavy ONNX weights are loaded lazily on demand and unloaded after idle TTL via
/// [`pico_stt::LazyModelLifecycle`] so background RSS remains bounded.
pub struct PlatformSpeechRecognizer {
    stt_engine: String,
    whisper_binary: Option<PathBuf>,
    whisper_model: Option<PathBuf>,
    engine: Arc<Mutex<Option<NativeAsrEngine>>>,
    lifecycle: Arc<pico_stt::LazyModelLifecycle>,
    idle_unload_ms: u64,
    reaper_running: Arc<AtomicBool>,
}

pub type WindowsSpeechRecognizer = PlatformSpeechRecognizer;

impl PlatformSpeechRecognizer {
    pub fn new(whisper_binary: Option<PathBuf>) -> Self {
        let whisper_model = Self::discover_whisper_model(None);
        Self {
            stt_engine: "whisper".into(),
            whisper_binary,
            whisper_model,
            engine: Arc::new(Mutex::new(None)),
            lifecycle: Arc::new(pico_stt::LazyModelLifecycle::new(
                DEFAULT_STT_IDLE_UNLOAD_MS,
            )),
            idle_unload_ms: DEFAULT_STT_IDLE_UNLOAD_MS,
            reaper_running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn from_config(config: &VoiceConfig) -> Self {
        let whisper_binary = config
            .whisper_binary
            .clone()
            .filter(|p| p.exists())
            .or_else(|| Self::discover_whisper_binary(&config.stt_engine));
        let whisper_model = Self::discover_whisper_model(config.whisper_model.as_deref());

        Self {
            stt_engine: config.stt_engine.clone(),
            whisper_binary,
            whisper_model,
            engine: Arc::new(Mutex::new(None)),
            lifecycle: Arc::new(pico_stt::LazyModelLifecycle::new(
                DEFAULT_STT_IDLE_UNLOAD_MS,
            )),
            idle_unload_ms: DEFAULT_STT_IDLE_UNLOAD_MS,
            reaper_running: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Configures a custom idle-unload TTL (in milliseconds) for lazy ASR model lifecycle.
    pub fn with_idle_unload_ms(mut self, idle_unload_ms: u64) -> Self {
        let effective = idle_unload_ms.max(1000);
        self.idle_unload_ms = effective;
        self.lifecycle = Arc::new(pico_stt::LazyModelLifecycle::new(effective));
        self
    }

    fn discover_whisper_binary(_engine: &str) -> Option<PathBuf> {
        if let Ok(env_bin) = std::env::var("PICO_WHISPER_BIN") {
            let p = PathBuf::from(env_bin);
            if p.exists() {
                return Some(p);
            }
        }
        let candidates = [
            "models/whisper/whisper-cli.exe",
            "models/whisper/whisper-cli",
            "whisper-cli.exe",
            "whisper-cli",
            "whisper.exe",
        ];
        for c in candidates {
            let p = PathBuf::from(c);
            if p.exists() {
                return Some(p);
            }
        }
        None
    }

    fn discover_whisper_model(explicit: Option<&Path>) -> Option<PathBuf> {
        if let Some(p) = explicit {
            if p.exists() {
                return Some(p.to_path_buf());
            }
        }
        if let Ok(env_model) = std::env::var("PICO_WHISPER_MODEL") {
            let p = PathBuf::from(env_model);
            if p.exists() {
                return Some(p);
            }
        }
        for name in [
            "models/whisper/ggml-base.en.bin",
            "models/whisper/ggml-small.en.bin",
            "models/whisper/ggml-tiny.en.bin",
        ] {
            let p = PathBuf::from(name);
            if p.exists() {
                return Some(p);
            }
        }
        if let Ok(entries) = std::fs::read_dir("models/whisper") {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("bin") {
                    return Some(p);
                }
            }
        }
        None
    }

    pub fn stt_engine(&self) -> &str {
        &self.stt_engine
    }

    /// Pre-loads the configured native ASR model in a background blocking task and starts
    /// the idle-TTL unloading monitor.
    pub fn prewarm(&self) {
        if self.stt_engine.eq_ignore_ascii_case("mock") {
            return;
        }
        let engine_name = self.stt_engine.clone();
        let engine_arc = Arc::clone(&self.engine);
        let lifecycle = Arc::clone(&self.lifecycle);
        let reaper_running = Arc::clone(&self.reaper_running);
        let idle_unload_ms = self.idle_unload_ms;
        tokio::task::spawn_blocking(move || {
            let Ok(mut guard) = engine_arc.lock() else {
                return;
            };
            if guard.is_none() {
                if let Ok(eng) = NativeAsrEngine::load_for_engine(&engine_name) {
                    *guard = Some(eng);
                    lifecycle.mark_used(now_epoch_ms());
                }
            }
        });
        Self::spawn_idle_reaper_if_needed(
            Arc::clone(&self.engine),
            Arc::clone(&self.lifecycle),
            reaper_running,
            idle_unload_ms,
        );
    }

    pub fn is_model_loaded(&self) -> bool {
        self.lifecycle.is_loaded() || self.engine.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Unloads heavy in-memory ASR model weights if the idle TTL has elapsed at `now_ms`.
    pub fn unload_if_idle(&self, now_ms: u64) -> bool {
        if self.lifecycle.maybe_unload_idle(now_ms) {
            if let Ok(mut guard) = self.engine.lock() {
                if guard.take().is_some() {
                    info!(engine = %self.stt_engine, "Unloaded idle ASR model to reclaim memory");
                }
            }
            return true;
        }
        false
    }

    /// Immediately drops any loaded ASR model weights from memory.
    pub fn unload_model(&self) {
        if let Ok(mut guard) = self.engine.lock() {
            *guard = None;
        }
        let _ = self.lifecycle.maybe_unload_idle(u64::MAX);
    }

    fn spawn_idle_reaper_if_needed(
        engine_arc: Arc<Mutex<Option<NativeAsrEngine>>>,
        lifecycle: Arc<pico_stt::LazyModelLifecycle>,
        reaper_running: Arc<AtomicBool>,
        idle_unload_ms: u64,
    ) {
        if reaper_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            reaper_running.store(false, Ordering::Release);
            return;
        };
        let poll_ms = (idle_unload_ms / 2).clamp(250, 15_000);
        handle.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(poll_ms)).await;
                if !lifecycle.is_loaded() {
                    break;
                }
                if lifecycle.maybe_unload_idle(now_epoch_ms()) {
                    if let Ok(mut guard) = engine_arc.lock() {
                        if guard.take().is_some() {
                            info!("Unloaded idle ASR model after TTL expiry");
                        }
                    }
                    break;
                }
            }
            reaper_running.store(false, Ordering::Release);
        });
    }

    pub fn active_backend_name(&self) -> String {
        if self.stt_engine.eq_ignore_ascii_case("mock") {
            return "Mock".into();
        }
        if let Ok(guard) = self.engine.lock() {
            if let Some(ref eng) = *guard {
                return eng.backend_name.to_string();
            }
        }
        self.stt_engine.clone()
    }

    pub fn whisper_binary(&self) -> Option<&Path> {
        self.whisper_binary.as_deref()
    }

    /// Verifies that the configured STT backend files/binaries are available without eagerly
    /// loading multi-hundred-megabyte ONNX weights into RAM.
    pub fn health_check(&self) -> Result<()> {
        if self.stt_engine.eq_ignore_ascii_case("mock") {
            return Ok(());
        }

        let whisper_cli_ready = self
            .whisper_binary
            .as_ref()
            .is_some_and(|binary| binary.is_file())
            && self.whisper_model.as_ref().is_some_and(|model| {
                std::fs::metadata(model)
                    .map(|metadata| metadata.is_file() && metadata.len() > 1024 * 1024)
                    .unwrap_or(false)
            });
        if self.stt_engine.eq_ignore_ascii_case("whisper") && whisper_cli_ready {
            return Ok(());
        }

        if self.engine.lock().is_ok_and(|g| g.is_some()) {
            return Ok(());
        }
        match NativeAsrEngine::probe_available(&self.stt_engine) {
            Ok(_) => Ok(()),
            Err(_)
                if whisper_cli_ready
                    && !self.stt_engine.eq_ignore_ascii_case("parakeet")
                    && !self.stt_engine.eq_ignore_ascii_case("moonshine") =>
            {
                Ok(())
            }
            Err(err) => Err(PicoError::SpeechRecognition(err)),
        }
    }

    /// Converts 16kHz mono PCM i16 samples to a standard WAV byte buffer in-memory.
    pub fn samples_to_wav_bytes(samples: &[i16]) -> Result<Vec<u8>> {
        let mut buffer = Cursor::new(Vec::with_capacity(samples.len() * 2 + 44));
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };

        let mut writer = hound::WavWriter::new(&mut buffer, spec).map_err(|e| {
            PicoError::SpeechRecognition(format!("Failed to create WAV writer: {}", e))
        })?;

        for &sample in samples {
            writer.write_sample(sample).map_err(|e| {
                PicoError::SpeechRecognition(format!("Failed to write audio sample: {}", e))
            })?;
        }

        writer.finalize().map_err(|e| {
            PicoError::SpeechRecognition(format!("Failed to finalize WAV header: {}", e))
        })?;

        Ok(buffer.into_inner())
    }

    fn transcribe_whisper_cli(
        binary: &Path,
        model: Option<&Path>,
        wav_path: &Path,
    ) -> std::result::Result<String, String> {
        let mut cmd = Command::new(binary);
        if let Some(m) = model {
            cmd.args(["-m", m.to_str().unwrap_or("")]);
        }
        cmd.args(["-f", wav_path.to_str().unwrap_or(""), "-nt"]);
        let output = cmd
            .output()
            .map_err(|e| format!("Failed invoking whisper CLI {}: {}", binary.display(), e))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(format!("whisper CLI exited {}: {}", output.status, err));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    /// Transcribes a WAV file on disk using the active native recognizer.
    pub async fn transcribe_wav_file(&self, wav_path: &Path) -> Result<String> {
        let path = wav_path.to_path_buf();
        let f32_samples = tokio::task::spawn_blocking(move || load_wav_mono_16k(&path))
            .await
            .map_err(|e| PicoError::SpeechRecognition(format!("WAV load task panicked: {e}")))??;
        let i16_samples: Vec<i16> = f32_samples
            .iter()
            .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
            .collect();
        self.transcribe(&i16_samples).await
    }
}

#[async_trait]
impl SpeechRecognizer for PlatformSpeechRecognizer {
    async fn transcribe(&self, pcm_samples: &[i16]) -> Result<String> {
        if pcm_samples.is_empty() {
            return Ok(String::new());
        }

        if self.stt_engine.eq_ignore_ascii_case("mock") {
            return Ok(String::new());
        }

        let whisper_opt = self.whisper_binary.clone();
        let whisper_model = self.whisper_model.clone();
        let engine_name = self.stt_engine.clone();
        let engine_arc = Arc::clone(&self.engine);
        let lifecycle = Arc::clone(&self.lifecycle);
        let reaper_running = Arc::clone(&self.reaper_running);
        let idle_unload_ms = self.idle_unload_ms;
        let pcm_owned = pcm_samples.to_vec();

        let raw_result = tokio::task::spawn_blocking(move || -> Result<String> {
            let mut errors: Vec<String> = Vec::new();

            // 1. If user explicitly requested whisper and provided whisper-cli binary, use it first.
            if engine_name.eq_ignore_ascii_case("whisper") {
                if let Some(ref binary) = whisper_opt {
                    if binary.exists() {
                        let wav_bytes = Self::samples_to_wav_bytes(&pcm_owned)?;
                        let temp_wav = TempWavGuard::create(&wav_bytes)?;
                        match Self::transcribe_whisper_cli(
                            binary,
                            whisper_model.as_deref(),
                            temp_wav.path(),
                        ) {
                            Ok(t) => return Ok(t),
                            Err(e) => errors.push(e),
                        }
                    } else {
                        errors.push(format!(
                            "Configured whisper binary missing: {}",
                            binary.display()
                        ));
                    }
                }
            }

            // 2. Native in-process Sherpa-ONNX inference (Parakeet-TDT, Moonshine, or Whisper-ONNX).
            {
                let mut guard = engine_arc
                    .lock()
                    .map_err(|_| PicoError::SpeechRecognition("ASR engine lock poisoned".into()))?;
                if guard.is_none() {
                    match NativeAsrEngine::load_for_engine(&engine_name) {
                        Ok(eng) => *guard = Some(eng),
                        Err(e) => errors.push(e),
                    }
                }
                if let Some(ref eng) = *guard {
                    lifecycle.mark_used(now_epoch_ms());
                    let f32_samples: Vec<f32> =
                        pcm_owned.iter().map(|&s| s as f32 / 32768.0).collect();
                    debug!(
                        backend = eng.backend_name,
                        samples = f32_samples.len(),
                        "Running native ASR inference"
                    );
                    return Ok(eng.transcribe_f32(&f32_samples));
                }
            }

            // 3. Fallback to whisper-cli in auto mode if ONNX models are absent.
            if !engine_name.eq_ignore_ascii_case("whisper")
                && !engine_name.eq_ignore_ascii_case("parakeet")
                && !engine_name.eq_ignore_ascii_case("moonshine")
            {
                if let Some(ref binary) = whisper_opt {
                    if binary.exists() {
                        let wav_bytes = Self::samples_to_wav_bytes(&pcm_owned)?;
                        let temp_wav = TempWavGuard::create(&wav_bytes)?;
                        match Self::transcribe_whisper_cli(
                            binary,
                            whisper_model.as_deref(),
                            temp_wav.path(),
                        ) {
                            Ok(t) => return Ok(t),
                            Err(e) => errors.push(e),
                        }
                    }
                }
            }

            Err(PicoError::SpeechRecognition(format!(
                "No working speech-to-text backend succeeded for engine '{}': {}",
                engine_name,
                errors.join(" | ")
            )))
        })
        .await
        .map_err(|e| PicoError::SpeechRecognition(format!("STT task panicked: {}", e)))??;

        if self.lifecycle.is_loaded() {
            Self::spawn_idle_reaper_if_needed(
                Arc::clone(&self.engine),
                Arc::clone(&self.lifecycle),
                reaper_running,
                idle_unload_ms,
            );
        }

        Ok(SpeechNormalizer::normalize(&raw_result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_stt_backend_health_check_succeeds_without_external_process() {
        let config = VoiceConfig {
            stt_engine: "mock".into(),
            ..VoiceConfig::default()
        };
        let recognizer = PlatformSpeechRecognizer::from_config(&config);
        assert!(recognizer.health_check().is_ok());
    }

    #[test]
    fn test_wav_conversion() {
        let samples = vec![0i16; 1600]; // 100ms silence
        let wav = PlatformSpeechRecognizer::samples_to_wav_bytes(&samples).unwrap();
        assert!(wav.starts_with(b"RIFF"));
        assert!(wav.len() > 3200);
    }

    #[test]
    fn test_load_wav_mono_16k_roundtrip_and_stereo_resample() {
        let tmp = tempfile::tempdir().unwrap();
        let wav_path = tmp.path().join("stereo_48k.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&wav_path, spec).unwrap();
        for i in 0..4_800 {
            let val =
                ((i as f32 * 440.0 * 2.0 * std::f32::consts::PI / 48_000.0).sin() * 12000.0) as i16;
            writer.write_sample(val).unwrap();
            writer.write_sample(val).unwrap();
        }
        writer.finalize().unwrap();

        let mono_16k = load_wav_mono_16k(&wav_path).unwrap();
        assert!(
            (1_550..=1_650).contains(&mono_16k.len()),
            "expected ~1600 samples at 16kHz, got {}",
            mono_16k.len()
        );
    }

    #[test]
    fn test_speech_normalizer_stutter_and_fillers() {
        let dirty = "c-can you o-open chrome chrome please";
        let cleaned = SpeechNormalizer::normalize(dirty);
        assert_eq!(cleaned, "can you open chrome please");

        let stutter = "p-pico w-what time is it it";
        let cleaned_stutter = SpeechNormalizer::normalize(stutter);
        assert_eq!(cleaned_stutter, "pico what time is it");

        let multi_word = "set the set the volume to 50";
        assert_eq!(
            SpeechNormalizer::normalize(multi_word),
            "set the volume to 50"
        );

        let three_word = "can you please can you please open notepad";
        assert_eq!(
            SpeechNormalizer::normalize(three_word),
            "can you please open notepad"
        );

        let numeric_seq = "10 20 10 20";
        assert_eq!(SpeechNormalizer::normalize(numeric_seq), "10 20 10 20");

        let fillers = "like um can you err calculate 25 plus 10";
        let cleaned_fillers = SpeechNormalizer::normalize(fillers);
        assert_eq!(cleaned_fillers, "can you calculate 25 plus 10");
    }

    #[test]
    fn test_speech_normalizer_preserves_meaningful_like_math_and_paths() {
        assert_eq!(
            SpeechNormalizer::normalize("open something like notepad."),
            "open something like notepad"
        );
        assert_eq!(
            SpeechNormalizer::normalize("calculate 3.14 * 2 + 5?"),
            "calculate 3.14 * 2 + 5"
        );
        assert_eq!(
            SpeechNormalizer::normalize("ping network host 8.8.8.8!"),
            "ping network host 8.8.8.8"
        );
        assert_eq!(
            SpeechNormalizer::normalize("read /etc/hosts please."),
            "read /etc/hosts please"
        );
    }

    #[test]
    fn test_speech_normalizer_trailing_punctuation() {
        let dirty = "open browser.";
        let cleaned = SpeechNormalizer::normalize(dirty);
        assert_eq!(cleaned, "open browser");

        let dirty2 = "check cpu usage, please!";
        let cleaned2 = SpeechNormalizer::normalize(dirty2);
        assert_eq!(cleaned2, "check cpu usage please");
    }

    #[tokio::test]
    async fn test_mock_stt_returns_clean_empty_and_missing_backend_errors() {
        let mock = PlatformSpeechRecognizer::from_config(&VoiceConfig {
            stt_engine: "mock".into(),
            ..VoiceConfig::default()
        });
        assert!(mock.transcribe(&[1000i16; 1600]).await.unwrap().is_empty());

        let broken = PlatformSpeechRecognizer {
            stt_engine: "whisper".into(),
            whisper_binary: Some(PathBuf::from("nonexistent_whisper_bin_xyz")),
            whisper_model: None,
            engine: Arc::new(Mutex::new(None)),
            lifecycle: Arc::new(pico_stt::LazyModelLifecycle::new(5_000)),
            idle_unload_ms: 5_000,
            reaper_running: Arc::new(AtomicBool::new(false)),
        };
        let err = broken.transcribe(&[1000i16; 1600]).await;
        assert!(err.is_err());
    }

    #[test]
    fn stt_lazy_lifecycle_starts_unloaded_and_unloads_on_idle_ttl() {
        let cfg = VoiceConfig {
            stt_engine: "auto".into(),
            ..VoiceConfig::default()
        };
        let rec = PlatformSpeechRecognizer::from_config(&cfg).with_idle_unload_ms(5_000);
        // Startup and health check must NOT load ONNX weights into memory.
        assert!(!rec.is_model_loaded());
        let _ = rec.health_check();
        assert!(!rec.is_model_loaded());

        // Simulate model activation and verify idle TTL unloading.
        rec.lifecycle.mark_used(1_000);
        assert!(rec.is_model_loaded());
        assert!(!rec.unload_if_idle(4_000));
        assert!(rec.is_model_loaded());
        assert!(rec.unload_if_idle(6_500));
        assert!(!rec.is_model_loaded());
    }
}
