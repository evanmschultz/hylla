#!/usr/bin/env bash
set -eu
scripts=$(cd "$(dirname "$0")" && pwd)
state=$(mktemp -d)
trap 'rm -rf "$state"' EXIT
(
    cd "$state"
    mkdir -p target/doc/{search.index/nested,trait.impl}
    printf abc > target/doc/search.index/a
    printf de > target/doc/search.index/nested/b
    touch target/doc/trait.impl/keep
    report=$(bash "$scripts/clear-docs-search.sh")
    [[ $report == *'5 bytes, 2 files'* && ! -e target/doc/search.index && -f target/doc/trait.impl/keep ]]
    report=$(bash "$scripts/clear-docs-search.sh")
    [[ $report == *'absent'* ]]
)
export DOC_REPORT_DIR=$state GITHUB_STEP_SUMMARY=$state/summary
mkfifo "$state/input" "$state/output"
bash "$scripts/cargo-fingerprints.sh" docs sh -c 'while IFS= read -r line; do printf "%s\n" "$line"; done; exit 37' < "$state/input" > "$state/output" &
child=$!
exec 3> "$state/input" 4< "$state/output"
printf '%s\n' '▶ cargo doc' 'cargo::compiler::fingerprint: fingerprint at: one' 'cargo::compiler::fingerprint: fingerprint dirty for example v1' 'barrier' >&3
while IFS= read -r -t 5 line <&4; do [[ $line != barrier ]] || break; done
[[ $line == barrier ]]
printf '1.25\n31.25\n' > "$state/sample-times"
report=$(bash "$scripts/docs-checkpoint.sh")
[[ $report == *'Unit observations: 1; fresh: 0; dirty events: 1; new events: 0.'* ]]
[[ $report == *'1.25'* && $report == *'31.25'* && $report == *'exact Cargo timeline unavailable'* ]]
exec 3>&-
rc=0; wait "$child" || rc=$?
[[ $rc == 37 ]]

mkdir "$state/cargo-timings"
html="$state/cargo-timings/cargo-timing-123Z-ab.html"
printf '%s\n' 'const UNIT_DATA = [' '{"name":"one","version":"1","target":"lib","mode":"doc","start":1,"duration":2}' '];' > "$html"
bash "$scripts/cargo-fingerprints.sh" docs printf 'Timing report saved to %s\n' "$html" >/dev/null
report=$(bash "$scripts/docs-checkpoint.sh")
[[ $report == *'DOC_TIMELINE=[["one v1","lib","doc",1,3]]'* && $report != *'unavailable'* ]]
