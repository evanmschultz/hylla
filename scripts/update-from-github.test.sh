#!/bin/bash
# Each test is a subshell on purpose, and its stand-ins replace script functions.
# shellcheck source-path=SCRIPTDIR disable=SC2329,SC2030,SC2031
# Tests for scripts/update-from-github.sh: the version order, the sum check, the unpack, the
# signing requirement, the commit order, the install script's match, and that main hands the unpacked parts to
# stable-install.sh only when all of them pass, and removes its temporary folder on every way out.
# Also the push paths of .github/workflows/app-update.yml: every crate the `hylla` program or the
# Mac app is built from starts a build, and docs, rules, tooling and the phone do not. And the
# re-pack of its step "Import the signing certificate", run with this Mac's /usr/bin/openssl on a
# throwaway .p12 made by the test, and that the step passes no password as an argument.
# Plain bash on macOS; it needs what the script needs (shasum, ditto, xattr, plutil, codesign, csreq,
# git, perl). Stand-ins replace the download (`fetch_release`), the installed app's version, the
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
REPO="$HERE/.."
WORKFLOW="$REPO/.github/workflows/app-update.yml"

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
    printf 'install-args %s log=[%s]\n' "$#" "$3" >> "$CALLS"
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

t_requirement_is_apple_development_or_developer_id_of_the_team() (
  local want='anchor apple generic and certificate leaf[subject.OU] = "ABCDE12345" and (certificate 1[field.1.2.840.113635.100.6.2.1] exists and certificate leaf[subject.CN] = "Apple Development: "* or certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists)'
  test "$(signing_requirement ABCDE12345)" = "$want" || fail "the requirement is: $(signing_requirement ABCDE12345)"
  /usr/bin/csreq -r "=$want" -t > /dev/null || fail "Apple's csreq does not compile the requirement"
)

t_apple_signed_checks_each_part_against_the_requirement() (
  setup
  codesign() { printf '%s\n' "$*" >> "$CALLS"; }
  apple_signed ABCDE12345 "$CASE/p" || fail "a pass of every part is refused"
  local req
  req="$(signing_requirement ABCDE12345)"
  for f in Hylla.app/Contents/MacOS/hylla-sessions Hylla.app hylla; do
    grep -qxF -- "--verify --strict -R =$req $CASE/p/$f" "$CALLS" || fail "$f was not checked against the requirement: $(cat "$CALLS")"
  done
)

t_apple_signed_refuses_one_failed_part() (
  setup
  codesign() { case "${!#}" in */hylla) return 1 ;; esac; }
  apple_signed ABCDE12345 "$CASE/p" 2> "$CASE/out" && fail "a part that fails passes"
  want_out "hylla is not signed by an Apple Development or a Developer ID Application certificate Apple issued to team ABCDE12345"
)

