#!/bin/bash
# Test stand-ins replace script functions and are called by the script, and each test is a
# subshell on purpose.
# shellcheck source-path=SCRIPTDIR disable=SC2329,SC2030,SC2031
# Tests for the one-way-back clean-up in scripts/stable-install.sh, and for the text index check
# an install and the clean-up both run on a database copy. Plain bash; it needs only what
# the script needs (macOS stat, find, rm, shasum, sort, awk, sqlite3).
#
#   bash scripts/stable-install.test.sh
#
# It sources the script, which then defines its functions and runs nothing, and calls the
# clean-up functions and the text index check directly. No test runs an install step. Every test makes its own folder
# under one mktemp -d root and removes it when it ends; the root goes on exit. HOME points into
# the root, and every call into the script first checks that the backups variable names a folder
# inside the root, so no test can reach the real backups folder or fall back to the default.
#
# What the text checks do not run. Two tests (group G, and the lock test beside it) read the
# script's text for the order of its lines, and so does the last test of group J. They do not
# run install_main. So these are not
# exercised by any test here: the route from three arguments into install_main (only the count of
# arguments is run), the gate that keeps the clean-up from a failed swap (swap_ok), and what the
# loser of the lock does after the quit, and what the install does with each answer of the text
# index check. A
# change that keeps the line order and breaks the behaviour passes them.
#
# The text index tests (group J) make a board file by hand: the `nodes` columns and the
# `nodes_fts` table and triggers are copied from crates/hylla-storage-sqlite/src (schema.rs,
# search.rs), with a plain default for uuid. The file is not made through the storage crate, so a
# later change of that schema is not followed here.
#
# Coverage debt: the tests of a kept pair or a candidate on another device give the decision a
# made-up walk (a stand-in for walk_stat). They prove what the script decides from that metadata.
# They do not prove that a real mounted volume is seen: no test mounts one.
#
# The typed yes needs a terminal. The production `confirm` is tested on its own (no terminal, end
# of input, near-yes answers). Flow tests stand in for the person by replacing `stdin_is_terminal`
# (answers then come from a file) or `confirm` itself (to change the disk between list and yes).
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

# No positional arguments reach the sourced file.
set --
# shellcheck source=stable-install.sh
. "$SCRIPT"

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
  STATE="$CASE/.hylla-stable-install"
  BK="$CASE/backups"
  OUT="$CASE/out"
  mkdir "$BK" || exit 99
  : > "$CASE/answers"
  : > "$OUT"
  export HYLLA_STABLE_BACKUPS_DIR="$BK"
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

# old_half <stamp> <id>: a prev folder in the shape an install leaves, with a marker and no
# completion.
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

# pair <stamp> <id>: a complete pair, as a passed install leaves it.
pair() {
  if ! { backup_half "$1" "$2" "$ALL_COPIES" && publish_complete "$BK/stable-$1" "$2" &&
    old_half "$1" "$2" && publish_complete "$BK/prev-$1" "$2"; }; then
    echo "fixture failed"
    exit 99
  fi
}

# unmarked <stamp>: an old-style pair with no marker at all.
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

t_a_good_pair_is_own_and_paired() (
  setup
  pair "$S1" "$ID1"
  want_state "stable-$S1" own
  test "$C_COMPLETE" = 1 || fail "stable not complete"
  want_state "prev-$S1" own
  test "$C_COMPLETE" = 1 || fail "prev not complete"
  scan_backups
  idx_of "stable-$S1" || fail "not scanned"
  test "${E_PAIRED[IDX]}" = 1 || fail "stable not paired"
  idx_of "prev-$S1" || fail "not scanned"
  test "${E_PAIRED[IDX]}" = 1 || fail "prev not paired"
)

