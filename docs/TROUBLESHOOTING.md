# Troubleshooting

- **No Audio Devices / ALSA `Host is down`:** Run `./scripts/install.sh --doctor` to verify `PipeWire`/`PulseAudio`/`ALSA` status. In headless containers without an active sound daemon, Pico falls back to IPC-only headless mode.
- **Bluetooth Headphones Switch to Low-Quality Call Audio:** Ensure `speakers_bluetooth.lock_bluetooth_a2dp_stereo = true` in Settings (§6) and that an independent built-in or USB microphone is connected.
- **Wayland Window/Typing Injection Rejected:** Wayland restricts cross-window input injection by design. `LinuxAutomationBackend` reports an explicit diagnostic instead of faking success; use an X11 session for cross-window `xdotool`/`wmctrl` automation.
- **Decision Model Endpoint Unavailable:** Check Settings (§9) `endpoint_url` and run Diagnostics (§15) health check. Deterministic commands (Priorities 1–3) continue working offline without any decision model.
- **Corrupt `settings.toml`:** `SettingsStore::load_or_recover` automatically backs up the corrupt file to `settings.toml.corrupt` and restores validated defaults.
