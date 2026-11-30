#!/usr/bin/env bash
set -Eeuo pipefail

INSTALL_ROOT="${PICO_INSTALL_DIR:-$HOME/.local/lib/pico}"
CONFIG_ROOT="${XDG_CONFIG_HOME:-$HOME/.config}/pico"
BIN_ROOT="$HOME/.local/bin"
UNIT_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/pico-assistant.service"
AUTOSTART_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/pico.desktop"
PURGE_DATA=false

for arg in "$@"; do
    case "$arg" in
        --purge-data) PURGE_DATA=true ;;
        *) echo "Unknown option: $arg" >&2; exit 2 ;;
    esac
done

command -v systemctl >/dev/null 2>&1 || {
    echo "systemctl was not found; remove $UNIT_FILE manually if necessary." >&2
    exit 1
}

systemctl --user disable --now pico-assistant.service >/dev/null 2>&1 || true
rm -f -- "$UNIT_FILE" "$AUTOSTART_FILE"
systemctl --user daemon-reload >/dev/null 2>&1 || true
systemctl --user reset-failed pico-assistant.service >/dev/null 2>&1 || true

for binary in pico-cli pico-desktop; do
    link="$BIN_ROOT/$binary"
    if [[ -L "$link" && "$(readlink -- "$link")" == "$INSTALL_ROOT/$binary" ]]; then
        rm -f -- "$link"
    fi
done

launcher="$BIN_ROOT/pico"
if [[ -f "$launcher" && ! -L "$launcher" ]] && grep -q '^# Managed by Pico installer$' "$launcher"; then
    rm -f -- "$launcher"
fi

if [[ "$PURGE_DATA" == true ]]; then
    rm -rf -- "$INSTALL_ROOT" "$CONFIG_ROOT"
    echo "Pico binaries and user data removed."
else
    rm -f -- "$INSTALL_ROOT/pico-cli" "$INSTALL_ROOT/pico-desktop"
    echo "Pico startup service, desktop autostart and binaries removed."
    echo "Configuration and data preserved in $CONFIG_ROOT and $INSTALL_ROOT."
    echo "Pass --purge-data only when you explicitly want to erase that data."
fi
