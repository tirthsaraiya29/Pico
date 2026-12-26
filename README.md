# Pico 2.0

Pico is a native Rust, local-first, privacy-conscious desktop voice assistant for Windows and Linux. Local LLM inference is intentionally out of scope.

## Highlights

- **Zero-Key Hands-Free Loop:** Infina-inspired voice commands (`type <text>`, `send it` / `enter`, `new line`, `open <app>` with multi-agent aliases, `copy`, `paste`, `mute microphone`, `stop listening`) execute directly through `pico-router` without invoking embeddings, tool indexing, or LLM inference.
- **Two-Stage Dictation Cleanup:** Streaming partial transcripts render live; final transcripts pass through `DictationCleanup` to strip filler words and resolve inline self-corrections (for example, `"Monday, oh actually no, Tuesday"`).
- **Local Jev-2 System-1 Decision Engine:** `crates/pico-inference/src/system_one.rs` exposes probabilistic `Choice`, `Score`, and `Noul` primitives plus AT-SPI2 / UIA accessibility-tree target matching for sub-millisecond intent and UI routing with zero LLM calls.
- **Skydive Live Steering:** `crates/pico-orchestrator/src/skydive.rs` runs multi-step actions with cancel-linked execution, pause/resume/skip/abort steering, user-override pauses, and sensitive-action confirmation.
- **Verified Tool Execution:** Tools in `pico-tools` run through an 11-step lifecycle (`VerifiedToolExecutor`) with JSON schema validation, independent permission checks, preconditions, bounded retries + `IdempotencyGuard`, timeouts/cancellation, postcondition verification, rollback, and redacted `ExecutionReceipt` records.
- **Strict Privacy & Decoupled Audio:** `pico-privacy` enforces `MicOff` at the capture-lease level and instant `EmergencyMuted` preemption. `pico-audio` keeps mic input and speaker output separate so Bluetooth headsets stay on A2DP stereo.
- **Single-Utterance Wake & Streaming Voice:** `pico-wake` activates on a single `"Pico"` utterance (with NLMS echo cancellation, noise suppression, AGC, refractory guard, and optional speaker verification); `pico-stt` and `pico-tts` provide streaming endpointing, pronunciation dictionaries, lazy model loading, and immediate barge-in interruption.
- **Focus-Safe Halo Overlay & 17-Section Settings:** `pico-ui` and `pico-settings` provide a non-focus-stealing Halo overlay and atomic, corruption-recovering 17-section configuration.

## Quickstart

```bash
# Run diagnostics and build/install from source on Linux
./scripts/install.sh --doctor
./scripts/install.sh --release
```

On Windows, run `scripts\build.bat --release` from a Visual Studio / Rust developer prompt.

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [Installation](docs/INSTALLATION.md)
- [Linux Compatibility](docs/LINUX_COMPATIBILITY.md) & [Windows Compatibility](docs/WINDOWS_COMPATIBILITY.md)
- [Audio Architecture](docs/AUDIO_ARCHITECTURE.md) & [Privacy Architecture](docs/PRIVACY_ARCHITECTURE.md)
- [Wake Word](docs/WAKE_WORD.md), [Voice Pipeline](docs/VOICE_PIPELINE.md) & [STT / TTS](docs/STT_TTS.md)
- [Decision Model](docs/DECISION_MODEL.md)
- [Tool Development](docs/TOOL_DEVELOPMENT.md) & [Tool Permissions](docs/TOOL_PERMISSIONS.md)
- [Security Model](docs/SECURITY_MODEL.md)
- [Testing](docs/TESTING.md), [Build](docs/BUILD.md), [Release](docs/RELEASE.md)
- [Troubleshooting](docs/TROUBLESHOOTING.md), [Known Limitations](docs/KNOWN_LIMITATIONS.md), [Changelog](docs/CHANGELOG.md)