# Apple's own codesign: an ad hoc signature, and Apple's platform signature, meet neither form.
t_the_requirement_refuses_ad_hoc_and_apple_platform_signatures() (
  setup
  local req
  req="$(signing_requirement ABCDE12345)"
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
  grep -qxF "install-args 5 log=[$CASE/install.log]" "$CALLS" ||
    fail "the named log did not reach the install as its third word: $(cat "$CALLS")"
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
  want_out "Hylla.app is not signed by an Apple Development or a Developer ID Application certificate"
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

# An empty log word, given or left out, reaches the install as an empty third word, so the
# install keeps its log in its own default place. Nothing is written in the current folder.
t_main_hands_an_empty_or_left_out_log_to_the_install_as_empty() (
  setup
  stand_ins 0.0.17 0.0.16 0
  mkdir "$CASE/cwd" || exit 99
  local args
  for args in given left-out; do
    : > "$CALLS"
    if test "$args" = given; then
      want_rc "$(cd -- "$CASE/cwd" && run_main ABCDE12345 '')" 0
    else
      want_rc "$(cd -- "$CASE/cwd" && run_main ABCDE12345)" 0
    fi
    grep -qxF "install-args 5 log=[]" "$CALLS" ||
      fail "$args: the install was not handed an empty third word: $(cat "$CALLS")"
    want_out "installing 0.0.17 over 0.0.16"
    test -z "$(ls -A "$CASE/cwd")" || fail "$args: something was written in the current folder: $(ls -A "$CASE/cwd")"
    want_tmp_empty
  done
)

t_main_takes_a_team_and_at_most_a_log() (
  setup
  stand_ins 0.0.17 0.0.16
  want_rc "$(run_main)" 64
  want_rc "$(run_main '' "$CASE/install.log")" 64
  want_rc "$(run_main abcde12345 "$CASE/install.log")" 64
  want_rc "$(run_main ABCDE12345 "$CASE/install.log" extra)" 64
  test ! -s "$CALLS" || fail "a usage error reached the download"
)

# The paths of the workflow's push trigger, in order, one per line.
push_paths() {
  # shellcheck disable=SC2016
  perl -ne '
    if (/^on:\s*$/) { $on = 1; next }
    if ($on && /^\S/) { $on = 0 }
    if ($on && /^    (\S+):/) { $push = ($1 eq "push"); next }
    if ($push && /^        (\S+):/) { $paths = ($1 eq "paths"); next }
    next unless $paths;
    next if /^\s*#/;
    if (/^            - "([^"]+)"\s*$/) { print "$1\n" } else { $paths = 0 }' "$WORKFLOW"
}

# built_from <path>: the push trigger fires for the path. As GitHub reads the list: the last
# pattern that matches decides, a "!" pattern excludes, "*" stays inside one folder, "**" does not.
built_from() {
  # shellcheck disable=SC2016
  PATTERNS="$PATHS" perl -e '
    my $hit = 0;
    for my $p (split /\n/, $ENV{PATTERNS}) {
      my $neg = $p =~ s/^!//;
      my $re = join "", map { $_ eq "**" ? ".*" : $_ eq "*" ? "[^/]*" : $_ eq "?" ? "[^/]" : quotemeta }
        ($p =~ /(\*\*|\*|\?|[^*?]+)/g);
      $hit = !$neg if $ARGV[0] =~ /^$re\z/;
    }
    exit($hit ? 0 : 1)' "$1"
}

# The package folders, relative to the root, that the given ones reach through path dependencies
# (normal, build and per-target ones; not dev-dependencies, which no release build takes), the
# given ones too. A dependency inherited from the root's [workspace.dependencies] follows that
# table's path.
path_closure() {
  # shellcheck disable=SC2016
  (cd -- "$REPO" && perl -MCwd=realpath -e '
    my $root = realpath(".");
    my %ws;
    open my $r, "<", "Cargo.toml" or die "no root Cargo.toml\n";
    my $sec = "";
    while (<$r>) {
      if (/^\s*\[([^\]]+)\]\s*$/) { $sec = $1; next }
      $ws{$1} = realpath($2) if $sec eq "workspace.dependencies" && /^\s*([A-Za-z0-9_-]+)\s*=\s*\{.*\bpath\s*=\s*"([^"]+)"/;
    }
    my %seen; my @q = map { realpath($_) } @ARGV;
    while (defined(my $dir = shift @q)) {
      next if $seen{$dir}++;
      open my $fh, "<", "$dir/Cargo.toml" or die "no manifest in $dir\n";
      $sec = "";
      while (<$fh>) {
        if (/^\s*\[([^\]]+)\]\s*$/) { $sec = $1; next }
        next unless $sec =~ /(^|\.)(build-)?dependencies$/;
        if (/\bpath\s*=\s*"([^"]+)"/) { push @q, realpath("$dir/$1") // die "no folder $dir/$1\n" }
        elsif (/^\s*([A-Za-z0-9_-]+)(\.workspace\s*=\s*true|\s*=\s*\{.*\bworkspace\s*=\s*true)/ && $ws{$1}) { push @q, $ws{$1} }
      }
    }
    for (sort keys %seen) { s{^\Q$root\E/}{} or die "$_ is outside the repository\n"; print "$_\n" }' "$@")
}

