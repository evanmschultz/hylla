#!/usr/bin/env bash
# Deletes the GitHub Actions caches of main that no run reads any more.
#
#   scripts/prune-actions-cache.sh [--dry-run] <key prefix>...
#
# For each key prefix it lists main's caches under that prefix, newest first. It groups them by
# their key less the trailing commit (40 hex digits), so a group is one job, system, toolchain and
# lock hash (64 hex digits, from hashFiles). A restore tries `<prefix>-<lock hash>-` first and
# falls back to `<prefix>-` only when no entry of its lock hash exists; either way it reads the
# newest match, so within a group only the newest is read. The script keeps the newest KEEP of
# each group, one spare in case the newest is half-read when it goes, and deletes the rest by id.
# A group of a lock hash that main no longer has keeps its KEEP until GitHub evicts them, 7 days
# after their last read. A key with no trailing lock hash is never deleted.
#
# --dry-run prints the plan and deletes nothing. Every line names keep, delete or skip, the id and
# the key. A delete that fails is reported and the run goes on: the next run tries it again. A
# list that fails stops the run.
#
# Needs gh and jq, each the first on PATH (scripts/prune-actions-cache.test.sh puts a stand-in gh
# there). gh reads the repository from GH_REPO, or from this checkout; deleting needs a
# token with `actions: write` (GH_TOKEN in a workflow).
#
# Exit codes: 0 done (also when some deletes failed, which a `::warning::` line names); 64 usage;
# 69 gh or jq is missing; any other code is a list that failed.

set -euo pipefail

readonly KEEP=2
readonly REF=refs/heads/main
# One listing holds at most this many entries, newest first. A prefix with more converges over
# several runs: each run deletes from the older end of what it sees.
readonly LIMIT=100

usage() {
    echo "usage: $0 [--dry-run] <key prefix>..." >&2
    exit 64
}

dry_run=0
prefixes=()
for arg in "$@"; do
    case "$arg" in
        --dry-run) dry_run=1 ;;
        -*) usage ;;
        "") usage ;;
        *) prefixes+=("$arg") ;;
    esac
done
[ "${#prefixes[@]}" -gt 0 ] || usage

for tool in gh jq; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "prune: $tool is missing" >&2
        exit 69
    fi
done

# The plan for one listing: a line "<keep|delete|skip>\t<id>\t<key>" for each entry. Entries of
# a group are ordered by id: GitHub numbers caches in the order it makes them.
# shellcheck disable=SC2016
readonly PLAN='
    def tail: "-[0-9a-f]{64}(-[0-9a-f]{40})?$";
    (map(select(.key | test(tail) | not)) | map("skip\t\(.id)\t\(.key)"))
    + (map(select(.key | test(tail)) | . + {group: (.key | sub("-[0-9a-f]{40}$"; ""))})
        | group_by(.group)
        | map(sort_by(.id | tonumber) | reverse | to_entries
            | map((if .key < $keep then "keep" else "delete" end)
                + "\t\(.value.id)\t\(.value.key)"))
        | add // [])
    | .[]'

kept=0
deleted=0
failed=0
done_ids=" "
for prefix in "${prefixes[@]}"; do
    echo "prefix $prefix"
    listing=$(gh cache list --ref "$REF" --key "$prefix" --sort created_at --order desc \
        --json id,key,createdAt --limit "$LIMIT")
    plan=$(jq -r --argjson keep "$KEEP" "$PLAN" <<<"$listing")
    [ -n "$plan" ] || continue
    while IFS=$'\t' read -r verdict id key; do
        # Two prefixes may list the same entry; it is judged once.
        case "$done_ids" in *" $id "*) continue ;; esac
        done_ids="$done_ids$id "
        case "$verdict" in
            keep)
                kept=$((kept + 1))
                echo "  keep   $id $key"
                ;;
            skip)
                echo "  skip   $id $key (no trailing hash)"
                ;;
            delete)
                if [ "$dry_run" -eq 1 ]; then
                    deleted=$((deleted + 1))
                    echo "  delete $id $key (dry run)"
                elif gh cache delete "$id" >/dev/null; then
                    deleted=$((deleted + 1))
                    echo "  delete $id $key"
                else
                    failed=$((failed + 1))
                    echo "  failed $id $key: gh cache delete exited non-zero" >&2
                fi
                ;;
        esac
    done <<<"$plan"
done

mode=""
[ "$dry_run" -eq 0 ] || mode=" (dry run)"
echo "prune: kept $kept, deleted $deleted, failed $failed$mode"
if [ "$failed" -gt 0 ]; then
    echo "::warning::prune: $failed cache deletes failed; the next run tries them again"
fi