t_a_symlinked_folder_is_not_mine() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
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
# the first list, marked incomplete. Its complete half has no complete partner, so it is no way
# back by itself: it is offered too, marked no partner.
t_a_older_halves_of_a_dead_install_are_both_offered() (
  setup
  backup_half "$S1" "$ID1" hylla.db
  old_half "$S1" "$ID1"
  publish_complete "$BK/prev-$S1" "$ID1"
  pair "$S3" "$ID3"
  want_state "stable-$S1" own
  test "$C_COMPLETE" = 0 || fail "seen as complete"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "mine, older, incomplete: offered"
  want_out "mine, older, no partner: offered"
  want_out "Type yes to remove these 2 folders:"
  grep -qE "^  stable-$S1  \[.*\]  incomplete: an install did not finish it; it may still hold an old app or database copies$" "$OUT" ||
    fail "the list line of stable-$S1 does not say incomplete"
  grep -qE "^  prev-$S1  \[.*\]  no partner: the other half of this install is missing$" "$OUT" ||
    fail "the list line of prev-$S1 does not say no partner"
  want_out "Removed: prev-$S1 stable-$S1"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S3"
  want_here "$BK/prev-$S3"
)

# ---- I: folders an install began and did not finish ----

# incomplete_pair <stamp> <id>: both folders of an install that died before either was complete.
incomplete_pair() {
  if ! { backup_half "$1" "$2" "$ALL_COPIES" && old_half "$1" "$2"; }; then
    echo "fixture failed"
    exit 99
  fi
}

