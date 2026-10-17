#!/usr/bin/env bash
# Pair a phone to a desktop that BOTH belong to this agent: its own desktop dev
# build, its own simulator, its own ports, its own data dir.
#
#   SELFPAIR_ROOT=/scratch/dir SELFPAIR_TARGET=/scratch/cargo-target \
#     self-pair.sh [--declare full-app] <agent-tag>
#
# The signed phone build finds the Apple team itself (mobile/scripts/apple-team.sh).
#
# The desktop is a lane test app for job <agent-tag>: identifier
# app.hylla.test.slot<k>, the slot the job's test dir holds (as `lanes.py app`
# names it), data in <scratch root>/hylla-lanetest-<agent-tag>/data. Built as
# `app.hylla` it would share the installed app's state that macOS keys by
# identifier, outside HYLLA_DATA_DIR. Clear it, and free the slot, afterwards
# with `python3 -B .claude/tools/lanetest.py release <agent-tag>`.
#
# This script builds and launches; the pairing itself is `lanes.py pair`, the
# one implementation, which an agent with a running lane desktop and a
# `lanes.py sim` simulator calls directly.
#
# --declare full-app: once paired, the phone may start every command the shipped
# whole-app list names (`lanes.py pair --declare`, which runs `lanes.py
# declare`, which refuses any desktop but this tag's lane test app).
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

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

