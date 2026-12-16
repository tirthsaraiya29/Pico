# Pico 2.0 — Repository Audit & Baseline Report

**Branch:** `pico-v2` (base commit `002c157`)  
**Specification:** [`docs/PICO-2-SPEC.md`](file:///home/tirth/Downloads/Projects/Pico/docs/PICO-2-SPEC.md)  
**Host Environment:** Linux `x86_64`, Rust/Cargo toolchain present, `/dev/snd` present (ALSA `snd_pcm_open` returns `Host is down (112)` in this environment), `DISPLAY=:0`, `WAYLAND_DISPLAY=wayland-0`.

---

## 1. Crate & Component Dependency Map

The workspace (`Cargo.toml`) consists of **13 Rust members** (11 library crates in `crates/*`, 2 binary apps in `apps/*`) and no Python, C#, or C++ source files (previous Python ASR helpers were removed in `09ee4ef`, though legacy references remain in `test.bat` and `docs/INSTALLATION.md`).

### 1.1 Workspace Crates & Binaries

| Member | Kind | Role | Direct Workspace Dependencies |
|---|---|---|---|
| `crates/pico-core` | lib | Shared types, config, errors, events, IPC envelope, session, traits | *(leaf crate)* |
| `crates/pico-inference` | lib | Embeddings, similarity ranking, Platt/softmax calibration | `pico-core` |
| `crates/pico-platform` | lib | OS integration (apps, audio, battery, clipboard, display, media, sysinfo) | `pico-core` |
| `crates/pico-security` | lib | Policy, sandbox, sanitizer, audit log, voice auth | `pico-core` |
| `crates/pico-audio` | lib | CPAL capture/playback, ringbuf, resampler, COM host | `pico-core` |
| `crates/pico-memory` | lib | SQLite memory store, token budget | `pico-core` |
| `crates/pico-learning` | lib | Experience store, trainer, poisoning guard, evaluator | `pico-core`, `pico-inference` |
| `crates/pico-decision` | lib | Intent classifier, BM25 tool index, argument extractor, clarification, synthesizer | `pico-core`, `pico-inference` |
| `crates/pico-tools` | lib | Tool registry & built-in tools (fs, cmd, audio, display, net, power, sys, util) | `pico-core`, `pico-security`, `pico-platform` |
| `crates/pico-voice` | lib | Sherpa-ONNX wake word & STT (Parakeet/Moonshine/Whisper), VAD, Piper/native TTS, pipeline | `pico-core`, `pico-audio` |
| `crates/pico-orchestrator` | lib | `PicoRuntime` coordinator, authenticated IPC server, objective verification | All 10 crates above |
| `apps/pico-cli` | bin (`pico`) | Daemon + CLI entrypoint (`pico`, `pico stop`, `--log`, `--config`) | All 11 crates above |
| `apps/pico-desktop` | bin (`pico-gui`) | `eframe`/`egui` desktop companion, tray, Halo/Nudge overlay, IPC client | `pico-core`, `pico-platform` |

### 1.2 Communication & Runtime Topology

- **`pico` daemon (`apps/pico-cli`)**: Hosts `PicoRuntime` (`pico-orchestrator`), audio capture/playback (`pico-audio`, `pico-voice`), SQLite stores (`data/pico_memory.sqlite`, `data/experiences.sqlite`), tool registry (`pico-tools`), and an authenticated newline-delimited JSON local IPC server (`UnixStream` at `$XDG_RUNTIME_DIR/pico-assistant-v2.sock` on Linux, Named Pipe `\\.\pipe\pico-assistant-v2-<user>` on Windows) using an ephemeral token (`$XDG_RUNTIME_DIR/pico-assistant-v2.token` / `%LOCALAPPDATA%\Pico\pico-assistant-v2.token`).
- **`pico-gui` companion (`apps/pico-desktop`)**: Connects to `pico` over synchronous local IPC (`send_ipc_request_sync` in `crates/pico-core/src/ipc.rs`).
- **Scripts & Installers**: `install.sh`, `uninstall.sh`, `install.ps1`, `uninstall.ps1`, `Run-Pico.bat`, `test.sh`, `test.bat`, `api/submit.js` (Vercel feedback endpoint), `.github/workflows/*` (7 workflows).

---

## 2. Inventory of Legacy Assistant Names & `nudge` Code/Assets

### 2.1 `nudge` References (Must Be Removed per Spec §1.4 & §4.66)

| File | Location / Symbol | Description |
|---|---|---|
| [`apps/pico-desktop/src/state.rs`](file:///home/tirth/Downloads/Projects/Pico/apps/pico-desktop/src/state.rs#L15-L36) | `WakeUiMode::Nudge`, `label()`, `next()` | Enum variant and mode switcher toggling between `Nudge` and `Halo` |
| [`apps/pico-desktop/src/main.rs`](file:///home/tirth/Downloads/Projects/Pico/apps/pico-desktop/src/main.rs#L783) | `WakeUiMode::Nudge => (440.0, 96.0)` | Overlay window sizing for Nudge mode |
| [`apps/pico-desktop/src/main.rs`](file:///home/tirth/Downloads/Projects/Pico/apps/pico-desktop/src/main.rs#L1073) | `WakeUiMode::Nudge => { ... }` | Nudge overlay rendering branch |
| [`apps/pico-desktop/src/main.rs`](file:///home/tirth/Downloads/Projects/Pico/apps/pico-desktop/src/main.rs#L1202) | `if self.state.wake_ui_mode == WakeUiMode::Nudge` | Nudge activation logic |
| [`docs/ARCHITECTURE.md`](file:///home/tirth/Downloads/Projects/Pico/docs/ARCHITECTURE.md#L46) | Prose | Documents "Nudge mode is a top-centred panel" |
| [`docs/VOICE_PIPELINE.md`](file:///home/tirth/Downloads/Projects/Pico/docs/VOICE_PIPELINE.md#L57) | Prose | References "Nudge and Halo" |
| [`docs/WAKE_WORD.md`](file:///home/tirth/Downloads/Projects/Pico/docs/WAKE_WORD.md#L47) | Prose | References "Nudge or Halo treatment" |
| [`WAKE_WORD.md`](file:///home/tirth/Downloads/Projects/Pico/WAKE_WORD.md#L47) | Prose | Root copy referencing "Nudge or Halo treatment" |
| [`PROJECT_STATUS.md`](file:///home/tirth/Downloads/Projects/Pico/PROJECT_STATUS.md#L38) | Table row | Lists "Nudge and Halo modes" |
| [`docs/index.html`](file:///home/tirth/Downloads/Projects/Pico/docs/index.html#L163-L167) | `.mode-nudge`, `.nudge-*`, `#L362-L373` | Marketing site CSS & HTML for "Mode A / Nudge" |
| [`site/index.html`](file:///home/tirth/Downloads/Projects/Pico/site/index.html) | Byte-identical to `docs/index.html` | Mirror of `docs/index.html` containing `.mode-nudge` |

### 2.2 Legacy Assistant Names

- A case-insensitive search across `apps/`, `crates/`, `configs/`, `docs/`, installers, and `.github/` for legacy assistant names (`jarvis`, `friday`, `cortana`, `alexa`, `siri`, `nova`, `aura`) found **zero** code references (only `docs/index.html:484` `novalidate` HTML attribute).
- **Repeated wake-word / legacy wake config**: `configs/pico.toml:39` retains `averaged_threshold = 0.22 # Legacy compatibility; ignored by neural KWS`.

---

## 3. Reproducible Baseline Benchmarks

All measurements were executed on commit `002c157` (`pico-v2`) after resetting uncommitted swarm artifacts.

| Check / Metric | Command | Measured Result |
|---|---|---|
| Workspace compile check | `cargo check --workspace` | **PASS** (exit 0 in 2.15s; 1 warning: unused workspace dependency `colored` in `Cargo.toml:71`) |
| Workspace test suite | `cargo test --workspace --no-fail-fast` | **FAIL** (exit 101): 16/17 test targets passed (177 tests passed); **1 failed**: `pico-orchestrator` `benchmark_test::test_benchmark_resource_profile` |
| `pico` release binary size | `stat -c "%n %s bytes" target/release/pico` | `43,760,536 bytes` (~41.7 MiB) |
| `pico-gui` release binary size | `stat -c "%n %s bytes" target/release/pico-gui` | `4,531,256 bytes` (~4.3 MiB) |
| CLI `--help` startup | `./target/release/pico --help` | `4.60 ms` (exit 0) |
| GUI `--help` startup | `./target/release/pico-gui --help` | `3.38 ms` (exit 0) |
| Daemon cold startup to IPC ready (headless) | `XDG_RUNTIME_DIR=<tmp> ./target/release/pico --log` | `401.37 ms` (IPC socket listening; ALSA `snd_pcm_open` failed with `Host is down (112)`, fell back to IPC-only headless mode) |
| Daemon idle RSS (headless, 2s post-start) | `ps -p <pid> -o rss=,%cpu=` | `71,520 KB` (~69.8 MiB) |
| Daemon startup-window CPU% (headless, 2s) | `ps -p <pid> -o rss=,%cpu=` | `14.5%` |
| Active audio/wake-word idle RAM & CPU | — | **Unmeasured**: ALSA `snd_pcm_open` returned `Host is down (112)` in this environment |
| Windows EXE / WASAPI / UI Automation | — | **Unmeasured**: Host OS is Linux `x86_64` |

---

## 4. Known Co-Change Couplings & Architectural Defects

1. **P0 — Unbounded Memory Growth in `test_benchmark_resource_profile`**: Running 500 `decision.decide(q).await` calls in [`crates/pico-orchestrator/tests/benchmark_test.rs`](file:///home/tirth/Downloads/Projects/Pico/crates/pico-orchestrator/tests/benchmark_test.rs#L670-L721) grew process working set from `29.65 MB` to `1065.68 MB` (`+1036.03 MB`), failing the `< 250.0 MB` budget.
2. **P0 — Missing Core v2 Contracts in `crates/pico-core`**:
   - No formal **Product & Privacy State Machine** (`MicOff`, `HardwareWakeArmed`, `SoftwareWakeArmed`, `Listening`, `Processing`, `Speaking`, `EmergencyMuted`, `Error`) with atomic transition validation and emergency mute preemption.
   - No **3-Path Routing Contract** separating Priority 1 emergency privacy overrides, Priority 2–3 deterministic intent routing (bypassing LLM/embeddings/indexing/TTS), Priority 4 lightweight decision model provider trait (with JSON schema validation, confidence thresholds, token budgets, timeouts, cancellation, fallback, idle unloading), and Priority 5–6 advanced reasoning escalation & clarification.
   - `Tool` trait (`crates/pico-core/src/traits.rs:16-31`) lacks semver versioning, output schema, independent permission descriptors, precondition checks, postcondition verification, bounded retry/idempotency keys, timeout/cancellation handles, transactional rollback, dependency-aware plan steps, recovery hints, and privacy-redacted `ExecutionReceipt`.
   - `IpcEnvelope` (`crates/pico-core/src/ipc.rs:82-87`) has `protocol` and `token`, but lacks `nonce`, `timestamp_ms`, and replay-protection validation.
3. **P1 — Workspace Dependency & Config Drift**:
   - `Cargo.toml:71` declares unused `colored = "3.1"` causing a compiler warning on every workspace build.
   - `windows = "0.101"` is duplicated across `pico-platform`, `pico-orchestrator`, and `pico-desktop` instead of `[workspace.dependencies]`.
4. **P1 — `WakeUiMode::Nudge` Still Present**: `apps/pico-desktop` and 6 documentation/site files still expose Nudge mode.
5. **P1 — CI / Script / Doc Drift**: `test.bat` references "Validating Python ASR helper scripts" and `docs/INSTALLATION.md` documents a CPython 3.12 Sherpa-ONNX runtime even though Python ASR helpers were already removed.
6. **Co-Change Couplings**:
   - `docs/index.html` and `site/index.html` must stay byte-identical (enforced by `.github/workflows/validate.yml:80`).
   - `crates/pico-core/src/ipc.rs` (`IpcRequest`/`IpcResponse`/`IpcEnvelope`) is coupled with `crates/pico-orchestrator/src/ipc_server.rs` and `apps/pico-desktop/src/main.rs` + `apps/pico-cli/src/main.rs`.
   - `crates/pico-core/src/traits.rs` (`Tool`) is implemented across `crates/pico-tools/src/*` and indexed by `crates/pico-decision/src/index.rs`.
