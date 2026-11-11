#!/usr/bin/env bash
# Install a built .app on a simulator (default: the booted one), launch it, and
# prove it stays up.
#
#   [SIM_RUNTIME=<runtime>] [SIM_DEVICE_TYPE=<type>] \
#     sim-run.sh <path/to/App.app> <bundle-identifier> [simulator-udid]
#   e.g. sim-run.sh 'src-tauri/gen/apple/build/arm64-sim/Hylla.app' io.hylla.mobile
#        sim-run.sh 'src-tauri/gen/apple/build/arm64-sim/Hylla Dev.app' io.hylla.mobile.dev
#
# Signed (ios:build:sim*:signed) and unsigned builds land on the same path.
# Only a signed build can reach the Keychain; installing an unsigned one over
# it leaves a phone that cannot read its own device key (OSStatus -34018).
#
# Prints `<identifier>: <pid>` (simctl launch's own line). Exits 0 only if
# `kill -0 <pid>` still succeeds 10 s after launch — a shell that panics in
# run() still gets a pid from launchd, so the pid line alone proves nothing.
# Exists because `cargo xtask ci` never builds an iOS target or drives a sim.
#
# Rebuild note: `tauri ios build` fails with os error 66 while the previous
# gen/apple/build/arm64-sim/<product>.app exists; ios-clear-sim-output.sh
# removes it.
set -euo pipefail

ALIVE_SECS=10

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

# The runtime the device must run, and the device type to make one with, from
# `xcrun simctl list runtimes --json`. SIM_RUNTIME and SIM_DEVICE_TYPE narrow
# it; omitted, it is the newest available iOS runtime and its own first iPhone.
# A fixed default goes stale as Xcode adds and drops runtimes.
if ! runtimes_json=$(xcrun simctl list runtimes --json); then
  echo "sim-run: refused: xcrun simctl list runtimes --json failed." >&2
  exit 3
fi
if ! picked=$(printf '%s' "$runtimes_json" | jq -er \
  --arg want_rt "${SIM_RUNTIME-}" --arg want_type "${SIM_DEVICE_TYPE-}" '
  (.runtimes // []) as $entries |
  ($entries | map("\(.identifier) (\(.name))") | join(", ") |
    if . == "" then "none" else . end) as $installed |
  (if $want_rt == "" then
    [$entries[] | select(.platform == "iOS" and .isAvailable == true and
      (.identifier | type == "string" and length > 0))] |
    if length == 0 then
      error("no available iOS runtime is installed; installed: \($installed). Install one in Xcode, or set SIM_RUNTIME")
    else sort_by([(.version // "") | scan("[0-9]+") | tonumber]) | last end
  else
    [$entries[] | select(.identifier == $want_rt or .name == $want_rt)] |
    if length == 0 then
      error("runtime \($want_rt) is not installed; installed: \($installed)")
    else .[0] |
      if .isAvailable == true then . else
        error("runtime \($want_rt) is installed but unavailable: \(.availabilityError // "simctl gives no reason")")
      end
    end
  end) as $rt |
  ($rt.supportedDeviceTypes // []) as $types |
  if ($types | length) == 0 then
    error("runtime \($rt.identifier) supports no device type")
  else
    (if $want_type == "" then
      [$types[] | select(.productFamily == "iPhone")] |
      if length == 0 then $types[0].identifier else .[0].identifier end
    else
      [$types[] | select(.name == $want_type or .identifier == $want_type)] |
      if length == 0 then
        error("runtime \($rt.identifier) does not support device type \($want_type); it supports: \($types | map(.name // .identifier) | join(", ")). Set SIM_DEVICE_TYPE to one of them, or unset it")
      else .[0].identifier end
    end) as $chosen |
    if ($chosen | type) != "string" or $chosen == "" then
      error("runtime \($rt.identifier) returned no device type identifier")
    else "\($rt.identifier) \($chosen)" end
  end
'); then
  echo "sim-run: refused: no runtime and device type to check against (above)." >&2
  exit 3
fi
read -r runtime device_type <<<"$picked"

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
