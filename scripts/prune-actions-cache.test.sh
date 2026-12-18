#!/bin/bash
# Test stand-ins are called by the script, and each test is a subshell on purpose.
# shellcheck disable=SC2329,SC2030,SC2031
# Tests for scripts/prune-actions-cache.sh: the plan its --dry-run prints. Plain bash; it needs jq.
#
#   bash scripts/prune-actions-cache.test.sh [part of a test name]
#
# With a word, only the tests whose names hold it run.
#
# Each test puts a fake gh first on PATH. Even the live-mode cases only remove rows from
# the fixture. No GitHub requests, real deletes or service consistency checks.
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
want_rc() { test "$1" = "$2" || { printf '%s\n' "$(<"$OUT")"; fail "exit code $1, wanted $2"; }; }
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
  export MAIN_RUST_HASH="$CURRENT" MAIN_TAURI_HASH="$L1" MAIN_UPDATE_HASH="$L2"
  CASE="$(mktemp -d "$ROOT/case.XXXXXX")" || exit 99
  trap 'rm -rf -- "$CASE"' EXIT
  OUT="$CASE/out"
  export GITHUB_STEP_SUMMARY="$CASE/summary"
  mkdir -p "$CASE/bin" || exit 99
  printf '%s\n' "$1" | jq 'map({ref:"refs/heads/main",size_in_bytes:0} + .)' > "$CASE/listing.json"
  printf '%s\n' '#!/bin/bash' 'printf "%s\n" 1797626400' > "$CASE/bin/date"
  chmod +x "$CASE/bin/date"
  cat > "$CASE/bin/gh" <<EOF || exit 99
#!/bin/bash
if [ "\$1 \$2" = "cache delete" ]; then
  jq --argjson id "\$3" 'map(select(.id != \$id))' "$CASE/listing.json" > "$CASE/new" && mv "$CASE/new" "$CASE/listing.json"
  exit \$?
fi
case "\$2" in
  */pulls/946) echo 'hint: check settings'; echo closed; echo 'hint: done'; exit 0 ;;
  */pulls/947) echo open; echo 'hint: closed'; exit 0 ;;
  */pulls/948) echo closed; exit 1 ;;
esac
if [[ "\$*" == *actions/caches* ]]; then
  jq '{actions_caches:.}' "$CASE/listing.json"
  if [ -f "$CASE/fail-next-page" ]; then exit 83; fi
  exit 0
fi
echo "stand-in gh: unexpected call: \$*" >&2
exit 97
EOF
  chmod +x "$CASE/bin/gh" || exit 99
  ln -s "$JQ" "$CASE/bin/jq" || exit 99
  PATH="$CASE/bin:/usr/bin:/bin"
  test "$(command -v gh)" = "$CASE/bin/gh" || { echo "REFUSING: gh is not the stand-in"; exit 99; }
}

run() { bash "$SCRIPT" --dry-run rust-v1-tests- > "$OUT" 2>&1; }

