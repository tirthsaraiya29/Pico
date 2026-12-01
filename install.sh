#!/usr/bin/env bash
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
INSTALL_ROOT="${PICO_INSTALL_DIR:-$HOME/.local/lib/pico}"
CONFIG_ROOT="${XDG_CONFIG_HOME:-$HOME/.config}/pico"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
AUTOSTART_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
UNIT_FILE="$UNIT_DIR/pico-assistant.service"
AUTOSTART_FILE="$AUTOSTART_DIR/pico.desktop"
BIN_ROOT="$HOME/.local/bin"
MANIFEST_NAME=".pico-install-manifest"
MANIFEST_VALUE="pico-installer-v1"
stage=""
rust_tmp=""
committed=false
transaction_started=false

fail() { printf 'Pico installer: %s\n' "$*" >&2; exit 1; }
cleanup() {
    local exit_code=$?
    if [[ "$transaction_started" == true && "$committed" != true ]]; then
        rollback_installation || true
    fi
    [[ -z "$rust_tmp" ]] || rm -f -- "$rust_tmp"
    [[ -z "$stage" ]] || rm -rf -- "$stage"
    return "$exit_code"
}
trap cleanup EXIT

[[ "$(uname -s)" == "Linux" ]] || fail "This installer supports Linux only."
[[ -f "$ROOT/Cargo.toml" ]] || fail "Run this installer from the Pico source checkout."
command -v systemctl >/dev/null 2>&1 || fail "systemd is required for the per-user startup service."

# Install native build prerequisites. Only the OS package manager uses sudo.
need_packages=0
command -v pkg-config >/dev/null 2>&1 || need_packages=1
command -v curl >/dev/null 2>&1 || need_packages=1
command -v cc >/dev/null 2>&1 || need_packages=1
command -v c++ >/dev/null 2>&1 || need_packages=1
command -v make >/dev/null 2>&1 || need_packages=1
command -v espeak-ng >/dev/null 2>&1 || need_packages=1
command -v cmake >/dev/null 2>&1 || need_packages=1
if command -v pkg-config >/dev/null 2>&1; then
    pkg-config --exists alsa || need_packages=1
    pkg-config --exists wayland-client || need_packages=1
    pkg-config --exists xkbcommon || need_packages=1
else
    need_packages=1
fi

if (( need_packages )); then
    if [[ $EUID -eq 0 ]]; then SUDO=(); elif command -v sudo >/dev/null 2>&1; then SUDO=(sudo); else fail "Missing native build dependencies and sudo is unavailable."; fi
    if command -v apt-get >/dev/null 2>&1; then
        "${SUDO[@]}" apt-get update
        "${SUDO[@]}" env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends build-essential cmake pkg-config libasound2-dev libwayland-dev libxkbcommon-dev espeak-ng curl ca-certificates
    elif command -v dnf >/dev/null 2>&1; then
        "${SUDO[@]}" dnf install -y gcc gcc-c++ make cmake pkgconf-pkg-config alsa-lib-devel wayland-devel libxkbcommon-devel espeak-ng curl ca-certificates
    elif command -v pacman >/dev/null 2>&1; then
        "${SUDO[@]}" pacman -Sy --needed --noconfirm base-devel cmake pkgconf alsa wayland libxkbcommon espeak-ng curl ca-certificates
    elif command -v zypper >/dev/null 2>&1; then
        "${SUDO[@]}" zypper --non-interactive install gcc gcc-c++ make cmake pkg-config alsa-devel wayland-devel libxkbcommon-devel espeak-ng curl ca-certificates
    else
        fail "Unsupported package manager. Supported: apt, dnf, pacman and zypper."
    fi
fi

