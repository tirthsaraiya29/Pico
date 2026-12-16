# Installation Guide

## Linux (Source Installer & Packages)

1. Run environment diagnostics:
   ```bash
   ./scripts/install.sh --doctor
   ```
2. Build and install optimized release binaries (`pico` and `pico-gui`) into `~/.local/bin`:
   ```bash
   ./scripts/install.sh --release
   ```
   The installer preserves existing `~/.config/pico/pico.toml` configuration and installs desktop autostart + `systemd --user` unit (`pico.service`) when `systemctl` is available.
3. To uninstall (preserving user config):
   ```bash
   ./scripts/install.sh --uninstall
   ```

Packaging specifications for `DEB`, `RPM`, `AppImage`, and portable `TAR.GZ` are located under `packaging/linux/`.

## Windows (Source Build & Installer)

1. Ensure Rust (`rustup`) and MSVC Build Tools are installed.
2. Build and install from source:
   ```bat
   scripts\build.bat --release
   ```
   Binaries are installed to `%LOCALAPPDATA%\Programs\Pico\` with automatic `.bak` rollback on copy failure and config preservation in `%APPDATA%\Pico\pico.toml`.
3. To uninstall:
   ```bat
   scripts\build.bat --uninstall
   ```
