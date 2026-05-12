# DROP_1.0b — service/normalize input-normalization helpers + searchSource enum

**State:** planning
**Blocked by:** —
**Paths (expected):** `internal/service/normalize/**` (new dir only)
**Packages (expected):** `internal/service/normalize` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.0b row in parent DROP_1's Planner section
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md` (parent's design source — round-4 D3 dev-locked option (b) "shared internal/service/normalize/ package")
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1a precursor sub-drop (parallel peer of 1.0 service/scope). Pure-additive extraction of input-normalization helpers + searchSource type alias + searchSource enum constants from `internal/cli/{mcp_tools.go, mcp_search.go, tui_adapter.go}` into a new `internal/service/normalize/` package. NO modifications to `internal/cli/*.go` files in this sub-drop (originals stay; Phase 2 sub-drops 1.8 / 1.9 / 1.10 delete duplicates). Sub-drops 1.1-1.7 import this package.

Symbol surface (~10 exported items per parent PLAN.md round-4 walk + round-4 falsification E1 fix):

- **Normalizers** (6): `NormalizeLimit` (17 callers across MCP handlers + history.go + tuiService), `NormalizeSearchTypes`, `NormalizeNodeType`, `NormalizeEmbeddingField`, `ContainsString`, `NormalizedGraphRefs` (calls `DedupeStringList`).
- **Transitive dep** (1): `DedupeStringList` (11 production callers across MCP runtime + TUI adapter).
- **Search-source enum** (3): `SearchSource` type alias + `SearchSourceKeyword` constant + `SearchSourceVector` constant. Required because `NormalizeSearchTypes` switches on the constants and 4 OTHER non-const callers in `mcp_search.go` use `searchSource` as a field/return type.

See parent DROP_1 `PLAN.md` Sub-drop 1.0b row (lines 81-101) for full per-symbol enumeration with `code.depends_on` + `callers` walks AND the N.7.j L2-walk-obligation note (L2 sub-planner re-walks closed transitive graph against the live tree before authoring).

## Planner

<Filled by the L2 sub-planner subagent in Phase 1. Per parent N.7.j L2-walk-obligation, the L2 sub-planner re-walks the closed transitive call graph from each L1-named symbol via `hylla_node_full` against the current snapshot, surfaces any within-1.0b residuals (E3-class single-domain — absorbed) and cross-sub-drop residuals (E1/E2-class — escalate back to parent), then decomposes into droplets with `paths` / `packages` / `acceptance` / `blocked_by`. Per AGENT_CASCADE_DESIGN.md §2.2 (same-package compile-unit rule), all droplets writing to `internal/service/normalize` MUST have explicit `blocked_by` chain.>

## Notes

<Filled during planning. Cross-droplet design coordination, decomposition-cut rationale (Cut A per-source-file vs Cut B per-symbol-cluster), `_BLOCKERS.toml` shape if ≥2 droplets emitted, verification target, pure-additive invariant reaffirmation.>
