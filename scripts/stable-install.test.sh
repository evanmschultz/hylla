#!/bin/bash
# Test stand-ins replace script functions and are called by the script, and each test is a
# subshell on purpose.
# shellcheck source-path=SCRIPTDIR disable=SC2329,SC2030,SC2031
# Tests for scripts/stable-install.sh: the clean-up of older backups, the text index check an
# install and the clean-up both run on a database copy, the live check of the databases the new
# app opened, and the install itself against a made-up app. Plain bash; it needs what the script needs (macOS stat, find, rm, shasum, sort, awk,
# sqlite3) and python3 for the made-up app's socket.
#
#   bash scripts/stable-install.test.sh [part of a test name]
#
# With a word, only the tests whose names hold it run.
#
# It sources the script, which then defines its functions and runs nothing. Most tests call the
# clean-up functions, the text index check and the live check directly. The install tests (groups
# K and L and the recovery tests) run the install against an app, a program and a data folder made
# inside the test's own folder, with stand-ins for the running app, `open`, the signing check, the
# process list, lsof and the clock: they reach no real app, process or data. Every test makes its own folder
# under one mktemp -d root and removes it when it ends; the root goes on exit. HOME points into
# the root, and every call into the script first checks that the backups variable names a folder
# inside the root, so no test can reach the real backups folder or fall back to the default.
#
# What the text checks do not run. The lock test (t_g_install_takes_the_lock_before_the_quit) and
# the last test of group J read the script's text for the order of its lines. So these are not
# exercised by any test here: what the loser of the lock does after the quit, and what the
# install does when the text index check itself is broken. A change that keeps the line order and
# breaks the behaviour passes them. Group K runs the install with a copy that fails the check.
#
# The text index tests (group J) make a board file by hand: the `nodes` columns and the
# `nodes_fts` table and triggers are copied from crates/hylla-storage-sqlite/src (schema.rs,
# search.rs), with a plain default for uuid. The file is not made through the storage crate, so a
# later change of that schema is not followed here.
#
# Coverage debt: the tests of a kept backup or a candidate on another device give the decision a
# made-up walk (a stand-in for walk_stat). They prove what the script decides from that metadata.
# They do not prove that a real mounted volume is seen: no test mounts one.
#
# The typed yes needs a terminal. The production `confirm` is tested on its own (no terminal, end
# of input, near-yes answers). Flow tests stand in for the person by replacing `stdin_is_terminal`
# (answers then come from a file) or `confirm` itself (to change the disk between list and yes).
# The clean-up an install runs asks nothing: its tests give it no terminal and no answer.
# `sh` on macOS disables process substitution, which the sourced installer uses.
if shopt -oq posix; then exec /bin/bash "$0" "$@"; fi
set -uo pipefail

case "$(uname -s)" in
  Darwin) ;;
  *) echo "macOS only: the script uses BSD stat, find and rm"; exit 2 ;;
esac
command -v sqlite3 >/dev/null || { echo "needs sqlite3"; exit 2; }

HERE="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)" || exit 2
SCRIPT="$HERE/stable-install.sh"

ROOT_MADE="$(mktemp -d "${TMPDIR:-/tmp}/stable-install-test.XXXXXX")" || exit 2
ROOT="$(cd -P -- "$ROOT_MADE" && pwd -P)" || exit 2
case "$ROOT" in
  /?*/stable-install-test.*) ;;
  *) echo "unexpected temp root: $ROOT"; exit 2 ;;
esac
remove_root() {
  chmod -R u+w -- "$ROOT" 2>/dev/null
  rm -rf -- "$ROOT"
}
trap remove_root EXIT

export HOME="$ROOT/no-home"
unset HYLLA_STABLE_BACKUPS_DIR

ONLY="${1:-}"
# No positional arguments reach the sourced file.
set --
# shellcheck source=stable-install.sh
. "$SCRIPT"
# Never send any launchd request to the user's domain, even outside setup.
keeper_ctl() {
  printf '%s\n' "$*" >> "$CASE/keeper.calls"
  case "$1" in
    print-disabled)
      test "${LOGIN_FAIL:-0}" = 0 || return 1
      if test "${MISSING_BLOCK:-0}" = 1; then printf 'other = {\n}\n'; return; fi
      local i
      printf '\n\tdisabled services = {\n'
      for ((i=1;i<=14;i++)); do printf '\t\t"example.%s" => enabled\n' "$i"; done
      for ((i=15;i<=18;i++)); do printf '\t\t"example.%s" => disabled\n' "$i"; done
      printf '\t\t%s\n\t}\n' "${DISABLED:-\"example.19\" => disabled}"
      if test "${EXTRA_BLOCK:-0}" = 1; then printf '\tlogin item associations = {\n\t\tother\n\t}\n'; fi ;;
    print) test -f "$CASE/loaded" || return "${ABSENT_RC:-113}" ;;
    bootout)
      test "${BOOTOUT_FAIL:-0}" = 0 || return 1
      test "${LINGER:-0}" = 1 || rm -- "$CASE/loaded" ;;
    bootstrap) test "${BOOTSTRAP_FAIL:-0}" = 0 && touch "$CASE/loaded" ;;
    *) return 99 ;;
  esac
}
# Never put a window on the test machine.
NOTICE=/usr/bin/true
# The script's own Launch Services read, kept under another name for the test of its parsing.
# Every test stands in for it (setup), so none reaches the real Launch Services.
eval "$(declare -f app_ls_pids | sed '1s/app_ls_pids/script_app_ls_pids/')"

S0=20251201T000000Z
S1=20260101T000000Z
S2=20260201T000000Z
S3=20260301T000000Z
ID1=11111111-1111-1111-1111-111111111111
ID2=22222222-2222-2222-2222-222222222222
ID3=33333333-3333-3333-3333-333333333333
ID9=99999999-9999-9999-9999-999999999999

# Refuses unless the backups variable names something inside this run's temp root.
guard() {
  local v="${HYLLA_STABLE_BACKUPS_DIR:-}" r d
  case "$v" in
    "") echo "REFUSING: the backups variable is unset"; exit 99 ;;
    /*) r="$v" ;;
    *) r="$(pwd -P)/$v" ;;
  esac
  case "$r" in
    "$ROOT"/*) ;;
    *) echo "REFUSING: the backups variable names something outside $ROOT"; exit 99 ;;
  esac
  case "/$r/" in
    */../*)
      # The path itself is resolved when it is a folder, so a last part of `..` cannot name
      # the folder above the root.
      if test -d "$r"; then d="$(cd -P -- "$r" 2>/dev/null && pwd -P)"
      else d="$(cd -P -- "$(dirname -- "$r")" 2>/dev/null && pwd -P)"; fi
      case "$d/" in
        "$ROOT"/?*) ;;
        *) echo "REFUSING: the backups variable climbs out of $ROOT"; exit 99 ;;
      esac ;;
  esac
}

# Each test runs in its own subshell and calls this first.
setup() {
  CASE="$(mktemp -d "$ROOT/case.XXXXXX")" || exit 99
  trap 'chmod -R u+w -- "$CASE" 2>/dev/null; rm -rf -- "$CASE"' EXIT
  CLI="$CASE/hylla"
  export HOME="$CASE/home"
  STATE="$CASE/.hylla-stable-install"
  BK="$CASE/backups"
  OUT="$CASE/out"
  mkdir "$BK" || exit 99
  : > "$CASE/answers"
  : > "$OUT"
  export HYLLA_STABLE_BACKUPS_DIR="$BK"
  # Launch Services cannot be read: the app is told by the parent test, unless a test says more.
  app_ls_pids() { return 1; }
  guard
  backups_dir_resolve clean || { echo "setup: $WHY"; exit 99; }
  case "$BACKUPS_REAL" in
    "$ROOT"/*) ;;
    *) echo "REFUSING: resolved outside $ROOT"; exit 99 ;;
  esac
  BACKUPS_ID="$(stat -f '%d %i' -- "$BACKUPS_REAL")"
  # Read by the script's walk_stat.
  # shellcheck disable=SC2034
  BACKUPS_DEV="${BACKUPS_ID%% *}"
}

fail() { echo "  $*"; exit 1; }
want_here() { present "$1" || fail "expected to exist: ${1#"$ROOT"/}"; }
want_gone() { ! present "$1" || fail "expected removed: ${1#"$ROOT"/}"; }
want_rc() { test "$1" = "$2" || fail "exit code $1, wanted $2"; }
want_out() { grep -qF -- "$1" "$OUT" || fail "output lacks: $1"; }
want_no_out() { ! grep -qF -- "$1" "$OUT" || fail "output has: $1"; }
want_state() {
  classify_entry "$1"
  test "$C_STATE" = "$2" || fail "$1: state $C_STATE ($WHY), wanted $2"
}

mkdb() { sqlite3 "$1" 'CREATE TABLE t(x); INSERT INTO t VALUES (1);' </dev/null; }

# live_sqlite <database> <sql>: a write that leaves the -wal and -shm files in place when it closes,
# as they are while the app holds its databases open. Without them a read-only open of a WAL
# database fails.
live_sqlite() { sqlite3 "$1" '.filectrl persist_wal 1' "$2" >/dev/null </dev/null; }

# backup_half <stamp> <id> <copies, comma separated>: a stable folder with a marker, no completion.
backup_half() {
  local d="$BK/stable-$1" c
  mkdir "$d" || return 1
  # shellcheck disable=SC2086
  for c in ${3//,/ }; do mkdb "$d/$c" || return 1; done
  marker_write "$d" backup "$1" "$2" "prev-$1" "$3"
}

# Every database an install copies, as a marker lists them.
ALL_COPIES="${DBS// /,}"

# old_half <stamp> <id>: a prev folder with an old-app marker and no completion. An install makes
# no such folder; the clean-up removes one it finds.
old_half() {
  local d="$BK/prev-$1"
  mkdir -p "$d/Hylla.app/Contents/MacOS" || return 1
  printf 'plist\n' > "$d/Hylla.app/Contents/Info.plist"
  printf 'old app program\n' > "$d/Hylla.app/Contents/MacOS/Hylla"
  printf 'old program\n' > "$d/hylla"
  chmod 755 "$d/Hylla.app/Contents/MacOS/Hylla" "$d/hylla" || return 1
  # The marker records what the files measure: a typed size can be wrong.
  marker_write "$d" old-app "$1" "$2" "stable-$1" \
    "$(stat -f %z -- "$d/Hylla.app/Contents/MacOS/Hylla")" "$(stat -f %z -- "$d/hylla")"
}

# complete_backup <stamp> <id>: a complete backup, as a passed install leaves it.
complete_backup() {
  if ! { backup_half "$1" "$2" "$ALL_COPIES" && publish_complete "$BK/stable-$1" "$2"; }; then
    echo "fixture failed"
    exit 99
  fi
}

# pair <stamp> <id>: a complete backup with a complete old-app folder beside it.
pair() {
  complete_backup "$1" "$2"
  if ! { old_half "$1" "$2" && publish_complete "$BK/prev-$1" "$2"; }; then
    echo "fixture failed"
    exit 99
  fi
}

# unmarked <stamp>: a stable and a prev folder with no marker.
unmarked() {
  mkdir "$BK/stable-$1" "$BK/prev-$1" || exit 99
  mkdb "$BK/stable-$1/hylla.db"
  printf 'old program\n' > "$BK/prev-$1/hylla"
}

# good_lines <stamp> <id>: GL holds a valid backup marker's lines.
good_lines() {
  GL=("format=$MARKER_FORMAT" "kind=backup" "stamp=$1" "install_id=$2" "partner=prev-$1"
    "copies=hylla.db")
}

# raw_backup <stamp> <id> <line>...: a stable folder with exactly these marker lines and a valid
# completion file.
raw_backup() {
  local d="$BK/stable-$1" id="$2"
  shift 2
  mkdir "$d" || exit 99
  mkdb "$d/hylla.db"
  printf '%s\n' "$@" > "$d/$MARKER_NAME"
  publish_complete "$d" "$id"
}

answers() { printf '%s\n' "$@" > "$CASE/answers"; }
no_answers() { : > "$CASE/answers"; }

# Stand-in for a person at a terminal: answers come from $CASE/answers.
as_terminal() { stdin_is_terminal() { return 0; }; }

# yes_after <function>: the person types yes after the function changed the disk.
yes_after() {
  MUTATE="$1"
  confirm() {
    "$MUTATE"
    tell "(test) typed yes"
    return 0
  }
}

# run_clean <offer unmarked 0|1>: the clean-up-only mode, as the script runs it, in its own
# subshell. Sets RC.
run_clean() {
  guard
  (clean_only_main "$1") < "$CASE/answers" > "$OUT" 2>&1
  RC=$?
}

# run_install_cleanup <stamp> <id>: the clean-up an install reaches after a passed swap.
run_install_cleanup() {
  guard
  (clean_up install 0 "$1" "$2") < "$CASE/answers" > "$OUT" 2>&1
  RC=$?
}

# ---- A: markers ----

t_a_good_pair_is_own_and_complete() (
  setup
  pair "$S1" "$ID1"
  want_state "stable-$S1" own
  test "$C_COMPLETE" = 1 || fail "stable not complete"
  want_state "prev-$S1" own
  test "$C_COMPLETE" = 1 || fail "prev not complete"
)

t_a_symlinked_folder_is_not_mine() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  mv "$BK/stable-$S1" "$CASE/real" || exit 99
  ln -s "$CASE/real" "$BK/stable-$S1"
  want_state "stable-$S1" notmine
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  test -L "$BK/stable-$S1" || fail "the link was removed"
  want_here "$CASE/real/hylla.db"
  want_out "a link, not followed"
)

t_a_wrong_kind_is_invalid() (
  setup
  mkdir "$BK/stable-$S1"
  marker_write "$BK/stable-$S1" old-app "$S1" "$ID1" "stable-$S1" 16 12
  publish_complete "$BK/stable-$S1" "$ID1"
  want_state "stable-$S1" invalid
)

t_a_wrong_stamp_is_invalid() (
  setup
  mkdir "$BK/stable-$S1"
  mkdb "$BK/stable-$S1/hylla.db"
  marker_write "$BK/stable-$S1" backup "$S2" "$ID1" "prev-$S2" hylla.db
  publish_complete "$BK/stable-$S1" "$ID1"
  want_state "stable-$S1" invalid
)

# An older folder with a marker and no completion file is ours and unfinished: it is offered in
# the first list, marked incomplete. The complete old-app folder beside it is offered as older.
t_a_older_unfinished_backup_and_old_app_folder_are_both_offered() (
  setup
  backup_half "$S1" "$ID1" hylla.db
  old_half "$S1" "$ID1"
  publish_complete "$BK/prev-$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  want_state "stable-$S1" own
  test "$C_COMPLETE" = 0 || fail "seen as complete"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "mine, older, incomplete: offered"
  want_out "mine, older: offered"
  want_out "Type yes to remove these 2 folders:"
  grep -qE "^  stable-$S1  \[.*\]  incomplete: an install did not finish it; it may still hold an old app or database copies$" "$OUT" ||
    fail "the list line of stable-$S1 does not say incomplete"
  grep -qE "^  prev-$S1  \[[^]]*\]$" "$OUT" || fail "the list line of prev-$S1 is not plain"
  want_out "Removed: prev-$S1 stable-$S1"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S3"
)

# ---- I: folders an install began and did not finish ----

# incomplete_pair <stamp> <id>: a stable and a prev folder, each with a marker and no completion
# file.
incomplete_pair() {
  if ! { backup_half "$1" "$2" "$ALL_COPIES" && old_half "$1" "$2"; }; then
    echo "fixture failed"
    exit 99
  fi
}

t_i_incomplete_without_a_yes_stays() (
  setup
  incomplete_pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  as_terminal
  answers no
  run_clean 0
  want_rc "$RC" 0
  want_out "Type yes to remove these 2 folders:"
  want_out "Nothing removed."
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# One that is not older than the kept backup may be an install still at work.
t_i_incomplete_not_older_than_the_kept_backup_is_left_alone() (
  setup
  complete_backup "$S2" "$ID2"
  incomplete_pair "$S3" "$ID3"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "Kept, the one way back: stable-$S2"
  want_out "incomplete, not older than the kept backup, left alone"
  want_no_out "Type yes"
  want_out "Nothing to remove."
  want_here "$BK/stable-$S3"
  want_here "$BK/prev-$S3"
)

# The newest backup is complete and an unfinished old-app folder shares its stamp. The backup is
# kept. The old-app folder is no way back (an install puts the old app back from its stage
# folders), so it is offered, marked incomplete, with the older pair.
t_i_unfinished_old_app_beside_the_kept_backup_is_offered() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  old_half "$S3" "$ID3" || fail "the fixture failed"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "Kept, the one way back: stable-$S3"
  want_out "mine, old app copy, incomplete: offered"
  want_out "Type yes to remove these 3 folders:"
  want_gone "$BK/prev-$S3"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S3/work.db"
)

# An older incomplete folder that holds a mount (a made-up walk says so) is left alone; its
# other half is still offered.
t_i_older_incomplete_holding_a_mount_is_left_alone() (
  setup
  incomplete_pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  walk_stat() {
    # shellcheck disable=SC2034
    W_COUNT=1 W_BYTES=1 W_FP=stand-in W_FOREIGN=0
    case "$1" in */prev-"$S1") W_FOREIGN=1 ;; esac
    return 0
  }
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "mine, older, incomplete; holds a mount, left alone"
  want_out "Type yes to remove these 1 folders:"
  want_here "$BK/prev-$S1"
  want_gone "$BK/stable-$S1"
)

# The clean-up an install runs removes older incomplete folders beside older complete pairs, and
# the old-app folder of its own stamp, and asks nothing.
t_i_install_removes_older_incomplete_with_older_pairs() (
  setup
  incomplete_pair "$S0" "$ID9"
  pair "$S1" "$ID1"
  pair "$S2" "$ID2"
  no_answers
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 0
  want_no_out "Type yes"
  want_gone "$BK/stable-$S0"
  want_gone "$BK/prev-$S0"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_gone "$BK/prev-$S2"
  want_here "$BK/stable-$S2/work.db"
)

# Each change to a listed incomplete folder after the list refuses every removal.
t_i_incomplete_changed_before_yes_removes_nothing() (
  local change why
  completed() { publish_complete "$BK/stable-$S1" "$ID1"; }
  remarked() {
    rm "$BK/stable-$S1/$MARKER_NAME"
    marker_write "$BK/stable-$S1" backup "$S1" "$ID9" "prev-$S1" "$ALL_COPIES"
  }
  unmarked_now() { rm "$BK/stable-$S1/$MARKER_NAME"; }
  grown() { printf 'x\n' > "$BK/stable-$S1/added"; }
  for change in completed remarked unmarked_now grown; do
    case "$change" in
      completed | unmarked_now) why="stable-$S1 is no longer an incomplete folder of ours" ;;
      remarked) why="stable-$S1: its marker changed" ;;
      *) why="stable-$S1 changed inside" ;;
    esac
    setup
    incomplete_pair "$S1" "$ID1"
    complete_backup "$S3" "$ID3"
    yes_after "$change"
    run_clean 0
    want_rc "$RC" 9
    want_out "NOTHING REMOVED: $why"
    want_here "$BK/stable-$S1"
    want_here "$BK/prev-$S1"
  done
)

t_a_non_matching_names_are_not_mine() (
  setup
  local n
  for n in "stable-2026" "stable-${S1}x" "Stable-$S1" "prev_$S1" "stable-$S1.bak" " stable-$S1"; do
    mkdir "$BK/$n"
    mkdb "$BK/$n/hylla.db"
    marker_write "$BK/$n" backup "$S1" "$ID1" "prev-$S1" hylla.db
    publish_complete "$BK/$n" "$ID1"
    want_state "$n" notmine
  done
  pair "$S0" "$ID1"
  complete_backup "$S3" "$ID3"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  for n in "stable-2026" "stable-${S1}x" "Stable-$S1" "prev_$S1" "stable-$S1.bak" " stable-$S1"; do
    want_here "$BK/$n"
  done
  want_gone "$BK/stable-$S0"
)

t_a_malformed_markers_are_invalid() (
  setup
  local k=0 s
  # Each variant gets its own stamp, always six digits after the T.
  next() { k=$((k + 1)); printf -v s '20250101T%06dZ' "$k"; good_lines "$s" "$ID1"; }
  next; raw_backup "$s" "$ID1" "${GL[@]}" "garbage"
  want_state "stable-$s" invalid
  next; raw_backup "$s" "$ID1" "${GL[@]:0:5}"
  want_state "stable-$s" invalid
  next; raw_backup "$s" "$ID1" "${GL[@]:0:5}" "copies=../hylla.db"
  want_state "stable-$s" invalid
  next; raw_backup "$s" "$ID1" "${GL[@]:0:5}" "copies=a/hylla.db"
  want_state "stable-$s" invalid
  next; raw_backup "$s" "$ID1" "${GL[@]:0:4}" "partner=prev-$s " "copies=hylla.db"
  want_state "stable-$s" invalid
  next; raw_backup "$s" "$ID1" "${GL[@]:0:3}" "install_id=not-an-id" "partner=prev-$s" "copies=hylla.db"
  want_state "stable-$s" invalid
  next; raw_backup "$s" "$ID1" "format=other-format-1" "${GL[@]:1}"
  want_state "stable-$s" invalid
  # A carriage return, a NUL byte, no final newline, and an oversized file.
  next; raw_backup "$s" "$ID1" "${GL[@]:0:5}" $'copies=hylla.db\r'
  want_state "stable-$s" invalid
  next; raw_backup "$s" "$ID1" "${GL[@]}"
  printf 'x=\0\n' >> "$BK/stable-$s/$MARKER_NAME"
  want_state "stable-$s" invalid
  next; raw_backup "$s" "$ID1" "${GL[@]}"
  printf '%s\n' "${GL[@]:0:5}" > "$BK/stable-$s/$MARKER_NAME"
  printf 'copies=hylla.db' >> "$BK/stable-$s/$MARKER_NAME"
  want_state "stable-$s" invalid
  next; raw_backup "$s" "$ID1" "${GL[@]:0:5}" "copies=$(head -c 1100 /dev/zero | tr '\0' a)"
  want_state "stable-$s" invalid
  # A completion file naming another install id.
  next; raw_backup "$s" "$ID1" "${GL[@]}"
  publish_complete "$BK/stable-$s" "$ID2"
  want_state "stable-$s" invalid
)

t_a_duplicated_key_is_invalid() (
  setup
  good_lines "$S1" "$ID1"
  raw_backup "$S1" "$ID1" "${GL[@]}" "kind=backup"
  want_state "stable-$S1" invalid
)

t_a_extra_line_is_invalid() (
  setup
  good_lines "$S1" "$ID1"
  raw_backup "$S1" "$ID1" "${GL[@]}" "extra=1"
  want_state "stable-$S1" invalid
  good_lines "$S2" "$ID1"
  raw_backup "$S2" "$ID1" "${GL[@]}" ""
  want_state "stable-$S2" invalid
)

t_a_marker_that_is_a_link_is_invalid() (
  setup
  good_lines "$S1" "$ID1"
  raw_backup "$S1" "$ID1" "${GL[@]}"
  want_state "stable-$S1" own
  mv "$BK/stable-$S1/$MARKER_NAME" "$CASE/marker"
  ln -s "$CASE/marker" "$BK/stable-$S1/$MARKER_NAME"
  want_state "stable-$S1" invalid
  # And a completion file that is a link.
  good_lines "$S2" "$ID1"
  raw_backup "$S2" "$ID1" "${GL[@]}"
  mv "$BK/stable-$S2/$COMPLETE_NAME" "$CASE/complete"
  ln -s "$CASE/complete" "$BK/stable-$S2/$COMPLETE_NAME"
  want_state "stable-$S2" invalid
)

# ---- B: the kept backup ----

# Two folders that share a stamp and name different installs are each judged by their own marker:
# both are older, both are offered, and without a yes both stay.
t_b_shared_stamp_with_different_ids_are_each_offered() (
  setup
  backup_half "$S1" "$ID1" hylla.db
  publish_complete "$BK/stable-$S1" "$ID1"
  old_half "$S1" "$ID2"
  publish_complete "$BK/prev-$S1" "$ID2"
  complete_backup "$S3" "$ID3"
  as_terminal
  answers no
  run_clean 0
  want_rc "$RC" 0
  want_out "Kept, the one way back: stable-$S3"
  want_out "Type yes to remove these 2 folders:"
  want_out "Nothing removed."
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# A backup with no old-app folder beside it is a whole way back: the newest one is kept and the
# older pair is offered.
t_b_clean_only_keeps_the_newest_backup_with_no_old_app_folder() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "Kept, the one way back: stable-$S3"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S3/work.db"
)

# An older backup that changed after the list stays.
t_b_older_backup_changed_before_yes_removes_nothing() (
  local change why
  uncompleted() { rm "$BK/stable-$S1/$COMPLETE_NAME"; }
  grown() { printf 'x\n' > "$BK/stable-$S1/added"; }
  for change in uncompleted grown; do
    case "$change" in
      uncompleted) why="stable-$S1: its marker is no longer valid and complete" ;;
      *) why="stable-$S1 changed inside" ;;
    esac
    setup
    complete_backup "$S1" "$ID1"
    complete_backup "$S3" "$ID3"
    yes_after "$change"
    run_clean 0
    want_rc "$RC" 9
    want_out "NOTHING REMOVED: $why"
    want_here "$BK/stable-$S1"
  done
)

# A marker must name the partner its own stamp fixes (prev-<s> for stable-<s>). Markers that
# cross stamps are invalid; with no complete backup left, nothing is removed.
t_b_cross_stamp_markers_are_invalid() (
  setup
  mkdir "$BK/stable-$S1" "$BK/prev-$S2" "$BK/prev-$S2/Hylla.app"
  mkdb "$BK/stable-$S1/hylla.db"
  printf 'old program\n' > "$BK/prev-$S2/hylla"
  printf '%s\n' "format=$MARKER_FORMAT" "kind=backup" "stamp=$S1" "install_id=$ID1" \
    "partner=prev-$S2" "copies=hylla.db" > "$BK/stable-$S1/$MARKER_NAME"
  printf '%s\n' "format=$MARKER_FORMAT" "kind=old-app" "stamp=$S2" "install_id=$ID1" \
    "partner=stable-$S1" "app_bin_bytes=16" "cli_bytes=12" > "$BK/prev-$S2/$MARKER_NAME"
  publish_complete "$BK/stable-$S1" "$ID1"
  publish_complete "$BK/prev-$S2" "$ID1"
  want_state "stable-$S1" invalid
  want_state "prev-$S2" invalid
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "no complete backup"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S2"
)

t_b_install_keeps_its_backup_older_removed_newer_left() (
  setup
  pair "$S1" "$ID1"
  pair "$S2" "$ID2"
  pair "$S3" "$ID3"
  no_answers
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 0
  want_no_out "Type yes"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_gone "$BK/prev-$S2"
  want_here "$BK/stable-$S2/hylla.db"
  want_here "$BK/stable-$S3"
  want_here "$BK/prev-$S3"
  want_out "mine, not older than the kept backup, left alone"
)

