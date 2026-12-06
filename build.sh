#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
for tool in cargo cmake c++ go; do
    command -v "$tool" >/dev/null 2>&1 || {
        printf 'Missing build tool: %s\n' "$tool" >&2
        exit 1
    }
done
cargo test --lib --locked --offline
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build --parallel 2
printf '\nRun: ./build/rustvpn 2>&1 | tee rustvpn-run.log\n'
