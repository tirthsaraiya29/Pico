# Pico 2.0 — Test Coverage Matrix & Benchmark Comparison

**Branch:** `pico-v2`  
**Host:** Linux `x86_64` (ALSA `snd_pcm_open` returns `Host is down (112)` in this container; live Windows Win32/WASAPI/UIA and physical Bluetooth hardware cannot be executed directly on a Linux host).

---

## 1. Crate & Suite Coverage Matrix

| Crate / Suite | Unit | Integration | Property | Fuzz | Concurrency | Security | E2E | Status | Host / Scope Notes |
|---|---|---|---|---|---|---|---|---|---|
| `pico-core` | 14 | Yes | Yes | Yes | Yes | Yes | Yes | **PASS** | Full state-machine, routing, IPC replay, tool-lifecycle contracts |
| `pico-router` | 4 | Yes | Yes | Yes | — | Yes | Yes | **PASS** | Priority 1–3 routing, Unicode/multiline, trace redaction |
| `pico-tools` | 39 | Yes | Yes | — | Yes | Yes | Yes | **PASS** | 11-step `VerifiedToolExecutor`, DAG, idempotency, rollback |
| `pico-decision` | 19 | Yes | — | Yes | Yes | Yes | — | **PASS** | Provider discovery, schema rejection, timeout/fallback, TTL unload |
| `pico-privacy` | 3 | Yes | Yes | — | Yes | Yes | Yes | **PASS** | `CaptureLease` epoch revocation hooks, `MicOff`, `EmergencyMuted` |
| `pico-audio` | 17 | Yes | — | Yes | Yes | — | Yes | **PASS** | Physical CPAL/host stream drop on lease revocation, SPSC ringbuf, A2DP routing |
| `pico-wake` | 3 | Yes | — | — | Yes | — | Yes | **PASS** | Single-utterance `Pico`, NLMS AEC, AGC, refractory, speaker verify |
| `pico-stt` | 1 | Yes | — | — | — | — | — | **PASS** | Streaming endpointing, post-processor, `LazyModelLifecycle` |
| `pico-tts` | 1 | Yes | — | — | Yes | — | Yes | **PASS** | Streaming sentences, pronunciation dict, `BargeInController` |
| `pico-ui` | 3 | Yes | Yes | — | — | — | — | **PASS** | `HaloController`, focus-safe (`false`), multi-monitor edge geometry |
| `pico-settings` | 3 | Yes | — | Yes | — | — | Yes | **PASS** | 17 sections, non-resettable `Diagnostics`/`About`, atomic save/recovery |
| `pico-platform` | 13 | — | — | — | — | — | Yes | **PASS** | Process matching, clipboard UTF-16, brightness, sysinfo |
| `pico-platform-linux` | 7 | — | — | — | — | — | — | **PASS** | AT-SPI2 focused-first traversal (512-node cycle-safe), X11 `_NET_WM_STATE`, Wayland `RemoteDesktop` portal lifecycle & honest denials |
| `pico-platform-windows` | 3 | — | — | — | — | — | — | **PASS** | UIA `ValuePattern`/`TextPattern` readback & Win32 postconditions via cross-OS `WindowsUiDriver`; live Win32/COM unmeasured on Linux host |
| `pico-security` | 30 | Yes | — | — | — | Yes | — | **PASS** | Sandbox, sanitizer, policy, audit, voice auth |
| `pico-inference` / `learning` / `memory` | 23 | — | — | — | — | — | — | **PASS** | Calibration, ranking, trainer, SQLite memory & budget |
| `pico-voice` | 40 | — | — | — | — | — | — | **PASS** | 39 unit + 1 benchmark; lazy STT lifecycle, closure hooks, VAD/KWS/TTS |
| `pico-orchestrator` | 29 | — | — | — | — | — | Yes | **PASS** | 13 unit (`PicoDeterministicRouter`, `VerifiedToolExecutor`, IPC) + 5 benchmark + 11 E2E turn tests |
| `pico-cli` / `pico-desktop` | 11 | — | — | — | — | — | — | **PASS** | 2 CLI + 9 GUI (`SettingsBridge` 17-section TOML round-trip, WCAG AA contrast, state) |
| `pico-qa` (`integration_suite`) | — | 5 | — | — | — | — | — | **PASS** | Cross-crate audio/wake/STT/router/decision/tools/IPC/Halo |
| `pico-qa` (`property_suite`) | — | — | 3 | — | — | — | — | **PASS** | 300 state-machine runs, 300 Unicode round-trips, 250 schema/idempotency runs |
| `pico-qa` (`fuzz_corpus_suite` + `fuzz/`) | — | — | — | 5 | — | — | — | **PASS** | 500 mutated inputs/target; caught & fixed UTF-8 panic in `SettingsStore::load_or_recover` |
| `pico-qa` (`concurrency_suite`) | — | — | — | — | 4 | — | — | **PASS** | Barrier wake/mute races, hotplug/barge-in, unload/warmup, cancel/IPC replay |
| `pico-qa` (`security_suite`) | — | — | — | — | — | 3 | — | **PASS** | Auth/confirmation bypass, replay/oversized IPC, path/shell injection, legacy identifier scan |
| `pico-qa` (`e2e_suite`) | — | — | — | — | — | — | 2 | **PASS** | All 10 E2E scenarios (desktop uses deterministic test double on headless host) |

---

## 2. Baseline vs. Pico 2.0 Measured Benchmarks

| Metric | Baseline (`002c157`) | Pico 2.0 (`pico-v2` release) | Notes |
|---|---|---|---|
| `target/release/pico` size | `43,760,536 bytes` | `45,379,312 bytes` | Includes `pico-router`, `pico-stt`, `pico-platform-linux`, `pico-platform-windows` |
| `target/release/pico-gui` size | `4,531,256 bytes` | `5,082,032 bytes` | Includes native 17-section `SettingsView`, `SettingsBridge`, multi-monitor Halo |
| `pico --help` startup | `4.60 ms` | `4.52 ms` | Measured via `subprocess.run` on release binary |
| `pico-gui --help` startup | `3.38 ms` | `1.44 ms` | `-1.94 ms` |
| `PicoDeterministicRouter` 10k calls (debug) | N/A (new) | `28.52 ms` (`2.85 us/call`) | Bypasses LLM, embeddings, index, TTS |
| `test_benchmark_resource_profile` | **FAIL** (`1065.68 MB`) | **PASS** (`< 250 MB`) | Fixed eager ONNX load in bench runtime |
| `pico --log` cold IPC ready / idle RSS (headless) | `401.37 ms` / `71,520 KB` | `635.16 ms` / `87,256 KB` | `pico-stt::LazyModelLifecycle` wired into `pico-voice` & `pico-orchestrator` keeps heavy ASR models unloaded at startup (down from `931,200 KB` eager RSS) |
| Hardware audio / Bluetooth / Windows UIA | Unmeasured | Unmeasured | Linux container (`ALSA Host is down (112)`) |