# The old-app folder that shares the kept backup's stamp goes with the older pairs.
t_b_clean_only_keeps_the_newest_backup() (
  setup
  pair "$S1" "$ID1"
  pair "$S2" "$ID2"
  pair "$S3" "$ID3"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "Kept, the one way back: stable-$S3"
  want_out "mine, old app copy: offered"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_gone "$BK/stable-$S2"
  want_gone "$BK/prev-$S2"
  want_gone "$BK/prev-$S3"
  want_here "$BK/stable-$S3/work.db"
)

t_b_kept_backup_missing_copy_refuses_all() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  rm "$BK/stable-$S3/work.db"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "copy work.db is missing"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# The fixture itself: a made backup passes the kept backup's check, so a later refusal is the
# fault a test made and not the fixture's.
t_a_fixture_backup_passes_the_kept_check() (
  setup
  complete_backup "$S3" "$ID3"
  KEPT_B="stable-$S3" KEPT_ID="$ID3"
  kept_backup_validate || fail "a made backup fails the kept backup's check: $WHY"
  kept_identity || fail "a made backup has no identity"
)

# The kept backup must hold every database an install copies: a marker that lists fewer, or more,
# is not a way back, whatever the copies it does list look like.
t_b_kept_backup_other_copy_set_refuses_all() (
  local set
  for set in hylla.db,work.db hylla.db "$ALL_COPIES,extra.db"; do
    setup
    pair "$S1" "$ID1"
    if ! { backup_half "$S3" "$ID3" "$set" && publish_complete "$BK/stable-$S3" "$ID3" &&
      old_half "$S3" "$ID3" && publish_complete "$BK/prev-$S3" "$ID3"; }; then
      fail "the fixture failed for $set"
    fi
    as_terminal
    answers yes
    run_clean 0
    want_rc "$RC" 9
    want_out "NOTHING REMOVED"
    want_no_out "Type yes"
    want_here "$BK/stable-$S1"
    want_here "$BK/prev-$S1"
  done
)

# Every database is on disk and sound; only the marker's list is short, or long. So nothing but
# the comparison with the script's own set can refuse.
t_b_kept_backup_marker_list_alone_refuses() (
  local set c
  for set in hylla.db,work.db "$ALL_COPIES,extra.db"; do
    setup
    pair "$S1" "$ID1"
    mkdir "$BK/stable-$S3" || fail "the fixture failed"
    # shellcheck disable=SC2086
    for c in $DBS extra.db; do mkdb "$BK/stable-$S3/$c" || fail "the fixture failed"; done
    if ! { marker_write "$BK/stable-$S3" backup "$S3" "$ID3" "prev-$S3" "$set" &&
      publish_complete "$BK/stable-$S3" "$ID3" &&
      old_half "$S3" "$ID3" && publish_complete "$BK/prev-$S3" "$ID3"; }; then
      fail "the fixture failed for $set"
    fi
    as_terminal
    answers yes
    run_clean 0
    want_rc "$RC" 9
    want_out "not exactly the databases an install copies"
    want_no_out "Type yes"
    want_here "$BK/stable-$S1"
    want_here "$BK/prev-$S1"
  done
)

# The kept backup swapped for a link after the list: the check before the first removal refuses
# it by its shape, before it follows the link anywhere.
t_d_kept_backup_swapped_for_a_link_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  swap_kept() { mv "$BK/stable-$S3" "$CASE/moved" && ln -s "$CASE/moved" "$BK/stable-$S3"; }
  yes_after swap_kept
  run_clean 0
  want_rc "$RC" 9
  want_out "the kept backup: stable-$S3 is missing or a link"
  want_here "$BK/prev-$S1"
  want_here "$BK/stable-$S1"
)

# The set is compared as a set: order does not matter, a repeat or a missing or added name does.
t_b_copies_are_the_set() (
  setup
  copies_are_the_set "$ALL_COPIES" || fail "the install's own list is refused"
  copies_are_the_set work.db,audit.db,settings.db,hylla.db || fail "another order is refused"
  ! copies_are_the_set "" || fail "an empty list passes"
  ! copies_are_the_set hylla.db,settings.db,audit.db || fail "a list with one missing passes"
  ! copies_are_the_set "$ALL_COPIES,extra.db" || fail "a list with one added passes"
  ! copies_are_the_set hylla.db,hylla.db,settings.db,audit.db,work.db || fail "a repeat passes"
  ! copies_are_the_set hylla.db,hylla.db,settings.db,audit.db || fail "a repeat in place of a name passes"
)

# The kept backup reports an entry on another device (a stand-in walk: no volume is mounted
# here). Every removal is refused, and no database is opened.
t_b_kept_backup_on_another_device_refuses_before_reading() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  walk_stat() {
    # shellcheck disable=SC2034
    W_COUNT=1 W_BYTES=1 W_FP=stand-in W_FOREIGN=0
    case "$1" in */stable-"$S3") W_FOREIGN=1 ;; esac
    return 0
  }
  sqlite3() { echo opened >> "$CASE/opened"; command sqlite3 "$@"; }
  kept_file() { echo opened >> "$CASE/opened"; return 0; }
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept backup failed its check: stable-$S3 holds a mount or sits on another volume"
  want_no_out "Type yes"
  want_gone "$CASE/opened"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# The kept backup's identity refuses a mount by itself too: a mount that appears between the
# check and the identity read is not recorded as a good state.
t_b_kept_identity_refuses_a_mount() (
  setup
  complete_backup "$S3" "$ID3"
  KEPT_B="stable-$S3" KEPT_ID="$ID3"
  kept_identity || fail "a plain kept backup has no identity"
  walk_stat() {
    # shellcheck disable=SC2034
    W_COUNT=1 W_BYTES=1 W_FP=stand-in W_FOREIGN=1
    return 0
  }
  ! kept_identity || fail "the identity of a kept backup that holds a mount was taken"
)

t_b_kept_backup_zero_copies_refuses_all() (
  setup
  pair "$S1" "$ID1"
  backup_half "$S3" "$ID3" ""
  publish_complete "$BK/stable-$S3" "$ID3"
  old_half "$S3" "$ID3"
  publish_complete "$BK/prev-$S3" "$ID3"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "lists no database copies"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

t_b_kept_backup_corrupt_copy_refuses_all() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  printf 'this is not a database\n' > "$BK/stable-$S3/work.db"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "copy work.db fails its integrity check"
  want_here "$BK/stable-$S1"
)

# A backup of this install with no completion file did not pass its checks.
t_b_install_backup_without_completion_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  backup_half "$S2" "$ID2" "$ALL_COPIES"
  no_answers
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 9
  want_out "is not a complete backup of this install"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

t_b_install_id_must_match() (
  setup
  pair "$S1" "$ID1"
  pair "$S2" "$ID2"
  as_terminal
  answers yes
  run_install_cleanup "$S2" "$ID9"
  want_rc "$RC" 9
  want_here "$BK/stable-$S1"
)

# ---- G: the clean-up an install runs ----

# It asks nothing: an older marked pair goes with no terminal and no answer.
t_g_install_removes_an_older_marked_pair_with_no_terminal() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S2" "$ID2"
  no_answers
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 0
  want_no_out "Type yes"
  want_no_out "No terminal"
  want_out "Removed: prev-$S1 stable-$S1"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S2/work.db"
)

# A folder without a marker is never removed by an install, even when the call asks for unmarked
# folders and a terminal says yes.
t_g_install_never_touches_an_unmarked_folder() (
  setup
  unmarked "$S0"
  pair "$S1" "$ID1"
  complete_backup "$S2" "$ID2"
  as_terminal
  answers yes yes
  guard
  (clean_up install 1 "$S2" "$ID2") < "$CASE/answers" > "$OUT" 2>&1
  want_rc "$?" 0
  want_out "unmarked; origin unproven; left alone"
  want_here "$BK/stable-$S0/hylla.db"
  want_here "$BK/prev-$S0/hylla"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S2/work.db"
)

t_g_install_no_candidate_uses_only_markers() (
  setup
  complete_backup "$S2" "$ID2"
  unmarked "$S0"
  incomplete_pair "$S3" "$ID3"
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 0
  want_out "Nothing to remove."
  want_out "[not sized]  unmarked; origin unproven; left alone"
  want_no_out "This install's backup, checked:"
  want_here "$BK/stable-$S2/work.db"
  want_here "$BK/prev-$S3"
)

# The new backup fails a check when it is read again from disk: nothing is removed.
t_g_install_backup_failing_its_check_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S2" "$ID2"
  printf 'this is not a database\n' > "$BK/stable-$S2/work.db"
  no_answers
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept backup failed its check: stable-$S2: copy work.db fails its integrity check"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# An older folder changes after the list and before the removal: an install removes nothing.
t_g_install_candidate_changed_after_the_list_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S2" "$ID2"
  eval "$(declare -f build_list | sed '1s/build_list/real_build_list/')"
  build_list() { real_build_list "$@" || return $?; touch "$BK/stable-$S1/added"; }
  no_answers
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 9
  want_out "NOTHING REMOVED"
  want_here "$BK/stable-$S1/work.db"
  want_here "$BK/prev-$S1/hylla"
)

# A link, and a folder on another device (a stand-in walk says so: no volume is mounted here),
# stay while the plain older folders go.
t_g_install_leaves_a_link_and_a_folder_on_another_device() (
  setup
  pair "$S0" "$ID9"
  pair "$S1" "$ID1"
  complete_backup "$S2" "$ID2"
  mv "$BK/stable-$S1" "$CASE/real" && ln -s "$CASE/real" "$BK/stable-$S1" || fail "the fixture failed"
  walk_stat() {
    # shellcheck disable=SC2034
    W_COUNT=1 W_BYTES=1 W_FP=stand-in W_FOREIGN=0
    case "$1" in */prev-"$S0") W_FOREIGN=1 ;; esac
    return 0
  }
  no_answers
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 0
  want_out "a link, not followed"
  want_out "mine, older; holds a mount, left alone"
  test -L "$BK/stable-$S1" || fail "the link was removed"
  want_here "$CASE/real/hylla.db"
  want_here "$BK/prev-$S0/hylla"
  want_gone "$BK/stable-$S0"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S2/work.db"
)

# An old-app marker records the two sizes; a backup marker may not carry them.
t_a_old_app_marker_needs_its_two_sizes() (
  local sizes
  for sizes in "" "app_bin_bytes=16" "app_bin_bytes=0 cli_bytes=12" "app_bin_bytes=16 cli_bytes=x" \
    "app_bin_bytes=-1 cli_bytes=12"; do
    setup
    mkdir "$BK/prev-$S1"
    # The sizes are single words, split on purpose.
    # shellcheck disable=SC2086
    printf '%s\n' "format=$MARKER_FORMAT" "kind=old-app" "stamp=$S1" "install_id=$ID1" \
      "partner=stable-$S1" $sizes > "$BK/prev-$S1/$MARKER_NAME"
    want_state "prev-$S1" invalid
  done
  setup
  mkdir "$BK/stable-$S1"
  mkdb "$BK/stable-$S1/hylla.db"
  printf '%s\n' "format=$MARKER_FORMAT" "kind=backup" "stamp=$S1" "install_id=$ID1" \
    "partner=prev-$S1" "copies=hylla.db" "cli_bytes=12" > "$BK/stable-$S1/$MARKER_NAME"
  want_state "stable-$S1" invalid
)

# The owner keeps its lock while waiting for the app; denied contenders cannot request quit.
t_g_install_takes_the_lock_before_the_quit() (
  setup
  local from quit lock first_write takes
  from="$(grep -nE '^install_main\(\) \{$' "$SCRIPT" | cut -d: -f1)"
  quit="$(grep -nF 'say "APP QUIT seen' "$SCRIPT" | cut -d: -f1)"
  takes="$(awk -v from="$from" 'NR > from && /lock_take/' "$SCRIPT" | grep -c 'if ! lock_take')"
  test "$takes" = 1 || fail "install_main takes the lock $takes times"
  lock="$(awk -v from="$from" 'NR > from && /if ! lock_take/ { print NR; exit }' "$SCRIPT")"
  # shellcheck disable=SC2016
  first_write="$(awk -v from="$from" 'NR > from && /^[[:space:]]*mkdir .*"\$B"/ { print NR; exit }' "$SCRIPT")"
  test -n "$first_write" || fail 'could not locate backup directory creation'
  test "$lock" -lt "$quit" || fail "quit wait outside the lock"
  test "$lock" -lt "$first_write" || fail "the lock is taken after the first folder is made"
)

# A kept database copy that is empty, or holds no table, passes the integrity check and is still
# no way back.
t_b_kept_copy_empty_or_without_a_table_refuses_all() (
  local fault
  empty_copy() { : > "$BK/stable-$S3/work.db"; }
  copy_without_a_table() {
    rm "$BK/stable-$S3/work.db" && sqlite3 "$BK/stable-$S3/work.db" 'PRAGMA user_version = 1;' </dev/null
  }
  for fault in empty_copy copy_without_a_table; do
    setup
    pair "$S1" "$ID1"
    complete_backup "$S3" "$ID3"
    "$fault" || fail "$fault: the fixture failed"
    as_terminal
    answers yes
    run_clean 0
    want_rc "$RC" 9
    want_out "NOTHING REMOVED: the kept backup failed its check: stable-$S3: copy work.db"
    want_here "$BK/stable-$S1"
    want_here "$BK/prev-$S1"
  done
)

# ---- C and D: answers ----

t_d_confirm_needs_a_terminal_and_exactly_yes() (
  setup
  answers yes
  guard
  confirm "q?" < "$CASE/answers" > "$OUT" && fail "yes from a file was accepted without a terminal"
  want_out "No terminal"
  as_terminal
  confirm "q?" < "$CASE/answers" > "$OUT" || fail "yes on a terminal was refused"
  local a
  for a in no "" YES " yes" "yes " y "yes yes"; do
    answers "$a"
    confirm "q?" < "$CASE/answers" > "$OUT" && fail "answer [$a] was accepted"
  done
  no_answers
  confirm "q?" < "$CASE/answers" > "$OUT" && fail "end of input was accepted"
  want_out "End of input"
)

t_d_non_terminal_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
  want_out "No terminal"
  want_out "Nothing removed."
)

t_d_no_empty_and_end_of_input_remove_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  as_terminal
  local a
  for a in no "" Yes; do
    answers "$a"
    run_clean 0
    want_rc "$RC" 0
    want_here "$BK/stable-$S1"
    want_here "$BK/prev-$S1"
    want_out "Nothing removed."
  done
  no_answers
  run_clean 0
  want_rc "$RC" 0
  want_here "$BK/stable-$S1"
  want_out "End of input"
  want_out "Nothing removed."
)

t_d_yes_removes_only_the_older_pair() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  mkdir "$BK/other"
  printf 'x\n' > "$BK/notes.txt"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  test "$(head -n 1 "$OUT")" = "Backups folder: $BK" || fail "first line is not the backups folder"
  want_out "Type yes to remove these 2 folders:"
  want_out "Removed: prev-$S1 stable-$S1"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S3"
  want_here "$BK/other"
  want_here "$BK/notes.txt"
)

t_c_unmarked_not_offered_without_the_flag() (
  setup
  unmarked "$S1"
  complete_backup "$S3" "$ID3"
  as_terminal
  answers yes yes
  run_clean 0
  want_rc "$RC" 0
  want_out "unmarked; origin unproven; left alone"
  want_no_out "unmarked folders:"
  want_out "Nothing to remove."
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

t_c_unmarked_needs_its_own_yes() (
  setup
  unmarked "$S1"
  pair "$S2" "$ID2"
  complete_backup "$S3" "$ID3"
  as_terminal
  answers no yes
  run_clean 1
  want_rc "$RC" 0
  want_out "This script cannot prove it made these folders"
  want_out "Type yes to remove these 2 unmarked folders:"
  want_here "$BK/stable-$S2"
  want_here "$BK/prev-$S2"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
)

t_c_first_yes_does_not_cover_unmarked() (
  setup
  unmarked "$S1"
  pair "$S2" "$ID2"
  complete_backup "$S3" "$ID3"
  as_terminal
  answers yes no
  run_clean 1
  want_rc "$RC" 0
  want_gone "$BK/stable-$S2"
  want_gone "$BK/prev-$S2"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

t_c_invalid_marker_never_enters_unmarked() (
  setup
  mkdir "$BK/stable-$S1" "$BK/prev-$S1"
  printf 'garbage\n' > "$BK/stable-$S1/$MARKER_NAME"
  printf 'half written\n' > "$BK/prev-$S1/$MARKER_NAME.tmp"
  complete_backup "$S3" "$ID3"
  as_terminal
  answers yes yes
  run_clean 1
  want_rc "$RC" 0
  want_out "marker invalid, left alone"
  want_no_out "unmarked folders:"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

t_c_newer_and_not_mine_never_offered() (
  setup
  complete_backup "$S2" "$ID2"
  unmarked "$S3"
  mkdir "$BK/other" "$CASE/target"
  ln -s "$CASE/target" "$BK/stable-$S1"
  printf 'x\n' > "$BK/prev-$S0"
  as_terminal
  answers yes yes
  run_clean 1
  want_rc "$RC" 0
  want_out "unmarked, not older than the kept backup, left alone"
  want_out "not mine, left alone"
  want_out "Nothing to remove."
  want_here "$BK/stable-$S3"
  want_here "$BK/other"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S0"
)

t_f_flags_are_checked() (
  setup
  guard
  (main --offer-unmarked) > "$OUT" 2>&1
  want_rc "$?" 64
  (main --bogus) > "$OUT" 2>&1
  want_rc "$?" 64
  (main --clean-only extra) > "$OUT" 2>&1
  want_rc "$?" 64
  (main --clean-only --bogus) > "$OUT" 2>&1
  want_rc "$?" 64
  (main one two) > "$OUT" 2>&1
  want_rc "$?" 64
  want_gone "$BK/$LOCK_NAME"
)

t_f_clean_only_does_no_install_step() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  mkdir "$CASE/bin"
  local t n
  for t in open ditto rsync uuidgen ps sleep; do
    printf '#!/bin/sh\necho "%s $*" >> "%s/calls"\nexit 0\n' "$t" "$CASE" > "$CASE/bin/$t"
    chmod +x "$CASE/bin/$t"
  done
  as_terminal
  answers no
  guard
  (PATH="$CASE/bin:$PATH"; main --clean-only --offer-unmarked) < "$CASE/answers" > "$OUT" 2>&1
  want_rc "$?" 0
  ! present "$CASE/calls" || fail "install tools were called"
  n="$(find "$BK" -mindepth 1 -maxdepth 1 | wc -l)"
  test "${n//[!0-9]/}" = 3 || fail "the backups folder holds $n entries, wanted 3"
  want_here "$BK/stable-$S1"
)

# ---- D: the list binds the exact objects ----

t_d_candidate_swapped_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  swap_it() { mv "$BK/prev-$S1" "$CASE/moved" && cp -Rp "$CASE/moved" "$BK/prev-$S1"; }
  yes_after swap_it
  run_clean 0
  want_rc "$RC" 9
  want_out "prev-$S1 was swapped for another folder"
  want_out "NOTHING REMOVED"
  want_here "$BK/prev-$S1"
  want_here "$BK/stable-$S1"
  want_here "$CASE/moved"
)

t_d_file_added_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  add_file() { printf 'new\n' > "$BK/stable-$S1/new.txt"; }
  yes_after add_file
  run_clean 0
  want_rc "$RC" 9
  want_out "stable-$S1 changed inside"
  want_here "$BK/prev-$S1"
  want_here "$BK/stable-$S1/new.txt"
)

# A change that keeps every size and the count of entries is still seen: the entry's own times.
t_d_same_size_change_before_yes_removes_nothing() (
  local change
  rewrite_same_size() { printf 'OLD PROGRAM\n' > "$BK/prev-$S1/hylla"; }
  change_mode() { chmod 700 "$BK/prev-$S1/hylla"; }
  replace_same_size() {
    printf 'old program\n' > "$CASE/new" && chmod 755 "$CASE/new" && mv -f "$CASE/new" "$BK/prev-$S1/hylla"
  }
  for change in rewrite_same_size change_mode replace_same_size; do
    setup
    pair "$S1" "$ID1"
    complete_backup "$S3" "$ID3"
    yes_after "$change"
    run_clean 0
    want_rc "$RC" 9
    want_out "prev-$S1 changed inside"
    want_out "NOTHING REMOVED"
    want_here "$BK/prev-$S1"
    want_here "$BK/stable-$S1"
  done
)

t_d_marker_changed_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  remark() {
    rm "$BK/stable-$S1/$MARKER_NAME" "$BK/stable-$S1/$COMPLETE_NAME"
    marker_write "$BK/stable-$S1" backup "$S1" "$ID9" "prev-$S1" "$ALL_COPIES"
    publish_complete "$BK/stable-$S1" "$ID9"
  }
  yes_after remark
  run_clean 0
  want_rc "$RC" 9
  want_out "stable-$S1: its marker changed"
  want_here "$BK/prev-$S1"
  want_here "$BK/stable-$S1"
)

t_d_kept_backup_changed_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  break_kept() { rm "$BK/stable-$S3/hylla.db"; }
  yes_after break_kept
  run_clean 0
  want_rc "$RC" 9
  want_out "the kept backup"
  want_here "$BK/prev-$S1"
  want_here "$BK/stable-$S1"
)

# A change inside the kept backup that still passes every check of it is seen too.
t_d_kept_backup_changed_inside_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  add_to_backup() { printf 'new\n' > "$BK/stable-$S3/new.txt"; }
  yes_after add_to_backup
  run_clean 0
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept backup changed since the list"
  want_here "$BK/prev-$S1"
  want_here "$BK/stable-$S1"
)

# A name with a newline would break the walk's lines apart: such a folder is never offered.
t_d_a_name_with_a_newline_is_left_alone() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  : > "$BK/prev-$S1/"$'two\nlines'
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "mine, older; cannot be read, left alone"
  want_out "Type yes to remove these 1 folders:"
  want_here "$BK/prev-$S1"
  want_gone "$BK/stable-$S1"
)

t_d_backups_folder_replaced_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  replace() { mv "$BK" "$CASE/old" && cp -Rp "$CASE/old" "$BK"; }
  yes_after replace
  run_clean 0
  want_rc "$RC" 9
  want_out "the backups folder was replaced"
  want_here "$BK/prev-$S1"
  want_here "$CASE/old/prev-$S1"
)

t_d_nested_link_is_not_followed() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  mkdir "$CASE/outside"
  printf 'keep\n' > "$CASE/outside/keep.txt"
  ln -s "$CASE/outside" "$BK/prev-$S1/out"
  ln -s "$CASE/outside/keep.txt" "$BK/stable-$S1/keep-link"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_gone "$BK/prev-$S1"
  want_gone "$BK/stable-$S1"
  want_here "$CASE/outside/keep.txt"
)

# A real nested mount is not made here (that needs a mounted volume). The walk itself is checked
# on a plain folder (no foreign entries), and the decision is checked by a walk that reports one.
t_d_mount_is_left_alone() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  # shellcheck disable=SC2218
  walk_stat "$BK/prev-$S1" || fail "walk failed"
  test "$W_FOREIGN" = 0 || fail "a plain folder reported a mount"
  test "$W_COUNT" -ge 5 || fail "walk counted $W_COUNT entries"
  walk_stat() {
    # shellcheck disable=SC2034
    W_COUNT=1 W_BYTES=1 W_FP=stand-in W_FOREIGN=0
    case "$1" in */prev-"$S1") W_FOREIGN=1 ;; esac
    return 0
  }
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "holds a mount, left alone"
  want_out "Type yes to remove these 1 folders:"
  want_here "$BK/prev-$S1"
  want_gone "$BK/stable-$S1"
)

# ---- E: lock and partial failure ----

t_e_partial_removal_reports_exactly() (
  setup
  pair "$S1" "$ID1"
  pair "$S2" "$ID2"
  complete_backup "$S3" "$ID3"
  mkdir "$BK/prev-$S2/sub"
  printf 'stuck\n' > "$BK/prev-$S2/sub/f"
  chmod 500 "$BK/prev-$S2/sub"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 8
  want_out "REMOVAL STOPPED at: prev-$S2"
  want_out "prev-$S2 (its removal failed; it may be partly removed)"
  want_out "Removed whole: prev-$S1"
  want_out "Not attempted: stable-$S1 stable-$S2"
  want_no_out "Nothing removed."
  want_gone "$BK/prev-$S1"
  want_here "$BK/prev-$S2/sub/f"
  want_here "$BK/stable-$S1"
  want_here "$BK/stable-$S2"
)

# When the very first removal fails, no folder was removed whole, and "Nothing removed." would
# still be false: part of that folder may be gone.
t_e_first_removal_failing_never_says_nothing_removed() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  mkdir "$BK/prev-$S1/sub"
  printf 'stuck\n' > "$BK/prev-$S1/sub/f"
  chmod 500 "$BK/prev-$S1/sub"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 8
  want_out "REMOVAL STOPPED at: prev-$S1 (its removal failed; it may be partly removed)"
  want_out "Removed whole: none"
  want_out "Not attempted: stable-$S1"
  want_no_out "Nothing removed."
  want_here "$BK/prev-$S1/sub/f"
  want_here "$BK/stable-$S1"
)

t_e_lock_held_refuses() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  mkdir "$BK/$LOCK_NAME"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 7
  want_out "holds the lock"
  want_out "this run did not make it and will not clear it"
  want_out "rmdir "
  want_here "$BK/$LOCK_NAME"
  want_here "$BK/stable-$S1"
)

t_e_lock_is_released_after_a_run() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  as_terminal
  answers no
  run_clean 0
  want_rc "$RC" 0
  want_gone "$BK/$LOCK_NAME"
)

# ---- J: the text index's own check ----

# mkboard <path>: a made-up board in the old format, with three rows of text.
mkboard() {
  sqlite3 "$1" <<'SQL' >/dev/null
CREATE TABLE nodes (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    file_path TEXT,
    locator_json TEXT,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    enrichment_json TEXT,
    enrichment_status TEXT,
    review_due INTEGER,
    review_pass INTEGER,
    content TEXT,
    veracity REAL,
    embedding_rejected INTEGER NOT NULL DEFAULT 0,
    external_calls_json TEXT,
    split_label_json TEXT,
    structural_only INTEGER NOT NULL DEFAULT 0 CHECK (structural_only IN (0, 1)),
    uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
);
CREATE VIRTUAL TABLE IF NOT EXISTS nodes_fts USING fts5(
    node_id UNINDEXED,
    name,
    content,
    content='nodes',
    content_rowid='rowid'
);
CREATE TRIGGER IF NOT EXISTS nodes_fts_ai AFTER INSERT ON nodes BEGIN
    INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
END;
CREATE TRIGGER IF NOT EXISTS nodes_fts_ad AFTER DELETE ON nodes BEGIN
    INSERT INTO nodes_fts(nodes_fts, rowid, node_id, name, content) VALUES ('delete', old.rowid, old.node_id, old.name, old.content);
END;
CREATE TRIGGER nodes_fts_au AFTER UPDATE OF node_id, name, content ON nodes BEGIN
    INSERT INTO nodes_fts(nodes_fts, rowid, node_id, name, content) VALUES ('delete', old.rowid, old.node_id, old.name, old.content);
    INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
END;
INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, content)
VALUES ('board', 'a', 'main', 'n1', 'card', 'first card', 1, 'alpha beta gamma'),
       ('board', 'a', 'main', 'n2', 'card', 'second card', 1, 'delta epsilon'),
       ('board', 'a', 'main', 'n3', 'card', 'third card', 1, 'zeta eta theta');
