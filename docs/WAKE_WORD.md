# Wake-Word Architecture

- **Single-Utterance Activation:** Pico activates on a single `"Pico"` utterance (`CANONICAL_WAKE_PHRASE = "Pico"`). Users never need to repeat the wake phrase.
- **Frontend Processing (`crates/pico-wake`):**
  1. `AcousticEchoCanceller` subtracts active TTS playback reference from microphone input.
  2. `NoiseSuppressor` tracks background noise floor and gates sub-floor energy.
  3. `AdaptiveGainControl` normalizes speech RMS within bounded `[0.25, 8.0]` gain.
  4. `FalseActivationGuard` enforces a refractory window and minimum SNR ratio.
  5. `SpeakerVerifier` optionally compares an enrolled 8-band `VoicePrint` via cosine similarity.
- **Hardware vs. Software Wake:** `HardwareWakeCapability::detect()` probes hardware keyword-spotting availability honestly without faking support when OEM DSP offload is unavailable.
- **UI Treatment:** Wake activation renders exclusively through the focus-safe `Halo` overlay (`crates/pico-ui`).
