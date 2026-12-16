# Pico Wake Word

Pico activates on a single `"Pico"` utterance without requiring repetition.

- **Privacy First:** Microphone capture is disabled in `MicOff` and `EmergencyMuted`. Software wake mode requires explicit user opt-in.
- **Single Capture Stream:** Audio is conditioned through `pico-wake` (NLMS echo cancellation, noise suppression, adaptive gain control) and gated by `FalseActivationGuard` and optional `SpeakerVerifier`.
- **Visual Indicator:** Wake activation renders exclusively through the focus-safe `Halo` overlay (`crates/pico-ui`).