SQL
}

# renumber <board>: every row gets a new number and the index keeps the old ones, which is the
# fault a copy that renumbers rows would make. The update trigger does not fire for rowid.
renumber() { sqlite3 "$1" 'UPDATE nodes SET rowid = rowid + 1000;' </dev/null; }

# Leave a committed change only in the WAL. The restored file alone must keep it,
# including its index entry, even after a new write and checkpoint on the source.
t_j_wal_snapshot_survives_later_writes() (
  setup
  local src="$CASE/live.db" dst="$CASE/copy.db" before
  mkboard "$src" || fail board
  python3 -I -c '
import os, sqlite3, sys
con = sqlite3.connect(sys.argv[1], isolation_level=None)
con.execute("PRAGMA journal_mode=WAL")
con.execute("UPDATE nodes SET content=? WHERE node_id=?", ("snapshot", "n2"))
os._exit(0)
' "$src" || fail writer
  test -s "$src-wal" || fail 'missing WAL'
  before=$(shasum -a 256 "$src" "$src-wal")
  backup_database "$src" "$dst" || fail snapshot
  test "$(shasum -a 256 "$src" "$src-wal")" = "$before" || fail 'live bytes changed'
  sqlite3 "$src" "UPDATE nodes SET content='later'; PRAGMA wal_checkpoint(TRUNCATE);" >/dev/null || fail write
  want_gone "$dst-wal"; want_gone "$dst-shm"
  text_index_check "$dst" || fail "index: $WHY"
  test "$TI" = checked || fail "not checked"
  test "$(sqlite3 -readonly "$dst" "SELECT node_id FROM nodes_fts WHERE nodes_fts MATCH 'snapshot';")" = n2 || fail 'lost the committed row'
)

# A clean close leaves WAL format in the header, but no frames to recover.
# A VACUUM would discard the free pages, so check both the path and the result.
t_j_clean_wal_snapshot_keeps_pages() (
  setup
  local src="$CASE/live.db" dst kind pages
  sqlite3 "$src" 'CREATE TABLE t(x); INSERT INTO t VALUES(1); CREATE TABLE extra(b); INSERT INTO extra VALUES(zeroblob(65536)); DROP TABLE extra; PRAGMA journal_mode=WAL;' >/dev/null || fail fixture
  want_gone "$src-shm"; want_gone "$src-wal"
  LOG="$CASE/copy.log"
  for kind in absent empty; do
    dst="$CASE/$kind.db"
    if test "$kind" = empty; then : > "$src-wal"; fi
    backup_database "$src" "$dst" || fail "$kind copy"
    pages=$(sqlite3 -readonly "$dst" 'PRAGMA freelist_count;')
    test "$pages" -gt 0 || fail "$kind WAL: the database was rebuilt"
    test "$(sqlite3 -readonly "$dst" 'SELECT x FROM t;')" = 1 || fail 'lost row'
  done
)

# The first WAL writer starts while the main file is being cloned. Its new
# shared memory invalidates the unlocked WAL view, even if cp succeeded.
t_j_first_writer_during_snapshot() (
  setup
  local src="$CASE/live.db" dst="$CASE/copy.db"
  sqlite3 "$src" 'CREATE TABLE t(x); INSERT INTO t VALUES(1); PRAGMA journal_mode=WAL;' >/dev/null || fail fixture
  want_gone "$src-shm"
  LOG="$CASE/copy.log"
  BACKUP_CP="$CASE/racing-cp"
  cat > "$BACKUP_CP" <<'COPY'
#!/bin/bash
/bin/cp "$@" || exit 1
sqlite3 "$2" 'INSERT INTO t VALUES(2);' >/dev/null || exit 1
# Without the main lock the last writer can checkpoint and remove the WAL.
test -s "$2-wal" && test -f "$2-shm"
COPY
  chmod 755 "$BACKUP_CP" || fail chmod
  backup_database "$src" "$dst" || fail copy
  grep -qF 'live.db: using read-only VACUUM INTO' "$LOG" || fail 'missed the first writer'
  test "$(sqlite3 -readonly "$dst" 'SELECT sum(x) FROM t;')" = 3 || fail 'lost first commit'
)

t_j_snapshot_main_mtime_changes_without_sidecars() (
  setup
  local src="$CASE/live.db" dst="$CASE/copy.db"
  mkdb "$src"
  LOG="$CASE/copy.log"
  BACKUP_CP="$CASE/racing-cp"
  cat > "$BACKUP_CP" <<'COPY'
#!/bin/bash
/bin/cp "$@" && touch -mt 200001010000 "$2"
COPY
  chmod 755 "$BACKUP_CP" || fail chmod
  backup_database "$src" "$dst" || fail copy
  grep -qF 'live.db: using read-only VACUUM INTO' "$LOG" || fail 'missed changed mtime'
  test "$(sqlite3 -readonly "$dst" 'SELECT x FROM t;')" = 1 || fail 'lost row'
)

t_j_snapshot_rollback_journal_uses_sqlite() (
  setup
  local src="$CASE/live.db" dst="$CASE/copy.db"
  mkdb "$src"
  : > "$src-journal"
  LOG="$CASE/copy.log"
  backup_database "$src" "$dst" || fail copy
  grep -qF 'live.db: using read-only VACUUM INTO' "$LOG" || fail 'ignored journal'
  test "$(sqlite3 -readonly "$dst" 'SELECT x FROM t;')" = 1 || fail 'lost row'
)

t_j_snapshot_wal_without_shm_never_copies_main_alone() (
  setup
  local src="$CASE/live.db" dst="$CASE/copy.db" rc=0
  sqlite3 "$src" 'CREATE TABLE t(x); PRAGMA journal_mode=WAL;' >/dev/null || fail fixture
  python3 -I -c '
import os, sqlite3, sys
con = sqlite3.connect(sys.argv[1], isolation_level=None)
con.execute("INSERT INTO t VALUES(1)")
os._exit(0)
' "$src" || fail writer
  test -s "$src-wal" || fail 'missing WAL'
  mv "$src-shm" "$CASE/unused-index" || fail 'missing index'
  LOG="$CASE/copy.log"
  backup_database "$src" "$dst" || rc=$?
  grep -qF 'live.db: using read-only VACUUM INTO' "$LOG" || fail 'cloned an orphan WAL'
  # Some read-only SQLite builds cannot reconstruct a missing index. A refusal
  # is safe; a successful snapshot must include the committed rows.
  if test "$rc" = 0; then
    test "$(sqlite3 -readonly "$dst" 'SELECT x FROM t;')" = 1 || fail 'lost row'
  else
    want_gone "$dst"
  fi
)

# A plain copy on a volume without clones must not rebuild the database or
# discard its free pages. Simulate a failed clone that left a partial file.
t_j_plain_snapshot_preserves_pages() (
  setup
  local src="$CASE/live.db" dst="$CASE/copy.db"
  mkdir "$CASE/bin" || fail mkdir
  # shellcheck disable=SC2016
  printf '%s\n' '#!/bin/bash' 'if test "$1" = -c; then printf partial > "$3"; exit 1; fi' \
    'exec /bin/cp "$@"' > "$CASE/bin/cp"
  chmod 755 "$CASE/bin/cp" || fail chmod
  mkdb "$src"
  sqlite3 "$src" 'CREATE TABLE extra(b); INSERT INTO extra VALUES (zeroblob(65536)); DROP TABLE extra;' || fail fixture
  BACKUP_CP="$CASE/bin/cp" backup_database "$src" "$dst" || fail copy
  cmp "$src" "$dst" || fail 'plain copy did not preserve database pages'
  sqlite3 "$src" 'UPDATE t SET x=2;' || fail write
  test "$(sqlite3 -readonly "$dst" 'SELECT x FROM t;')" = 1 || fail 'source write reached backup'
)

# seen <folder>: the copy's and its folder's inode, size and times, and the copy's bytes.
seen() {
  printf '%s %s %s\n' "$(stat -f '%i %z %Fm %Fc' "$1/copy.db")" "$(stat -f '%i %Fm %Fc' "$1")" \
    "$(shasum -a 256 < "$1/copy.db")"
}

t_j_sound_board_copy_passes_and_is_left_as_it_was() (
  setup
  local before after
  mkdir "$CASE/b" || fail "the fixture failed"
  if ! { mkboard "$CASE/live.db" && backup_database "$CASE/live.db" "$CASE/b/copy.db"; }; then
    fail "the fixture failed"
  fi
  before="$(seen "$CASE/b")"
  text_index_check "$CASE/b/copy.db" || fail "a sound copy fails the check ($?): $WHY"
  test "$TI" = checked || fail "a board copy was not checked: TI=$TI"
  after="$(seen "$CASE/b")"
  test "$before" = "$after" || fail "the check changed the copy or its folder: $before -> $after"
  want_gone "$CASE/b/copy.db-wal"
  want_gone "$CASE/b/copy.db-shm"
  want_gone "$CASE/b/copy.db-journal"
)

# The person's own sqlite3 start-up file must not reach the one writable open.
t_j_start_up_file_of_the_person_is_not_read() (
  setup
  local before after
  mkdir "$CASE/b" "$CASE/home" || fail "the fixture failed"
  if ! { mkboard "$CASE/live.db" && backup_database "$CASE/live.db" "$CASE/b/copy.db"; }; then
    fail "the fixture failed"
  fi
  printf '.headers on\nPRAGMA journal_mode=wal;\n' > "$CASE/home/.sqliterc"
  before="$(seen "$CASE/b")"
  export HOME="$CASE/home"
  text_index_check "$CASE/b/copy.db" || fail "with a start-up file the check fails ($?): $WHY"
  test "$TI" = checked || fail "TI=$TI"
  after="$(seen "$CASE/b")"
  test "$before" = "$after" || fail "the start-up file reached the copy: $before -> $after"
)

# A plain table that only has the index's name gets no row inserted and is not called checked.
t_j_plain_table_with_the_index_name_is_not_touched() (
  setup
  sqlite3 "$CASE/copy.db" 'CREATE TABLE nodes_fts(nodes_fts, rank);' </dev/null || fail "the fixture failed"
  text_index_check "$CASE/copy.db" || fail "exit $?: $WHY"
  test "$TI" = none || fail "TI=$TI, wanted none"
  test "$(sqlite3 -readonly "$CASE/copy.db" 'SELECT count(*) FROM nodes_fts;' </dev/null)" = 0 ||
    fail "a row was inserted into the plain table"
)

# The script's own before-and-after comparison: a stand-in gives two different hashes.
t_j_changed_bytes_are_a_broken_check() (
  setup
  local rc
  mkboard "$CASE/copy.db" || fail "the fixture failed"
  : > "$CASE/calls"
  shasum() {
    echo x >> "$CASE/calls"
    printf '%s  -\n' "$(wc -l < "$CASE/calls" | tr -d ' ')"
  }
  text_index_check "$CASE/copy.db"
  rc=$?
  test "$rc" = 2 || fail "exit $rc, wanted 2: $WHY"
  test "$WHY" = "the check changed the copy's bytes" || fail "reason: $WHY"
)

t_j_renumbered_rows_fail_the_check_and_only_that_check() (
  setup
  local rc
  # The copy is renumbered after it is made, and the plain integrity check does not see it.
  if ! { mkboard "$CASE/live.db" && backup_database "$CASE/live.db" "$CASE/copy.db" &&
    renumber "$CASE/copy.db"; }; then
    fail "the fixture failed"
  fi
  test "$(sqlite3 -readonly "$CASE/copy.db" 'PRAGMA integrity_check;' </dev/null)" = ok ||
    fail "the plain integrity check sees the fault, so this test shows nothing"
  text_index_check "$CASE/copy.db"
  rc=$?
  test "$rc" = 1 || fail "exit $rc, wanted 1 (a failed backup): $WHY"
  test "$WHY" = "its text index does not agree with its rows" || fail "reason: $WHY"
)

t_j_copy_without_the_index_is_not_checked() (
  setup
  mkdb "$CASE/plain.db"
  text_index_check "$CASE/plain.db" || fail "a database with no text index fails ($?): $WHY"
  test "$TI" = none || fail "TI=$TI, wanted none"
)

# A check that cannot run is a broken check, never a pass and never a bad backup.
t_j_check_that_cannot_run_is_a_broken_check() (
  setup
  local rc
  mkboard "$CASE/copy.db" || fail "the fixture failed"
  chmod 444 "$CASE/copy.db"
  text_index_check "$CASE/copy.db"
  rc=$?
  test "$rc" = 2 || fail "an unwritable copy: exit $rc, wanted 2: $WHY"
  case "$WHY" in "the check could not run"*) ;; *) fail "reason: $WHY" ;; esac
  printf 'not a database\n' > "$CASE/junk.db"
  text_index_check "$CASE/junk.db"
  rc=$?
  test "$rc" = 2 || fail "a file that is no database: exit $rc, wanted 2: $WHY"
  test "$WHY" = "its tables cannot be listed" || fail "a file that is no database: reason: $WHY"
)

# A copy with a file beside it is not opened for writing at all: sqlite3 could fold that file
# into the copy.
t_j_file_beside_the_copy_is_a_broken_check_and_the_copy_is_not_opened() (
  setup
  local rc side
  for side in wal shm journal; do
    rm -f "$CASE"/copy.db* "$CASE/opened"
    mkboard "$CASE/copy.db" || fail "the fixture failed"
    : > "$CASE/copy.db-$side"
    sqlite3() {
      case " $* " in *" -readonly "*) ;; *) echo opened >> "$CASE/opened" ;; esac
      command sqlite3 "$@"
    }
    text_index_check "$CASE/copy.db"
    rc=$?
    unset -f sqlite3
    test "$rc" = 2 || fail "$side: exit $rc, wanted 2: $WHY"
    test "$WHY" = "copy.db-$side sits beside the copy, so it is not opened for writing" ||
      fail "$side: reason: $WHY"
    want_gone "$CASE/opened"
  done
)

# A copy with a second name could be a live database under that other name: it is not opened
# for writing. Two made-up paths in the test's own folder.
t_j_copy_with_a_second_name_is_not_opened() (
  setup
  local rc
  mkboard "$CASE/copy.db" || fail "the fixture failed"
  ln "$CASE/copy.db" "$CASE/other-name.db" || fail "the fixture failed"
  sqlite3() {
    case " $* " in *" -readonly "*) ;; *) echo opened >> "$CASE/opened" ;; esac
    command sqlite3 "$@"
  }
  text_index_check "$CASE/copy.db"
  rc=$?
  test "$rc" = 2 || fail "exit $rc, wanted 2: $WHY"
  test "$WHY" = "it has 2 names (hard links), so it is not opened for writing" || fail "reason: $WHY"
  want_gone "$CASE/opened"
  if ! { rm "$CASE/copy.db" && ln -s "$CASE/other-name.db" "$CASE/copy.db"; }; then
    fail "the fixture failed"
  fi
  text_index_check "$CASE/copy.db"
  rc=$?
  unset -f sqlite3
  test "$rc" = 2 || fail "a link: exit $rc, wanted 2: $WHY"
  test "$WHY" = "it is a link or not a regular file, so it is not opened for writing" ||
    fail "a link: reason: $WHY"
  want_gone "$CASE/opened"
)

# A check that proved nothing must not let a removal through.
t_j_kept_backup_with_a_broken_check_refuses_all() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  board_as_work_db "$S3" || fail "the fixture failed"
  : > "$BK/stable-$S3/work.db-journal"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept backup failed its check: stable-$S3: copy work.db: the text index check is broken, which proves nothing about the copy: work.db-journal sits beside the copy"
  want_no_out "Type yes"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# board_as_work_db <stamp>: the kept backup's work.db becomes a made-up board.
board_as_work_db() {
  rm "$BK/stable-$1/work.db" && mkboard "$CASE/board.db" &&
    backup_database "$CASE/board.db" "$BK/stable-$1/work.db"
}

# The control: a kept backup whose board copy passes the check is still the same after the
# check ran twice (at the list and before the removal), so the older pair is removed.
t_j_kept_backup_with_a_sound_board_copy_still_removes_the_older_pair() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  board_as_work_db "$S3" || fail "the fixture failed"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "  text index checked in: work.db; no text index (nodes_fts) to check in: hylla.db settings.db audit.db"
  want_out "Removed: prev-$S1 stable-$S1"
  want_gone "$BK/stable-$S1"
  want_here "$BK/stable-$S3/work.db"
)

t_j_kept_backup_with_a_wrong_text_index_refuses_all() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  if ! { board_as_work_db "$S3" && renumber "$BK/stable-$S3/work.db"; }; then
    fail "the fixture failed"
  fi
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept backup failed its check: stable-$S3: copy work.db: its text index does not agree with its rows"
  want_no_out "Type yes"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# The index going wrong after the list is caught by the check before the first removal.
t_j_kept_board_copy_wrong_after_the_list_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  board_as_work_db "$S3" || fail "the fixture failed"
  go_wrong() { renumber "$BK/stable-$S3/work.db"; }
  yes_after go_wrong
  run_clean 0
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept backup: stable-$S3: copy work.db: its text index does not agree with its rows"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# This test runs no install step. It reads the script's text: the install's one call of the
# check stands after the line that makes the copy and before the line that publishes the backup
# as complete. What the install does with the answer is read by a person, not by a test.
t_j_install_checks_each_copy_before_the_backup_is_complete() (
  setup
  local calls call loop published
  # shellcheck disable=SC2016
  calls="$(grep -cF 'text_index_check "$B/$n"' "$SCRIPT")"
  test "$calls" = 1 || fail "the install calls the check $calls times"
  # shellcheck disable=SC2016
  call="$(grep -nF 'text_index_check "$B/$n"' "$SCRIPT" | cut -d: -f1)"
  # shellcheck disable=SC2016
  loop="$(grep -nF 'backup_database "$f" "$B/$n"' "$SCRIPT" | cut -d: -f1)"
  # shellcheck disable=SC2016
  published="$(grep -nF 'publish_complete "$B" "$INSTALL_ID"' "$SCRIPT" | cut -d: -f1)"
  test "$loop" -lt "$call" && test "$call" -lt "$published" ||
    fail "the check is not between the copy ($loop) and the completion ($published): $call"
)

# ---- H: the backups folder variable ----

t_h_relative_path_refused() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  cd "$CASE" || exit 99
  export HYLLA_STABLE_BACKUPS_DIR=backups
  run_clean 0
  want_rc "$RC" 2
  want_out "not an absolute path"
  want_gone "$BK/$LOCK_NAME"
)

t_h_missing_folder_refused() (
  setup
  export HYLLA_STABLE_BACKUPS_DIR="$CASE/missing"
  run_clean 0
  want_rc "$RC" 2
  want_gone "$CASE/missing"
)

t_h_link_refused() (
  setup
  pair "$S1" "$ID1"
  complete_backup "$S3" "$ID3"
  ln -s "$BK" "$CASE/link"
  export HYLLA_STABLE_BACKUPS_DIR="$CASE/link"
  run_clean 0
  want_rc "$RC" 2
  want_out "is a link, which this script does not follow; this run changed nothing"
  want_gone "$BK/$LOCK_NAME"
  # A trailing slash would make the link test follow the link.
  export HYLLA_STABLE_BACKUPS_DIR="$CASE/link/"
  run_clean 0
  want_rc "$RC" 2
  export HYLLA_STABLE_BACKUPS_DIR="$BK/../backups"
  run_clean 0
  want_rc "$RC" 2
  want_here "$BK/stable-$S1"
)

# ---- K: the install, against a made-up app ----

# install_fixture: a made-up installed app, program and data folder inside the test's own folder,
# a new app and program to install, and stand-ins for the running app, `open`, `sleep` and the
# signing check. The app counts as running while $CASE/running is there. Its databases are in WAL
# mode, as the app's are. The made-up app also stands in for what the live check reads: `open`
# binds a new control socket, as the app does once its databases are open; the process list shows
# it as pid 4242, started FIX_ETIME ago; the clock moves 10 s each time it is read; and lsof shows
# it running the program FIX_PROG (the installed app's, when empty) and holding the databases
# named in FIX_HELD.
install_fixture() {
  APP="$CASE/Hylla.app"; APP_BIN="$APP/Contents/MacOS/Hylla"; CLI="$CASE/hylla"
  DATA="$CASE/data"; new_app="$CASE/new.app"; new_cli="$CASE/new-hylla"; team=FIXTURE123
  mkdir -p "$DATA" "$APP/Contents/MacOS" "$new_app/Contents/MacOS" || fail mkdir
  printf 'old-app' > "$APP_BIN"; printf 'old-cli' > "$CLI"
  printf 'new-app' > "$new_app/Contents/MacOS/Hylla"; printf 'new-cli' > "$new_cli"
  chmod 755 "$APP_BIN" "$CLI" "$new_app/Contents/MacOS/Hylla" "$new_cli" || fail chmod
  printf 'new-daemon' > "$new_app/Contents/MacOS/hylla-sessions"
  cp "$HERE/../app/src-tauri/Info.plist" "$new_app/Contents/Info.plist" || fail capability
  cp "$new_app/Contents/Info.plist" "$APP/Contents/Info.plist" || fail capability
  for db in $DBS; do live_sqlite "$DATA/$db" 'PRAGMA journal_mode = WAL; CREATE TABLE t(x); INSERT INTO t VALUES (1);' || fail mkdb; done
  app_state() { test -f "$CASE/running"; }
  open() {
    test "$1" = -g && test "$2" = "$APP" || fail 'unexpected open'
    printf 'open\n' >> "$CASE/opened"; touch "$CASE/running"; fixture_socket
  }
  # Bound from inside the folder: a full path would pass the socket path limit.
  fixture_socket() {
    (cd -- "$DATA" && rm -f -- app-control.sock &&
      python3 -I -c 'import socket; socket.socket(socket.AF_UNIX).bind("app-control.sock")') || fail 'fixture socket'
  }
  FIX_ETIME=00:00
  FIX_HELD="$DBS"
  FIX_PROG=''
  app_proc_lines() {
    printf '1 9-00:00:00 /sbin/launchd\n'
    if test -f "$CASE/running"; then printf '4242 %s %s\n' "$FIX_ETIME" "$APP_BIN"; fi
  }
  app_proc_parents() {
    printf '1 0\n'
    if test -f "$CASE/running"; then printf '4242 1\n'; fi
  }
  printf '1000\n' > "$CASE/clock"
  clock_s() { local t; t=$(<"$CASE/clock"); printf '%s\n' "$((t + 10))" > "$CASE/clock"; printf '%s\n' "$t"; }
  lsof() {
    local db id
    test "$*" = "-n -P -a -p 4242 -FDi" && test -f "$CASE/running" || return 1
    printf 'p4242\nfcwd\nD0x1\ni2\n'
    id=$(stat -f '%d %i' -- "${FIX_PROG:-$APP_BIN}") || return 1
    printf 'ftxt\nD0x%x\ni%s\n' "${id% *}" "${id#* }"
    for db in $FIX_HELD; do
      id=$(stat -f '%d %i' -- "$DATA/$db") || continue
      printf 'f%s\nD0x%x\ni%s\n' 10 "${id% *}" "${id#* }"
    done
  }
  LIVE_SETTLE_LIMIT_S=10
  sleep() { command sleep 0.01; }
  # The app's own pid, read with `ps -p`: it runs while the made-up app runs; any other pid runs
  # no process, which `ps -p` says by ending 1 with nothing printed.
  app_pid_line() {
    printf '%s\n' "$1" >> "$CASE/pid-reads"
    if test "$1" = 4242 && test -f "$CASE/running"; then printf ' 4242 %s\n' "$APP_BIN"; else return 1; fi
  }
  touch "$CASE/running"
  WAIT_LIMIT_S=10
  HAND_QUIT_LIMIT_S=10
  export FIXTURE_SIGN_ROOT="$CASE" FIXTURE_SIGN_TEAM="$team"
  fixture_sign() ( . "$HERE/sign-stable.sh"; codesign() { bash "$HERE/tests/fixture-codesign" "$@"; }; sign_main "$@"; )
  verify_team() { fixture_sign --check "$@"; }
  rev=$(git -C "$HERE" rev-parse HEAD) || fail revision
}

# signed_release <build number>: signs the new parts and writes their receipt.
signed_release() {
  fixture_sign 'fixture signing identity' "$team" "$new_app" "$new_cli" || fail signing
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" "$1" > "$CASE/release.json" || fail producer
}

# stamp_is <stamp>: the stamp the next install gives its backup, so a test knows the folder's name
# and its place among the fixture's stamps.
stamp_is() {
  NEXT_STAMP="$1"
  date() { if test "${2:-}" = '+%Y%m%dT%H%M%SZ'; then printf '%s\n' "$NEXT_STAMP"; else command date "$@"; fi; }
}

# want_names <names>: exactly these prev-* and stable-* entries are in the backups folder.
want_names() {
  local p got=''
  for p in "$BK"/prev-* "$BK"/stable-*; do
    if present "$p"; then got="$got${p##*/} "; fi
  done
  test "${got% }" = "$1" || fail "the backups folder holds [${got% }], wanted [$1]"
}

# No stage folder of an install is left: the old app and program are held nowhere.
want_no_stage() {
  local p
  for p in "$CASE"/.hylla-update-* "$CASE"/.hylla-cli-update-* "$STATE"/.hylla-update-*; do
    want_gone "$p"
  done
}

