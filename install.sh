#!/usr/bin/env bash
set -Eeuo pipefail
umask 077

ROOT="$(cd -- "$(dirname -- "$0")" && pwd -P)"
HOME_DIR="$HOME"
XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME_DIR/.config}"
INSTALL_ROOT="${PICO_INSTALL_DIR:-$HOME_DIR/.local/lib/pico}"
CONFIG_ROOT="$XDG_CONFIG_HOME/pico"
UNIT_DIR="$XDG_CONFIG_HOME/systemd/user"
AUTOSTART_DIR="$XDG_CONFIG_HOME/autostart"
BIN_ROOT="$HOME_DIR/.local/bin"
UNIT_FILE="$UNIT_DIR/pico-assistant.service"
AUTOSTART_FILE="$AUTOSTART_DIR/pico.desktop"
PATH_LAUNCHER="$BIN_ROOT/pico-assistant"
MANIFEST=".pico-install-manifest"
VERSION="pico-installer-v1"
stage=""
rust_tmp=""
transaction_started=false
committed=false
backup_dir=""
conflict_paths=()
config_created=false
old_enabled=false
old_active=false
runtime_created=false

fail() { printf 'Pico installer: %s\n' "$*" >&2; exit 1; }
has_path() { [[ -e "$1" || -L "$1" ]]; }
save_path() {
    if has_path "$1"; then cp -a -- "$1" "$stage/backup/$2"
    else : > "$stage/backup/absent-$2"; fi
}
restore_path() {
    local dest="$1" key="$2" tmp
    if [[ -e "$stage/backup/$key" || -L "$stage/backup/$key" ]]; then
        tmp="$(mktemp "$(dirname -- "$dest")/.pico-restore.XXXXXX")"
        rm -f -- "$tmp"
        cp -a -- "$stage/backup/$key" "$tmp" && mv -fT -- "$tmp" "$dest"
    elif [[ -f "$stage/backup/absent-$key" ]]; then
        rm -f -- "$dest"
    fi
}
rollback() {
    set +e
    systemctl --user disable --now pico-assistant.service >/dev/null 2>&1
    restore_path "$PATH_LAUNCHER" path
    restore_path "$AUTOSTART_FILE" autostart
    restore_path "$UNIT_FILE" unit
    restore_path "$INSTALL_ROOT/$MANIFEST" manifest
    restore_path "$INSTALL_ROOT/uninstall.sh" uninstall
    restore_path "$INSTALL_ROOT/bin/pico-assistant" launcher
    restore_path "$INSTALL_ROOT/pico-desktop" desktop
    restore_path "$INSTALL_ROOT/pico-cli" cli
    restore_path "$INSTALL_ROOT/pico-wakeword.py" wakeword
    if [[ "$runtime_created" == true ]]; then rm -rf -- "$INSTALL_ROOT/.runtime"; fi
    if [[ "$config_created" == true ]]; then rm -f -- "$CONFIG_ROOT/pico.toml"; rmdir -- "$CONFIG_ROOT" 2>/dev/null; fi
    systemctl --user daemon-reload >/dev/null 2>&1
    if [[ "$old_enabled" == true ]]; then systemctl --user enable pico-assistant.service >/dev/null 2>&1
    else systemctl --user disable pico-assistant.service >/dev/null 2>&1; fi
    if [[ "$old_active" == true ]]; then systemctl --user start pico-assistant.service >/dev/null 2>&1
    else systemctl --user stop pico-assistant.service >/dev/null 2>&1; fi
    set -e
}
cleanup() {
    local rc=$?
    if [[ "$transaction_started" == true && "$committed" != true ]]; then
        rollback || printf 'Pico installer: WARNING: rollback incomplete; inspect %s\n' "$INSTALL_ROOT" >&2
    fi
    [[ -z "$rust_tmp" ]] || rm -f -- "$rust_tmp"
    [[ -z "$stage" ]] || rm -rf -- "$stage"
    return "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

[[ "$(uname -s)" == Linux ]] || fail "Linux only."
[[ "$EUID" -ne 0 ]] || fail "Do not run with sudo/root; run as your desktop user."
[[ -f "$ROOT/Cargo.toml" && -f "$ROOT/Cargo.lock" && -f "$ROOT/uninstall.sh" ]] || fail "Run from a complete Pico source checkout."
command -v systemctl >/dev/null 2>&1 || fail "systemd is required."
command -v flock >/dev/null 2>&1 || fail "flock is required."
[[ "$INSTALL_ROOT" == /* && ! -L "$INSTALL_ROOT" ]] || fail "PICO_INSTALL_DIR must be an absolute, non-symlink path."
case "$INSTALL_ROOT$CONFIG_ROOT" in *" "*|*'%'*|*'"'*|*'\\'*) fail "Install/config paths containing spaces, percent signs, quotes or backslashes are not supported by systemd autostart." ;; esac
mkdir -p -- "$(dirname -- "$INSTALL_ROOT")" "$BIN_ROOT"
INSTALL_ROOT="$(cd -- "$(dirname -- "$INSTALL_ROOT")" && pwd -P)/$(basename -- "$INSTALL_ROOT")"
[[ "$INSTALL_ROOT" != "/" && "$INSTALL_ROOT" != "$HOME_DIR" ]] || fail "Unsafe install path."
exec {lock_fd}>"$BIN_ROOT/.pico-installer.lock"
flock -n "$lock_fd" || fail "Another Pico install is running."

need=0
for tool in pkg-config curl cc c++ make cmake espeak-ng python3; do command -v "$tool" >/dev/null 2>&1 || need=1; done
python3 -m venv --help >/dev/null 2>&1 || need=1
if command -v pkg-config >/dev/null 2>&1; then
    pkg-config --exists alsa && pkg-config --exists wayland-client && pkg-config --exists xkbcommon || need=1
else need=1; fi
if (( need )); then
    command -v sudo >/dev/null 2>&1 || fail "sudo is required to install missing native dependencies."
    if command -v apt-get >/dev/null 2>&1; then
        sudo apt-get update
        sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends build-essential cmake pkg-config libasound2-dev libwayland-dev libxkbcommon-dev espeak-ng curl ca-certificates python3 python3-venv python3-pip
    elif command -v dnf >/dev/null 2>&1; then
        sudo dnf install -y gcc gcc-c++ make cmake pkgconf-pkg-config alsa-lib-devel wayland-devel libxkbcommon-devel espeak-ng curl ca-certificates python3 python3-pip
    elif command -v pacman >/dev/null 2>&1; then
        sudo pacman -S --needed --noconfirm base-devel cmake pkgconf alsa wayland libxkbcommon espeak-ng curl ca-certificates python python-pip
    elif command -v zypper >/dev/null 2>&1; then
        sudo zypper --non-interactive install gcc gcc-c++ make cmake pkg-config alsa-devel wayland-devel libxkbcommon-devel espeak-ng curl ca-certificates python3 python3-pip python3-venv
    else fail "Unsupported package manager (apt, dnf, pacman, zypper supported)."; fi
fi
for tool in pkg-config curl cc c++ make cmake espeak-ng python3; do command -v "$tool" >/dev/null 2>&1 || fail "Missing dependency after bootstrap: $tool"; done
python3 -m venv --help >/dev/null 2>&1 || fail "Python venv support is unavailable."
pkg-config --exists alsa || fail "ALSA development files unavailable."
pkg-config --exists wayland-client || fail "Wayland development files unavailable."
pkg-config --exists xkbcommon || fail "XKB development files unavailable."

export PATH="$HOME_DIR/.cargo/bin:$PATH"
if ! command -v rustup >/dev/null 2>&1; then
    case "$(uname -m)" in
        x86_64) rust_host=x86_64-unknown-linux-gnu ;;
        aarch64|arm64) rust_host=aarch64-unknown-linux-gnu ;;
        armv7l) rust_host=armv7-unknown-linux-gnueabihf ;;
        *) fail "Unsupported CPU architecture: $(uname -m)" ;;
    esac
    rust_tmp="$(mktemp "${TMPDIR:-/tmp}/pico-rustup.XXXXXX")"
    curl --proto '=https' --tlsv1.2 -fsSLo "$rust_tmp" "https://static.rust-lang.org/rustup/dist/$rust_host/rustup-init"
    chmod 0700 "$rust_tmp"
    "$rust_tmp" -y --no-modify-path --profile minimal --default-toolchain stable --component rustfmt --component clippy
    rm -f -- "$rust_tmp"; rust_tmp=""
fi
rustup toolchain install stable --profile minimal --component rustfmt --component clippy
command -v cargo >/dev/null 2>&1 || fail "Cargo unavailable; ensure ~/.cargo/bin is on PATH."
rust_version="$(rustc +stable --version | awk '{print $2}')"
[[ "$(printf '%s\n' 1.88.0 "$rust_version" | sort -V | head -n1)" == 1.88.0 ]] || fail "Rust 1.88+ required; found $rust_version."
systemctl --user show-environment >/dev/null 2>&1 || fail "No active systemd user session; run from the logged-in desktop."

owned=false
legacy=false
if has_path "$INSTALL_ROOT"; then
    [[ -d "$INSTALL_ROOT" && ! -L "$INSTALL_ROOT" ]] || fail "Install path is not a normal directory."
    if [[ -f "$INSTALL_ROOT/$MANIFEST" ]] && grep -Fxq "$VERSION" "$INSTALL_ROOT/$MANIFEST"; then owned=true
    elif [[ -f "$INSTALL_ROOT/pico-cli" && -f "$INSTALL_ROOT/pico-desktop" && -f "$UNIT_FILE" ]] && grep -Fq "$INSTALL_ROOT/pico-cli" "$UNIT_FILE"; then legacy=true
    fi
fi

# A non-empty install directory is not itself a conflict: older Pico versions
# may have left data, caches, or files with names this installer does not use.
# Preserve all such entries. Only replace exact managed destinations when
# ownership is established by our marker or the recognised legacy service.
if [[ "$owned" != true && "$legacy" != true ]]; then
    for managed in "$INSTALL_ROOT/pico-cli" "$INSTALL_ROOT/pico-desktop" "$INSTALL_ROOT/pico-wakeword.py" "$INSTALL_ROOT/bin/pico-assistant" "$INSTALL_ROOT/uninstall.sh" "$INSTALL_ROOT/$MANIFEST"; do
        if has_path "$managed"; then
            # Never execute or blindly discard an unverified occupant. Regular
            # files and symlinks are preserved in a durable backup before the
            # managed destination is atomically replaced.
            [[ -f "$managed" || -L "$managed" ]] || fail "Unverified managed destination is not a regular file or symlink; left untouched: $managed"
            conflict_paths+=("$managed")
        fi
    done
fi

if has_path "$UNIT_FILE"; then
    [[ -f "$UNIT_FILE" && ! -L "$UNIT_FILE" ]] || fail "Service path is not a regular file."
    { { grep -Fq "$VERSION" "$UNIT_FILE" || grep -Fq 'Description=Pico Local Assistant Runtime' "$UNIT_FILE"; } && grep -Fq "$INSTALL_ROOT/pico-cli" "$UNIT_FILE"; } || fail "Foreign service at $UNIT_FILE; left untouched."
fi
if has_path "$AUTOSTART_FILE"; then
    [[ -f "$AUTOSTART_FILE" && ! -L "$AUTOSTART_FILE" ]] || fail "Autostart path is not a regular file."
    { grep -Fq "$VERSION" "$AUTOSTART_FILE" && grep -Fq "$INSTALL_ROOT/bin/pico-assistant" "$AUTOSTART_FILE"; } ||
        { [[ "$legacy" == true ]] && grep -Fq 'Name=Pico Companion' "$AUTOSTART_FILE" && grep -Fq "$BIN_ROOT/pico" "$AUTOSTART_FILE"; } ||
        fail "Foreign autostart entry at $AUTOSTART_FILE; left untouched."
fi
if has_path "$PATH_LAUNCHER"; then
    path_owned=false
    if [[ -L "$PATH_LAUNCHER" && "$(readlink -- "$PATH_LAUNCHER")" == "$INSTALL_ROOT/bin/pico-assistant" ]]; then path_owned=true
    elif [[ -f "$PATH_LAUNCHER" && ! -L "$PATH_LAUNCHER" ]] && grep -Fq "$VERSION" "$PATH_LAUNCHER" && grep -Fq "$INSTALL_ROOT/bin/pico-assistant" "$PATH_LAUNCHER"; then path_owned=true; fi
    [[ "$path_owned" == true ]] || fail "Foreign command at $PATH_LAUNCHER; left untouched."
fi
if has_path "$BIN_ROOT/pico"; then printf 'Pico installer: preserving existing %s (generic pico is never managed).\n' "$BIN_ROOT/pico"; fi
if [[ "$owned" == true || "$legacy" == true ]]; then
    systemctl --user is-enabled --quiet pico-assistant.service 2>/dev/null && old_enabled=true || true
    systemctl --user is-active --quiet pico-assistant.service 2>/dev/null && old_active=true || true
fi

stage="$(mktemp -d "${TMPDIR:-/tmp}/pico-install.XXXXXX")"
mkdir -p "$stage/backup"
printf 'Building Pico with locked release dependencies...\n'
(cd "$ROOT" && cargo +stable build --locked --release --manifest-path "$ROOT/Cargo.toml" -p pico-cli -p pico-desktop)
for binary in pico-cli pico-desktop; do
    source="$ROOT/target/release/$binary"
    [[ -x "$source" && -f "$source" ]] || fail "Build did not produce executable: $source"
    install -m 0755 "$source" "$stage/$binary"
done
[[ -f "$ROOT/configs/pico.toml" ]] || fail "Default configuration missing."
[[ -f "$ROOT/scripts/wakeword_service.py" && -f "$ROOT/scripts/wakeword-requirements.txt" ]] || fail "Neural wake-word worker or pinned requirements are missing from the source checkout."

# Build the inference runtime in staging; never alter an existing user runtime.
runtime_staged=false
if has_path "$INSTALL_ROOT/.runtime"; then
    runtime_python="$INSTALL_ROOT/.runtime/bin/python"
    runtime_marker="$INSTALL_ROOT/.runtime/.pico-runtime-manifest"
    [[ -x "$runtime_python" && -f "$runtime_marker" ]] || fail "Existing .runtime is not a verified Pico Python environment; left untouched: $INSTALL_ROOT/.runtime"
    [[ "$(cat -- "$runtime_marker")" == "pico-wake-runtime-v1" ]] || fail "Existing .runtime has an unrecognized ownership marker; left untouched: $INSTALL_ROOT/.runtime"
    "$runtime_python" -c "import importlib.metadata as m, numpy, sherpa_onnx; assert m.version('sherpa-onnx') == '2.0.3' and m.version('sentencepiece') == '0.2.3'" || fail "Existing wake runtime is incomplete or has incompatible pinned packages; left untouched: $INSTALL_ROOT/.runtime"
else
    python3 -m venv "$stage/.runtime"
    "$stage/.runtime/bin/python" -m pip install --no-input --disable-pip-version-check -r "$ROOT/scripts/wakeword-requirements.txt"
    printf '%s\n' 'pico-wake-runtime-v1' > "$stage/.runtime/.pico-runtime-manifest"
    chmod 0600 "$stage/.runtime/.pico-runtime-manifest"
    "$stage/.runtime/bin/python" "$ROOT/scripts/wakeword_service.py" --self-test --verify-model --model-dir "$INSTALL_ROOT/data/wakeword/sherpa-kws" --phrase Pico || fail "Neural wake-word runtime validation failed."
    runtime_staged=true
fi

# Preserve unverified occupants of managed paths in a durable backup.
if (("${#conflict_paths[@]}")); then
    backup_dir="$(mktemp -d "$INSTALL_ROOT/.pico-backup.XXXXXX")"
    : > "$backup_dir/README.txt"
    for i in "${!conflict_paths[@]}"; do
        managed="${conflict_paths[$i]}"
        cp -a -- "$managed" "$backup_dir/$i"
        printf '%s\t%s\n' "$i" "$managed" >> "$backup_dir/README.txt"
    done
    printf 'Preserved unverified existing files in: %s\n' "$backup_dir"
fi

atomic_install() {
    local src="$1" dst="$2" mode="$3" tmp
    tmp="$(mktemp "$(dirname -- "$dst")/.pico-write.XXXXXX")"
    if ! install -m "$mode" "$src" "$tmp"; then rm -f "$tmp"; return 1; fi
    mv -fT -- "$tmp" "$dst"
}
cat > "$stage/pico-assistant.service" <<EOF
# $VERSION
[Unit]
Description=Pico Local Assistant Runtime
After=default.target

[Service]
Type=simple
WorkingDirectory=$INSTALL_ROOT
ExecStart=$INSTALL_ROOT/pico-cli --config $CONFIG_ROOT/pico.toml daemon
Restart=on-failure
RestartSec=2
TimeoutStopSec=15
KillMode=mixed
NoNewPrivileges=true
ProtectSystem=full
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectControlGroups=true
RestrictSUIDSGID=true
LockPersonality=true
RestrictRealtime=true
UMask=0077

[Install]
WantedBy=default.target
EOF
cat > "$stage/pico-assistant" <<EOF
#!/usr/bin/env bash
# $VERSION
set -Eeuo pipefail
exec "$INSTALL_ROOT/pico-desktop" "\$@"
EOF
cat > "$stage/pico.desktop" <<EOF
[Desktop Entry]
# $VERSION
Type=Application
Name=Pico Companion
Comment=Local voice and desktop companion
Exec=$INSTALL_ROOT/bin/pico-assistant
Terminal=false
X-GNOME-Autostart-enabled=true
Categories=Utility;
EOF

transaction_started=true
mkdir -p "$INSTALL_ROOT/bin" "$CONFIG_ROOT" "$UNIT_DIR" "$AUTOSTART_DIR"
if [[ ! -f "$CONFIG_ROOT/pico.toml" ]]; then install -m 0600 "$ROOT/configs/pico.toml" "$CONFIG_ROOT/pico.toml"; config_created=true; fi
save_path "$INSTALL_ROOT/pico-cli" cli
save_path "$INSTALL_ROOT/pico-wakeword.py" wakeword
save_path "$INSTALL_ROOT/pico-desktop" desktop
save_path "$INSTALL_ROOT/bin/pico-assistant" launcher
save_path "$INSTALL_ROOT/uninstall.sh" uninstall
save_path "$INSTALL_ROOT/$MANIFEST" manifest
save_path "$UNIT_FILE" unit
save_path "$AUTOSTART_FILE" autostart
save_path "$PATH_LAUNCHER" path

atomic_install "$stage/pico-cli" "$INSTALL_ROOT/pico-cli" 0755
atomic_install "$ROOT/scripts/wakeword_service.py" "$INSTALL_ROOT/pico-wakeword.py" 0644
if [[ "$runtime_staged" == true ]]; then
    mv -- "$stage/.runtime" "$INSTALL_ROOT/.runtime"
    runtime_created=true
fi
atomic_install "$stage/pico-desktop" "$INSTALL_ROOT/pico-desktop" 0755
atomic_install "$stage/pico-assistant" "$INSTALL_ROOT/bin/pico-assistant" 0755
atomic_install "$ROOT/uninstall.sh" "$INSTALL_ROOT/uninstall.sh" 0755
printf '%s\n' "$VERSION" > "$stage/manifest"
atomic_install "$stage/manifest" "$INSTALL_ROOT/$MANIFEST" 0600
atomic_install "$stage/pico-assistant.service" "$UNIT_FILE" 0644
atomic_install "$stage/pico.desktop" "$AUTOSTART_FILE" 0644

# A namespaced command is safe; the generic ~/.local/bin/pico is never created or touched.
tmp_link="$BIN_ROOT/.pico-assistant-link.$$"
ln -s -- "$INSTALL_ROOT/bin/pico-assistant" "$tmp_link"
mv -fT -- "$tmp_link" "$PATH_LAUNCHER"

systemctl --user daemon-reload || fail "systemd daemon-reload failed; rolling back."
systemctl --user enable --now pico-assistant.service || fail "Could not enable/start Pico service; rolling back."
systemctl --user is-active --quiet pico-assistant.service || fail "Pico service did not become active; rolling back."

committed=true
printf '\nPico installed successfully.\n'
printf 'Application directory: %s\n' "$INSTALL_ROOT"
printf 'Command: %s\n' "$PATH_LAUNCHER"
printf 'Direct launcher: %s/bin/pico-assistant\n' "$INSTALL_ROOT"
printf 'Configuration: %s/pico.toml\n' "$CONFIG_ROOT"
printf 'Rust toolchain: %s\n' "$(rustc +stable --version)"
printf 'Runtime: pico-assistant.service (enabled at login)\n'
printf 'Wake engine: Sherpa-ONNX neural KWS (English, CPU, no voice enrollment)\n'
printf 'Desktop autostart: %s\n' "$AUTOSTART_FILE"
printf 'Existing ~/.local/bin/pico was not created, replaced or removed.\n'
printf 'Uninstall: %s/uninstall.sh [--purge-data]\n' "$INSTALL_ROOT"
if [[ ":$PATH:" != *":$BIN_ROOT:"* ]]; then printf 'Add %s to PATH to run pico-assistant by name.\n' "$BIN_ROOT"; fi
printf 'Existing configuration is preserved; defaults are copied only on first install.\n'
