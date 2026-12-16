# Changelog

## Pico 2.0 (`pico-v2`)

### Added
- `crates/pico-core`: `PrivacyStateMachine` (8 strict states + atomic emergency mute), 6-priority 3-path routing contracts, `TypedToolRegistry` / `VerifiedTool` / `ExecutionPlan` DAG / `ExecutionReceipt`, and `IpcReplayGuard` (nonce + timestamp skew).
- `crates/pico-router`: Priority 1–3 `PicoDeterministicRouter` bypassing LLM, embeddings, tool indexing, and TTS, with redacted `DecisionTrace`.
- `crates/pico-tools`: 11-step `VerifiedToolExecutor` with schema/permission/precondition/postcondition checks, `IdempotencyGuard`, timeouts, cancellation, and `TransactionalTool` rollback.
- `crates/pico-platform-windows` & `crates/pico-platform-linux`: Native `DesktopAutomationBackend` implementations with postcondition focus verification and honest Wayland diagnostics.
- `crates/pico-privacy` & `crates/pico-audio/src/routing.rs`: `PrivacySupervisor` (`CaptureLease` revocation) and decoupled audio routing with Bluetooth A2DP stereo protection.
- `crates/pico-wake`, `crates/pico-stt`, `crates/pico-tts`: Single-utterance `"Pico"` wake frontend (NLMS AEC, NS, AGC, refractory guard, speaker verification), streaming STT with endpointing & lazy lifecycle, and streaming TTS with pronunciation dictionary & atomic `BargeInController`.
- `crates/pico-decision`: `OpenAiCompatibleProvider`, `ModelCapabilityRegistry`, `validate_output_against_tools`, `SessionContextResolver`, `DecisionCache`, and `HybridDecisionOrchestrator`.
- `crates/pico-ui` & `crates/pico-settings`: Redesigned focus-safe `HaloController`, `PicoSettings` (17 sections, atomic TOML persistence, binary corruption recovery), `SettingsBridge`, and onboarding + 17-section UI (`apps/pico-desktop/ui/`).
- `crates/pico-qa`, `fuzz/`, `packaging/`, `scripts/`: Integration, property, fuzz, concurrency, security, E2E, benchmark suites, `docs/TEST_COVERAGE_MATRIX.md`, Linux/Windows packaging, `scripts/install.sh`, `scripts/build.bat`, `scripts/release.sh`.

### Removed
- Removed the legacy top-edge activation UI mode and all associated state, IPC, and CSS/HTML constructs across `apps/pico-desktop`, site assets, and documentation.
