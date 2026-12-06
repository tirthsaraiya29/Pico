# Audio & Voice Pipeline

## Overview

Pico's voice pipeline is built to avoid sample-rate distortions ("chipmunk playback"), RIFF WAV header noise injection, wall-clock VAD drift, and silent TTS/STT failures.

## 1. Unified Internal Format & Hardware Resampling (`pico-audio`)

- Every TTS backend outputs `SynthesizedAudio { samples: Vec<f32>, sample_rate: u32, channels: u16, voice, engine }`.
- `decode_wav_bytes_to_f32` explicitly parses RIFF WAV headers via `hound` rather than treating WAV containers as raw 16 kHz PCM bytes.
- `AudioPlayback::start` negotiates the output endpoint's native `sample_rate`, `channels`, and sample format (`F32`, `I16`, `I32`, `U8`, `U16`).
- `AudioResampler` applies stateful Lanczos-3 windowed-sinc resampling cleanly across chunk boundaries from any source rate to the exact hardware endpoint rate, eliminating pitch/speed mismatches (`16 kHz` -> `48 kHz`, `22.05 kHz` -> `48 kHz`, etc.).
- Real-time audio callbacks read/write lock-free, cache-aligned SPSC ring buffers (`ringbuf.rs`) with zero allocations or mutexes in audio callbacks and O(1) barge-in buffer invalidation (`interrupt()`).
- `AudioPlayback::headless()` spawns a lightweight `Condvar`/paced drainer so headless CI tests and servers accurately simulate real-time `is_playing()` completion without hanging.

## 2. Deterministic VAD (`pico-voice/src/vad.rs`)

- Counts processed samples (`sample_rate` default `16,000 Hz`) instead of wall-clock `Instant::now()` so pauses and utterance bounds behave deterministically on hardware capture, WAV replay, and CI tests.
- Maintains a continuous 160ms circular pre-roll buffer (`2,560` samples @ 16 kHz) so initial consonants are preserved when speech triggers after 2 active frames.
- Dynamically tracks noise floor during silence (`2.8x` noise floor floor-adjusted threshold) and ignores single click/pop spikes.

## 3. Text-to-Speech (`pico-voice/src/tts.rs`)

- **`SpeechPreprocessor`**: Cleans markdown links, expands `localhost:PORT`, `ms`, `%`, `KB/MB/GB/TB/MHz/GHz`, normalizes file paths, and splits sentences cleanly without breaking decimals (`3.14`) or domains (`example.com`).
- **Backends**:
  - `piper`: Neural local ONNX CLI (`--model <onnx> --length_scale <scale> --output-raw`) reading text via `stdin` and parsing `<model>.json` `audio.sample_rate`.
  - `winrt` / `native_sapi`: Persistent Windows PowerShell worker using WinRT OneCore voices (`Windows.Media.SpeechSynthesis`) with `System.Speech` `SetOutputToWaveStream` fallback, JSON-framed over `stdin` (zero command injection) and returning base64 RIFF WAV.
  - `espeak` / `speech_dispatcher`: Linux `espeak-ng` / `espeak` `--stdout --stdin` RIFF WAV decoding.
  - `mock`: Deterministic sinusoidal waveform at `22,050 Hz` for headless tests.
- All non-mock synthesis failures propagate explicitly as `Err(PicoError::SpeechSynthesis(...))`.

## 4. Speech-to-Text (`pico-voice/src/stt.rs`)

- Runs native in-process Sherpa-ONNX `OfflineRecognizer` inference over 16 kHz mono f32 PCM samples (no Python runtime or temporary WAV files required for ONNX models), plus `whisper-cli` `.bin` discovery with RAII `TempWavGuard` cleanup.
- `NativeAsrEngine` supports `Parakeet-TDT-0.6B`, `Moonshine-Tiny-ONNX`, and `Whisper-ONNX` models under `models/`, plus `load_wav_mono_16k` (8/16/24/32-bit int and 32-bit float mono/multi-channel WAV normalization to 16 kHz via `pico-audio` Lanczos-3 resampling).
- `SpeechNormalizer` removes utterance-initial hesitation fillers (`like um`, `uh`, `er`, `err`, `ah`, `hmm`), hyphenated stutters (`c-can`), and consecutive duplicates while preserving mid-sentence words (`looks like notepad`), math expressions (`3.14 * 2 + 5`), IPs (`8.8.8.8`), and Unix paths (`/etc/hosts`).


## 5. Local neural wake phrase and activation

The wake-word path consumes the same normalized 16 kHz mono microphone stream as VAD. It never opens a second capture device. A dedicated Rust worker thread runs `sherpa-onnx` streaming Zipformer keyword spotting over bounded PCM frames with pure-Rust SentencePiece BPE phrase tokenization; STT receives speech only after a keyword match opens the activation window.

The previous per-user MFCC/DTW reference detector and Python worker have been replaced. No enrollment samples or personal voice model are required. The bundled GigaSpeech KWS model supports custom English keywords; the configured phrase is tokenized locally against `bpe.model` and `tokens.txt`. The model uses quantized INT8 CPU inference and is downloaded over HTTPS on first use. Microphone samples are never transmitted.

The worker thread has bounded PCM and event queues, strict archive path/type/size checks, SHA-256 manifest verification, and fail-closed behaviour with bounded backoff recovery if a worker stops. If the model or worker is unavailable, wake-gated speech remains withheld from STT rather than silently switching to always-on transcription. The daemon can continue running without the wake worker.

A positive keyword match publishes PicoEvent::WakeWordDetected with a monotonically increasing sequence number and expiry timestamp. The compatibility score field is a binary event marker, not a confidence percentage. The authenticated IPC snapshot exposes wake readiness and activation state to the companion.

### Model and language scope

The default model is the 3.3M-parameter Sherpa-ONNX Zipformer GigaSpeech keyword spotter. It supports English. Non-English wake phrases must not be advertised as supported by this model. The default keyword threshold is an engine control, not a calibrated probability or measured room-specific accuracy. Raising it reduces false activations at the cost of additional misses; lowering it trades in the opposite direction.

No universal or 100% wake accuracy is claimed. A production accuracy report requires a labelled positive/negative acoustic test suite on the actual microphone and environment, reporting false accepts per hour, false rejects per wake attempt, and activation latency. No personal recording is required for ordinary operation.

### Desktop voice surface

The Voice workspace presents the configured wake phrase, runtime readiness, detector identity, supported language, local CPU execution and the single-capture signal path. Nudge and Halo remain the desktop activation treatments. The companion does not open a second microphone or inspect screen contents.