# run_install: one install of the signed release, with no terminal. The made-up app quits when
# asked. Sets RC.
run_install() {
  guard
  RC=0
  (ask_app() { rm -- "$CASE/running"; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null > "$OUT" 2>&1 || RC=$?
}

fake_notice() {
  NOTICE="$CASE/notice"
  cat > "$NOTICE" <<'FAKE'
#!/bin/bash
root=${0%/*}
if { : <&9; } 2>/dev/null; then touch "$root/lock-leaked"; fi
printf '%s\n' "${!#}" >> "$root/notices"
FAKE
  chmod +x "$NOTICE"
}

t_k_update_notice_uses_measured_minutes() (
  setup
  fake_home
  install_fixture
  signed_release 12
  mkdir -p "$LOGS"
  printf '12:00:00Z STAGE SECONDS: plan=30 quit=10 backup=450 swap=20 live=600 closed=480 total=1110\n' > "$LOGS/$ID1.log"
  fake_notice
  run_install
  want_rc "$RC" 0
  grep -Fq 'Hylla is updating. It opens again by itself. Please do not open it. The last update took 8 minutes to reopen Hylla.' "$CASE/notices" || fail 'no measured warning'
  want_gone "$CASE/lock-leaked"
)

t_k_notice_unanswered_closes_when_back() (
  setup
  install_fixture
  signed_release 12
  fake_notice
  cat >> "$NOTICE" <<'FAKE'
case "${!#}" in
  'Hylla is updating.'*)
    exec /usr/bin/perl -e '$SIG{TERM}=sub { print "closed\n"; exit }; print "started\n"; sleep 20' >> "$root/notices" ;;
  'Hylla is back.'*)
    # Hold the result alert open until the live check has looked for the first alert.
    for ((i=0; i<200; i++)); do
      test -f "$root/looked" && break
      sleep 0.02
    done ;;
esac
FAKE
  # The shell that launched the warning is still alive when lsof runs.
  eval "$(declare -f lsof | sed '1s/lsof/fixture_lsof/')"
  lsof() {
    (want_stop_notice 'Hylla is back.' && want_stop_notice closed) >/dev/null && touch "$CASE/closed-before-live"
    touch "$CASE/looked"
    fixture_lsof "$@"
  }
  run_install
  want_rc "$RC" 0
  want_here "$CASE/closed-before-live"
  want_stop_notice closed
  want_gone "$CASE/lock-leaked"
)

t_k_notice_failure_does_not_stop_install() (
  setup
  install_fixture
  signed_release 12
  NOTICE=/usr/bin/false
  run_install
  want_rc "$RC" 0
  grep -Fq 'could not show the update notice' "$CASE/install.log" || fail 'notice failure not logged'
)

t_k_notice_when_back() (
  setup
  install_fixture
  signed_release 12
  fake_notice
  mkboard "$DATA/work.db" || fail 'board fixture'
  run_install
  want_rc "$RC" 0
  grep -Eq 'backup ok: work.db .*text index checked' "$CASE/install.log" || fail 'missing index check'
  grep -Fq 'Hylla is back' "$CASE/notices" || fail 'no return notice'
)

want_stop_notice() {
  local i
  for ((i=0; i<100; i++)); do
    grep -Fq "$1" "$CASE/notices" 2>/dev/null && return 0
    command sleep 0.01
  done
  fail "missing stop notice: $1"
}

t_k_notice_stop_does_not_claim_failed_reopen() (
  setup
  install_fixture
  signed_release 12
  fake_notice
  ditto() { return 1; }
  open() { return 1; }
  run_install
  want_rc "$RC" 8
  want_stop_notice 'The update stopped. Hylla could not be confirmed open.'
  ! grep -Fq 'open again as it was' "$CASE/notices" || fail 'claimed a reopen'
)

fake_integrity_check() {
  REAL_SQLITE=$(command -v sqlite3) || fail sqlite3
  export REAL_SQLITE FAKE_ROOT="$CASE" FAKE_MODE="$1"
  cat > "$CASE/sqlite3" <<'FAKE'
#!/bin/bash
if test "${!#}" = 'PRAGMA integrity_check;'; then
  touch "$FAKE_ROOT/running"
  if test "$FAKE_MODE" = instant; then exec "$REAL_SQLITE" "$@"; fi
  exec /usr/bin/perl -e 'sleep 6; open my $f, ">", "$ENV{FAKE_ROOT}/finished" or die; print "ok\n"'
fi
exec "$REAL_SQLITE" "$@"
FAKE
  chmod +x "$CASE/sqlite3"
  PATH="$CASE:$PATH"
}

t_k_notice_reopened_during_first_integrity_check() (
  setup
  install_fixture
  signed_release 12
  fake_notice
  stamp_is "$S1"
  fake_integrity_check instant
  run_install
  want_rc "$RC" 3
  want_old_parts_in_place
  want_here "$BK/stable-$S1/hylla.db"
  want_gone "$BK/stable-$S1/settings.db"
  want_gone "$BK/stable-$S1/$COMPLETE_NAME"
  local seen
  seen=$(awk '/ABORT: the app was opened again/{print $1}' "$CASE/install.log")
  test -n "$seen" || fail 'no observation time'
  want_stop_notice "The update did not go through; Hylla is open again as it was. Seen at $seen."
  grep -Fq "STOPPED: backup: hylla.db integrity check; seen at $seen" <<< "$(tail -1 "$CASE/install.log")" || fail 'last line lost the stage or observation time'
)

t_k_notice_interrupts_long_integrity_check() (
  setup
  install_fixture
  signed_release 12
  stamp_is "$S1"
  fake_integrity_check slow
  run_install
  want_rc "$RC" 3
  want_gone "$CASE/finished"
  want_here "$BK/stable-$S1/hylla.db"
  want_gone "$BK/stable-$S1/$COMPLETE_NAME"
  want_old_parts_in_place
)

# A child still alive after the installer exits could keep the lock. Look for
# TERM from inside the fake reopen, not after the shell has closed all its fds.
held_backup_command() (
  setup
  install_fixture
  signed_release 12
  stamp_is "$S1"
  REAL_SQLITE=$(command -v sqlite3) || fail sqlite3
  export REAL_SQLITE FAKE_ROOT="$CASE" FAKE_MODE="$1"
  case "$1" in
    vacuum) touch "$DATA/hylla.db-journal" ;;
    index) mkboard "$DATA/hylla.db" || fail board ;;
  esac
  cat > "$CASE/sqlite3" <<'FAKE'
#!/bin/bash
case "$FAKE_MODE:${0##*/}:${!#}" in
  vacuum:sqlite3:VACUUM*|index:sqlite3:INSERT*nodes_fts*|rsync:rsync:*)
    exec /usr/bin/perl -e '
      sub mark { open my $f, ">", "$ENV{FAKE_ROOT}/$_[0]" or die; }
      $SIG{TERM}=sub { mark("cancelled"); exit 1 };
      mark("running"); sleep 8; exit 1' ;;
  *) exec "$REAL_SQLITE" "$@" ;;
esac
FAKE
  chmod +x "$CASE/sqlite3"
  if test "$1" = rsync; then ln "$CASE/sqlite3" "$CASE/rsync"; fi
  PATH="$CASE:$PATH"
  open() {
    local i
    for ((i=0; i<150; i++)); do
      if test -f "$CASE/cancelled"; then touch "$CASE/stopped-before-exit"; return 0; fi
      command sleep 0.02
    done
    return 1
  }
  run_install
  want_here "$CASE/stopped-before-exit"
  want_rc "$RC" 3
  if grep -Eq 'CHECK BROKEN|BACKUP FAILED' "$CASE/install.log"; then fail 'interruption blamed on the backup'; fi
  want_gone "$BK/stable-$S1/$COMPLETE_NAME"
  want_old_parts_in_place
)

t_k_held_backup_vacuum() { held_backup_command vacuum; }
t_k_held_backup_rsync() { held_backup_command rsync; }
t_k_held_backup_index() { held_backup_command index; }

t_k_notice_unknown_during_read() (
  setup
  install_fixture
  signed_release 12
  fake_notice
  fake_integrity_check slow
  app_state() {
    if test -f "$CASE/running" && test -d "$BK/stable-$S1" && ! test -f "$CASE/opened"; then return 2; fi
    test -f "$CASE/running"
  }
  stamp_is "$S1"
  run_install
  want_rc "$RC" 3
  grep -Fq 'could not tell whether the app is open' "$CASE/install.log" || fail 'unknown reported as reopened'
  want_stop_notice 'could not tell whether the app is open'
  if grep -E 'app was opened again|Seen at|seen at' "$CASE/install.log" "$CASE/notices"; then fail 'false sighting'; fi
)

t_k_stage_seconds_end_the_log() (
  setup
  install_fixture
  signed_release 12
  stamp_is "$S1"
  guard
  # A last write on quit changes only work.db and its WAL.
  (ask_app() { live_sqlite "$DATA/work.db" 'INSERT INTO t VALUES (2);' && rm -- "$CASE/running"; }
   main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null > "$OUT" 2>&1 || fail install
  local last
  last=$(tail -n 1 "$CASE/install.log")
  grep -Eq 'STAGE SECONDS: plan=[0-9]+ quit=[0-9]+ backup=[0-9]+ swap=[0-9]+ live=[0-9]+ cleanup=[0-9]+ remove=[0-9]+ summary=[0-9]+ closed=[0-9]+ total=[0-9]+ ' <<< "$last" || fail "missing stage seconds: $last"
  grep -qF 'metadata-unchanged=3 hylla.db=same settings.db=same audit.db=same work.db=changed' <<< "$last" || fail "wrong quit snapshot: $last"
  grep -qF 'Nothing to remove. Skipped rechecking this install' "$CASE/install.log" || fail 'no skipped check line'
  grep -qF "Removed this install's backup: $BK/stable-$S1" "$CASE/install.log" || fail 'no own removal line'
  want_names ''
)

# After a passed install whose live databases pass their checks, the backups folder holds no
# folder of ours, and the old app and program are held nowhere. The older marked pair goes first,
# with no terminal, and this install's backup after it.
t_k_passed_install_leaves_no_backup_and_no_old_app() (
  setup
  install_fixture
  signed_release 12
  pair "$S0" "$ID9"
  stamp_is "$S1"
  run_install
  want_rc "$RC" 0
  test "$(<"$APP_BIN")" = "$(<"$new_app/Contents/MacOS/Hylla")" && test "$(<"$CLI")" = "$(<"$new_cli")" || fail 'parts not swapped'
  test -f "$CASE/running" || fail 'app not reopened'
  want_names ""
  want_no_stage
  local log
  log=$(grep -nE "LIVE CHECK PASSED|Removed: prev-$S0 stable-$S0|Removed this install's backup: $BK/stable-$S1" "$CASE/install.log" | cut -d: -f1 | tr '\n' ' ')
  # shellcheck disable=SC2086
  set -- $log
  test "$#" = 3 && test "$1" -lt "$2" && test "$2" -lt "$3" ||
    fail "the log does not say, in this order: the live check passed, the older pair, this install's backup"
  grep -qF "LIVE CHECK PASSED: hylla.db v0, settings.db v0, audit.db v0, work.db v0" "$CASE/install.log" ||
    fail "the log does not name each database the check passed"
  grep -qF "the live databases passed their checks and its own backup passed every check" "$CASE/install.log" ||
    fail "the clean-up does not say the live check passed before it"
  # The lines of the clean-up go to the log only.
  grep -qF "Backups folder:" "$OUT" && fail "the install printed its clean-up"
  grep -qF "LIVE CHECK" "$OUT" && fail "the install printed a passed check"
  want_no_out "HELD BACKUPS:"
  grep -qF "still run from the old bundle" "$CASE/install.log" && fail "the log counts programs of the old bundle when none run"
  :
)

# A whole install leaves an older folder with no marker and an older link where they are, and
# removes the marked pair beside them.
t_k_passed_install_leaves_an_unmarked_folder_and_a_link() (
  setup
  install_fixture
  signed_release 12
  local link_stamp=20251101T000000Z
  unmarked "$S0"
  pair "$S1" "$ID1"
  mkdir "$CASE/elsewhere" && touch "$CASE/elsewhere/kept" && ln -s "$CASE/elsewhere" "$BK/stable-$link_stamp" || fail fixture
  stamp_is "$S2"
  run_install
  want_rc "$RC" 0
  want_names "prev-$S0 stable-$link_stamp stable-$S0"
  test -L "$BK/stable-$link_stamp" || fail "the link was replaced"
  want_here "$CASE/elsewhere/kept"
  want_here "$BK/stable-$S0/hylla.db"
  want_here "$BK/prev-$S0/hylla"
  want_no_stage
  grep -qF "Removed: prev-$S1 stable-$S1" "$CASE/install.log" || fail "the log does not name what was removed"
)

# The app is opened again while the new parts are staged: nothing is swapped, the stage folders
# go, and no backup is removed.
t_k_app_opened_while_staging_swaps_nothing() (
  setup
  install_fixture
  signed_release 12
  pair "$S0" "$ID9"
  stamp_is "$S1"
  ditto() { command ditto "$@" && touch "$CASE/running"; }
  run_install
  want_rc "$RC" 3
  test "$(<"$APP_BIN")" = old-app && test "$(<"$CLI")" = old-cli || fail 'the old parts were moved'
  want_gone "$STATE/installed-release.json"
  want_gone "$STATE/.install-pending"; want_gone "$STATE/.install-reopen"
  want_no_stage
  want_names "prev-$S0 stable-$S0 stable-$S1"
  grep -qF "opened again while the new parts were staged" "$CASE/install.log" || fail "the log does not say why"
  want_opened_again "The old app runs again"
)

# want_opened_again <look>: the install stopped before the swap, called `open -g` on the old app
# once, and its log says so and, after a short wait, what it saw: <look>.
want_opened_again() {
  test "$(grep -c . "$CASE/opened" 2>/dev/null)" = 1 || fail "open was called $(grep -c . "$CASE/opened" 2>/dev/null || echo 0) times, wanted 1"
  grep -qF "Opened the old app again" "$CASE/install.log" || fail "the log does not say the old app was opened again"
  grep -qF "$1" "$CASE/install.log" || fail "the log does not say after the reopen: $1"
  want_old_parts_in_place
}
want_old_parts_in_place() {
  test "$(<"$APP_BIN")" = old-app && test "$(<"$CLI")" = old-cli || fail 'the old parts were moved'
  want_gone "$STATE/.install-pending"; want_gone "$STATE/.install-reopen"
  want_no_stage
}

# Every stop after the ask and before the swap opens the old app again: `open -g` changes nothing
# for an app that runs, and the board must never be left closed by an install that did nothing.
# After a short wait the log says whether the old app runs. A reopen that fails ends with 8 at
# every such stop. The wait for a quit the app accepted ends after WAIT_LIMIT_S; a hand quit gets
# HAND_QUIT_LIMIT_S. Each case names how the app behaves, the exit code and the line the log must
# hold; each runs with an `open` that works and with one that fails.
t_k_every_stop_before_the_swap_opens_the_old_app_again() (
  local name want line opens look
  for name in declined-and-never-quit accepted-but-state-unknown seen-again-after-the-quit \
    backups-folder-gone unusable-stamp backup-fails backup-not-marked-complete \
    opened-during-the-backup staging-fails opened-while-staging; do
    for opens in works fails; do
      (
        setup
        install_fixture
        signed_release 12
        stamp_is "$S1"
        WAIT_LIMIT_S=4 HAND_QUIT_LIMIT_S=8
        look="The old app runs again"
        ask() { rm -- "$CASE/running"; }
        case "$name" in
          declined-and-never-quit)
            ask() { return 1; }; want=3 line="GAVE UP after 8s" ;;
          accepted-but-state-unknown)
            app_state() { return 2; }; want=3 line="GAVE UP after 4s" look="The old app's state cannot be read" ;;
          seen-again-after-the-quit)
            # Quit on the first look after the ask, back on the next.
            app_state() {
              local n; n=$(($(cat "$CASE/looks" 2>/dev/null || echo 0) + 1)); printf '%s\n' "$n" > "$CASE/looks"
              if test "$n" = 3; then touch "$CASE/running"; fi
              test -f "$CASE/running"
            }
            want=3 line="ABORT: the app was seen again after the quit" ;;
          backups-folder-gone)
            ask() { rm -- "$CASE/running" && rmdir -- "$BK"; }; want=2 line="ABORT: the backups folder is missing or not a folder: $BK; nothing changed" ;;
          unusable-stamp) stamp_is ''; want=4 line="cannot make a backup stamp" ;;
          backup-fails)
            text_index_check() { WHY='stand-in: the index does not match its rows'; return 1; }
            want=4 line="BACKUP FAILED" ;;
          backup-not-marked-complete)
            publish_complete() { return 1; }; want=4 line="cannot mark the backup complete" ;;
          opened-during-the-backup)
            export FAKE_ROOT="$CASE"
            # Expand the arguments in the stand-in, not here.
            # shellcheck disable=SC2016
            printf '%s\n' '#!/bin/bash' '/usr/bin/rsync "$@" && touch "$FAKE_ROOT/running"' > "$CASE/rsync"
            chmod +x "$CASE/rsync"
            PATH="$CASE:$PATH"
            want=3 line="ABORT: the app was opened again during the backup" ;;
          staging-fails) ditto() { return 1; }; want=5 line="ABORT: cannot stage the new parts; nothing changed" ;;
          opened-while-staging)
            ditto() { command ditto "$@" && touch "$CASE/running"; }
            want=3 line="opened again while the new parts were staged" ;;
        esac
        if test "$opens" = fails; then
          open() { printf 'open\n' >> "$CASE/opened"; return 1; }
          want=8
        fi
        guard
        RC=0
        (ask_app() { ask; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null > "$OUT" 2>&1 || RC=$?
        test "$RC" = "$want" || fail "$name, open $opens: exit code $RC, wanted $want: $(<"$CASE/install.log")"
        grep -qF "$line" "$CASE/install.log" || fail "$name, open $opens: the log lacks: $line"
        ! grep -qF "old app reopened" "$CASE/install.log" || fail "$name, open $opens: the log says the old app was reopened before the reopen ran"
        if test "$opens" = works; then
          want_opened_again "$look"
        else
          test "$(grep -c . "$CASE/opened" 2>/dev/null)" = 1 || fail "$name: open was not called once"
          grep -qF "COULD NOT open the old app again" "$CASE/install.log" || fail "$name: the log does not say the reopen failed"
          want_old_parts_in_place
        fi
      ) || fail "$name, open $opens"
    done
  done
)

# The old app is opened again after a stop before the swap but does not come up: the log says it
# is not seen running, and the stop keeps its own exit code.
t_k_reopen_that_does_not_bring_the_app_up_is_said() (
  setup
  install_fixture
  signed_release 12
  stamp_is "$S1"
  text_index_check() { WHY='stand-in: the index does not match its rows'; return 1; }
  open() { printf 'open\n' >> "$CASE/opened"; }
  run_install
  want_rc "$RC" 4
  grep -qF "Opened the old app again" "$CASE/install.log" || fail "the log does not say the old app was opened again"
  grep -qF "The old app is not seen running" "$CASE/install.log" || fail "the log does not say the old app is not seen: $(<"$CASE/install.log")"
  want_old_parts_in_place
)

# The wait for a quit the app accepted is ten minutes. The ask itself, while the person saves,
# and the wait for a hand quit keep the long limit.
t_k_wait_limits() (
  setup
  test "$WAIT_LIMIT_S" = 600 || fail "WAIT_LIMIT_S is $WAIT_LIMIT_S, wanted 600"
  test "${HAND_QUIT_LIMIT_S:-}" = 14400 || fail "HAND_QUIT_LIMIT_S is ${HAND_QUIT_LIMIT_S:-unset}, wanted 14400"
  test "${ASK_LIMIT_S:-}" = 14400 || fail "ASK_LIMIT_S is ${ASK_LIMIT_S:-unset}, wanted 14400"
)

# Launch Services may drop the app a moment before its process ends, while it still closes its
# databases. So the quit is seen only when the app is not listed and the pid it had when it was
# asked no longer runs the app's file. That pid is read with `ps -p`, which ends 1 with nothing
# printed when no process has it; any other failed read is an unknown state and reads as
# "running". Each case names what `ps -p 4242` prints and how it ends, read by read once the app
# is no longer listed, and the exit code and the line the log must hold. At the give-up the old app
# is not opened again while only its old pid holds the wait, running or unknown: that process may
# still close its databases, and a second app must not start on them.
t_k_quit_is_seen_only_when_the_app_pid_is_gone() (
  local name want line
  for name in pid-gone-after-two-reads pid-never-goes pid-read-fails pid-taken-by-another-program; do
    (
      setup
      install_fixture
      signed_release 12
      stamp_is "$S1"
      app_pid_line() {
        local n
        n=$(($(cat "$CASE/pid-looks" 2>/dev/null || echo 0) + 1)); printf '%s\n' "$n" > "$CASE/pid-looks"
        printf '%s\n' "$1" >> "$CASE/pid-reads"
        case "$name" in
          pid-gone-after-two-reads) if test "$n" -le 2; then printf ' 4242 %s\n' "$APP_BIN"; else return 1; fi ;;
          pid-never-goes) printf ' 4242 %s\n' "$APP_BIN" ;;
          pid-read-fails) printf 'ps: cannot read the process table\n'; return 1 ;;
          pid-taken-by-another-program) printf ' 4242 /usr/bin/other\n' ;;
        esac
      }
      case "$name" in
        pid-gone-after-two-reads) want=0 line="APP QUIT seen after 4s" ;;
        pid-never-goes) want=3 line="GAVE UP after 10s" ;;
        pid-read-fails) want=3 line="GAVE UP after 10s" ;;
        pid-taken-by-another-program) want=0 line="APP QUIT seen after 0s" ;;
      esac
      run_install
      test "$RC" = "$want" || fail "$name: exit code $RC, wanted $want: $(<"$CASE/install.log")"
      grep -qF "$line" "$CASE/install.log" || fail "$name: the log lacks: $line: $(<"$CASE/install.log")"
      test "$(sort -u "$CASE/pid-reads" 2>/dev/null)" = 4242 || fail "$name: ps -p read [$(tr '\n' ' ' < "$CASE/pid-reads" 2>/dev/null)], wanted only the app's pid 4242"
      if test "$want" = 3; then
        test "$(<"$APP_BIN")" = old-app || fail "$name: the old app was moved"
        test "$(grep -c . "$CASE/opened" 2>/dev/null || echo 0)" = 0 || fail "$name: the old app was opened again while its old process may still run"
        grep -qF "the old app's process may still run; it is not opened again" "$CASE/install.log" || fail "$name: the log does not say why the old app is not opened again: $(<"$CASE/install.log")"
      fi
    ) || fail "$name"
  done
)

# The app's own pids are read before the ask, so that its quit is seen only when they no longer
# run. A process list that cannot be read is read once more; when it still fails, the install stops
# before the ask with 2 and a log line: without those pids the pid guard would be off.
t_k_unreadable_process_list_stops_before_the_ask() (
  setup
  install_fixture
  signed_release 12
  stamp_is "$S1"
  app_lines() { printf 'read\n' >> "$CASE/list-reads"; return 1; }
  guard
  RC=0
  (ask_app() { touch "$CASE/asked"; rm -- "$CASE/running"; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null > "$OUT" 2>&1 || RC=$?
  want_rc "$RC" 2
  grep -qF "ABORT: the process list cannot be read, so the app's quit could not be seen; nothing done" "$CASE/install.log" || fail "the log does not say why: $(<"$CASE/install.log")"
  test "$(grep -c . "$CASE/list-reads" 2>/dev/null || echo 0)" = 2 || fail "the process list was read $(grep -c . "$CASE/list-reads" 2>/dev/null || echo 0) times, wanted 2"
  want_gone "$CASE/asked"
  test -f "$CASE/running" || fail 'the app was asked to quit'
  test "$(grep -c . "$CASE/opened" 2>/dev/null || echo 0)" = 0 || fail 'open was called'
  want_old_parts_in_place
)

# Once the quit is seen, the pids the app had are no longer its own: another process of the app's
# file may take one of them, as a board server started through the `hylla` link does. The
# "opened again" checks after the quit look only at the app itself.
t_k_a_reused_pid_after_the_quit_is_not_the_app() (
  setup
  install_fixture
  signed_release 12
  stamp_is "$S1"
  app_pid_line() {
    if test -f "$CASE/running" || grep -qF "APP QUIT seen" "$CASE/install.log" 2>/dev/null; then
      printf ' %s %s\n' "$1" "$APP_BIN"
    else
      return 1
    fi
  }
  run_install
  want_rc "$RC" 0
  ! grep -qF "ABORT: the app was opened again" "$CASE/install.log" || fail "a reused pid was taken for the app: $(<"$CASE/install.log")"
  test "$(<"$APP_BIN")" = "$(<"$new_app/Contents/MacOS/Hylla")" || fail 'the new app was not swapped in'
)

# No usable stamp for the backup folder: the install stops before it makes one, with the old app
# reopened.
t_k_unusable_stamp_stops_before_the_backup() (
  setup
  install_fixture
  signed_release 12
  pair "$S0" "$ID9"
  stamp_is ''
  run_install
  want_rc "$RC" 4
  test "$(<"$APP_BIN")" = old-app && test "$(<"$CLI")" = old-cli || fail 'the old parts were moved'
  test -f "$CASE/running" || fail 'old app not reopened'
  want_gone "$BK/stable-"
  want_names "prev-$S0 stable-$S0"
  want_no_stage
)

# A database copy fails its check while the backup is made: exit 4, nothing swapped, the old app
# reopened, and no folder removed. The unfinished backup stays, without a completion file.
t_k_backup_failing_its_check_at_install_time_swaps_and_removes_nothing() (
  setup
  install_fixture
  signed_release 12
  pair "$S0" "$ID9"
  stamp_is "$S1"
  text_index_check() { WHY='stand-in: the index does not match its rows'; return 1; }
  run_install
  want_rc "$RC" 4
  test "$(<"$APP_BIN")" = old-app && test "$(<"$CLI")" = old-cli || fail 'the old parts were moved'
  test -f "$CASE/running" || fail 'old app not reopened'
  want_names "prev-$S0 stable-$S0 stable-$S1"
  want_gone "$BK/stable-$S1/$COMPLETE_NAME"
  want_no_stage
  grep -qF "BACKUP FAILED" "$CASE/install.log" || fail "the log does not say the backup failed"
)

# The install's own backup fails its check when the clean-up reads it again, after the live check
# passed: the install still ends 0, the log says the clean-up stopped, and nothing is removed.
t_k_clean_up_that_stops_leaves_the_install_done() (
  setup
  install_fixture
  signed_release 12
  pair "$S0" "$ID9"
  stamp_is "$S1"
  eval "$(declare -f live_checks_all | sed '1s/live_checks_all/real_checks/')"
  live_checks_all() { real_checks || return $?; printf 'this is not a database\n' > "$BK/stable-$S1/work.db"; }
  run_install
  want_rc "$RC" 0
  test "$(<"$APP_BIN")" = "$(<"$new_app/Contents/MacOS/Hylla")" || fail 'parts not swapped'
  want_no_stage
  want_names "prev-$S0 stable-$S0 stable-$S1"
  grep -qF "LIVE CHECK PASSED" "$CASE/install.log" || fail "the live check did not run first"
  grep -qF "CLEAN-UP STOPPED (code 9)" "$CASE/install.log" || fail "the log does not say the clean-up stopped"
  grep -qF "NOTHING REMOVED: the kept backup failed its check" "$CASE/install.log" || fail "the log does not say why"
  grep -qF "CLEAN-UP STOPPED (code 9)" "$OUT" || fail "the terminal does not say the clean-up stopped"
  grep -qF "Removed this install's backup" "$CASE/install.log" && fail "this install's backup was removed"
  :
)

# A swap that fails part way puts the old app and program back and removes nothing: the older
# pair and this install's own backup both stay, and no old-app folder is made.
t_k_failed_swap_restores_the_old_parts_and_removes_nothing() (
  setup
  install_fixture
  signed_release 12
  pair "$S0" "$ID9"
  stamp_is "$S1"
  eval "$(declare -f publish_component | sed '1s/publish_component/real_publish/')"
  publish_component() { if test "$1" = "$TX_RECORD"; then return 1; fi; real_publish "$@"; }
  run_install
  want_rc "$RC" 6
  test "$(<"$APP_BIN")" = old-app && test "$(<"$CLI")" = old-cli || fail 'the old parts are not back'
  want_gone "$STATE/installed-release.json"
  test -f "$CASE/running" || fail 'old app not reopened'
  want_names "prev-$S0 stable-$S0 stable-$S1"
  want_here "$BK/stable-$S0/work.db"
  want_here "$BK/prev-$S0/hylla"
  grep -qF "LIVE CHECK" "$CASE/install.log" "$OUT" && fail "a live check ran after a failed swap"
  :
)

# The new app is not seen running: the old app and program stay held in the stage folders, the
# log names both, and no backup is removed. --recover then sees the app and removes the held
# parts; it removes no backup either.
t_k_app_not_seen_running_holds_the_old_parts_and_removes_nothing() (
  setup
  install_fixture
  signed_release 12
  pair "$S0" "$ID9"
  stamp_is "$S1"
  eval "$(declare -f open | sed '1s/open/real_open/')"
  OPEN_FAILS=1
  open() { if test "$OPEN_FAILS" = 1; then return 1; fi; real_open "$@"; }
  fake_notice
  run_install
  want_rc "$RC" 8
  want_stop_notice 'The update is installed, but Hylla could not be opened.'
  want_keeper_off_last 'reopen did not finish'
  local recovery_rc=0
  (main --recover) > "$OUT" 2>&1 || recovery_rc=$?
  want_rc "$recovery_rc" 8
  want_keeper_off_last 'recovery did not finish'
  local app_old=("$CASE"/.hylla-update-*/old) cli_old=("$CASE"/.hylla-cli-update-*/old)
  test "$(<"${app_old[0]}/Contents/MacOS/Hylla")" = old-app || fail 'the old app is not held'
  test "$(<"${cli_old[0]}")" = old-cli || fail 'the old program is not held'
  grep -qF "${app_old[0]}" "$CASE/install.log" && grep -qF "${cli_old[0]}" "$CASE/install.log" ||
    fail 'the log does not name where the old parts are held'
  want_names "prev-$S0 stable-$S0 stable-$S1"
  OPEN_FAILS=0
  (main --recover) </dev/null > "$OUT" 2>&1 || fail 'recovery'
  want_no_stage
  want_names "prev-$S0 stable-$S0 stable-$S1"
)

# ---- L: the live check of the databases the new app opened ----

# live_fault <function>: the install runs as usual, and the function changes the live data or the
# made-up app just after the new app is seen running, before the live check.
live_fault() {
  LIVE_FAULT="$1"
  eval "$(declare -f finish_reopen | sed '1s/finish_reopen/real_finish/')"
  finish_reopen() { real_finish || return $?; "$LIVE_FAULT"; }
}

# live_install: one install with the older pair $S0 beside it, after the test's own stand-ins.
live_install() {
  pair "$S0" "$ID9"
  stamp_is "$S1"
  run_install
}

# want_live_kept <database> <check>: the swap passed and the install ended 0; one line in the log
# and one on the terminal name the database, the check and the kept folder; this install's backup
# and the older pair are all still there; nothing was removed.
want_live_kept() {
  local line="LIVE CHECK FAILED: $1: $2: "
  want_rc "$RC" 0
  test "$(<"$APP_BIN")" = "$(<"$new_app/Contents/MacOS/Hylla")" || fail 'parts not swapped'
  want_no_stage
  want_names "prev-$S0 stable-$S0 stable-$S1"
  want_state "stable-$S1" own
  test "$C_COMPLETE" = 1 || fail "this install's backup is not complete"
  grep -qF -- "$line" "$CASE/install.log" || fail "the log lacks: $line ($(grep -F 'LIVE CHECK' "$CASE/install.log"))"
  test "$(grep -c 'LIVE CHECK' "$OUT")" = 1 || fail "the terminal does not hold exactly one LIVE CHECK line"
  grep -F -- "$line" "$OUT" | grep -qF ". The backup is kept: $BK/stable-$S1" ||
    fail "the terminal line lacks the database, the check or the kept folder"
  grep -qF 'Removed' "$CASE/install.log" && fail 'something was removed'
  :
}

# want_no_held: this install's backup holds no held file, under either name, and the terminal says
# no backup is held.
want_no_held() {
  want_gone "$BK/stable-$S1/$HELD_NAME"
  want_gone "$BK/stable-$S1/$HELD_NAME.tmp"
  want_no_out "BACKUP HELD:"
  want_no_out "HELD BACKUPS:"
}

# An index that no longer agrees with its table.
t_k_live_integrity_fail_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  bad_index() {
    local f="$DATA/work.db" a b
    live_sqlite "$f" 'CREATE TABLE u(y); INSERT INTO u VALUES (5), (6); CREATE INDEX ti ON t(x); CREATE INDEX ui ON u(y);' || fail fault
    a=$(sqlite3 -readonly "$f" "SELECT rootpage FROM sqlite_master WHERE name = 'ti';" </dev/null)
    b=$(sqlite3 -readonly "$f" "SELECT rootpage FROM sqlite_master WHERE name = 'ui';" </dev/null)
    live_sqlite "$f" "PRAGMA writable_schema = ON; UPDATE sqlite_master SET rootpage = CASE name WHEN 'ti' THEN $b ELSE $a END WHERE name IN ('ti', 'ui');" || fail fault
  }
  live_fault bad_index
  live_install
  want_live_kept work.db integrity
)

t_k_live_foreign_key_fail_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  orphan() {
    live_sqlite "$DATA/work.db" 'CREATE TABLE p(id INTEGER PRIMARY KEY); CREATE TABLE c(pid INTEGER REFERENCES p(id)); INSERT INTO c VALUES (7);' || fail fault
  }
  live_fault orphan
  live_install
  want_live_kept work.db "foreign keys"
  grep -qF "1 rows break a foreign key; 1 of them are not in the backup copy" "$OUT" ||
    fail 'the line does not say how many rows, and how many are new'
  want_here "$BK/stable-$S1/$HELD_NAME"
  want_out "BACKUP HELD: $BK/stable-$S1 (work.db: foreign keys: 1 rows break a foreign key; 1 of them"
  want_no_out "BACKUP NOT HELD"
)

