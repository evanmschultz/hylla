# DROP_1.0 — service/scope shared helpers + traversal-scope constants + DQL filter primitives

**State:** planning
**Blocked by:** —
**Paths (expected):** `internal/service/scope/**` (new dir only)
**Packages (expected):** `internal/service/scope` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.0 row in parent DROP_1's Planner section
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md` (parent's design source — Specify block at §6, mandate at §6.7.6)
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-09
**Closed:** —

## Scope

Phase 1a precursor sub-drop. Pure-additive extraction of scope-resolution helpers + traversal-scope constants + DQL filter primitives + traversal-filter assemblers from `internal/cli/{mcp_tools.go, mcp_nav.go, mcp_queries.go, mcp_refs.go}` into a new `internal/service/scope/` package. NO modifications to `internal/cli/*.go` files in this sub-drop (originals stay; Phase 2 sub-drop 1.8 deletes duplicates). Sub-drops 1.1-1.7 import this package.

Symbol surface (~16 exported items per parent PLAN.md round-4 walk + round-4 falsification E2 fix): scope parsers (`ParseScopedRepoRef`, `ParseOptionalRepoRef`, `ParseArtifactRef`), JSON field accessors (`StringField`, `BoolField`), traversal-scope constants (`TraversalScopeArtifact`, `TraversalScopeGlobal`, `TraversalScopeSource`), normalizing utility (`NormalizeTraversalScope`), DQL filter primitives (`JoinFilterClauses`, `RepoBranchFilter`, `RootNodeFilter`, `SnapshotVersionFilter`, `SourceScopeFilter`, `RepoScopeFilter`, `RepoRefValue`, `LatestVersionFilter`, `OpenVersionEnd`), traversal-filter assemblers (`TraversalFilter`, `NavTraversalFilter`, `InboundPackageTraversalFilter`).

See parent DROP_1's PLAN.md "Sub-drop 1.0" row for full per-symbol enumeration with `code.depends_on` + `callers` walks (round-3 + round-4 walk evidence) AND parent's N.7.j L2-walk-obligation note.

## Planner

<Filled by the L2 planner subagent in Phase 1.2 of this sub-drop. The L2 planner reads parent DROP_1's PLAN.md "Sub-drop 1.0" row (full symbol enumeration), this sub-drop's `PLAN.md` header, parent's `SKETCH.md` design source, AND walks the closed transitive call graph independently per parent's N.7.j L2-walk-obligation (round-4 plan-QA falsification structural-failure-mode resolution). L2 plan-QA twins must attack walk completeness against this sub-drop's footprint.>

## Notes

<Reserved for L2 planner-time cross-droplet decisions. Empty until Phase 1.2 spawns the L2 planner.>
