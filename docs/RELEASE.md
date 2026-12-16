# Release Guide

## Release Verification Checklist

1. Ensure `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` pass with zero errors.
2. Verify `Cargo.lock` is up to date (`--locked` builds succeed).
3. Run `./scripts/release.sh` on Linux to build optimized release binaries, inspect binary architectures via `file`, bundle `dist/pico-<version>-linux-<arch>.tar.gz`, and generate `dist/SHA256SUMS`.
4. Package DEB (`packaging/linux/deb/control`), RPM (`packaging/linux/rpm/pico.spec`), and AppImage (`packaging/linux/appimage/AppRun`) for `x86_64` and `aarch64` in CI.
5. Run `packaging/windows/package.ps1` on Windows (`x86_64` and `aarch64`) after `scripts\build.bat --release` to produce Windows ZIP/EXE artifacts with `pico.manifest`.
6. Verify upgrade preserves user configuration and rollback restores `.bak` binaries cleanly.