t_i_incomplete_without_a_yes_stays() (
  setup
  incomplete_pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  as_terminal
  answers no
  run_clean 0
  want_rc "$RC" 0
  want_out "Type yes to remove these 2 folders:"
  want_out "Nothing removed."
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# One that is not older than the kept pair may be an install still at work.
t_i_incomplete_not_older_than_the_kept_pair_is_left_alone() (
  setup
  pair "$S2" "$ID2"
  incomplete_pair "$S3" "$ID3"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "Kept, the one way back: stable-$S2 and prev-$S2"
  want_out "incomplete, not older than the kept pair, left alone"
  want_no_out "Type yes"
  want_out "Nothing to remove."
  want_here "$BK/stable-$S3"
  want_here "$BK/prev-$S3"
)

# The newest install failed at its swap: its backup is complete, its old-app folder is not, and
# that folder may hold the only copy of the old app. The older complete pair is kept and neither
# folder of the failed install is offered.
t_i_failed_swap_newer_than_the_kept_pair_is_left_alone() (
  setup
  pair "$S1" "$ID1"
  if ! { backup_half "$S3" "$ID3" "$ALL_COPIES" && publish_complete "$BK/stable-$S3" "$ID3" &&
    old_half "$S3" "$ID3"; }; then
    fail "the fixture failed"
  fi
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "Kept, the one way back: stable-$S1 and prev-$S1"
  want_out "incomplete, not older than the kept pair, left alone"
  want_out "no partner, not older than the kept pair, left alone"
  want_no_out "Type yes"
  want_out "Nothing to remove."
  want_here "$BK/stable-$S3"
  want_here "$BK/prev-$S3/Hylla.app"
)

# An older incomplete folder that holds a mount (a made-up walk says so) is left alone; its
# other half is still offered.
t_i_older_incomplete_holding_a_mount_is_left_alone() (
  setup
  incomplete_pair "$S1" "$ID1"
  pair "$S3" "$ID3"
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

# The clean-up an install reaches offers older incomplete folders beside older complete pairs,
# under the one yes.
t_i_install_offers_older_incomplete_with_older_pairs() (
  setup
  incomplete_pair "$S0" "$ID9"
  pair "$S1" "$ID1"
  pair "$S2" "$ID2"
  as_terminal
  answers yes
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 0
  want_out "Type yes to remove these 4 folders:"
  want_gone "$BK/stable-$S0"
  want_gone "$BK/prev-$S0"
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S2"
  want_here "$BK/prev-$S2"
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
    pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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

# ---- B: the kept pair ----

t_b_shared_stamp_with_different_ids_is_not_a_pair() (
  setup
  backup_half "$S1" "$ID1" hylla.db
  publish_complete "$BK/stable-$S1" "$ID1"
  old_half "$S1" "$ID2"
  publish_complete "$BK/prev-$S1" "$ID2"
  pair "$S3" "$ID3"
  scan_backups
  idx_of "stable-$S1" && test "${E_PAIRED[IDX]}" = 0 || fail "stable seen as paired"
  idx_of "prev-$S1" && test "${E_PAIRED[IDX]}" = 0 || fail "prev seen as paired"
  # Neither is a way back by itself: each is listed as having no partner, and without a yes
  # both stay.
  as_terminal
  answers no
  run_clean 0
  want_rc "$RC" 0
  want_out "Kept, the one way back: stable-$S3 and prev-$S3"
  grep -qE "^  stable-$S1  \[.*\]  no partner: the other half of this install is missing$" "$OUT" ||
    fail "the list line of stable-$S1 does not say no partner"
  grep -qE "^  prev-$S1  \[.*\]  no partner: the other half of this install is missing$" "$OUT" ||
    fail "the list line of prev-$S1 does not say no partner"
  want_out "Nothing removed."
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# A complete folder with no partner that is not older than the kept pair stays; so does one that
# changed after the list.
t_b_no_partner_not_older_than_the_kept_pair_is_left_alone() (
  setup
  pair "$S1" "$ID1"
  if ! { backup_half "$S3" "$ID3" "$ALL_COPIES" && publish_complete "$BK/stable-$S3" "$ID3"; }; then
    fail "the fixture failed"
  fi
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_out "Kept, the one way back: stable-$S1 and prev-$S1"
  want_out "no partner, not older than the kept pair, left alone"
  want_no_out "Type yes"
  want_here "$BK/stable-$S3"
)

t_b_no_partner_changed_before_yes_removes_nothing() (
  local change why
  uncompleted() { rm "$BK/stable-$S1/$COMPLETE_NAME"; }
  grown() { printf 'x\n' > "$BK/stable-$S1/added"; }
  # Its partner turns up complete: the folder itself is unchanged, the words "no partner" are not.
  partnered() { old_half "$S1" "$ID1" && publish_complete "$BK/prev-$S1" "$ID1"; }
  for change in uncompleted grown partnered; do
    case "$change" in
      uncompleted) why="stable-$S1: its marker is no longer valid and complete" ;;
      partnered) why="stable-$S1 now has a complete partner, prev-$S1" ;;
      *) why="stable-$S1 changed inside" ;;
    esac
    setup
    if ! { backup_half "$S1" "$ID1" "$ALL_COPIES" && publish_complete "$BK/stable-$S1" "$ID1"; }; then
      fail "the fixture failed"
    fi
    pair "$S3" "$ID3"
    yes_after "$change"
    run_clean 0
    want_rc "$RC" 9
    want_out "NOTHING REMOVED: $why"
    want_here "$BK/stable-$S1"
  done
)

# Two pairs with one stamp cannot be built: a pair's names are fixed by its stamp
# (stable-<s>, prev-<s>) and a marker must name exactly that partner. The nearest case is markers
# that cross stamps, which are invalid; with no complete pair left, nothing is removed.
t_b_cross_stamp_markers_are_not_a_pair() (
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
  want_out "no complete pair"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S2"
)

t_b_install_keeps_its_pair_older_offered_newer_left() (
  setup
  pair "$S1" "$ID1"
  pair "$S2" "$ID2"
  pair "$S3" "$ID3"
  as_terminal
  answers yes
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 0
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_here "$BK/stable-$S2/hylla.db"
  want_here "$BK/prev-$S2/hylla"
  want_here "$BK/stable-$S3"
  want_here "$BK/prev-$S3"
  want_out "mine, not older than the kept pair, left alone"
)

t_b_clean_only_keeps_the_newest_pair() (
  setup
  pair "$S1" "$ID1"
  pair "$S2" "$ID2"
  pair "$S3" "$ID3"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 0
  want_gone "$BK/stable-$S1"
  want_gone "$BK/prev-$S1"
  want_gone "$BK/stable-$S2"
  want_gone "$BK/prev-$S2"
  want_here "$BK/stable-$S3/work.db"
  want_here "$BK/prev-$S3/Hylla.app"
  want_out "Kept, the one way back: stable-$S3 and prev-$S3"
)

t_b_kept_pair_missing_copy_refuses_all() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  rm "$BK/stable-$S3/work.db"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "copy work.db is missing"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# The fixture itself: a made pair passes the kept pair's check, so a later refusal is the fault a
# test made and not the fixture's.
t_a_fixture_pair_passes_the_kept_check() (
  setup
  pair "$S3" "$ID3"
  KEPT_B="stable-$S3" KEPT_P="prev-$S3" KEPT_ID="$ID3"
  kept_pair_validate || fail "a made pair fails the kept pair's check: $WHY"
  kept_identity || fail "a made pair has no identity"
)

# The kept backup must hold every database an install copies: a marker that lists fewer, or more,
# is not a way back, whatever the copies it does list look like.
t_b_kept_pair_other_copy_set_refuses_all() (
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
t_b_kept_pair_marker_list_alone_refuses() (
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

# A kept half swapped for a link after the list: the check before the first removal refuses it by
# its shape, before it follows the link anywhere.
t_d_kept_half_swapped_for_a_link_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  swap_kept() { mv "$BK/prev-$S3" "$CASE/moved" && ln -s "$CASE/moved" "$BK/prev-$S3"; }
  yes_after swap_kept
  run_clean 0
  want_rc "$RC" 9
  want_out "the kept pair: prev-$S3 is missing or a link"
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

# kept_mount_case <stable|prev>: that half of the kept pair reports an entry on another device (a
# stand-in walk: no volume is mounted here). Every removal is refused, and no database is opened.
kept_mount_case() {
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  FOREIGN_HALF="$1-$S3"
  walk_stat() {
    # shellcheck disable=SC2034
    W_COUNT=1 W_BYTES=1 W_FP=stand-in W_FOREIGN=0
    case "$1" in */"$FOREIGN_HALF") W_FOREIGN=1 ;; esac
    return 0
  }
  sqlite3() { echo opened >> "$CASE/opened"; command sqlite3 "$@"; }
  kept_file() { echo opened >> "$CASE/opened"; return 0; }
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept pair failed its check: $FOREIGN_HALF holds a mount or sits on another volume"
  want_no_out "Type yes"
  want_gone "$CASE/opened"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
}

t_b_kept_backup_on_another_device_refuses_before_reading() (kept_mount_case stable)
t_b_kept_old_app_on_another_device_refuses_before_reading() (kept_mount_case prev)

# The kept pair's identity refuses a mount by itself too: a mount that appears between the check
# and the identity read is not recorded as a good state.
t_b_kept_identity_refuses_a_mount() (
  local half
  setup
  pair "$S3" "$ID3"
  KEPT_B="stable-$S3" KEPT_P="prev-$S3" KEPT_ID="$ID3"
  kept_identity || fail "a plain kept pair has no identity"
  walk_stat() {
    # shellcheck disable=SC2034
    W_COUNT=1 W_BYTES=1 W_FP=stand-in W_FOREIGN=0
    case "$1" in */"$FOREIGN_HALF") W_FOREIGN=1 ;; esac
    return 0
  }
  for half in stable prev; do
    FOREIGN_HALF="$half-$S3"
    ! kept_identity || fail "the identity of a kept pair whose $half half holds a mount was taken"
  done
)

t_b_kept_pair_zero_copies_refuses_all() (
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

t_b_kept_pair_corrupt_copy_refuses_all() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  printf 'this is not a database\n' > "$BK/stable-$S3/work.db"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "copy work.db fails its integrity check"
  want_here "$BK/stable-$S1"
)

t_b_kept_pair_missing_old_app_refuses_all() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  rm -rf -- "$BK/prev-$S3/Hylla.app"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "Hylla.app is missing"
  want_here "$BK/prev-$S1"
)

