# Linux Compatibility

- **Architectures:** `x86_64` and `aarch64` (`ARM64`).
- **Audio Stack:** `pico-audio` detects `PipeWire` (`wpctl`/`pw-cli`), `PulseAudio` (`pactl`), and `ALSA` (`/dev/snd`).
- **Display Servers (`crates/pico-platform-linux`):**
  - **X11:** Supports active window inspection (`xdotool`), window listing/focusing (`wmctrl`) with postcondition verification, Unicode/multiline typing (via clipboard save/paste/restore), and scroll/edit shortcuts.
  - **Wayland:** Cross-window input injection and arbitrary foreground window hijacking are restricted by the Wayland security model. `LinuxAutomationBackend` detects Wayland (`WAYLAND_DISPLAY` / `XDG_SESSION_TYPE=wayland`) and returns an explicit `PicoError::Platform` diagnostic rather than faking success.
- **Desktop Environments & Service Managers:** Supports GNOME, KDE, and generic XDG desktops via `packaging/linux/pico.desktop` (`~/.config/autostart/pico.desktop`) and `systemd --user` (`packaging/linux/pico.service`), with automatic fallback to non-systemd desktop autostart.
- **Notifications:** Uses `notify-send` / D-Bus desktop notifications.
