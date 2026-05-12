# DROP_1.4 — service/nav typed graph-nav extraction

**State:** planning
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11)
**Paths (expected):** `internal/service/nav/**` (new dir only)
**Packages (expected):** `internal/service/nav` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.4 row in parent DROP_1's Planner section (lines 130-137)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the `graph.nav` logic + nav-side DQL builder + nav-specific helpers from `internal/cli/mcp_logical_traversal.go` (669 LOC), `internal/cli/mcp_queries.go`, and `internal/cli/mcp_nav.go` (155 LOC) into a new `internal/service/nav/` package.

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.4 row (lines 130-137):

- **Logical traversal helpers** (`internal/cli/mcp_logical_traversal.go`): `logicalTraversalScope.navScopeFilter`, `logicalTraversalScope.nodeFullPayload` (cross-domain helpers that consume `scope.NavTraversalFilter` and `scope.TraversalFilter`).
- **Nav-side DQL builder** (`internal/cli/mcp_queries.go`): `buildGraphNavQuery` (calls `scope.NavTraversalFilter` + `scope.RootNodeFilter`).
- **Nav-specific helpers** (`internal/cli/mcp_nav.go`): `graphNavItem`, `graphNavDedupe`, `dedupeGraphNav`, `graphNavKey`, `graphNavPayload`, `decodeGraphNavPayload`.

**Cross-sub-drop dependency note**: `findReferencesTraversalFilter` (owned by sub-drop 1.3 service/refs) is called by `logicalTraversalScope.refsScopeFilter` in `mcp_logical_traversal.go`. This sub-drop (1.4) imports `internal/service/refs` for that filter — OR if sub-drop 1.3 places it in `scope/`, this imports `scope`. L2 sub-planner coordinates with 1.3's decision.

**Shared scope helpers** `stringField` / `boolField` (today in `mcp_nav.go`) are NOT re-copied; they come in via `internal/service/scope` (sub-drop 1.0). Traversal-filter assemblers (`scope.TraversalFilter`, `scope.NavTraversalFilter`) come from 1.0 too.

**External deps the new package will import**:
- `internal/service/scope` for traversal-filter assemblers + DQL primitives.
- `internal/service/normalize` for `NormalizeLimit`, `NormalizeNodeType` (used by `mcpServer.handleGraphNav`).
- `internal/service/refs` for `FindReferencesTraversalFilter` (cross-sub-drop coordination — verify final landing with 1.3 sub-planner).
- `core.ArtifactRef` and other types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.4 row for full enumeration.

## Planner

<Filled by the L2 sub-planner subagent in Phase 1. Per parent N.7.j L2-walk-obligation, the L2 sub-planner re-walks the closed transitive call graph from each L1-named symbol via `hylla_node_full(visibility_mode=include_private)` against the current snapshot, surfaces within-1.4 residuals (E3-class single-domain — absorbed) and cross-sub-drop residuals (E1/E2-class — escalate back to parent), then decomposes into droplets with `paths` / `packages` / `acceptance` / `blocked_by`. Per AGENT_CASCADE_DESIGN.md §2.2 (same-package compile-unit rule), all droplets writing to `internal/service/nav` MUST have explicit `blocked_by` chain.>

## Notes

<Filled during planning. Cross-droplet decisions, decomposition cut rationale (`mcp_logical_traversal.go` is 669 LOC — likely needs split into multiple droplets), `_BLOCKERS.toml` shape, verification target, pure-additive invariant reaffirmation, cross-sub-drop coordination with 1.3 on `findReferencesTraversalFilter`.>
