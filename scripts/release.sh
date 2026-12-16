#!/usr/bin/env bash
set -euo pipefail

SKIP_APPIMAGE=false
while [ "$#" -gt 0 ]; do
  case "$1" in
    --skip-appimage) SKIP_APPIMAGE=true ;;
    -h|--help)
      echo "Usage: $0 [--skip-appimage]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
  shift
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

ARCH="$(uname -m)"
VERSION="$(awk -F'"' '/^version =/{print $2; exit}' Cargo.toml)"
DIST_DIR="${REPO_ROOT}/dist"
BUNDLE_NAME="pico-${VERSION}-linux-${ARCH}"
STAGE_DIR="${DIST_DIR}/${BUNDLE_NAME}"

echo "Verifying locked dependencies and building release binaries..."
cargo build --release --locked --bin pico --bin pico-gui

rm -rf "$STAGE_DIR"
mkdir -p "${STAGE_DIR}/bin" "${STAGE_DIR}/config" "${STAGE_DIR}/configs" "${STAGE_DIR}/packaging/linux"
cp target/release/pico "${STAGE_DIR}/bin/pico"
cp target/release/pico-gui "${STAGE_DIR}/bin/pico-gui"
cp configs/pico.toml "${STAGE_DIR}/config/pico.toml"
cp configs/pico.toml "${STAGE_DIR}/configs/pico.toml"
cp packaging/linux/pico.desktop "${STAGE_DIR}/packaging/linux/pico.desktop"
cp packaging/linux/pico.svg "${STAGE_DIR}/packaging/linux/pico.svg"
cp packaging/linux/pico.service "${STAGE_DIR}/packaging/linux/pico.service"
cp LICENSE "${STAGE_DIR}/LICENSE"
install -m 0755 scripts/install.sh "${STAGE_DIR}/install.sh"

if command -v file >/dev/null 2>&1; then
  file "${STAGE_DIR}/bin/pico" "${STAGE_DIR}/bin/pico-gui"
fi

tar -C "$DIST_DIR" -czf "${DIST_DIR}/${BUNDLE_NAME}.tar.gz" "$BUNDLE_NAME"

if [ "$SKIP_APPIMAGE" != true ] && [[ "$ARCH" == "x86_64" || "$ARCH" == "aarch64" ]]; then
  bash packaging/linux/appimage/build-appimage.sh "${REPO_ROOT}/target/release" "$ARCH" "${DIST_DIR}/Pico-${ARCH}.AppImage"
fi

(
  cd "$DIST_DIR"
  files=("${BUNDLE_NAME}.tar.gz")
  if [ -f "Pico-${ARCH}.AppImage" ]; then
    files+=("Pico-${ARCH}.AppImage")
  fi
  sha256sum "${files[@]}" > SHA256SUMS
)
echo "Release archive created: ${DIST_DIR}/${BUNDLE_NAME}.tar.gz"
cat "${DIST_DIR}/SHA256SUMS"
