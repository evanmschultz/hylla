#!/usr/bin/env bash
# Build the desktop app with the embedded WebDriver server, for an agent that
# needs to drive `invoke()` from outside the app.
#
#   build-desktop-wdio.sh [target-dir]
#
# `tauri/custom-protocol` is not optional: without it Tauri builds in dev mode
# and the window points at a Vite dev server instead of the bundle just built.
set -euo pipefail
cd "$(dirname "$0")/../../app"

target=${1:-${CARGO_TARGET_DIR:?set CARGO_TARGET_DIR or pass a target dir}}

pnpm build
CARGO_TARGET_DIR="$target" cargo build --manifest-path src-tauri/Cargo.toml \
  --features wdio,tauri/custom-protocol

bin="$target/debug/hylla-app"
[[ -x "$bin" ]] || { echo "build-desktop-wdio: no binary at $bin" >&2; exit 1; }
echo "build-desktop-wdio: $bin"
