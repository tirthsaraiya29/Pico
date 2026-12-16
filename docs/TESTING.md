# Testing Guide

Run the full quality gate across all 22 workspace crates:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Test Suites (`crates/pico-qa` & Crate Suites)

- **Unit Tests:** Per-crate tests across `pico-core`, `pico-router`, `pico-tools`, `pico-decision`, `pico-privacy`, `pico-audio`, `pico-wake`, `pico-stt`, `pico-tts`, `pico-ui`, `pico-settings`, `pico-platform-*`, `pico-security`, `pico-voice`, `pico-orchestrator`.
- **Integration (`integration_suite`):** Cross-crate audio/privacy/Bluetooth, wake/privacy, STT/router bypass, decision/executor permissions, and IPC/Halo/settings sync.
- **Property-Based (`property_suite`):** Deterministic `SplitMix64` property tests (300 state-machine runs, 300 Unicode router round-trips, 250 schema/idempotency checks).
- **Fuzzing (`fuzz/` & `fuzz_corpus_suite`):** 5 `cargo-fuzz` targets and deterministic corpus regression tests.
- **Concurrency (`concurrency_suite`):** Barrier-synchronized wake/mute races, hotplug/barge-in, model unload/warmup, cancellation, and duplicate IPC replay.
- **Security (`security_suite`):** Confirmation bypass, replay/oversized IPC, path/shell injection, trace redaction, and repository scan for zero prohibited legacy assistant names or removed UI modes.
- **E2E & Benchmarks (`e2e_suite`, `benchmark_suite`):** 10 E2E scenarios and 10k-call deterministic router latency benchmark.

See [Test Coverage Matrix](TEST_COVERAGE_MATRIX.md) for measured results and host limitations.
