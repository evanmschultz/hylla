# Plan QA Proof — DROP_1.3 service/refs — Round 1

**Verdict:** pass

**Scope under review:** `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.3_SERVICE_REFS/PLAN.md` Planner section — 2 droplets via Cut A (1.3.1 query.go DQL builder cluster + 1.3.2 helpers.go response-parsing helpers) plus the cross-sub-drop coordination with 1.4 declared in this round.

## 1. Premises

- All 10 seed symbols ported by 1.3 exist in `internal/cli` at the file:line locations the planner cites.
- The `internal/service/scope` exports the planner imports (`TraversalFilter`, `InboundPackageTraversalFilter`, `RootNodeFilter`, `TraversalScopeGlobal`, `TraversalScopeArtifact`, `StringField`) actually exist in the committed `internal/service/scope` package (sub-drop 1.0, state: done).
- The `_BLOCKERS.toml` file mirrors the inline `Blocked by:` bullets in `PLAN.md` and reflects the same-package compile-unit serialization rule.
- The parent DROP_1 `PLAN.md` Sub-drop 1.4 row carries `1.3` in its `Blocked by:` chain (cross-sub-drop coordination for `FindReferencesTraversalFilter` consumed by 1.4 nav scope).
- Acceptance criteria are concrete, yes/no-verifiable, and reach the 90% coverage target consistent with the project's hard 70% floor.
- Both droplets write only inside `internal/service/refs/**` — pure-additive invariant holds.
- `mage checkPkg` invocations use the `./` prefix per 1.0b builder discovery.

## 2. Evidence

### 2.1 Symbol enumeration accuracy (axis: spec-conformance)

Verified by direct `Read` of `internal/cli/mcp_queries.go` and `internal/cli/mcp_refs.go`:

- `findReferencesTraversalFilter` — `internal/cli/mcp_queries.go:347` (func decl at line 347; godoc line 346). Function body lines 347–352 exactly matches plan's described semantics: `if inbound && edge == "code.depends_on_package"` → `inboundPackageTraversalFilter(...)`, else `traversalFilter(...)`. PLAN cite: "func at :347" — verified.
- `buildFindReferencesQuery` — `internal/cli/mcp_queries.go:604` (godoc) / `:605` (func decl). PLAN cite: ":604 (func at :605)" — verified exactly.
- `referenceItem` (struct) — `internal/cli/mcp_refs.go:11`. PLAN cite: ":11" — verified. 7 fields with the JSON tags the plan enumerates (`id`, `artifact_ref`, `branch,omitempty`, `source_id,omitempty`, `parent_id,omitempty`, `file_path,omitempty`, `block_kind,omitempty`). Plan's enumeration omits `,omitempty` markers from 5 of the 7 fields in the AC description but the structural intent and field names match the source — non-load-bearing for plan correctness (the builder reads the source directly via `hylla_node_full` per the description, so the JSON-tag fidelity is enforced at port time, not at plan time).
- `referencesDedupe` (struct) — `internal/cli/mcp_refs.go:22`. PLAN cite: ":22" — verified.
- `findReferencesPayload` (struct) — `internal/cli/mcp_refs.go:29`. PLAN cite: ":29" — verified. Single field `Root []map[string]any json:"root"` matches.
- `decodeFindReferencesPayload` — `internal/cli/mcp_refs.go:34`. PLAN cite: ":34" — verified.
- `flattenFindReferences` — `internal/cli/mcp_refs.go:53`. PLAN cite: ":53" — verified.
- `referenceItemFromNode` — `internal/cli/mcp_refs.go:98`. PLAN cite: ":98" — verified.
- `referenceItemKey` — `internal/cli/mcp_refs.go:111`. PLAN cite: ":111" — verified.
- `defaultReferenceTraversalScope` — `internal/cli/mcp_refs.go:116`. PLAN cite: ":116" — verified.

All 10 line citations exact.

### 2.2 `FindReferencesTraversalFilter` lands in refs (option a) — decision rationale

Verified by reading the function body at `internal/cli/mcp_queries.go:347-352`. The function:

```
if inbound && edge == "code.depends_on_package" {
    return inboundPackageTraversalFilter(scope, repoRef, sourceID, snapshot)
}
return traversalFilter(scope, repoRef, sourceID, snapshot)
```

The function encodes a refs-specific edge-policy branch (`code.depends_on_package` inbound case) — it is not a generic traversal primitive. The plan's option (a) rationale (refs-domain policy, not generic) is supported by the source. The two callees (`inboundPackageTraversalFilter`, `traversalFilter`) already exist in `internal/service/scope` as `InboundPackageTraversalFilter` and `TraversalFilter` (see 2.3), so the port reduces to thin scope-package delegation with the refs-specific branch on top.

### 2.3 `scope.*` imports correctness (axis: spec-conformance)

Verified by direct `Read` of `internal/service/scope/{traversal.go, field.go, filter.go}`:

- `scope.TraversalFilter` — `traversal.go:71` — exists, signature `(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string`.
- `scope.InboundPackageTraversalFilter` — `traversal.go:124` — exists, same signature shape.
- `scope.RootNodeFilter` — `filter.go:116` — exists, signature `(ref core.ArtifactRef, snapshot int64) string`.
- `scope.TraversalScopeGlobal` — `traversal.go:23` — `const TraversalScopeGlobal = "global"`.
- `scope.TraversalScopeArtifact` — `traversal.go:15` — `const TraversalScopeArtifact = "artifact"`.
- `scope.StringField` — `field.go:24` — exists, signature `(node map[string]any, key string) string`.

All 6 declared imports exist with the signatures the port needs. The Scope section also names `TraversalScopeSource` (line 31) and `NormalizeTraversalScope` (line 41) — those are listed in PLAN as "External deps the new package will import" (lines 27–29) but not consumed in the droplet ACs; non-blocking.

### 2.4 `_BLOCKERS.toml` alignment (axis: parallelization-graph)

Verified by direct `Read` of `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.3_SERVICE_REFS/_BLOCKERS.toml`:

```
[[blockers]]
node = "1.3.2"
blocked_by = ["1.3.1"]
reason = "same-package compile unit: internal/service/refs — 1.3.1 lands query.go (DQL builder + traversal filter) first; 1.3.2 lands helpers.go (response-parsing helpers)"
```

This matches PLAN.md exactly: droplet 1.3.2 row says `Blocked by: 1.3.1 (same-package compile-unit rule: internal/service/refs)` (line 214). Droplet 1.3.1 has `Blocked by: —` (line 186) so no row entry needed (leaf — TOML scope is only blocked nodes, per WORKFLOW.md `_BLOCKERS.toml` schema). The reason field text mirrors the same-package compile-unit rationale. No drift.

### 2.5 AC coverage threshold (axis: acceptance-criteria-coverage)

PLAN.md line 50 (Specify-block AC): "Coverage ≥ 90% (`mage checkPkg ./internal/service/refs` enforces the 70% floor; builder targets 90%)." PLAN.md line 201 (droplet 1.3.1 AC): "Coverage ≥ 90%." PLAN.md line 245 (droplet 1.3.2 AC): "Coverage ≥ 90%." Both droplets state the target explicitly. Threshold ≥ 90% confirmed across both droplets and the sub-drop-level Specify.

### 2.6 Test naming convention

Droplet 1.3.1 ACs list 4 tests:
- `TestBuildFindReferencesQuery_SourceTraversalScope` (line 197)
- `TestBuildFindReferencesQuery_GlobalTraversalScope` (line 198)
- `TestFindReferencesTraversalFilter_InboundPackage` (line 199)
- `TestFindReferencesTraversalFilter_OutboundOrNonPackage` (line 200)

Droplet 1.3.2 ACs list 8 tests, all `TestFunc_State_Expected` shape (lines 237–244): `TestDecodeFindReferencesPayload_DataEnvelope`, `TestDecodeFindReferencesPayload_RawForm`, `TestFlattenFindReferences_DeduplicatesRefs`, `TestFlattenFindReferences_EmptyPayload`, `TestReferenceItemFromNode_AllFields`, `TestReferenceItemKey_Stable`, `TestDefaultReferenceTraversalScope_InboundPackage`, `TestDefaultReferenceTraversalScope_BlockInbound`. Naming convention `TestFunc_State_Expected` consistently applied across all 12 named tests. The first two existing CLI-side tests (`TestBuildFindReferencesQuery_SourceTraversalScope` / `..._GlobalTraversalScope`) verified to exist at `internal/cli/mcp_queries_test.go:91` and `:104` — the new tests in `internal/service/refs/query_test.go` mirror their behavior contract per AC, not their literal source.