# An orphan row that was there before the backup is in the copy too: an old fault, not damage
# done since, so the check fails, keeps the backup and holds nothing.
t_k_live_old_orphan_row_keeps_the_backup_unheld() (
  setup
  install_fixture
  signed_release 12
  live_sqlite "$DATA/work.db" 'CREATE TABLE p(id INTEGER PRIMARY KEY); CREATE TABLE c(pid INTEGER REFERENCES p(id)); INSERT INTO c VALUES (7);' || fail fixture
  live_install
  want_live_kept work.db "foreign keys"
  want_out "1 rows break a foreign key; the backup copy has the same rows"
  want_no_held
  want_out "BACKUP NOT HELD: the check could not judge the data, so the next passed install removes this backup: $BK/stable-$S1"
)

# Only a foreign key row that the backup copy does not report proves damage, row for row (table,
# rowid, parent table, key): the same number of rows, but another row, proves it too.
t_live_foreign_key_rows_prove_damage_only_when_new() (
  setup
  local d="$CASE/live" c="$CASE/copy" fk='CREATE TABLE p(id INTEGER PRIMARY KEY); CREATE TABLE c(pid INTEGER REFERENCES p(id));'
  mkdir "$d" "$c" || fail mkdir
  wal_db "$c/s.db" "$fk INSERT INTO c VALUES (7);"
  live_unit
  live_case() {
    rm -f -- "$d"/s.db*
    wal_db "$d/s.db" "$1"
    LF_DAMAGE='' LF_DB=s.db
    live_check_db s.db "$d/s.db" "$c/s.db" && fail "passed: $1"
    test "$LF_CHECK" = "foreign keys" || fail "wrong check: $LF_CHECK: $LF_WHY"
  }
  live_case "$fk INSERT INTO c VALUES (7);"
  test "$LF_WHY" = "1 rows break a foreign key; the backup copy has the same rows" || fail "wrong reason: $LF_WHY"
  test -z "$LF_DAMAGE" || fail 'rows the copy has too proved damage'
  live_case "$fk INSERT INTO c VALUES (7), (8);"
  test "$LF_WHY" = "2 rows break a foreign key; 1 of them are not in the backup copy" || fail "wrong reason: $LF_WHY"
  test "$LF_DAMAGE" = 1 || fail 'a new row proved no damage'
  live_case "$fk INSERT INTO c(rowid, pid) VALUES (2, 7);"
  test "$LF_WHY" = "1 rows break a foreign key; 1 of them are not in the backup copy" || fail "wrong reason: $LF_WHY"
  test "$LF_DAMAGE" = 1 || fail 'another row in its place proved no damage'
)

t_k_live_lower_schema_version_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 3;' || fail fixture
  lower() { live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 2;' || fail fault; }
  live_fault lower
  live_install
  want_live_kept settings.db schema
  grep -qF "schema version 2 is lower than the backup's 3" "$OUT" || fail 'the line does not give both versions'
)

t_k_live_fewer_rows_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  fewer() { live_sqlite "$DATA/audit.db" 'DELETE FROM t;' || fail fault; }
  live_fault fewer
  live_install
  want_live_kept audit.db rows
  grep -qF "table t has 0 rows, the backup copy has 1" "$OUT" || fail 'the line does not give both counts'
  # A person may delete rows between the backup and the check: fewer rows prove nothing.
  want_no_held
  want_out "BACKUP NOT HELD: the check could not judge the data, so the next passed install removes this backup: $BK/stable-$S1"
)

t_k_live_file_that_is_not_a_database_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  text() { printf 'this is not a database\n' > "$DATA/hylla.db" || fail fault; }
  live_fault text
  live_install
  want_live_kept hylla.db open
  want_here "$BK/stable-$S1/$HELD_NAME"
  want_out "BACKUP HELD: $BK/stable-$S1 (hylla.db: open: sqlite3 answered with an error"
  want_no_out "BACKUP NOT HELD"
)

t_k_live_file_that_is_a_link_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  link() { { mv "$DATA/work.db" "$CASE/elsewhere.db" && ln -s "$CASE/elsewhere.db" "$DATA/work.db"; } || fail fault; }
  live_fault link
  live_install
  want_live_kept work.db open
  test -L "$DATA/work.db" || fail 'the link was changed'
)

# rollback_db <database>: the database in rollback-journal (delete) mode, as an older build left the app's hylla.db.
rollback_db() { sqlite3 "$1" 'PRAGMA journal_mode = DELETE;' >/dev/null </dev/null || fail "rollback_db $1"; }

# The journal mode is a setting, not damage: a sound database in delete mode is judged as a WAL one
# is, one line in the log notes its mode, and the install removes the older pair and its own backup.
t_k_live_rollback_journal_is_judged_and_passes() (
  setup
  install_fixture
  signed_release 12
  rollback_db "$DATA/hylla.db"
  live_install
  want_rc "$RC" 0
  want_names ""
  want_no_stage
  grep -qF "LIVE CHECK NOTE: hylla.db: journal: the journal mode is delete, not wal; judged all the same" "$CASE/install.log" ||
    fail "the log does not note the journal mode"
  test "$(grep -c 'LIVE CHECK NOTE' "$CASE/install.log")" = 1 || fail 'the log does not hold exactly one note'
  grep -qF "LIVE CHECK PASSED: hylla.db v0, settings.db v0, audit.db v0, work.db v0" "$CASE/install.log" ||
    fail "the live check did not pass: $(grep -F 'LIVE CHECK' "$CASE/install.log")"
  grep -qF "Removed: prev-$S0 stable-$S0" "$CASE/install.log" || fail 'the older pair was not removed'
  grep -qF "Removed this install's backup: $BK/stable-$S1" "$CASE/install.log" || fail "this install's backup was not removed"
  want_no_out "LIVE CHECK"
  want_no_held
)

# A database in delete mode whose data is damaged fails as a WAL one does, and its backup is held.
t_k_live_rollback_journal_with_damage_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  rollback_db "$DATA/hylla.db"
  bad_index() {
    local f="$DATA/hylla.db" a b
    sqlite3 "$f" 'CREATE TABLE u(y); INSERT INTO u VALUES (5), (6); CREATE INDEX ti ON t(x); CREATE INDEX ui ON u(y);' </dev/null || fail fault
    a=$(sqlite3 -readonly "$f" "SELECT rootpage FROM sqlite_master WHERE name = 'ti';" </dev/null)
    b=$(sqlite3 -readonly "$f" "SELECT rootpage FROM sqlite_master WHERE name = 'ui';" </dev/null)
    sqlite3 "$f" "PRAGMA writable_schema = ON; UPDATE sqlite_master SET rootpage = CASE name WHEN 'ti' THEN $b ELSE $a END WHERE name IN ('ti', 'ui');" </dev/null || fail fault
  }
  live_fault bad_index
  live_install
  want_live_kept hylla.db integrity
  grep -qF "LIVE CHECK NOTE: hylla.db: journal: the journal mode is delete, not wal" "$CASE/install.log" ||
    fail "the log does not note the journal mode"
  want_here "$BK/stable-$S1/$HELD_NAME"
  want_out "BACKUP HELD: $BK/stable-$S1 (hylla.db: integrity: "
  want_no_out "BACKUP NOT HELD"
)

# sqlite3 answers the journal mode query with an error on a file that still opens: that proves
# damage, as before any mode is read.
t_k_live_journal_mode_query_error_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  local real
  real=$(command -v sqlite3) || fail 'no sqlite3'
  { mkdir "$CASE/err-bin" &&
    printf '#!/bin/sh
case "$*" in *"PRAGMA journal_mode;"*) echo "Error: disk I/O error" >&2; exit 1 ;; esac
exec %s "$@"
' "$real" > "$CASE/err-bin/sqlite3" &&
    chmod 755 "$CASE/err-bin/sqlite3"; } || fail fixture
  journal_error() { PATH="$CASE/err-bin:$PATH"; }
  live_fault journal_error
  live_install
  want_live_kept hylla.db open
  grep -qF "sqlite3 answered with an error (exit 1): Error: disk I/O error" "$OUT" || fail 'the line does not give the error'
  want_here "$BK/stable-$S1/$HELD_NAME"
  want_no_out "BACKUP NOT HELD"
)

# The new app never binds its control socket: the databases may still be migrating.
t_k_live_app_that_never_settles_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  fixture_socket() { :; }
  LIVE_SETTLE_LIMIT_S=4
  live_install
  want_live_kept app start
  grep -qF "timed out after 4s" "$OUT" || fail 'the line does not say it timed out'
)

t_k_live_refused_launch_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  refuse() { printf 'Hylla could not start\n' > "$DATA/startup-refusal.txt" || fail fault; }
  live_fault refuse
  live_install
  want_live_kept app start
)

# The running app started before the swap: it may be the old app, which opened nothing new.
t_k_live_app_older_than_the_swap_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  FIX_ETIME=01:00:00
  live_install
  want_live_kept app process
  want_here "$STATE/keeper-paused"
  want_gone "$CASE/loaded"
)

# The data folder the script checks is not the one the new app opened.
t_k_live_file_the_app_does_not_hold_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  FIX_HELD="hylla.db settings.db audit.db"
  live_install
  want_live_kept work.db held
)

# The app that opened the databases quits during the check.
t_k_live_app_gone_after_the_checks_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  eval "$(declare -f live_check_db | sed '1s/live_check_db/real_check_db/')"
  live_check_db() { real_check_db "$@" || return 1; if test "$1" = work.db; then rm -- "$CASE/running"; fi; }
  live_install
  want_live_kept app process
)

# A table that shrinks by design is gone at the same schema version: no migration dropped it.
t_k_live_gone_table_at_the_same_version_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  live_sqlite "$DATA/hylla.db" 'CREATE TABLE board_embed_queue(x); INSERT INTO board_embed_queue VALUES (1);' || fail fixture
  drop() { live_sqlite "$DATA/hylla.db" 'DROP TABLE board_embed_queue;' || fail fault; }
  live_fault drop
  live_install
  want_live_kept hylla.db rows
  grep -qF "table board_embed_queue is gone" "$OUT" || fail 'the line does not name the gone table'
)

# The running app does not run the program the install put in place.
t_k_live_app_on_another_program_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  printf 'old-app' > "$CASE/old-program" || fail fixture
  FIX_PROG="$CASE/old-program"
  live_install
  want_live_kept app program
)

# The launch is refused on its settings: the app writes the settings refusal file.
t_k_live_settings_refusal_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  refuse() { printf 'Hylla could not start\n' > "$DATA/desktop-settings-refusal.txt" || fail fault; }
  live_fault refuse
  fixture_socket() { :; }
  live_install
  want_live_kept app start
  grep -qF "desktop-settings-refusal.txt: its launch was refused" "$OUT" || fail 'the line does not name the refusal file'
)

# The clock moves one second each time it is read, and the app has just started when the check
# looks. The install waits past the swap before it opens the new app, so the app counts as new.
t_k_live_clock_of_whole_seconds_still_passes() (
  setup
  install_fixture
  signed_release 12
  clock_s() { local t; t=$(<"$CASE/clock"); printf '%s\n' "$((t + 1))" > "$CASE/clock"; printf '%s\n' "$t"; }
  live_install
  want_rc "$RC" 0
  want_names ""
  grep -qF "LIVE CHECK PASSED" "$CASE/install.log" || fail "the live check did not pass: $(grep -F 'LIVE CHECK' "$CASE/install.log")"
)

# The app that passed the checks is gone after the clean-up, just before this install's backup
# would go: the older pair is removed, this install's backup stays, and one line says why.
t_k_live_app_gone_before_the_own_backup_goes_keeps_it() (
  setup
  install_fixture
  signed_release 12
  eval "$(declare -f install_clean_up | sed '1s/install_clean_up/real_clean_up/')"
  install_clean_up() { real_clean_up; rm -- "$CASE/running"; }
  live_install
  want_rc "$RC" 0
  want_names "stable-$S1"
  want_state "stable-$S1" own
  test "$C_COMPLETE" = 1 || fail "this install's backup is not complete"
  test "$(grep -c 'LIVE CHECK FAILED: app: process: ' "$OUT")" = 1 || fail "the terminal does not hold the one line"
  grep -qF ". The backup is kept: $BK/stable-$S1" "$OUT" || fail 'the line does not name the kept folder'
  grep -qF "Removed this install's backup" "$CASE/install.log" && fail "this install's backup was removed"
  :
)

# This install's backup is not the folder it made when its removal comes: nothing of it goes.
t_k_own_backup_that_changed_is_kept() (
  setup
  install_fixture
  signed_release 12
  eval "$(declare -f install_clean_up | sed '1s/install_clean_up/real_clean_up/')"
  install_clean_up() { real_clean_up; OWN_B_ID=0:0; }
  live_install
  want_rc "$RC" 0
  want_names "stable-$S1"
  want_state "stable-$S1" own
  test "$C_COMPLETE" = 1 || fail "this install's backup is not complete"
  grep -qF "BACKUP KEPT: stable-$S1 is not the folder this install made. The backup is kept: $BK/stable-$S1" "$OUT" ||
    fail "the terminal does not say the backup is kept and why"
)

# The removal of this install's backup fails part way: what is left keeps its marker, so it reads
# as an incomplete backup of ours, and one line says so.
t_k_own_backup_removal_failing_part_way_leaves_it_ours() (
  setup
  install_fixture
  signed_release 12
  find() {
    if test "${4:-}" = -mindepth; then command rm -- "$3/hylla.db"; return 1; fi
    command find "$@"
  }
  live_install
  want_rc "$RC" 0
  want_names "stable-$S1"
  want_gone "$BK/stable-$S1/hylla.db"
  want_here "$BK/stable-$S1/$MARKER_NAME"
  want_state "stable-$S1" own
  test "$C_COMPLETE" = 1 && fail 'the rest still reads as complete'
  grep -qF "BACKUP REMOVAL FAILED: $BK/stable-$S1 may be partly removed" "$OUT" || fail 'the terminal does not say the removal failed'
  :
)

# A query that outlives the checks' time is stopped, and counts as failed.
t_k_live_query_timeout_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  { mkdir "$CASE/slow-bin" && printf '#!/bin/sh\nexec /bin/sleep 30\n' > "$CASE/slow-bin/sqlite3" && chmod 755 "$CASE/slow-bin/sqlite3"; } || fail fixture
  slow() { PATH="$CASE/slow-bin:$PATH"; LIVE_CHECK_LIMIT_S=1; }
  live_fault slow
  live_install
  want_live_kept hylla.db open
  grep -qF "the query timed out" "$OUT" || fail 'the line does not say it timed out'
  want_gone "$BK/stable-$S1/$HELD_NAME"
  want_out "BACKUP NOT HELD: the check could not judge the data, so the next passed install removes this backup: $BK/stable-$S1"
)

# A sqlite3 that cannot run gives no answer, and no answer is never a pass.
t_k_live_sqlite_that_cannot_run_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  { mkdir "$CASE/bad-bin" && printf '#!/no/such/shell\n' > "$CASE/bad-bin/sqlite3" && chmod 755 "$CASE/bad-bin/sqlite3"; } || fail fixture
  bad() { PATH="$CASE/bad-bin:$PATH"; }
  live_fault bad
  live_install
  want_live_kept hylla.db open
  grep -qF "sqlite3 could not run" "$OUT" || fail 'the line does not say sqlite3 could not run'
  want_gone "$BK/stable-$S1/$HELD_NAME"
  want_out "BACKUP NOT HELD: the check could not judge the data, so the next passed install removes this backup: $BK/stable-$S1"
)

# wal_db <path> <sql>: a database in WAL mode, as the app keeps its own, with its -wal and -shm
# files left in place.
wal_db() { live_sqlite "$1" "PRAGMA journal_mode = WAL; $2" || fail "wal_db $1"; }

# files_beside <folder>: the names in the folder but -shm files, which every reader may make.
files_beside() {
  local f out=''
  for f in "$1"/*; do
    case "$f" in *-shm) ;; *) out="$out${out:+ }${f##*/}" ;; esac
  done
  printf '%s\n' "$out"
}

# live_unit: the checks' time and sqlite3, as live_checks_all sets them.
live_unit() {
  LIVE_DEADLINE=$((SECONDS + 60))
  live_sqlite_resolve || fail 'no sqlite3'
}

