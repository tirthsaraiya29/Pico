# Pico 2.0 Architecture

Local LLM inference is intentionally out of scope. Pico routes voice and desktop actions through deterministic rules, local Jev-2 System-1 scoring, and Skydive live steering.

## Workspace Crates (22 Members)

- **Core Contracts:** `crates/pico-core` (`PrivacyStateMachine`, routing contracts, `TypedToolRegistry` / `VerifiedTool`, versioned `IpcEnvelope` + `IpcReplayGuard`).
- **Routing & System-1:** `crates/pico-router` (`PicoDeterministicRouter`, Infina-inspired zero-key commands), `crates/pico-decision` (`HybridDecisionOrchestrator`, `ModelCapabilityRegistry`), `crates/pico-inference` (`system_one.rs` Jev-2 `Choice`/`Score`/`Noul` + A11y matching, calibration, ranking), `crates/pico-learning`, `crates/pico-memory`.
- **Tools & Security:** `crates/pico-tools` (`VerifiedToolExecutor`, `ToolRegistry`), `crates/pico-security` (`SecurityPolicy`, `PathSandbox`, `InputSanitizer`, `AuditLogger`).
- **Platform & Audio/Voice:** `crates/pico-platform`, `crates/pico-platform-windows`, `crates/pico-platform-linux`, `crates/pico-privacy` (`PrivacySupervisor`), `crates/pico-audio` (`AudioDeviceManager`, `plan_decoupled_audio_routing`, SPSC ring buffers), `crates/pico-wake`, `crates/pico-stt` (`DictationCleanup` and streaming endpointing), `crates/pico-tts`, `crates/pico-voice`.
- **UI, Settings & Runtime:** `crates/pico-ui` (`HaloController`), `crates/pico-settings` (`PicoSettings`, `SettingsStore`), `crates/pico-orchestrator` (`PicoRuntime`, `skydive.rs` live-steering loop, IPC server), `apps/pico-cli` (`pico`), `apps/pico-desktop` (`pico-gui`), `crates/pico-qa`.

## Routing Hierarchy

1. **Emergency Privacy Override** (`mute microphone`, `stop listening`): Immediate capture lease revocation.
2. **Infina-Inspired Zero-Key Deterministic Commands** (`type <text>`, `send it` / `enter`, `new line`, `open <app>` with multi-agent aliases, `copy`, `paste`, `minimize this window`, `scroll down`): Direct dispatch with no model warmup.
3. **Contextual Deterministic Commands** (`switch to <app>`, `search on this page for <query>`).
4. **Local Jev-2 System-1 Engine** (`Choice`, `Score`, `Noul` over tool candidates and AT-SPI2 / UIA accessibility-tree nodes).
5. **Skydive Multi-Step Execution** (`crates/pico-orchestrator/src/skydive.rs`): Cancel-linked steps with pause, resume, skip, abort, user-override pause, and sensitive-action confirmation.
6. **Explicit Clarification** when System-1 probability falls below threshold or intent is ambiguous.

## Local IPC Protocol

`pico` and `pico-gui` communicate over user-private local IPC (`$XDG_RUNTIME_DIR/pico-assistant-v2.sock` on Linux, `\\.\pipe\pico-assistant-v2-<user>` on Windows) using newline-delimited JSON frames (`MAX_IPC_FRAME_BYTES = 65536`), bearer token auth, `nonce`, and `timestamp_ms` validated by `IpcReplayGuard`.
