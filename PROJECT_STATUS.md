# Pico Project Status

Status reflects verified repository state and observed test/benchmark runs on branch `main`.

## Workspace Implementation Matrix

| Subsystem | Status | Key Verification & Engineering Notes |
|---|---|---|
| Core & IPC (`pico-core`) | Verified | `PicoErrorCode` machine-readable error codes, `session_id` attribution across `PicoEvent` variants, `ClarificationState`, bounded `ToolResult` history truncation, `SynthesizedAudio` format metadata, IPC v2 envelope + 64 KB frame cap (`6/6` unit tests). |
| Security (`pico-security`) | Verified | Fail-closed `PathSandbox`, traversal/symlink/ADS/credential guards, context-bound single-use confirmations, redacting `AuditLogger` (`25/25` unit tests). |
| Decision (`pico-decision`) | Verified | Persistent session-scoped clarification (ordinals, tool names, rephrasing, missing args, timeout, cancellation), separator/camelCase BM25 `ToolIndex` (`16/16` unit tests). |
| Inference (`pico-inference`) | Verified | FNV-1a hashed embeddings, `MultiFeatureRanker`, softmax + Platt calibration (`8/8` unit tests, `ECE = 0.0962` on held-out cases). |
| Learning (`pico-learning`) | Verified | Real dynamic feature evaluation without label leakage, gradient ranking updates, checkpoint rollback & persisted tamper-checked rate limiting (`7/7` unit tests). |
| Platform (`pico-platform`) | Verified | Native Win32/WinRT GSMTC media + thumbnails, WASAPI/pactl volume, DXVA2/WMI brightness, Win32 clipboard, `RtlGetVersion`, battery sensor, Linux MPRIS2/`sysfs` (`2/2` lib tests + live execution). |
| Tools (`pico-tools`) | Verified | Deduplicated curated host-OS catalog, parameterized scripts, streaming file caps, configurable `SearchFilesTool` exclusions (`.venv`, `__pycache__`, `models`), bounded calculator lexer, `ToolRegistry::validate_schema`, DNS-pinned `FetchWebContentTool` with IPv4+IPv6 SSRF blocks (`22/22` unit + `5/5` catalog tests). |
| Audio DSP (`pico-audio`) | Verified | Lock-free cache-aligned SPSC ring buffer, explicit RIFF WAV decoder, Lanczos-3 sinc + 3x polyphase resampler matching device output rate, persistent COM STA worker (`host_com.rs`), headless real-time drain thread (`7/7` unit tests). |
| Voice Pipeline (`pico-voice`) | Verified | Sample-counted `VadProcessor` with 160ms pre-roll + ZCR/noise-floor calibration, `SpeechPreprocessor`, multi-backend TTS (`piper`/`winrt`/`native_sapi`/`espeak`/`mock`) failing explicitly on errors, multi-word stutter `SpeechNormalizer`, `VoiceBackendStatus` diagnostics, session-attributed `speak_in_session`/`transcribe_in_session`/`interrupt_playback_in_session`/`start_listening_in_session`, and `VoicePipeline::shutdown()` (`22/22` unit tests). |
| Memory (`pico-memory`) | Verified | SQLite WAL storage with `spawn_blocking` isolation, escaped `LIKE` wildcard queries, relevance-ranked search with `decay_half_life_days`, Unicode/CJK/emoji-aware `ContextBudgeter` with system preservation & truncation reporting (`8/8` unit tests). |
| Orchestrator (`pico-orchestrator`) | Verified | Session-isolated clarification routing (all selection, missing-arg, cancel, timeout, unavailable/failed tool paths), `PicoRuntime::shutdown()` (cancels turns, stops voice workers/playback, clears clarifications), `ObjectiveVerifier` readback checks, authenticated Named Pipe / Unix Socket IPC server (`3/3` unit, `11/11` E2E, `5/5` benchmark tests with JSON export). |
| Desktop Companion (`pico-desktop`) | Verified | Compact-first (`368x102` default, `--expanded` / smooth toggle) CPU-rendered `winit` + `softbuffer` + `ab_glyph` companion with non-blocking background `PlatformCommand` worker, explicit error toasts, drag-hover + multi-file stash + search/previews; measured over 10s release run: **40.63 MB** median / **40.68 MB** peak RSS and **0.306%** core / **0.019%** system idle CPU (`5/5` unit tests). |
| CLI & Scripts (`pico-cli`, `scripts/`) | Verified | `daemon` subcommand with `--no-voice`, expanded `doctor --json` (audio resampling, IPC/daemon ping, STT/TTS checks), concurrent `VoiceConfirmationCoordinator` queue, hardened multi-format WAV downmixing in `scripts/*.py`. |

## Known Limitations

- Continuous hands-free microphone transcription accuracy depends on local model files present under `models/` (`Parakeet-TDT`, `Moonshine ONNX`, or `whisper.cpp` `.bin`). When no models are installed and configured with `stt_engine = "auto"`, the recognizer falls back cleanly or returns an explicit error instead of fabricating text.
- On Linux desktop environments running pure Wayland compositors without tray protocol extensions, `pico-desktop` gracefully falls back to normal window minimize/focus and `notify-send` alerts rather than registering a Windows-specific `Shell_NotifyIconW` tray handle.
- GitHub Actions CI validates `ubuntu-latest` and `windows-latest` compilation, `rustfmt`, `clippy -- -D warnings`, all unit/integration tests, and release builds; physical speaker/microphone hardware round-trips remain host-verified locally.


## Branch `chatgpt` — active product milestone

This section tracks in-progress work on `chatgpt`; it is not a claim about the current `main` branch.

| Area | Current implementation | Verification still required |
|---|---|---|
| Host-only tool ingestion | Runtime rejects foreign-platform tool IDs before decision-index insertion; shared tools are tagged with the current host OS. | Re-run final Windows/Linux CI after all current changes. |
| Wake phrase | Pretrained streaming Zipformer KWS runs locally on the existing 16 kHz capture stream; no personal WAV samples or enrollment are required. Wake events gate STT and open the activation window. | Verify runtime installation and first-run model download on Windows/Linux; measure false accepts/hour, false rejects/attempt and latency on labelled microphone trials. |
| Activation UI | Nudge and Halo modes, top-centred activation surface, transparent perimeter edge strips, persisted mode preference and hidden-by-default companion startup are implemented. | Visual checks on Windows/Linux, high-DPI and multi-monitor setups; measure active/idle resource consumption. |
| User startup | Windows per-user Scheduled Task and Linux `systemd --user` plus desktop-session autostart are implemented in the source installers; uninstallers preserve user data by default. | First-install, upgrade, uninstall and login/restart tests on real Windows and Linux hosts. |
| CI/CD | Source path filters, cancellation of superseded CI runs, Cargo/target caching and separate lock-refresh automation are configured. | Validate full Windows/Linux tests and release builds plus CodeQL on the final branch head. |
| Site | `site/index.html` and `docs/index.html` are redesigned and byte-synchronized; Vercel ignore-build rule is scoped to `site/`, `api/`, `docs/index.html` and `vercel.json`. | READY branch preview deployed at commit `1d5c5ee`; later docs-only and code-only commits produced no Vercel deployment, confirming unrelated commits are ignored. |

The wake detector is a pretrained English neural keyword spotter, not a personal-reference matcher. Its threshold is an engine parameter, not a measured accuracy guarantee. No acoustic accuracy or resource-consumption benchmark should be published until a repeatable, labelled positive/negative test has been run. The latest branch head is still awaiting its final Windows/Linux CI and CodeQL results; any green checks from earlier commits are not substitutes for that run.
