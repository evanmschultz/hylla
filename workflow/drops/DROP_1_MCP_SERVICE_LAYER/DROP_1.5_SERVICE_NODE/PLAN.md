# DROP_1.5 — service/node typed node-full extraction

**State:** planning
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11)
**Paths (expected):** `internal/service/node/**` (new dir only)
**Packages (expected):** `internal/service/node` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.5 row in parent DROP_1's Planner section (lines 139-146)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the `node.full` handler logic + supporting DQL builder `buildNodeFullQuery` from `internal/cli/mcp_queries.go` into a new `internal/service/node/` package.

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.5 row (lines 139-146):

- **DQL builder** (`internal/cli/mcp_queries.go`): `buildNodeFullQuery` (calls `scope.RootNodeFilter` + `scope.TraversalFilter` + `scope.RepoRefValue`).
- **Node-full handler logic** in `internal/cli/mcp_queries.go` or `mcp_tools.go` that backs the `node.full` MCP tool call (`mcpServer.handleNodeFull` + related decoders).
- **Detail-mode constants/normalizers** (per round-4 walk evidence in parent N.5 + sub-drop 1.1 escalation): `normalizeNodeFullDetailMode` + `nodeFullDetailModeNormal` / `nodeFullDetailModeRaw` constants are explicitly named as 1.5 scope by sub-drop 1.1's escalation note. L2 sub-planner verifies via Hylla.

**External deps the new package will import**:
- `internal/service/scope` for scope parsers + traversal-scope constants + `NormalizeTraversalScope` + DQL filter primitives + `TraversalFilter` (the traversal-filter assembler that `buildNodeFullQuery` reaches).
- `internal/service/normalize` for `NormalizeLimit` + `NormalizeNodeType` (used by `mcpServer.handleNodeFull`).
- `core.ArtifactRef` and other types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.5 row for full enumeration.

## Planner

<Filled by the L2 sub-planner subagent in Phase 1. Per parent N.7.j L2-walk-obligation, the L2 sub-planner re-walks the closed transitive call graph from each L1-named symbol via `hylla_node_full(visibility_mode=include_private)` against the current snapshot, surfaces within-1.5 residuals (E3-class single-domain — absorbed) and cross-sub-drop residuals (E1/E2-class — escalate back to parent), then decomposes into droplets with `paths` / `packages` / `acceptance` / `blocked_by`. Per AGENT_CASCADE_DESIGN.md §2.2 (same-package compile-unit rule), all droplets writing to `internal/service/node` MUST have explicit `blocked_by` chain.>

## Notes

<Filled during planning. Cross-droplet decisions, decomposition cut rationale (likely a single droplet given small surface; verify), `_BLOCKERS.toml` shape (only if ≥2 droplets), verification target, pure-additive invariant reaffirmation.>
