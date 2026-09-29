#!/usr/bin/env bash
# The golden-fusion tuning run: a keyword-only baseline, then a sweep of hylla_query's
# part weights over the golden set, with the vector part on OpenRouter's
# openai/text-embedding-3-small.
#
# The key is read from this shell's environment and exported to the child. It never
# appears in argv, and the only message that names it names the variable, not the value.
#
# Usage: run.sh <bin-dir> <repo> <out-dir>
#   <bin-dir>  directory holding hylla-bench and hylla-bench-sweep
#   <repo>     the Hylla checkout whose commit the manifests record
#   <out-dir>  a directory that does not exist yet
set -euo pipefail
: "${OPENROUTER_API_KEY:?OPENROUTER_API_KEY must be set in this shell; its value is never printed}"
export OPENROUTER_API_KEY

BIN="$1"
REPO="$2"
OUT="$3"
GOLDEN="$REPO/crates/hylla-bench/tests/fixtures/golden"

mkdir "$OUT"
"$BIN/hylla-bench" --declaration "$GOLDEN/keyword.json" --run-dir "$OUT/keyword" \
  --repo "$REPO" > "$OUT/keyword.stdout" 2> "$OUT/keyword.stderr"
"$BIN/hylla-bench-sweep" --declaration "$GOLDEN/openrouter.json" --grid "$GOLDEN/grid.json" \
  --select ndcg@5 --out "$OUT/sweep" --repo "$REPO" > "$OUT/sweep.stdout" 2> "$OUT/sweep.stderr"
