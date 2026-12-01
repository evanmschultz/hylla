#!/bin/bash
# Each test is a subshell on purpose, and its stand-ins replace script functions.
# shellcheck source-path=SCRIPTDIR disable=SC2329,SC2030,SC2031
# Tests for scripts/update-from-github.sh: the version order, the sum check, the unpack, and that
# main hands the unpacked parts to stable-install.sh only for a newer version and removes its
# temporary folder on every way out. Plain bash on macOS; it needs what the script needs (shasum,
# ditto, xattr, plutil). Stand-ins replace the download (`fetch_release`), the installed app's
# version and the install itself (`run_install`), so no test reaches GitHub, the network, the
# installed app or stable-install.sh.
#
#   bash scripts/update-from-github.test.sh [part of a test name]
#
# With a word, only the tests whose names hold it run. Every test makes its own folder under one
# mktemp -d root, and the root goes on exit.
set -uo pipefail

case "$(uname -s)" in
  Darwin) ;;
  *) echo "macOS only: the script uses ditto, xattr and plutil"; exit 2 ;;
esac

HERE="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)" || exit 2
SCRIPT="$HERE/update-from-github.sh"

ROOT_MADE="$(mktemp -d "${TMPDIR:-/tmp}/update-from-github-test.XXXXXX")" || exit 2
ROOT="$(cd -P -- "$ROOT_MADE" && pwd -P)" || exit 2
case "$ROOT" in
  /?*/update-from-github-test.*) ;;
  *) echo "unexpected temp root: $ROOT"; exit 2 ;;
esac
trap 'chmod -R u+w -- "$ROOT" 2>/dev/null; rm -rf -- "$ROOT"' EXIT

ONLY="${1:-}"
set --
# shellcheck source=update-from-github.sh
. "$SCRIPT"

fail() { echo "  $*"; exit 1; }

setup() {
  CASE="$(mktemp -d "$ROOT/case.XXXXXX")" || exit 99
  export TMPDIR="$CASE/tmp"
  mkdir "$TMPDIR" || exit 99
  CALLS="$CASE/calls"
  : > "$CALLS"
}

# make_release <folder> <version>: the archive and its sum file, as the workflow packs them.
make_release() {
  local src="$CASE/src/$PACKED"
  mkdir -p "$src/Hylla.app/Contents" || exit 99
  /usr/bin/plutil -create xml1 "$src/Hylla.app/Contents/Info.plist" || exit 99
  /usr/bin/plutil -insert CFBundleShortVersionString -string "$2" "$src/Hylla.app/Contents/Info.plist" || exit 99
  printf 'program\n' > "$src/hylla" || exit 99
  printf '{}\n' > "$src/release.json" || exit 99
  ditto -c -k --keepParent "$src" "$1/$ASSET" || exit 99
  (cd -- "$1" && shasum -a 256 "$ASSET" > "$ASSET.sha256") || exit 99
  rm -rf -- "$CASE/src"
}

# Stand-ins for main: a release of version $NEW, an installed app of version $OLD, and an install
# that records its arguments and ends with $INSTALL_RC.
stand_ins() {
  NEW="$1" OLD="$2" INSTALL_RC="${3:-0}"
  fetch_release() { printf 'fetch %s\n' "$1" >> "$CALLS"; make_release "$1" "$NEW"; }
  bundle_version() {
    if test "$1" = "$INSTALLED_APP"; then printf '%s\n' "$OLD"
    else /usr/bin/plutil -extract CFBundleShortVersionString raw -o - "$1/Contents/Info.plist"; fi
  }
  run_install() {
    printf 'install %s\n' "$*" >> "$CALLS"
    test -d "$1" && test -f "$2" && test -f "$4" || fail "the install was handed missing parts"
    return "$INSTALL_RC"
  }
  command() { if test "$1 $2" = "-v gh"; then return 0; fi; builtin command "$@"; }
}

run_main() { (main "$@") > "$CASE/out" 2>&1; echo $?; }
want_rc() { test "$1" = "$2" || { cat "$CASE/out"; fail "exit code $1, wanted $2"; }; }
want_tmp_empty() { test -z "$(ls -A "$TMPDIR")" || fail "the temporary folder stayed: $(ls -A "$TMPDIR")"; }
want_out() { grep -qF -- "$1" "$CASE/out" || { cat "$CASE/out"; fail "output lacks: $1"; }; }

