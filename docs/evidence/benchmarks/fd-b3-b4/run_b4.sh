#!/usr/bin/env bash
# B4 sweep: exact vs declared approximate vector search over one ingested corpus.
# Records the sweep. It was executed inline in zsh, one set at a time with nothing else
# running, as the exact run followed by a loop over the approximate runs, with
# `--exact-hits` spelled literally: zsh does not word-split `$EXTRA`. This bash form is
# equivalent and has not itself been executed.
# Usage: run_b4.sh <run-root> <artifact-id> <prepared-dir> <query-vectors.jsonl>
# <run-root> holds hylla.toml (exact) and hylla-ann-<N>.toml, byte-identical but for
# [search.vector]. Every run ranks the same stored query vectors; each approximate run
# is compared node-for-node against the exact run's hits.
set -uo pipefail
ROOT="$1"
ART="$2"
PREP="$3"
VEC="$4"
BIN=/private/tmp/hylla-gate-lane-fd-b3/release
REPO=/Users/evanschultz/Developer/hylla/hylla/lanes/cas-wt-fd-b3

for N in exact 100 200 400 1600; do
  if [ "$N" = exact ]; then CFG=hylla.toml; EXTRA=""; else
    CFG=hylla-ann-$N.toml; EXTRA="--exact-hits $ROOT/b4r-exact/hits.jsonl"; fi
  "$BIN/hylla-bench-search" --config "$ROOT/$CFG" --artifact-id "$ART" --branch main \
    --queries "$PREP/queries.jsonl" --query-vectors "$VEC" --k 100 --depth 10 --pool max \
    --repeats 5 --template "$PREP/bench.template.json" --metrics ndcg@10 recall@10 \
    --out "$ROOT/b4r-$N" $EXTRA > "$ROOT/b4r-$N.stdout" 2>&1 || echo "FAIL search $N"
  "$BIN/hylla-bench" --declaration "$ROOT/b4r-$N/bench.json" --run-dir "$ROOT/b4r-$N/scored" \
    --repo "$REPO" || echo "FAIL score $N"
done
