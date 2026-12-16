#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -f "${SCRIPT_DIR}/../Cargo.toml" ]; then
  REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
else
  REPO_ROOT="${SCRIPT_DIR}"
fi
PREFIX="${HOME}/.local"
CONFIG_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/pico"
DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}/pico"
PROFILE="release"
ACTION="install"
FROM_ARCHIVE=false

if [ ! -f "${REPO_ROOT}/Cargo.toml" ] && [ -x "${SCRIPT_DIR}/bin/pico" ] && [ -x "${SCRIPT_DIR}/bin/pico-gui" ]; then
  FROM_ARCHIVE=true
fi

usage() {
  cat <<'EOF'
Pico 2.0 Linux Installer

Usage: install.sh [OPTIONS]
  --release        Build optimized release binaries (default when building from source)
  --debug          Build debug binaries from source
  --from-archive   Install prebuilt binaries from extracted release archive (./bin/pico, ./bin/pico-gui)
  --prefix DIR     Install prefix (default: ~/.local)
  --doctor         Print architecture, distro, audio, and display diagnostics
  --uninstall      Disable service and remove installed binaries/units (preserves config)
  --dry-run        Verify environment and print install plan without modifying files
  -h, --help       Show this help message
EOF
}

detect_arch() {
  case "$(uname -m)" in
    x86_64|amd64) echo "x86_64" ;;
    aarch64|arm64) echo "aarch64" ;;
    *) echo "unsupported:$(uname -m)" ;;
  esac
}

detect_distro() {
  if [ -r /etc/os-release ]; then
    # shellcheck disable=SC1091
    . /etc/os-release
    echo "${ID:-unknown}"
  else
    echo "unknown"
  fi
}

detect_pkg_manager() {
  for mgr in dnf apt-get pacman zypper apk; do
    if command -v "$mgr" >/dev/null 2>&1; then
      echo "$mgr"
      return 0
    fi
  done
  echo "unknown"
}

detect_display() {
  if [ -n "${WAYLAND_DISPLAY:-}" ]; then
    echo "wayland"
  elif [ -n "${DISPLAY:-}" ]; then
    echo "x11"
  else
    echo "headless"
  fi
}

detect_audio() {
  if command -v wpctl >/dev/null 2>&1 || command -v pw-cli >/dev/null 2>&1; then
    echo "pipewire"
  elif command -v pactl >/dev/null 2>&1; then
    echo "pulseaudio"
  elif [ -d /dev/snd ]; then
    echo "alsa"
  else
    echo "none"
  fi
}

print_doctor() {
  echo "Architecture : $(detect_arch)"
  echo "Distro       : $(detect_distro)"
  echo "Pkg Manager  : $(detect_pkg_manager)"
  echo "Display      : $(detect_display)"
  echo "Audio Stack  : $(detect_audio)"
  echo "Systemd User : $(command -v systemctl >/dev/null 2>&1 && echo available || echo unavailable)"
  echo "Mode         : $([ "$FROM_ARCHIVE" = true ] && echo prebuilt-archive || echo source-build)"
  echo "Cargo        : $(command -v cargo >/dev/null 2>&1 && cargo --version || echo missing)"
  echo "Rustc        : $(command -v rustc >/dev/null 2>&1 && rustc --version || echo missing)"
}

check_prereqs() {
  if [ "$FROM_ARCHIVE" = true ]; then
    if [ ! -x "${SCRIPT_DIR}/bin/pico" ] || [ ! -x "${SCRIPT_DIR}/bin/pico-gui" ]; then
      echo "Prebuilt archive binaries missing in ${SCRIPT_DIR}/bin." >&2
      exit 1
    fi
    return 0
  fi
  local missing=0
  for cmd in cargo rustc cc pkg-config; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
      echo "Missing build prerequisite: $cmd" >&2
      missing=1
    fi
  done
  if [ "$missing" -ne 0 ]; then
    echo "Install Rust (https://rustup.rs) and C/ALSA/xkbcommon dev headers for $(detect_pkg_manager)." >&2
    exit 1
  fi
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --release) PROFILE="release" ;;
    --debug) PROFILE="debug" ;;
    --from-archive) FROM_ARCHIVE=true ;;
    --prefix) shift; PREFIX="${1:?Missing --prefix argument}" ;;
    --doctor) ACTION="doctor" ;;
    --uninstall) ACTION="uninstall" ;;
    --dry-run) ACTION="dry-run" ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage; exit 1 ;;
  esac
  shift
done

BIN_DIR="${PREFIX}/bin"