# A failed swap leaves this install's prev folder without its completion file.
t_b_failed_swap_pair_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  backup_half "$S2" "$ID2" hylla.db
  publish_complete "$BK/stable-$S2" "$ID2"
  old_half "$S2" "$ID2"
  as_terminal
  answers yes
  run_install_cleanup "$S2" "$ID2"
  want_rc "$RC" 9
  want_out "is not a complete pair"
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

# ---- G: the install reaches the clean-up only after a passed swap ----

# The paired-install fixture below refuses a cleanup call even when a terminal is available.
# Explicit --clean-only confirmation and candidate retention are exercised separately.

# The kept old app must be a way back that can be used: each made-up fault refuses every removal.
t_b_kept_old_app_that_is_not_usable_refuses_all() (
  local fault
  empty_bundle() { rm -rf -- "$BK/prev-$S3/Hylla.app/Contents"; }
  empty_plist() { : > "$BK/prev-$S3/Hylla.app/Contents/Info.plist"; }
  empty_app_program() { : > "$BK/prev-$S3/Hylla.app/Contents/MacOS/Hylla"; }
  cut_app_program() { printf 'cut\n' > "$BK/prev-$S3/Hylla.app/Contents/MacOS/Hylla"; }
  app_program_not_executable() { chmod 644 "$BK/prev-$S3/Hylla.app/Contents/MacOS/Hylla"; }
  empty_program() { : > "$BK/prev-$S3/hylla"; }
  cut_program() { printf 'cut\n' > "$BK/prev-$S3/hylla"; }
  program_not_executable() { chmod 644 "$BK/prev-$S3/hylla"; }
  program_is_a_link() {
    mv "$BK/prev-$S3/hylla" "$CASE/elsewhere" && ln -s "$CASE/elsewhere" "$BK/prev-$S3/hylla"
  }
  bundle_part_is_a_link() {
    mv "$BK/prev-$S3/Hylla.app/Contents" "$CASE/contents" &&
      ln -s "$CASE/contents" "$BK/prev-$S3/Hylla.app/Contents"
  }
  for fault in empty_bundle empty_plist empty_app_program cut_app_program \
    app_program_not_executable empty_program cut_program program_not_executable \
    program_is_a_link bundle_part_is_a_link; do
    setup
    pair "$S1" "$ID1"
    pair "$S3" "$ID3"
    "$fault" || fail "$fault: the fixture failed"
    as_terminal
    answers yes
    run_clean 0
    want_rc "$RC" 9
    want_out "NOTHING REMOVED: the kept pair failed its check"
    want_here "$BK/stable-$S1"
    want_here "$BK/prev-$S1"
  done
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
    pair "$S3" "$ID3"
    "$fault" || fail "$fault: the fixture failed"
    as_terminal
    answers yes
    run_clean 0
    want_rc "$RC" 9
    want_out "NOTHING REMOVED: the kept pair failed its check: stable-$S3: copy work.db"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  want_here "$BK/prev-$S3"
  want_here "$BK/other"
  want_here "$BK/notes.txt"
)

