#!/bin/zsh
# usage: run_sol.sh <model> <effort> <brief-file> <out-prefix> [extra-add-dir] [workdir]
# WHY a script: the codex flag set is load-bearing (DL-248, sandbox add-dir) and a
# hand-retyped invocation has already produced false REDs.
# WORKDIR is where the agent runs: the repository for a builder or planner, a mutation copy for a
# lens. The repository stays writable either way because records land there through node.py.
set -u
REPO=/Users/evanschultz/Developer/hylla/hylla/main
EXTRA="${5:-$REPO}"
WORKDIR="${6:-$REPO}"
cd "$WORKDIR" || exit 2
# MCP SERVERS ARE DECLARED HERE because --ignore-user-config drops every other source: without
# these, a codex run has neither graphify (which the brief requires first) nor Context7 (which the
# brief requires as evidence), and both instructions are silently unfollowable.
GRAPH="${GRAPHIFY_GRAPH_JSON:-$REPO/graphify-out/graph.json}"
# The standing gate dir lives under the declared scratch root (`reap.py where`); CASCADE_GATE_DIR wins.
if [ -z "${CASCADE_GATE_DIR:-}" ]; then
  SCRATCH_ROOT="$(python3 -B "$REPO/.claude/skills/cascade/reap.py" root)" || exit 2
  CASCADE_GATE_DIR="$SCRATCH_ROOT/hylla-gate"
fi
GATE="$CASCADE_GATE_DIR"
CARGO_TARGET_DIR="$GATE" codex exec -m "$1" -c model_reasoning_effort="$2" \
  --ignore-user-config --ephemeral --strict-config --skip-git-repo-check \
  -c project_doc_max_bytes=0 -c sandbox_workspace_write.network_access=true \
  -c 'mcp_servers.context7.url="https://mcp.context7.com/mcp"' \
  -c 'mcp_servers.graphify.command="uv"' \
  -c "mcp_servers.graphify.args=[\"run\",\"--with\",\"graphifyy\",\"--with\",\"mcp\",\"-m\",\"graphify.serve\",\"$GRAPH\"]" \
  -s workspace-write --add-dir "$GATE" --add-dir "$EXTRA" --add-dir "$REPO" \
  --json "$(cat "$3")" < /dev/null > "$4.jsonl" 2> "$4.err"
rc=$?
lines=$(wc -l < "$4.jsonl")
errs=$(rg -c '"type":"(error|turn.failed)"' "$4.jsonl" || echo 0)
echo "DONE $4 rc=$rc lines=$lines error_events=$errs"
