#!/usr/bin/env bash
# Pair a phone to a desktop that BOTH belong to this agent: its own desktop dev
# build, its own simulator, its own ports, its own data dir.
#
#   SELFPAIR_ROOT=/scratch/dir SELFPAIR_TARGET=/scratch/cargo-target self-pair.sh <agent-tag>
#
# The signed phone build finds the Apple team itself (mobile/scripts/apple-team.sh).
#
# Add SELFPAIR_HOLD_SECONDS=<n> to keep both alive for a walkthrough.
#
# Why it exists: the phone app shows the pair screen and NOTHING else until it
# is paired, so no agent could see the terminal, the header or the modifier bar.
# `remote_pairing_show` is a Tauri command, and the real-app WebDriver tier
# (`app/tests/real-app/README.md`) can call any Tauri command from outside, so
# an agent can mint its own pairing link with no human and no second machine.
#
# Isolation is the point: every port, device, data dir and build dir below is
# per-agent. It NEVER touches the booted device or the installed app's data.
set -euo pipefail

tag=${1:?usage: self-pair.sh <agent-tag>}
root=${SELFPAIR_ROOT:?declare a scratch root outside the repo}
target=${SELFPAIR_TARGET:?declare a cargo target dir}
# The runtime the phone app runs on. iOS 27 refuses to launch it: the Tauri iOS
# template has not adopted the UIScene life cycle, which that SDK requires.
runtime=${SELFPAIR_RUNTIME:-com.apple.CoreSimulator.SimRuntime.iOS-26-4}
# The device the phone runs on: a layout judged on one screen size says nothing
# about the others, so a walkthrough names the phone or tablet it looks at.
device_type=${SELFPAIR_DEVICE_TYPE:-iPhone 17}
# How long to keep the paired phone and its desktop alive after the checks,
# for a walkthrough driven from outside. Bounded, so a forgotten hold still
# ends and still deletes the simulator. 0 = exit at once.
hold=${SELFPAIR_HOLD_SECONDS:-0}
[[ $hold =~ ^[0-9]+$ ]] ||
  { echo "self-pair: SELFPAIR_HOLD_SECONDS must be a whole number of seconds, not '$hold'" >&2; exit 2; }

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
work="$root/$tag"
data="$work/data"
shots="$work/shots"
mkdir -p "$data" "$shots"
device_name="hylla-selfpair-$tag"
bundle=io.hylla.mobile.dev
app="$repo/mobile/src-tauri/gen/apple/build/arm64-sim/Hylla Dev.app"

free_port() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1]);s.close()'; }

desktop_pid=""
udid=""
cleanup() {
  [[ -n "$desktop_pid" ]] && kill "$desktop_pid" 2>/dev/null || true
  [[ -n "${bin:-}" ]] && rm -rf "$(dirname "$bin")/hylla-app.bg.app" || true
  if [[ -n "$udid" ]]; then
    xcrun simctl shutdown "$udid" 2>/dev/null || true
    xcrun simctl delete "$udid" 2>/dev/null || true
  fi
}
trap cleanup EXIT

say() { echo "self-pair: $*"; }

# 1. The desktop, with the embedded WebDriver server. `tauri/custom-protocol`
#    is not optional: without it the window points at a Vite dev server.
say "building the desktop"
(cd "$repo/app" && pnpm build)
(cd "$repo/app" && CARGO_TARGET_DIR="$target" cargo build --manifest-path src-tauri/Cargo.toml \
  --features wdio,tauri/custom-protocol)
bin="$target/debug/hylla-app"
[[ -x "$bin" ]] || { echo "self-pair: no desktop binary at $bin" >&2; exit 1; }

# 2. The phone, SIGNED. An unsigned build cannot reach the Keychain
#    (OSStatus -34018) and reads as a lock that never opens.
say "building the phone app"
#    A bundle on disk is never evidence the build ran: the signed build refuses
#    up front on a dirty gen/apple, leaving a previous build's app in place, so
#    swallowing its status pairs against stale bytes and calls it a pass.
(cd "$repo/mobile" && pnpm ios:build:sim:dev:signed) ||
  { echo "self-pair: the signed phone build failed or refused; not pairing against a previous build" >&2; exit 1; }
[[ -d "$app" ]] || { echo "self-pair: no app bundle at $app" >&2; exit 1; }
codesign --verify --strict "$app"

# Taken only now: a port found free before minutes of building is a port
# something else may hold by the time the desktop binds it.
wd_port=$(free_port)
link_port=$(free_port)

# In the BACKGROUND: its window shows behind whatever the developer is using and
# never takes his keyboard. focus.py wraps the binary in a bundle, launches it
# with `open -g`, and fails if it takes the front anyway.
say "starting the desktop in the background (webdriver $wd_port)"
focus_rc=0
launched=$(python3 -B "$repo/.claude/tools/focus.py" open-binary "$bin" \
  --bundle-id "app.hylla.test.selfpair" --log "$work/desktop.log" \
  --env "HYLLA_DATA_DIR=$data" --env "TAURI_WEBDRIVER_PORT=$wd_port" --seconds 5) || focus_rc=$?
