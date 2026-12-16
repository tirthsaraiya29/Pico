# Pico 2.0 — Test Coverage Matrix & Benchmark Comparison

**Branch:** `pico-v2`  
**Host:** Linux `x86_64` (ALSA `snd_pcm_open` returns `Host is down (112)` in this container; Windows Win32/WASAPI/UIA and physical Bluetooth hardware cannot be executed live on this host).

---

## 1. Crate & Suite Coverage Matrix

| Crate / Suite | Unit | Integration | Property | Fuzz | Concurrency | Security | E2E | Status | Host / Scope Notes |
|---|---|---|---|---|---|---|---|---|---|
| `pico-core` | 14 | Yes | Yes | Yes | Yes | Yes | Yes | **PASS** | Full state-machine, routing, IPC replay, tool-lifecycle contracts |
| `pico-router` | 4 | Yes | Yes | Yes | — | Yes | Yes | **PASS** | Priority 1–3 routing, Unicode/multiline, trace redaction |
| `pico-tools` | 39 | Yes | Yes | — | Yes | Yes | Yes | **PASS** | 11-step `VerifiedToolExecutor`, DAG, idempotency, rollback |
| `pico-decision` | 19 | Yes | — | Yes | Yes | Yes | — | **PASS** | Provider discovery, schema rejection, timeout/fallback, TTL unload |
| `pico-privacy` | 3 | Yes | Yes | — | Yes | Yes | Yes | **PASS** | `CaptureLease` revocation, `MicOff`, explicit software-wake opt-in |
| `pico-audio` | 12 | Yes | — | Yes | Yes | — | Yes | **PASS** | SPSC ringbuf, resampler, A2DP routing policy; live ALSA unmeasured (`Host is down`) |
| `pico-wake` | 3 | Yes | — | — | Yes | — | Yes | **PASS** | Single-utterance `Pico`, NLMS AEC, AGC, refractory, speaker verify |
| `pico-stt` | 1 | Yes | — | — | — | — | — | **PASS** | Streaming endpointing, post-processor, `LazyModelLifecycle` |
| `pico-tts` | 1 | Yes | — | — | Yes | — | Yes | **PASS** | Streaming sentences, pronunciation dict, `BargeInController` |
| `pico-ui` | 2 | Yes | Yes | — | — | — | — | **PASS** | `HaloController`, focus-safe (`false`), anchors, reduced-motion |
| `pico-settings` | 2 | Yes | — | Yes | — | — | Yes | **PASS** | 17 sections, atomic save, binary corruption recovery, import/export |
| `pico-platform` | 13 | — | — | — | — | — | Yes | **PASS** | Process matching, clipboard UTF-16, brightness, sysinfo |
| `pico-platform-linux` | 1 | — | — | — | — | — | — | **PASS** | Wayland/headless honest rejection; live X11/AT-SPI window injection unmeasured headless |
| `pico-platform-windows` | 1 | — | — | — | — | — | — | **PASS** | Compiles cross-OS; live Win32 `SendInput`/UIA/WASAPI **unmeasured on Linux host** |
| `pico-security` | 30 | Yes | — | — | — | Yes | — | **PASS** | Sandbox, sanitizer, policy, audit, voice auth |
| `pico-inference` / `learning` / `memory` | 23 | — | — | — | — | — | — | **PASS** | Calibration, ranking, trainer, SQLite memory & budget |
| `pico-voice` | 36 | — | — | — | — | — | — | **PASS** | VAD, Sherpa-ONNX KWS/STT benchmark, Piper/mock TTS |
| `pico-orchestrator` | 26 | — | — | — | — | — | Yes | **PASS** | 10 unit + 5 benchmark + 11 E2E turn tests |
| `pico-cli` / `pico-desktop` | 8 | — | — | — | — | — | — | **PASS** | Voice confirmation, palette WCAG, state, `SettingsBridge` |
| `pico-qa` (`integration_suite`) | — | 5 | — | — | — | — | — | **PASS** | Cross-crate audio/wake/STT/router/decision/tools/IPC/Halo |
| `pico-qa` (`property_suite`) | — | — | 3 | — | — | — | — | **PASS** | 300 state-machine runs, 300 Unicode round-trips, 250 schema/idempotency runs |
| `pico-qa` (`fuzz_corpus_suite` + `fuzz/`) | — | — | — | 5 | — | — | — | **PASS** | 500 mutated inputs/target; caught & fixed UTF-8 panic in `SettingsStore::load_or_recover` |
| `pico-qa` (`concurrency_suite`) | — | — | — | — | 4 | — | — | **PASS** | Barrier wake/mute races, hotplug/barge-in, unload/warmup, cancel/IPC replay |
| `pico-qa` (`security_suite`) | — | — | — | — | — | 3 | — | **PASS** | Auth/confirmation bypass, replay/oversized IPC, path/shell injection, zero `nudge`/legacy scan |
| `pico-qa` (`e2e_suite`) | — | — | — | — | — | — | 2 | **PASS** | All 10 E2E scenarios (desktop uses deterministic test double on headless host) |

---

## 2. Baseline vs. Pico 2.0 Measured Benchmarks

| Metric | Baseline (`002c157`) | Pico 2.0 (`pico-v2`) | Notes |
|---|---|---|---|
| `target/release/pico` size | `43,760,536 bytes` | `43,654,512 bytes` | `-106 KB` |
| `target/release/pico-gui` size | `4,531,256 bytes` | `4,924,328 bytes` | `+393 KB` (`pico-ui` + `pico-settings`) |
| `pico --help` startup | `4.60 ms` | `4.33 ms` | Faster CLI parse |
| `pico-gui --help` startup | `3.38 ms` | `1.38 ms` | `-2.00 ms` |
| `PicoDeterministicRouter` 10k calls (debug) | N/A (new) | `28.52 ms` (`2.85 us/call`) | Bypasses LLM, embeddings, index, TTS |
| `test_benchmark_resource_profile` | **FAIL** (`1065.68 MB`) | **PASS** (`< 250 MB`) | Fixed eager ONNX load in bench runtime |
| `pico --log` cold IPC ready / RSS (headless) | `401.37 ms` / `71,520 KB` | `1804.57 ms` / `931,200 KB` | `pico-voice` legacy runtime still eagerly loads `models/parakeet-tdt-0.6b-v2-int8` when present; `pico-stt::LazyModelLifecycle` wiring into `pico-orchestrator` queued for integration |
| Hardware audio / Bluetooth / Windows UIA | Unmeasured | Unmeasured | Linux container (`ALSA Host is down (112)`) |
