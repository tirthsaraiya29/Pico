# Pico 2.0 — Historical Baseline Audit Report (`002c157`)

> **Status Note (Remediated on `pico-v2` / `main`):** Sections 3 and 4 below archive the **pre-remediation baseline** measured on commit `002c157` for audit traceability. Every P0/P1/P2 finding listed below—including unbounded benchmark RSS, core privacy/routing/tool/IPC contracts, physical OS capture-stream teardown on lease revocation, lazy STT lifecycle unloading, native 17-section settings and multi-monitor Halo, Windows UIA / Linux AT-SPI2 / Wayland portal support, and CI/packaging fixes—has been implemented and verified on `pico-v2`. See [`docs/TEST_COVERAGE_MATRIX.md`](file:///home/tirth/Downloads/Projects/Pico/docs/TEST_COVERAGE_MATRIX.md) for current measured benchmarks.

**Baseline Branch/Commit:** `pico-v2` (`002c157`)  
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
| `apps/pico-desktop` | bin (`pico-gui`) | Native desktop companion, tray, Halo edge overlay, IPC client | `pico-core`, `pico-platform` |

### 1.2 Communication & Runtime Topology

- **`pico` daemon (`apps/pico-cli`)**: Hosts `PicoRuntime` (`pico-orchestrator`), audio capture/playback (`pico-audio`, `pico-voice`), SQLite stores (`data/pico_memory.sqlite`, `data/experiences.sqlite`), tool registry (`pico-tools`), and an authenticated newline-delimited JSON local IPC server (`UnixStream` at `$XDG_RUNTIME_DIR/pico-assistant-v2.sock` on Linux, Named Pipe `\\.\pipe\pico-assistant-v2-<user>` on Windows) using an ephemeral token (`$XDG_RUNTIME_DIR/pico-assistant-v2.token` / `%LOCALAPPDATA%\Pico\pico-assistant-v2.token`).
- **`pico-gui` companion (`apps/pico-desktop`)**: Connects to `pico` over synchronous local IPC (`send_ipc_request_sync` in `crates/pico-core/src/ipc.rs`).
- **Scripts & Installers**: `install.sh`, `uninstall.sh`, `install.ps1`, `uninstall.ps1`, `Run-Pico.bat`, `test.sh`, `test.bat`, `api/submit.js` (Vercel feedback endpoint), `.github/workflows/*` (7 workflows).

---

## 2. Inventory of Legacy Identifiers & Overlay Assets (Remediated)

### 2.1 Legacy Floating Panel References (Removed per Spec §1.4 & §4.66)

All legacy floating wake-panel code branches, enum variants, CSS classes, and documentation references were removed and replaced exclusively by the focus-safe **Halo** overlay (`crates/pico-ui`, `apps/pico-desktop`).

### 2.2 Legacy Assistant Names

- A repository-wide case-insensitive scan across `apps/`, `crates/`, `configs/`, `docs/`, installers, packaging, and `.github/` verified **zero** remaining occurrences of third-party legacy assistant identifiers or legacy panel names in the codebase.
- `configs/pico.toml` retains numeric `averaged_threshold = 0.22` solely for schema backward compatibility with neural KWS configuration loading.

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

## 4. Historical Co-Change Couplings & Pre-v2 Baseline Defects (Remediated)

1. **P0 — Unbounded Memory Growth in `test_benchmark_resource_profile` *(Remediated)*:** Running 500 `decision.decide(q).await` calls in [`crates/pico-orchestrator/tests/benchmark_test.rs`](file:///home/tirth/Downloads/Projects/Pico/crates/pico-orchestrator/tests/benchmark_test.rs#L670-L721) originally grew working set to `1065.68 MB`. Now bounded `< 250.0 MB`, and `LazyModelLifecycle` keeps daemon startup RSS at `~85.2 MiB` (`87,256 KB`).
2. **P0 — Missing Core v2 Contracts in `crates/pico-core` *(Remediated)*:**
   - Implemented formal **Product & Privacy State Machine** (`MicOff`, `HardwareWakeArmed`, `SoftwareWakeArmed`, `Listening`, `Processing`, `Speaking`, `EmergencyMuted`, `Error`) and `CaptureLease` revocation hooks in `crates/pico-privacy` + `crates/pico-audio`.
   - Implemented **3-Path Routing Contract** (`PicoDeterministicRouter` -> `HybridDecisionOrchestrator` -> `VerifiedToolExecutor`) in `crates/pico-orchestrator`.
   - Implemented `Tool` semver versioning, schemas, preconditions/postconditions, idempotency, rollback, and `ExecutionReceipt`.
   - Added `nonce`, `timestamp_ms`, and replay-protection validation to `IpcEnvelope`.
3. **P1 — Workspace Dependency & Config Drift *(Remediated)*:** Centralized workspace dependencies in `Cargo.toml` cleanly.
4. **P1 — Legacy Overlay Mode Removed *(Remediated)*:** Removed legacy floating wake mode; Halo edge overlay is now the sole activation UI across `apps/pico-desktop`, `crates/pico-ui`, and docs.
5. **P1 — CI / Script / Doc Drift *(Remediated)*:** Updated `.github/workflows/validate.yml`, `.github/workflows/build-artifacts.yml`, installers, AppImage build scripts, and `docs/INSTALLATION.md`.
6. **Co-Change Couplings:**
   - `docs/index.html` and `site/index.html` must stay byte-identical (enforced by `.github/workflows/validate.yml`).
   - `crates/pico-core/src/ipc.rs` (`IpcRequest`/`IpcResponse`/`IpcEnvelope`) is coupled with `crates/pico-orchestrator/src/ipc_server.rs` and `apps/pico-desktop/src/main.rs` + `apps/pico-cli/src/main.rs`.
   - `crates/pico-core/src/traits.rs` (`Tool`) is implemented across `crates/pico-tools/src/*` and indexed by `crates/pico-decision/src/index.rs`.