t_the_glob_follows_githubs_rules() (
  local PATHS case path want
  PATHS="$(printf '%s\n' 'a/*' 'b/**' '!b/x/**' 'b/x/keep/**' 'c.toml')"
  for case in a/f:1 a/d/f:0 b/d/e/f:1 b/x/f:0 b/x/keep/f:1 c.toml:1 d/c.toml:0 c.tomlx:0; do
    path="${case%:*}" want="${case##*:}"
    if built_from "$path"; then test "$want" = 1 || fail "$path matches"
    else test "$want" = 0 || fail "$path does not match"; fi
  done
)

t_the_push_paths_reach_every_crate_the_app_is_built_from() (
  local PATHS closure dir f
  PATHS="$(push_paths)"
  test -n "$PATHS" || fail "the workflow names no push paths"
  closure="$(path_closure crates/hylla-cli app/src-tauri)" || fail "the path dependencies cannot be read"
  for dir in crates/hylla-cli crates/hylla-sessions crates/hylla-core app/src-tauri; do
    grep -qxF -- "$dir" <<< "$closure" || fail "the closure misses $dir: $closure"
  done
  while IFS= read -r dir; do
    for f in Cargo.toml src/lib.rs src/main.rs src/a/b.rs build.rs; do
      built_from "$dir/$f" || fail "$dir/$f, which the program or the app is built from, starts no build"
    done
  done <<< "$closure"
  for f in Cargo.toml Cargo.lock rust-toolchain.toml .cargo/config.toml \
    app/package.json app/pnpm-lock.yaml app/pnpm-workspace.yaml app/index.html app/settings.html \
    app/vite.config.ts app/tsconfig.json app/public/x.svg app/assets/x.png app/src/main.tsx \
    app/src/mobile/x.ts app/src-tauri/Cargo.lock app/src-tauri/tauri.conf.json \
    app/src-tauri/entitlements.plist app/src-tauri/Info.plist app/src-tauri/icons/icon.icns \
    app/src-tauri/.cargo/config.toml scripts/stable-install.sh scripts/sign-stable.sh \
    scripts/stable-release-receipt.sh; do
    built_from "$f" || fail "$f starts no build"
  done
)

t_the_push_paths_skip_docs_rules_tooling_and_the_phone() (
  local PATHS f
  PATHS="$(push_paths)"
  test -n "$PATHS" || fail "the workflow names no push paths"
  for f in AGENTS.md CLAUDE.md README.md PLANNING.md docs/BOARD_SETUP.md .hylla/constitutions.json \
    .claude/hooks/x.sh .claude/skills/x/SKILL.md .config/wt.toml xtask/src/gate_map.rs \
    .hylla/explain-kit/build.mjs scripts/update-from-github.sh \
    scripts/update-from-github.test.sh .github/workflows/hosted-gate.yml \
    .github/workflows/app-update.yml mobile/src-tauri/src/lib.rs mobile/ios/x.swift \
    app/tests/e2e/x.spec.ts app/docs/x.md app/src-tauri/tests/it/main.rs; do
    built_from "$f" && fail "$f starts a build"
  done
  true
)