export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v rustup >/dev/null 2>&1; then
    case "$(uname -m)" in
        x86_64) rust_host="x86_64-unknown-linux-gnu" ;;
        aarch64|arm64) rust_host="aarch64-unknown-linux-gnu" ;;
        armv7l) rust_host="armv7-unknown-linux-gnueabihf" ;;
        *) fail "Unsupported CPU architecture for automatic Rust installation: $(uname -m)" ;;
    esac
    rust_tmp="$(mktemp "${TMPDIR:-/tmp}/pico-rustup.XXXXXX")"
    curl --proto '=https' --tlsv1.2 -fsSLo "$rust_tmp" "https://static.rust-lang.org/rustup/dist/$rust_host/rustup-init"
    chmod 0700 "$rust_tmp"
    "$rust_tmp" -y --profile minimal --default-toolchain stable --component rustfmt --component clippy
    rm -f -- "$rust_tmp"
    rust_tmp=""
fi

command -v rustup >/dev/null 2>&1 || fail "rustup installation completed but rustup is not available."
rustup toolchain install stable --profile minimal --component rustfmt --component clippy
rustup default stable
rustup component add rustfmt clippy --toolchain stable
command -v cargo >/dev/null 2>&1 || fail "Cargo is unavailable after installing Rust."
pkg-config --exists alsa || fail "ALSA development files are unavailable after dependency installation."

rust_version="$(rustc --version | awk '{print $2}')"
if [[ "$(printf '%s\n' "1.88.0" "$rust_version" | sort -V | head -n1)" != "1.88.0" ]]; then
    fail "Pico requires Rust 1.88 or newer; found $rust_version."
fi
systemctl --user show-environment >/dev/null 2>&1 || fail "No active systemd user session was found. Run this from your logged-in desktop session."

# Refuse to adopt arbitrary directories or service files. A manifest identifies
# new installs; the exact prior unit layout is accepted for safe legacy upgrades.
mkdir -p -- "$(dirname -- "$INSTALL_ROOT")"
INSTALL_ROOT="$(cd -- "$(dirname -- "$INSTALL_ROOT")" && pwd -P)/$(basename -- "$INSTALL_ROOT")"
owned_install=false
legacy_install=false
if [[ -e "$INSTALL_ROOT" ]]; then
    [[ -d "$INSTALL_ROOT" ]] || fail "Install path exists and is not a directory: $INSTALL_ROOT"
    if [[ -f "$INSTALL_ROOT/$MANIFEST_NAME" ]] && [[ "$(cat -- "$INSTALL_ROOT/$MANIFEST_NAME")" == "$MANIFEST_VALUE" ]]; then
        owned_install=true
    elif [[ -f "$INSTALL_ROOT/pico-cli" && -f "$INSTALL_ROOT/pico-desktop" && -f "$UNIT_FILE" ]] && grep -Fq "$INSTALL_ROOT/pico-cli" "$UNIT_FILE"; then
        legacy_install=true
    elif [[ -n "$(find "$INSTALL_ROOT" -mindepth 1 -maxdepth 1 -print -quit 2>/dev/null)" ]]; then
        fail "Install directory already contains files that Pico cannot identify as its own: $INSTALL_ROOT. Nothing there was changed. Choose a new path with PICO_INSTALL_DIR=/path/to/pico."
    fi
fi
if [[ -e "$UNIT_FILE" ]] && ! { { grep -Fq "$MANIFEST_VALUE" "$UNIT_FILE" || grep -Fq "Description=Pico Local Assistant Runtime" "$UNIT_FILE"; } && grep -Fq "$INSTALL_ROOT/pico-cli" "$UNIT_FILE"; }; then
    fail "A different user service already occupies $UNIT_FILE. It was left untouched."
fi
legacy_launcher_owned=false
if [[ -f "$BIN_ROOT/pico" && ! -L "$BIN_ROOT/pico" ]] && grep -q '^# Managed by Pico installer
    fail "A different desktop autostart entry already occupies $AUTOSTART_FILE. It was left untouched."
fi

old_unit_enabled=false
old_unit_active=false
if [[ "$owned_install" == true || "$legacy_install" == true ]]; then
    systemctl --user is-enabled --quiet pico-assistant.service 2>/dev/null && old_unit_enabled=true || true
    systemctl --user is-active --quiet pico-assistant.service 2>/dev/null && old_unit_active=true || true
