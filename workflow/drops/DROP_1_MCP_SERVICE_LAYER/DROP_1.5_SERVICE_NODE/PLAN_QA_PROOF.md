# DROP_1.5 — Plan QA Proof Review (Round 1)

**Reviewer:** go-qa-proof-agent
**Round:** 1
**Verdict:** **pass**
**Date:** 2026-05-12
**Target PLAN.md:** `./PLAN.md` (single droplet 1.5.1)

## Scope of Review

Cut A: one droplet (1.5.1) creating `internal/service/node/` with `node.go` + `node_test.go`. Exported surface: `Request`, `DetailModeNormal`, `DetailModeRaw`, `NormalizeDetailMode`, `BuildNodeFullQuery`, `RedactResponse`. Internal helpers: `annotateEmbeddingField`, `embeddingDimensions`. ~80-100 LOC production estimate.

## 1. Symbol Enumeration Accuracy

Every cited symbol resolves against current committed source / Hylla index.

- **`buildNodeFullQuery` at `internal/cli/mcp_queries.go:662`** — verified via Read; signature `func buildNodeFullQuery(repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int) string` matches plan's `BuildNodeFullQuery` signature line-for-line. Body calls `rootNodeFilter`, `traversalFilter`, `repoRefValue` (all confirmed terminating into `service/scope`).
- **`nodeFullDetailModeNormal` / `nodeFullDetailModeRaw` at `mcp_queries.go:33-34`** — verified via Read. Both `"normal"` and `"raw"` string constants in the same `const` block.
- **`normalizeNodeFullDetailMode` in `mcp_queries.go`** — Hylla `node_full` confirms body: `switch strings.TrimSpace(value) { case nodeFullDetailModeRaw: return nodeFullDetailModeRaw; default: return nodeFullDetailModeNormal }`. Plan's `NormalizeDetailMode` spec (trim → raw iff trimmed=="raw" else normal) matches byte-for-byte. Sole caller: `mcpServer.handleNodeFull`.
- **`redactNodeFullResponse` in `mcp_tools.go`** — Hylla `node_full` confirms body (~36 LOC). Depends on: `annotateEmbeddingField`, `core.ArtifactMetadata`, `core.EmbeddingModeSummaryContentDocstring`, `core.EmbeddingModeContentDocstring`. Stdlib: `encoding/json`, `fmt`. Callers: `mcpServer.handleNodeFull` + one test (`TestRedactNodeFullResponse_ReplacesEmbeddingsWithPresenceMetadata`). Matches plan exactly.
- **`annotateEmbeddingField` in `mcp_tools.go`** — Hylla confirms. Sole caller: `redactNodeFullResponse`. ABSORB classification valid.
- **`embeddingDimensions` in `mcp_tools.go`** — Hylla confirms; type-switch helper. Sole caller: `annotateEmbeddingField`. ABSORB classification valid.

## 2. Exported Surface ↔ Source Symbol Mapping

| Plan export | Maps to | Source location | Verified |
|---|---|---|---|
| `Request` | NEW typed shape (not `nodeFullArgs`) | `internal/service/node/node.go` (new) | n/a — design call, see §4 |
| `DetailModeNormal` | `nodeFullDetailModeNormal` const | `mcp_queries.go:33` | ✓ |
| `DetailModeRaw` | `nodeFullDetailModeRaw` const | `mcp_queries.go:34` | ✓ |
| `NormalizeDetailMode` | `normalizeNodeFullDetailMode` | `mcp_queries.go` | ✓ |
| `BuildNodeFullQuery` | `buildNodeFullQuery` | `mcp_queries.go:662` | ✓ |
| `RedactResponse` | `redactNodeFullResponse` | `mcp_tools.go` | ✓ |

All six exports map cleanly. Renamed exports retain semantic equivalence; signatures preserved.

## 3. `scope.*` Imports Correctness

Plan claims `service/node` will import `service/scope` and use `RootNodeFilter`, `TraversalFilter`, `RepoRefValue`. Verified via Hylla:

- `internal/service/scope/filter.go` exports `RootNodeFilter` (public) — docstring confirms byte-for-byte equivalent to private `rootNodeFilter` in `mcp_queries.go`.
- `internal/service/scope/traversal.go` exports `TraversalFilter` (public) — docstring confirms byte-for-byte equivalent to private `traversalFilter` in `mcp_queries.go`.
- `internal/service/scope/filter.go` exports `RepoRefValue` (public) — docstring confirms byte-for-byte equivalent to private `repoRefValue` in `mcp_queries.go`.

