#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
PREFIX="${HOME}/.local"
CONFIG_DIR="${XDG_CONFIG_HOME:-${HOME}/.config}/pico"
DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}/pico"
PROFILE="release"
ACTION="install"

usage() {
  cat <<'EOF'
Pico 2.0 Linux Source Installer

Usage: install.sh [OPTIONS]
  --release      Build optimized release binaries (default)
  --debug        Build debug binaries
  --prefix DIR   Install prefix (default: ~/.local)
  --doctor       Print architecture, distro, audio, and display diagnostics
  --uninstall    Remove installed binaries and service entries (preserves config)
  --dry-run      Verify environment and print install plan without modifying files
  -h, --help     Show this help message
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
  echo "Cargo        : $(command -v cargo >/dev/null 2>&1 && cargo --version || echo missing)"
  echo "Rustc        : $(command -v rustc >/dev/null 2>&1 && rustc --version || echo missing)"
}

check_prereqs() {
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
    --prefix) shift; PREFIX="${1:?Missing --prefix argument}" ;;
    --doctor) ACTION="doctor" ;;
    --uninstall) ACTION="uninstall" ;;
    --dry-run) ACTION="dry-run" ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage; exit 1 ;;
  esac
  shift
done

case "$ACTION" in
  doctor)
    print_doctor
    exit 0
    ;;
  uninstall)
    rm -f "${PREFIX}/bin/pico" "${PREFIX}/bin/pico-gui"
    rm -f "${HOME}/.local/share/applications/pico.desktop"
    rm -f "${HOME}/.config/autostart/pico.desktop"
    rm -f "${HOME}/.config/systemd/user/pico.service"
    echo "Uninstalled Pico binaries and service entries. Preserved config in ${CONFIG_DIR}."
    exit 0
    ;;
  dry-run)
    print_doctor
    echo "Dry-run: would build profile=${PROFILE} from ${REPO_ROOT} and install to ${PREFIX}/bin"
    exit 0
    ;;
  install)
    print_doctor
    check_prereqs
    cd "$REPO_ROOT"
    if [ "$PROFILE" = "release" ]; then
      cargo build --release --locked --bin pico --bin pico-gui
      SRC_DIR="target/release"
    else
      cargo build --locked --bin pico --bin pico-gui
      SRC_DIR="target/debug"
    fi
    install -d "${PREFIX}/bin" "${CONFIG_DIR}" "${DATA_DIR}" "${HOME}/.local/share/applications" "${HOME}/.config/autostart"
    install -m 0755 "${SRC_DIR}/pico" "${PREFIX}/bin/pico"
    install -m 0755 "${SRC_DIR}/pico-gui" "${PREFIX}/bin/pico-gui"
    if [ ! -f "${CONFIG_DIR}/pico.toml" ]; then
      install -m 0644 "${REPO_ROOT}/configs/pico.toml" "${CONFIG_DIR}/pico.toml"
    fi
    install -m 0644 "${REPO_ROOT}/packaging/linux/pico.desktop" "${HOME}/.local/share/applications/pico.desktop"
    install -m 0644 "${REPO_ROOT}/packaging/linux/pico.desktop" "${HOME}/.config/autostart/pico.desktop"
    if command -v systemctl >/dev/null 2>&1; then
      install -d "${HOME}/.config/systemd/user"
      install -m 0644 "${REPO_ROOT}/packaging/linux/pico.service" "${HOME}/.config/systemd/user/pico.service"
      systemctl --user daemon-reload >/dev/null 2>&1 || true
    fi
    echo "Installed Pico (${PROFILE}) to ${PREFIX}/bin."
    ;;
esac
