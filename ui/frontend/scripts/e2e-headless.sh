#!/usr/bin/env bash
# Start the live Wails app headless so Playwright (or any browser) can drive the
# REAL App IPC bindings over the devserver WebSocket — the only way to e2e the
# FE end-to-end without a native window. Proven to work in the hylla devcontainer
# (Xvfb + webkit2gtk-4.1). Idempotent; leaves `wails dev` running in the background.
#
# Why each piece (see memory [[wails-no-ctx-injection]]):
#   - Wails' devserver only starts alongside the native GTK window, which needs a
#     display → run under Xvfb (:99). xvfb-run is NOT used (xauth absent); we start
#     Xvfb directly.
#   - webkit2gtk 4.1 (not 4.0) is installed → the `-tags webkit2_41` build tag is
#     REQUIRED, else the CGO link fails.
#   - On the macOS bind-mount the devcontainer uses, rollup's concurrent chunk
#     writes to dist/ intermittently fail with EAGAIN ("Unknown system error -35").
#     So we build the frontend onto tmpfs (via symlinks), copy the finished output
#     into a REAL dist dir (go:embed cannot embed a symlink), and run `wails dev -s`
#     to skip wails' own (mount-bound) frontend rebuild. On a native FS the copy is
#     a harmless no-op-equivalent.
#
# Usage:   bash ui/frontend/scripts/e2e-headless.sh
#          (then: HYLLA_UI_STORAGE=dgraph for real data, default 'fake' for seeded)
set -uo pipefail
export PATH="$PATH:$(go env GOPATH)/bin"

# Storage adapter for the Wails Go host: honor a pre-set HYLLA_UI_STORAGE
# (e.g. `dgraph` for the real ingested graph), else default to the seeded
# `fake` adapter. Exported so the `wails dev` child process below inherits it.
export HYLLA_UI_STORAGE="${HYLLA_UI_STORAGE:-fake}"

FE="$(cd "$(dirname "$0")/.." && pwd)"          # ui/frontend
UIROOT="$(cd "$FE/.." && pwd)"                   # ui
PORT=34917
DISPLAY_NUM="${HYLLA_E2E_DISPLAY:-:99}"

pkill -f "wails dev" 2>/dev/null || true
pkill Xvfb 2>/dev/null || true
sleep 1

echo "== build frontend (tmpfs-staged to dodge the bind-mount rollup -35) =="
mkdir -p /tmp/hw-dist /tmp/hw-astro
rm -rf "$FE/.astro"; ln -sfn /tmp/hw-astro "$FE/.astro"
rm -rf "$FE/dist";   ln -sfn /tmp/hw-dist  "$FE/dist"
ln -sfn "$FE/node_modules" /tmp/node_modules     # let prerender chunks resolve deps from tmpfs
( cd "$FE" && pnpm build ) || { echo "FE build failed"; exit 1; }

echo "== materialize a REAL dist dir for go:embed =="
rm -f "$FE/dist"
mkdir -p "$FE/dist"
cp -r /tmp/hw-dist/. "$FE/dist/"

echo "== Xvfb $DISPLAY_NUM =="
[ -d /tmp/.X11-unix ] || mkdir -p /tmp/.X11-unix
Xvfb "$DISPLAY_NUM" -screen 0 1280x1024x24 >/tmp/xvfb.log 2>&1 &
sleep 3

echo "== wails dev (skip frontend rebuild; webkit2_41; devserver :$PORT) =="
export DISPLAY="$DISPLAY_NUM"
( cd "$UIROOT" && wails dev -s -m -tags webkit2_41 -devserver "localhost:$PORT" >/tmp/wails-dev.log 2>&1 & )

echo "== wait for :$PORT =="
for i in $(seq 1 60); do
  [ "$(curl -s -o /dev/null -w '%{http_code}' "http://localhost:$PORT/" 2>/dev/null)" = "200" ] && { echo "READY: http://localhost:$PORT (storage=$HYLLA_UI_STORAGE)"; exit 0; }
  sleep 4
done
echo "TIMEOUT waiting for :$PORT — see /tmp/wails-dev.log"; tail -20 /tmp/wails-dev.log; exit 1
