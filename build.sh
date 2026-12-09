#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
for tool in cargo cmake c++ go; do
    command -v "$tool" >/dev/null 2>&1 || {
        printf 'Missing build tool: %s\n' "$tool" >&2
        exit 1
    }
done
case ${1-} in
    --test) cargo test --lib ;;
    "") ;;
    *) printf 'Usage: %s [--test]\n' "$0" >&2; exit 2 ;;
esac
if [ -f build/engines.cmake ]; then
    cmake -C build/engines.cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
else
    cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
fi
if [ -n "${RUSTVPN_BUILD_JOBS:-}" ]; then
    cmake --build build --parallel "$RUSTVPN_BUILD_JOBS"
else
    cmake --build build --parallel
fi
printf '\nRun: ./build/rustvpn 2>&1 | tee rustvpn-run.log\n'