# The checks only read. A program holds the live work.db open with a write transaction it has not
# committed, over rows it committed into the write-ahead log and never checkpointed. The database
# files and their logs are made read-only. The check passes, so it read the committed rows from
# the log (the copy holds them), and every file is byte for byte as it was. A checkpoint, the
# control, does change the bytes.
t_live_check_never_writes() (
  setup
  local d="$CASE/live" c="$CASE/copy" db holder f before after files_before files_after
  mkdir "$d" "$c" || fail mkdir
  for db in $DBS; do wal_db "$d/$db" 'CREATE TABLE t(x); INSERT INTO t VALUES (0);'; done
  python3 -I -c '
import pathlib, sqlite3, sys, time
d = pathlib.Path(sys.argv[1])
con = sqlite3.connect(str(d / "work.db"), isolation_level=None)
con.execute("PRAGMA wal_autocheckpoint = 0")
con.execute("INSERT INTO t VALUES (1), (2), (3)")
con.execute("BEGIN IMMEDIATE")
con.execute("INSERT INTO t VALUES (4)")
(d / "held").touch()
end = time.monotonic() + 60
while not (d / "done").exists() and time.monotonic() < end:
    time.sleep(0.02)
con.execute("ROLLBACK")
con.close()
' "$d" &
  holder=$!
  for ((i = 0; i < 500; i++)); do test -f "$d/held" && break; command sleep 0.01; done
  test -f "$d/held" || fail 'the holder did not start'
  test -s "$d/work.db-wal" || fail 'the committed rows are not in the write-ahead log'
  sums() { local f; for f in "$d"/*.db "$d"/*.db-wal; do printf '%s %s\n' "${f##*/}" "$(shasum -a 256 < "$f")"; done; }
  before=$(sums)
  files_before=$(files_beside "$d")
  LOG="$CASE/copy.log"
  for db in $DBS; do backup_database "$d/$db" "$c/$db" </dev/null || fail copy; done
  grep -qF 'work.db: using read-only VACUUM INTO' "$LOG" || fail 'active writer did not force SQLite snapshot'
  LOG=''
  test "$(sqlite3 -readonly "$c/work.db" 'SELECT count(*) FROM t;' </dev/null)" = 4 || fail 'the copy lacks the committed rows'
  chmod 444 "$d"/*.db "$d"/*.db-wal || fail chmod
  live_unit
  for db in $DBS; do
    live_check_db "$db" "$d/$db" "$c/$db" || fail "$db: $LF_CHECK: $LF_WHY"
  done
  after=$(sums)
  files_after=$(files_beside "$d")
  test "$before" = "$after" || fail 'the check changed a database or its log'
  test "$files_before" = "$files_after" || fail "the check made or removed a file beside the databases: [$files_before] [$files_after]"
  chmod 644 "$d"/*.db "$d"/*.db-wal || fail chmod
  sqlite3 "$d/work.db" 'PRAGMA wal_checkpoint;' >/dev/null </dev/null || fail 'the control checkpoint did not run'
  test "$before" != "$(sums)" || fail 'the control checkpoint changed nothing, so the byte check proves nothing'
  touch "$d/done"
  wait "$holder" || fail 'the holder failed'
)

# The check opens read-only even when it could write. A program wrote rows into the write-ahead
# log of a writable database and ended without closing it, so the log is still there and no one
# holds the file. A connection that could write would checkpoint the log into the database and
# remove the log when it closes; the check leaves both as they were.
t_live_check_never_checkpoints_a_writable_file() (
  setup
  local d="$CASE/live" c="$CASE/copy" before
  mkdir "$d" "$c" || fail mkdir
  wal_db "$d/work.db" 'CREATE TABLE t(x); INSERT INTO t VALUES (0);'
  python3 -I -c '
import os, sqlite3, sys
con = sqlite3.connect(sys.argv[1], isolation_level=None)
con.execute("PRAGMA wal_autocheckpoint = 0")
con.execute("INSERT INTO t VALUES (1), (2)")
os._exit(0)
' "$d/work.db" || fail 'the writer failed'
  test -s "$d/work.db-wal" || fail 'the rows are not in the write-ahead log'
  before=$(shasum -a 256 "$d/work.db" "$d/work.db-wal")
  backup_database "$d/work.db" "$c/work.db" </dev/null || fail copy
  live_unit
  live_check_db work.db "$d/work.db" "$c/work.db" || fail "$LF_CHECK: $LF_WHY"
  test "$(shasum -a 256 "$d/work.db" "$d/work.db-wal" 2>/dev/null)" = "$before" || fail 'the check changed the database or its log'
  test "$(files_beside "$d")" = "work.db work.db-wal" || fail "the files beside are now: $(files_beside "$d")"
)

# live_files_held reads the real lsof: a process of the test's own holds a file open, and the
# device and inode lsof gives for it are the ones stat gives. lsof only reads.
t_live_files_held_reads_the_real_lsof() (
  setup
  local f="$CASE/held.db" pid i
  test -x /usr/sbin/lsof || fail 'no /usr/sbin/lsof'
  lsof() { /usr/sbin/lsof "$@"; }
  python3 -I -c '
import pathlib, sys, time
p = pathlib.Path(sys.argv[1])
fh = open(p, "w")
(p.parent / "held").touch()
end = time.monotonic() + 60
while not (p.parent / "done").exists() and time.monotonic() < end:
    time.sleep(0.02)
fh.close()
' "$f" &
  pid=$!
  for ((i = 0; i < 500; i++)); do test -f "$CASE/held" && break; command sleep 0.01; done
  test -f "$CASE/held" || fail 'the holder did not start'
  live_files_held "$pid" || { touch "$CASE/done"; fail 'live_files_held failed'; }
  case "$LIVE_HELD" in
    *" $(stat_id "$f") "*) ;;
    *) touch "$CASE/done"; fail "lsof does not show the file: [$LIVE_HELD] [$(stat_id "$f")]" ;;
  esac
  touch "$CASE/done"
  wait "$pid" || fail 'the holder failed'
)

# A WAL database whose -wal file is missing is not opened for writing to make one: the check
# either cannot open it or reads it, and it leaves no file beside it but the -shm.
t_live_check_without_its_wal_file_makes_nothing() (
  setup
  local d="$CASE/live" c="$CASE/copy" before
  mkdir "$d" "$c" || fail mkdir
  # A database turned to WAL mode with no write after it keeps no -wal file when it closes.
  { sqlite3 "$d/work.db" 'CREATE TABLE t(x);' </dev/null && sqlite3 "$d/work.db" 'PRAGMA journal_mode = WAL;' >/dev/null </dev/null; } || fail fixture
  sqlite3 "$c/work.db" 'CREATE TABLE t(x);' </dev/null || fail fixture
  test "$(files_beside "$d")" = work.db || fail 'the fixture left a file beside the database'
  present "$d/work.db-shm" && fail 'the fixture left a -shm file'
  before=$(shasum -a 256 < "$d/work.db")
  live_unit
  if ! live_check_db work.db "$d/work.db" "$c/work.db"; then
    test "$LF_CHECK" = open || fail "it failed another check: $LF_CHECK: $LF_WHY"
  fi
  test "$(shasum -a 256 < "$d/work.db")" = "$before" || fail 'the check changed the database'
  test "$(files_beside "$d")" = work.db || fail "the check made a file: $(files_beside "$d")"
)

# The copy says which tables are compared. A table that shrinks by design may shrink; a table a
# migration step deletes from may shrink only when the schema version rose; any other may not.
# Fewer rows fail the check and prove nothing; a gone table that no rule lets go proves damage.
t_live_rows_compare_every_table_of_the_copy() (
  setup
  local d="$CASE/live" c="$CASE/copy"
  mkdir "$d" "$c" || fail mkdir
  wal_db "$c/s.db" 'CREATE TABLE t(x); INSERT INTO t VALUES (1); CREATE TABLE board_embed_queue(x); INSERT INTO board_embed_queue VALUES (1), (2); CREATE TABLE settings(k); INSERT INTO settings VALUES (1), (2); PRAGMA user_version = 4;'
  live_unit
  live_case() {
    rm -f -- "$d"/s.db*
    wal_db "$d/s.db" "$1"
    LF_DAMAGE=''
    live_check_db s.db "$d/s.db" "$c/s.db"
  }
  live_case 'CREATE TABLE t(x); INSERT INTO t VALUES (1), (9); CREATE TABLE board_embed_queue(x); CREATE TABLE settings(k); INSERT INTO settings VALUES (1), (2); PRAGMA user_version = 4;' ||
    fail "a drained queue failed the check: $LF_CHECK: $LF_WHY"
  if live_case 'CREATE TABLE t(x); INSERT INTO t VALUES (1); CREATE TABLE board_embed_queue(x); CREATE TABLE settings(k); INSERT INTO settings VALUES (1); PRAGMA user_version = 4;'; then
    fail 'settings shrank at the same schema version and passed'
  fi
  test "$LF_CHECK: $LF_WHY" = "rows: table settings has 1 rows, the backup copy has 2" || fail "wrong reason: $LF_CHECK: $LF_WHY"
  test -z "$LF_DAMAGE" || fail 'settings shrank at the same schema version and proved damage'
  live_case 'CREATE TABLE t(x); INSERT INTO t VALUES (1); CREATE TABLE board_embed_queue(x); CREATE TABLE settings(k); INSERT INTO settings VALUES (1); PRAGMA user_version = 5;' ||
    fail "settings shrank in a migration and failed the check: $LF_CHECK: $LF_WHY"
  if live_case 'CREATE TABLE t(x); CREATE TABLE board_embed_queue(x); CREATE TABLE settings(k); INSERT INTO settings VALUES (1), (2); PRAGMA user_version = 5;'; then
    fail 'a table no rule lets shrink lost its row and passed'
  fi
  test "$LF_CHECK: $LF_WHY" = "rows: table t has 0 rows, the backup copy has 1" || fail "wrong reason: $LF_CHECK: $LF_WHY"
  test -z "$LF_DAMAGE" || fail 'a table no rule lets shrink lost its row and proved damage'
  if live_case 'CREATE TABLE t(x); INSERT INTO t VALUES (1); CREATE TABLE settings(k); INSERT INTO settings VALUES (1), (2); PRAGMA user_version = 4;'; then
    fail 'a table that shrinks by design went at the same schema version and passed'
  fi
  test "$LF_CHECK: $LF_WHY" = "rows: table board_embed_queue is gone" || fail "wrong reason: $LF_CHECK: $LF_WHY"
  test "$LF_DAMAGE" = 1 || fail 'a table that shrinks by design went at the same schema version and proved no damage'
  live_case 'CREATE TABLE t(x); INSERT INTO t VALUES (1); CREATE TABLE settings(k); INSERT INTO settings VALUES (1), (2); PRAGMA user_version = 5;' ||
    fail "a table that shrinks by design went in a migration and failed the check: $LF_CHECK: $LF_WHY"
  if live_case 'CREATE TABLE board_embed_queue(x); CREATE TABLE settings(k); INSERT INTO settings VALUES (1), (2); PRAGMA user_version = 4;'; then
    fail 'a gone table passed'
  fi
  test "$LF_WHY" = "table t is gone" || fail "wrong reason: $LF_WHY"
  test "$LF_DAMAGE" = 1 || fail 'a gone table proved no damage'
)

# Only the settings migration through version 82 drops the three empty command tables.
t_live_command_table_drop() (
  setup
  local d="$CASE/live" c="$CASE/copy" db t before after rows expected
  mkdir "$d" "$c" || fail mkdir
  live_unit
  while read -r db t before after rows expected; do
    rm -f -- "$d/$db"* "$c/$db"*
    wal_db "$c/$db" "CREATE TABLE keep(x); CREATE TABLE $t(x); PRAGMA user_version=$before;"
    if test "$rows" = 1; then sqlite3 "$c/$db" "INSERT INTO $t VALUES(1)" || fail insert; fi
    wal_db "$d/$db" "CREATE TABLE keep(x); PRAGMA user_version=$after;"
    LF_DAMAGE=''
    if live_check_db "$db" "$d/$db" "$c/$db"; then
      test "$expected" = pass || fail "unexpected pass: $db $t $before $after $rows"
    else
      test "$expected:$LF_DAMAGE:$LF_WHY" = "hold:1:table $t is gone" || fail "$db $t $before $after: $LF_WHY"
    fi
  done <<'CASES'
settings.db command_continuations 81 82 0 pass
settings.db command_outbox 80 83 0 pass
settings.db command_reattach_operations 81 82 0 pass
settings.db command_outbox 81 82 1 hold
settings.db unknown_table 81 82 0 hold
work.db command_outbox 81 82 0 hold
settings.db command_outbox 82 83 0 hold
settings.db command_outbox 80 81 0 hold
CASES
)

# Each table the check lets shrink is a table the storage crates make: a renamed table makes this
# fail, so the list is changed with it.
t_live_shrink_lists_name_real_tables() (
  setup
  local t
  in_src() {
    git -C "$HERE/.." grep -qE "CREATE TABLE (IF NOT EXISTS )?$1( |\(|$)" -- \
      'crates/hylla-storage-sqlite/src/*' 'crates/hylla-settings/src/*' 'crates/hylla-audit/src/*'
  }
  test -n "$LIVE_SHRINK_ANY" && test -n "$LIVE_SHRINK_ON_MIGRATION" || fail 'a list is empty'
  for t in $LIVE_SHRINK_ANY $LIVE_SHRINK_ON_MIGRATION; do in_src "$t" || fail "no CREATE TABLE makes $t"; done
  if in_src no_such_table_anywhere; then fail 'the search finds a table that does not exist'; fi
  for t in $LIVE_SHRINK_ON_MIGRATION; do
    git -C "$HERE/.." grep -qE "DELETE FROM $t( |$)" -- crates/hylla-settings/src/migrate.rs || fail "no migration step deletes from $t"
  done
)

t_live_elapsed_time_forms() (
  setup
  etime_s 00:07 && test "$ES" = 7 || fail '00:07'
  etime_s 01:02:03 && test "$ES" = 3723 || fail '01:02:03'
  etime_s 2-00:00:09 && test "$ES" = 172809 || fail '2-00:00:09'
  if etime_s 7; then fail 'a bare number passed'; fi
  if etime_s ''; then fail 'nothing passed'; fi
)

# With no folder of ours at all, --clean-only says so and ends 0. A folder of ours without a
# complete backup still refuses with 9.
t_f_clean_only_with_no_backup_of_ours() (
  setup
  as_terminal
  answers yes
  run_clean 1
  want_rc "$RC" 0
  want_out "No backup of ours here: nothing kept, nothing removed."
  unmarked "$S0"
  run_clean 1
  want_rc "$RC" 0
  want_out "No backup of ours here: nothing kept, nothing removed."
  want_here "$BK/stable-$S0/hylla.db"
  want_here "$BK/prev-$S0/hylla"
  backup_half "$S1" "$ID1" "$ALL_COPIES" || fail fixture
  run_clean 0
  want_rc "$RC" 9
  want_out "no complete backup"
  want_here "$BK/stable-$S1"
)

# Exercise the paired install with a real Unix socket, private fixture databases and fake app.
t_paired_update_asks_fixture_app_and_installs() (
  setup
  install_fixture
  python3 -I -c '
import json, os, pathlib, socket, sys
p = pathlib.Path(sys.argv[1]); data = p / "data"; token = "ab" * 32
os.chdir(data)
(data / "app-control.token").write_text(token)
with socket.socket(socket.AF_UNIX) as server:
    server.settimeout(10); server.bind("app-control.sock"); server.listen(1)
    (p / "ready").touch(); conn, _ = server.accept()
    with conn:
        conn.settimeout(5); req = json.loads(conn.makefile("rb").readline(4096))
        assert req["token"] == token and req["action"] == "update_now"
        (p / "running").unlink(); conn.sendall(b"{\"ok\":true,\"pid\":1}\n")
' "$CASE" &
  peer=$!
  for ((i=0;i<300;i++)); do test -f "$CASE/ready" && break; command sleep 0.01; done
  test -f "$CASE/ready" || fail 'fixture socket not ready'
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 12 > "$CASE/before-sign.json" || fail producer
  (export FIXTURE_SIGN_TEAM=adhoc; fixture_sign 'fixture signing identity' "$team" "$new_app" "$new_cli") && fail 'ad hoc signing accepted'
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 12 > "$CASE/adhoc.json" || fail producer
  if (main "$new_app" "$new_cli" "$CASE/refused.log" "$CASE/adhoc.json" "$team"); then fail 'ad hoc install accepted'; fi
  want_gone "$CASE/refused.log"
  fixture_sign 'fixture signing identity' "$team" "$new_app" "$new_cli" || fail signing
  if (main "$new_app" "$new_cli" "$CASE/refused.log" "$CASE/before-sign.json" "$team"); then fail 'pre-sign receipt accepted'; fi
  want_gone "$CASE/refused.log"
  local signed_cli signed_app
  signed_cli=$(<"$new_cli"); signed_app=$(<"$new_app/Contents/MacOS/Hylla")
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 12 > "$CASE/release.json" || fail 'producer'
  if (main "$new_app" "$new_cli" "$CASE/refused.log" "$CASE/release.json" OTHER12345); then fail 'wrong team accepted'; fi
  if (main "$new_app" "$new_cli" "$CASE/refused.log" "$CASE/release.json"); then fail 'missing team accepted'; fi
  want_gone "$CASE/refused.log"
  stamp_is "$S0"
  # Pause the normal owner just before the real socket request. A second normal entry
  # must refuse without invoking its request function or changing the fake running app.
  mkfifo "$CASE/owner-go" || fail fifo
  # The backup goes once the live check passed: a look at it is kept just before its removal.
  (eval "$(declare -f ask_app | sed '1s/ask_app/owned_request/')"; ask_app() { touch "$CASE/owner-ready"; read -r _ < "$CASE/owner-go"; owned_request; }
    eval "$(declare -f own_backup_remove | sed '1s/own_backup_remove/real_own_remove/')"; own_backup_remove() { cp -Rp "$BACKUPS_REAL/stable-$STAMP" "$CASE/seen-backup" && real_own_remove; }
    main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null &
  local owner=$! contender=0
  for ((i=0;i<300;i++)); do test -f "$CASE/owner-ready" && break; command sleep 0.01; done
  want_here "$CASE/owner-ready"
  mkdir "$CASE/other-backups" || fail mkdir
  (export HYLLA_STABLE_BACKUPS_DIR="$CASE/other-backups"; ask_app() { touch "$CASE/contender-asked"; exit 90; }; main "$new_app" "$new_cli" "$CASE/second.log" "$CASE/release.json" "$team") </dev/null || contender=$?
  printf 'go\n' > "$CASE/owner-go"; wait "$owner" || fail 'paired install'
  want_rc "$contender" 7; want_gone "$CASE/contender-asked"
  wait "$peer" || fail 'fixture request failed'
  test "$(<"$APP_BIN")" = "$signed_app" && test "$(<"$CLI")" = "$signed_cli" || fail 'parts not swapped'
  test -f "$CASE/running" || fail 'app not reopened'
  want_names ""
  want_no_stage
  local backup="$CASE/seen-backup"
  for db in $DBS; do test "$(sqlite3 -readonly "$backup/$db" 'SELECT x FROM t')" = 1 || fail 'database not backed up'; done
  want_gone "$backup/app-control.token"
  want_gone "$backup/app-control.sock"
  # A mismatched receipt stops before any request, backup or swap.
  printf 'second-cli' > "$new_cli"
  if (main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null; then fail 'stale receipt accepted'; fi
  test "$(<"$CLI")" = "$signed_cli" || fail 'changed CLI on refusal'
  fixture_sign --check "$team" "$new_app" "$new_cli" && fail 'unsigned CLI verified'
  # Sign only the rebuilt part for this split-update fixture.
  bash "$HERE/tests/fixture-codesign" --force --timestamp=none --sign 'fixture signing identity' --identifier app.hylla.cli "$new_cli" || fail signing
  signed_cli=$(<"$new_cli")
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 13 > "$CASE/release.json" || fail producer
  # Separate backup stamps deterministically in this fixture.
  stamp_is "$S1"
  local app_inode cli_inode
  app_inode=$(stat -f %i "$APP_BIN")
  (keeper_ctl() { exit 93; }; ask_app() { exit 91; }; open() { exit 92; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null || fail 'CLI-only install touched app or failed'
  test "$(stat -f %i "$APP_BIN")" = "$app_inode" && test "$(<"$CLI")" = "$signed_cli" || fail 'CLI-only result'
  # No new app opened the data, so nothing was checked and the backup stays.
  want_names "stable-$S1"
  grep -qF "LIVE CHECK not run: no new app was started; the backup is kept: $BK/stable-$S1" "$CASE/install.log" ||
    fail 'the log does not say the program-only install keeps its backup'
  cli_inode=$(stat -f %i "$CLI")
  mkdir "$new_app/Contents/Resources" && printf 'resource only' > "$new_app/Contents/Resources/update" || fail resource
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 14 > "$CASE/release.json" || fail producer
  stamp_is "$S2"
  (ask_app() { rm -- "$CASE/running"; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null || fail 'resource-only install'
  test "$(stat -f %i "$CLI")" = "$cli_inode" && test "$(<"$APP/Contents/Resources/update")" = 'resource only' || fail 'resource-only result'
  want_names ""
  printf 'next resource' > "$new_app/Contents/Resources/update"
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 15 > "$CASE/release.json" || fail producer
  stamp_is "$S3"
  local rc=0
  (ask_app() { rm -- "$CASE/running"; }; open() { return 1; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null || rc=$?
  want_rc "$rc" 8
  # The new app was not seen running: the old app stays held and no backup is removed.
  local held=("$CASE"/.hylla-update-*/old)
  test "$(<"${held[0]}/Contents/Resources/update")" = 'resource only' || fail 'the old app is not held'
  # Only the app was replaced: the log names the held app and the held receipt, and no program.
  grep -qF "the old app in ${held[0]}" "$CASE/install.log" || fail 'the log does not name the held app'
  grep -qF "the prior receipt in $STATE/.hylla-update-" "$CASE/install.log" || fail 'the log does not name the held receipt'
  grep -qF "the old program in" "$CASE/install.log" && fail 'the log names a held program that is not there'
  want_names "stable-$S3"
  rc=0
  want_here "$STATE/.install-reopen"
  (app_state() { return 2; }; main --recover) </dev/null || rc=$?
  want_rc "$rc" 8
  (export HYLLA_STABLE_BACKUPS_DIR="$CASE/other-backups"; main --recover) || fail 'reopen-only recovery from alternate backup root'
  want_gone "$STATE/.install-reopen"; want_here "$CASE/running"
  want_no_stage
  want_names "stable-$S3"
)

# Materialize each possible interruption between renames, including the receipt publication.
t_recover_every_publication_boundary() (
  setup
  local step i n live dir
  app_runs() { return 1; }
  for step in 0 1 2 3 4 5 6; do
    local root="$CASE/crash-$step"; mkdir -p "$root/app" "$root/cli" "$root/backup" || fail mkdir
    APP="$root/app/Hylla.app"; CLI="$root/cli/hylla"; BACKUPS_REAL="$root/backup"; INSTALL_ID=$ID1
    STATE="${CLI%/*}/.hylla-stable-install"; mkdir -m 700 "$STATE" || fail state
    transaction_paths; mkdir "$TX_APP" "$TX_CLI" "$TX_RECORD" || fail staging
    printf '%s both 1 %s %s %s\n' "$INSTALL_ID" "$(stage_id "$TX_APP")" "$(stage_id "$TX_CLI")" "$(stage_id "$TX_RECORD")" > "$JOURNAL"
    i=0
    for n in app cli receipt; do
      case $n in app) live=$APP; dir=$TX_APP;; cli) live=$CLI; dir=$TX_CLI;; receipt) live=$STATE/installed-release.json; dir=$TX_RECORD;; esac
      printf 'old-%s' "$n" > "$live"; printf 'new-%s' "$n" > "$dir/new"
      i=$((i+1)); if (( step >= i )); then mv "$live" "$dir/old" || fail move; fi
      i=$((i+1)); if (( step >= i )); then mv "$dir/new" "$live" || fail publish; fi
    done
    export HYLLA_STABLE_BACKUPS_DIR="$BACKUPS_REAL"
    app_state() { test -f "$root/running"; }
    open() { test "$1" = -g && test "$2" = "$APP" && touch "$root/running"; }
    sleep() { :; }
    if test "$step" = 1; then
      # A child holds the actual directory lock, then exits without its release trap.
      mkfifo "$root/release" || fail fifo
      (lock_take || exit 1; trap - EXIT; touch "$root/ready"; read -r _ < "$root/release"; exit 0) &
      local owner=$! rc=0
      for ((i=0;i<200;i++)); do test -f "$root/ready" && break; command sleep 0.01; done
      test -f "$root/ready" || fail 'fixture owner not ready'
      (main --recover) || rc=$?
      printf 'end\n' > "$root/release"; wait "$owner" || fail owner
      want_rc "$rc" 7; want_here "$JOURNAL"; want_gone "$APP"
    fi
    mkdir "$root/other-backups" || fail mkdir
    (export HYLLA_STABLE_BACKUPS_DIR="$root/other-backups"; main --recover) || fail "alternate-root public recovery at boundary $step"
    test "$(<"$APP")" = old-app && test "$(<"$CLI")" = old-cli && test "$(<"$STATE/installed-release.json")" = old-receipt || fail "mixed state at $step"
    want_gone "$JOURNAL"
  done
)

t_receipts_require_unambiguous_typed_fields() (
  setup
  local f="$CASE/receipt" h rev mode src rest bad
  h=$(printf '%064d' 0); rev=$(printf '%040d' 0)
  for mode in incoming installed; do
    if test "$mode" = incoming; then src="\"source_commit\":\"$rev\""; else src="\"hylla_source_commit\":\"$rev\",\"mac_source_commit\":\"$rev\""; fi
    rest="$src,\"hylla_sha256\":\"$h\",\"mac_program_sha256\":\"$h\",\"mac_bundle_sha256\":\"$h\""
    printf '{"format":1,%s,"ios_build_number":"123"}' "$rest" > "$f"
    receipt_parts "$f" "$mode" >/dev/null || fail "valid $mode"
    for bad in '"format":"1"' '"format":1.0' '"format":true' '"format":1,"format":1' '"format":1,"unknown":1'; do
      printf '{%s,%s,"ios_build_number":"123"}' "$bad" "$rest" > "$f"
      if receipt_parts "$f" "$mode" >/dev/null 2>&1; then fail "accepted $mode: $bad"; fi
    done
    printf '{"format":1,%s,"ios_build_number":123}' "$rest" > "$f"
    if receipt_parts "$f" "$mode" >/dev/null 2>&1; then fail 'numeric build number accepted'; fi
  done
)

t_mixed_revision_policy() (
  setup
  local repo="$CASE/repo" a b c
  mkdir -p "$repo/scripts" "$repo/docs"; git -C "$repo" init -q || fail init
  # These commits exist only in the throwaway fixture, never in the worktree.
  fixture_commit() { git -C "$repo" -c user.name=Fixture -c user.email=fixture@invalid -c commit.gpgsign=false commit -qm fixture; }
  printf 'one' > "$repo/docs/note"; git -C "$repo" add docs && fixture_commit || fail baseline
  a=$(git -C "$repo" rev-parse HEAD); printf 'two' > "$repo/docs/note"; git -C "$repo" add docs && fixture_commit || fail docs
  b=$(git -C "$repo" rev-parse HEAD); mkdir -p "$repo/crates/storage"; printf 'two' > "$repo/crates/storage/migration.sql"
  git -C "$repo" add crates && fixture_commit || fail migration; c=$(git -C "$repo" rev-parse HEAD)
  INSTALL_SCRIPTS="$repo/scripts"
  compatible_sources "$a" "$b" || fail 'docs-only split refused'
  if compatible_sources "$b" "$c"; then fail 'migration split accepted'; fi
  if compatible_sources "$b" 0000000000000000000000000000000000000000; then fail 'unknown commit accepted'; fi
)

t_reopen_cleans_only_recorded_stages() (
  setup
  APP="$CASE/Hylla.app"; CLI="$CASE/hylla"; INSTALL_ID=$ID1; mkdir -m 700 "$STATE" || fail state; transaction_paths
  mkdir "$TX_APP" "$TX_CLI" "$TX_RECORD" || fail staging
  printf '%s both 1 %s %s %s\n' "$ID1" "$(stage_id "$TX_APP")" "$(stage_id "$TX_CLI")" "$(stage_id "$TX_RECORD")" > "$STATE/.install-reopen"
  app_state() { return 0; }
  mv "$TX_APP" "$CASE/original" && mkdir "$TX_APP" && touch "$TX_APP/unrelated" || fail replacement
  local rc=0; (main --recover) || rc=$?; want_rc "$rc" 6
  want_here "$TX_APP/unrelated"; want_here "$STATE/.install-reopen"; want_here "$TX_CLI"
  mv "$TX_APP" "$CASE/foreign" && mv "$CASE/original" "$TX_APP" || fail restore
  (main --recover) || fail recovery
  want_gone "$TX_APP"; want_gone "$TX_CLI"; want_gone "$TX_RECORD"; want_gone "$STATE/.install-reopen"; want_here "$CASE/foreign/unrelated"
)

# Keep the server end open until the client shell and all captured pipes finish.
# A detached transport that inherits stderr would hold that EOF open past the fallback.
t_silent_peer_releases_socket_and_output_pipes() (
  setup
  python3 -I -c '
import json, os, pathlib, secrets, socket, subprocess, sys, time
os.chdir(sys.argv[2]); token = secrets.token_hex(32)
pathlib.Path("app-control.token").write_text(token)
with socket.socket(socket.AF_UNIX) as server:
    server.bind("app-control.sock"); server.listen(1); server.settimeout(5)
    cmd = "source \"$1\"; DATA=$PWD; LOG=$PWD/log; ask_app; rc=$?; printf %s \"$rc\" > returned; exit \"$rc\""
    with subprocess.Popen(["/bin/bash", "-c", cmd, "fixture", sys.argv[1]], stdout=subprocess.PIPE, stderr=subprocess.PIPE) as p:
        conn, _ = server.accept()
        with conn:
            conn.settimeout(35); start = time.monotonic()
            with conn.makefile("rb") as req:
                assert json.loads(req.readline(4096))["token"] == token
            marker = pathlib.Path("returned")
            while not (marker.exists() and marker.stat().st_size):
                if time.monotonic() - start > 34: raise AssertionError("silent request did not return")
                time.sleep(.02)
            returned = time.monotonic(); out, err = p.communicate(timeout=1)
            assert pathlib.Path("returned").read_text() == "1" and p.returncode == 1
            assert 29 <= returned-start < 34 and conn.recv(1) == b""
            assert token.encode() not in out+err+pathlib.Path("log").read_bytes()
' "$SCRIPT" "$CASE"
)

# held_file <folder> <failed check>: a held file as a failed live check writes it.
held_file() { printf 'format=%s\ncheck=%s\n' "$HELD_FORMAT" "$2" > "$1/$HELD_NAME" || exit 99; }

HELD_WHY="settings.db: schema: schema version 2 is lower than the backup's 3"

# held_size <folder>...: the size of the folders together, as the held summary gives it, summed
# here from every entry's own size.
held_size() {
  local b
  b=$(command find -P -x "$@" -exec stat -f %z {} + | awk '{ s += $1 } END { printf "%.0f\n", s }') || exit 99
  human_bytes "$b"
}

