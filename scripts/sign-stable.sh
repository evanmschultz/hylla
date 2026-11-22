#!/bin/bash
# Signs a stable build with one named identity, so macOS knows the app, its sessions program and
# the `hylla` program by identifier and signing certificate across installs, not by each build's
# hash. Run it from the checkout the app was built from: the entitlements are read from there.
#
#   scripts/sign-stable.sh <identity> <team id> <Hylla.app> <hylla program>   sign, then check
#   scripts/sign-stable.sh --check <team id> <Hylla.app> <hylla program>        check only
#
# The identity is named, never looked up here: the person's keychain holds the key and codesign
# asks it. The team is named too, and every file must carry exactly that team afterwards. Signing
# goes inside out: the sessions program, then the bundle (which signs the app's main program, with
# the app's declared entitlements), then the command-line program. No hardened runtime: it would
# also refuse a native library signed by another team, and ingest loads one from a path the
# settings name. A stable build of today carries only the linker's ad hoc signature.
#
# The files are signed in place before they are checked: a refused check leaves the new build's
# files signed by whatever the identity was, so use them only after a pass.
set -uo pipefail

usage() {
  echo "usage: $0 <identity> <team id> <Hylla.app> <hylla program>" >&2
  echo "       $0 --check <team id> <Hylla.app> <hylla program>" >&2
  exit 64
}

# Fails unless `path` carries a team signature from `team` under `id` and verifies strictly.
check_one() {
  local path="$1" id="$2" team="$3" info
  if ! codesign --verify --strict "$path" 2>/dev/null; then
    echo "NOT SIGNED: $path does not verify" >&2
    return 1
  fi
  info="$(codesign -dv "$path" 2>&1)" || { echo "NOT SIGNED: $path cannot be read" >&2; return 1; }
  if printf '%s\n' "$info" | grep -Fqx "Signature=adhoc"; then
    echo "NOT SIGNED: $path is signed ad hoc" >&2
    return 1
  fi
  if ! printf '%s\n' "$info" | grep -Fqx "TeamIdentifier=$team"; then
    echo "NOT SIGNED: $path does not carry team $team" >&2
    return 1
  fi
  if ! printf '%s\n' "$info" | grep -Fqx "Identifier=$id"; then
    echo "NOT SIGNED: $path is not identified as $id" >&2
    return 1
  fi
  echo "signed: $path ($id, team $team)"
}

# Prints each file's designated requirement; fails when one cannot be read or is empty.
print_requirements() {
  local f out req ok=0
  for f in "$@"; do
    if ! out="$(codesign -dr - "$f" 2>&1)"; then
      echo "NO REQUIREMENT: $f cannot be read" >&2
      ok=1
      continue
    fi
    req="$(printf '%s\n' "$out" | sed -n 's/^#* *designated => //p')"
    if test -z "$req"; then
      echo "NO REQUIREMENT: $f shows none" >&2
      ok=1
      continue
    fi
    echo "designated: $f: $req"
  done
  return "$ok"
}

check_all() {
  local team="$1" app="$2" cli="$3" ok=0
  check_one "$app/Contents/MacOS/hylla-sessions" "$SESSIONS_ID" "$team" || ok=1
  check_one "$app" "$APP_ID" "$team" || ok=1
  check_one "$cli" "$CLI_ID" "$team" || ok=1
  return "$ok"
}

# Production always uses Apple's verifier; a sourced fixture can replace this function locally.
codesign() { /usr/bin/codesign "$@"; }

sign_main() {
local IDENTITY TEAM APP CLI ENTITLEMENTS
local APP_ID=app.hylla SESSIONS_ID=app.hylla.sessions CLI_ID=app.hylla.cli
test "$#" -eq 4 || usage
if test "$1" = "--check"; then
  TEAM="$2" APP="$3" CLI="$4"
  test -n "$TEAM" || usage
  test -d "$APP" || { echo "no app at $APP" >&2; exit 2; }
  test -f "$CLI" || { echo "no program at $CLI" >&2; exit 2; }
  check_all "$TEAM" "$APP" "$CLI"
  exit
fi
IDENTITY="$1" TEAM="$2" APP="$3" CLI="$4"
test -n "$TEAM" || usage
# An empty or ad hoc identity is what the build already gives; signing with it changes nothing.
case "$IDENTITY" in ""|"-") echo "name a signing identity, not an ad hoc one" >&2; exit 64 ;; esac
test -d "$APP" || { echo "no app at $APP" >&2; exit 2; }
test -f "$APP/Contents/MacOS/hylla-sessions" || { echo "no sessions program in $APP" >&2; exit 2; }
test -f "$CLI" || { echo "no program at $CLI" >&2; exit 2; }
ENTITLEMENTS="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/app/src-tauri/entitlements.plist"
test -f "$ENTITLEMENTS" || { echo "no entitlements at $ENTITLEMENTS" >&2; exit 2; }

# A timestamp would ask Apple's server over the network; a stable build on this Mac needs none.
sign() { codesign --force --timestamp=none --sign "$IDENTITY" "$@"; }
sign --identifier "$SESSIONS_ID" "$APP/Contents/MacOS/hylla-sessions" || exit 3
sign --identifier "$APP_ID" --entitlements "$ENTITLEMENTS" "$APP" || exit 3
sign --identifier "$CLI_ID" "$CLI" || exit 3

check_all "$TEAM" "$APP" "$CLI" || exit 3
print_requirements "$APP/Contents/MacOS/hylla-sessions" "$APP" "$CLI" || exit 3
}
if test "${BASH_SOURCE[0]}" = "$0"; then sign_main "$@"; fi