t_version_order() (
  version_newer 0.0.17 0.0.16 || fail "0.0.17 is not newer than 0.0.16"
  version_newer 0.1.0 0.0.99 || fail "0.1.0 is not newer than 0.0.99"
  version_newer 0.0.100 0.0.99 || fail "the patch is compared as text"
  version_newer 0.0.16 0.0.16 && fail "a version is newer than itself"
  version_newer 0.0.15 0.0.16 && fail "an older version is newer"
  version_newer 0.0.016 0.0.15; test "$?" = 0 || fail "a leading zero is read as octal"
  version_newer '' 0.0.1; test "$?" = 2 || fail "an empty version is not refused"
  version_newer 0.0.1 0.0.x; test "$?" = 2 || fail "a version that is not x.y.z is not refused"
  version_newer 0.0.1-rc 0.0.0; test "$?" = 2 || fail "a suffix is not refused"
)

t_sum_passes_for_the_packed_archive() (
  setup
  make_release "$CASE" 0.0.2
  check_sum "$CASE" || fail "a good archive fails its sum"
)

t_sum_refuses_a_changed_archive() (
  setup
  make_release "$CASE" 0.0.2
  printf 'x' >> "$CASE/$ASSET"
  check_sum "$CASE" 2>/dev/null && fail "a changed archive passes"
  true
)

t_sum_refuses_another_name_or_a_second_word() (
  setup
  make_release "$CASE" 0.0.2
  local sum
  read -r sum _ < "$CASE/$ASSET.sha256"
  printf '%s  other.zip\n' "$sum" > "$CASE/$ASSET.sha256"
  check_sum "$CASE" 2>/dev/null && fail "a sum for another file passes"
  printf '%s  %s extra\n' "$sum" "$ASSET" > "$CASE/$ASSET.sha256"
  check_sum "$CASE" 2>/dev/null && fail "a sum line with a third word passes"
  true
)

t_unpack_refuses_an_archive_without_the_receipt() (
  setup
  make_release "$CASE" 0.0.2
  mkdir "$CASE/re" && ditto -x -k "$CASE/$ASSET" "$CASE/re" || exit 99
  rm -- "$CASE/re/$PACKED/release.json"
  rm -- "$CASE/$ASSET"
  ditto -c -k --keepParent "$CASE/re/$PACKED" "$CASE/$ASSET" || exit 99
  unpack "$CASE" 2>/dev/null && fail "an archive with no receipt unpacks"
  true
)

t_main_installs_a_newer_version_and_removes_its_folder() (
  setup
  stand_ins 0.0.17 0.0.16 0
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 0
  grep -q "^install .*/Hylla.app .*/hylla $CASE/install.log .*/release.json ABCDE12345\$" "$CALLS" ||
    fail "the install was not handed the parts: $(cat "$CALLS")"
  want_out "installing 0.0.17 over 0.0.16"
  want_tmp_empty
)

t_main_passes_the_install_exit_code_through() (
  setup
  stand_ins 0.0.17 0.0.16 6
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 6
  want_tmp_empty
)

t_main_refuses_the_same_or_an_older_version() (
  setup
  stand_ins 0.0.16 0.0.16
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 21
  want_out "is not newer than the installed 0.0.16"
  stand_ins 0.0.15 0.0.16
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 21
  ! grep -q '^install' "$CALLS" || fail "an install ran for a version that is not newer"
  want_tmp_empty
)

t_main_refuses_when_the_installed_version_cannot_be_read() (
  setup
  stand_ins 0.0.17 ''
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 21
  ! grep -q '^install' "$CALLS" || fail "an install ran with no installed version"
  want_tmp_empty
)

t_main_refuses_a_bad_sum_and_removes_its_folder() (
  setup
  stand_ins 0.0.17 0.0.16
  fetch_release() { make_release "$1" "$NEW"; printf 'x' >> "$1/$ASSET"; }
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 20
  ! grep -q '^install' "$CALLS" || fail "an install ran after a bad sum"
  want_tmp_empty
)

t_main_removes_its_folder_when_the_download_fails() (
  setup
  stand_ins 0.0.17 0.0.16
  fetch_release() { : > "$1/partial"; return 1; }
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 20
  want_tmp_empty
)

t_main_takes_a_team_and_a_log_only() (
  setup
  stand_ins 0.0.17 0.0.16
  want_rc "$(run_main ABCDE12345)" 64
  want_rc "$(run_main abcde12345 "$CASE/install.log")" 64
  want_rc "$(run_main ABCDE12345 "$CASE/install.log" extra)" 64
  test ! -s "$CALLS" || fail "a usage error reached the download"
)

FAILS=0
COUNT=0
for t in $(declare -F | awk '{ print $3 }' | grep '^t_'); do
  case "$t" in *"$ONLY"*) ;; *) continue ;; esac
  COUNT=$((COUNT + 1))
  if "$t" > "$ROOT/$t.log" 2>&1; then
    echo "PASS $t"
  else
    echo "FAIL $t"
    sed 's/^/    /' "$ROOT/$t.log"
    FAILS=$((FAILS + 1))
  fi
done
echo "$((COUNT - FAILS)) passed, $FAILS failed"
test "$FAILS" = 0
