# Working on Mustela VPN

Read `docs/ARCHITECTURE.md` first. It shows where each part lives.

## Build and test

- Rust unit tests: `cargo test --lib`
- Windows compile check from Linux: `cargo check --lib --tests --target x86_64-pc-windows-gnu`
- Full Linux build: `cmake -S . -B build -DCMAKE_BUILD_TYPE=Release && cmake --build build -j`
- Windows build: see the `windows` job in `.github/workflows/build.yml`. It uses MSVC, vcpkg, Qt, and Inno Setup.

## Conventions

- Most logic is Rust in `core/`. The Qt interface in `ui/main.cpp` only calls `invoke(action, ...)`.
- OS-specific code goes in `core/src/sys/`, not in shared modules.
- Keep `Cargo.lock` as committed. Run `git checkout Cargo.lock` before you commit.
- Do not commit binaries, provider profiles or keys.
- Bump the version in `CMakeLists.txt` and `core/Cargo.toml` together.
