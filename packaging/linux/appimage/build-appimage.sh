#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -lt 3 ]; then
  echo "Usage: $0 <bin-dir> <arch:x86_64|aarch64> <output-appimage>" >&2
  exit 1
fi

BIN_DIR="$1"
ARCH="$2"
OUTPUT_PATH="$3"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
APPDIR="$(mktemp -d "${TMPDIR:-/tmp}/pico-appdir.XXXXXX")"
trap 'rm -rf "$APPDIR"' EXIT

case "$ARCH" in
  x86_64|aarch64) ;;
  *)
    echo "Unsupported AppImage architecture: $ARCH (expected x86_64 or aarch64)" >&2
    exit 1
    ;;
esac

test -x "${BIN_DIR}/pico" || { echo "Missing ${BIN_DIR}/pico" >&2; exit 1; }
test -x "${BIN_DIR}/pico-gui" || { echo "Missing ${BIN_DIR}/pico-gui" >&2; exit 1; }

mkdir -p "${APPDIR}/usr/bin" "${APPDIR}/usr/share/applications" "${APPDIR}/usr/share/icons/hicolor/scalable/apps"
install -m 0755 "${BIN_DIR}/pico" "${APPDIR}/usr/bin/pico"
install -m 0755 "${BIN_DIR}/pico-gui" "${APPDIR}/usr/bin/pico-gui"
install -m 0755 "${REPO_ROOT}/packaging/linux/appimage/AppRun" "${APPDIR}/AppRun"
install -m 0644 "${REPO_ROOT}/packaging/linux/pico.desktop" "${APPDIR}/pico.desktop"
install -m 0644 "${REPO_ROOT}/packaging/linux/pico.desktop" "${APPDIR}/usr/share/applications/pico.desktop"
install -m 0644 "${REPO_ROOT}/packaging/linux/pico.svg" "${APPDIR}/pico.svg"
install -m 0644 "${REPO_ROOT}/packaging/linux/pico.svg" "${APPDIR}/usr/share/icons/hicolor/scalable/apps/pico.svg"
ln -sf pico.svg "${APPDIR}/.DirIcon"

TOOL="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [ -z "$TOOL" ]; then
  echo "Error: appimagetool is required to package an AppImage for ${ARCH}." >&2
  echo "Install appimagetool from https://github.com/AppImage/appimagetool/releases or set APPIMAGETOOL=/path/to/appimagetool." >&2
  exit 1
fi

mkdir -p "$(dirname "$OUTPUT_PATH")"
ARCH="$ARCH" "$TOOL" --appimage-extract-and-run "$APPDIR" "$OUTPUT_PATH"
chmod 0755 "$OUTPUT_PATH"
echo "Built AppImage: $OUTPUT_PATH"
