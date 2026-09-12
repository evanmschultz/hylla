#!/bin/zsh
# usage: run_sol.sh <model> <effort> <brief-file> <out-prefix> [extra-add-dir]
# WHY a script: the codex flag set is load-bearing (DL-248, sandbox add-dir) and a
# hand-retyped invocation has already produced false REDs.
set -u
REPO=/Users/evanschultz/Developer/hylla/hylla/main
cd "$REPO" || exit 2
EXTRA="${5:-$REPO}"
CARGO_TARGET_DIR=/private/tmp/hylla-gate codex exec -m "$1" -c model_reasoning_effort="$2" \
  --ignore-user-config --ephemeral --strict-config --skip-git-repo-check \
  -c project_doc_max_bytes=0 -c sandbox_workspace_write.network_access=true \
  -s workspace-write --add-dir /private/tmp/hylla-gate --add-dir "$EXTRA" \
  --json "$(cat "$3")" < /dev/null > "$4.jsonl" 2> "$4.err"
rc=$?
lines=$(wc -l < "$4.jsonl")
errs=$(rg -c '"type":"(error|turn.failed)"' "$4.jsonl" || echo 0)
echo "DONE $4 rc=$rc lines=$lines error_events=$errs"
