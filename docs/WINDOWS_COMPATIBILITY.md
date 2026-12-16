# Windows Compatibility

- **Supported Targets:** Windows 10 / 11 on `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`.
- **Audio (`crates/pico-audio` & `crates/pico-platform`):** Event-driven WASAPI capture/playback via `cpal` and Windows Core Audio endpoint control.
- **Desktop Automation (`crates/pico-platform-windows`):**
  - Foreground window & focused control inspection (`GetForegroundWindow`, `GetGUIThreadInfo`).
  - Unicode text insertion via `SendInput` (`KEYEVENTF_UNICODE`) and clipboard save/paste/restore for multiline or long payloads.
  - Window discovery (`EnumWindows`), process name resolution (`QueryFullProcessImageNameW`), and foreground activation (`SetForegroundWindow`) with postcondition `GetForegroundWindow` verification.
  - Minimize, maximize, restore, and `WM_CLOSE` window actions.
- **Manifest & DPI:** `packaging/windows/pico.manifest` declares `PerMonitorV2` DPI awareness and `asInvoker` execution level.
- **Host Verification Note:** Windows modules compile cleanly via `cfg(target_os = "windows")`, while live Win32 runtime execution requires a Windows host.