fi

stage="$(mktemp -d "${TMPDIR:-/tmp}/pico-install.XXXXXX")"
mkdir -p -- "$stage/backup"
printf 'Building Pico with locked release dependencies...\n'
(
    cd "$ROOT"
    cargo build --locked --release --manifest-path "$ROOT/Cargo.toml" -p pico-cli -p pico-desktop
)
for binary in pico-cli pico-desktop; do
    source="$ROOT/target/release/$binary"
    [[ -f "$source" && -x "$source" ]] || fail "Build did not produce executable: $source"
    install -m 0755 -- "$source" "$stage/$binary"
done
[[ -f "$ROOT/configs/pico.toml" ]] || fail "Default configuration is missing."

mkdir -p -- "$INSTALL_ROOT" "$INSTALL_ROOT/bin" "$CONFIG_ROOT" "$UNIT_DIR" "$AUTOSTART_DIR"
[[ -f "$CONFIG_ROOT/pico.toml" ]] || install -m 0600 -- "$ROOT/configs/pico.toml" "$CONFIG_ROOT/pico.toml"

# Back up every file that this transaction may replace.
for path in "$INSTALL_ROOT/pico-cli" "$INSTALL_ROOT/pico-desktop" "$INSTALL_ROOT/bin/pico-assistant" "$INSTALL_ROOT/uninstall.sh" "$INSTALL_ROOT/$MANIFEST_NAME" "$UNIT_FILE" "$AUTOSTART_FILE"; do
    key="$(printf '%s' "$path" | sha256sum | awk '{print $1}')"
    if [[ -e "$path" ]]; then cp -p -- "$path" "$stage/backup/$key"; printf '%s\n' "$key" >> "$stage/backup/existing"; fi
done

systemd_quote() {
    local value="$1"
    value="${value//\\/\\\\}"
    value="${value//\"/\\\"}"
    value="${value//%/%%}"
    printf '"%s"' "$value"
}
desktop_quote() {
    local value="$1"
    value="${value//\\/\\\\}"
    value="${value//\"/\\\"}"
    value="${value//%/%%}"
    printf '"%s"' "$value"
}
atomic_install() {
    local source="$1" destination="$2" mode="$3" temporary="${2}.pico-new.${BASHPID}"
    install -m "$mode" -- "$source" "$temporary"
    mv -f -- "$temporary" "$destination"
}
rollback_installation() {
    local path key
    if [[ -f "$UNIT_FILE" ]] && grep -Fq "$INSTALL_ROOT/pico-cli" "$UNIT_FILE"; then
        systemctl --user disable --now pico-assistant.service >/dev/null 2>&1 || true
    fi
    for path in "$INSTALL_ROOT/pico-cli" "$INSTALL_ROOT/pico-desktop" "$INSTALL_ROOT/bin/pico-assistant" "$INSTALL_ROOT/uninstall.sh" "$INSTALL_ROOT/$MANIFEST_NAME" "$UNIT_FILE" "$AUTOSTART_FILE"; do
        key="$(printf '%s' "$path" | sha256sum | awk '{print $1}')"
        rm -f -- "$path.pico-new.${BASHPID}" "$path.pico-restore.${BASHPID}"
        if [[ -f "$stage/backup/$key" ]]; then
            install -m "$(stat -c '%a' "$stage/backup/$key")" -- "$stage/backup/$key" "$path.pico-restore.${BASHPID}"
            mv -f -- "$path.pico-restore.${BASHPID}" "$path"
        elif ! grep -Fxq "$key" "$stage/backup/existing" 2>/dev/null; then
            rm -f -- "$path"
        fi
    done
    systemctl --user daemon-reload >/dev/null 2>&1 || true
    if [[ "$old_unit_enabled" == true ]]; then
        systemctl --user enable --now pico-assistant.service >/dev/null 2>&1 || true
    elif [[ "$old_unit_active" == true ]]; then
        systemctl --user start pico-assistant.service >/dev/null 2>&1 || true
    fi
}

