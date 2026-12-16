# Privacy Architecture

- **Privacy State Machine (`crates/pico-core/src/privacy.rs`):** Enforces 8 strict states: `MicOff`, `HardwareWakeArmed`, `SoftwareWakeArmed`, `Listening`, `Processing`, `Speaking`, `EmergencyMuted`, `Error`.
- **Device-Level `MicOff` Enforcement (`crates/pico-privacy`):** `PrivacySupervisor::acquire_capture_lease()` issues a `CaptureLease` bound to an atomic `capture_epoch`. Calling `enforce_mic_off()` or `emergency_mute()` increments the epoch immediately so open capture streams drop their handles.
- **Emergency Mute Preemption:** `emergency_mute()` preempts any active state (including `Listening`, `Processing`, `Speaking`, and `Error`). Exiting `EmergencyMuted` requires an explicit `clear_emergency_mute()` call which lands strictly in `MicOff` (never auto-arming the microphone).
- **Explicit Software Wake Opt-In:** `arm_software_wake()` fails closed unless the user has explicitly opted in.
- **Zero-Recording & Trace Redaction:** `DecisionTrace` and `ExecutionReceipt` redact sensitive user payloads (e.g., typed text and search queries) and never persist raw microphone audio.
