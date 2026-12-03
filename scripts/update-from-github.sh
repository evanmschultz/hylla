#!/bin/bash
# Updates this Mac to the newest Hylla that GitHub built: the rolling prerelease of the workflow
# .github/workflows/app-update.yml. It downloads the archive and its sha256 file into a new
# temporary folder, checks the sum, and unpacks the signed app, the signed `hylla` program and their
# release receipt. It refuses unless each of the three programs is signed by an Apple Development
# or a Developer ID Application certificate that Apple issued to the given team, unless the app's version is newer than the
# installed app's, unless the build's commit is on origin's main and is the installed build's
# commit or comes after it, and unless this checkout's scripts/stable-install.sh is the one of the
# build's commit. Then it hands the three to scripts/stable-install.sh, which keeps every install rule in one place:
# the signing check against the receipt, the quit, the backup, the swap, the reopen and the live
# check. The temporary folder goes on every exit.
#
#   scripts/update-from-github.sh <team id> [<log file, or "">]
#
# The team is the signing team the install requires, as stable-install.sh takes it; it is never
# read from the download. The log file is stable-install.sh's log, handed to it unchanged. An empty
# word (""), or none, hands it "", and the install then keeps its log in its own default place
# (THE LOG in stable-install.sh). This script writes no log of its own: every line it writes goes
# to standard error. HYLLA_UPDATE_REPO names the
# repository as owner/name; unset, it is the repository of this checkout as `gh` sees it. `gh`
# must be signed in: it downloads the release.
#
# The sha256 file comes from the same release as the archive: it catches a broken or partial
# download, not a forged one. Who made the release is proved here, by Apple's anchor in each
# signature (apple_signed): the install's own signing check reads only the team's name in the
# signature, which a self-made certificate can carry. The install then checks the team and the
# identifiers sign-stable.sh signs with, and the parts against the receipt.
#
# The version alone cannot order two builds: a local build and a GitHub build count their versions
# in two ways. So the commit decides too (newer_commit). The installed commits come from the
# receipt stable-install.sh keeps beside the installed program. This checkout fetches main from
# origin to know the new commit; the fetch changes no branch and no file of the work tree.
#
# The install script is the checkout's, so it must be the one the build was made with: an older
# one may not know what the new build needs. Update the checkout (git pull on main) when it differs.
#
# Exit codes. Before the install, nothing done in each case:
#   64  usage: not a team id and at most one log word (a file, or "")
#   20  gh is missing, or the temporary folder, the download, its sum or its contents failed
#   21  the downloaded version is not newer than the installed one, or a version cannot be read
#       (so on a first install too, with no /Applications/Hylla.app: use stable-install.sh for that)
#   22  a program is not signed by an Apple Development or a Developer ID Application certificate
#       Apple issued to the team
#   23  the downloaded build's commit is not on origin's main, or is not the installed one or after
#       it, or a commit cannot be read or found, or there is no installed receipt, or main cannot
#       be fetched
#   24  this checkout's scripts/stable-install.sh is not the one of the build's commit
#   129, 130, 143  stopped by SIGHUP, SIGINT or SIGTERM before the install started
# From the install on, the code is stable-install.sh's own, as its header says (0, 2 to 9, and 64
# for its usage error; 6 and 8 ask for `stable-install.sh --recover`). This script's signal traps
# are off then, so a signal never hides that code.
set -uo pipefail

UPDATE_SCRIPTS="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)" || exit 20
INSTALLED_APP=/Applications/Hylla.app
# Where stable-install.sh keeps the receipt of the installed build: its STATE folder.
INSTALLED_RECEIPT="$HOME/.cargo/bin/.hylla-stable-install/installed-release.json"
# The checkout this script runs from: it knows main's history.
CHECKOUT="$UPDATE_SCRIPTS/.."
# The install script this checkout runs, and must match the build's commit.
INSTALL_SCRIPT="$UPDATE_SCRIPTS/stable-install.sh"
RELEASE_TAG=rolling
ASSET=hylla-mac-arm64.zip
# The one folder inside the archive, as the workflow packs it.
PACKED=hylla-update
WORK=''

say() { printf 'update-from-github: %s\n' "$*" >&2; }

# plain <-d|-f> <path>: a folder or a regular file that is not a link.
plain() { test "$1" "$2" && ! test -L "$2"; }

