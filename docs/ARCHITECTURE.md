# Pico System Architecture

Pico is structured as a modular Rust workspace split cleanly into a headless assistant runtime (`pico-cli daemon`) and an isolated ultra-light desktop companion (`pico-desktop`).

## End-to-End Request Lifecycle

```text
Microphone (CPAL) -> Lock-Free SPSC Ring Buffer -> AudioConverter (Lanczos-3 -> 16 kHz mono)
  -> WakeWordSpotter (supervised streaming Zipformer KWS worker; same capture stream)
  -> VadProcessor (sample-counted clock + 160ms pre-roll)
  -> Activation-window gate -> SpeechRecognizer (Parakeet-TDT / Moonshine / whisper-cli -> SpeechNormalizer)
  -> PicoRuntime::process_turn_in_session(session_id, text)
     ├─ Active ClarificationState check (ordinals, option/tool selection, rephrase, missing arg, cancel)
     ├─ IntentClassifier + BM25 ToolIndex retrieval (host-OS filtered)
     ├─ MultiFeatureRanker + Softmax * Platt Calibrator
     ├─ ArgumentExtractor + Schema/Missing-Arg validation
     ├─ SecurityPolicy + ChannelConfirmationManager (session + tool + args SHA-256 + expiry)
     ├─ Tool Execution (native platform API or parameterized script)
     ├─ ObjectiveVerifier (post-action readback verification when observable)
     ├─ MemoryStore (SQLite WAL) + ExperienceStore (Continuous Learning)
     └─ ResponseSynthesizer -> SpeechPreprocessor -> SpeechSynthesizer -> AudioPlayback
```

## Process Isolation Architecture

Earlier prototypes embedded `PicoRuntime`, `AsrDaemon`, `cpal`, SQLite, and OpenGL (`eframe/glow`) inside the desktop window binary, causing OpenGL ICD user-mode driver DLLs (`igxe3icd64.dll`, `igc64.dll`) and runtime state to consume **156.9 MB** RSS.

The current architecture splits concerns cleanly:

1. **Assistant Runtime Daemon (`pico-cli daemon`)**: Owns `PicoRuntime`, SQLite databases, audio capture/playback streams, ASR worker processes, and tool execution. Exposes an authenticated local IPC server (`crates/pico-orchestrator/src/ipc_server.rs`).
2. **Desktop Companion (`apps/pico-desktop`)**: Links only `pico-core` and `pico-platform` alongside `winit`, `softbuffer`, `ab_glyph`, and `image`. Communicates with the daemon using blocking per-request frames in `pico_core::ipc::send_ipc_request_sync`, uses `ControlFlow::Wait` when idle, and renders pixels directly in CPU memory (`41.04 MB` steady-state Working Set RSS on Windows 11).

## Authentication & Transport Security (Local IPC)

- **Windows**: Named Pipe (`\\.\pipe\pico-assistant-v2-<user>`) configured with `first_pipe_instance(true)` on startup, `reject_remote_clients(true)`, and an Owner+SYSTEM SDDL security descriptor (`D:(A;;GA;;;OW)(A;;GA;;;SY)`).
- **Linux**: Unix Domain Socket (`$XDG_RUNTIME_DIR/pico-assistant-v2.sock`) with `0o600` file permissions and `SO_PEERCRED` effective-UID enforcement.
- **Message Framing**: Newline-delimited JSON capped at `65,536` bytes, checked for `protocol == 2` and constant-time equality with the per-daemon random token written to a user-private file on daemon startup.


## Local wake activation and desktop presentation

When `[voice.wake_word].enabled = true`, the voice capture worker feeds bounded 16 kHz mono chunks from the single CPAL stream shared with VAD to a supervised Sherpa-ONNX streaming Zipformer keyword spotter. It does not create a second microphone stream. The worker uses bounded PCM/event queues and a fixed 16 kHz sample stream. A match increments a sequence number, publishes a wake event, and opens the configured activation window. Only utterances completed inside that window are sent to STT; the recognized leading wake phrase is removed before it becomes a user objective.

The bundled GigaSpeech model supports English only. It tokenizes the configured phrase locally; no personal WAV samples, voiceprint or per-user training are required. The model is downloaded over HTTPS on first use, while microphone audio remains on-device. The default threshold is an engine control rather than a measured probability. Wake performance is not claimed until labelled false-accept/false-reject tests are run on target microphones.

The companion starts hidden unless explicitly requested. It polls the authenticated daemon snapshot at a short interval only when the neural wake worker is ready, reads the monotonically increasing wake sequence, and opens the selected activation surface. The Nudge mode is a top-centred panel. Halo mode combines a circular listening display with transparent click-through edge windows around the current/primary monitor. The overlay returns the companion to its prior visibility and geometry when the activation window ends.
