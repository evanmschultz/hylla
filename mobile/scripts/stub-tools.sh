#!/bin/sh
# Stands in for the tools the scripts here call, chosen by the name it is run
# as. keychainFixture.ts links it into place as `security`, `codesign`, `xcrun`,
# `xcodebuild`, `sleep` or `tauri`; it is never run under its own name, so it needs no
# executable bit here.
#
# One file that tests LINK to, never a script each test writes for itself: macOS
# charges the first exec of every newly created executable file, and serves
# that charge one at a time across the whole machine, so test files running side
# by side queue behind each other. A link to a file that has already run is not
# charged again. Measured on a signed-build case with two stubs: 490 ms of
# script became 120 ms alone, and 2.1 s became 0.4 s with six copies at once.
#
# `security` and `codesign` answer from, and log to, the parent of the bin dir
# they are linked into; `codesign -d --entitlements` also prints the file
# FAKE_ENTITLEMENTS names. `xcrun` serves `simctl list runtimes` from the file
# FAKE_RUNTIMES names and other `simctl list` JSON from FAKE_DEVICES, reports an install by name, and records an `altool` call
# in SEEN/altool, exiting with ALTOOL_EXIT. `tauri` runs inside a fixture repo
# that a test commits and then compares against, so it takes its orders from
# the environment and writes its record outside the repo:
#   SEEN         a dir to record the args, team, debug setting and App Store
#                Connect key variables it was handed, and the signal to leave a
#                simulator app behind as a real build does
#   TAURI_STAGES non-empty: also stage everything, as a concurrent actor might
#   TAURI_IPA_ID non-empty: also export an IPA, as a device build does, whose
#                app has this bundle id and the bundleVersion its --config set
#   TAURI_RUNS_XCODEBUILD non-empty: also run `xcodebuild` from PATH twice, once
#                as tauri's platform download and once as its archive step,
#                which is the call that reaches the developer portal
# `xcodebuild` appends each argv it is handed, one line per call, to
# SEEN/xcodebuild.

case ${0##*/} in
  xcodebuild)
    printf '%s\n' "$*" >>"$SEEN/xcodebuild"
    ;;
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
    case " $* " in
      *" --entitlements "*)
        if [ -n "${FAKE_ENTITLEMENTS:-}" ]; then
          cat "$FAKE_ENTITLEMENTS"
        fi
        ;;
    esac
    ;;
  sleep)
    printf '%s' "$1" >"$SEEN/wait"
    ;;
  xcrun)
    if [ "$*" = "--sdk iphonesimulator --show-sdk-version" ]; then
      echo "${FAKE_SDK:-26.4}"
      exit 0
    fi
    if [ "${1:-}" = simctl ] && [ -n "${FAKE_PID:-}" ]; then
      printf '%s\n' "$*" >>"$SEEN/calls"
      case $2 in
        create) cp "$SEEN/created" "$FAKE_DEVICES"; echo "${FAKE_UDID:?}"; exit ;;
        boot) exit "${FAKE_BOOT_EXIT:-0}" ;;
        shutdown) exit "${FAKE_SHUTDOWN_EXIT:-0}" ;;
        bootstatus|install) exit 0 ;;
        launch) echo "$4: $FAKE_PID"; exit ;;
        spawn) echo "last app message"; exit ;;
        list) ;;
        *) exit 99 ;;
      esac
    fi
    if [ "${1:-} ${2:-} ${3:-}" = "simctl list runtimes" ]; then
      cat "$FAKE_RUNTIMES"
    elif [ "${1:-} ${2:-}" = "simctl list" ]; then
      cat "$FAKE_DEVICES"
    elif [ "${1:-} ${2:-}" = "simctl install" ]; then
      echo "fake-xcrun: install reached" >&2
      exit 9
    elif [ "${1:-}" = altool ]; then
      printf '%s' "$*" >"$SEEN/altool"
      exit "${ALTOOL_EXIT:-0}"
    fi
    ;;
  tauri)
    if [ -n "${FAKE_BUILD_ERROR:-}" ]; then
      echo "$FAKE_BUILD_ERROR ($APPLE_DEVELOPMENT_TEAM)" >&2
      exit 1
    fi
    if [ -n "${SEEN:-}" ]; then
      printf '%s' "$*" >"$SEEN/args"
      printf '%s' "$APPLE_DEVELOPMENT_TEAM" >"$SEEN/team"
      printf '%s' "${CARGO_PROFILE_RELEASE_DEBUG-unset}" >"$SEEN/release-debug"
      printf '%s %s %s' "${APPLE_API_KEY-unset}" "${APPLE_API_ISSUER-unset}" "${APPLE_API_KEY_PATH-unset}" >"$SEEN/api-env"
      mkdir -p "src-tauri/gen/apple/build/arm64-sim/${FAKE_PRODUCT:-Hylla Test}.app"
    fi
    if [ -n "${TAURI_RUNS_XCODEBUILD:-}" ]; then
      xcodebuild -downloadPlatform iOS || exit
      xcodebuild -allowProvisioningUpdates -scheme hylla-mobile_iOS -sdk iphoneos archive || exit
    fi
    if [ -n "${TAURI_IPA_ID:-}" ]; then
      version=$(printf '%s\n' "$*" | sed -n 's/.*"bundleVersion":"\([^"]*\)".*/\1/p')
      stage=$(mktemp -d)
      mkdir -p "$stage/Payload/Hylla.app" src-tauri/gen/apple/build/arm64
      plutil -create xml1 "$stage/Payload/Hylla.app/Info.plist"
      plutil -insert CFBundleIdentifier -string "$TAURI_IPA_ID" "$stage/Payload/Hylla.app/Info.plist"
      plutil -insert CFBundleVersion -string "$version" "$stage/Payload/Hylla.app/Info.plist"
      ipa=$PWD/src-tauri/gen/apple/build/arm64/Hylla.ipa
      (cd "$stage" && zip -qr "$ipa" Payload)
      rm -rf "$stage"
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