t_c_unmarked_not_offered_without_the_flag() (
  setup
  unmarked "$S1"
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S2" "$ID2"
  unmarked "$S3"
  mkdir "$BK/other" "$CASE/target"
  ln -s "$CASE/target" "$BK/stable-$S1"
  printf 'x\n' > "$BK/prev-$S0"
  as_terminal
  answers yes yes
  run_clean 1
  want_rc "$RC" 0
  want_out "unmarked, not older than the kept pair, left alone"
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
  pair "$S3" "$ID3"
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
  test "${n//[!0-9]/}" = 4 || fail "the backups folder holds $n entries, wanted 4"
  want_here "$BK/stable-$S1"
)

# ---- D: the list binds the exact objects ----

t_d_candidate_swapped_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
    pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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

t_d_kept_pair_changed_before_yes_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  break_kept() { rm "$BK/stable-$S3/hylla.db"; }
  yes_after break_kept
  run_clean 0
  want_rc "$RC" 9
  want_out "the kept pair"
  want_here "$BK/prev-$S1"
  want_here "$BK/stable-$S1"
)

# A change inside the kept pair that still passes every check of it is seen too.
t_d_kept_pair_changed_inside_before_yes_removes_nothing() (
  local change
  add_to_backup() { printf 'new\n' > "$BK/stable-$S3/new.txt"; }
  add_to_old_app() { printf 'new\n' > "$BK/prev-$S3/Hylla.app/Contents/new.txt"; }
  for change in add_to_backup add_to_old_app; do
    setup
    pair "$S1" "$ID1"
    pair "$S3" "$ID3"
    yes_after "$change"
    run_clean 0
    want_rc "$RC" 9
    want_out "NOTHING REMOVED: the kept pair changed since the list"
    want_here "$BK/prev-$S1"
    want_here "$BK/stable-$S1"
  done
)

# A name with a newline would break the walk's lines apart: such a folder is never offered.
t_d_a_name_with_a_newline_is_left_alone() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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

# copy_as_install <from> <to>: the copy an install makes.
copy_as_install() { sqlite3 -readonly "$1" "VACUUM INTO '$2'" </dev/null; }

# seen <folder>: the copy's and its folder's inode, size and times, and the copy's bytes.
seen() {
  printf '%s %s %s\n' "$(stat -f '%i %z %Fm %Fc' "$1/copy.db")" "$(stat -f '%i %Fm %Fc' "$1")" \
    "$(shasum -a 256 < "$1/copy.db")"
}

