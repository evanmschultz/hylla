#!/bin/bash
# Each test is a subshell on purpose, and its stand-ins replace script functions.
# shellcheck source-path=SCRIPTDIR disable=SC2329,SC2030,SC2031
# Tests for scripts/update-from-github.sh: the version order, the sum check, the unpack, the
# Developer ID requirement, the commit order, the install script's match, and that main hands the unpacked parts to
# stable-install.sh only when all of them pass, and removes its temporary folder on every way out.
# Plain bash on macOS; it needs what the script needs (shasum, ditto, xattr, plutil, codesign, csreq,
# git). Stand-ins replace the download (`fetch_release`), the installed app's version, the
# signature check (`codesign`) and the install itself (`run_install`); main's history is two
# local repositories under the test's folder, with no global git settings. So no test reaches
# GitHub, the network, the installed app, its receipt or stable-install.sh.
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

# Git of the test's own repositories reads no person's settings or hooks.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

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

# make_repo: main's history as two commits in "origin", with a clone (the checkout the script runs
# from) that knows only the first. Both commits hold the same scripts/stable-install.sh, and the
# script's INSTALL_SCRIPT is a copy of it. Sets C1 and C2 and points the script at the clone.
make_repo() {
  test -d "$CASE/origin" && return
  local g=(git -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false)
  "${g[@]}" init -q -b main "$CASE/origin" || exit 99
  mkdir "$CASE/origin/scripts" || exit 99
  printf 'the install script\n' > "$CASE/origin/scripts/stable-install.sh" || exit 99
  "${g[@]}" -C "$CASE/origin" add scripts/stable-install.sh || exit 99
  "${g[@]}" -C "$CASE/origin" commit -q -m one || exit 99
  C1="$(git -C "$CASE/origin" rev-parse HEAD)" || exit 99
  git clone -q "$CASE/origin" "$CASE/checkout" || exit 99
  "${g[@]}" -C "$CASE/origin" commit -q --allow-empty -m two || exit 99
  C2="$(git -C "$CASE/origin" rev-parse HEAD)" || exit 99
  CHECKOUT="$CASE/checkout"
  INSTALL_SCRIPT="$CASE/stable-install.sh"
  cp -- "$CASE/origin/scripts/stable-install.sh" "$INSTALL_SCRIPT" || exit 99
}

# installed_receipt <program's commit> <app's commit>: the receipt stable-install.sh keeps.
installed_receipt() {
  INSTALLED_RECEIPT="$CASE/installed-release.json"
  printf '{"format":1,"hylla_source_commit":"%s","mac_source_commit":"%s"}\n' "$1" "$2" > "$INSTALLED_RECEIPT" || exit 99
}

# make_release <folder> <version> [commit]: the archive and its sum file, as the workflow packs
# them; the receipt names the commit ($NEW_COMMIT when none is given). QUARANTINE=1 marks the app.
make_release() {
  local src="$CASE/src/$PACKED"
  mkdir -p "$src/Hylla.app/Contents" || exit 99
  /usr/bin/plutil -create xml1 "$src/Hylla.app/Contents/Info.plist" || exit 99
  /usr/bin/plutil -insert CFBundleShortVersionString -string "$2" "$src/Hylla.app/Contents/Info.plist" || exit 99
  printf 'program\n' > "$src/hylla" || exit 99
  printf '{"source_commit":"%s"}\n' "${3:-${NEW_COMMIT:-}}" > "$src/release.json" || exit 99
  if test "${QUARANTINE:-0}" = 1; then
    xattr -w com.apple.quarantine '0081;00000000;test;' "$src/Hylla.app" || exit 99
  fi
  ditto -c -k --keepParent "$src" "$1/$ASSET" || exit 99
  (cd -- "$1" && shasum -a 256 "$ASSET" > "$ASSET.sha256") || exit 99
  rm -rf -- "$CASE/src"
}

