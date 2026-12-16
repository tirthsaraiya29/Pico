# Known Limitations

1. **Wayland Cross-Window Automation:** Wayland compositors restrict arbitrary cross-window keystroke injection and focus stealing; `pico-platform-linux` fails closed with an explicit error on Wayland rather than faking success.
2. **Hardware Wake Offload:** `HardwareWakeCapability::detect()` reports `supported: false` on standard Linux PipeWire/ALSA and unsigned Windows drivers; single-utterance `"Pico"` software wake requires explicit user opt-in.
3. **Host-Unverified Targets on Linux x86_64:** Windows Win32/WASAPI/UIA runtime execution, `aarch64` (`ARM64`) native hardware tests, and physical Bluetooth A2DP/HFP headset switching were not executed live on this headless Linux `x86_64` container.
4. **Legacy `pico-voice` Eager Model Load:** While `pico-stt::LazyModelLifecycle` and `OpenAiCompatibleProvider::unload_if_idle` are implemented and unit-tested, `pico-orchestrator`'s legacy `pico-voice` pipeline still loads `models/parakeet-tdt-0.6b-v2-int8` eagerly when present on disk.
5. **WebView Host Wiring:** `apps/pico-desktop/ui/index.html` and `app.js` implement the 17-section Settings UI and onboarding controls via `window.picoSettingsBridge.update`, awaiting WebView host embedding alongside the `softbuffer` companion window.
