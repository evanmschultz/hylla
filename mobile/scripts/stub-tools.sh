#!/bin/sh
# Stands in for the tools the scripts here call, chosen by the name it is run
# as. keychainFixture.ts links it into place as `security`, `codesign`, `xcrun`
# or `tauri`; it is never run under its own name, so it needs no executable bit
# here.
#
# One file that tests LINK to, never a script each test writes for itself: macOS
# charges the first exec of every newly created executable file, and serves
# that charge one at a time across the whole machine, so test files running side
# by side queue behind each other. A link to a file that has already run is not
# charged again. Measured on a signed-build case with two stubs: 490 ms of
# script became 120 ms alone, and 2.1 s became 0.4 s with six copies at once.
#
# `security` and `codesign` answer from, and log to, the parent of the bin dir
# they are linked into. `xcrun` serves the `simctl list` JSON in the file
# FAKE_DEVICES names and reports an install by name. `tauri` runs inside a
# fixture repo that a test commits and then compares against, so it takes its
# orders from the environment and writes its record outside the repo:
#   SEEN         a dir to record the args, team and debug setting it was handed, and the
#                signal to leave a simulator app behind as a real build does
#   TAURI_STAGES non-empty: also stage everything, as a concurrent actor might

case ${0##*/} in
  security)
    d=${0%/*}/..
    echo "$*" >>"$d/calls"
    case ${1:-} in
      find-identity)
        cat "$d/identities"
        if [ -f "$d/identity-exit" ]; then
          exit "$(cat "$d/identity-exit")"
        fi
        ;;
      find-certificate) cat "$d/certs" ;;
      *) exit 99 ;;
    esac
    ;;
  codesign)
    echo "$*" >>"${0%/*}/../codesign-calls"
    ;;
  xcrun)
    if [ "${1:-} ${2:-}" = "simctl list" ]; then
      cat "$FAKE_DEVICES"
    elif [ "${1:-} ${2:-}" = "simctl install" ]; then
      echo "fake-xcrun: install reached" >&2
      exit 9
    fi
    ;;
  tauri)
    if [ -n "${SEEN:-}" ]; then
      printf '%s' "$*" >"$SEEN/args"
      printf '%s' "$APPLE_DEVELOPMENT_TEAM" >"$SEEN/team"
      printf '%s' "${CARGO_PROFILE_RELEASE_DEBUG-unset}" >"$SEEN/release-debug"
      mkdir -p "src-tauri/gen/apple/build/arm64-sim/Hylla Dev.app"
    fi
    # Where tauri writes the id: the tracked project file.
    printf 'DEVELOPMENT_TEAM = %s;\n' "$APPLE_DEVELOPMENT_TEAM" >>src-tauri/gen/apple/hylla-mobile.xcodeproj/project.pbxproj
    if [ -n "${TAURI_STAGES:-}" ]; then
      git add -A
    fi
    ;;
  *)
    echo "stub-tools: run as '${0##*/}', a name it does not stand in for" >&2
    exit 99
    ;;
esac