All three exports are public, real, in tree from prior sub-drops (1.0). Plan's import list (`internal/core`, `internal/service/scope`, `encoding/json`, `fmt`, `strings`) is sufficient. Note: plan correctly omits `service/normalize` from the import list — `BuildNodeFullQuery` does not need `NormalizeLimit` (limit is pre-normalized by caller `handleNodeFull`), and `RedactResponse` operates on already-fetched bytes. Plan parent's "External deps" section line 27 (`internal/service/normalize` for handle-node-full callers) refers to caller-side use, not service/node imports. Consistent.

## 4. `nodeFullArgs` Deliberately NOT Ported — Design Call Documented

Plan §RiskNotes line 60 + §ContextBlocks line 71 + §Notes "Cross-sub-drop residuals" all document that `nodeFullArgs` (`internal/cli/mcp_types.go`, struct, confirmed via Hylla) stays in the CLI MCP-layer for deserialization. `service/node.Request` is a new typed service-layer shape with seven fields (`ArtifactRef`, `SourceID`, `Snapshot`, `TraversalScope`, `NodeID`, `Limit`, `DetailMode`). The split is principled: MCP wire-type vs service-layer DTO. Phase 2 will define the conversion in the call-site rewire (sub-drop 1.8/1.10). Acceptable design call.

## 5. No `blocked_by: 1.4` Needed

Plan asserts `service/node` does NOT import `service/nav` and the orchestration happens at the CLI call site. Verified:

- `redactNodeFullResponse`'s `code.depends_on` (Hylla `node_full`): only `annotateEmbeddingField` (internal helper, absorbed) + three `core.*` types. No nav-package symbols.
- `buildNodeFullQuery` (Read of mcp_queries.go:662-684): only `rootNodeFilter`, `traversalFilter`, `repoRefValue` (all → scope) + `fmt.Sprintf` + `max` builtin. No nav-package symbols.
- `normalizeNodeFullDetailMode`'s `code.depends_on`: only the two constants (absorbed) + `strings.TrimSpace`. No nav.

Plan's claim is correct. `logicalTraversalScope.nodeFullPayload` (1.4 scope) is called BY `handleNodeFull` at the CLI orchestration layer; `service/node` only receives the resulting bytes for redaction. No build-order dependency between sub-drops 1.4 and 1.5. Both can run parallel.

## 6. Single Droplet Rationale + LOC Estimate

LOC accounting from Hylla content fields (production code only):

| Symbol | Approx LOC |
|---|---|
| `Request` struct + godoc | ~12 |
| `DetailModeNormal`, `DetailModeRaw` consts | 4 |
| `NormalizeDetailMode` | 8 |
| `BuildNodeFullQuery` (line 662-684) | ~25 |
| `RedactResponse` (verified body) | ~36 |
| `annotateEmbeddingField` (helper) | ~10 |
| `embeddingDimensions` (helper) | ~15 |
| **Total production** | **~110** |

Plan claims `~80-100 LOC`; actual is closer to `~110`. Within the 200 LOC soft ceiling for a droplet and consistent with the cascade's atomic-granularity rule (CLAUDE.md). The estimate is mildly optimistic but not materially wrong — a single builder can still finish this in one shot. **Not a finding.** (Builder-side note: tests will add another ~80-150 LOC for four test funcs with table cases; total file footprint ~190-260 LOC.)

Single-droplet decomposition is justified: all seven absorbed symbols form one closed dependency cluster (`Request` ← `BuildNodeFullQuery` ← `scope.*`; `RedactResponse` ← `annotateEmbeddingField` ← `embeddingDimensions`; `NormalizeDetailMode` ← consts), no cross-cutting consumer in scope, and the alternative (split into two droplets) would require a `blocked_by` between them with no parallelism benefit since one builder handles both halves anyway.

## 7. Coverage Target + Test Naming + `./` Mage Prefix

- **Coverage:** plan AcceptanceCriteria line 46 — `≥90% coverage on the new package`. CLAUDE.md hard floor is 70%; goal 90%. Plan target meets the goal.
- **Test naming:** all four test funcs follow `TestFunc_State_Expected` style or table-driven `TestFunc_Behavior` (e.g. `TestBuildNodeFullQuery_IncludesDefinesValueOf`, `TestBuildNodeFullQuery_SourceTraversalScope`, `TestNormalizeDetailMode`, `TestRedactResponse`). Idiomatic Go.
- **Table-driven discipline:** plan §KindPayload entries 11-13 all explicitly mark `table-driven`. Aligns with CLAUDE.md "table-driven for anything with input variants."
- **`./` mage prefix discipline (per WORKFLOW.md):** plan §ValidationPlan + AcceptanceCriteria use `mage checkPkg internal/service/node` (package path form, not relative). This is the convention prior sub-drops 1.3 / 1.4 used and is correct for `mage checkPkg`. **Observation:** the literal `./internal/service/node` form is also used in some past droplets; the form `internal/service/node` is acceptable here because `checkPkg` accepts either. Not a finding.

