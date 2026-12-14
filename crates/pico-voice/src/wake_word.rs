//! Local, streaming neural keyword spotting over Pico's 16 kHz microphone path.
//!
//! Uses `sherpa-onnx` streaming Zipformer KWS and pure-Rust SentencePiece BPE
//! tokenization on a dedicated worker thread, with zero Python dependencies.

use bzip2::read::BzDecoder;
use pico_core::config::WakeWordConfig;
use pico_core::error::{PicoError, Result};
use sentencepiece_rust::SentencePieceProcessor;
use sha2::{Digest, Sha256};
use sherpa_onnx::{KeywordSpotter as SherpaKeywordSpotter, KeywordSpotterConfig};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tar::{Archive, EntryType};
use uuid::Uuid;

pub const MODEL_ID: &str = "sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01";
pub const MODEL_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2";

const MAX_ARCHIVE_BYTES: usize = 32 * 1024 * 1024;
const MAX_MODEL_BYTES: usize = 20 * 1024 * 1024;
const MAX_ARCHIVE_EXPANDED_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MEMBER_BYTES: u64 = 15 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 256;
const MAX_PCM_SAMPLES: usize = 8_192;
const PCM_QUEUE_CAPACITY: usize = 64;
const SAMPLE_RATE: i32 = 16_000;
const COOLDOWN: Duration = Duration::from_millis(1_100);

const REQUIRED_FILES: &[(&str, u64)] = &[
    ("tokens.txt", 2048),
    ("bpe.model", 16 * 1024),
    (
        "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
        100 * 1024,
    ),
    (
        "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
        100 * 1024,
    ),
    (
        "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
        80 * 1024,
    ),
];

/// A confirmed keyword event. The score is retained for IPC compatibility and is a
/// binary match marker (1.0), not a confidence or calibrated probability.
#[derive(Debug, Clone, PartialEq)]
pub struct WakeWordMatch {
    pub phrase: String,
    pub score: f32,
}

enum WorkerEvent {
    Match(String),
    Error(String),
}

/// Stateful streaming detector. Forwards bounded PCM frames to a dedicated local
/// Sherpa-ONNX worker thread and never blocks the microphone-processing task.
pub struct WakeWordSpotter {
    pcm_tx: Option<SyncSender<Vec<i16>>>,
    event_rx: Receiver<WorkerEvent>,
    worker_thread: Option<JoinHandle<()>>,
    phrase: String,
    alive: Arc<AtomicBool>,
    dropped_frames: Arc<AtomicU64>,
    last_error: Option<String>,
}

impl WakeWordSpotter {
    /// Starts the local neural spotter, downloading and verifying the pinned model on first use.
    pub fn load(config: &WakeWordConfig) -> Result<Self> {
        config.validate()?;
        let phrase = safe_phrase(&config.phrase)?;
        let model_dir = resolve_model_path(&config.model_path);
        let model_files = prepare_model(&model_dir, download_archive)?;
        let keyword_line = encode_keywords_line(
            &model_files["bpe.model"],
            &model_files["tokens.txt"],
            &phrase,
        )?;
        let keyword_file = write_keywords_file(&model_dir, &phrase, &keyword_line)?;

        let mut kws_cfg = KeywordSpotterConfig::default();
        kws_cfg.feat_config.sample_rate = SAMPLE_RATE;
        kws_cfg.feat_config.feature_dim = 80;
        kws_cfg.model_config.transducer.encoder = Some(
            model_files["encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"]
                .to_string_lossy()
                .into_owned(),
        );
        kws_cfg.model_config.transducer.decoder = Some(
            model_files["decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"]
                .to_string_lossy()
                .into_owned(),
        );
        kws_cfg.model_config.transducer.joiner = Some(
            model_files["joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx"]
                .to_string_lossy()
                .into_owned(),
        );
        kws_cfg.model_config.tokens =
            Some(model_files["tokens.txt"].to_string_lossy().into_owned());
        kws_cfg.model_config.num_threads = 1;
        kws_cfg.model_config.provider = Some("cpu".into());
        kws_cfg.keywords_score = 1.5;
        kws_cfg.keywords_threshold = config.threshold;
        kws_cfg.keywords_file = Some(keyword_file.to_string_lossy().into_owned());

        let spotter = SherpaKeywordSpotter::create(&kws_cfg).ok_or_else(|| {
            PicoError::Audio("Failed to initialize Sherpa-ONNX KeywordSpotter.".into())
        })?;

        let (pcm_tx, pcm_rx) = mpsc::sync_channel::<Vec<i16>>(PCM_QUEUE_CAPACITY);
        let (event_tx, event_rx) = mpsc::sync_channel::<WorkerEvent>(16);
        let alive = Arc::new(AtomicBool::new(true));
        let worker_alive = Arc::clone(&alive);
        let dropped_frames = Arc::new(AtomicU64::new(0));

        let worker_thread = thread::Builder::new()
            .name("pico-wake-worker".into())
            .spawn(move || {
                run_worker(spotter, pcm_rx, event_tx, worker_alive);
            })
            .map_err(|error| {
                PicoError::Audio(format!("Could not start wake-word worker thread: {error}"))
            })?;

        Ok(Self {
            pcm_tx: Some(pcm_tx),
            event_rx,
            worker_thread: Some(worker_thread),
            phrase,
            alive,
            dropped_frames,
            last_error: None,
        })
    }

