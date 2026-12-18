#!/usr/bin/env bash
# Build the App Store export of the iOS app and upload it to App Store Connect,
# where TestFlight serves it.
# The uploading orch runs launch-check.sh first, before this separate device build.
#
#   ios-testflight.sh [--register-devices]
#
# It takes no build arguments, because a TestFlight build is the production app
# as src-tauri/tauri.conf.json alone describes it, never one merged with another
# config.
#
# --register-devices, and nothing else, may be given. It lets xcodebuild
# register the connected device with the Apple team, which a team with no
# registered device needs before Xcode can sign the archive ("Your team has no
# devices from which to generate a provisioning profile"). It changes the
# team's account, so it is off unless asked for.
#
# The build runs through ios-build-sim-signed.sh --device, so it gets the same
# team lookup, the same refusal of an uncommitted gen/apple, the same restore
# from HEAD and the same team-id leak guard as every other signed build. Commit
# gen/apple before running this.
#
# Build number: the UTC Unix time, in seconds, when the run starts. App Store
# Connect refuses an upload whose build string it has already seen for that
# version, so every upload needs a new and higher one. A commit count would give
# two builds of one commit the same number, so a rebuild after a failed upload
# could never go up; the clock only moves forward. It is one integer, which
# CFBundleVersion takes as is, and it stays below 2^31 until 2038. It reaches
# tauri as bundle.iOS.bundleVersion, not --build-number, because tauri appends
# --build-number to the app version as a fourth component, and CFBundleVersion
# allows at most three.
#
# The App Store Connect API key (APPLE_API_KEY, APPLE_API_ISSUER and
# APPLE_API_KEY_PATH, the names tauri also reads) is for the upload alone. The
# build script drops it, and signing goes through this Mac's Xcode account, as
# it does for every other build here.
#
# The upload uses the installed `xcrun altool --upload-package`, with API key
# authentication and a direct path to the .p8, as `xcrun altool --help` documents
# it. Apple names altool as an upload route in "Upload builds"
# (developer.apple.com/help/app-store-connect/manage-builds/upload-builds).
#
# Before uploading, the exported app is checked for the bundle id, the build
# number and push. An App Store export signs with a distribution profile, which
# must turn aps-environment into production: a development value would make
# the phone register sandbox push tokens that the production push host refuses.
#
# No value of any variable is printed: errors name variables, never their
# contents.
#
# Export compliance is not this script's to answer: src-tauri/Info.ios.plist
# declares ITSAppUsesNonExemptEncryption, so App Store Connect does not ask
# again on each upload. That answer covers internal TestFlight only and is owed
# again before any wider release.
set -euo pipefail

# fail <message> [exit code]: 2 refuses before anything ran, 1 stops after the build.
fail() {
  echo "ios-testflight: $1" >&2
  exit "${2:-2}"
}

register=()
if [[ $# -eq 1 && $1 == --register-devices ]]; then
  register=(--register-devices)
elif [[ $# -ne 0 ]]; then
  fail "takes no arguments but --register-devices: it uploads the production app as src-tauri/tauri.conf.json describes it"
fi

cd "$(dirname "$0")/.."

missing=()
for name in APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH; do
  if [[ -z ${!name:-} ]]; then
    missing+=("$name")
  fi
done
if ((${#missing[@]} > 0)); then
  fail "not starting: the upload needs an App Store Connect API key, and these are unset or empty: ${missing[*]}"
fi
if [[ ! -f $APPLE_API_KEY_PATH || ! -r $APPLE_API_KEY_PATH ]]; then
  fail "not starting: APPLE_API_KEY_PATH does not name a readable file"
fi

conf=src-tauri/tauri.conf.json
product=$(plutil -extract productName raw -o - "$conf") ||
  fail "cannot read productName from $conf"
bundle_id=$(plutil -extract identifier raw -o - "$conf") ||
  fail "cannot read identifier from $conf"
if [[ -z $product || $product == */* || $product == . || $product == .. ]]; then
  fail "productName in $conf is not usable as a file name"
fi

ipa="src-tauri/gen/apple/build/arm64/$product.ipa"
build_number=$(date -u +%s)

work=$(mktemp -d)
cleanup() {
  rm -rf -- "$work"
}
trap cleanup EXIT

# An IPA from an earlier build must never be what gets uploaded.
rm -f -- "$ipa"

echo "ios-testflight: building $bundle_id, build number $build_number"
bash scripts/ios-build-sim-signed.sh --device ${register[@]+"${register[@]}"} \
  --export-method app-store-connect \
  --config "{\"bundle\":{\"iOS\":{\"bundleVersion\":\"$build_number\"}}}"

if [[ ! -f $ipa ]]; then
  fail "the build exited 0 but left no IPA at $ipa" 1
fi

unzip -q "$ipa" -d "$work" || fail "cannot unpack $ipa" 1
apps=("$work"/Payload/*.app)
if [[ ${#apps[@]} -ne 1 || ! -d ${apps[0]} ]]; then
  fail "$ipa does not hold exactly one app under Payload/" 1
fi
app=${apps[0]}

got_id=$(plutil -extract CFBundleIdentifier raw -o - "$app/Info.plist") ||
  fail "cannot read CFBundleIdentifier from the exported app" 1
if [[ $got_id != "$bundle_id" ]]; then
  fail "the exported app's bundle id is $got_id, not $bundle_id; not uploading" 1
fi
got_version=$(plutil -extract CFBundleVersion raw -o - "$app/Info.plist") ||
  fail "cannot read CFBundleVersion from the exported app" 1
if [[ $got_version != "$build_number" ]]; then
  fail "the exported app's build number is $got_version, not $build_number; not uploading" 1
fi

# The entitlements carry the team id, so they go to the scratch dir, which is
# outside the repo and removed on exit, and only the two values checked are read.
entitlements="$work/entitlements.plist"
codesign -d --entitlements - --xml "$app" >"$entitlements" ||
  fail "codesign cannot read the exported app's entitlements" 1
aps=$(plutil -extract aps-environment raw -o - "$entitlements" 2>/dev/null) ||
  fail "the exported app has no aps-environment entitlement, so it cannot receive push; not uploading" 1
if [[ $aps != production ]]; then
  fail "the exported app's aps-environment is $aps, not production; not uploading" 1
fi
if [[ $(plutil -extract get-task-allow raw -o - "$entitlements" 2>/dev/null || true) == true ]]; then
  fail "the exported app allows a debugger (get-task-allow), so it is not a distribution build; not uploading" 1
fi

echo "ios-testflight: uploading $ipa"
xcrun altool --upload-package "$ipa" \
  --api-key "$APPLE_API_KEY" \
  --api-issuer "$APPLE_API_ISSUER" \
  --p8-file-path "$APPLE_API_KEY_PATH"
echo "ios-testflight: uploaded build $build_number; it appears in TestFlight once Apple has processed it"