## 8. Pure-Additive Invariant

Plan §ContextBlocks line 66 + §Notes line 209 explicitly list `internal/cli/mcp_queries.go`, `mcp_tools.go`, `mcp_types.go`, `mcp_logical_traversal.go` as READ-ONLY references. §CompletionContract line 167 enforces `git diff --name-only` validation. No writes to `internal/cli/*.go` in the droplet `paths` field (`internal/service/node/node.go` and `internal/service/node/node_test.go` only). Constraint is well-formed and verifiable at build-QA time.

## 9. Process / WORKFLOW.md Compliance

- **No `_BLOCKERS.toml`** — correct per WORKFLOW.md (`_BLOCKERS.toml` only needed when ≥2 immediate children). Verified via git status: file does not exist for 1.5.
- **Drop dir scaffold present** — `PLAN.md` exists from `_TEMPLATE/`.
- **`blocked_by` field** — droplet 1.5.1 row line 177 says `(none — service/scope and service/normalize are already done; no dep on service/nav)`. Consistent with parent PLAN.md sub-drop 1.5 row's `Blocked by: —`.
- **N.7.j classification walk** — §Notes table lines 213-234 enumerate every node-full-adjacent symbol with ABSORB/TERMINATE/READ-ONLY/E2 classification. Complete and accurate per Hylla cross-check.

## 10. Findings

**None blocking.** Two low-severity observations routed back to the orchestrator (not finding-grade — informational only):

- **[Axis: atomic-decomposition] [severity: low]** Actual production LOC (~110) trends above the plan's `~80-100` estimate. Builder should be aware; well within the 200 LOC soft ceiling so no replanning needed.
- **[Axis: specify-block-well-formedness] [severity: low]** Plan §ContextBlocks line 75 notes `service/node` imports `internal/service/scope` for `RootNodeFilter`, `TraversalFilter`, `RepoRefValue` — this is correct, but the plan's parent §"External deps" line 27 also mentions `service/normalize` as an import target. The two passages refer to different scopes (parent line is caller-side; child §ContextBlocks is service-layer side). The child plan correctly omits `service/normalize` from imports. No conflict — but if the dev or builder cross-reads parent's blurb they may add an unnecessary import. Builder check: `service/node.go` should NOT import `internal/service/normalize`.

## 11. Missing Evidence

None.

## 12. Verdict

**PASS.** All eight verification axes from the proof appendix are satisfied:

1. Symbol enumeration: every cited file:line resolves to the named symbol in current source.
2. Exported surface: six exports map cleanly to source symbols.
3. `scope.*` imports: all three exports (`RootNodeFilter`, `TraversalFilter`, `RepoRefValue`) are real, public, in tree.
4. `nodeFullArgs` design split: documented and principled (MCP wire vs service DTO).
5. No `blocked_by: 1.4`: confirmed — no nav-package dependency in any absorbed symbol.
6. Single droplet: justified by closed dependency cluster + atomic-granularity rule; LOC mildly optimistic but within ceiling.
7. Coverage ≥90% target, table-driven tests, idiomatic naming.
8. Pure-additive: enforced via §ContextBlocks + git-diff check in §CompletionContract.

The two low-severity observations are informational and do not gate progression. Plan is ready for build (after parallel falsification sibling clears).

## Hylla Feedback

None — Hylla answered every query needed:

- `hylla_search_keyword` on `RootNodeFilter TraversalFilter RepoRefValue` returned all three with full docstrings (the docstrings explicitly cite the source `internal/cli/mcp_queries.go` private originals, which is exactly what a planner cross-check needs).
- `hylla_search_keyword` on `redactNodeFullResponse annotateEmbeddingField embeddingDimensions normalizeNodeFullDetailMode` returned all four with file paths + docstrings.
- `hylla_node_full` on `redactNodeFullResponse` returned full content body + `code.depends_on` list — sufficient to confirm no nav-package edge.
- `hylla_node_full` on `normalizeNodeFullDetailMode` returned full content body — sufficient to confirm the case-sensitive `"raw"` match.

Hybrid keyword mode (`fields=["content"]` plus tail-symbol id_search_mode) was the right tool for every spot-check.
