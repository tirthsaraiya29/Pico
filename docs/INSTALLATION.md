# Installation Guide

## 1. Linux Prerequisites & Source Install

### System Dependencies

Install Rust (`rustup`, 1.88+) and native audio, Wayland/X11, accessibility, and TTS packages for your distribution:

- **Fedora / RHEL:**
  ```bash
  sudo dnf install -y gcc gcc-c++ make cmake pkgconf-pkg-config \
    pipewire wireplumber alsa-lib-devel wayland-devel libxkbcommon-devel \
    at-spi2-core dbus xdotool wmctrl espeak-ng
  ```
- **Debian / Ubuntu:**
  ```bash
  sudo apt-get update && sudo apt-get install -y build-essential cmake pkg-config \
    pipewire wireplumber libasound2-dev libwayland-dev libxkbcommon-dev \
    at-spi2-core dbus xdotool wmctrl espeak-ng
  ```
- **Arch Linux:**
  ```bash
  sudo pacman -S --needed base-devel cmake pkgconf \
    pipewire wireplumber alsa-lib wayland libxkbcommon \
    at-spi2-core dbus xdotool wmctrl espeak-ng
  ```

### Build & Install (`pico` & `pico-gui`)

1. Run environment diagnostics:
   ```bash
   ./scripts/install.sh --doctor
   ```
2. Build and install optimized release binaries (`pico` and `pico-gui`) into `~/.local/bin`:
   ```bash
   ./scripts/install.sh --release
   ```
   When installing from an extracted release `.tar.gz` archive, run `./install.sh --from-archive` inside the extracted folder.
   The installer preserves existing `~/.config/pico/pico.toml` configuration, templates `ExecStart` with the resolved prefix into `~/.config/systemd/user/pico.service`, installs desktop autostart entries, and runs `systemctl --user daemon-reload && systemctl --user enable --now pico.service` when an active systemd user session is present.
3. To uninstall (disabling the user service first while preserving user config):
   ```bash
   ./scripts/install.sh --uninstall
   ```

Packaging specifications for `DEB`, `RPM`, `AppImage` (`appimagetool` required for final bundling), and portable `TAR.GZ` are located under `packaging/linux/`.

---

## 2. Windows 11 Prerequisites & Source Install

1. Install **Rust (`rustup`, 1.88+)** and **Visual Studio 2022 Build Tools** with the **Desktop development with C++ (`VCTools`)** workload and **Windows 11 SDK**.
2. Build and install from source:
   ```bat
   scripts\build.bat --release
   ```
   Binaries (`pico.exe` and `pico-gui.exe`) are installed to `%LOCALAPPDATA%\Programs\Pico\` with automatic `.bak` rollback on copy failure and configuration preserved in `%APPDATA%\Pico\pico.toml`.
3. To uninstall:
   ```bat
   scripts\build.bat --uninstall
   ```

---

## 3. Models, Configuration & Permissions

- **Primary configuration:** `configs/pico.toml` (copied on first install to `~/.config/pico/pico.toml` on Linux or `%APPDATA%\Pico\pico.toml` on Windows).
- **Wake-word model (`data/wakeword/sherpa-kws`):** Downloaded and verified automatically on first run or explicitly via:
  ```bash
  pico --config ~/.config/pico/pico.toml --setup-wakeword
  ```
- **Speech recognition (STT):** `stt_engine = "auto"` loads models lazily via `LazyModelLifecycle` (zero startup ONNX bloat). Place local Sherpa-ONNX models under `models/` (for example `models/parakeet-tdt-0.6b-v2-int8` or `models/moonshine-tiny-en-int8`), or set `PICO_WHISPER_BIN` and `PICO_WHISPER_MODEL` for `whisper-cli` fallback.
- **Speech synthesis (TTS):** `tts_engine = "auto"` uses local Piper (place the `piper` binary and `.onnx` voice model under `~/.local/share/pico/` or `PATH`) and falls back to WinRT/SAPI on Windows or `espeak-ng` on Linux.
- **Linux Desktop / Wayland Permissions:**
  - Ensure the AT-SPI2 accessibility bus (`org.a11y.Bus`) is active for X11 focused-control inspection and text readback verification.
  - On Wayland, cross-window keyboard injection requires explicit user approval via the `org.freedesktop.portal.Desktop` (`RemoteDesktop` / `GlobalShortcuts`) prompt; when denied or unavailable, Pico returns a structured `WaylandRestriction` / `PermissionDenied` error instead of faking input.

---

## 4. End-to-End Smoke Test

```bash
# 1. Verify environment & binaries
./scripts/install.sh --doctor
pico --doctor

# 2. Start daemon & verify IPC socket readiness
pico --log

# 3. Launch native companion & 17-section Settings (Ctrl+7 or Prefs tab)
pico-gui

# 4. Run full workspace test suite (from source checkout)
cargo test --workspace --all-features
```