t_j_sound_board_copy_passes_and_is_left_as_it_was() (
  setup
  local before after
  mkdir "$CASE/b" || fail "the fixture failed"
  if ! { mkboard "$CASE/live.db" && copy_as_install "$CASE/live.db" "$CASE/b/copy.db"; }; then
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
  if ! { mkboard "$CASE/live.db" && copy_as_install "$CASE/live.db" "$CASE/b/copy.db"; }; then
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
  if ! { mkboard "$CASE/live.db" && copy_as_install "$CASE/live.db" "$CASE/copy.db" &&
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
t_j_kept_pair_with_a_broken_check_refuses_all() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  board_as_work_db "$S3" || fail "the fixture failed"
  : > "$BK/stable-$S3/work.db-journal"
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept pair failed its check: stable-$S3: copy work.db: the text index check is broken, which proves nothing about the copy: work.db-journal sits beside the copy"
  want_no_out "Type yes"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# board_as_work_db <stamp>: the kept backup's work.db becomes a made-up board.
board_as_work_db() {
  rm "$BK/stable-$1/work.db" && mkboard "$CASE/board.db" &&
    copy_as_install "$CASE/board.db" "$BK/stable-$1/work.db"
}

# The control: a kept pair whose board copy passes the check is still the same pair after the
# check ran twice (at the list and before the removal), so the older pair is removed.
t_j_kept_pair_with_a_sound_board_copy_still_removes_the_older_pair() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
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

t_j_kept_pair_with_a_wrong_text_index_refuses_all() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  if ! { board_as_work_db "$S3" && renumber "$BK/stable-$S3/work.db"; }; then
    fail "the fixture failed"
  fi
  as_terminal
  answers yes
  run_clean 0
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept pair failed its check: stable-$S3: copy work.db: its text index does not agree with its rows"
  want_no_out "Type yes"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# The index going wrong after the list is caught by the check before the first removal.
t_j_kept_board_copy_wrong_after_the_list_removes_nothing() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
  board_as_work_db "$S3" || fail "the fixture failed"
  go_wrong() { renumber "$BK/stable-$S3/work.db"; }
  yes_after go_wrong
  run_clean 0
  want_rc "$RC" 9
  want_out "NOTHING REMOVED: the kept pair: stable-$S3: copy work.db: its text index does not agree with its rows"
  want_here "$BK/stable-$S1"
  want_here "$BK/prev-$S1"
)

# The install steps are not run here. This reads the script's text: the install's one call of the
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
  loop="$(grep -nF "VACUUM INTO '\$B/\$n'" "$SCRIPT" | cut -d: -f1)"
  # shellcheck disable=SC2016
  published="$(grep -nF 'publish_complete "$B" "$INSTALL_ID"' "$SCRIPT" | cut -d: -f1)"
  test "$loop" -lt "$call" && test "$call" -lt "$published" ||
    fail "the check is not between the copy ($loop) and the completion ($published): $call"
)

# ---- H: the backups folder variable ----

