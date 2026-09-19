#!/usr/bin/env bash
# Build a SIGNED debug simulator app ("Sign to Run Locally" under the team in
# APPLE_DEVELOPMENT_TEAM).
#
#   APPLE_DEVELOPMENT_TEAM=<team> ios-build-sim-signed.sh <product name> [tauri args...]
#   e.g. ios-build-sim-signed.sh 'Hylla Dev' --config src-tauri/tauri.dev.conf.json
#
# Exists because a `--no-sign` build carries no keychain entitlement: every
# Keychain call fails with OSStatus -34018, so the phone's device key cannot
# be stored and the link cannot pair.
#
# The team id is read from the environment only. tauri writes it into the
# tracked project.pbxproj and ExportOptions.plist while it builds, so the
# tracked gen/apple files are restored to their pre-build bytes on exit and the
# script fails if any tracked file in the repo still holds the id.
set -euo pipefail

if [[ -z "${APPLE_DEVELOPMENT_TEAM:-}" ]]; then
  echo "ios-build-sim-signed: APPLE_DEVELOPMENT_TEAM is unset or empty; a signed build needs it" >&2
  exit 2
fi
if [[ $# -lt 1 ]]; then
  echo "usage: $0 <product-name> [tauri ios build args...]" >&2
  exit 2
fi
product=$1
shift

cd "$(dirname "$0")/.."
repo=$(git rev-parse --show-toplevel)
build=src-tauri/gen/apple/build
app="$build/arm64-sim/$product.app"

snapshot=$(mktemp -t ios-gen-apple)
restore() {
  local status=$?
  tar -xf "$snapshot"
  rm -f -- "$snapshot"
  if git -C "$repo" grep -q -F -e "$APPLE_DEVELOPMENT_TEAM" -- .; then
    echo "ios-build-sim-signed: APPLE_DEVELOPMENT_TEAM is still in tracked files:" >&2
    git -C "$repo" grep -l -F -e "$APPLE_DEVELOPMENT_TEAM" -- . >&2
    exit 1
  fi
  exit "$status"
}
git ls-files -z src-tauri/gen/apple | tar --null -T - -cf "$snapshot"
trap restore EXIT

echo "ios-build-sim-signed: clearing previous '$product' simulator output"
bash scripts/ios-clear-sim-output.sh "$build" "$product"

node_modules/.bin/tauri ios build --debug --target aarch64-sim "$@"

if [[ ! -d "$app" ]]; then
  echo "ios-build-sim-signed: tauri exited 0 but left no app at $app" >&2
  exit 1
fi
codesign --verify --strict "$app"
echo "ios-build-sim-signed: signed $app"
