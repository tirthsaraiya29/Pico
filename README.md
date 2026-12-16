# Pico 2.0

Pico is a native Rust, local-first, privacy-conscious personal desktop voice assistant for Windows and Linux.

## Highlights

- **Deterministic-First 3-Path Architecture:** Predictable desktop commands (`type <text>`, `copy`, `paste`, `switch to <app>`, `mute microphone`, `stop listening`) execute through `pico-router` in microseconds without invoking LLM inference, embeddings, tool indexing, or TTS initialization.
- **Verified Tool Execution:** Every tool in `pico-tools` runs through an 11-step lifecycle (`VerifiedToolExecutor`) with JSON schema validation, independent permission checks, preconditions, bounded retries + `IdempotencyGuard`, timeouts/cancellation, postcondition verification, transactional rollback, and privacy-redacted `ExecutionReceipt` records.
- **Strict Privacy & Decoupled Audio:** `pico-privacy` enforces `MicOff` at the capture-lease level and instant `EmergencyMuted` preemption. `pico-audio` separates microphone input from speaker output so Bluetooth headphones remain in A2DP stereo rather than downgrading to HFP/HSP.
- **Single-Utterance Wake & Streaming Voice:** `pico-wake` activates on a single `"Pico"` utterance (with NLMS echo cancellation, noise suppression, AGC, refractory guard, and optional speaker verification); `pico-stt` and `pico-tts` provide streaming endpointing, pronunciation dictionaries, lazy model loading, and immediate barge-in interruption.
- **Focus-Safe Halo Overlay & 17-Section Settings:** `pico-ui` and `pico-settings` provide an unobtrusive, non-focus-stealing Halo overlay and atomic, corruption-recovering 17-section configuration.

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
- [Wake Word](docs/WAKE_WORD.md) & [STT / TTS](docs/STT_TTS.md)
- [Decision Model](docs/DECISION_MODEL.md)
- [Tool Development](docs/TOOL_DEVELOPMENT.md) & [Tool Permissions](docs/TOOL_PERMISSIONS.md)
- [Security Model](docs/SECURITY_MODEL.md)
- [Testing](docs/TESTING.md), [Build](docs/BUILD.md), [Release](docs/RELEASE.md)
- [Troubleshooting](docs/TROUBLESHOOTING.md), [Known Limitations](docs/KNOWN_LIMITATIONS.md), [Changelog](docs/CHANGELOG.md)
