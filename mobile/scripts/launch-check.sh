#!/usr/bin/env bash
# Uploading orch only. Run before ios-testflight.sh; --debug is a diagnostic fallback.
set -euo pipefail
cd "$(dirname "$0")/.."

refuse() {
  echo "launch-check: refused: $*" >&2
  exit 1
}

case $#:${1:-} in
  0:) form=release; set -- --release ;;
  1:--debug) form=debug; shift ;;
  *) refuse "usage: launch-check.sh [--debug]" ;;
esac
commit=$(git rev-parse HEAD)
changes=$(git status --porcelain)
[[ -z $changes ]] || refuse "build from a clean checkout"
echo "commit $commit ($form)"

# shellcheck source=sim-runtime.sh
source scripts/sim-runtime.sh
name=hylla-launch-check
receipt="$HOME/.hylla-launch-check-udid"
udid=''
if [[ -f $receipt ]]; then
  udid=$(<"$receipt")
  [[ -n $udid ]] || refuse "empty ownership receipt"
fi

# Do not adopt somebody else's device, even if it has the right name.
check_device() {
  if [[ -n $udid && ! $udid =~ ^[[:xdigit:]]{8}(-[[:xdigit:]]{4}){3}-[[:xdigit:]]{12}$ ]]; then
    refuse "invalid simulator UDID"
  fi
  xcrun simctl list devices -j | jq -e --arg name "$name" --arg id "$udid" \
    --arg rt "$runtime" --arg type "$device_type" '
    if (.devices | type) != "object" then error("invalid simulator list") end |
    [.devices | to_entries[] | .key as $runtime | .value[] |
      select(.name == $name or .udid == $id) | . + {runtime: $runtime}] |
    if $id == "" then length == 0 else
      length == 1 and (.[0] | .name == $name and .udid == $id and
        .runtime == $rt and .deviceTypeIdentifier == $type and .state == "Shutdown")
    end' >/dev/null || refuse "$name must be unique, owned, shut down and match $runtime/$device_type"
}
check_device
if [[ -z $udid ]]; then
  udid=$(xcrun simctl create "$name" "$device_type" "$runtime")
  trap 'echo "launch-check: this run created $name $udid; a person must remove it." >&2' EXIT
  [[ -n $udid ]] || refuse "create returned no UDID"
  check_device
  printf '%s\n' "$udid" >"$receipt"
  trap - EXIT
fi
echo "simulator $name $udid"

# SDK and runtime are separate downloads. Warn, but let the build decide:
# not every Xcode version needs an exact runtime match.
if sdk=$(xcrun --sdk iphonesimulator --show-sdk-version 2>/dev/null) && [[ -n $sdk ]]; then
  missing=$(jq -r --arg sdk "$sdk" '
    [.runtimes[] | select(.platform == "iOS" and .isAvailable) | .version] |
    if index($sdk) == null then join(", ") else empty end' <<<"$runtimes_json")
  if [[ -n $missing ]]; then
    echo "launch-check: Xcode simulator SDK $sdk has no matching iOS runtime. Installed: $missing. Open Xcode to install $sdk if the build fails." >&2
  fi
fi

# Resolve the team once so the builder and the output filter know the same
# value even when it came from the keychain. Never put values in argv.
APPLE_DEVELOPMENT_TEAM=$(bash scripts/apple-team.sh)
export APPLE_DEVELOPMENT_TEAM
redact() {
  jq -Rr --unbuffered '
    reduce (env | to_entries[] | select(.key | startswith("APPLE_")) |
      .value | select(length > 0)) as $value (.; split($value) | join("[redacted]"))'
}
# The signed builder clears the last archive and app before rebuilding.
if ! bash scripts/ios-build-sim-signed.sh Hylla "$@" 2>&1 | redact >&2; then
  echo "launch-check: signed $form simulator build failed" >&2
  exit 1
fi
# Recheck after the build; another session may have booted the device.
check_device
shutdown_device() {
  if ! xcrun simctl shutdown "$udid"; then
    echo "launch-check: failed to shut down $udid" >&2
    exit 1
  fi
}
trap shutdown_device EXIT
xcrun simctl boot "$udid"
xcrun simctl bootstatus "$udid"
app=src-tauri/gen/apple/build/arm64-sim/Hylla.app
if ! ALIVE_SECS=20 bash scripts/sim-run.sh "$app" io.hylla.mobile "$udid"; then
  echo "launch-check: $form launch failed; last Hylla messages if available:" >&2
  xcrun simctl spawn "$udid" log show --last 1m --style compact \
    --predicate 'process == "Hylla"' 2>/dev/null | tail -n 20 | redact >&2 || true
  exit 1
fi
