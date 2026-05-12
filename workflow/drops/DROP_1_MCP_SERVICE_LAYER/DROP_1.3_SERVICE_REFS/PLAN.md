# DROP_1.3 — service/refs typed find-references extraction

**State:** planning
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11)
**Paths (expected):** `internal/service/refs/**` (new dir only)
**Packages (expected):** `internal/service/refs` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.3 row in parent DROP_1's Planner section (lines 121-128)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the `refs.find` handler + DQL builders + refs-specific helpers from `internal/cli/mcp_queries.go` and `internal/cli/mcp_refs.go` (121 LOC) into a new `internal/service/refs/` package.

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.3 row (lines 121-128):

- **DQL builders** (`internal/cli/mcp_queries.go`): `buildFindReferencesQuery`, `findReferencesTraversalFilter`.
- **Refs-specific helpers** (`internal/cli/mcp_refs.go`): `referenceItem`, `referencesDedupe`, `findReferencesPayload`, `decodeFindReferencesPayload`, `flattenFindReferences`, `referenceItemFromNode`, `referenceItemKey`, `defaultReferenceTraversalScope`.

**Cross-domain dependency note** (per parent's round-4 walk): `findReferencesTraversalFilter` has 2 callers — `buildFindReferencesQuery` (in 1.3 scope) AND `logicalTraversalScope.refsScopeFilter` (in sub-drop 1.4 nav scope). The function ports here as `refs.FindReferencesTraversalFilter`; 1.4 imports `internal/service/refs` for it. (Sub-planner at L2 may alternatively decide to place it in `internal/service/scope` if lighter-weight — document the call.)

**External deps the new package will import**:
- `internal/service/scope` for `StringField`, scope parsers, traversal-scope constants (`TraversalScopeArtifact` / `TraversalScopeGlobal` / `TraversalScopeSource`), `NormalizeTraversalScope`, `TraversalFilter`, `InboundPackageTraversalFilter`.
- `internal/service/normalize` for `NormalizeLimit`, `NormalizeNodeType` (used by `mcpServer.handleFindReferences`).
- `core.ArtifactRef` and other types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.3 row for the full enumeration + cross-domain caller flag.

## Planner

<Filled by the L2 sub-planner subagent in Phase 1. Per parent N.7.j L2-walk-obligation, the L2 sub-planner re-walks the closed transitive call graph from each L1-named symbol via `hylla_node_full(visibility_mode=include_private)` against the current snapshot, surfaces within-1.3 residuals (E3-class single-domain — absorbed) and cross-sub-drop residuals (E1/E2-class — escalate back to parent), then decomposes into droplets with `paths` / `packages` / `acceptance` / `blocked_by`. Per AGENT_CASCADE_DESIGN.md §2.2 (same-package compile-unit rule), all droplets writing to `internal/service/refs` MUST have explicit `blocked_by` chain.>

## Notes

<Filled during planning. Cross-droplet decisions, decomposition cut rationale, `_BLOCKERS.toml` shape, verification target, pure-additive invariant reaffirmation, `findReferencesTraversalFilter` cross-domain caller resolution.>