# Stand-ins for main: a release of version $NEW built from the newer commit, an installed app of
# version $OLD built from the older one, signatures that pass, and an install that records its
# arguments and ends with $INSTALL_RC.
stand_ins() {
  NEW="$1" OLD="$2" INSTALL_RC="${3:-0}"
  make_repo
  NEW_COMMIT="$C2"
  installed_receipt "$C1" "$C1"
  codesign() { printf 'codesign %s\n' "$*" >> "$CALLS"; }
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

t_requirement_is_the_developer_id_form() (
  local want='anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = "ABCDE12345"'
  test "$(developer_id_requirement ABCDE12345)" = "$want" || fail "the requirement is: $(developer_id_requirement ABCDE12345)"
  /usr/bin/csreq -r "=$want" -t > /dev/null || fail "Apple's csreq does not compile the requirement"
)

t_apple_signed_checks_each_part_against_the_requirement() (
  setup
  codesign() { printf '%s\n' "$*" >> "$CALLS"; }
  apple_signed ABCDE12345 "$CASE/p" || fail "a pass of every part is refused"
  local req
  req="$(developer_id_requirement ABCDE12345)"
  for f in Hylla.app/Contents/MacOS/hylla-sessions Hylla.app hylla; do
    grep -qxF -- "--verify --strict -R =$req $CASE/p/$f" "$CALLS" || fail "$f was not checked against the requirement: $(cat "$CALLS")"
  done
)

t_apple_signed_refuses_one_failed_part() (
  setup
  codesign() { case "${!#}" in */hylla) return 1 ;; esac; }
  apple_signed ABCDE12345 "$CASE/p" 2> "$CASE/out" && fail "a part that fails passes"
  want_out "hylla is not signed by a Developer ID certificate Apple issued to team ABCDE12345"
)

# Apple's own codesign: an ad hoc signature, and Apple's platform signature, are not Developer ID.
t_the_requirement_refuses_ad_hoc_and_apple_platform_signatures() (
  setup
  local req
  req="$(developer_id_requirement ABCDE12345)"
  cp /usr/bin/true "$CASE/adhoc" || exit 99
  /usr/bin/codesign --force --sign - "$CASE/adhoc" 2>/dev/null || exit 99
  /usr/bin/codesign --verify --strict "$CASE/adhoc" || fail "the ad hoc control does not verify at all"
  /usr/bin/codesign --verify --strict -R "=$req" "$CASE/adhoc" 2>/dev/null && fail "an ad hoc signature passes"
  /usr/bin/codesign --verify --strict -R "=$req" /usr/bin/true 2>/dev/null && fail "Apple's platform signature passes"
  true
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

t_unpack_refuses_a_quarantined_app() (
  setup
  QUARANTINE=1 make_release "$CASE" 0.0.2
  unpack "$CASE" 2> "$CASE/out" && fail "a quarantined app unpacks"
  want_out "carries a quarantine mark"
)

t_main_installs_a_newer_version_and_removes_its_folder() (
  setup
  stand_ins 0.0.17 0.0.16 0
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 0
  grep -q "^install .*/Hylla.app .*/hylla $CASE/install.log .*/release.json ABCDE12345\$" "$CALLS" ||
    fail "the install was not handed the parts: $(cat "$CALLS")"
  want_out "installing 0.0.17 over 0.0.16"
  test "$(grep -c '^codesign --verify --strict -R =anchor apple generic ' "$CALLS")" = 3 ||
    fail "the three parts were not checked before the install: $(cat "$CALLS")"
  test "$(git -C "$CHECKOUT" rev-parse origin/main)" = "$C2" || fail "main was not fetched"
  want_tmp_empty
)

t_main_refuses_a_part_not_signed_by_apple() (
  setup
  stand_ins 0.0.17 0.0.16
  codesign() { case "${!#}" in */Hylla.app) return 1 ;; esac; }
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 22
  want_out "Hylla.app is not signed by a Developer ID certificate"
  ! grep -q '^install' "$CALLS" || fail "an install ran for an app Apple did not sign"
  want_tmp_empty
)

t_main_refuses_a_commit_before_the_installed_one() (
  setup
  stand_ins 0.0.17 0.0.16
  NEW_COMMIT="$C1"
  installed_receipt "$C2" "$C2"
  git -C "$CHECKOUT" fetch -q origin main || exit 99
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 23
  want_out "is neither the installed $C2 nor after it"
  ! grep -q '^install' "$CALLS" || fail "an install ran for an older commit"
  want_tmp_empty
)