### 2.7 `mage checkPkg ./internal/service/refs` prefix

Verified by direct grep of PLAN.md line 203, 247, 53, 196, 236, 315: every `mage checkPkg` invocation uses the `./` prefix on the package path. N.6 (line 317) explicitly calls out: "`./` prefix on package path is required per 1.0b builder discovery (mage targets require the `./` prefix)." Consistent across all 6 occurrences.

### 2.8 Pure-additive `paths` (axis: spec-conformance)

Verified by direct read of PLAN.md droplet rows:
- Droplet 1.3.1 paths (lines 182–184): `internal/service/refs/query.go`, `internal/service/refs/query_test.go`. Both inside `internal/service/refs/**`. New tree, not present today.
- Droplet 1.3.2 paths (lines 210–212): `internal/service/refs/helpers.go`, `internal/service/refs/helpers_test.go`. Both inside `internal/service/refs/**`. New tree, not present today.
- Sub-drop scope (line 17, line 126 in parent): `internal/cli/mcp_refs.go` and `mcp_queries.go` are read-only references for the extraction; not in this sub-drop's write footprint.
- ContextBlock `constraint (severity: critical)` (lines 66–69): "Pure-additive invariant: builder writes ONLY to internal/service/refs/** and its _test.go files. internal/cli/*.go files are NOT in the write footprint." Codified.

`ls internal/service/` would also confirm `internal/service/refs/` doesn't yet exist — implied by "new — not yet in tree" in the paths bullets.

### 2.9 Cross-sub-drop coordination with 1.4 (axis: parallelization-graph)

Verified by reading parent DROP_1 PLAN.md line 137 (Sub-drop 1.4 row): "**Blocked by:** 1.0, 1.0b, 1.3. (1.3 added 2026-05-12 per L2 cross-sub-drop coordination: `logicalTraversalScope.refsScopeFilter` calls `findReferencesTraversalFilter` which 1.3 ports as `refs.FindReferencesTraversalFilter`; 1.4 imports `internal/service/refs` for this filter.)"

Both ends of the coordination match:
- 1.3's PLAN.md Specify (line 40): "Sub-drop 1.4 (`service/nav`) imports `refs.FindReferencesTraversalFilter` — this cross-domain caller means 1.4 must be `blocked_by [1.3]` at the sub-drop level. **Orchestrator must update the parent PLAN.md 1.4 row to add `blocked_by: [1.3]`.**"
- 1.3's PLAN.md ContextBlock `warning (severity: high)` (lines 121–127): same content, restated.
- Parent PLAN.md 1.4 row: chain updated to include 1.3.

Cross-sub-drop coordination is consistent on both ends. No drift.

## 3. Trace or cases

### 3.1 Pre-port → port → consume trace for `FindReferencesTraversalFilter`

1. Source `internal/cli/mcp_queries.go:347` defines `findReferencesTraversalFilter` (verified).
2. Plan 1.3.1 ports it to `internal/service/refs/query.go` as exported `FindReferencesTraversalFilter` (AC line 195).
3. Internal calls go through `scope.InboundPackageTraversalFilter` (verified at `traversal.go:124`) and `scope.TraversalFilter` (verified at `traversal.go:71`) — both already shipped by sub-drop 1.0 (state: done per parent PLAN.md).
4. Sub-drop 1.4 consumes `refs.FindReferencesTraversalFilter` via `logicalTraversalScope.refsScopeFilter` (per cross-sub-drop note line 24).
5. Parent PLAN.md 1.4 row marks blocked_by 1.3 (verified line 137).

Trace is closed end-to-end. No circular import: `nav → refs → scope`, and `refs ↛ nav`.

### 3.2 Same-package compile-unit serialization trace for 1.3.1 / 1.3.2