cat > "$stage/pico-assistant.service" <<EOF
# $MANIFEST_VALUE
[Unit]
Description=Pico Local Assistant Runtime
After=default.target

[Service]
Type=simple
WorkingDirectory=$(systemd_quote "$INSTALL_ROOT")
ExecStart=$(systemd_quote "$INSTALL_ROOT/pico-cli") --config $(systemd_quote "$CONFIG_ROOT/pico.toml") daemon
Restart=on-failure
RestartSec=2
TimeoutStopSec=10
KillMode=mixed
NoNewPrivileges=true
ProtectSystem=full
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectControlGroups=true
RestrictSUIDSGID=true
LockPersonality=true
RestrictRealtime=true

[Install]
WantedBy=default.target
EOF

cat > "$stage/pico-assistant" <<EOF
#!/usr/bin/env bash
# $MANIFEST_VALUE
set -Eeuo pipefail
systemctl --user start pico-assistant.service
exec $(printf '%q' "$INSTALL_ROOT/pico-desktop") "\$@"
EOF

cat > "$stage/pico.desktop" <<EOF
[Desktop Entry]
# $MANIFEST_VALUE
Type=Application
Name=Pico Companion
Comment=Local voice and desktop companion
Exec=$(desktop_quote "$INSTALL_ROOT/bin/pico-assistant")
Terminal=false
X-GNOME-Autostart-enabled=true
Categories=Utility;
EOF

# Install only inside Pico's dedicated directory. Never claim, replace, or
# create ~/.local/bin/pico, pico-cli, or pico-desktop command names.
transaction_started=true
atomic_install "$stage/pico-cli" "$INSTALL_ROOT/pico-cli" 0755
atomic_install "$stage/pico-desktop" "$INSTALL_ROOT/pico-desktop" 0755
atomic_install "$stage/pico-assistant" "$INSTALL_ROOT/bin/pico-assistant" 0755
atomic_install "$stage/pico-assistant.service" "$UNIT_FILE" 0644
atomic_install "$stage/pico.desktop" "$AUTOSTART_FILE" 0644
atomic_install "$ROOT/uninstall.sh" "$INSTALL_ROOT/uninstall.sh" 0755
printf '%s\n' "$MANIFEST_VALUE" > "$stage/manifest"
atomic_install "$stage/manifest" "$INSTALL_ROOT/$MANIFEST_NAME" 0600

if ! systemctl --user daemon-reload || ! systemctl --user enable --now pico-assistant.service || ! systemctl --user is-active --quiet pico-assistant.service; then
    fail "Could not activate the per-user service. The installer is rolling back; inspect systemd --user status for details."
fi
committed=true

printf '\nPico installed successfully.\n'
printf 'Application directory: %s\n' "$INSTALL_ROOT"
printf 'Launch companion: %s/bin/pico-assistant\n' "$INSTALL_ROOT"
printf 'Configuration: %s/pico.toml\n' "$CONFIG_ROOT"
printf 'Rust toolchain: %s\n' "$(rustc --version)"
printf 'Per-user runtime: pico-assistant.service (enabled at login)\n'
printf 'Desktop autostart: %s\n' "$AUTOSTART_FILE"
printf 'No command in ~/.local/bin was created or overwritten. Existing pico commands are untouched.\n'
printf 'Uninstall: %s/uninstall.sh [--purge-data]\n' "$INSTALL_ROOT"
printf 'File access remains restricted to configured allowed_directories.\n'
 "$BIN_ROOT/pico"; then
    legacy_launcher_owned=true
fi
if [[ -e "$AUTOSTART_FILE" ]] && ! { { grep -Fq "$MANIFEST_VALUE" "$AUTOSTART_FILE" && grep -Fq "$INSTALL_ROOT/bin/pico-assistant" "$AUTOSTART_FILE"; } || { grep -Fq "Name=Pico Companion" "$AUTOSTART_FILE" && grep -Fq "$BIN_ROOT/pico" "$AUTOSTART_FILE" && [[ "$legacy_launcher_owned" == true ]]; }; }; then
    fail "A different desktop autostart entry already occupies $AUTOSTART_FILE. It was left untouched."
