#!/usr/bin/env bash
# Install a built .app on a simulator (default: the booted one), launch it, and
# prove it stays up.
#
#   [SIM_RUNTIME=<runtime>] [SIM_DEVICE_TYPE=<type>] \
#     sim-run.sh <path/to/App.app> <bundle-identifier> [simulator-udid]
#   e.g. sim-run.sh 'src-tauri/gen/apple/build/arm64-sim/Hylla.app' io.hylla.mobile
#
# Signed (ios:build:sim*:signed) and unsigned builds land on the same path.
# Only a signed build can reach the Keychain; installing an unsigned one over
# it leaves a phone that cannot read its own device key (OSStatus -34018).
#
# Prints `<identifier>: <pid>` (simctl launch's own line). Exits 0 only if
# `kill -0 <pid>` still succeeds ALIVE_SECS (default 10 s) after launch — a shell that panics in
# run() still gets a pid from launchd, so the pid line alone proves nothing.
# Exists because no xtask gate job drives a sim.
#
# Rebuild note: `tauri ios build` fails with os error 66 while the previous
# gen/apple/build/arm64-sim/<product>.app exists; ios-clear-sim-output.sh
# removes it.
set -euo pipefail

ALIVE_SECS=${ALIVE_SECS-10}
if [[ ! $ALIVE_SECS =~ ^[0-9]+$ ]]; then
  echo "sim-run: ALIVE_SECS must be a whole number of seconds" >&2
  exit 2
fi

if [[ $# -lt 2 || $# -gt 3 ]]; then
  echo "usage: $0 <app-path> <bundle-identifier> [simulator-udid]" >&2
  exit 2
fi
app=$1
bundle_id=$2
device=${3:-booted}

if [[ ! -d "$app" ]]; then
  echo "sim-run: no .app bundle at $app" >&2
  exit 1
fi

# shellcheck source=sim-runtime.sh
source "$(dirname "$0")/sim-runtime.sh"

refuse() {
  {
    echo "sim-run: refused."
    echo "$1"
    echo "Wanted: $runtime"
    echo "Make one: xcrun simctl create sim-hylla $device_type $runtime"
    echo "Then pass its udid as the third argument."
  } >&2
  exit 3
}

# Prints the runtime of the one device $1 names, or a reason it cannot.
resolve_runtime() {
  jq -er --arg want "$1" '
    if (.devices | type) != "object" then
      error("The simulator list came back unreadable.")
    else
      [.devices | to_entries[] | .key as $runtime | .value[] |
        select(if $want == "booted" then .state == "Booted" else
          ((.udid // "" | ascii_downcase) == ($want | ascii_downcase)) or
          ((.name // "" | ascii_downcase) == ($want | ascii_downcase)) end) |
        $runtime] |
      if length == 1 then .[0] else
        (if $want == "booted" then "simulators are booted" else
          "simulators match \"\($want)\"" end) as $what |
        error("\(length) \($what), so there is nothing to check.")
      end
    end
  '

}

if ! devices_json=$(xcrun simctl list devices -j); then
  refuse "The simulator list could not be read."
fi
if ! device_runtime=$(printf '%s' "$devices_json" | resolve_runtime "$device"); then
  refuse "$device_runtime"
fi
if [[ "$device_runtime" != "$runtime" ]]; then
  refuse "Simulator \"$device\" runs $device_runtime."
fi

xcrun simctl install "$device" "$app"

launch_out=$(xcrun simctl launch "$device" "$bundle_id")
echo "$launch_out"

# simctl prints exactly `<id>: <pid>`; anything else is a failed launch.
if [[ ! "$launch_out" =~ ^"$bundle_id":\ ([1-9][0-9]*)$ ]]; then
  echo "sim-run: launch printed no pid for $bundle_id" >&2
  exit 1
fi
pid=${BASH_REMATCH[1]}

sleep "$ALIVE_SECS"

if ! kill -0 "$pid" 2>/dev/null; then
  echo "sim-run: $bundle_id (pid $pid) is not alive ${ALIVE_SECS} s after launch" >&2
  exit 1
fi
echo "sim-run: $bundle_id (pid $pid) alive after ${ALIVE_SECS} s"