case "$ACTION" in
  doctor)
    print_doctor
    exit 0
    ;;
  uninstall)
    if command -v systemctl >/dev/null 2>&1; then
      systemctl --user disable --now pico.service >/dev/null 2>&1 || true
    fi
    rm -f "${BIN_DIR}/pico" "${BIN_DIR}/pico-gui"
    rm -f "${HOME}/.local/share/applications/pico.desktop"
    rm -f "${HOME}/.config/autostart/pico.desktop"
    rm -f "${HOME}/.config/systemd/user/pico.service"
    if command -v systemctl >/dev/null 2>&1; then
      systemctl --user daemon-reload >/dev/null 2>&1 || true
    fi
    echo "Uninstalled Pico binaries and service entries. Preserved config in ${CONFIG_DIR}."
    exit 0
    ;;
  dry-run)
    print_doctor
    echo "Dry-run: would install profile=${PROFILE} (from_archive=${FROM_ARCHIVE}) into ${BIN_DIR}"
    echo "Dry-run: systemd unit ExecStart=${BIN_DIR}/pico --log"
    exit 0
    ;;
  install)
    print_doctor
    check_prereqs
    if [ "$FROM_ARCHIVE" = true ]; then
      SRC_DIR="${SCRIPT_DIR}/bin"
    else
      cd "$REPO_ROOT"
      if [ "$PROFILE" = "release" ]; then
        cargo build --release --locked --bin pico --bin pico-gui
        SRC_DIR="${REPO_ROOT}/target/release"
      else
        cargo build --locked --bin pico --bin pico-gui
        SRC_DIR="${REPO_ROOT}/target/debug"
      fi
    fi

    install -d "${BIN_DIR}" "${CONFIG_DIR}" "${DATA_DIR}" "${HOME}/.local/share/applications" "${HOME}/.config/autostart" "${HOME}/.local/share/icons/hicolor/scalable/apps"
    install -m 0755 "${SRC_DIR}/pico" "${BIN_DIR}/pico"
    install -m 0755 "${SRC_DIR}/pico-gui" "${BIN_DIR}/pico-gui"

    CFG_SRC="${REPO_ROOT}/configs/pico.toml"
    [ -f "$CFG_SRC" ] || CFG_SRC="${SCRIPT_DIR}/config/pico.toml"
    if [ ! -f "${CONFIG_DIR}/pico.toml" ] && [ -f "$CFG_SRC" ]; then
      install -m 0644 "$CFG_SRC" "${CONFIG_DIR}/pico.toml"
    fi

    DESKTOP_SRC="${REPO_ROOT}/packaging/linux/pico.desktop"
    ICON_SRC="${REPO_ROOT}/packaging/linux/pico.svg"
    SERVICE_SRC="${REPO_ROOT}/packaging/linux/pico.service"

    if [ -f "$DESKTOP_SRC" ]; then
      sed "s|^Exec=.*|Exec=${BIN_DIR}/pico-gui|" "$DESKTOP_SRC" > "${HOME}/.local/share/applications/pico.desktop"
      sed "s|^Exec=.*|Exec=${BIN_DIR}/pico-gui --hidden|" "$DESKTOP_SRC" > "${HOME}/.config/autostart/pico.desktop"
      chmod 0644 "${HOME}/.local/share/applications/pico.desktop" "${HOME}/.config/autostart/pico.desktop"
    fi
    if [ -f "$ICON_SRC" ]; then
      install -m 0644 "$ICON_SRC" "${HOME}/.local/share/icons/hicolor/scalable/apps/pico.svg"
    fi

    if command -v systemctl >/dev/null 2>&1; then
      install -d "${HOME}/.config/systemd/user"
      if [ -f "$SERVICE_SRC" ]; then
        sed "s|^ExecStart=.*|ExecStart=${BIN_DIR}/pico --log|" "$SERVICE_SRC" > "${HOME}/.config/systemd/user/pico.service"
      else
        cat > "${HOME}/.config/systemd/user/pico.service" <<EOF
[Unit]
Description=Pico Local-First Desktop Voice Assistant Daemon
After=graphical-session.target pipewire.service pipewire-pulse.service
PartOf=graphical-session.target

[Service]
Type=simple
ExecStart=${BIN_DIR}/pico --log
Restart=on-failure
RestartSec=3
Environment=RUST_LOG=info

[Install]
WantedBy=graphical-session.target
EOF
      fi
      chmod 0644 "${HOME}/.config/systemd/user/pico.service"
      if systemctl --user show-environment >/dev/null 2>&1; then
        systemctl --user daemon-reload
        systemctl --user enable --now pico.service
      else
        echo "Note: systemd user session not active; unit written to ${HOME}/.config/systemd/user/pico.service"
      fi
    fi

    echo "Installed Pico (${PROFILE}) to ${BIN_DIR}."
    ;;
esac
