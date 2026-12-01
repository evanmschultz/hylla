#!/bin/bash
# Updates this Mac to the newest Hylla that GitHub built: the rolling prerelease of the workflow
# .github/workflows/app-update.yml. It downloads the archive and its sha256 file into a new
# temporary folder, checks the sum, unpacks the signed app, the signed `hylla` program and their
# release receipt, and refuses unless the app's version is newer than the installed app's. Then
# it hands the three to scripts/stable-install.sh, which keeps every install rule in one place:
# the signing check against the receipt, the quit, the backup, the swap, the reopen and the live
# check. The temporary folder goes on every exit.
#
#   scripts/update-from-github.sh <team id> <log file>
#
# The team is the signing team the install requires, as stable-install.sh takes it; it is never
# read from the download. The log file is stable-install.sh's log. HYLLA_UPDATE_REPO names the
# repository as owner/name; unset, it is the repository of this checkout as `gh` sees it. `gh`
# must be signed in: it downloads the release.
#
# The sha256 file comes from the same release as the archive: it catches a broken or partial
# download, not a forged one. What the release is, is proved by the install's signing check (the
# team and the identifiers sign-stable.sh signs with) and its receipt check.
#
# Exit codes: 64 usage; 20 nothing done: the download, its sum or its contents failed; 21 nothing
# done: the downloaded version is not newer than the installed one, or a version cannot be read;
# any other code is stable-install.sh's own, as its header says.
set -uo pipefail

UPDATE_SCRIPTS="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)" || exit 20
INSTALLED_APP=/Applications/Hylla.app
RELEASE_TAG=rolling
ASSET=hylla-mac-arm64.zip
# The one folder inside the archive, as the workflow packs it.
PACKED=hylla-update
WORK=''

say() { printf 'update-from-github: %s\n' "$*" >&2; }

# plain <-d|-f> <path>: a folder or a regular file that is not a link.
plain() { test "$1" "$2" && ! test -L "$2"; }

usage() {
  echo "usage: $0 <team id> <log file>" >&2
  exit 64
}

cleanup() {
  if test -n "$WORK"; then
    chmod -R u+w -- "$WORK" 2>/dev/null
    rm -rf -- "$WORK"
    WORK=''
  fi
}

# version_newer <a> <b>: 0 when a is newer than b, 1 when not, 2 when either is not x.y.z.
version_newer() {
  local re='^([0-9]{1,9})\.([0-9]{1,9})\.([0-9]{1,9})$' i
  local -a a b
  [[ $1 =~ $re ]] || return 2
  a=("${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}")
  [[ $2 =~ $re ]] || return 2
  b=("${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}")
  for i in 0 1 2; do
    if ((10#${a[i]} > 10#${b[i]})); then return 0; fi
    if ((10#${a[i]} < 10#${b[i]})); then return 1; fi
  done
  return 1
}

# The version an app bundle declares, as Tauri writes it from tauri.conf.json.
bundle_version() {
  /usr/bin/plutil -extract CFBundleShortVersionString raw -o - "$1/Contents/Info.plist" 2>/dev/null
}

repo_name() {
  if test -n "${HYLLA_UPDATE_REPO:-}"; then
    printf '%s\n' "$HYLLA_UPDATE_REPO"
  else
    (cd -- "$UPDATE_SCRIPTS/.." && gh repo view --json nameWithOwner --jq .nameWithOwner)
  fi
}

# fetch_release <folder>: the archive and its sum file into the folder.
fetch_release() {
  local repo
  repo="$(repo_name)" && test -n "$repo" || { say "cannot tell which repository to download from"; return 1; }
  gh release download "$RELEASE_TAG" --repo "$repo" --dir "$1" \
    --pattern "$ASSET" --pattern "$ASSET.sha256"
}

# check_sum <folder>: the archive's sha256 is the one its sum file names, for this archive's name.
check_sum() {
  local want name extra got
  plain -f "$1/$ASSET" || { say "no archive was downloaded"; return 1; }
  plain -f "$1/$ASSET.sha256" || { say "no sum file was downloaded"; return 1; }
  read -r want name extra < "$1/$ASSET.sha256" || { say "the sum file cannot be read"; return 1; }
  [[ $want =~ ^[0-9a-f]{64}$ ]] && test "$name" = "$ASSET" && test -z "$extra" ||
    { say "the sum file is not one sha256 line for $ASSET"; return 1; }
  got="$(shasum -a 256 -- "$1/$ASSET")" || { say "cannot hash the archive"; return 1; }
  test "${got%% *}" = "$want" || { say "the archive's sha256 is not the one its sum file names"; return 1; }
}

# unpack <folder>: the archive into <folder>/unpacked; the app, the program and the receipt must
# be there as a plain folder and plain files.
unpack() {
  local d="$1/unpacked/$PACKED"
  mkdir -m 700 -- "$1/unpacked" || return 1
  ditto -x -k "$1/$ASSET" "$1/unpacked" || { say "the archive cannot be unpacked"; return 1; }
  plain -d "$d/Hylla.app" || { say "the archive holds no Hylla.app"; return 1; }
  plain -f "$d/hylla" || { say "the archive holds no hylla program"; return 1; }
  plain -f "$d/release.json" || { say "the archive holds no release receipt"; return 1; }
  # Gatekeeper judges a quarantined app on its first open, and this build is not notarized.
  if xattr -p com.apple.quarantine "$d/Hylla.app" >/dev/null 2>&1; then
    say "the unpacked app carries a quarantine mark, so it would not open"
    return 1
  fi
}

run_install() { /bin/bash "$UPDATE_SCRIPTS/stable-install.sh" "$@"; }

main() {
  local team log new old d rc
  test "$#" -eq 2 || usage
  team="$1" log="$2"
  [[ $team =~ ^[A-Z0-9]{10}$ ]] || usage
  test -n "$log" || usage
  command -v gh >/dev/null || { say "gh is not installed; nothing done"; exit 20; }
  WORK="$(mktemp -d "${TMPDIR:-/tmp}/hylla-update.XXXXXX")" || { WORK=''; say "cannot make a temporary folder; nothing done"; exit 20; }
  trap cleanup EXIT
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  fetch_release "$WORK" || { say "the download failed; nothing done"; exit 20; }
  check_sum "$WORK" || { say "nothing done"; exit 20; }
  unpack "$WORK" || { say "nothing done"; exit 20; }
  d="$WORK/unpacked/$PACKED"
  new="$(bundle_version "$d/Hylla.app")" || new=''
  old="$(bundle_version "$INSTALLED_APP")" || old=''
  version_newer "$new" "$old"
  case $? in
    0) say "installing $new over $old" ;;
    1) say "the downloaded version $new is not newer than the installed $old; nothing done"; exit 21 ;;
    *) say "cannot read a version (downloaded '$new', installed '$old'); nothing done"; exit 21 ;;
  esac
  run_install "$d/Hylla.app" "$d/hylla" "$log" "$d/release.json" "$team"
  rc=$?
  exit "$rc"
}

# Sourcing (the tests do) defines the functions and runs nothing.
if test "${BASH_SOURCE[0]}" = "$0"; then
  main "$@"
fi