usage="usage: self-pair.sh [--declare full-app] <agent-tag>"
declare_list=""
declaring=0
if [[ ${1-} == --declare ]]; then
  (( $# >= 2 )) || { echo "$usage" >&2; exit 2; }
  declare_list=$2
  declaring=1
  shift 2
fi
tag=${1:?$usage}
root=${SELFPAIR_ROOT:?declare a scratch root outside the repo}
target=${SELFPAIR_TARGET:?declare a cargo target dir}
# SELFPAIR_RUNTIME and SELFPAIR_DEVICE_TYPE name the runtime and the device the
# phone runs on; each omitted, `lanes.py sim-pick` chooses from the installed
# runtimes (the newest iOS, and its own iPhone). A layout judged on one screen
# size says nothing about the others, so a walkthrough names the device it
# looks at. A fixed default goes stale as Xcode adds and drops runtimes.
# How long to keep the paired phone and its desktop alive after the checks,
# for a walkthrough driven from outside. Bounded, so a forgotten hold still
# ends and still deletes the simulator. 0 = exit at once.
hold=${SELFPAIR_HOLD_SECONDS:-0}
[[ $hold =~ ^[0-9]+$ ]] ||
  { echo "self-pair: SELFPAIR_HOLD_SECONDS must be a whole number of seconds, not '$hold'" >&2; exit 2; }

repo=$(cd "$here/../../.." && pwd)
tools="$repo/.claude/tools"
# Before minutes of building: a list that does not ship refuses now. Both apps
# are built from this checkout, not from a job worktree, so its list is the one
# the desktop ships and the one declared.
(( declaring == 0 )) ||
  python3 -B "$tools/lanes.py" declare "$tag" "$declare_list" --check --lane "$repo" >/dev/null
# Before minutes of building too: a runtime or device type the installed
# runtimes cannot make refuses now, naming what they can.
pick_args=()
[[ -z ${SELFPAIR_RUNTIME-} ]] || pick_args+=(--runtime "$SELFPAIR_RUNTIME")
[[ -z ${SELFPAIR_DEVICE_TYPE-} ]] || pick_args+=(--device-type "$SELFPAIR_DEVICE_TYPE")
picked=$(python3 -B "$tools/lanes.py" sim-pick ${pick_args[@]+"${pick_args[@]}"}) ||
  { echo "self-pair: no simulator to make (lanes.py sim-pick, above)" >&2; exit 3; }
read -r runtime device_type <<<"$picked"
[[ -n "$runtime" && -n "$device_type" ]] ||
  { echo "self-pair: lanes.py sim-pick printed '$picked', not a runtime and a device type" >&2; exit 1; }
echo "self-pair: simulator $device_type on $runtime"
# The tag is the lane test job. Its desktop runs as the job's SLOT, taken here
# before the build that compiles it in, through the one function `lanes.py app`
# names its desktop with: `lanes.py pair` and `declare` accept only that
# identity. The data dir is minted and the identifier recorded with it, so
# `lanetest.py release <tag>` clears both and frees the slot.
ident_line=$(python3 -B -c '
import sys
sys.path.insert(0, sys.argv[1])
import lanes, lanetest
try:
    print("\t".join(lanes.desktop_identity(sys.argv[2])))
except (lanes.LaneError, lanetest.LaneTestError, lanetest.reap.ReapError) as e:
    sys.exit(f"self-pair: {e}")
' "$tools" "$tag")
IFS=$'\t' read -r identifier product data <<<"$ident_line"
[[ -n "$identifier" && -n "$product" && -n "$data" ]] ||
  { echo "self-pair: no lane desktop identity for $tag" >&2; exit 1; }
work="$root/$tag"
shots="$work/shots"
mkdir -p "$shots"
bundle=io.hylla.mobile.dev
app="$repo/mobile/src-tauri/gen/apple/build/arm64-sim/Hylla Dev.app"

free_port() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1]);s.close()'; }

desktop_pid=""
udid=""
keeper=""
cleanup() {
  [[ -n "$desktop_pid" ]] && kill "$desktop_pid" 2>/dev/null || true
  [[ -n "${bin:-}" ]] && rm -rf "$(dirname "$bin")/hylla-app.bg.app" || true
  if [[ -n "$udid" ]]; then
    xcrun simctl shutdown "$udid" 2>/dev/null || true
    xcrun simctl delete "$udid" 2>/dev/null || true
  fi
  [[ -n "$keeper" ]] && kill "$keeper" 2>/dev/null || true
}
trap cleanup EXIT

say() { echo "self-pair: $*"; }

# 1. The desktop, with the embedded WebDriver server. `tauri/custom-protocol`
#    is not optional: without it the window points at a Vite dev server.
say "building the desktop"
(cd "$repo/app" && pnpm build)
#    TAURI_CONFIG is merged over tauri.conf.json by tauri-build and the
#    context macro alike, as `tauri build --config` does.
tauri_config=$(jq -nc --arg id "$identifier" --arg name "$product" \
  '{identifier: $id, productName: $name}')
(cd "$repo/app" && TAURI_CONFIG="$tauri_config" CARGO_TARGET_DIR="$target" \
  cargo build --manifest-path src-tauri/Cargo.toml --features wdio,tauri/custom-protocol)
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
# something else may hold by the time the desktop binds it. The phone link's
# port is taken by `lanes.py pair` as it turns the link on.
wd_port=$(free_port)

# In the BACKGROUND: its window shows behind whatever the developer is using and
# never takes his keyboard. focus.py wraps the binary in a bundle, launches it
# with `open -g`, and fails if it takes the front anyway.
say "starting the desktop $identifier in the background (webdriver $wd_port, data $data)"
focus_rc=0
#    `--job` gives it the tag's own HOME inside that test dir, never the
#    developer's: focus.py refuses a launch without one. `--owner-pid $$` ties
#    the desktop to this script, so a run killed before its trap still ends it.
launched=$(python3 -B "$tools/focus.py" open-binary "$bin" \
  --bundle-id "$identifier" --job "$tag" --owner-pid "$$" --log "$work/desktop.log" \
  --env "HYLLA_DATA_DIR=$data" --env "TAURI_WEBDRIVER_PORT=$wd_port" --seconds 5) || focus_rc=$?
desktop_pid=${launched%%$'\n'*}
desktop_pid=${desktop_pid#pid }
[[ "$desktop_pid" =~ ^[0-9]+$ ]] || desktop_pid=""
(( focus_rc == 0 )) || { echo "self-pair: the desktop failed to launch or took focus" >&2; exit 1; }
until curl -fsS -m 2 "http://127.0.0.1:$wd_port/status" >/dev/null 2>&1; do sleep 1; done

# 3. This agent's own simulator, minted by `lanes.py sim` as
#    `cas-sim-<tag>-<keeper pid>`: the only kind `lanes.py pair` drives. The
#    keeper outlives the hold, so no sweep takes the device mid-walkthrough.
sim_rc=0
sim_out=$(python3 -B "$tools/lanes.py" sim "$tag" --app "$app" --bundle-id "$bundle" \
  --device-type "$device_type" --runtime "$runtime" --ttl-minutes $(( hold / 60 + 60 ))) || sim_rc=$?
if [[ $sim_out =~ simulator\ ([0-9A-Fa-f-]+)\ owned\ by\ keeper\ pid\ ([0-9]+) ]]; then
  udid=${BASH_REMATCH[1]}
  keeper=${BASH_REMATCH[2]}
fi
say "$sim_out"
(( sim_rc == 0 )) && [[ -n "$udid" ]] ||
  { echo "self-pair: lanes.py sim failed (exit $sim_rc)" >&2; exit 1; }

# 4-8. Link on, link minted, typed into the phone, allowed on the desktop,
#    unlocked, and (with --declare) the list declared: `lanes.py pair`.
pair_args=(pair "$tag" --port "$wd_port" --udid "$udid" --shot "$shots/terminal.png")
(( declaring == 0 )) || pair_args+=(--declare "$declare_list" --lane "$repo")
python3 -B "$tools/lanes.py" "${pair_args[@]}"
grep -c 'remote rpc: attached session' "$work/desktop.log" >/dev/null ||
  { echo "self-pair: the desktop logged no attached session" >&2; exit 1; }
say "paired: $(grep 'admitted' "$work/desktop.log" | tail -1)"

# 9. The hold. Everything a walkthrough needs is printed; removing the marker
#    file ends the hold early, and the cleanup trap runs either way.
if (( hold > 0 )); then
  marker="$work/holding"
  : >"$marker"
  say "holding ${hold}s: simulator $udid, webdriver http://127.0.0.1:$wd_port"
  say "remove $marker to end the hold now"
  deadline=$(( SECONDS + hold ))
  while (( SECONDS < deadline )) && [[ -e "$marker" ]]; do sleep 1; done
  rm -f "$marker"
fi