# A live check fails, so this install's backup is held. The next install backs up the damaged data
# and passes its own live check against that copy. It removes the older pair and its own backup,
# and leaves the held one, saying why.
t_k_failed_live_check_backup_is_held_through_the_next_install() (
  setup
  install_fixture
  # A new install has not run clean-up and inherits no walk device from it.
  unset BACKUPS_DEV
  signed_release 12
  live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 3;' || fail fixture
  lower() { live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 2;' || fail fault; }
  live_fault lower
  live_install
  want_live_kept settings.db schema
  grep -qxF "check=$HELD_WHY" "$BK/stable-$S1/$HELD_NAME" || fail 'the held file does not name the failed check'
  want_no_out "BACKUP NOT HELD"
  want_out "BACKUP HELD: $BK/stable-$S1 ($HELD_WHY). Only you remove it: scripts/stable-install.sh --clean-only"
  want_out "HELD BACKUPS: 1 in $BK, $(held_size "$BK/stable-$S1") together. Only you remove them: scripts/stable-install.sh --clean-only"
  finish_reopen() { real_finish; }
  { mkdir "$new_app/Contents/Resources" && printf 'resource only' > "$new_app/Contents/Resources/update"; } || fail resource
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 13 > "$CASE/release.json" || fail producer
  stamp_is "$S2"
  run_install
  want_rc "$RC" 0
  grep -qF "LIVE CHECK PASSED" "$CASE/install.log" || fail "the second live check did not pass: $(grep -F 'LIVE CHECK' "$CASE/install.log")"
  grep -qF "Removed: prev-$S0 stable-$S0" "$CASE/install.log" || fail 'the older pair was not removed'
  grep -qF "Removed this install's backup: $BK/stable-$S2" "$CASE/install.log" || fail "the second install's backup was not removed"
  want_names "stable-$S1"
  grep -F "stable-$S1  [" "$CASE/install.log" | grep -qF "mine, older (held: its install's live check failed: $HELD_WHY), left alone" ||
    fail 'the clean-up does not say the held folder is held and why'
  # The next install says on the terminal that the held backup is still there.
  want_out "HELD BACKUPS: 1 in $BK, $(held_size "$BK/stable-$S1") together. Only you remove them: scripts/stable-install.sh --clean-only"
  grep -qF "HELD BACKUPS: 1 in $BK" "$CASE/install.log" || fail 'the log does not hold the held summary'
)

# The held file cannot be written: the terminal says so, and nothing else changes.
t_k_held_file_that_cannot_be_written_is_said() (
  setup
  install_fixture
  signed_release 12
  live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 3;' || fail fixture
  lower_elsewhere() { live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 2;' || fail fault; OWN_B_ID=0:0; }
  live_fault lower_elsewhere
  live_install
  want_live_kept settings.db schema
  want_gone "$BK/stable-$S1/$HELD_NAME"
  want_gone "$BK/stable-$S1/$HELD_NAME.tmp"
  grep -qF "HELD FILE NOT WRITTEN: $BK/stable-$S1/$HELD_NAME could not be written" "$OUT" ||
    fail 'the terminal does not say the held file was not written'
  want_out "BACKUP NOT HELD: nothing could mark $BK/stable-$S1 as held, so the next passed install may remove it. Copy it elsewhere before the next install"
)

# next_passed_install <stamp>: a second install of a new build, whose live check passes.
next_passed_install() {
  finish_reopen() { real_finish; }
  { mkdir "$new_app/Contents/Resources" && printf 'resource only' > "$new_app/Contents/Resources/update"; } || fail resource
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 13 > "$CASE/release.json" || fail producer
  stamp_is "$1"
  run_install
  want_rc "$RC" 0
  grep -qF "LIVE CHECK PASSED" "$CASE/install.log" || fail "the second live check did not pass: $(grep -F 'LIVE CHECK' "$CASE/install.log")"
  grep -qF "Removed this install's backup: $BK/stable-$1" "$CASE/install.log" || fail "the second install's backup was not removed"
}

# The held file cannot be written, but the folder still takes a link of its marker at the held
# name. The folder then counts as held: the next passed install leaves it, and the terminal names
# it each time.
t_k_held_file_not_written_still_holds_through_the_next_install() (
  setup
  install_fixture
  signed_release 12
  live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 3;' || fail fixture
  lower_no_write() { live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 2;' || fail fault; held_write() { return 1; }; }
  live_fault lower_no_write
  live_install
  want_live_kept settings.db schema
  want_here "$BK/stable-$S1/$HELD_NAME"
  want_out "HELD FILE NOT WRITTEN: $BK/stable-$S1/$HELD_NAME could not be written"
  want_out "BACKUP HELD: $BK/stable-$S1 ($HELD_WHY)"
  want_out "Only you remove it: scripts/stable-install.sh --clean-only"
  want_no_out "BACKUP NOT HELD"
  next_passed_install "$S2"
  want_names "stable-$S1"
  grep -F "stable-$S1  [" "$CASE/install.log" | grep -qF "mine, older (held: its install's live check failed:" ||
    fail 'the clean-up does not say the folder is held'
  want_out "HELD BACKUPS: 1 in $BK"
)

# Neither the held file nor a link can be made in the backup (the folder takes no new name): the
# backup gets a new name in the backups folder that no run reads as its own. The terminal names
# that folder and why, and the next passed install leaves it.
t_k_backup_that_takes_no_held_name_is_renamed_and_kept() (
  setup
  install_fixture
  signed_release 12
  live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 3;' || fail fixture
  lower_no_name() {
    live_sqlite "$DATA/settings.db" 'PRAGMA user_version = 2;' || fail fault
    held_write() { return 1; }
    ln() { return 1; }
  }
  live_fault lower_no_name
  live_install
  want_rc "$RC" 0
  want_names "prev-$S0 stable-$S0"
  want_here "$BK/held-stable-$S1/$MARKER_NAME"
  want_gone "$BK/held-stable-$S1/$HELD_NAME"
  want_out "HELD FILE NOT WRITTEN: $BK/stable-$S1/$HELD_NAME could not be written"
  want_out "BACKUP HELD: renamed to $BK/held-stable-$S1 ($HELD_WHY), a name no install removes. Only you remove it, by hand"
  grep -qF "BACKUP HELD: renamed to $BK/held-stable-$S1" "$CASE/install.log" || fail 'the log does not name the renamed folder'
  want_no_out "BACKUP NOT HELD"
  next_passed_install "$S2"
  want_names ""
  want_here "$BK/held-stable-$S1/$MARKER_NAME"
  grep -F "held-stable-$S1  [" "$CASE/install.log" | grep -qF "not mine, left alone" ||
    fail 'the clean-up does not leave the renamed folder alone'
)

# A live check that cannot judge proves no damage: two app processes run, so the install keeps its
# backup but writes no held file, and says so. The next passed install removes that backup.
t_k_live_check_that_cannot_judge_writes_no_held_file() (
  setup
  install_fixture
  signed_release 12
  twin() { app_proc_lines() { printf '4242 00:00 %s\n4243 00:00 %s\n' "$APP_BIN" "$APP_BIN"; }; }
  live_fault twin
  live_install
  want_live_kept app process
  want_out "cannot judge: 2 app processes run, not one"
  want_gone "$BK/stable-$S1/$HELD_NAME"
  want_gone "$BK/stable-$S1/$HELD_NAME.tmp"
  want_out "BACKUP NOT HELD: the check could not judge the data, so the next passed install removes this backup: $BK/stable-$S1"
  finish_reopen() { real_finish; }
  { mkdir "$new_app/Contents/Resources" && printf 'resource only' > "$new_app/Contents/Resources/update"; } || fail resource
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 13 > "$CASE/release.json" || fail producer
  stamp_is "$S2"
  run_install
  want_rc "$RC" 0
  grep -qF "LIVE CHECK PASSED" "$CASE/install.log" || fail "the second live check did not pass: $(grep -F 'LIVE CHECK' "$CASE/install.log")"
  grep -F "Removed: " "$CASE/install.log" | grep -qF "stable-$S1" || fail 'the unheld backup was not removed'
  grep -qF "Removed this install's backup: $BK/stable-$S2" "$CASE/install.log" || fail "the second install's backup was not removed"
  want_names ""
)

# The live work.db is malformed after the swap: bytes in the middle of its first page, which holds
# the schema, are overwritten, so sqlite3 ends its first query with an error rather than an
# answer. That proves damage, so this install's backup is held. The app then makes a fresh work.db.
# The next install passes its live check against that fresh file and still leaves the held backup.
t_k_live_malformed_file_holds_the_backup_through_the_next_install() (
  setup
  install_fixture
  signed_release 12
  malform() {
    head -c 3000 /dev/zero | LC_ALL=C tr '\0' '\377' | dd of="$DATA/work.db" bs=1 seek=100 conv=notrunc 2>/dev/null || fail fault
  }
  live_fault malform
  live_install
  want_live_kept work.db open
  grep -qF "LIVE CHECK FAILED: work.db: open: sqlite3 answered with an error (exit 1)" "$OUT" ||
    fail 'the line does not say sqlite3 answered with an error'
  grep -qF "check=work.db: open: sqlite3 answered with an error (exit 1)" "$BK/stable-$S1/$HELD_NAME" ||
    fail 'the held file does not name the failed check'
  want_no_out "BACKUP NOT HELD"
  finish_reopen() { real_finish; }
  rm -f -- "$DATA/work.db" "$DATA/work.db-wal" "$DATA/work.db-shm" || fail fresh
  live_sqlite "$DATA/work.db" 'PRAGMA journal_mode = WAL; CREATE TABLE t(x); INSERT INTO t VALUES (1);' || fail fresh
  { mkdir "$new_app/Contents/Resources" && printf 'resource only' > "$new_app/Contents/Resources/update"; } || fail resource
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 13 > "$CASE/release.json" || fail producer
  stamp_is "$S2"
  run_install
  want_rc "$RC" 0
  grep -qF "LIVE CHECK PASSED" "$CASE/install.log" || fail "the second live check did not pass: $(grep -F 'LIVE CHECK' "$CASE/install.log")"
  grep -qF "Removed this install's backup: $BK/stable-$S2" "$CASE/install.log" || fail "the second install's backup was not removed"
  want_names "stable-$S1"
  want_here "$BK/stable-$S1/$HELD_NAME"
  grep -F "stable-$S1  [" "$CASE/install.log" | grep -qF "mine, older (held: its install's live check failed: work.db: open: sqlite3 answered with an error" ||
    fail 'the clean-up does not say the held folder is held and why'
)

# The held file is written only into the folder this install made, inside the backups folder it
# checked, and never through a link.
t_g_held_write_follows_no_link() (
  setup
  complete_backup "$S1" "$ID1"
  local bid d="$BK/stable-$S1"
  STAMP=$S1 OWN_B_ID=$(stat_id "$d")
  bid=$(stat_id "$BACKUPS_REAL")
  ln -s "$CASE/target" "$d/$HELD_NAME.tmp" || fail link
  held_write "$bid" x && fail 'wrote with a link at the temporary name'
  want_gone "$CASE/target"
  rm -- "$d/$HELD_NAME.tmp"
  ln -s "$CASE/target" "$d/$HELD_NAME" || fail link
  held_write "$bid" x && fail 'wrote with a link at the held name'
  want_gone "$CASE/target"
  rm -- "$d/$HELD_NAME"
  held_write 0:0 x && fail 'wrote into a backups folder it did not check'
  (OWN_B_ID=0:0; held_write "$bid" x) && fail 'wrote into a folder this install did not make'
  want_gone "$d/$HELD_NAME"
  held_write "$bid" "audit.db: rows: $(printf '\303\251') lost" || fail 'a plain write failed'
  held_reason "$d"
  test "$HR" = "audit.db: rows:  lost" || fail "reason: $HR"
  want_state "stable-$S1" own
  test "$C_HELD" = 1 || fail 'the folder does not read as held'
)

# An install's clean-up leaves an older held backup and says why.
t_g_install_leaves_an_older_held_backup() (
  setup
  complete_backup "$S0" "$ID9"
  held_file "$BK/stable-$S0" "$HELD_WHY"
  complete_backup "$S1" "$ID1"
  run_install_cleanup "$S1" "$ID1"
  want_rc "$RC" 0
  want_here "$BK/stable-$S0"
  want_out "mine, older (held: its install's live check failed: $HELD_WHY), left alone"
  want_out "Nothing to remove."
)

# --clean-only offers an older held backup in its own list, under its own typed yes, and its lines
# say it is held and why.
t_d_clean_only_offers_a_held_folder_and_says_why() (
  setup
  complete_backup "$S0" "$ID9"
  held_file "$BK/stable-$S0" "$HELD_WHY"
  complete_backup "$S1" "$ID1"
  as_terminal
  answers no
  run_clean 0
  want_rc "$RC" 0
  want_here "$BK/stable-$S0"
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "mine, older (held: its install's live check failed: $HELD_WHY): offered"
  grep -E "^  stable-$S0  \[[^]]*\]  held: its install's live check failed: " "$OUT" >/dev/null ||
    fail 'the list of folders to remove does not say it is held'
  want_gone "$BK/stable-$S0"
  want_here "$BK/stable-$S1"
)

# A program-only install starts no new app and runs no live check. It removes an older complete
# folder of ours and keeps its own backup.
t_k_program_only_install_removes_older_folders_and_keeps_its_own() (
  setup
  install_fixture
  signed_release 12
  stamp_is "$S3"
  run_install
  want_rc "$RC" 0
  want_names ""
  pair "$S0" "$ID9"
  printf 'second-cli' > "$new_cli"
  bash "$HERE/tests/fixture-codesign" --force --timestamp=none --sign 'fixture signing identity' --identifier app.hylla.cli "$new_cli" || fail signing
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 13 > "$CASE/release.json" || fail producer
  stamp_is "$S1"
  local app_inode rc=0
  app_inode=$(stat -f %i "$APP_BIN")
  fake_notice
  guard
  (keeper_ctl() { exit 93; }; ask_app() { exit 91; }; open() { exit 92; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null > "$OUT" 2>&1 || rc=$?
  want_rc "$rc" 0
  want_gone "$CASE/notices"
  test "$(stat -f %i "$APP_BIN")" = "$app_inode" || fail 'the app was touched'
  test "$(<"$CLI")" = "$(<"$new_cli")" || fail 'the program was not swapped'
  grep -qF "LIVE CHECK not run: no new app was started; the backup is kept: $BK/stable-$S1" "$CASE/install.log" ||
    fail 'the log does not say the live check did not run'
  grep -qF "Removed: prev-$S0 stable-$S0" "$CASE/install.log" || fail 'the older pair was not removed'
  want_names "stable-$S1"
  want_state "stable-$S1" own
  test "$C_COMPLETE" = 1 || fail "this install's backup is not complete"
)

# A refusal file written after the socket appeared fails the check of the same app.
t_k_live_refusal_after_the_socket_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  eval "$(declare -f live_check_db | sed '1s/live_check_db/real_check_db/')"
  live_check_db() { real_check_db "$@" || return 1; if test "$1" = work.db; then printf 'refused\n' > "$DATA/instance-refusal.txt"; fi; }
  live_install
  want_live_kept app refusal
  grep -qF "instance-refusal.txt after it opened the databases" "$OUT" || fail 'the line does not name the refusal file'
  want_no_held
)

# Two app processes run: the check cannot tell which one opened the databases.
t_k_live_two_app_processes_keep_the_backup() (
  setup
  install_fixture
  signed_release 12
  app_proc_lines() {
    printf '1 9-00:00:00 /sbin/launchd\n'
    if test -f "$CASE/running"; then printf '4242 %s %s\n4343 %s %s\n' "$FIX_ETIME" "$APP_BIN" "$FIX_ETIME" "$APP_BIN"; fi
  }
  live_install
  want_live_kept app process
  grep -qF "2 app processes run, not one" "$OUT" || fail 'the line does not say how many app processes run'
  want_no_held
)

# The app's file runs as other programs too: the `hylla` command through its link, and an agent's
# board server and gate that command starts. The app is the process Launch Services lists for the
# bundle; when that read fails or cannot be trusted, the one whose parent is launchd. app_state
# counts only the app, and still reads a list it cannot read as unknown. Each case names the
# process list, the parent list and the Launch Services answer it gives (ls_pids: "fail" when it
# cannot be read), and, where it matters, the lines app_lines prints.
t_k_app_state_tells_the_app_from_other_processes_of_its_file() (
  setup
  local a="$CASE/Hylla.app/Contents/MacOS/Hylla" name want ps_comm ps_parents ls_pids lines rc
  APP_BIN="$a"
  app_proc_lines() { test "$ps_comm" != fail || return 1; printf '%s' "$ps_comm"; }
  app_proc_parents() { test "$ps_parents" != fail || return 1; printf '%s' "$ps_parents"; }
  app_ls_pids() { test "$ls_pids" != fail || return 1; printf '%s' "$ls_pids"; }
  for name in app-alone app-and-board-server board-server-alone cli-through-the-link \
    parent-not-in-the-list parent-not-a-number no-process-of-the-file other-program-of-launchd \
    process-list-fails process-list-empty parent-list-fails parent-list-empty \
    ls-orphaned-board-server-is-not-the-app ls-app-started-from-a-shell ls-names-one-of-two \
    ls-lists-none ls-pid-not-in-the-list ls-pid-of-another-program ls-pid-not-a-number \
    ls-read-fails ls-but-process-list-fails; do
    ps_comm="1 9-00:00:00 /sbin/launchd${NL}" ps_parents="    1     0${NL}" ls_pids=fail lines=''
    case "$name" in
      app-alone) ps_comm+="100 01:00 $a$NL" ps_parents+="  100     1$NL" want=0 ;;
      app-and-board-server)
        ps_comm+="100 01:00 $a${NL}200 18:00:00 $a${NL}201 18:00:00 $a$NL"
        ps_parents+="  100     1${NL}  200   900${NL}  201   200$NL" want=0 ;;
      board-server-alone)
        ps_comm+="200 18:00:00 $a${NL}201 18:00:00 $a$NL"
        ps_parents+="  200   900${NL}  201   200$NL" want=1 ;;
      cli-through-the-link) ps_comm+="300 00:05 $a$NL" ps_parents+="  300   800$NL" want=1 ;;
      parent-not-in-the-list) ps_comm+="100 01:00 $a$NL" want=0 ;;
      parent-not-a-number) ps_comm+="100 01:00 $a$NL" ps_parents+="  100$NL" want=0 ;;
      no-process-of-the-file) want=1 ;;
      other-program-of-launchd) ps_comm+="400 01:00 /usr/bin/other$NL" ps_parents+="  400     1$NL" want=1 ;;
      process-list-fails) ps_comm=fail want=2 ;;
      process-list-empty) ps_comm='' want=2 ;;
      parent-list-fails) ps_comm+="100 01:00 $a$NL" ps_parents=fail want=2 ;;
      parent-list-empty) ps_comm+="100 01:00 $a$NL" ps_parents='' want=2 ;;
      # A board server whose starter died has launchd as parent; Launch Services lists no app.
      ls-orphaned-board-server-is-not-the-app)
        ps_comm+="200 18:00:00 $a$NL" ps_parents+="  200     1$NL" ls_pids='' want=1 ;;
      # An app started from a shell has a parent that is not launchd; Launch Services lists it.
      ls-app-started-from-a-shell)
        ps_comm+="300 00:05 $a$NL" ps_parents+="  300   800$NL" ls_pids="300$NL" want=0 lines="300 00:05" ;;
      ls-names-one-of-two)
        ps_comm+="100 01:00 $a${NL}200 18:00:00 $a$NL" ps_parents+="  100     1${NL}  200     1$NL" ls_pids="100$NL"
        want=0 lines="100 01:00" ;;
      ls-lists-none) ps_comm+="200 18:00:00 $a$NL" ps_parents+="  200   900$NL" ls_pids='' want=1 ;;
      # An answer that names no process of the app's file is not trusted: the parent test decides.
      ls-pid-not-in-the-list)
        ps_comm+="100 01:00 $a$NL" ps_parents+="  100     1$NL" ls_pids="555$NL" want=0 lines="100 01:00" ;;
      ls-pid-of-another-program)
        ps_comm+="400 01:00 /usr/bin/other${NL}200 18:00:00 $a$NL" ps_parents+="  400     1${NL}  200   900$NL"
        ls_pids="400$NL" want=1 ;;
      ls-pid-not-a-number)
        ps_comm+="100 01:00 $a$NL" ps_parents+="  100     1$NL" ls_pids="abc$NL" want=0 lines="100 01:00" ;;
      ls-read-fails) ps_comm+="200 18:00:00 $a$NL" ps_parents+="  200     1$NL" ls_pids=fail want=0 ;;
      ls-but-process-list-fails) ps_comm=fail ls_pids="100$NL" want=2 ;;
    esac
    rc=0
    app_state || rc=$?
    test "$rc" = "$want" || fail "$name: app_state ended $rc, wanted $want"
    if test -n "$lines"; then
      test "$(app_lines)" = "$lines" || fail "$name: app_lines printed [$(app_lines)], wanted [$lines]"
    fi
  done
)

# Launch Services is read with `lsappinfo find` and `info` only. Its answer is trusted only when
# it lists loginwindow (a session is there to read) and every line has the form it gives. Each
# case names what loginwindow's find, the bundle's find and each info print, and what
# app_ls_pids prints or that it fails.
t_k_launch_services_read() (
  setup
  local name ls_lw ls_found ls_info want rc got calls="$CASE/calls"
  APP="$CASE/Hylla.app"
  app_ls_pids() { script_app_ls_pids; }
  lsappinfo_read() {
    printf '%s\n' "$*" >> "$calls"
    case "$*" in
      'find bundleid=com.apple.loginwindow') printf '%s' "$ls_lw" ;;
      "-nonames find bundlepath=$APP") printf '%s' "$ls_found" ;;
      '-nonames info -only pid ASN:0x0-0xb:') printf '    pid = 11 !cgsConnection\n' ;;
      '-nonames info -only pid '*) printf '%s' "$ls_info" ;;
      *) printf 'unexpected lsappinfo call: %s\n' "$*" >> "$CASE/bad"; return 1 ;;
    esac
  }
  local one='[ NULL ]  [ NULL ]  '"${NL}"'    pid = 3256 !cgsConnection !signalled type=[ NULL ]'"${NL}"
  for name in one-app two-apps none-listed no-session find-not-asns info-without-pid info-empty info-two-pids; do
    ls_lw="ASN:0x0-0x1001-\"loginwindow\":${NL}" ls_found="ASN:0x0-0xa:${NL}" ls_info="$one"
    case "$name" in
      one-app) want="3256" ;;
      two-apps) ls_found="ASN:0x0-0xa: ASN:0x0-0xb:${NL}" want="3256${NL}11" ;;
      none-listed) ls_found='' want='' ;;
      no-session) ls_lw='' want=fail ;;
      find-not-asns) ls_found="something else${NL}" want=fail ;;
      info-without-pid) ls_info="[ NULL ]${NL}" want=fail ;;
      info-empty) ls_info='' want=fail ;;
      info-two-pids) ls_info="pid = 1 pid = 2${NL}" want=fail ;;
    esac
    rc=0
    got="$(app_ls_pids)" || rc=$?
    if test "$want" = fail; then
      test "$rc" != 0 || fail "$name: app_ls_pids printed [$got], wanted a failure"
    else
      test "$rc" = 0 || fail "$name: app_ls_pids failed ($rc); calls: $(tr '\n' ';' < "$calls")$(cat "$CASE/bad" 2>/dev/null)"
      test "$got" = "$want" || fail "$name: app_ls_pids printed [$got], wanted [$want]"
    fi
  done
  want_gone "$CASE/bad"
)

# An agent's board server and its gate run from the app's own file all through the install, as
# children of the agent. The install still sees the app quit, counts them in its log and never
# signals them, swaps, and its live check counts the one new app. It holds with Launch Services
# read, with Launch Services read while a server whose agent died has launchd as its parent, and
# with the parent test alone.
t_k_board_server_of_the_app_file_does_not_hold_the_install() (
  local mode
  for mode in launch-services launch-services-orphaned-server parent-test; do
    ( board_server_install "$mode" ) || fail "$mode"
  done
)
board_server_install() {
  setup
  eval "$(declare -f app_state | sed '1s/app_state/real_app_state/')"
  install_fixture
  signed_release 12
  app_state() { real_app_state; }
  # The board server's own parent: its agent, or launchd once that agent has died.
  SERVER_PARENT=4000
  case "$1" in
    launch-services*) app_ls_pids() { if test -f "$CASE/running"; then printf '4242\n'; fi; } ;;
  esac
  # Launch Services lists only the app, so the live check counts one app process of the two
  # whose parent is launchd.
  test "$1" != launch-services-orphaned-server || SERVER_PARENT=1
  app_proc_lines() {
    printf '1 9-00:00:00 /sbin/launchd\n5000 18:00:00 %s\n5001 18:00:00 %s\n' "$APP_BIN" "$APP_BIN"
    if test -f "$CASE/running"; then printf '4242 %s %s\n' "$FIX_ETIME" "$APP_BIN"; fi
  }
  app_proc_parents() {
    printf '1 0\n5000 %s\n5001 5000\n' "$SERVER_PARENT"
    if test -f "$CASE/running"; then printf '4242 1\n'; fi
  }
  live_install
  want_rc "$RC" 0
  grep -qF "APP QUIT seen" "$CASE/install.log" || fail "the quit was not seen: $(<"$OUT")"
  test "$(<"$APP_BIN")" = "$(<"$new_app/Contents/MacOS/Hylla")" || fail 'parts not swapped'
  grep -qF "LIVE CHECK PASSED" "$CASE/install.log" || fail "the live check did not pass: $(grep -F 'LIVE CHECK' "$CASE/install.log")"
  grep -qF "2 programs still run from the old bundle; they keep the old code until they start again" "$CASE/install.log" ||
    fail "the log does not count the programs of the old bundle"
}

t_k_live_wal_file_that_is_a_link_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  wal_link() { { mv "$DATA/work.db-wal" "$CASE/elsewhere-wal" && ln -s "$CASE/elsewhere-wal" "$DATA/work.db-wal"; } || fail fault; }
  live_fault wal_link
  live_install
  want_live_kept work.db open
  grep -qF "its -wal file is a link" "$OUT" || fail 'the line does not name the -wal link'
  test -L "$DATA/work.db-wal" || fail 'the link was changed'
  want_no_held
)

# lsof cannot list the app's files: no answer is never a pass.
t_k_live_lsof_that_fails_keeps_the_backup() (
  setup
  install_fixture
  signed_release 12
  lsof() { return 1; }
  live_install
  want_live_kept app held
  grep -qF "lsof cannot list the files of the app" "$OUT" || fail 'the line does not say lsof failed'
  want_no_held
)

# A run killed between the write of the held file and its rename leaves only the temporary name.
# The folder still counts as held: an install leaves it, says why, and the summary counts it.
t_g_held_file_under_its_temporary_name_still_holds() (
  setup
  complete_backup "$S0" "$ID9"
  printf 'format=%s\ncheck=%s\n' "$HELD_FORMAT" "$HELD_WHY" > "$BK/stable-$S0/$HELD_NAME.tmp" || fail fixture
  complete_backup "$S1" "$ID1"
  want_state "stable-$S0" own
  test "$C_HELD" = 1 || fail 'a folder with only the temporary name does not read as held'
  held_reason "$BK/stable-$S0"
  test "$HR" = "$HELD_WHY" || fail "reason: $HR"
  run_install_cleanup "$S1" "$ID1"
  want_rc "$RC" 0
  want_here "$BK/stable-$S0/$HELD_NAME.tmp"
  want_out "mine, older (held: its install's live check failed: $HELD_WHY), left alone"
  want_out "Nothing to remove."
)