t_main_refuses_when_the_app_commit_is_after_the_new_one() (
  setup
  stand_ins 0.0.17 0.0.16
  NEW_COMMIT="$C1"
  installed_receipt "$C1" "$C2"
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 23
  ! grep -q '^install' "$CALLS" || fail "an install ran though the app's commit is newer"
)

t_main_installs_the_same_commit_built_again() (
  setup
  stand_ins 0.0.17 0.0.16
  NEW_COMMIT="$C1"
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 0
)

t_main_refuses_a_commit_unknown_after_the_fetch() (
  setup
  stand_ins 0.0.17 0.0.16
  NEW_COMMIT=0123456789abcdef0123456789abcdef01234567
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 23
  want_out "is not known here, even after a fetch of main"
  ! grep -q '^install' "$CALLS" || fail "an install ran for an unknown commit"
  want_tmp_empty
)

# A commit this checkout knows that is after the installed one but not on origin's main.
t_main_refuses_a_commit_not_on_main() (
  setup
  stand_ins 0.0.17 0.0.16
  git -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false \
    -C "$CHECKOUT" commit -q --allow-empty -m side || exit 99
  NEW_COMMIT="$(git -C "$CHECKOUT" rev-parse HEAD)" || exit 99
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 23
  want_out "the downloaded build's commit $NEW_COMMIT is not on origin's main"
  ! grep -q '^install' "$CALLS" || fail "an install ran for a commit not on main"
  want_tmp_empty
)

t_main_refuses_an_install_script_that_differs_from_the_builds() (
  setup
  stand_ins 0.0.17 0.0.16
  printf 'an older install script\n' > "$INSTALL_SCRIPT" || exit 99
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 24
  want_out "is not the one of the build's commit $C2; update this checkout"
  ! grep -q '^install' "$CALLS" || fail "an install ran with another install script"
  want_tmp_empty
)

t_main_refuses_without_an_installed_receipt() (
  setup
  stand_ins 0.0.17 0.0.16
  rm -- "$INSTALLED_RECEIPT"
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 23
  want_out "no installed release receipt"
  ! grep -q '^install' "$CALLS" || fail "an install ran with no installed receipt"
)

t_main_refuses_a_receipt_with_no_commit() (
  setup
  stand_ins 0.0.17 0.0.16
  NEW_COMMIT=not-a-commit
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 23
  want_out "the downloaded receipt names no commit"
)

# Each signal ends main with its code, and the folder goes with it.
t_main_removes_its_folder_on_int_and_term() (
  setup
  stand_ins 0.0.17 0.0.16
  fetch_release() { printf 'fetch\n' >> "$CALLS"; while :; do sleep 0.1; done; }
  local sig want pid rc i
  set -m
  for sig in INT:130 TERM:143; do
    want="${sig#*:}" sig="${sig%:*}"
    : > "$CALLS"
    (main ABCDE12345 "$CASE/install.log") > "$CASE/out" 2>&1 &
    pid=$!
    for i in $(seq 50); do grep -q '^fetch' "$CALLS" && break; sleep 0.1; done
    grep -q '^fetch' "$CALLS" || { kill -KILL "$pid"; fail "the download never started"; }
    kill "-$sig" "$pid"
    for i in $(seq 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    if kill -0 "$pid" 2>/dev/null; then kill -KILL "$pid"; wait "$pid"; fail "SIG$sig did not end main"; fi
    wait "$pid"
    rc=$?
    want_rc "$rc" "$want"
    want_tmp_empty
  done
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

# A first install: no /Applications/Hylla.app and no installed receipt.
t_main_refuses_when_the_installed_version_cannot_be_read() (
  setup
  stand_ins 0.0.17 ''
  rm -- "$INSTALLED_RECEIPT"
  want_rc "$(run_main ABCDE12345 "$CASE/install.log")" 21
  want_out "cannot read a version (downloaded '0.0.17', installed '')"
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
