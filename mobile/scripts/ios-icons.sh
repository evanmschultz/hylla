#!/usr/bin/env bash
# Generate the iOS app icon set from the brand SVG, with no alpha channel.
#
#   ios-icons.sh [AppIcon.appiconset dir]
#
# The default destination is src-tauri/gen/apple's AppIcon set. The directory
# must already hold the Contents.json Xcode reads; this writes exactly the PNG
# files it names and leaves Contents.json alone.
#
# `tauri icon` writes every iOS icon with an alpha channel, even from a fully
# opaque source and with --ios-color set, and App Store Connect refuses an app
# whose icon has one. So the icons are flattened to RGB over the brand
# background with flatten-png.swift, run by Xcode's Swift, which every iOS build
# here needs anyway. Every icon is then checked with `sips` before any file in
# the destination changes.
set -euo pipefail

# The SVG's own background, so a pixel that was not opaque keeps the brand look.
background='#171c1e'

fail() {
  echo "ios-icons: $1" >&2
  exit 2
}

if [[ $# -gt 1 ]]; then
  fail "takes at most one argument, the AppIcon.appiconset directory to write"
fi

scripts=$(cd "$(dirname "$0")" && pwd)
mobile=$(dirname "$scripts")
svg="$(dirname "$mobile")/app/assets/brand/hylla-app-icon.svg"
dest=${1:-$mobile/src-tauri/gen/apple/Assets.xcassets/AppIcon.appiconset}
tauri="$mobile/node_modules/.bin/tauri"

[[ -d $dest ]] || fail "$dest is not a directory"
[[ -f $dest/Contents.json ]] || fail "$dest holds no Contents.json, so it is not an icon set"
[[ -f $svg ]] || fail "no brand icon at $svg"
[[ -x $tauri ]] || fail "no tauri CLI at $tauri; run 'pnpm install' in mobile/"
command -v sips >/dev/null || fail "no 'sips' command; this runs on macOS only"
xcrun --find swift >/dev/null 2>&1 || fail "no Swift from xcrun; install Xcode"

# Every file name the catalogue names, one per line.
names=$(grep -o '"filename"[[:space:]]*:[[:space:]]*"[^"]*"' "$dest/Contents.json" |
  sed 's/.*"\([^"]*\)"$/\1/') || true
[[ -n $names ]] || fail "$dest/Contents.json names no icon file"

work=$(mktemp -d)
cleanup() {
  rm -rf -- "$work"
}
trap cleanup EXIT

if ! "$tauri" icon "$svg" --output "$work/out" --ios-color "$background" >"$work/tauri.log" 2>&1; then
  cat "$work/tauri.log" >&2
  fail "tauri icon failed"
fi

icons=()
while IFS= read -r name; do
  [[ -f $work/out/ios/$name ]] || fail "Contents.json names $name, which tauri icon did not write"
  icons+=("$work/out/ios/$name")
done <<<"$names"

xcrun swift "$scripts/flatten-png.swift" "$background" "${icons[@]}" ||
  fail "flattening the icons failed"

for icon in "${icons[@]}"; do
  alpha=$(sips -g hasAlpha "$icon" | sed -n 's/^[[:space:]]*hasAlpha: //p')
  [[ $alpha == no ]] || fail "$(basename "$icon") still has an alpha channel after flattening"
done

cp -- "${icons[@]}" "$dest/"
echo "ios-icons: wrote ${#icons[@]} icons with no alpha channel to $dest"
