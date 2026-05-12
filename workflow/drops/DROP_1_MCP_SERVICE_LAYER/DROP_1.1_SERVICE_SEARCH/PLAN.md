# DROP_1.1 — service/search typed search extraction

**State:** planning
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11; both Phase 1a precursors complete)
**Paths (expected):** `internal/service/search/**` (new dir only)
**Packages (expected):** `internal/service/search` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.1 row in parent DROP_1's Planner section (lines 103-110)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the typed search service (Hybrid / Keyword / Vector + RawDQL handler) plus search-side DQL builders from `internal/cli/mcp_search.go` (~564 LOC) and parts of `internal/cli/mcp_queries.go` into a new `internal/service/search/` package. NO modifications to `internal/cli/*.go` files in this sub-drop (originals stay until Phase 2 sub-drop 1.8 rewires callers and deletes duplicates).

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.1 row (line 107):

- **Search execution + builders** (in `internal/cli/mcp_search.go`): `keywordSearchQuery`, `buildVectorSearchRoot`, `buildKeywordFilter`, `searchModeFilter`, `effectiveSearchVisibilityMode`, `normalizeSearchIDMode`, `normalizeSearchInternalMode`, `normalizeSearchTestMode`, `validateSearchNodeType`, `decodeSearchHits`, `filterSearchHitsByRepoRef`, `filterSearchRawByRepoRef`, `dgraphTypeForSearch`, `normalizeKeywordFields`, `trimOuterBraces`.
- **Search types** (in `internal/cli/mcp_search.go`): `searchExecution`, `queryNeeds` (per parent's enumeration).
- **Typed service surface**: Hybrid / Keyword / Vector executors + RawDQL handler.

**External deps the new package will import** (verified by parent's L1 walk):
- `internal/service/scope` for `ParseScopedRepoRef`, `ParseOptionalRepoRef`, `RepoBranchFilter`, `RepoRefValue`, `JoinFilterClauses`, `RepoScopeFilter`, `RootNodeFilter`, `SnapshotVersionFilter` (DQL primitives reached by `keywordSearchQuery` + `buildVectorSearchRoot`).
- `internal/service/normalize` for `SearchSourceKeyword`, `SearchSourceVector` constants + `ContainsString` (used by `executeKeywordSearch`).
- `core.ArtifactRef` and other domain types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.1 row (lines 103-110) for full enumeration with `code.depends_on` + `callers` walks AND N.7.j L2-walk-obligation note (L2 sub-planner re-walks the closed transitive graph against the live tree before authoring).

## Planner

<Filled by the L2 sub-planner subagent in Phase 1. Per parent N.7.j L2-walk-obligation, the L2 sub-planner re-walks the closed transitive call graph from each L1-named symbol via `hylla_node_full(visibility_mode=include_private)` against the current snapshot, surfaces within-1.1 residuals (E3-class single-domain — absorbed) and cross-sub-drop residuals (E1/E2-class — escalate back to parent), then decomposes into droplets with `paths` / `packages` / `acceptance` / `blocked_by`. Per AGENT_CASCADE_DESIGN.md §2.2 (same-package compile-unit rule), all droplets writing to `internal/service/search` MUST have explicit `blocked_by` chain.>

## Notes

<Filled during planning. Cross-droplet decisions, decomposition cut rationale (Cut A per-source-file vs Cut B per-symbol-cluster vs cascade recursion into sub-sub-drops), `_BLOCKERS.toml` shape, verification target, pure-additive invariant reaffirmation.>