fi

old_unit_enabled=false
old_unit_active=false
if [[ "$owned_install" == true || "$legacy_install" == true ]]; then
    systemctl --user is-enabled --quiet pico-assistant.service 2>/dev/null && old_unit_enabled=true || true
    systemctl --user is-active --quiet pico-assistant.service 2>/dev/null && old_unit_active=true || true
fi

stage="$(mktemp -d "${TMPDIR:-/tmp}/pico-install.XXXXXX")"
mkdir -p -- "$stage/backup"
printf 'Building Pico with locked release dependencies...\n'
(
    cd "$ROOT"
    cargo build --locked --release --manifest-path "$ROOT/Cargo.toml" -p pico-cli -p pico-desktop
)
for binary in pico-cli pico-desktop; do
    source="$ROOT/target/release/$binary"
    [[ -f "$source" && -x "$source" ]] || fail "Build did not produce executable: $source"
    install -m 0755 -- "$source" "$stage/$binary"
done
[[ -f "$ROOT/configs/pico.toml" ]] || fail "Default configuration is missing."

mkdir -p -- "$INSTALL_ROOT" "$INSTALL_ROOT/bin" "$CONFIG_ROOT" "$UNIT_DIR" "$AUTOSTART_DIR"
[[ -f "$CONFIG_ROOT/pico.toml" ]] || install -m 0600 -- "$ROOT/configs/pico.toml" "$CONFIG_ROOT/pico.toml"

# Back up every file that this transaction may replace.
for path in "$INSTALL_ROOT/pico-cli" "$INSTALL_ROOT/pico-desktop" "$INSTALL_ROOT/bin/pico-assistant" "$INSTALL_ROOT/uninstall.sh" "$INSTALL_ROOT/$MANIFEST_NAME" "$UNIT_FILE" "$AUTOSTART_FILE"; do
    key="$(printf '%s' "$path" | sha256sum | awk '{print $1}')"
    if [[ -e "$path" ]]; then cp -p -- "$path" "$stage/backup/$key"; printf '%s\n' "$key" >> "$stage/backup/existing"; fi
done

systemd_quote() {
    local value="$1"
    value="${value//\\/\\\\}"
    value="${value//\"/\\\"}"
    value="${value//%/%%}"
    printf '"%s"' "$value"
}
desktop_quote() {
    local value="$1"
    value="${value//\\/\\\\}"
    value="${value//\"/\\\"}"
    value="${value//%/%%}"
    printf '"%s"' "$value"
}
atomic_install() {
    local source="$1" destination="$2" mode="$3" temporary="${2}.pico-new.${BASHPID}"
    install -m "$mode" -- "$source" "$temporary"
    mv -f -- "$temporary" "$destination"
}
rollback_installation() {
    local path key
    if [[ -f "$UNIT_FILE" ]] && grep -Fq "$INSTALL_ROOT/pico-cli" "$UNIT_FILE"; then
        systemctl --user disable --now pico-assistant.service >/dev/null 2>&1 || true
    fi
    for path in "$INSTALL_ROOT/pico-cli" "$INSTALL_ROOT/pico-desktop" "$INSTALL_ROOT/bin/pico-assistant" "$INSTALL_ROOT/uninstall.sh" "$INSTALL_ROOT/$MANIFEST_NAME" "$UNIT_FILE" "$AUTOSTART_FILE"; do
        key="$(printf '%s' "$path" | sha256sum | awk '{print $1}')"
        rm -f -- "$path.pico-new.${BASHPID}" "$path.pico-restore.${BASHPID}"
        if [[ -f "$stage/backup/$key" ]]; then
            install -m "$(stat -c '%a' "$stage/backup/$key")" -- "$stage/backup/$key" "$path.pico-restore.${BASHPID}"
            mv -f -- "$path.pico-restore.${BASHPID}" "$path"
        elif ! grep -Fxq "$key" "$stage/backup/existing" 2>/dev/null; then
            rm -f -- "$path"
        fi
    done
    systemctl --user daemon-reload >/dev/null 2>&1 || true
    if [[ "$old_unit_enabled" == true ]]; then
        systemctl --user enable --now pico-assistant.service >/dev/null 2>&1 || true
    elif [[ "$old_unit_active" == true ]]; then
        systemctl --user start pico-assistant.service >/dev/null 2>&1 || true
    fi
}

