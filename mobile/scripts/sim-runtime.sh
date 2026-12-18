#!/usr/bin/env bash
# Sourced by sim-run and launch-check. Sets runtime and device_type.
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
# Both callers consume these outputs.
# shellcheck disable=SC2034
read -r runtime device_type <<<"$picked"
