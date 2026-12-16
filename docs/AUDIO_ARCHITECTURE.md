# Audio Architecture

- **Decoupled Capture & Playback (`crates/pico-audio/src/routing.rs`):** Input and output device selection are planned independently via `plan_decoupled_audio_routing`.
- **Bluetooth A2DP Stereo Preservation:** When the active output device is a Bluetooth A2DP sink (`PreserveA2dpStereo` policy), Pico refuses to open the Bluetooth HFP/HSP hands-free microphone on that headset and instead selects an independent wired or built-in microphone. If no independent microphone exists, routing fails closed with an explicit `PicoError::Audio` error instead of silently degrading stereo playback.
- **Lock-Free Buffering & Drift Compensation:** Uses bounded single-producer single-consumer ring buffers (`spsc_ring_buffer`), chunked resampling (`resample_and_map_channels`), `ClockDriftCompensator` EMA rate tracking, and `HotplugRecoveryTracker` exponential backoff.
- **Signal Conditioning (`crates/pico-wake`):** NLMS `AcousticEchoCanceller` (referencing Pico TTS output), `NoiseSuppressor`, and `AdaptiveGainControl`.
