# Installing Pico

Pico currently installs from a source checkout. The installers build the two release binaries locally with the committed `Cargo.lock`; they do not download executable binaries or run with administrator/root privileges.

## Requirements

- Rust stable 1.88 or newer, including Cargo.
- Windows: the Rust MSVC toolchain and Visual Studio C++ Build Tools.
- Linux: `pkg-config` and ALSA development headers (`libasound2-dev` on Debian/Ubuntu, `alsa-lib-devel` on Fedora).
- Local speech models are optional and are not downloaded by the installer.

## Windows

Open PowerShell in the Pico checkout and run:

```powershell
Set-ExecutionPolicy -Scope Process RemoteSigned
.\install.ps1
```

The installer builds `pico-cli.exe` and `pico-desktop.exe`, then installs them under `%LOCALAPPDATA%\Programs\Pico`. It creates `Pico.cmd` as the launcher and preserves an existing `configs\pico.toml` during upgrades.

## Linux

From the Pico checkout:

```bash
chmod +x install.sh
./install.sh
```

The installer builds the release binaries and installs them under `~/.local/lib/pico`, the configuration under `~/.config/pico/pico.toml`, and launch links under `~/.local/bin`. It preserves an existing configuration during upgrades. Launch the companion with `pico`.

## Security and configuration

- Both installers build from the checked-out source using `--locked`; they do not pipe remote scripts into a shell, download third-party binaries, request elevation, or change system-wide PATH settings.
- Existing user configuration is preserved. The default configuration restricts filesystem tools to the process working directory. Review `security.allowed_directories` and `security.blocked_directories` before granting access to additional locations.
- Shell execution and other sensitive operations remain governed by Pico's configured security policy and confirmation requirements.
- Speech recognition models are intentionally separate from the installer so users can choose and verify local model files themselves.
- The Windows launcher starts the daemon for the lifetime of the desktop companion and stops it when the companion exits. The Linux launcher does the same and forwards termination signals.

This is a source installer, not yet a signed release-package installer. Signed, checksum-verified release artifacts should be added when Pico publishes its first official 1.0 binaries.