# The summary counts only held folders of ours, gives their size together and the command, and
# goes to the log and to the terminal.
t_g_held_summary_counts_held_folders_and_their_size() (
  setup
  complete_backup "$S0" "$ID9"
  held_file "$BK/stable-$S0" "$HELD_WHY"
  complete_backup "$S1" "$ID1"
  printf 'format=%s\ncheck=x\n' "$HELD_FORMAT" > "$BK/stable-$S1/$HELD_NAME.tmp" || fail fixture
  complete_backup "$S2" "$ID2"
  mkdir "$BK/stable-$S3" && held_file "$BK/stable-$S3" "$HELD_WHY" || fail fixture
  LOG="$CASE/log"
  local want
  want="HELD BACKUPS: 2 in $BK, $(held_size "$BK/stable-$S0" "$BK/stable-$S1") together. Only you remove them: scripts/stable-install.sh --clean-only"
  held_summary 2> "$OUT" || fail 'the summary failed'
  test "$(<"$OUT")" = "$want" || fail "the terminal line is [$(<"$OUT")], wanted [$want]"
  grep -qF "$want" "$LOG" || fail 'the log lacks the summary'
  rm -- "$BK/stable-$S0/$HELD_NAME" "$BK/stable-$S1/$HELD_NAME.tmp" || fail fixture
  : > "$LOG"
  held_summary 2> "$OUT" || fail 'the summary failed'
  test -s "$OUT" && fail "a line with no held folder: $(<"$OUT")"
  test -s "$LOG" && fail 'a log line with no held folder'
  :
)

# --clean-only asks for held folders under their own yes, apart from the other folders of ours,
# and lists each held folder with why it is held before it asks. A yes to the other folders leaves
# the held one; any answer but yes to the held question leaves it.
t_d_held_folder_needs_its_own_yes() (
  setup
  complete_backup "$S0" "$ID9"
  complete_backup "$S1" "$ID1"
  held_file "$BK/stable-$S1" "$HELD_WHY"
  complete_backup "$S2" "$ID2"
  as_terminal
  answers yes no
  run_clean 0
  want_rc "$RC" 0
  want_gone "$BK/stable-$S0"
  want_here "$BK/stable-$S1/$HELD_NAME"
  want_out "Removed: stable-$S0"
  local first held ask
  first=$(grep -n "Type yes to remove these 1 folders:" "$OUT" | cut -d: -f1)
  held=$(grep -nE "^  stable-$S1  \[[^]]*\]  held: its install's live check failed: $HELD_WHY\$" "$OUT" | cut -d: -f1)
  ask=$(grep -n "Type yes to remove these 1 held folders:" "$OUT" | cut -d: -f1)
  test -n "$first" && test -n "$held" && test -n "$ask" || fail "a question or the held line is missing: $(<"$OUT")"
  test "$first" -lt "$held" && test "$held" -lt "$ask" || fail 'the held folder is not listed between the two questions'
  head -n "$first" "$OUT" | grep -E "^  stable-$S1  \[[^]]*\]\$" && fail 'the list for the first yes names the held folder'
  local a
  for a in no Yes y 'yes ' ''; do
    answers "$a"
    run_clean 0
    want_rc "$RC" 0
    want_here "$BK/stable-$S1/$HELD_NAME"
    want_out "Type yes to remove these 1 held folders:"
    want_no_out "Type yes to remove these 1 folders:"
  done
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_gone "$BK/stable-$S1"
  want_here "$BK/stable-$S2"
)

# A folder that becomes held between the list and the yes for the other folders is not removed
# under that yes.
t_d_folder_held_after_the_list_removes_nothing() (
  setup
  complete_backup "$S0" "$ID9"
  complete_backup "$S1" "$ID1"
  hold_it() { held_file "$BK/stable-$S0" "$HELD_WHY"; }
  yes_after hold_it
  run_clean 0
  want_rc "$RC" 9
  want_here "$BK/stable-$S0"
  want_out "NOTHING REMOVED: stable-$S0 is held since the list"
)

# A held folder whose held file is removed between the list and the yes for held folders is not
# removed under that yes, and nothing else is either.
t_d_folder_no_longer_held_after_the_list_removes_nothing() (
  setup
  complete_backup "$S0" "$ID9"
  held_file "$BK/stable-$S0" "$HELD_WHY"
  complete_backup "$S1" "$ID1"
  complete_backup "$S2" "$ID2"
  unhold_it() { rm -f -- "$BK/stable-$S0/$HELD_NAME" || exit 99; }
  yes_after unhold_it
  run_clean 0
  want_rc "$RC" 9
  want_here "$BK/stable-$S0"
  want_here "$BK/stable-$S1"
  want_here "$BK/stable-$S2"
  want_out "NOTHING REMOVED: stable-$S0 is no longer held"
)

# live_check_db with one answer replaced: BAD_FILE and BAD_SQL pick the query, BAD_LQ its answer.
# Sets up a live file and a copy that pass, so only the replaced answer fails.
bad_answer_fixture() {
  d="$CASE/live" c="$CASE/copy"
  mkdir "$d" "$c" || fail mkdir
  wal_db "$d/work.db" 'CREATE TABLE t(x); INSERT INTO t VALUES (1);'
  wal_db "$c/work.db" 'CREATE TABLE t(x); INSERT INTO t VALUES (1);'
  live_unit
  eval "$(declare -f live_query | sed '1s/live_query/real_query/')"
  BAD_FILE='' BAD_SQL='' BAD_LQ=''
  live_query() {
    real_query "$@" || return 1
    if test "$1" = "$BAD_FILE" && [[ $2 == *"$BAD_SQL"* ]]; then LQ=$BAD_LQ; fi
  }
}

# bad_case <file> <query part> <answer> <check> <why>: the check fails at that check with that
# reason. Sets LF_DAMAGE as the check leaves it.
bad_case() {
  BAD_FILE=$1 BAD_SQL=$2 BAD_LQ=$3 LF_DAMAGE='' LF_DB=work.db
  live_check_db work.db "$d/work.db" "$c/work.db" && fail "passed with [$3] from $1"
  test "$LF_CHECK: $LF_WHY" = "$4: $5" || fail "wrong reason: $LF_CHECK: $LF_WHY"
}

# A whole answer from the live file that no database gives proves damage: a schema version that
# is not a number, counts that are not one per table, a count that cannot be read. The same
# answer from the backup copy says nothing about the live file and holds nothing.
t_live_answer_that_no_database_gives_proves_damage_only_from_the_live_file() (
  setup
  local d c
  bad_answer_fixture
  live_check_db work.db "$d/work.db" "$c/work.db" || fail "the control failed: $LF_CHECK: $LF_WHY"
  bad_case "$d/work.db" 'PRAGMA user_version;' x schema "the schema version is not a number"
  test "$LF_DAMAGE" = 1 && live_damage_proven || fail 'a live version that is not a number proves no damage'
  bad_case "$c/work.db" 'PRAGMA user_version;' x schema "the backup copy's schema version is not a number"
  test -z "$LF_DAMAGE" && ! live_damage_proven || fail "the copy's version that is not a number proves damage"
  bad_case "$d/work.db" 'count(*)' "t|1${NL}t|1" rows "the counts are not one per table"
  test "$LF_DAMAGE" = 1 && live_damage_proven || fail 'live counts not one per table prove no damage'
  bad_case "$c/work.db" 'count(*)' "t|1${NL}t|1" rows "the backup copy's counts are not one per table"
  test -z "$LF_DAMAGE" && ! live_damage_proven || fail "the copy's counts not one per table prove damage"
  bad_case "$d/work.db" 'count(*)' 't|x' rows "the count of table t cannot be read"
  test "$LF_DAMAGE" = 1 && live_damage_proven || fail 'a live count that cannot be read proves no damage'
  bad_case "$c/work.db" 'count(*)' 't|x' rows "the backup copy's count of table t cannot be read"
  test -z "$LF_DAMAGE" && ! live_damage_proven || fail "the copy's count that cannot be read proves damage"
  bad_case "$d/work.db" 'PRAGMA journal_mode;' '' journal "the journal mode cannot be read"
  test "$LF_DAMAGE" = 1 && live_damage_proven || fail 'a journal mode that cannot be read proves no damage'
  # A journal mode that reads but is not wal is a setting: the data is judged and the log notes it.
  BAD_FILE="$d/work.db" BAD_SQL='PRAGMA journal_mode;' BAD_LQ=truncate LF_DAMAGE='' LOG="$CASE/note.log"
  live_check_db work.db "$d/work.db" "$c/work.db" ||
    fail "a journal mode that reads but is not wal failed: $LF_CHECK: $LF_WHY"
  test -z "$LF_DAMAGE" || fail 'a journal mode that reads but is not wal proves damage'
  grep -qF "LIVE CHECK NOTE: work.db: journal: the journal mode is truncate, not wal; judged all the same" "$LOG" ||
    fail 'the log does not note the journal mode'
)

# A query on the backup copy fails with an error: that says nothing about the live file, so the
# install keeps its backup, holds nothing, and says so.
t_k_live_failed_query_on_the_backup_copy_holds_nothing() (
  setup
  install_fixture
  signed_release 12
  bad_copy() { printf 'this is not a database\n' > "$BK/stable-$S1/settings.db" || fail fault; }
  live_fault bad_copy
  live_install
  want_live_kept settings.db schema
  want_out "the backup copy: sqlite3 answered with an error"
  want_no_held
  want_out "BACKUP NOT HELD: the check could not judge the data, so the next passed install removes this backup: $BK/stable-$S1"
)


# ---- M: the install's log ----

# fake_home: HOME is a folder of this test's own, never the person's.
fake_home() {
  export HOME="$CASE/home"
  case "$HOME" in
    "$ROOT"/?*) ;;
    *) echo "REFUSING: HOME is outside $ROOT"; exit 99 ;;
  esac
  mkdir -p -- "$HOME" || exit 99
  LOGS="$HOME/Library/Logs/Hylla/stable-install"
}

# aged <path> <days>: the path, or the link itself, was last written (its modification time) that
# many days ago.
aged() { touch -h -t "$(command date -v-"$2"d +%Y%m%d%H%M.%S)" -- "$1" || fail "aged $1"; }

# run_install_logged <log word>: run_install with that word as the log. Standard error goes to OUT
# and standard output to STDOUT, so a test can see that the line naming the log is on standard
# error. The signing stand-in writes to standard output, so STDOUT is not empty.
run_install_logged() {
  guard
  RC=0
  STDOUT="$CASE/stdout"
  (ask_app() { rm -- "$CASE/running"; }; main "$new_app" "$new_cli" "$1" "$CASE/release.json" "$team") </dev/null > "$STDOUT" 2> "$OUT" || RC=$?
}
want_log_line_on_stderr() { ! grep -qF 'The log of this install' "$STDOUT" || fail 'standard output names the log'; }

# The name of every own-named log in the log folder, one a line.
own_logs() {
  local p
  for p in "$LOGS"/*.log; do
    present "$p" || continue
    [[ ${p##*/} =~ ^[0-9A-F]{8}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{4}-[0-9A-F]{12}\.log$ ]] && printf '%s\n' "${p##*/}"
  done
}

# With an empty log word the log goes to ~/Library/Logs/Hylla/stable-install/<install id>.log, in
# a folder made with mode 700, and one line on standard error says where. A log of its own name
# last written 31 days ago goes once the install holds the lock.
t_m_empty_log_word_logs_under_library_logs() (
  setup
  fake_home
  install_fixture
  signed_release 12
  stamp_is "$S1"
  mkdir -p -- "${LOGS%/*}" && mkdir -m 700 -- "$LOGS" || fail mkdir
  printf 'old\n' > "$LOGS/$ID9.log"; aged "$LOGS/$ID9.log" 31
  run_install_logged ''
  want_rc "$RC" 0
  test "$(stat -f %Lp -- "$LOGS")" = 700 || fail "the log folder's mode is $(stat -f %Lp -- "$LOGS")"
  want_gone "$LOGS/$ID9.log"
  local names
  names="$(own_logs)"
  test "$(printf '%s\n' "$names" | grep -c .)" = 1 || fail "the log folder holds [$names], wanted one log"
  grep -qF "LIVE CHECK PASSED" "$LOGS/$names" || fail 'the log does not hold the install'
  grep -qF "Removed an old log: $ID9.log" "$LOGS/$names" || fail 'the log does not name the removed old log'
  test "$(grep -c "^The log of this install: $LOGS/$names$" "$OUT")" = 1 || fail 'the terminal does not say where the log is, once'
  want_log_line_on_stderr
  want_gone "$CASE/install.log"
)

# The log folder is made with mode 700 even when the folders above it are missing.
t_m_log_folder_is_made_with_mode_700() (
  setup
  fake_home
  INSTALL_ID=$ID1
  log_place '' || fail "log_place refused: $WHY"
  test "$LOG" = "$LOGS/$ID1.log" || fail "the log is $LOG"
  test -d "$LOGS" && ! test -L "$LOGS" || fail 'no log folder'
  test "$(stat -f %Lp -- "$LOGS")" = 700 || fail "the log folder's mode is $(stat -f %Lp -- "$LOGS")"
)

# The sweep removes, in the log folder only, regular files of its own log name last written (their
# modification time) more than 30 days ago. It never removes a foreign file, a sub-folder, a link or what a link names, or
# anything outside the folder.
t_m_sweep_removes_only_its_own_old_logs() (
  setup
  fake_home
  local lower=aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee
  mkdir -p -- "$LOGS/sub" "$CASE/outside" || fail mkdir
  printf 'x' > "$LOGS/$ID1.log"; aged "$LOGS/$ID1.log" 31
  printf 'x' > "$LOGS/$lower.log"; aged "$LOGS/$lower.log" 40
  printf 'x' > "$LOGS/$ID2.log"; aged "$LOGS/$ID2.log" 29
  printf 'x' > "$LOGS/notes.txt"; aged "$LOGS/notes.txt" 400
  printf 'x' > "$LOGS/install.log"; aged "$LOGS/install.log" 400
  printf 'x' > "$LOGS/$ID3.log.bak"; aged "$LOGS/$ID3.log.bak" 400
  printf 'x' > "$LOGS/$ID3.log"; aged "$LOGS/$ID3.log" 2
  mkdir -- "$LOGS/$ID9.log" || fail mkdir; aged "$LOGS/$ID9.log" 400
  printf 'x' > "$LOGS/sub/$ID1.log"; aged "$LOGS/sub/$ID1.log" 400; aged "$LOGS/sub" 400
  local far=12345678-1234-1234-1234-123456789012
  printf 'x' > "$CASE/outside/$far.log"; aged "$CASE/outside/$far.log" 400
  ln -s -- "$CASE/outside/$far.log" "$LOGS/$far.log" || fail ln; aged "$LOGS/$far.log" 400
  printf 'x' > "$HOME/Library/Logs/Hylla/$ID1.log"; aged "$HOME/Library/Logs/Hylla/$ID1.log" 400
  LOG_DIR="$LOGS" LOG="$CASE/sweep.log"; : > "$LOG"
  log_sweep || fail "the sweep failed: $(cat -- "$LOG")"
  want_gone "$LOGS/$ID1.log"
  want_gone "$LOGS/$lower.log"
  for p in "$LOGS/$ID2.log" "$LOGS/notes.txt" "$LOGS/install.log" "$LOGS/$ID3.log.bak" "$LOGS/$ID3.log" \
    "$LOGS/$ID9.log" "$LOGS/sub/$ID1.log" "$LOGS/$far.log" "$CASE/outside/$far.log" "$HOME/Library/Logs/Hylla/$ID1.log"; do
    want_here "$p"
  done
  test -L "$LOGS/$far.log" || fail 'the link was changed'
  test "$(grep -c 'Removed an old log: ' "$LOG")" = 2 || fail "the log names [$(grep 'Removed an old log' "$LOG")]"
)

# A caller-named log still wins: the install writes there and makes no log folder.
t_m_caller_named_log_wins() (
  setup
  fake_home
  install_fixture
  signed_release 12
  stamp_is "$S1"
  run_install_logged "$CASE/install.log"
  want_rc "$RC" 0
  grep -qF "LIVE CHECK PASSED" "$CASE/install.log" || fail 'the named log does not hold the install'
  want_gone "$LOGS"
  test "$(grep -c "^The log of this install: $CASE/install.log$" "$OUT")" = 1 || fail 'the terminal does not say where the log is, once'
  want_log_line_on_stderr
)

# A run refused after its log is placed removes no old log: the lock is another run's, or an
# earlier install is unfinished. Neither run asks the app to quit.
t_m_refused_run_removes_no_old_log() (
  setup
  fake_home
  install_fixture
  signed_release 12
  stamp_is "$S1"
  mkdir -p -- "${LOGS%/*}" && mkdir -m 700 -- "$LOGS" || fail mkdir
  printf 'old\n' > "$LOGS/$ID9.log"; aged "$LOGS/$ID9.log" 31
  local name want
  for name in lock-held unfinished-install; do
    case "$name" in
      lock-held) mkdir -- "$BK/$LOCK_NAME" || fail "$name"; want=7 ;;
      unfinished-install)
        rmdir -- "$BK/$LOCK_NAME" && { test -d "$STATE" || mkdir -m 700 -- "$STATE"; } && : > "$STATE/.install-pending" || fail "$name"
        want=6 ;;
    esac
    run_install_logged ''
    test "$RC" = "$want" || fail "$name: exit code $RC, wanted $want: $(<"$OUT")"
    grep -qF 'The log of this install: ' "$OUT" || fail "$name: the run stopped before its log was placed"
    present "$LOGS/$ID9.log" || fail "$name: the old log was removed"
    test -f "$CASE/running" || fail "$name: the app was asked to quit"
  done
)

# A log folder that is a link stops the install before any step, with a clear line, and nothing
# behind the link is touched, with an empty log word and with a named log alike.
t_m_log_folder_that_is_a_link_refuses() (
  setup
  fake_home
  install_fixture
  signed_release 12
  stamp_is "$S1"
  mkdir -p -- "${LOGS%/*}" "$CASE/elsewhere" || fail mkdir
  printf 'x' > "$CASE/elsewhere/$ID1.log"; aged "$CASE/elsewhere/$ID1.log" 400
  ln -s -- "$CASE/elsewhere" "$LOGS" || fail ln
  local word
  for word in '' "$CASE/install.log"; do
    run_install_logged "$word"
    want_rc "$RC" 2
    want_out "ABORT: the log folder $LOGS is a link; nothing done"
    want_here "$CASE/elsewhere/$ID1.log"
    test -f "$CASE/running" || fail 'the app was asked to quit'
    test "$(<"$APP_BIN")" = old-app || fail 'the old app was moved'
    want_names ""
    for p in "$CASE/elsewhere"/* "$CASE/elsewhere"/.*; do
      case "${p##*/}" in . | .. | "$ID1.log") ;; *) ! present "$p" || fail "a log was written behind the link: ${p##*/}" ;; esac
    done
  done
)

keeper_loaded() {
  mkdir -p "$HOME/Library/LaunchAgents" || fail fixture
  (umask 077; keeper_plist > "$HOME/Library/LaunchAgents/app.hylla.keeper.plist") || fail plist
  touch "$CASE/loaded"
}

t_keeper_first_install_interrupted_before_swap() (
  setup
  install_fixture
  mkdir -m 700 "$STATE" "$STATE/keeper-paused" || fail fixture
  (main --recover) || fail recovery
  want_gone "$CASE/loaded"
  want_gone "$HOME/Library/LaunchAgents/app.hylla.keeper.plist"
  want_gone "$STATE/keeper-paused"
)

t_keeper_old_reopen() (
  setup
  install_fixture
  signed_release 12
  keeper_loaded
  ditto() { return 1; }
  run_install
  want_rc "$RC" 5
  want_here "$CASE/running"
  want_here "$CASE/loaded"
  want_gone "$STATE/keeper-paused"
)

t_keeper_unreadable_login_items() (
  setup
  install_fixture
  signed_release 12
  LOGIN_FAIL=1
  run_install
  want_rc "$RC" 0
  want_names ""
  want_out "Crash keeper OFF"
  want_out "scripts/stable-install.sh --recover"
  want_here "$STATE/keeper-paused"
  want_gone "$CASE/loaded"
  want_out 'cannot tell whether Login Items allows it'
)

t_keeper_unknown_login_item() (
  setup
  install_fixture
  signed_release 12
  DISABLED='  "app.hylla.keeper" => unknown'
  run_install
  want_rc "$RC" 0
  want_names ""
  want_out "Crash keeper OFF"
  want_out "scripts/stable-install.sh --recover"
  want_here "$STATE/keeper-paused"
  want_gone "$CASE/loaded"
  want_out 'cannot tell whether Login Items allows it'
)

t_keeper_missing_block() (
  setup
  install_fixture
  signed_release 12
  MISSING_BLOCK=1
  run_install
  want_rc "$RC" 0
  want_gone "$CASE/loaded"
  want_out 'cannot tell whether Login Items allows it'
)

t_keeper_upgrade_owned() (
  setup
  install_fixture
  signed_release 12
  keeper_loaded
  local plist="$HOME/Library/LaunchAgents/app.hylla.keeper.plist"
  /usr/bin/plutil -insert OldKey -bool YES "$plist" || fail fixture
  run_install
  want_rc "$RC" 0
  keeper_plist | cmp -s - "$plist" || fail 'not upgraded'
  want_here "$CASE/loaded"
)

t_keeper_downgrade() (
  setup
  install_fixture
  keeper_loaded
  /usr/bin/plutil -create xml1 "$new_app/Contents/Info.plist" || fail fixture
  signed_release 12
  run_install
  want_rc "$RC" 0
  want_gone "$CASE/loaded"
  want_gone "$HOME/Library/LaunchAgents/app.hylla.keeper.plist"
  want_out 'no watcher mode'
)

t_keeper_disabled() (
  setup
  install_fixture
  signed_release 12
  DISABLED='  "app.hylla.keeper" => disabled'
  run_install
  want_rc "$RC" 0
  want_gone "$CASE/loaded"
  grep -q 'off in Login Items' "$CASE/install.log" || fail 'silent disable'
  ! grep -Eq '^(bootstrap|enable) ' "$CASE/keeper.calls" || fail 'overrode Login Items'
)

t_keeper_publication_interrupted_before_reopen() (
  setup
  install_fixture
  signed_release 12
  # Interrupt immediately after publication of .install-reopen.
  mv() {
    command mv "$@" || return 1
    if test "${!#}" = "$STATE/.install-reopen"; then exit 143; fi
  }
  run_install
  want_rc "$RC" 143
  want_here "$STATE/.install-reopen"
  want_gone "$CASE/loaded"
  (main --recover) || fail recovery
  want_here "$CASE/running"
  want_here "$CASE/loaded"
  want_gone "$STATE/keeper-paused"
)

t_keeper_recovery() (
  setup
  install_fixture
  signed_release 12
  BOOTSTRAP_FAIL=1
  run_install
  want_rc "$RC" 0
  want_names ""
  want_out "Crash keeper OFF"
  want_out "scripts/stable-install.sh --recover"
  want_here "$STATE/keeper-paused"
  want_gone "$CASE/loaded"
  (main --recover) > "$OUT" 2>&1 || fail 'watcher broke recovery'
  want_out 'Crash keeper OFF'
  BOOTSTRAP_FAIL=0
  (main --recover) || fail recovery
  want_here "$CASE/loaded"
  want_gone "$STATE/keeper-paused"
)

t_keeper_unknown_job_state() (
  setup
  install_fixture
  signed_release 12
  ABSENT_RC=5
  run_install
  want_rc "$RC" 2
  want_here "$CASE/running"
  want_gone "$CASE/opened"
  want_here "$STATE/keeper-paused"
)

t_keeper_foreign_plist() (
  setup
  install_fixture
  signed_release 12
  mkdir -p "$HOME/Library/LaunchAgents" || fail fixture
  local plist="$HOME/Library/LaunchAgents/app.hylla.keeper.plist"
  printf 'not ours' > "$plist"
  touch "$CASE/loaded"
  run_install
  want_rc "$RC" 2
  want_here "$CASE/loaded"
  want_gone "$CASE/opened"
  want_out "$plist"
  test "$(<"$plist")" = 'not ours' || fail 'overwrote another job'
)

want_keeper_off_last() {
  local last
  last=$(tail -n 1 "$OUT")
  case "$last" in
    "Crash keeper OFF: $1"*"scripts/stable-install.sh --recover") ;;
    *) fail "missing final OFF warning for $1: $last" ;;
  esac
}

t_keeper_loaded_without_plist() (
  setup
  install_fixture
  signed_release 12
  touch "$CASE/loaded"
  run_install
  want_rc "$RC" 2
  want_here "$CASE/loaded"
  want_gone "$CASE/opened"
  want_keeper_off_last 'the job is loaded but its plist is missing'
)

t_keeper_wrong_program() (
  setup
  install_fixture
  signed_release 12
  keeper_loaded
  local plist="$HOME/Library/LaunchAgents/app.hylla.keeper.plist"
  /usr/bin/plutil -replace ProgramArguments.0 -string /other/program "$plist" || fail fixture
  run_install
  want_rc "$RC" 2
  want_out "$plist"
  want_here "$CASE/loaded"
  want_gone "$CASE/opened"
  test "$(/usr/bin/plutil -extract ProgramArguments.0 raw -o - "$plist")" = /other/program || fail 'overwrote foreign program'
)

t_keeper_lingering_job() (
  setup
  install_fixture
  signed_release 12
  keeper_loaded
  LINGER=1
  run_install
  want_keeper_off_last 'watcher still loaded'
  want_rc "$RC" 2
  want_here "$CASE/running"
  want_gone "$CASE/opened"
  want_here "$STATE/keeper-paused"
)

t_keeper_bootout_failure() (
  setup
  install_fixture
  signed_release 12
  keeper_loaded
  BOOTOUT_FAIL=1
  run_install
  want_keeper_off_last 'could not unload the watcher'
  want_rc "$RC" 2
  want_here "$CASE/running"
  want_gone "$CASE/opened"
  want_here "$STATE/keeper-paused"
)

t_keeper_install() (
  setup
  fake_home
  install_fixture
  signed_release 12
  keeper_loaded
  EXTRA_BLOCK=1
  DISABLED='"app.hylla.keeper" => enabled'
  guard
  RC=0
  (ask_app() {
    if present "$CASE/loaded" || ! present "$STATE/keeper-paused"; then exit 98; fi
    rm -- "$CASE/running"
  }
  main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null > "$OUT" 2>&1 || RC=$?
  want_rc "$RC" 0
  want_here "$CASE/loaded"
  want_gone "$STATE/keeper-paused"
  want_here "$HOME/Library/LaunchAgents/app.hylla.keeper.plist"
  grep -Fxq "bootout gui/$UID/app.hylla.keeper" "$CASE/keeper.calls" || fail 'not unloaded'
  grep -Fxq "bootstrap gui/$UID $HOME/Library/LaunchAgents/app.hylla.keeper.plist" "$CASE/keeper.calls" || fail 'not loaded'
  grep -A 1 'LIVE CHECK PASSED' "$CASE/install.log" | grep -q 'keeper is on' || fail 'keeper not restored after live check'
)

t_keeper_plist() (
  setup
  keeper_plist > "$CASE/agent" || fail 'no plist'
  python3 -I - "$CASE/agent" <<'PYTHON' || fail 'unexpected launch agent'
import plistlib, sys
with open(sys.argv[1], 'rb') as f:
    assert plistlib.load(f) == {
        'Label': 'app.hylla.keeper', 'KeepAlive': True, 'ThrottleInterval': 60,
        'ProgramArguments': ['/Applications/Hylla.app/Contents/MacOS/hylla-sessions', '--app-keeper'],
    }
PYTHON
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
