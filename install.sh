#!/usr/bin/env bash
set -Eeuo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
INSTALL_ROOT="${PICO_INSTALL_DIR:-$HOME/.local/lib/pico}"
CONFIG_ROOT="${XDG_CONFIG_HOME:-$HOME/.config}/pico"
BIN_ROOT="$HOME/.local/bin"

fail() {
    printf 'Pico installer: %s\n' "$*" >&2
    exit 1
}

[[ -f "$ROOT/Cargo.toml" ]] || fail "Run this installer from the Pico source checkout."
command -v cargo >/dev/null 2>&1 || fail "Rust/Cargo is required. Install the stable toolchain from https://rustup.rs/."
command -v rustc >/dev/null 2>&1 || fail "rustc was not found on PATH."
command -v pkg-config >/dev/null 2>&1 || fail "pkg-config is required to detect ALSA development files."
pkg-config --exists alsa || fail "ALSA development files are missing. Install libasound2-dev (Debian/Ubuntu) or alsa-lib-devel (Fedora)."

rust_version="$(rustc --version | awk '{print $2}')"
if [[ "$(printf '%s\n' "1.88.0" "$rust_version" | sort -V | head -n1)" != "1.88.0" ]]; then
    fail "Pico requires Rust 1.88 or newer; found $rust_version."
fi

stage="$(mktemp -d "${TMPDIR:-/tmp}/pico-install.XXXXXX")"
cleanup() { rm -rf -- "$stage"; }
trap cleanup EXIT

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
if [[ ! -e "$CONFIG_ROOT/pico.toml" ]]; then
    install -m 0600 -- "$ROOT/configs/pico.toml" "$CONFIG_ROOT/pico.toml"
fi

# Stage both binaries before replacing installed copies.
for binary in pico-cli pico-desktop; do
    install -m 0755 -- "$stage/$binary" "$INSTALL_ROOT/.$binary.new"
done
for binary in pico-cli pico-desktop; do
    mv -f -- "$INSTALL_ROOT/.$binary.new" "$INSTALL_ROOT/$binary"
done

cat > "$BIN_ROOT/pico" <<EOF
#!/usr/bin/env bash
set -Eeuo pipefail
INSTALL_ROOT=$(printf '%q' "$INSTALL_ROOT")
CONFIG_FILE=$(printf '%q' "$CONFIG_ROOT/pico.toml")
cd -- "\$INSTALL_ROOT"
"\$INSTALL_ROOT/pico-cli" --config "\$CONFIG_FILE" daemon &
daemon_pid=\$!
cleanup() {
    kill -TERM "\$daemon_pid" 2>/dev/null || true
    wait "\$daemon_pid" 2>/dev/null || true
}
trap cleanup EXIT INT TERM
sleep 1
kill -0 "\$daemon_pid" 2>/dev/null || {
    echo "Pico daemon failed to start; run pico-cli --config \"\$CONFIG_FILE\" doctor." >&2
    exit 1
}
"\$INSTALL_ROOT/pico-desktop"
EOF
chmod 0755 "$BIN_ROOT/pico"

for binary in pico-cli pico-desktop; do
    ln -sfn -- "$INSTALL_ROOT/$binary" "$BIN_ROOT/$binary"
done

printf '\nPico installed to: %s\n' "$INSTALL_ROOT"
printf 'Configuration: %s/pico.toml\n' "$CONFIG_ROOT"
printf 'Launch the companion with: %s/pico\n' "$BIN_ROOT"
printf 'Ensure %s is on PATH if you want to launch it by name.\n' "$BIN_ROOT"
printf 'File access remains restricted to configured allowed_directories.\n'