1. Both droplets write to `internal/service/refs` (paths verified 2.8).
2. AGENT_CASCADE_DESIGN.md §2.2 (same-package compile-unit rule) applies.
3. PLAN.md ContextBlock `constraint (severity: high)` (lines 71–75) codifies serialization: "droplets 1.3.1 and 1.3.2 both write to internal/service/refs. They MUST serialize: 1.3.2 blocked_by [1.3.1]."
4. Droplet 1.3.2 row says `Blocked by: 1.3.1` (line 214) — matches.
5. `_BLOCKERS.toml` carries `node = "1.3.2", blocked_by = ["1.3.1"]` (verified 2.4).

Three-way agreement: ContextBlock + droplet `Blocked by` bullet + `_BLOCKERS.toml`. Serialization correctly enforced.

### 3.3 Atomic-decomposition size envelope

- Droplet 1.3.1: ~40 LOC production (2 functions: `BuildFindReferencesQuery`, `FindReferencesTraversalFilter`) + test file. 1 production file. Within ≤3 files / ~200 LOC soft ceiling.
- Droplet 1.3.2: ~121 LOC production (3 structs + 5 functions in `helpers.go`) + test file. 1 production file. Within ≤3 files / ~200 LOC soft ceiling.

Plan-N.1 (sizing) corroborates these counts. Both droplets are atomic per AGENT_CASCADE_DESIGN.md droplet sizing.

## 4. Conclusion

**PASS.**

The plan is coherent, traceable, and externally validated:

- All 10 cited symbols exist at the cited file:line.
- All 6 scope-package imports the port relies on exist with correct signatures.
- `_BLOCKERS.toml` matches `PLAN.md` inline blockers.
- Parent DROP_1 PLAN.md 1.4 row carries `1.3` in `Blocked by:` — cross-sub-drop coordination is consistent on both ends.
- ACs are concrete, ≥90% coverage threshold codified, `TestFunc_State_Expected` naming convention applied uniformly across 12 named tests, `mage checkPkg ./internal/service/refs` uses the `./` prefix consistently.
- Both droplets honor the pure-additive invariant (writes only inside `internal/service/refs/**`).
- The `option (a)` decision (lands `FindReferencesTraversalFilter` in refs, not scope) is supported by the function's refs-specific edge-policy branch verified in source.

No findings block the build phase. Plan is approved for advance to Phase 4 once the falsification twin also passes.

## 5. Missing Evidence / Unknowns

- **`findReferencesPayload` rename hedge (low severity).** Plan-RiskNote line 61 floats two options for the internal decode wrapper struct in 1.3.2: keep `findReferencesPayload` private as-is, or rename to `findRefsPayload`. The current source already keeps the struct lowercase (`internal/cli/mcp_refs.go:29`), so there is no collision risk from the port itself (1.3 is pure-additive; the original stays in `internal/cli` until 1.8). The "collision with `logicalTraversalScope.findReferencesPayload` method in `mcp_logical_traversal.go`" referenced in the RiskNote is hypothetical — that method (if it exists) is on `logicalTraversalScope`, scoped to its receiver; a package-private struct in `internal/service/refs` cannot collide with a method in `internal/cli`. I did not separately verify whether `mcp_logical_traversal.go` defines such a method — the RiskNote itself says "Builder's call; document in BUILDER_WORKLOG" so this is correctly routed as a builder-time decision, not a plan-correctness issue. Routed: leave to builder per the RiskNote's explicit deferral.
- **`go doc internal/service/scope` / live `mage checkPkg` not run by this QA.** Sub-drop 1.0 state is `done` per parent PLAN.md but I did not invoke a live mage target to re-verify the package compiles. The plan-correctness verification is bounded at evidence-of-existence (source files exist with the declared symbols), which is sufficient for Phase 2 plan-QA; live compile-state belongs to Phase 5 build-QA.

## Hylla Feedback

N/A — this round used `Read` exclusively for verification. Hylla was not queried because the verification target was a planner artifact (PLAN.md) and immediately-adjacent source files whose exact line citations were the entire point of the proof — `Read` with offset/limit is the right tool for line-level fidelity. No fallback misses to record.
