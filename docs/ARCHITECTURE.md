# Pico 2.0 Architecture

## Workspace Crates (22 Members)

- **Core Contracts:** `crates/pico-core` (`PrivacyStateMachine`, 6-priority routing contracts, `TypedToolRegistry` / `VerifiedTool`, versioned `IpcEnvelope` + `IpcReplayGuard`).
- **Routing & Intelligence:** `crates/pico-router` (`PicoDeterministicRouter`), `crates/pico-decision` (`HybridDecisionOrchestrator`, `OpenAiCompatibleProvider`, `ModelCapabilityRegistry`), `crates/pico-inference`, `crates/pico-learning`, `crates/pico-memory`.
- **Tools & Security:** `crates/pico-tools` (`VerifiedToolExecutor`, `ToolRegistry`), `crates/pico-security` (`SecurityPolicy`, `PathSandbox`, `InputSanitizer`, `AuditLogger`).
- **Platform & Audio/Voice:** `crates/pico-platform`, `crates/pico-platform-windows`, `crates/pico-platform-linux`, `crates/pico-privacy` (`PrivacySupervisor`), `crates/pico-audio` (`AudioDeviceManager`, `plan_decoupled_audio_routing`, SPSC ring buffers), `crates/pico-wake`, `crates/pico-stt`, `crates/pico-tts`, `crates/pico-voice`.
- **UI, Settings & Runtime:** `crates/pico-ui` (`HaloController`), `crates/pico-settings` (`PicoSettings`, `SettingsStore`), `crates/pico-orchestrator` (`PicoRuntime`, IPC server), `apps/pico-cli` (`pico`), `apps/pico-desktop` (`pico-gui`), `crates/pico-qa`.

## 6-Priority Hybrid Routing

1. **Emergency Privacy Override** (`mute microphone`, `stop listening`): Immediate capture lease revocation.
2. **Exact Deterministic Commands** (`copy`, `paste`, `minimize this window`, `scroll down`): Zero LLM/TTS overhead.
3. **Contextual Deterministic Commands** (`type <text>`, `switch to <app>`, `search on this page for <query>`).
4. **Lightweight Decision Model** (`OpenAiCompatibleProvider` with strict JSON schema validation, timeout, cancellation, and fallback).
5. **Advanced Reasoning Escalation** (`AdvancedReasoningProvider` for multi-step workflows).
6. **Explicit Clarification** when confidence is below threshold or intent is ambiguous.

## Local IPC Protocol

`pico` and `pico-gui` communicate over user-private local IPC (`$XDG_RUNTIME_DIR/pico-assistant-v2.sock` on Linux, `\\.\pipe\pico-assistant-v2-<user>` on Windows) using newline-delimited JSON frames (`MAX_IPC_FRAME_BYTES = 65536`), bearer token auth, `nonce`, and `timestamp_ms` validated by `IpcReplayGuard`.
