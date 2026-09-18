#!/usr/bin/env bash
# Install a built .app on the BOOTED simulator, launch it, and prove it stays up.
#
#   sim-run.sh <path/to/App.app> <bundle-identifier>
#   e.g. sim-run.sh 'src-tauri/gen/apple/build/arm64-sim/Hylla.app' io.hylla.mobile
#        sim-run.sh 'src-tauri/gen/apple/build/arm64-sim/Hylla Dev.app' io.hylla.mobile.dev
#
# Prints `<identifier>: <pid>` (simctl launch's own line). Exits 0 only if
# `kill -0 <pid>` still succeeds 10 s after launch — a shell that panics in
# run() still gets a pid from launchd, so the pid line alone proves nothing.
# Exists because `cargo xtask ci` never builds an iOS target or drives a sim.
#
# Rebuild note (HM-P1 (b)): `tauri ios build` fails with os error 66 while the
# previous gen/apple/build/arm64-sim/<product>.app exists; remove it first.
set -euo pipefail

ALIVE_SECS=10

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <app-path> <bundle-identifier>" >&2
  exit 2
fi
app=$1
bundle_id=$2

if [[ ! -d "$app" ]]; then
  echo "sim-run: no .app bundle at $app" >&2
  exit 1
fi

xcrun simctl install booted "$app"

launch_out=$(xcrun simctl launch booted "$bundle_id")
echo "$launch_out"

# simctl prints exactly `<id>: <pid>`; anything else is a failed launch.
if [[ ! "$launch_out" =~ ^"$bundle_id":\ ([0-9]+)$ ]]; then
  echo "sim-run: launch printed no pid for $bundle_id" >&2
  exit 1
fi
pid=${BASH_REMATCH[1]}

sleep "$ALIVE_SECS"

if ! kill -0 "$pid" 2>/dev/null; then
  echo "sim-run: $bundle_id (pid $pid) is not alive ${ALIVE_SECS}s after launch" >&2
  exit 1
fi
echo "sim-run: $bundle_id (pid $pid) alive after ${ALIVE_SECS}s"