    /// Queues audio without blocking. A full queue drops the newest frame and
    /// increments `dropped_frames` rather than accumulating unbounded latency.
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
        if let Some(ref tx) = self.pcm_tx {
            match tx.try_send(samples.to_vec()) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    let count = self.dropped_frames.fetch_add(1, Ordering::Relaxed) + 1;
                    if count == 1 || count.is_multiple_of(50) {
                        tracing::warn!(
                            dropped_frames = count,
                            "Wake-word PCM queue full; dropped frame"
                        );
                    }
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.alive.store(false, Ordering::Release);
                    self.last_error = Some("Wake-word worker channel disconnected.".into());
                    return None;
                }
            }
        }

        match self.event_rx.try_recv() {
            Ok(WorkerEvent::Match(_keyword)) => Some(WakeWordMatch {
                phrase: self.phrase.clone(),
                score: 1.0,
            }),
            Ok(WorkerEvent::Error(message)) => {
                self.alive.store(false, Ordering::Release);
                self.last_error = Some(message.clone());
                tracing::error!(error = %message, "Wake-word worker stopped");
                None
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.alive.store(false, Ordering::Release);
                if self.last_error.is_none() {
                    self.last_error = Some("Wake-word worker exited unexpectedly.".into());
                }
                None
            }
        }
    }

    pub fn phrase(&self) -> &str {
        &self.phrase
    }

    pub fn is_healthy(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames.load(Ordering::Relaxed)
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn model_path(config: &WakeWordConfig) -> PathBuf {
        resolve_model_path(&config.model_path)
    }
}

impl Drop for WakeWordSpotter {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        self.pcm_tx.take();
        if let Some(handle) = self.worker_thread.take() {
            let _ = handle.join();
        }
    }
}

fn run_worker(
    spotter: SherpaKeywordSpotter,
    pcm_rx: Receiver<Vec<i16>>,
    event_tx: SyncSender<WorkerEvent>,
    alive: Arc<AtomicBool>,
) {
    let stream = spotter.create_stream();
    let mut last_trigger: Option<Instant> = None;

    while let Ok(samples) = pcm_rx.recv() {
        if samples.is_empty() || samples.len() > MAX_PCM_SAMPLES {
            continue;
        }
        let float_samples: Vec<f32> = samples.iter().map(|&s| s as f32 / 32768.0).collect();
        stream.accept_waveform(SAMPLE_RATE, &float_samples);
        while spotter.is_ready(&stream) {
            spotter.decode(&stream);
        }
        if let Some(result) = spotter.get_result(&stream) {
            let keyword = result.keyword.trim().to_string();
            if !keyword.is_empty() {
                spotter.reset(&stream);
                let now = Instant::now();
                let cooled_down = last_trigger
                    .map(|prev| now.duration_since(prev) >= COOLDOWN)
                    .unwrap_or(true);
                if cooled_down {
                    last_trigger = Some(now);
                    if event_tx.try_send(WorkerEvent::Match(keyword)).is_err() {
                        tracing::warn!("Wake-word event queue is full; dropping duplicate event");
                    }
                }
            }
        }
    }

    alive.store(false, Ordering::Release);
    let _ = event_tx.try_send(WorkerEvent::Error("Wake-word worker exited.".into()));
}

