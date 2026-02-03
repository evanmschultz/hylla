# Ingest Guardrails + Duplicate Diagnostics

## Context

We observed duplicate IDs in MCP search responses during structural-only runs. The likely causes are:

- Re-ingesting the same commit (especially with a dirty worktree), resulting in duplicate nodes.
- Response assembly/merge logic returning duplicates even when dedupe metadata says otherwise.

This document defines guardrails to prevent accidental re-ingest and a diagnostic plan to identify the root cause.

## Guardrails to Add

1) Dirty worktree gate (default fail)
- Add an ingest option (e.g., `allow_dirty_worktree`) that defaults to false.
- If the repo has uncommitted or untracked changes and the option is false, abort the ingest with a clear error:
  - Include `git status --porcelain` summary.
  - Explain how to re-run with `allow_dirty_worktree=true` if intentionally ingesting local changes.

2) Commit hash monotonicity (all modes)
- For each ingest mode (structural_only, embeddings_only, full_enrichment):
  - If the latest commit hash equals the last successful ingest commit for that mode, abort.
  - If the latest commit hash is older than the last successful ingest commit, abort.
- Require an explicit override (e.g., `force=true`) to re-run the same commit.

3) Diff-scoped ingest enforcement
- Ingest should apply updates only to nodes affected by `git diff` between last ingested commit and current.
- Add tests that verify:
  - no-op ingest when the diff is empty (no new nodes, no new run_id, no snapshot advance).
  - only changed nodes receive new versions/run_id when diff is non-empty.

## Duplicate Diagnostics

Goal: distinguish between duplicate nodes in Dgraph vs duplicate results assembled by MCP.

1) Check for duplicate IDs in Dgraph
- DQL: group by `id` and count > 1 (requires an indexed predicate or a helper query).
- If duplicates exist, compare `version_start`, `version_end`, `run_id`, and `definition_*` fields.

2) Check MCP response assembly
- If Dgraph has a single node per ID but MCP response arrays include duplicates,
  the issue is the response merging logic (dedupe not applied consistently).

3) Confirm ingest idempotency
- Run ingest twice on the same clean commit:
  - Expect: second run should be rejected (guardrail) or be a no-op if forced.
  - If it produces new nodes, the idempotency/diff gating is broken.

## Additional Structural Follow-ups

- Expose `code.defines_value_of` in `hylla_node_full` output (currently visible only via DQL).
- Investigate `hylla_graph_nav` duplicate rows (same root returned twice).
- Investigate `hylla_repo_overview` duplicate project rows (same project id returned twice).
- Consider indexing a predicate that marks open nodes (or index `version_end`) to support DQL filtering.

## Expected Behavior (Target State)

- Ingest fails on dirty worktree unless explicitly allowed.
- Ingest refuses to re-run the same commit for the same mode unless explicitly forced.
- Diff-based updates only; no new nodes or run_id when nothing changed.
- MCP search/nav/overview responses are deduped and consistent with Dgraph state.
