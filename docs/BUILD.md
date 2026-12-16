# Build Instructions

## Prerequisites

- Rust toolchain (`cargo` and `rustc`, edition 2021) with `Cargo.lock`
- **Linux:** C compiler (`cc`), `pkg-config`, ALSA / PipeWire development headers, `xkbcommon`
- **Windows:** MSVC Build Tools and Windows 10/11 SDK

## Building from Source

```bash
# Optimized release build (default for distribution)
cargo build --release --locked

# Debug build
cargo build --locked
```

Platform convenience scripts:
- Linux: `./scripts/install.sh --release` (or `--debug`, `--dry-run`, `--doctor`)
- Windows: `scripts\build.bat --release` (or `--debug`)
