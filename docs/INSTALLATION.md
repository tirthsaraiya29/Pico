# Installing Pico

Pico currently installs from a source checkout. The installers build the release binaries locally with the committed `Cargo.lock`; they do not download executable binaries or run with administrator/root privileges.

## Requirements

- Rust stable 1.88 or newer, including Cargo.
- Windows: the Rust MSVC toolchain and Visual Studio C++ Build Tools.
- Linux: `pkg-config` and ALSA development headers (`libasound2-dev` on Debian/Ubuntu, `alsa-lib-devel` on Fedora).
- An active desktop user session is required for microphone access and the companion window.
- Local speech-recognition models are optional and are not downloaded by the installer.

## Windows

Open PowerShell in the Pico checkout and run:

```powershell
Set-ExecutionPolicy -Scope Process RemoteSigned
.\install.ps1
```

The installer builds `pico-cli.exe` and `pico-desktop.exe`, then installs them under `%LOCALAPPDATA%\Programs\Pico`. It creates `Pico.cmd` and registers a least-privilege Scheduled Task named `Pico Assistant (User)` for the current user's logon. The task runs as the interactive user, not LocalSystem, so microphone permissions and the user audio stack remain available. It starts the runtime immediately after installation when Task Scheduler permits it.

The installer preserves an existing `configs\pico.toml` during upgrades. To remove the task and executables while retaining local data, run:

```powershell
& "$env:LOCALAPPDATA\Programs\Pico\Uninstall-Pico.ps1"
```

Use `-PurgeData` only when you intentionally want to delete configuration, local wake references, logs and other stored data.

## Linux

From a logged-in desktop session with a running systemd user manager:

```bash
chmod +x install.sh
./install.sh
```

The installer builds the release binaries and installs them under `~/.local/lib/pico`, the configuration under `~/.config/pico/pico.toml`, and launch links under `~/.local/bin`. It installs and enables a `systemd --user` service named `pico-assistant.service`, then creates a desktop-session autostart entry for the companion. The daemon is restarted on unexpected failure and starts at user login; it is intentionally not a root service or a pre-login system daemon.

Launch the companion with `pico`. To remove the service and executables while preserving local data:

```bash
~/.local/lib/pico/uninstall.sh
```

Pass `--purge-data` only when you intentionally want to remove configuration, wake references, logs and other stored data.

## Security and configuration

- Both installers build from the checked-out source using `--locked`; they do not pipe remote scripts into a shell, download third-party binaries, request elevation, or change system-wide PATH settings.
- Existing user configuration is preserved. The default configuration restricts filesystem tools to the process working directory. Review `security.allowed_directories` and `security.blocked_directories` before granting access to additional locations.
- Shell execution and other sensitive operations remain governed by Pico's configured security policy and confirmation requirements.
- Wake detection is performed locally from the existing microphone stream. The per-user startup mechanism does not duplicate microphone capture.
- Wake references and local speech models are separate from the installer so users can enroll a voice and choose/verify their own STT files.
- User-level auto-start begins after sign-in, not before the login screen. Pico does not install a privileged system-wide audio service.

This is a source installer, not yet a signed release-package installer. Signed, checksum-verified release artifacts should be added when Pico publishes its first official 1.0 binaries.