t_keeps_the_newest_one_of_a_group_by_id() (
  # Ids out of createdAt order: the id decides.
  setup "[
    {\"id\": 9, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C1\", \"createdAt\": \"2026-12-01T00:00:00Z\"},
    {\"id\": 10, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C2\", \"createdAt\": \"2026-11-01T00:00:00Z\"},
    {\"id\": 3, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C3\", \"createdAt\": \"2026-12-03T00:00:00Z\"},
    {\"id\": 2, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-$L1-$C4\", \"createdAt\": \"2026-12-04T00:00:00Z\"}
  ]"
  run; want_rc $? 0
  want_out "keep   10 "
  want_out "delete 9 "
  want_out "delete 3 "
  want_out "delete 2 "
  want_out "prune: kept 1, deleted 3, failed 0 (dry run)"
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
  want_out "keep   4 "
  want_out "keep   2 "
  want_out "prune: kept 2, deleted 2, failed 0 (dry run)"
)

t_a_key_with_no_lock_hash_is_skipped() (
  setup "[{\"id\": 7, \"key\": \"rust-v1-tests-Linux-X64-1.99.0-manual\", \"createdAt\": \"2026-12-01T00:00:00Z\"}]"
  run; want_rc $? 0
  want_out "skip   7 "
  want_out "prune: kept 0, deleted 0, failed 0 (dry run)"
)

# Real Linux test keys and access times. The fake clock is Dec 18, 2026 20:40 UTC.
CURRENT=6e17883ae85d8205df0472ccd0a4a7960cf33102da4cd81b658c32a9865701ad
PREVIOUS=f556ec3b8257d3a65cf8926f7c53282f9a81fa06e6869a69dd20df9fe2c7c068
OLD=eb050412b751491bf0dbf037e2b314ef09897cfaf8c7e2472e8b791bee006322
TESTS=rust-v1-tests-Linux-X64-1.99.0

t_current_hash_survives_a_late_save_and_quiet_weekend() (
  setup "[
    {\"id\":1,\"key\":\"$TESTS-$CURRENT-$C1\",\"last_accessed_at\":\"2026-12-16T15:10:24.922002Z\"},
    {\"id\":2,\"key\":\"$TESTS-$PREVIOUS-$C2\",\"last_accessed_at\":\"2026-12-16T16:10:24.922002Z\"}
  ]"
  run; want_rc $? 0
  want_out "keep   1 "
  want_out "keep   2 "
  want_no_out "  delete "
)

t_any_missing_or_invalid_main_hash_disables_expiry_for_all_families() (
  setup "[
    {\"id\":1,\"key\":\"$TESTS-$OLD-$C1\",\"last_accessed_at\":\"2026-12-16T15:10:24.922002Z\"},
    {\"id\":2,\"key\":\"$TESTS-$CURRENT-$C2\"}
  ]"
  MAIN_TAURI_HASH=''
  run; want_rc $? 0
  want_out 'keep   1 '
  want_out 'hash expiry disabled'
  MAIN_TAURI_HASH=$L1
  MAIN_UPDATE_HASH=invalid
  run; want_rc $? 0
  want_out 'keep   1 '
  want_out 'hash expiry disabled'
  MAIN_UPDATE_HASH=$L2
  unset MAIN_RUST_HASH
  run; want_rc $? 0
  want_out 'keep   1 '
  want_out 'hash expiry disabled'
)

t_only_older_groups_unread_for_48_hours_expire() (
  setup "[
    {\"id\":1,\"key\":\"$TESTS-$OLD-07545ef81424cd89259f3b28cfca6b077fdcdbcf\",\"last_accessed_at\":\"2026-12-16T15:10:24.922002Z\"},
    {\"id\":2,\"key\":\"$TESTS-$PREVIOUS-$C2\",\"last_accessed_at\":\"2026-12-18T10:40:21.477054Z\"},
    {\"id\":3,\"key\":\"$TESTS-$PREVIOUS-$C3\",\"last_accessed_at\":\"2026-12-16T15:10:24.922002Z\"},
    {\"id\":4,\"key\":\"$TESTS-$CURRENT-$C4\",\"last_accessed_at\":\"2026-12-16T15:10:24.922002Z\"},
    {\"id\":5,\"key\":\"rust-v1-tests-Linux-ARM64-1.99.0-$OLD-$C1\",\"last_accessed_at\":\"2026-12-16T15:10:24.922002Z\"}
  ]"
  run; want_rc $? 0
  want_out "delete 1 "
  want_out "unread 48 h"
  want_out "keep   3 "
  want_out "keep   4 "
  want_out "keep   5 "
)

t_partial_listing_stops_before_any_delete() (
  setup "[
    {\"id\":1,\"key\":\"$TESTS-$CURRENT-$C1\"},
    {\"id\":2,\"key\":\"$TESTS-$CURRENT-$C2\"}
  ]"
  touch "$CASE/fail-next-page"
  bash "$SCRIPT" rust-v1-tests- > "$OUT" 2>&1; want_rc $? 83
  jq -e 'map(.id) == [1,2]' "$CASE/listing.json" >/dev/null || fail 'deleted from a partial list'
)

t_update_keys_without_commits_keep_distinct_hashes() (
  update=rust-v1-app-update-macOS-ARM64-1.99.0
  setup "[
    {\"id\":1,\"key\":\"$update-$L1\"},
    {\"id\":2,\"key\":\"$update-$L2\"}
  ]"
  bash "$SCRIPT" --dry-run rust-v1-app-update- > "$OUT" 2>&1; want_rc $? 0
  want_out 'keep   1 '
  want_out 'keep   2 '
)

t_hash_not_similar_commit_decides_the_group() (
  commit=1111111111111111111111111111111111111111
  setup "[
    {\"id\":1,\"key\":\"$TESTS-$L1-$commit\"},
    {\"id\":2,\"key\":\"$TESTS-$L1-$C2\"},
    {\"id\":3,\"key\":\"$TESTS-$L2-$commit\"}
  ]"
  run; want_rc $? 0
  want_out 'delete 1 '
  want_out 'keep   2 '
  want_out 'keep   3 '
)

t_only_confirmed_closed_merge_refs_are_deleted() (
  node="node-cache-macOS-arm64-pnpm-a97f7fc0bba8289340595f7f8d6f92594a4410230b96e065e53ef8643103d5fb"
  setup "[
    {\"id\":1,\"key\":\"$node\",\"ref\":\"refs/pull/946/merge\"},
    {\"id\":2,\"key\":\"$node\",\"ref\":\"refs/pull/947/merge\"},
    {\"id\":3,\"key\":\"$node\",\"ref\":\"refs/pull/948/merge\"},
    {\"id\":4,\"key\":\"$node\",\"ref\":\"refs/pull/946/head\"},
    {\"id\":5,\"key\":\"$node\"},
    {\"id\":6,\"key\":\"cargo-home-v1-Linux-$L1\"}
  ]"
  run; want_rc $? 0
  want_out "delete 1 "
  want_out "closed pull request"
  want_out "deleted 1, failed 0"
)

t_noisy_states_are_counted_once_per_pull_request() (
  setup '[
    {"id":1,"key":"node-cache-a","ref":"refs/pull/946/merge"},
    {"id":2,"key":"node-cache-b","ref":"refs/pull/946/merge"},
    {"id":3,"key":"node-cache-c","ref":"refs/pull/947/merge"},
    {"id":4,"key":"node-cache-d","ref":"refs/pull/948/merge"}
  ]'
  bash "$SCRIPT" rust-v1-tests- > "$OUT" 2>&1; want_rc $? 0
  want_out 'deleted 2, failed 0'
  OUT="$GITHUB_STEP_SUMMARY"
  want_out 'Pull requests: 1 closed, 1 open, 1 unknown'
  want_out '1: closed pull request'
  want_out '2: closed pull request'
)

t_summary_reports_actual_totals_and_reasons_at_ceiling() (
  setup "[
    {\"id\":1,\"key\":\"$TESTS-$CURRENT-$C1\",\"size_in_bytes\":1073741824},
    {\"id\":6,\"key\":\"$TESTS-$CURRENT-$C2\",\"size_in_bytes\":1073741824},
    {\"id\":3,\"key\":\"$TESTS-$OLD-$C3\",\"last_accessed_at\":\"2026-12-16T15:10:24.922002Z\",\"size_in_bytes\":1073741824},
    {\"id\":4,\"key\":\"node-cache-example\",\"ref\":\"refs/pull/946/merge\",\"size_in_bytes\":1073741824},
    {\"id\":5,\"key\":\"other\",\"size_in_bytes\":138512695296}
  ]"
  bash "$SCRIPT" rust-v1-tests- > "$OUT" 2>&1; want_rc $? 0
  OUT="$GITHUB_STEP_SUMMARY"
  want_out '| rust-v1-tests | 3 | 1 |'
  want_out '| Total | 133 | 130 |'
  want_out '1: superseded'
  want_out '3: unread 48 h'
  want_out '4: closed pull request'
)

t_a_byte_over_ceiling_is_red_without_extra_deletion() (
  setup '[{"id":7,"key":"other","size_in_bytes":139586437121}]'
  bash "$SCRIPT" rust-v1-tests- > "$OUT" 2>&1; want_rc $? 1
  want_out '::error::'
  want_out 'deleted 0'
  OUT="$GITHUB_STEP_SUMMARY"
  want_out '| Total |'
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
