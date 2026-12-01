# Installing Pico

Pico's source installers bootstrap the supported compiler toolchain and native dependencies, build the locked Rust workspace, provision the pinned CPython 3.12 wake-word runtime in a private per-install environment, and install the application for the current user. They are designed to be safe on machines that already have commands, application directories, service files, or user configuration with similar names.

## One-command installation

### Windows 10/11

From a fresh Pico checkout, open PowerShell and run:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
```

Or double-click `Run-Pico.bat`.

The installer uses Windows Package Manager (`winget`) to install Rustup and Visual Studio 2022 Build Tools with the C++ workload when missing. It installs stable Rust plus `rustfmt` and `clippy`, validates the minimum supported compiler version, initializes the Visual Studio developer environment so `cl.exe` and `link.exe` are available to Cargo, and builds `pico-cli.exe` and `pico-desktop.exe` using the committed lockfile.

The default application directory is `%LOCALAPPDATA%\Programs\Pico`. A least-privilege Scheduled Task named `Pico Assistant (User)` starts Pico in the signed-in user's interactive session. It does not run as LocalSystem. Visual Studio Build Tools may request UAC elevation. `winget` / Microsoft App Installer must be available.

To choose another install directory:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 -InstallDir "$env:LOCALAPPDATA\Programs\Pico-Dev"
```

### Linux (Debian/Ubuntu, Fedora, Arch, openSUSE)

From a logged-in desktop session:

```bash
bash install.sh
```

The installer detects apt, dnf, pacman or zypper and installs the required C/C++ compiler, `pkg-config`, ALSA development headers, CMake, Wayland and XKB development headers, the `espeak-ng` local speech-synthesis fallback, curl and CA certificates. It asks for sudo only for operating-system package installation. On Arch, it uses `pacman -Syu` to avoid unsafe partial upgrades, so the normal full system update may run. It bootstraps the official Rustup binary over HTTPS, installs stable Rust with `rustfmt` and `clippy`, and builds with `cargo build --locked --release`.

The default paths are:

| Purpose | Location |
|---|---|
| Application binaries | `~/.local/lib/pico/` |
| Dedicated launcher | `~/.local/lib/pico/bin/pico-assistant` |
| Configuration | `~/.config/pico/pico.toml` |
| User service | `~/.config/systemd/user/pico-assistant.service` |
| Desktop autostart | `~/.config/autostart/pico.desktop` |

Launch the desktop companion directly:

```bash
~/.local/lib/pico/bin/pico-assistant
```

**Pico deliberately does not create or overwrite `~/.local/bin/pico`, `pico-cli`, or `pico-desktop`.** This avoids collisions with an existing command or a directory already in your PATH. The launcher lives inside Pico's dedicated application directory, and the desktop entry uses its absolute path. Your existing commands are left untouched.

Choose a different installation directory if the default already contains unrelated files:

```bash
PICO_INSTALL_DIR="$HOME/.local/opt/pico" bash install.sh
```

The installer provisions CPython 3 and pip/venv support, installs pinned Sherpa-ONNX CPU packages into `.runtime`, copies the isolated wake worker, then enables a `systemd --user` service and a desktop-session autostart entry. The daemon starts after user login, not before the login screen; microphone and desktop audio access belong to the logged-in user. A working systemd user manager and graphical session are required.

## Upgrade and collision handling

- A Pico-owned installation is identified by its installer manifest. The installer also recognises the previous complete Pico layout so existing installs can be upgraded.
- Existing configuration is preserved; the default configuration is copied only when no user configuration exists.
- Existing unrelated files in the install directory are never silently overwritten. If Pico cannot verify ownership, installation stops with the exact conflicting path and tells you how to select a separate directory.
- Existing user services and desktop autostart entries are checked before replacement. Unrelated entries are not taken over.
- Linux application binaries, launcher and integration files are staged and atomically replaced. If systemd activation fails, the previous files are restored.
- Existing commands in `~/.local/bin` are not used as Pico installation targets. The installer does not change your shell PATH.

## What gets installed

- Stable Rust toolchain, `rustfmt`, and `clippy`.
- Isolated CPython 3.12 runtime with pinned Sherpa-ONNX neural keyword spotting dependencies.
- Pretrained wake model downloaded on first daemon startup; no personal wake samples are collected.
- Native build dependencies from the distribution's package manager or Microsoft's Visual Studio Build Tools package. Linux also installs `espeak-ng` as the local speech-synthesis fallback.
- `pico-cli` headless runtime and `pico-desktop` companion.
- Per-user startup integration; Pico itself is not installed as a privileged root or SYSTEM service.

The installer does not download prebuilt Pico binaries or optional speech-to-text models. The pretrained wake model is downloaded and validated during installation; personal wake-reference recordings are not required. It does not silently broaden filesystem permissions. Review `security.allowed_directories` and `security.blocked_directories` before granting additional file access.

## Uninstall

Windows:

```powershell
& "$env:LOCALAPPDATA\Programs\Pico\Uninstall-Pico.ps1"
```

Linux:

```bash
~/.local/lib/pico/uninstall.sh
```

The uninstallers verify Pico's install marker or recognised legacy layout before deleting anything. They remove only Pico-owned startup integration and executables. Existing unrelated commands are preserved. If you selected a custom Windows install directory, run the `Uninstall-Pico.ps1` copied into that directory; it resolves its own install path from the marker.

Use `-PurgeData` (Windows) or `--purge-data` (Linux) only when you intentionally want to delete local configuration, wake references, logs and other stored data. For a custom `PICO_INSTALL_DIR`, set the same variable when running the Linux uninstaller, for example: `PICO_INSTALL_DIR="$HOME/.local/opt/pico" "$HOME/.local/opt/pico/uninstall.sh"`.

## Troubleshooting

- **A path already exists:** do not delete it blindly. Choose a separate path using `-InstallDir` on Windows or `PICO_INSTALL_DIR` on Linux.
- **Linux service manager unavailable:** run the installer from a logged-in desktop session where `systemctl --user show-environment` works.
- **Package installation denied:** approve the normal OS package-manager or UAC prompt, then rerun the installer.
- **Rust/C++ prerequisites were just installed:** if Windows reports that a compiler is still unavailable, reboot or open a fresh PowerShell window and rerun.
- **Pico does not start:** inspect `systemctl --user status pico-assistant.service` and `journalctl --user -u pico-assistant.service` on Linux, or Task Scheduler and the Pico install directory on Windows.

## Security and limitations

- Rust is installed from the official Rust distribution through Rustup. Windows native build tools come from Microsoft's Visual Studio Build Tools package; Linux dependencies come from configured distribution repositories.
- Package installation may require administrator approval. Pico's runtime itself remains least-privilege and per-user.
- Shell execution and other sensitive operations remain governed by Pico's security policy and confirmation requirements.
- This is a source installer, not yet a signed release-package installer. Signed, checksum-verified release artifacts should be introduced with official Pico release binaries.

## Project website

[https://tirthsaraiya29.github.io/Pico/](https://tirthsaraiya29.github.io/Pico/)
