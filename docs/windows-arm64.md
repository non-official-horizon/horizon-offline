# Windows ARM64

This fork can build the standalone game for `aarch64-pc-windows-msvc`.
The Nightly workflow cross-compiles it on `windows-latest`.

## Build from source

Use Windows 11 on ARM, or cross-compile from Windows x64. Install stable Rust, the
`aarch64-pc-windows-msvc` Rust target, Visual Studio C++ build tools for ARM64, and a Windows SDK
with ARM64 libraries. Install LLVM/Clang and put `clang.exe` on `PATH`; the `ring` dependency uses
Clang to compile its ARM64 code. The MSVC target also needs the Visual C++ linker and Windows import
libraries.

To run `horizon-prepare compile-exporters`, install JDK 25 and Python 3.10+; that command compiles
the Java exporters used by the game.

```powershell
rustup target add aarch64-pc-windows-msvc
cargo build --release --locked --target aarch64-pc-windows-msvc `
  -p horizon-client --bin horizon-client --features portable-client
```

## Releases and limitations

`horizon-windows-arm64.zip`, when available, is attached to this fork's Nightly release and
listed in its signed `SHA256SUMS`. Use the x64 ZIP under emulation when it is unavailable.

On Windows ARM64, `Graphics API: Auto` tries DirectX 12 before Vulkan following a device-loss observed
in testing. Vulkan remains selectable in settings.
