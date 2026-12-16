# Voice Pipeline

Pico's voice pipeline connects:
1. **Privacy & Audio (`pico-privacy`, `pico-audio`):** `CaptureLease` enforces `MicOff` and `EmergencyMuted`; `plan_decoupled_audio_routing` preserves Bluetooth A2DP stereo output.
2. **Wake Detection (`pico-wake`):** Single-utterance `"Pico"` detection with NLMS AEC, noise suppression, AGC, refractory guard, and optional speaker verification.
3. **Streaming STT (`pico-stt`, `pico-voice`):** Silence endpointing, proper-noun/punctuation post-processing, and `LazyModelLifecycle`.
4. **Streaming TTS & Barge-In (`pico-tts`, `pico-voice`):** Sentence-chunked synthesis, pronunciation dictionary, and immediate `BargeInController` epoch invalidation.
5. **Halo UI (`pico-ui`):** Focus-safe `Idle`, `Listening`, `Thinking`, `Speaking`, `Muted`, and `Error` states.
