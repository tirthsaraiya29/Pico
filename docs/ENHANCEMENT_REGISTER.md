# Pico 2.0 — Enhancement & Defect Register

This register tracks genuine P0/P1 defects and architectural gaps discovered during the Phase 1 audit of `pico-v2` (`002c157`).

---

## ENH-001 (P0): Unbounded Working-Set Growth During Repeated Decision Evaluation
- **Evidence:** `cargo test --workspace --no-fail-fast` failed `pico-orchestrator` `benchmark_test::test_benchmark_resource_profile` ([`crates/pico-orchestrator/tests/benchmark_test.rs`](file:///home/tirth/Downloads/Projects/Pico/crates/pico-orchestrator/tests/benchmark_test.rs#L670-L721)): working set grew from `29.65 MB` to `1065.68 MB` (`+1036.03 MB`) across 500 `decision.decide(q)` calls, exceeding the `250.0 MB` budget.
- **Risk:** Long-running `pico` daemon will exhaust host RAM during normal desktop usage.
- **Acceptance Criteria:** 500 consecutive `decision.decide` calls complete within `< 250.0 MB` working set with `test_benchmark_resource_profile` passing consistently.

## ENH-002 (P0): Missing Formal Privacy & Product State Machine in `pico-core`
- **Evidence:** [`crates/pico-core/src/lib.rs`](file:///home/tirth/Downloads/Projects/Pico/crates/pico-core/src/lib.rs) and [`crates/pico-core/src/events.rs`](file:///home/tirth/Downloads/Projects/Pico/crates/pico-core/src/events.rs) have no state machine enforcing `MicOff`, `HardwareWakeArmed`, `SoftwareWakeArmed`, `Listening`, `Processing`, `Speaking`, `EmergencyMuted`, `Error`, nor atomic emergency-mute preemption.
- **Risk:** Capture or wake-word listening can continue after a privacy mute request or transition into invalid states concurrently.
- **Acceptance Criteria:** `pico-core` provides a validated state machine with atomic transitions, emergency mute preemption from any state, and unit tests covering valid/invalid transitions and preemption.

## ENH-003 (P0): Missing 3-Path Routing Contract in `pico-core`
- **Evidence:** [`crates/pico-decision/src/engine.rs`](file:///home/tirth/Downloads/Projects/Pico/crates/pico-decision/src/engine.rs#L113-L197) routes all requests through `IntentClassifier` -> `MemoryStore` -> `ToolIndex` without a Priority 1 emergency privacy path or Priority 2–3 deterministic command router bypassing inference/indexing/TTS.
- **Risk:** Predictable desktop commands ("mute microphone", "type hello", "pause") incur unnecessary memory/index/inference overhead and latency.
- **Acceptance Criteria:** `pico-core` defines the 6-tier priority routing contract (Emergency Privacy, Exact Deterministic, Contextual Deterministic, Lightweight Decision Model, Advanced Reasoning Escalation, Explicit Clarification) with pluggable decision-model provider traits and strict schema/budget/timeout/cancellation contracts.

## ENH-004 (P0): Tool Trait Lacks Verified Execution Lifecycle, Versioning, and Rollback
- **Evidence:** [`crates/pico-core/src/traits.rs`](file:///home/tirth/Downloads/Projects/Pico/crates/pico-core/src/traits.rs#L16-L31) defines `Tool` with only `name`, `description`, `parameters_schema`, `permission_tier`, and `execute`.
- **Risk:** No output schema validation, no precondition/postcondition verification, no idempotency keys for bounded retries, no transactional rollback, and no privacy-redacted `ExecutionReceipt`.
- **Acceptance Criteria:** `pico-core` defines typed tool metadata (ID + semver, input/output schemas, independent permission descriptors), precondition/postcondition traits, bounded retry + idempotency policy, timeout/cancellation handle, transactional rollback trait, dependency-aware plan step types, structured recovery hints, and `ExecutionReceipt`.

## ENH-005 (P0): IPC Envelope Lacks Nonce & Replay Protection
- **Evidence:** [`crates/pico-core/src/ipc.rs`](file:///home/tirth/Downloads/Projects/Pico/crates/pico-core/src/ipc.rs#L82-L87) defines `IpcEnvelope` with `protocol` and `token`, without a request `nonce`, `timestamp_ms`, or replay window validator.
- **Risk:** Captured local IPC frames within a daemon session could be replayed without detection.
- **Acceptance Criteria:** `IpcEnvelope` includes versioned replay-protection headers (`nonce`, `timestamp_ms`) and a bounded replay-cache validator rejecting stale, duplicate, or unauthenticated frames.

## ENH-006 (P1): `WakeUiMode::Nudge` Still Implemented in `pico-desktop` and Docs
- **Evidence:** [`apps/pico-desktop/src/state.rs`](file:///home/tirth/Downloads/Projects/Pico/apps/pico-desktop/src/state.rs#L15-L36), [`apps/pico-desktop/src/main.rs`](file:///home/tirth/Downloads/Projects/Pico/apps/pico-desktop/src/main.rs#L783), and 6 doc/site files (`docs/ARCHITECTURE.md`, `docs/VOICE_PIPELINE.md`, `docs/WAKE_WORD.md`, `WAKE_WORD.md`, `PROJECT_STATUS.md`, `docs/index.html`, `site/index.html`).
- **Risk:** Violates Spec §1.4 & §4.66 requiring complete removal of `nudge`.
- **Acceptance Criteria:** Zero `Nudge` UI variants, rendering branches, or documentation references remain; Halo is the sole activation UI.

## ENH-007 (P1): Workspace Dependency Drift (`colored` Warning & Duplicated `windows`)
- **Evidence:** [`Cargo.toml`](file:///home/tirth/Downloads/Projects/Pico/Cargo.toml#L71) emits `warning: unused workspace dependency colored` on every `cargo` invocation; `windows = "0.101"` is declared separately in `pico-platform`, `pico-orchestrator`, and `pico-desktop`.
- **Risk:** `cargo clippy -- -D warnings` or strict manifest checks can fail on workspace warnings, and dependency versions can drift across crates.
- **Acceptance Criteria:** `Cargo.toml` removes unused `colored` and centralizes shared workspace dependencies cleanly with zero workspace warnings.

## ENH-008 (P1): Stale Python ASR References in `test.bat` and `docs/INSTALLATION.md`
- **Evidence:** [`test.bat`](file:///home/tirth/Downloads/Projects/Pico/test.bat#L17) runs `[4/4] Validating Python ASR helper scripts...` and [`docs/INSTALLATION.md`](file:///home/tirth/Downloads/Projects/Pico/docs/INSTALLATION.md#L61-L75) documents CPython 3.12 Sherpa-ONNX setup, despite Python ASR files having been removed.
- **Risk:** Windows test script fails or misleads contributors and users.
- **Acceptance Criteria:** `test.bat` and `docs/INSTALLATION.md` accurately reflect the native Rust implementation.
