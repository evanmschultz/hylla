#!/bin/bash
# Test stand-ins are called by the script, and each test is a subshell on purpose.
# shellcheck disable=SC2329,SC2030,SC2031
# Tests for scripts/prune-actions-cache.sh: the plan its --dry-run prints. Plain bash; it needs jq.
#
#   bash scripts/prune-actions-cache.test.sh [part of a test name]
#
# With a word, only the tests whose names hold it run.
#
# Each test makes its own folder under one mktemp -d root and removes it when it ends; the root
# goes on exit. A stand-in `gh` first on PATH prints the test's canned listing for `cache list`
# and fails any other call, so no test reaches GitHub and none deletes a cache. Every run passes
# --dry-run.
#
# Not covered: a real listing or delete, and the paging of a prefix with more than one listing.
set -uo pipefail

HERE="$(cd -P -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)" || exit 2
SCRIPT="$HERE/prune-actions-cache.sh"
JQ="$(command -v jq)" || { echo "jq is missing"; exit 2; }

ROOT_MADE="$(mktemp -d "${TMPDIR:-/tmp}/prune-actions-cache-test.XXXXXX")" || exit 2
ROOT="$(cd -P -- "$ROOT_MADE" && pwd -P)" || exit 2
case "$ROOT" in
  /?*/prune-actions-cache-test.*) ;;
  *) echo "unexpected temp root: $ROOT"; exit 2 ;;
esac
trap 'rm -rf -- "$ROOT"' EXIT

ONLY="${1:-}"

fail() { echo "  $*"; exit 1; }
want_rc() { test "$1" = "$2" || fail "exit code $1, wanted $2"; }
want_out() { grep -qF -- "$1" "$OUT" || fail "output lacks: $1"; }
want_no_out() { ! grep -qF -- "$1" "$OUT" || fail "output has: $1"; }

L1=1111111111111111111111111111111111111111111111111111111111111111
L2=2222222222222222222222222222222222222222222222222222222222222222
C1=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
C2=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
C3=cccccccccccccccccccccccccccccccccccccccc
C4=dddddddddddddddddddddddddddddddddddddddd

# Each test runs in its own subshell and calls this first, with the JSON the stand-in gh lists.
setup() {
  CASE="$(mktemp -d "$ROOT/case.XXXXXX")" || exit 99
  trap 'rm -rf -- "$CASE"' EXIT
  OUT="$CASE/out"
  mkdir -p "$CASE/bin" || exit 99
  printf '%s\n' "$1" > "$CASE/listing.json"
  cat > "$CASE/bin/gh" <<EOF || exit 99
#!/bin/bash
if [ "\$1 \$2" = "cache list" ]; then cat "$CASE/listing.json"; exit 0; fi
echo "stand-in gh: unexpected call: \$*" >&2
exit 97
EOF
  chmod +x "$CASE/bin/gh" || exit 99
  ln -s "$JQ" "$CASE/bin/jq" || exit 99
  PATH="$CASE/bin:/usr/bin:/bin"
  test "$(command -v gh)" = "$CASE/bin/gh" || { echo "REFUSING: gh is not the stand-in"; exit 99; }
}

run() { bash "$SCRIPT" --dry-run rust-v1-tests- > "$OUT" 2>&1; }

t_keeps_the_newest_two_of_a_group_by_id() (
  # Ids out of createdAt order: the id decides.
  setup "[
    {\"id\": 9, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C1\", \"createdAt\": \"2026-12-01T00:00:00Z\"},
    {\"id\": 10, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C2\", \"createdAt\": \"2026-11-01T00:00:00Z\"},
    {\"id\": 3, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C3\", \"createdAt\": \"2026-12-03T00:00:00Z\"},
    {\"id\": 2, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C4\", \"createdAt\": \"2026-12-04T00:00:00Z\"}
  ]"
  run; want_rc $? 0
  want_out "keep   10 "
  want_out "keep   9 "
  want_out "delete 3 "
  want_out "delete 2 "
  want_out "prune: kept 2, deleted 2, failed 0 (dry run)"
)

t_keeps_a_lone_entry() (
  setup "[{\"id\": 5, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C1\", \"createdAt\": \"2026-12-01T00:00:00Z\"}]"
  run; want_rc $? 0
  want_out "keep   5 "
  want_out "prune: kept 1, deleted 0, failed 0 (dry run)"
)

t_an_empty_listing_plans_nothing() (
  setup "[]"
  run; want_rc $? 0
  want_out "prefix rust-v1-tests-"
  want_out "prune: kept 0, deleted 0, failed 0 (dry run)"
)

t_two_lock_hashes_under_one_prefix_are_two_groups() (
  setup "[
    {\"id\": 1, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C1\", \"createdAt\": \"2026-12-01T00:00:00Z\"},
    {\"id\": 2, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C2\", \"createdAt\": \"2026-12-02T00:00:00Z\"},
    {\"id\": 3, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L2-$C3\", \"createdAt\": \"2026-12-03T00:00:00Z\"},
    {\"id\": 4, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L2-$C4\", \"createdAt\": \"2026-12-04T00:00:00Z\"}
  ]"
  run; want_rc $? 0
  want_no_out "  delete "
  want_out "prune: kept 4, deleted 0, failed 0 (dry run)"
)

t_a_key_with_no_lock_hash_is_skipped() (
  setup "[{\"id\": 7, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-manual\", \"createdAt\": \"2026-12-01T00:00:00Z\"}]"
  run; want_rc $? 0
  want_out "skip   7 "
  want_out "prune: kept 0, deleted 0, failed 0 (dry run)"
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
