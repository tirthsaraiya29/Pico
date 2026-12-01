#!/usr/bin/env bash
set -Eeuo pipefail

INSTALL_ROOT="${PICO_INSTALL_DIR:-$HOME/.local/lib/pico}"
CONFIG_ROOT="${XDG_CONFIG_HOME:-$HOME/.config}/pico"
UNIT_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/pico-assistant.service"
AUTOSTART_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/pico.desktop"
BIN_ROOT="$HOME/.local/bin"
PATH_LAUNCHER="$BIN_ROOT/pico-assistant"
MANIFEST_NAME=".pico-install-manifest"
MANIFEST_VALUE="pico-installer-v1"
PURGE_DATA=false

for arg in "$@"; do
    case "$arg" in
        --purge-data) PURGE_DATA=true ;;
        *) echo "Unknown option: $arg" >&2; exit 2 ;;
    esac
done

if [[ ! -d "$INSTALL_ROOT" ]]; then
    echo "Pico install directory not found: $INSTALL_ROOT"
    exit 0
fi

# Verify ownership before removing any file, service, task or directory.
owned_install=false
if [[ -f "$INSTALL_ROOT/$MANIFEST_NAME" ]] && [[ "$(cat -- "$INSTALL_ROOT/$MANIFEST_NAME")" == "$MANIFEST_VALUE" ]]; then
    owned_install=true
elif [[ -f "$INSTALL_ROOT/pico-cli" && -f "$INSTALL_ROOT/pico-desktop" && -f "$UNIT_FILE" ]] && grep -Fq "$INSTALL_ROOT/pico-cli" "$UNIT_FILE"; then
    owned_install=true
fi
if [[ "$owned_install" != true ]]; then
    echo "This directory has no verifiable Pico installation marker. Nothing was removed." >&2
    exit 1
fi

unit_owned=false
if [[ -f "$UNIT_FILE" ]] && { grep -Fq "$MANIFEST_VALUE" "$UNIT_FILE" || grep -Fq "Description=Pico Local Assistant Runtime" "$UNIT_FILE"; } && grep -Fq "$INSTALL_ROOT/pico-cli" "$UNIT_FILE"; then
    unit_owned=true
fi

legacy_launcher_owned=false
if [[ -f "$BIN_ROOT/pico" && ! -L "$BIN_ROOT/pico" ]] && grep -q '^# Managed by Pico installer$' "$BIN_ROOT/pico"; then
    legacy_launcher_owned=true
fi

autostart_owned=false
if [[ -f "$AUTOSTART_FILE" ]]; then
    if grep -Fq "$MANIFEST_VALUE" "$AUTOSTART_FILE" && grep -Fq "$INSTALL_ROOT/bin/pico-assistant" "$AUTOSTART_FILE"; then
        autostart_owned=true
    elif grep -Fq "Name=Pico Companion" "$AUTOSTART_FILE" && grep -Fq "$BIN_ROOT/pico" "$AUTOSTART_FILE" && [[ "$legacy_launcher_owned" == true ]]; then
        autostart_owned=true
    fi
fi

if [[ "$unit_owned" == true ]]; then
    if command -v systemctl >/dev/null 2>&1; then
        systemctl --user disable --now pico-assistant.service >/dev/null 2>&1 || true
    else
        echo "systemctl unavailable; service file will be removed but the running daemon may need to be stopped manually." >&2
    fi
    rm -f -- "$UNIT_FILE"
fi
if [[ "$autostart_owned" == true ]]; then
    rm -f -- "$AUTOSTART_FILE"
fi
if command -v systemctl >/dev/null 2>&1 && [[ "$unit_owned" == true ]]; then
    systemctl --user daemon-reload >/dev/null 2>&1 || true
    systemctl --user reset-failed pico-assistant.service >/dev/null 2>&1 || true
fi

# Remove the namespaced launcher only when it points to this exact Pico install.
if [[ -L "$PATH_LAUNCHER" && "$(readlink -- "$PATH_LAUNCHER")" == "$INSTALL_ROOT/bin/pico-assistant" ]]; then
    rm -f -- "$PATH_LAUNCHER"
fi

# Clean up only the exact legacy symlinks/scripts created by older Pico builds.
for binary in pico-cli pico-desktop; do
    link="$BIN_ROOT/$binary"
    if [[ -L "$link" && "$(readlink -- "$link")" == "$INSTALL_ROOT/$binary" ]]; then
        rm -f -- "$link"
    fi
done
legacy_launcher="$BIN_ROOT/pico"
if [[ "$legacy_launcher_owned" == true ]]; then
    rm -f -- "$legacy_launcher"
fi

if [[ "$PURGE_DATA" == true ]]; then
    rm -rf -- "$INSTALL_ROOT" "$CONFIG_ROOT"
    echo "Pico binaries and user data removed."
else
    rm -f -- "$INSTALL_ROOT/pico-cli" "$INSTALL_ROOT/pico-desktop" "$INSTALL_ROOT/pico-wakeword.py" "$INSTALL_ROOT/bin/pico-assistant"
    runtime_marker="$INSTALL_ROOT/.runtime/.pico-runtime-manifest"
    if [[ -f "$runtime_marker" ]] && [[ "$(cat -- "$runtime_marker")" == "pico-wake-runtime-v1" ]]; then
        rm -rf -- "$INSTALL_ROOT/.runtime"
    fi
    rmdir -- "$INSTALL_ROOT/bin" 2>/dev/null || true
    echo "Pico startup integration and executables removed."
    echo "Configuration and data preserved in $CONFIG_ROOT and $INSTALL_ROOT."
    echo "The installer manifest and uninstaller remain so the install can be safely re-run or fully purged later."
    echo "Pass --purge-data only when you explicitly want to erase that data."
fi