# The run block of the workflow's step "Import the signing certificate", unindented.
import_step() {
  # shellcheck disable=SC2016
  perl -ne '
    if (/^            - name: Import the signing certificate\s*$/) { $in = 1; next }
    if ($in && /^            - name:/) { $in = 0 }
    next unless $in;
    if (/^              run: \|\s*$/) { $run = 1; next }
    if ($run) { s/^ {18}//; print }' "$WORKFLOW"
}

# shellcheck disable=SC2016
# The step's lines from the decode of the secret to the removal of the re-packed key, run as the
# runner runs them, against a throwaway .p12 made here with the same /usr/bin/openssl.
run_repack() (
  local block
  block="$(import_step | sed -n '/^printf .*APPLE_CERTIFICATE.*base64 -D/,/^rm -f "\$dir\/keys.pem"$/p')"
  test -n "$block" || { echo "the step holds no decode-to-re-pack lines"; exit 98; }
  export dir="$CASE/signing" KC_PASSWORD=kc-throwaway APPLE_CERTIFICATE_PASSWORD="$2"
  APPLE_CERTIFICATE="$(base64 < "$1")"
  export APPLE_CERTIFICATE
  mkdir -p "$dir"
  bash -euo pipefail -c "$block"
)

make_p12() { # make_p12 <out> [nocert]
  /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -keyout "$CASE/key.pem" -out "$CASE/cert.pem" \
    -days 1 -subj "/CN=Throwaway Test" 2>/dev/null || exit 99
  if test "${2:-}" = nocert; then
    P12PASS=given-throwaway /usr/bin/openssl pkcs12 -export -nocerts -inkey "$CASE/key.pem" \
      -passout env:P12PASS -out "$1" || exit 99
  else
    P12PASS=given-throwaway /usr/bin/openssl pkcs12 -export -inkey "$CASE/key.pem" -in "$CASE/cert.pem" \
      -passout env:P12PASS -out "$1" || exit 99
  fi
}

t_the_signing_import_repacks_a_p12_under_the_keychain_password() (
  setup
  make_p12 "$CASE/given.p12"
  run_repack "$CASE/given.p12" given-throwaway > "$CASE/out" 2>&1 || fail "the re-pack failed: $(cat "$CASE/out")"
  test -f "$CASE/signing/signing.p12" || fail "no signing.p12"
  test ! -e "$CASE/signing/given.p12" || fail "the given .p12 stays"
  test ! -e "$CASE/signing/keys.pem" || fail "the opened key stays"
  KC=kc-throwaway /usr/bin/openssl pkcs12 -in "$CASE/signing/signing.p12" -passin env:KC -nodes \
    > "$CASE/pem" 2>/dev/null || fail "signing.p12 does not open with the keychain password"
  grep -q 'BEGIN CERTIFICATE' "$CASE/pem" || fail "signing.p12 holds no certificate"
  grep -q 'PRIVATE KEY' "$CASE/pem" || fail "signing.p12 holds no key"
)

t_the_signing_import_names_the_cause_when_it_fails() (
  setup
  make_p12 "$CASE/given.p12"
  run_repack "$CASE/given.p12" wrong > "$CASE/out" 2>&1 && fail "a wrong password passed"
  grep -q '^::error::the secret APPLE_CERTIFICATE could not be opened' "$CASE/out" || fail "wrong password: $(cat "$CASE/out")"
  make_p12 "$CASE/keyonly.p12" nocert
  rm -rf "$CASE/signing"
  run_repack "$CASE/keyonly.p12" given-throwaway > "$CASE/out" 2>&1 && fail "a .p12 with no certificate passed"
  grep -q '^::error::the .p12 opened but could not be packed again' "$CASE/out" || fail "no certificate: $(cat "$CASE/out")"
)

# The stored password is never an argument: it reaches openssl only by name (env:), and the
# keychain's own password only by name or on the input of `security -i`. No openssl reads a pipe:
# `pkcs12 -export` reads its input twice.
# shellcheck disable=SC2016
t_the_signing_import_keeps_passwords_out_of_arguments() (
  local step line
  step="$(import_step)"
  test -n "$step" || fail "the workflow has no step Import the signing certificate"
  grep -q 'APPLE_CERTIFICATE_PASSWORD}\|\$APPLE_CERTIFICATE_PASSWORD' <<< "$step" && fail "the stored password is expanded in the step"
  while IFS= read -r line; do
    case "$line" in
      'KC_PASSWORD="$(/usr/bin/openssl rand -hex 32)"' | with_password\ \"*) ;;
      *) fail "the keychain password is expanded outside with_password: $line" ;;
    esac
  done < <(grep -F '$KC_PASSWORD' <<< "$step")
  grep -qE '\|[[:space:]]*(/usr/bin/)?openssl' <<< "$step" && fail "an openssl reads a pipe"
  grep -q 'pkcs12 -export -in ' <<< "$step" || fail "the re-pack names no input file"
  true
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
