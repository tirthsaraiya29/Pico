# Voice Pipeline

Pico's voice pipeline is local-first with no LLM inference in the loop:

1. **Privacy & Audio (`pico-privacy`, `pico-audio`):** `CaptureLease` enforces `MicOff` and `EmergencyMuted`; `plan_decoupled_audio_routing` preserves Bluetooth A2DP stereo output.
2. **Wake Detection & Push-to-Talk (`pico-wake`):** Single-utterance `"Pico"` detection with NLMS AEC, noise suppression, AGC, refractory guard, and optional speaker verification, plus Push-to-Talk fallback.
3. **Two-Stage Streaming STT (`pico-stt`, `pico-voice`):** Silence endpointing produces live partial transcripts, then final transcripts run through `DictationCleanup` to remove filler words and resolve inline self-corrections (for example, `"Monday, oh actually no, Tuesday"`).
4. **Routing & Steering (`pico-router`, `pico-inference`, `pico-orchestrator`):** Emergency privacy and Infina-inspired zero-key commands (`type`, `send it`/`enter`, `new line`, `open [app]` with multi-agent aliases) run deterministically. Remaining utterances score via local Jev-2 System-1 (`Choice`, `Score`, `Noul` + AT-SPI2/UIA matching). Multi-step execution runs under Skydive live steering (`Pause`, `Resume`, `Skip`, `Abort`).
5. **Streaming TTS & Barge-In (`pico-tts`, `pico-voice`):** Sentence-chunked synthesis, pronunciation dictionary, and immediate `BargeInController` epoch invalidation.
6. **Halo UI (`pico-ui`):** Focus-safe `Idle`, `Listening`, `Thinking`, `Speaking`, `Muted`, and `Error` states.