usage() {
  echo "usage: $0 <team id> [<log file, or \"\">]" >&2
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

# The requirement a signature by the team must meet, built from the terms Apple documents in
# TN3127 ("Inside Code Signing: Requirements") and the Code Signing Requirement Language. Apple's
# anchor, and the team in the leaf's subject (the Team ID in an Apple-issued certificate). Then
# one of two certificates. An Apple Development one, as Xcode's designated requirement for it
# reads: an issuer that is Apple's Worldwide Developer Relations authority (6.2.1) and a leaf
# named "Apple Development: …". Or a Developer ID Application one: an issuer that is Apple's
# Developer ID authority (6.2.6) and a leaf with the Developer ID Application mark (6.1.13).
# Neither is notarized; the requirement asks only who signed.
signing_requirement() {
  printf 'anchor apple generic and certificate leaf[subject.OU] = "%s" and (certificate 1[field.1.2.840.113635.100.6.2.1] exists and certificate leaf[subject.CN] = "Apple Development: "* or certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists)' "$1"
}

# Production always uses Apple's verifier; a test replaces this function.
codesign() { /usr/bin/codesign "$@"; }

# apple_signed <team> <folder>: the sessions program, the app and the hylla program in the folder
# each verify strictly against the signing requirement for the team.
apple_signed() {
  local req f ok=0
  req="$(signing_requirement "$1")"
  for f in "$2/Hylla.app/Contents/MacOS/hylla-sessions" "$2/Hylla.app" "$2/hylla"; do
    if ! codesign --verify --strict -R "=$req" "$f" 2>/dev/null; then
      say "${f#"$2/"} is not signed by an Apple Development or a Developer ID Application certificate Apple issued to team $1"
      ok=1
    fi
  done
  return "$ok"
}

# receipt_commit <receipt> <key>: the full commit the receipt names under the key.
receipt_commit() {
  local c
  c="$(/usr/bin/plutil -extract "$2" raw -o - "$1" 2>/dev/null)" || return 1
  [[ $c =~ ^[0-9a-f]{40}$ ]] || return 1
  printf '%s\n' "$c"
}

repo_git() { git -C "$CHECKOUT" "$@"; }

# newer_commit <downloaded receipt>: the downloaded build's commit is each installed commit (the
# program's and the app's) or descends from it, as this checkout knows main after a fetch.
newer_commit() {
  local new old key
  plain -f "$INSTALLED_RECEIPT" ||
    { say "no installed release receipt at $INSTALLED_RECEIPT, so the installed build's commit is unknown"; return 1; }
  new="$(receipt_commit "$1" source_commit)" || { say "the downloaded receipt names no commit"; return 1; }
  repo_git fetch --quiet --no-tags origin main || { say "cannot fetch main from origin"; return 1; }
  repo_git cat-file -e "$new^{commit}" 2>/dev/null ||
    { say "the downloaded build's commit $new is not known here, even after a fetch of main"; return 1; }
  repo_git merge-base --is-ancestor "$new" refs/remotes/origin/main ||
    { say "the downloaded build's commit $new is not on origin's main"; return 1; }
  for key in hylla_source_commit mac_source_commit; do
    old="$(receipt_commit "$INSTALLED_RECEIPT" "$key")" || { say "the installed receipt names no $key"; return 1; }
    repo_git cat-file -e "$old^{commit}" 2>/dev/null || { say "the installed build's commit $old is not known here"; return 1; }
    repo_git merge-base --is-ancestor "$old" "$new" ||
      { say "the downloaded build's commit $new is neither the installed $old nor after it"; return 1; }
  done
}

# same_install_script <downloaded receipt>: this checkout's install script is, byte for byte, the
# one at the build's commit. Run after newer_commit, which fetched that commit.
same_install_script() {
  local new
  new="$(receipt_commit "$1" source_commit)" || { say "the downloaded receipt names no commit"; return 1; }
  repo_git show "$new:scripts/stable-install.sh" > "$WORK/stable-install.at-build" 2>/dev/null ||
    { say "the build's commit $new holds no scripts/stable-install.sh"; return 1; }
  cmp -s -- "$WORK/stable-install.at-build" "$INSTALL_SCRIPT" ||
    { say "$INSTALL_SCRIPT is not the one of the build's commit $new; update this checkout to main (git pull) and run this again"; return 1; }
}

run_install() { /bin/bash "$INSTALL_SCRIPT" "$@"; }

main() {
  local team log new old d rc
  test "$#" -eq 1 || test "$#" -eq 2 || usage
  team="$1" log="${2:-}"
  [[ $team =~ ^[A-Z0-9]{10}$ ]] || usage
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
  apple_signed "$team" "$d" || { say "nothing done"; exit 22; }
  new="$(bundle_version "$d/Hylla.app")" || new=''
  old="$(bundle_version "$INSTALLED_APP")" || old=''
  version_newer "$new" "$old"
  case $? in
    0) say "installing $new over $old" ;;
    1) say "the downloaded version $new is not newer than the installed $old; nothing done"; exit 21 ;;
    *) say "cannot read a version (downloaded '$new', installed '$old'); nothing done"; exit 21 ;;
  esac
  newer_commit "$d/release.json" || { say "nothing done"; exit 23; }
  same_install_script "$d/release.json" || { say "nothing done"; exit 24; }
  # From here the install's own exit code is the answer, its "run --recover" codes too: no trap of
  # ours may replace it. The EXIT trap still removes the temporary folder.
  trap - INT HUP TERM
  run_install "$d/Hylla.app" "$d/hylla" "$log" "$d/release.json" "$team"
  rc=$?
  exit "$rc"
}

# Sourcing (the tests do) defines the functions and runs nothing.
if test "${BASH_SOURCE[0]}" = "$0"; then
  main "$@"
fi