t_h_relative_path_refused() (
  setup
  pair "$S1" "$ID1"
  pair "$S3" "$ID3"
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
  pair "$S3" "$ID3"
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

# Exercise the paired install with a real Unix socket, private fixture databases and fake app.
t_paired_update_asks_fixture_app_and_preserves_rollback() (
  setup
  APP="$CASE/Hylla.app"; APP_BIN="$APP/Contents/MacOS/Hylla"; CLI="$CASE/hylla"
  DATA="$CASE/data"; new_app="$CASE/new.app"; new_cli="$CASE/new-hylla"
  mkdir -p "$DATA" "$APP/Contents/MacOS" "$new_app/Contents/MacOS" || fail mkdir
  printf 'old-app' > "$APP_BIN"; printf 'old-cli' > "$CLI"
  printf 'new-app' > "$new_app/Contents/MacOS/Hylla"; printf 'new-cli' > "$new_cli"
  chmod 755 "$APP_BIN" "$CLI" "$new_app/Contents/MacOS/Hylla" "$new_cli" || fail chmod
  for db in $DBS; do mkdb "$DATA/$db" || fail mkdb; done
  stdin_is_terminal() { return 0; }
  clean_up() { fail 'normal install entered interactive cleanup'; }
  app_state() { test -f "$CASE/running"; }
  open() { test "$1" = -g && test "$2" = "$APP" || fail 'unexpected open'; touch "$CASE/running"; }
  sleep() { command sleep 0.01; }
  touch "$CASE/running"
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
  WAIT_LIMIT_S=10
  local rev team=FIXTURE123
  export FIXTURE_SIGN_ROOT="$CASE" FIXTURE_SIGN_TEAM="$team"
  fixture_sign() ( . "$HERE/sign-stable.sh"; codesign() { bash "$HERE/tests/fixture-codesign" "$@"; }; sign_main "$@"; )
  verify_team() { fixture_sign --check "$@"; }
  rev=$(git -C "$HERE" rev-parse HEAD) || fail revision
  printf 'new-daemon' > "$new_app/Contents/MacOS/hylla-sessions"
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
  # Pause the normal owner just before the real socket request. A second normal entry
  # must refuse without invoking its request function or changing the fake running app.
  mkfifo "$CASE/owner-go" || fail fifo
  (eval "$(declare -f ask_app | sed '1s/ask_app/owned_request/')"; ask_app() { touch "$CASE/owner-ready"; read -r _ < "$CASE/owner-go"; owned_request; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null &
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
  local prev=("$BK"/prev-*) backup=("$BK"/stable-*)
  test "$(<"${prev[0]}/hylla")" = old-cli && test "$(<"${prev[0]}/Hylla.app/Contents/MacOS/Hylla")" = old-app || fail 'rollback parts missing'
  for db in $DBS; do test "$(sqlite3 -readonly "${backup[0]}/$db" 'SELECT x FROM t')" = 1 || fail 'database not backed up'; done
  want_gone "${backup[0]}/app-control.token"
  want_gone "${backup[0]}/app-control.sock"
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
  date() { if test "${2:-}" = '+%Y%m%dT%H%M%SZ'; then printf '%s\n' "$S1"; else command date "$@"; fi; }
  local app_inode cli_inode
  app_inode=$(stat -f %i "$APP_BIN")
  (ask_app() { exit 91; }; open() { exit 92; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null || fail 'CLI-only install touched app or failed'
  test "$(stat -f %i "$APP_BIN")" = "$app_inode" && test "$(<"$CLI")" = "$signed_cli" || fail 'CLI-only result'
  cli_inode=$(stat -f %i "$CLI")
  mkdir "$new_app/Contents/Resources" && printf 'resource only' > "$new_app/Contents/Resources/update" || fail resource
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 14 > "$CASE/release.json" || fail producer
  date() { if test "${2:-}" = '+%Y%m%dT%H%M%SZ'; then printf '%s\n' "$S2"; else command date "$@"; fi; }
  (ask_app() { rm -- "$CASE/running"; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null || fail 'resource-only install'
  test "$(stat -f %i "$CLI")" = "$cli_inode" && test "$(<"$APP/Contents/Resources/update")" = 'resource only' || fail 'resource-only result'
  printf 'next resource' > "$new_app/Contents/Resources/update"
  bash "$HERE/stable-release-receipt.sh" "$rev" "$new_cli" "$new_app" 15 > "$CASE/release.json" || fail producer
  date() { if test "${2:-}" = '+%Y%m%dT%H%M%SZ'; then printf '%s\n' "$S3"; else command date "$@"; fi; }
  local rc=0
  (ask_app() { rm -- "$CASE/running"; }; open() { return 1; }; main "$new_app" "$new_cli" "$CASE/install.log" "$CASE/release.json" "$team") </dev/null || rc=$?
  want_rc "$rc" 8
  rc=0
  want_here "$STATE/.install-reopen"
  (app_state() { return 2; }; main --recover) </dev/null || rc=$?
  want_rc "$rc" 8
  (export HYLLA_STABLE_BACKUPS_DIR="$CASE/other-backups"; main --recover) || fail 'reopen-only recovery from alternate backup root'
  want_gone "$STATE/.install-reopen"; want_here "$CASE/running"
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
# A detached transport inheriting stderr used to delay that EOF past the fallback.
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

FAILS=0
COUNT=0
for t in $(declare -F | awk '{ print $3 }' | grep '^t_'); do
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