cat > "$stage/pico-assistant.service" <<EOF
# $MANIFEST_VALUE
[Unit]
Description=Pico Local Assistant Runtime
After=default.target

[Service]
Type=simple
WorkingDirectory=$(systemd_quote "$INSTALL_ROOT")
ExecStart=$(systemd_quote "$INSTALL_ROOT/pico-cli") --config $(systemd_quote "$CONFIG_ROOT/pico.toml") daemon
Restart=on-failure
RestartSec=2
TimeoutStopSec=10
KillMode=mixed
NoNewPrivileges=true
ProtectSystem=full
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectControlGroups=true
RestrictSUIDSGID=true
LockPersonality=true
RestrictRealtime=true

[Install]
WantedBy=default.target
EOF

cat > "$stage/pico-assistant" <<EOF
#!/usr/bin/env bash
# $MANIFEST_VALUE
set -Eeuo pipefail
systemctl --user start pico-assistant.service
exec $(printf '%q' "$INSTALL_ROOT/pico-desktop") "\$@"
EOF

cat > "$stage/pico.desktop" <<EOF
[Desktop Entry]
# $MANIFEST_VALUE
Type=Application
Name=Pico Companion
Comment=Local voice and desktop companion
Exec=$(desktop_quote "$INSTALL_ROOT/bin/pico-assistant")
Terminal=false
X-GNOME-Autostart-enabled=true
Categories=Utility;
EOF

# Install only inside Pico's dedicated directory. Never claim, replace, or
# create ~/.local/bin/pico, pico-cli, or pico-desktop command names.
transaction_started=true
atomic_install "$stage/pico-cli" "$INSTALL_ROOT/pico-cli" 0755
atomic_install "$stage/pico-desktop" "$INSTALL_ROOT/pico-desktop" 0755
atomic_install "$stage/pico-assistant" "$INSTALL_ROOT/bin/pico-assistant" 0755
atomic_install "$stage/pico-assistant.service" "$UNIT_FILE" 0644
atomic_install "$stage/pico.desktop" "$AUTOSTART_FILE" 0644
atomic_install "$ROOT/uninstall.sh" "$INSTALL_ROOT/uninstall.sh" 0755
printf '%s\n' "$MANIFEST_VALUE" > "$stage/manifest"
atomic_install "$stage/manifest" "$INSTALL_ROOT/$MANIFEST_NAME" 0600

if ! systemctl --user daemon-reload || ! systemctl --user enable --now pico-assistant.service; then
    fail "Could not activate the per-user service. The installer is rolling back; inspect systemd --user status for details."
fi
committed=true

printf '\nPico installed successfully.\n'
printf 'Application directory: %s\n' "$INSTALL_ROOT"
printf 'Launch companion: %s/bin/pico-assistant\n' "$INSTALL_ROOT"
printf 'Configuration: %s/pico.toml\n' "$CONFIG_ROOT"
printf 'Rust toolchain: %s\n' "$(rustc --version)"
printf 'Per-user runtime: pico-assistant.service (enabled at login)\n'
printf 'Desktop autostart: %s\n' "$AUTOSTART_FILE"
printf 'No command in ~/.local/bin was created or overwritten. Existing pico commands are untouched.\n'
printf 'Uninstall: %s/uninstall.sh [--purge-data]\n' "$INSTALL_ROOT"
printf 'File access remains restricted to configured allowed_directories.\n'
