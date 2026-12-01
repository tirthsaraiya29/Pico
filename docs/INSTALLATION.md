# Installing Pico

Pico provides one-command source installers for Windows and common Linux distributions. Start from a fresh checkout; the installer bootstraps the supported toolchain and native build prerequisites, compiles the locked Rust workspace, and installs Pico for the current user.

## One-command installation

### Windows 10/11 (PowerShell)

Open PowerShell in the Pico checkout and run:

```powershell
.\install.ps1
```

The installer uses Windows Package Manager (`winget`) to install Rustup and Visual Studio 2022 Build Tools with the C++ workload when they are missing. Visual Studio's machine-level installer may request UAC elevation. It then installs the stable Rust toolchain plus `rustfmt` and `clippy`, builds `pico-cli.exe` and `pico-desktop.exe` with `--locked`, and installs them under `%LOCALAPPDATA%\Programs\Pico`.

It creates `Pico.cmd` and registers a least-privilege Scheduled Task named `Pico Assistant (User)` for the current user's logon. The task runs in the interactive user session (never as LocalSystem), preserving microphone permissions and access to the user's audio stack. Windows Package Manager (`App Installer`) must be available. If it is not, install/update App Installer from Microsoft Store and rerun.

### Linux (Debian/Ubuntu, Fedora, Arch, openSUSE)

From a logged-in desktop session, run:

```bash
chmod +x install.sh && ./install.sh
```

The installer detects the package manager and installs the compiler toolchain, `pkg-config`, curl/CA certificates and ALSA development headers using apt, dnf, pacman or zypper. It asks for sudo only when system packages are missing. It then bootstraps the official Rustup binary for supported Linux architectures, installs stable Rust with `rustfmt` and `clippy`, and builds Pico using the committed `Cargo.lock`.

Pico is installed under `~/.local/lib/pico`, configuration under `~/.config/pico/pico.toml`, and launch links under `~/.local/bin`. It enables a `systemd --user` service named `pico-assistant.service` and creates a desktop-session autostart entry for the companion. The daemon starts at user login, not before the login screen; this is intentional because microphone and desktop audio access belong to the logged-in user. A working systemd user manager and graphical session are required.

## What the installer changes

- Installs missing operating-system build prerequisites through the host's native package manager.
- Installs/updates the stable Rust toolchain and the `rustfmt` and `clippy` components.
- Builds `pico-cli` and `pico-desktop` from source with `cargo build --locked --release`.
- Installs binaries and per-user startup integration without granting Pico elevated runtime privileges.
- Preserves existing user configuration during upgrades.

The installer does not download prebuilt Pico binaries, fetch speech models, or silently grant Pico additional filesystem permissions. Local speech models and wake-reference enrollment remain optional user-managed setup steps.

## Uninstall

Windows:

```powershell
& "$env:LOCALAPPDATA\Programs\Pico\Uninstall-Pico.ps1"
```

Linux:

```bash
~/.local/lib/pico/uninstall.sh
```

Use `-PurgeData` (Windows) or `--purge-data` (Linux) only when you intentionally want to delete local configuration, wake references, logs and other stored data.

## Security and limitations

- Rust is installed from the official Rust distribution via Rustup. Windows native build tools are installed through Microsoft's Visual Studio Build Tools package; Linux dependencies are installed from the configured distribution repositories.
- Windows C++ Build Tools may require administrator approval and can take several minutes to install. Linux package installation may request the user's sudo password.
- Existing `configs/pico.toml` is preserved. Review `security.allowed_directories` and `security.blocked_directories` before granting access to additional locations.
- Shell execution and other sensitive operations remain governed by Pico's security policy and confirmation requirements.
- Startup is per-user after sign-in, not a privileged pre-login system service.
- This is a source installer, not yet a signed release-package installer. Signed, checksum-verified release artifacts should be introduced with official Pico release binaries.
