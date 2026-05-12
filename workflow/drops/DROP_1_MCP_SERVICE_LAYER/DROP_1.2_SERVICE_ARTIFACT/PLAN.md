# DROP_1.2 — service/artifact typed artifact extraction

**State:** planning
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11; both Phase 1a precursors complete)
**Paths (expected):** `internal/service/artifact/**` (new dir only)
**Packages (expected):** `internal/service/artifact` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.2 row in parent DROP_1's Planner section (lines 112-119)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the typed artifact service (`overview` / `metadata` / `list`) from the artifact-related handlers in `internal/cli/mcp_queries.go` plus the supporting DQL builder `buildRepoOverviewQuery` (which reaches `RepoScopeFilter` + `JoinFilterClauses` from sub-drop 1.0) into a new `internal/service/artifact/` package. NO modifications to `internal/cli/*.go` files in this sub-drop (originals stay until Phase 2 sub-drop 1.8 rewires callers and deletes duplicates).

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.2 row (line 116):

- **Typed service surface**: artifact `overview` / `metadata` / `list` executors.
- **DQL builder**: `buildRepoOverviewQuery` (in `internal/cli/mcp_queries.go`) — reaches `RepoScopeFilter` + `JoinFilterClauses` from `internal/service/scope`.
- **Plus the artifact-related handler logic** currently in `internal/cli/mcp_queries.go` that backs the three MCP tool calls.

**External deps the new package will import** (verified by parent's L1 walk):
- `internal/service/scope` for scope parsers + DQL filter primitives (`RepoScopeFilter`, `JoinFilterClauses`, etc.).
- `internal/service/normalize` for `NormalizeLimit` (used by `repoList`).
- `core.ArtifactRef` and other domain types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.2 row (lines 112-119) for full enumeration with `code.depends_on` + `callers` walks AND N.7.j L2-walk-obligation note (L2 sub-planner re-walks closed transitive graph against the live tree before authoring).

## Planner

<Filled by the L2 sub-planner subagent in Phase 1. Per parent N.7.j L2-walk-obligation, the L2 sub-planner re-walks the closed transitive call graph from each L1-named symbol via `hylla_node_full(visibility_mode=include_private)` against the current snapshot, surfaces within-1.2 residuals (E3-class single-domain — absorbed) and cross-sub-drop residuals (E1/E2-class — escalate back to parent), then decomposes into droplets with `paths` / `packages` / `acceptance` / `blocked_by`. Per AGENT_CASCADE_DESIGN.md §2.2 (same-package compile-unit rule), all droplets writing to `internal/service/artifact` MUST have explicit `blocked_by` chain.>

## Notes

<Filled during planning. Cross-droplet decisions, decomposition cut rationale, `_BLOCKERS.toml` shape, verification target, pure-additive invariant reaffirmation.>