desktop_pid=${launched#pid }
[[ "$desktop_pid" =~ ^[0-9]+$ ]] || desktop_pid=""
(( focus_rc == 0 )) || { echo "self-pair: the desktop failed to launch or took focus" >&2; exit 1; }
until curl -fsS -m 2 "http://127.0.0.1:$wd_port/status" >/dev/null 2>&1; do sleep 1; done

session=$(curl -fsS -X POST "http://127.0.0.1:$wd_port/session" \
  -H 'content-type: application/json' \
  -d '{"capabilities":{"alwaysMatch":{},"firstMatch":[{}]}}')
sid=$(jq -r '.value.sessionId' <<<"$session")
invoke() { # invoke <command-name> [<args-json>]
  local body args=${2-}
  [[ -n "$args" ]] || args='{}'
  body=$(jq -n --arg cmd "$1" --argjson args "$args" '{
    script: "const d=arguments[arguments.length-1];window.__TAURI_INTERNALS__.invoke(arguments[0],arguments[1]).then(v=>d({view:v})).catch(e=>d({error:e}));",
    args: [$cmd, $args]
  }')
  curl -fsS -X POST "http://127.0.0.1:$wd_port/session/$sid/execute/async" \
    -H 'content-type: application/json' -d "$body"
}

# 3. The declaration: the settings.db `phone_link` row, turned on at this
#    agent's port through the same save the Settings panel makes. Loopback
#    only: the simulator shares it, and the port never touches the LAN.
say "turning the phone link on at 127.0.0.1:$link_port"
shown=$(invoke remote_link_settings_show)
settings=$(jq -c --arg listen "127.0.0.1:$link_port" \
  '(.value.view.settings // .value.view.shipped) + {enabled: true, listen: $listen}' <<<"$shown")
saved=$(invoke remote_link_settings_save "{\"settings\":$settings}")
jq -e '.value.view.listening == true' <<<"$saved" >/dev/null ||
  { echo "self-pair: the phone link was saved but is not listening: $saved" >&2; exit 1; }

# 4. The link, minted over the app's own IPC.
view=$(invoke remote_pairing_show)
link=$(jq -r '.value.view.link // empty' <<<"$view")
[[ -n "$link" ]] || { echo "self-pair: no pairing link: $view" >&2; exit 1; }
say "fingerprint $(jq -r '.value.view.fingerprint' <<<"$view")"

# 5. This agent's own simulator.
udid=$(xcrun simctl create "$device_name" "$device_type" "$runtime")
say "simulator $udid"
xcrun simctl boot "$udid"
xcrun simctl bootstatus "$udid" -b
xcrun simctl install "$udid" "$app"
xcrun simctl launch "$udid" "$bundle"

# WKWebView content is absent from `idb ui describe-all`, but `describe-point`
# reaches it, so the centre column is walked for an exact label — the same walk
# `mobile/src-tauri/tests/faceid_sim.rs` uses, and it survives a layout change
# that fixed coordinates would not.
find_label() { # find_label <label> -> "x y" or empty
  local label=$1 w h y=0 el
  read -r w h < <(idb ui describe-all --udid "$udid" |
    jq -r '.[0].frame | "\(.width | floor) \(.height | floor)"')
  while (( y < h )); do
    if el=$(idb ui describe-point --udid "$udid" $(( w / 2 )) "$y" 2>/dev/null); then
      if [[ $(jq -r '.AXLabel // empty' <<<"$el") == "$label" ]]; then
        jq -r '.frame | "\(.x + .width / 2 | floor) \(.y + .height / 2 | floor)"' <<<"$el"
        return 0
      fi
    fi
    y=$(( y + 12 ))
  done
  return 1
}
wait_tap() { # wait_tap <label>
  local label=$1 deadline=$(( SECONDS + 90 )) at
  until at=$(find_label "$label"); do
    (( SECONDS < deadline )) || { echo "self-pair: '$label' never appeared" >&2; exit 1; }
    sleep 1
  done
  # shellcheck disable=SC2086 # two coordinates, deliberately split
  idb ui tap --udid "$udid" $at
}

# 6. Pair. The link goes straight into the field under More: it is a one-time
#    secret and the field masks it, so nothing else on the phone ever holds it.
wait_tap More
wait_tap "No camera? Paste the pairing link"
idb ui text --udid "$udid" "$link"
# The first tap can land inside iOS's own keyboard tutorial sheet; dismissing it
# costs one tap and leaves the field filled.
find_label Continue >/dev/null && wait_tap Continue || true
wait_tap Pair

# 7. The owner's Allow, on the desktop: the code alone pairs nothing.
deadline=$(( SECONDS + 90 ))
until id=$(invoke remote_pairing_show | jq -er '.value.view.requests[0].id'); do
  (( SECONDS < deadline )) || { echo "self-pair: the phone never asked the desktop" >&2; exit 1; }
  sleep 1
done
invoke remote_pairing_decide "{\"id\":\"$id\",\"allow\":true}" >/dev/null

# 8. Past the lock. The simulator answers the prompt with a notification.
xcrun simctl spawn "$udid" notifyutil -s com.apple.BiometricKit.enrollmentChanged 1
xcrun simctl spawn "$udid" notifyutil -p com.apple.BiometricKit.enrollmentChanged
wait_tap Unlock
sleep 2
xcrun simctl spawn "$udid" notifyutil -p com.apple.BiometricKit_Sim.pearl.match

sleep 6
idb screenshot --udid "$udid" "$shots/terminal.png"
say "READ THIS SCREENSHOT: $shots/terminal.png"
grep -c 'remote rpc: attached session' "$work/desktop.log" >/dev/null ||
  { echo "self-pair: the desktop logged no attached session" >&2; exit 1; }
say "paired: $(grep 'admitted' "$work/desktop.log" | tail -1)"

# 9. The hold. Everything a walkthrough needs is printed; removing the marker
#    file ends the hold early, and the cleanup trap runs either way.
if (( hold > 0 )); then
  marker="$work/holding"
  : >"$marker"
  say "holding ${hold}s: simulator $udid, webdriver http://127.0.0.1:$wd_port session $sid"
  say "remove $marker to end the hold now"
  deadline=$(( SECONDS + hold ))
  while (( SECONDS < deadline )) && [[ -e "$marker" ]]; do sleep 1; done
  rm -f "$marker"
fi