/// Validates and normalizes an English wake phrase for the bundled GigaSpeech BPE vocabulary.
pub fn safe_phrase(value: &str) -> Result<String> {
    let phrase = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if phrase.is_empty() || phrase.len() > 64 {
        return Err(PicoError::Config(
            "Wake phrase must contain 1-64 characters.".into(),
        ));
    }
    if !phrase.is_ascii()
        || !phrase
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        || phrase
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || " '-".contains(c)))
    {
        return Err(PicoError::Config(
            "The bundled wake model supports English letters, digits, spaces and apostrophes."
                .into(),
        ));
    }
    if phrase.split_whitespace().count() > 5 {
        return Err(PicoError::Config(
            "Use a wake phrase of at most five words.".into(),
        ));
    }
    Ok(phrase)
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(|e| {
        PicoError::Audio(format!(
            "Failed to open {} for hashing: {e}",
            path.display()
        ))
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| {
            PicoError::Audio(format!(
                "Failed reading {} for hashing: {e}",
                path.display()
            ))
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn download_archive() -> Result<Vec<u8>> {
    let url = MODEL_URL.to_string();
    let handle = thread::Builder::new()
        .name("pico-wake-download".into())
        .spawn(move || -> Result<Vec<u8>> {
            let client = reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(40))
                .redirect(reqwest::redirect::Policy::custom(|attempt| {
                    if attempt.previous().len() >= 5 {
                        attempt.error("Too many redirects during model download.")
                    } else if attempt.url().scheme() != "https" {
                        attempt.error("Model download did not remain on HTTPS.")
                    } else {
                        attempt.follow()
                    }
                }))
                .user_agent("Pico-WakeWord/1.0")
                .build()
                .map_err(|e| PicoError::Audio(format!("HTTP client init failed: {e}")))?;

            let mut resp = client
                .get(&url)
                .header(reqwest::header::ACCEPT, "application/octet-stream")
                .send()
                .map_err(|e| PicoError::Audio(format!("Failed downloading wake model: {e}")))?;

            if !resp.status().is_success() {
                return Err(PicoError::Audio(format!(
                    "Wake model download failed with HTTP {}",
                    resp.status()
                )));
            }
            if resp.url().scheme() != "https" {
                return Err(PicoError::Audio(
                    "Model download did not remain on HTTPS.".into(),
                ));
            }
            if let Some(len) = resp.content_length() {
                if len > MAX_ARCHIVE_BYTES as u64 {
                    return Err(PicoError::Audio(
                        "Upstream model archive exceeds the 32 MiB safety limit.".into(),
                    ));
                }
            }

            let mut buf = Vec::new();
            let mut chunk = [0u8; 64 * 1024];
            loop {
                let n = resp.read(&mut chunk).map_err(|e| {
                    PicoError::Audio(format!("Error reading wake model stream: {e}"))
                })?;
                if n == 0 {
                    break;
                }
                if buf.len() + n > MAX_ARCHIVE_BYTES {
                    return Err(PicoError::Audio(
                        "Upstream model archive exceeded the 32 MiB safety limit.".into(),
                    ));
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Ok(buf)
        })
        .map_err(|e| PicoError::Audio(format!("Could not spawn download thread: {e}")))?;

    handle
        .join()
        .map_err(|_| PicoError::Audio("Wake model download thread panicked.".into()))?
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn prepare_model<F>(model_dir: &Path, fetch_archive: F) -> Result<BTreeMap<String, PathBuf>>
where
    F: FnOnce() -> Result<Vec<u8>>,
{
    let mut existing = BTreeMap::new();
    for &(name, _) in REQUIRED_FILES {
        existing.insert(name.to_string(), model_dir.join(name));
    }

    let all_present_and_sized = REQUIRED_FILES.iter().all(|&(name, min_size)| {
        let p = &existing[name];
        p.is_file()
            && fs::metadata(p)
                .map(|m| m.len() >= min_size)
                .unwrap_or(false)
    });

    if all_present_and_sized {
        let marker = model_dir.join(".pico-model");
        let raw_marker = fs::read_to_string(&marker).map_err(|_| {
            PicoError::Audio("Cached wake model is missing its integrity marker.".into())
        })?;
        let lines: Vec<&str> = raw_marker.lines().collect();
        if lines.len() != 2 + REQUIRED_FILES.len() || lines[0] != MODEL_ID || !is_hex64(lines[1]) {
            return Err(PicoError::Audio(
                "Cached wake model failed its integrity manifest check.".into(),
            ));
        }
        let mut sorted_names: Vec<&str> = REQUIRED_FILES.iter().map(|&(n, _)| n).collect();
        sorted_names.sort_unstable();
        for (idx, name) in sorted_names.iter().enumerate() {
            let expected = format!("{name} {}", sha256_file(&existing[*name])?);
            if lines[idx + 2] != expected {
                return Err(PicoError::Audio(format!(
                    "Cached wake model file failed its SHA-256 check: {name}"
                )));
            }
        }
        return Ok(existing);
    }

    if model_dir.exists() {
        let is_empty_dir = model_dir.is_dir()
            && fs::read_dir(model_dir)
                .map(|mut it| it.next().is_none())
                .unwrap_or(false);
        if !is_empty_dir {
            return Err(PicoError::Audio(format!(
                "Model directory contains unverified files and was left untouched: {}",
                model_dir.display()
            )));
        }
        fs::remove_dir(model_dir).map_err(|e| {
            PicoError::Audio(format!(
                "Failed removing empty model dir {}: {e}",
                model_dir.display()
            ))
        })?;
    }

    let parent = model_dir.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| {
        PicoError::Audio(format!(
            "Failed creating model parent dir {}: {e}",
            parent.display()
        ))
    })?;

    let archive_bytes = fetch_archive()?;
    let staging = parent.join(format!(".pico-kws-stage-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&staging).map_err(|e| {
        PicoError::Audio(format!(
            "Failed creating staging dir {}: {e}",
            staging.display()
        ))
    })?;

    let result = (|| -> Result<()> {
        let required_map: BTreeMap<&str, u64> = REQUIRED_FILES.iter().copied().collect();
        let mut found: HashSet<String> = HashSet::new();
        let mut total_written: u64 = 0;
        let mut declared_total: u64 = 0;
        let mut member_count: usize = 0;

        let decoder = BzDecoder::new(Cursor::new(&archive_bytes));
        let mut archive = Archive::new(decoder);
        let entries = archive
            .entries()
            .map_err(|e| PicoError::Audio(format!("Invalid model archive: {e}")))?;

        for entry_res in entries {
            let mut entry = entry_res
                .map_err(|e| PicoError::Audio(format!("Corrupt model archive entry: {e}")))?;
            member_count += 1;
            if member_count > MAX_ARCHIVE_ENTRIES {
                return Err(PicoError::Audio(
                    "Model archive contains too many entries.".into(),
                ));
            }
            let size = entry.header().size().map_err(|e| {
                PicoError::Audio(format!("Invalid entry size in model archive: {e}"))
            })?;
            if size > MAX_MEMBER_BYTES {
                return Err(PicoError::Audio(
                    "Model archive contains an oversized entry.".into(),
                ));
            }
            declared_total = declared_total.saturating_add(size);
            if declared_total > MAX_ARCHIVE_EXPANDED_BYTES {
                return Err(PicoError::Audio(
                    "Model archive declares an oversized expanded payload.".into(),
                ));
            }

            let entry_type = entry.header().entry_type();
            if matches!(
                entry_type,
                EntryType::Symlink
                    | EntryType::Link
                    | EntryType::Char
                    | EntryType::Block
                    | EntryType::Fifo
            ) {
                return Err(PicoError::Audio(
                    "Model archive contains a non-regular filesystem entry.".into(),
                ));
            }

            let path = entry
                .path()
                .map_err(|e| PicoError::Audio(format!("Invalid path in model archive: {e}")))?
                .into_owned();
            if path.is_absolute()
                || path
                    .components()
                    .any(|c| matches!(c, Component::ParentDir | Component::RootDir))
            {
                return Err(PicoError::Audio(
                    "Model archive contains an unsafe path.".into(),
                ));
            }

            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(&min_size) = required_map.get(name) else {
                continue;
            };

            let expected_rel = format!("{MODEL_ID}/{name}");
            let path_norm = path.to_string_lossy().replace('\\', "/");
            if path_norm != expected_rel || entry_type != EntryType::Regular {
                return Err(PicoError::Audio(
                    "Model archive layout does not match the pinned model.".into(),
                ));
            }
            if found.contains(name) {
                return Err(PicoError::Audio(
                    "Model archive contains a duplicate model file.".into(),
                ));
            }

            let target = staging.join(name);
            let mut out = File::create_new(&target).map_err(|e| {
                PicoError::Audio(format!("Failed creating staged file {name}: {e}"))
            })?;
            let mut written: u64 = 0;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = entry
                    .read(&mut buf)
                    .map_err(|e| PicoError::Audio(format!("Failed extracting {name}: {e}")))?;
                if n == 0 {
                    break;
                }
                written += n as u64;
                if written > size || written > MAX_MEMBER_BYTES {
                    return Err(PicoError::Audio(format!(
                        "Invalid size while extracting {name}."
                    )));
                }
                out.write_all(&buf[..n])
                    .map_err(|e| PicoError::Audio(format!("Failed writing {name}: {e}")))?;
            }
            if written != size || written < min_size {
                return Err(PicoError::Audio(format!(
                    "Model file failed its size check: {name}"
                )));
            }
            total_written += written;
            if total_written > MAX_MODEL_BYTES as u64 {
                return Err(PicoError::Audio(
                    "Extracted model exceeds the 20 MiB safety limit.".into(),
                ));
            }
            found.insert(name.to_string());
        }

        let mut missing: Vec<&str> = REQUIRED_FILES
            .iter()
            .map(|&(n, _)| n)
            .filter(|n| !found.contains(*n))
            .collect();
        missing.sort_unstable();
        if !missing.is_empty() {
            return Err(PicoError::Audio(format!(
                "Model archive is missing required files: {}",
                missing.join(", ")
            )));
        }

        let mut manifest_lines = vec![MODEL_ID.to_string(), sha256_bytes(&archive_bytes)];
        let mut sorted_names: Vec<&str> = REQUIRED_FILES.iter().map(|&(n, _)| n).collect();
        sorted_names.sort_unstable();
        for name in sorted_names {
            manifest_lines.push(format!("{name} {}", sha256_file(&staging.join(name))?));
        }
        fs::write(
            staging.join(".pico-model"),
            format!("{}\n", manifest_lines.join("\n")),
        )
        .map_err(|e| PicoError::Audio(format!("Failed writing model integrity marker: {e}")))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&staging, fs::Permissions::from_mode(0o700));
            if let Ok(entries) = fs::read_dir(&staging) {
                for entry in entries.flatten() {
                    let _ = fs::set_permissions(entry.path(), fs::Permissions::from_mode(0o600));
                }
            }
        }

        fs::rename(&staging, model_dir).map_err(|e| {
            PicoError::Audio(format!(
                "Failed installing wake model to {}: {e}",
                model_dir.display()
            ))
        })?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result?;
    Ok(existing)
}

fn encode_keywords_line(bpe_model: &Path, tokens_txt: &Path, phrase: &str) -> Result<String> {
    let sp = SentencePieceProcessor::open(bpe_model)
        .map_err(|e| PicoError::Audio(format!("Failed loading wake BPE model: {e}")))?;
    let pieces = sp
        .encode_pieces(&phrase.to_uppercase())
        .map_err(|e| PicoError::Audio(format!("Failed tokenizing wake phrase: {e}")))?;
    if pieces.is_empty() {
        return Err(PicoError::Audio(
            "The wake phrase could not be encoded by the model vocabulary.".into(),
        ));
    }

    let tokens_raw = fs::read_to_string(tokens_txt)
        .map_err(|e| PicoError::Audio(format!("Failed reading wake tokens.txt: {e}")))?;
    let vocab: HashSet<&str> = tokens_raw
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    for piece in &pieces {
        if !vocab.contains(piece.as_str()) {
            return Err(PicoError::Audio(format!(
                "The wake phrase token '{piece}' is not in the model vocabulary."
            )));
        }
    }

    Ok(format!("{} @pico\n", pieces.join(" ")))
}

fn write_keywords_file(model_dir: &Path, phrase: &str, keyword_line: &str) -> Result<PathBuf> {
    let digest = &sha256_bytes(phrase.as_bytes())[..16];
    let keyword_file = model_dir.join(format!("keywords-{digest}.txt"));
    let tmp_file = model_dir.join(format!(".pico-keywords-{}.tmp", Uuid::new_v4().simple()));
    let write_res = (|| -> Result<()> {
        let mut f = File::create(&tmp_file).map_err(|e| {
            PicoError::Audio(format!("Failed creating temporary keywords file: {e}"))
        })?;
        f.write_all(keyword_line.as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(|e| PicoError::Audio(format!("Failed writing keywords file: {e}")))?;
        fs::rename(&tmp_file, &keyword_file)
            .map_err(|e| PicoError::Audio(format!("Failed replacing keywords file: {e}")))?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_file);
    }
    write_res?;
    Ok(keyword_file)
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
    use bzip2::write::BzEncoder;
    use bzip2::Compression;
    use tar::{Builder, Header};

    fn make_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut compressed = Vec::new();
        {
            let encoder = BzEncoder::new(&mut compressed, Compression::fast());
            let mut builder = Builder::new(encoder);
            for &(name, data) in entries {
                let mut header = Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o644);
                if name.contains("..") {
                    // Write raw path bytes into the tar name field to test traversal defense.
                    let raw_name = name.as_bytes();
                    let name_field = &mut header.as_mut_bytes()[..raw_name.len().min(100)];
                    name_field.copy_from_slice(&raw_name[..name_field.len()]);
                    header.set_cksum();
                    builder.append(&header, data).unwrap();
                } else {
                    header.set_cksum();
                    builder.append_data(&mut header, name, data).unwrap();
                }
            }
            let encoder = builder.into_inner().unwrap();
            encoder.finish().unwrap();
        }
        compressed
    }

    fn valid_entries() -> Vec<(String, Vec<u8>)> {
        REQUIRED_FILES
            .iter()
            .map(|&(name, size)| (format!("{MODEL_ID}/{name}"), vec![b'x'; size as usize]))
            .collect()
    }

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
        assert_eq!(safe_phrase("  Hey   Pico  ").unwrap(), "Hey Pico");
        assert!(safe_phrase("Pico").is_ok());
        assert!(safe_phrase("Hey Pico").is_ok());
        assert!(safe_phrase("हेलो Pico").is_err());
        assert!(safe_phrase("Pico/../../bad").is_err());
        assert!(safe_phrase("").is_err());
        assert!(safe_phrase("One two three four five six").is_err());
    }

    #[test]
    fn extracts_required_files_and_reuses_valid_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let model_dir = tmp.path().join("model");
        let owned = valid_entries();
        let refs: Vec<(&str, &[u8])> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        let archive = make_archive(&refs);

        let mut fetch_count = 0;
        let first = prepare_model(&model_dir, || {
            fetch_count += 1;
            Ok(archive.clone())
        })
        .unwrap();
        let second = prepare_model(&model_dir, || {
            fetch_count += 1;
            panic!("should not download when cache is valid");
        })
        .unwrap();

        assert_eq!(fetch_count, 1);
        assert_eq!(first.len(), REQUIRED_FILES.len());
        assert!(first.values().all(|p| p.is_file()));
        assert!(model_dir.join(".pico-model").is_file());
        assert_eq!(first, second);
    }

    #[test]
    fn refuses_cached_model_without_integrity_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let model_dir = tmp.path().join("model");
        fs::create_dir_all(&model_dir).unwrap();
        for &(name, size) in REQUIRED_FILES {
            fs::write(model_dir.join(name), vec![b'x'; size as usize]).unwrap();
        }
        let err = prepare_model(&model_dir, || panic!("should not download")).unwrap_err();
        assert!(err.to_string().contains("integrity marker"));
    }

    #[test]
    fn detects_modified_cached_model_file() {
        let tmp = tempfile::tempdir().unwrap();
        let model_dir = tmp.path().join("model");
        let owned = valid_entries();
        let refs: Vec<(&str, &[u8])> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        let archive = make_archive(&refs);
        let files = prepare_model(&model_dir, || Ok(archive)).unwrap();
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&files["tokens.txt"])
            .unwrap();
        f.write_all(b"tampered").unwrap();

        let err = prepare_model(&model_dir, || panic!("should not download")).unwrap_err();
        assert!(err.to_string().contains("SHA-256"));
    }

    #[test]
    fn rejects_traversal_archive_and_leaves_no_model_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let model_dir = tmp.path().join("model");
        let mut owned = valid_entries();
        owned.push(("../escape.txt".into(), b"bad".to_vec()));
        let refs: Vec<(&str, &[u8])> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        let archive = make_archive(&refs);

        let err = prepare_model(&model_dir, || Ok(archive)).unwrap_err();
        assert!(err.to_string().contains("unsafe path"));
        assert!(!model_dir.exists());
        assert!(!tmp.path().join("escape.txt").exists());
    }

    #[test]
    fn refuses_to_overwrite_existing_unverified_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let model_dir = tmp.path().join("model");
        fs::create_dir_all(&model_dir).unwrap();
        let sentinel = model_dir.join("keep.txt");
        fs::write(&sentinel, "keep").unwrap();

        let err = prepare_model(&model_dir, || panic!("should not download")).unwrap_err();
        assert!(err.to_string().contains("left untouched"));
        assert_eq!(fs::read_to_string(&sentinel).unwrap(), "keep");
    }
}
