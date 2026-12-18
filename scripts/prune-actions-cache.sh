#!/usr/bin/env bash
# scripts/prune-actions-cache.sh [--dry-run] <Rust key prefix>...
# On main keep the newest entry per job, OS, architecture, toolchain and lock hash.
# Prefix restores read the newest match. Keep both main’s hashes and each family’s last save;
# retire other hashes only after 48 hours without a read anywhere in the group.
# A branch returning later with an old lock falls back to the family prefix: slower,
# not broken. A missing access time is not evidence of disuse.
# Also remove caches scoped to confirmed closed PR merge refs, regardless of key.
# Requires gh and jq. A failed listing stops the run; failed deletes warn and retry next run.

set -euo pipefail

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

# Read all pages before deleting, so a delete cannot shift the next page.
listing() {
    gh api --paginate 'repos/{owner}/{repo}/actions/caches?per_page=100' |
        jq -se '[.[].actions_caches[]] | unique_by(.id)'
}

before=$(listing)
cutoff=$(($(date +%s) - 48 * 3600))
# Without all three hashes we can still remove duplicates, but never a whole group.
for hash in "${MAIN_RUST_HASH:-}" "${MAIN_TAURI_HASH:-}" "${MAIN_UPDATE_HASH:-}"; do
    if [[ ! $hash =~ ^[0-9a-f]{64}$ ]]; then
        echo "::warning::Missing or invalid main hash; hash expiry disabled for this run"
        cutoff=null
        break
    fi
done
# shellcheck disable=SC2016
readonly PLAN='
    def unread: try ((.last_accessed_at | sub("[.][0-9]+Z$"; "Z") | fromdateiso8601) < $cutoff) catch false;
    [env.MAIN_RUST_HASH, env.MAIN_TAURI_HASH, env.MAIN_UPDATE_HASH] as $current
    | map(select(.ref == "refs/heads/main" and (.key | startswith($prefix))))
    | map(. + {group: (.key | sub("-[0-9a-f]{40}$"; ""))})
    | group_by(.group | sub("-[0-9a-f]{64}$"; ""))[]
    | max_by(.id).group as $newest
    | group_by(.group)[]
    | (.[0].group | split("-") | last) as $hash
    | ($cutoff != null and .[0].group != $newest
        and ($current | index($hash) == null) and all(.[]; unread)) as $expired
    | max_by(.id).id as $latest
    | .[]
    | [ (if (.group | test("-[0-9a-f]{64}$") | not) then "skip"
         elif .id != $latest then "superseded"
         elif $expired then "unread 48 h"
         else "keep" end), .id, .key ] | @tsv'

kept=0
deleted=0
failed=0
done_ids=" "
reasons=""
apply_plan() {
    [ -n "$1" ] || return 0
    local verdict id key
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
            superseded|"unread 48 h"|"closed pull request")
                if [ "$dry_run" -eq 1 ]; then
                    deleted=$((deleted + 1))
                    echo "  delete $id $key ($verdict) (dry run)"
                elif gh cache delete "$id" >/dev/null; then
                    deleted=$((deleted + 1))
                    echo "  delete $id $key ($verdict)"
                    reasons+="- $id: $verdict ($key)"$'\n'
                else
                    failed=$((failed + 1))
                    echo "  failed $id $key: gh cache delete exited non-zero" >&2
                fi
                ;;
        esac
    done <<<"$1"
}

for prefix in "${prefixes[@]}"; do
    echo "prefix $prefix"
    plan=$(jq -r --arg prefix "$prefix" --argjson cutoff "$cutoff" "$PLAN" <<<"$before")
    apply_plan "$plan"
done

# Only the merge ref itself can reuse these. Never infer closure from absence.
pulls=$(jq -r '[.[].ref | capture("^refs/pull/(?<n>[0-9]+)/merge$").n] | unique[]' <<<"$before")
closed=0
open=0
unknown=0
for number in $pulls; do
    # gh may add hints to stdout. Require one exact state line and a successful request.
    state=$(gh api "repos/{owner}/{repo}/pulls/$number" --jq .state | grep -xE 'open|closed') || state=unknown
    case "$state" in
        closed) closed=$((closed + 1)) ;;
        open) open=$((open + 1)); continue ;;
        *)
            unknown=$((unknown + 1))
            echo "::warning::Could not check pull request $number; leaving its caches alone"
            continue
            ;;
    esac
    plan=$(jq -r --arg ref "refs/pull/$number/merge" '
        .[] | select(.ref == $ref) | ["closed pull request", .id, .ref] | @tsv' <<<"$before")
    apply_plan "$plan"
done

mode=""
[ "$dry_run" -eq 0 ] || mode=" (dry run)"
echo "prune: kept $kept, deleted $deleted, failed $failed$mode"
if [ "$failed" -gt 0 ]; then
    echo "::warning::prune: $failed cache deletes failed; the next run tries them again"
fi

[ "$dry_run" -eq 0 ] || exit 0

# Count everything, including families we never prune and deletes that failed.
readonly ceiling=130
after=$(listing)
summary=$(printf '%s\n' "$before" "$after" | jq -rs '
    def family:
        if .key | startswith("rust-v1-") then .key | split("-Linux-")[0] | split("-macOS-")[0]
        elif .key | startswith("node-cache-") then "node-cache"
        elif .key | startswith("cargo-home-v1-") then "cargo-home-v1"
        elif .key | startswith("codeql-") then "CodeQL"
        else "other" end;
    def sizes: (group_by(family) | map({key: (.[0] | family), value: (map(.size_in_bytes) | add)})
        | from_entries) + {Total: (map(.size_in_bytes) | add // 0)};
    def gib: ((. // 0) / 1073741824 * 100 | round) / 100;
    map(sizes) as [$a, $b]
    | ((($a + $b | keys) - ["Total"]) + ["Total"])[] as $name
    | "| \($name) | \($a[$name] | gib) | \($b[$name] | gib) |"')
{
    printf '### Cache pruning (ceiling %s GiB)\n\n' "$ceiling"
    printf '| Family | Before (GiB) | After (GiB) |\n|---|---:|---:|\n%s\n' "$summary"
    printf '\nPull requests: %s closed, %s open, %s unknown\n' "$closed" "$open" "$unknown"
    printf '\nDeleted by cache ID:\n\n%s\n' "${reasons:-None}"
} >> "${GITHUB_STEP_SUMMARY:-/dev/stdout}"
bytes=$(jq 'map(.size_in_bytes) | add // 0' <<<"$after")
if (( bytes > ceiling * 1073741824 )); then
    echo "::error::Cache usage after pruning ($bytes bytes) exceeds $ceiling GiB"
    exit 1
fi
