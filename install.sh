#!/usr/bin/env bash
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
INSTALL_ROOT="${PICO_INSTALL_DIR:-$HOME/.local/lib/pico}"
CONFIG_ROOT="${XDG_CONFIG_HOME:-$HOME/.config}/pico"
BIN_ROOT="$HOME/.local/bin"
stage=""
tmp_launcher=""

fail() {
    printf 'Pico installer: %s\n' "$*" >&2
    exit 1
}

cleanup() {
    [[ -z "$stage" ]] || rm -rf -- "$stage"
    [[ -z "$tmp_launcher" ]] || rm -f -- "$tmp_launcher"
}
trap cleanup EXIT

[[ "$(uname -s)" == "Linux" ]] || fail "This installer supports Linux only."
[[ -f "$ROOT/Cargo.toml" ]] || fail "Run this installer from the Pico source checkout."
command -v cargo >/dev/null 2>&1 || fail "Rust/Cargo is required. Install the stable toolchain from https://rustup.rs/."
command -v rustc >/dev/null 2>&1 || fail "rustc was not found on PATH."
command -v systemctl >/dev/null 2>&1 || fail "systemd is required for the per-user startup service."
systemctl --user show-environment >/dev/null 2>&1 || fail "No active systemd user session was found. Run the installer from your logged-in desktop session."
command -v pkg-config >/dev/null 2>&1 || fail "pkg-config is required to detect ALSA development files."
pkg-config --exists alsa || fail "ALSA development files are missing. Install libasound2-dev (Debian/Ubuntu) or alsa-lib-devel (Fedora)."

rust_version="$(rustc --version | awk '{print $2}')"
if [[ "$(printf '%s\n' "1.88.0" "$rust_version" | sort -V | head -n1)" != "1.88.0" ]]; then
    fail "Pico requires Rust 1.88 or newer; found $rust_version."
fi

stage="$(mktemp -d "${TMPDIR:-/tmp}/pico-install.XXXXXX")"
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

mkdir -p -- "$INSTALL_ROOT" "$CONFIG_ROOT" "$BIN_ROOT"
INSTALL_ROOT="$(cd -- "$INSTALL_ROOT" && pwd -P)"
CONFIG_ROOT="$(cd -- "$CONFIG_ROOT" && pwd -P)"
if [[ ! -e "$CONFIG_ROOT/pico.toml" ]]; then
    install -m 0600 -- "$ROOT/configs/pico.toml" "$CONFIG_ROOT/pico.toml"
fi

# Refuse to replace unrelated commands in the user's bin directory.
for binary in pico-cli pico-desktop; do
    link="$BIN_ROOT/$binary"
    if [[ -e "$link" || -L "$link" ]]; then
        [[ -L "$link" && "$(readlink -- "$link")" == "$INSTALL_ROOT/$binary" ]] ||
            fail "Refusing to replace existing unrelated path: $link"
    fi
done
launcher_path="$BIN_ROOT/pico"
if [[ -e "$launcher_path" || -L "$launcher_path" ]]; then
    [[ -f "$launcher_path" && ! -L "$launcher_path" ]] ||
        fail "Refusing to replace existing unrelated path: $launcher_path"
    grep -q '^# Managed by Pico installer$' "$launcher_path" ||
        fail "Refusing to overwrite an existing non-Pico command: $launcher_path"
fi

# Prepare both binaries and preserve the previous pair for rollback.
backup="$stage/backup"
mkdir -p -- "$backup"
for binary in pico-cli pico-desktop; do
    install -m 0755 -- "$stage/$binary" "$INSTALL_ROOT/.$binary.new"
    if [[ -e "$INSTALL_ROOT/$binary" ]]; then
        cp -p -- "$INSTALL_ROOT/$binary" "$backup/$binary"
    fi
done

installed=()
for binary in pico-cli pico-desktop; do
    if ! mv -f -- "$INSTALL_ROOT/.$binary.new" "$INSTALL_ROOT/$binary"; then
        for completed in "${installed[@]}"; do
            if [[ -e "$backup/$completed" ]]; then
                mv -f -- "$backup/$completed" "$INSTALL_ROOT/$completed"
            else
                rm -f -- "$INSTALL_ROOT/$completed"
            fi
        done
        fail "Could not install $binary; previous binaries were restored."
    fi
    installed+=("$binary")
done

# Install a per-user systemd unit. It starts on user login (not as root/system),
# keeping microphone access inside the interactive user's audio session.
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
AUTOSTART_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
UNIT_FILE="$UNIT_DIR/pico-assistant.service"
mkdir -p -- "$UNIT_DIR" "$AUTOSTART_DIR"

systemd_quote() {
    local value="$1"
    value="${value//\\/\\\\}"
    value="${value//\"/\\\"}"
    value="${value//%/%%}"
    printf '"%s"' "$value"
}

cat > "$stage/pico-assistant.service" <<EOF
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

cat > "$stage/pico" <<EOF
#!/usr/bin/env bash
# Managed by Pico installer
set -Eeuo pipefail
if command -v systemctl >/dev/null 2>&1; then
    systemctl --user start pico-assistant.service
else
    echo "systemctl is unavailable; start the pico-assistant user service manually." >&2
    exit 1
fi
exec $(printf '%q' "$INSTALL_ROOT/pico-desktop") "\$@"
EOF
chmod 0755 "$stage/pico"
tmp_launcher="$(mktemp "$BIN_ROOT/.pico.XXXXXX")"
install -m 0755 -- "$stage/pico" "$tmp_launcher"
mv -f -- "$tmp_launcher" "$launcher_path"
tmp_launcher=""

install -m 0644 -- "$stage/pico-assistant.service" "$UNIT_FILE"
install -m 0755 -- "$ROOT/uninstall.sh" "$INSTALL_ROOT/uninstall.sh"
for binary in pico-cli pico-desktop; do
    ln -sfn -- "$INSTALL_ROOT/$binary" "$BIN_ROOT/$binary"
done

cat > "$AUTOSTART_DIR/pico.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Pico Companion
Comment=Local voice and desktop companion
Exec="$(systemd_quote "$BIN_ROOT/pico")"
Terminal=false
X-GNOME-Autostart-enabled=true
Categories=Utility;
EOF

systemctl --user daemon-reload
systemctl --user enable --now pico-assistant.service

printf '\nPico installed to: %s\n' "$INSTALL_ROOT"
printf 'Configuration: %s/pico.toml\n' "$CONFIG_ROOT"
printf 'Per-user runtime service: pico-assistant.service (enabled at login)\n'
printf 'Desktop companion autostart: %s/pico.desktop\n' "$AUTOSTART_DIR"
printf 'Launch manually with: %s/pico\n' "$BIN_ROOT"
printf 'Uninstall with: %s/uninstall.sh [--purge-data]\n' "$INSTALL_ROOT"
printf 'Ensure %s is on PATH if you want to launch it by name.\n' "$BIN_ROOT"
printf 'File access remains restricted to configured allowed_directories.\n'
