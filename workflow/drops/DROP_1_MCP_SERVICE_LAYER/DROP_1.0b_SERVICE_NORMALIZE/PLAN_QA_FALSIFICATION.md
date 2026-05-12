# PLAN_QA_FALSIFICATION — sub-drop 1.0b service/normalize — Round 1

**Working dir:** `/Users/evanschultz/Documents/Code/hylla/hylla/main`
**Sub-drop:** `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0b_SERVICE_NORMALIZE/`
**Plan under attack:** `./PLAN.md`
**Round:** 1
**Verdict:** **fail (low+medium severity counterexamples — all mitigatable inside the plan; no architectural defects)**

## Premises

- Plan must produce a deterministic, atomic decomposition of the 10 input-normalization / search-source-enum exports into 3 droplets serialized over one Go package (`internal/service/normalize`).
- Per AGENT_CASCADE_DESIGN §2.2, all droplets sharing a package MUST serialize via explicit `blocked_by`.
- Per `CLAUDE.md`, project verification gate is `mage checkPkg <pkg>` (no raw `go test`, no `mage install`, no `mage integration`).
- Per N.7.j L2-walk-obligation, planner must re-walk the closed transitive call graph against the live tree to surface cross-sub-drop residuals.
- Per memory `feedback_hylla_feedback_rebuild_only.md`, `## Hylla Feedback` entries must surface current-MCP friction the rebuild must correct.

## Evidence (this turn)

All Hylla calls run against `github.com/evanmschultz/hylla@main` with `visibility_mode=include_private` (defaulted via the node-full path) and `traversal_scope=global`. Live-tree reads confirm node bodies for symbols where Hylla content was load-bearing.

- `hylla_node_full` on `normalizeLimit` — file `internal/cli/mcp_queries.go`; callers list = 17 (9 mcpServer methods in `mcp_tools.go`, 2 funcs in `history.go`, 6 tuiService methods in `tui_adapter.go`); `code.depends_on = []` (stdlib only — `fmt`).
- `hylla_node_full` on `normalizeSearchTypes` — file `internal/cli/mcp_tools.go`; callers = `mcpServer.handleSearch`, `tuiService.SearchGraph`; `code.depends_on` = `searchSourceKeyword`, `searchSourceVector`.
- `hylla_node_full` on `dedupeStringList` — file `internal/cli/tui_adapter.go`; 11 callers (1 test + 10 production: `Runner.runMCP` in `mcp.go`; `tuiService.syncMCPRuntimeRegistry`, `upsertMCPRuntimeRegistryEntry` in `mcp_runtime_sync.go`; `discoverSessionGraphRefs`, `ensureToolCallGraphRef`, `executeMCPToolCallAcrossGraphs`, `normalizedGraphRefs`, `tuiService.MCPChatCompletion`, `tuiService.attachRuntimeMCPInstances`, `tuiService.canonicalMCPGraphRefs` in `tui_adapter.go`).
- `hylla_node_full` on `normalizedGraphRefs` — file `internal/cli/tui_adapter.go`; `code.depends_on` = `dedupeStringList` only; 5 production callers + 1 test.
- `hylla_node_full` on `searchSource` — `block_kind=type_alias`; callers = 7 (5 non-const: `buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`, `searchExecution` struct, `searchHit` struct, plus 2 constants `searchSourceKeyword`, `searchSourceVector`).
- `hylla_node_full` on `searchSourceKeyword` — `defines_value_of` → `searchSource`; callers = `normalizeSearchTypes`, `mcpServer.executeKeywordSearch`, `mcpServer.handleSearch`, plus 3 tests.
- `hylla_node_full` on `searchSourceVector` — `defines_value_of` → `searchSource`; callers = `normalizeSearchTypes`, `mcpServer.handleSearch`, `mcpServer.executeVectorSearch`, `tuiService.SearchGraph`, plus 2 tests.
- `hylla_node_full` on `normalizeNodeType`, `normalizeEmbeddingField`, `containsString` — all in `internal/cli/mcp_tools.go`; callers all in `internal/cli`.
- `hylla_node_full` on `parseHistoryArtifactsArgs` — file `internal/cli/history.go`; confirms call to `normalizeLimit(options.Limit, defaultHistoryArtifactLimit, maxHistoryRunLimit)`.
- `Read` of `internal/cli/mcp_queries.go:255-280` confirms `normalizeLimit` body at lines 260-273.
- `Read` of `internal/cli/mcp_search.go:1-40` confirms `searchSource` type at line 16, `searchSourceKeyword` at line 20, `searchSourceVector` at line 22.
- `Read` of `internal/service/scope/{parse,filter,traversal,field}.go` — confirms `internal/service/scope/` (sub-drop 1.0 territory, closed) references ZERO 1.0b symbols (no `normalize*`, no `dedupe*`, no `containsString`, no `searchSource*`). No cross-sub-drop residual.
- `Read` of `DROP_1.0_SERVICE_SCOPE/PLAN.md:1-100` confirms sub-drop 1.0 droplet 1.0.1 AC: "Coverage on the new file is at or above 90%".

## Trace or cases (each axis below is either REFUTED with evidence or CONFIRMED as a counterexample)

### Axis A — WORKFLOW.md Phase 2 mandatory attacks

- **A.1 — missing `blocked_by` between droplets sharing a package** — REFUTED. PLAN.md chain: 1.0b.1 (no blocker) → 1.0b.2 (blocked by 1.0b.1) → 1.0b.3 (blocked by 1.0b.2). All 3 pairs (1↔2, 2↔3, 1↔3) covered transitively. Same-compile-unit rule satisfied.
- **A.2 — cycle in `blocked_by`** — REFUTED. Chain is strictly linear with monotonically increasing droplet IDs; acyclic.
- **A.3 — `_BLOCKERS.toml` / PLAN.md drift** — REFUTED. PLAN.md `Blocked by:` bullets (1.0b.2 ← 1.0b.1; 1.0b.3 ← 1.0b.2) match `_BLOCKERS.toml` `[[blockers]]` rows exactly. No droplet missing from either side.

### Axis B — N.7.j L2-walk-obligation

- **B.1 — hidden caller in another sub-drop's scope** — REFUTED. Re-walked `normalizeLimit` (17 callers), `normalizeSearchTypes` (2 callers), `dedupeStringList` (10 production callers), `searchSource` (7 callers): every non-test caller lives in `internal/cli/{mcp.go, mcp_tools.go, mcp_search.go, mcp_runtime_sync.go, history.go, tui_adapter.go}`. Verified `internal/service/scope/*.go` (1.0 territory, closed) references zero 1.0b symbols.
- **B.2 — hidden `code.depends_on` edge across sub-drops** — REFUTED. `normalizeLimit.code.depends_on=[]` (stdlib `fmt` only). `normalizeSearchTypes.code.depends_on = {searchSourceKeyword, searchSourceVector}` — both in scope. `normalizedGraphRefs.code.depends_on = {dedupeStringList}` — in scope. `normalizeNodeType`, `normalizeEmbeddingField`, `containsString`, `dedupeStringList`: all stdlib-only. No cross-sub-drop import would be forced.
- **B.3 — `searchSource` non-const callers verified** — Hylla shows 5 non-const callers (`buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`, `searchExecution`, `searchHit`), NOT 4 as the parent PLAN.md round-4 E1 text and the 1.0b scope-summary (line 23) state. The parenthetical itemization lists 5 items in PLAN.md line 23 (`buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`, `searchExecution.Source field`, `searchHit.Source field`) but counts them as "4 OTHER non-const callers". Off-by-one in narrative, but the SCOPE decision (port `SearchSource` type to `normalize` so 1.1 can import it) is unaffected — whether 4 or 5 non-const dependents downstream in 1.1, the resolution is identical. See C1.

### Axis C — acceptance-criteria attack

- **C.1 — acceptance criteria yes/no-verifiable** — CONFIRMED (low severity). AC bullets reference "byte-for-byte semantic port of `normalizeLimit` at `internal/cli/mcp_queries.go:261-273`" (1.0b.2 AC #1) and "byte-for-byte semantic port of `normalizeSearchTypes` in `internal/cli/mcp_tools.go`" (1.0b.1 AC #4 — NO line range). The 1.0b.1 anchor for `normalizeSearchTypes` is missing the `file:line` range that 1.0b.2 includes for `normalizeLimit`. A QA agent verifying byte-for-byte equivalence has no precise anchor for the `normalizeSearchTypes` source body. Fix: append the line range to 1.0b.1 AC #4 (e.g. `internal/cli/mcp_tools.go:<NNN>-<MMM>`) and apply the same anchor to 1.0b.2 AC #2/#3/#4 and 1.0b.3 AC #1/#2 — all of which currently cite the file without lines. Hylla can resolve these lines via `hylla_node_full` `definition_*` plus the file body during planner revision.
- **C.2 — coverage threshold drift between 1.0 and 1.0b** — CONFIRMED (medium severity). Sub-drop 1.0 droplet 1.0.1 AC stated "coverage at or above 90%" (`DROP_1.0_SERVICE_SCOPE/PLAN.md:45`). Sub-drop 1.0b droplet 1.0b.1 AC #6 states "coverage ≥ 70%". Both comply with project hard floor (70%), but the precedent set by 1.0 was 90%. The functions in 1.0b are equally trivial (pure leaves: `NormalizeLimit`, `ContainsString`, `DedupeStringList`, etc.) — 90% is achievable. Fix: align AC text to "≥ 90%" or document explicitly why 1.0b accepts a lower bar than its sibling. Cross-sibling-PLAN consistency matters for the parent DROP_1 closeout pass.
- **C.3 — test naming convention not enforced** — CONFIRMED (low severity). `CLAUDE.md` § Go Development Rules / Tests states "Naming: `TestFunc_State_Expected`". Sub-drop 1.0 implemented this (`TestStringField_Variants_ReturnsExpected` in `internal/service/scope/field_test.go:16`). Sub-drop 1.0b PLAN.md AC bullets describe what tests must cover but NEVER name the convention — AC #5 of 1.0b.1, AC #5 of 1.0b.2, AC #3 of 1.0b.3 all use generic phrasing like "table-driven tests cover: ...". Fix: add one bullet per droplet referencing `TestFunc_State_Expected` convention so the builder doesn't drift to ad-hoc `TestX_Y` names.

### Axis D — Cut-B vs Cut-A attack

- **D.1 — Cut-B rationale soundness** — REFUTED. Within 1.0b's symbol scope, `normalizeLimit` is the SOLE symbol from `mcp_queries.go`; the DQL filter primitives (also in `mcp_queries.go`) belong to sub-drop 1.0 (already closed). Cut A inside 1.0b would indeed produce a solo droplet for `normalizeLimit` — N.2's "artificially tiny" framing is accurate. Cut B is the correct choice.
- **D.2 — 1.0b.1 size attack** — REFUTED. 1.0b.1 bundles `SearchSource` type + 2 constants + `NormalizeSearchTypes` because `NormalizeSearchTypes`'s body switches on `string(searchSourceKeyword)` and `string(searchSourceVector)` (confirmed via Hylla `normalizeSearchTypes.content`). Splitting into 1.0b.1a (type + constants) and 1.0b.1b (function) would add one extra `blocked_by` row without removing any coupling — the package compiles together regardless. Single droplet is correct.

### Axis E — pure-additive attack

- **E.1 — N.7 invariant (no `internal/cli` writes)** — REFUTED. Walked each droplet's `Paths:` list — every entry is under `internal/service/normalize/`. Zero `internal/cli/*.go` write entries.
- **E.2 — test file conflict with `tui_adapter_test.go`** — REFUTED. 1.0b.3 adds NEW tests in `internal/service/normalize/graph_refs_test.go`. The existing `TestDedupeStringList` and `TestNormalizedGraphRefs` in `internal/cli/tui_adapter_test.go` are listed as **reference test shapes** (PLAN line 70), not renamed or deleted. `internal/cli/tui_adapter_test.go` appears in the N.7 read-only list (line 156). Pure-additive invariant preserved.

### Axis F — YAGNI attack

- **F.1 — over-export of `DedupeStringList`** — REFUTED. Hylla shows 10 production callers of `dedupeStringList` across `internal/cli/{mcp.go, mcp_runtime_sync.go, tui_adapter.go}`. Only 1 of the 10 is `normalizedGraphRefs`; the other 9 call `dedupeStringList` directly. After Phase 2 rewires call sites to `normalize.DedupeStringList`, exporting (Pascal-case) is the only working option. Lowercase `dedupeStringList` would be unreachable from `internal/cli` callers.
- **F.2 — helper / abstraction creep** — REFUTED. Each AC describes a direct-port function with no constructor, no options struct, no wrapper type. No abstraction added.

### Axis G — mage discipline attack

- **G.1 — verification target** — REFUTED. N.6 cites `mage checkPkg internal/service/normalize`. All 3 droplet AC #6 / #4 lines cite the same target. No `go test`, `mage install`, or `mage integration` references in PLAN.md.

### Axis H — Hylla Feedback substantiveness

- **H.1 — Hylla Feedback substantiveness** — REFUTED. Both entries (keyword-search ranking on function-definition vs call-site; `visibility_mode` no-result hint) are concrete rebuild-MCP friction surfaces that a future Hylla rebuild can fix. They match the memory `feedback_hylla_feedback_rebuild_only.md` standard.

## Conclusion

**Verdict: fail (3 mitigatable counterexamples — all low/medium severity, no architectural defects).**

The cascade-tree shape is correct: 3-droplet Cut-B decomposition, complete same-package `blocked_by` chain, pure-additive write footprint, no cross-sub-drop residuals, N.7.j L2-walk verified against the live tree, mage discipline compliant, Hylla Feedback substantive. The L1 propagation-orphan failure mode that broke sub-drop 1.0's first 4 rounds is NOT present here — the L2 sub-planner did the closed transitive walk correctly.

The 3 CONFIRMED counterexamples are all surface-level AC tightening that can be fixed in one planner re-spawn:

1. **C.1 (low)** — add `file:line` source anchors to all "byte-for-byte semantic port" AC bullets that currently cite a file without lines (1.0b.1 AC #4; 1.0b.2 AC #2/#3/#4; 1.0b.3 AC #1/#2).
2. **C.2 (medium)** — align coverage threshold with sub-drop 1.0's "≥ 90%" precedent, or add a one-line rationale for accepting "≥ 70%" instead.
3. **C.3 (low)** — add `TestFunc_State_Expected` naming convention enforcement to each droplet's AC.

None of these block forward motion on the cascade tree shape; all are AC-text edits.

## Unknowns (routed)

- **U.1** — Parent PLAN.md line 23 / round-4 E1 narrative says "4 OTHER non-const callers" but lists 5 items in the parenthetical. The 1.0b PLAN.md inherits this count. Hylla confirms 5 non-const callers. The scope decision (port `SearchSource` to `normalize`) is unaffected, but the parent PLAN.md text should be reconciled in the parent's next QA pass — not this sub-drop's responsibility. Route to orchestrator for parent-level note.
- **U.2** — Parent PLAN.md line 92 claims `dedupeStringList` has "11 production callers"; Hylla shows 10 production + 1 test = 11 total but only 10 production. Off-by-one in narrative; no impact on 1.0b's port scope (every caller still rewires in 1.9). Route to orchestrator for parent-level note.
- **U.3** — Parent PLAN.md line 96 says `searchSourceVector` is "read by `normalizeSearchTypes` AND `mcpServer.handleSearch` AND `mcpServer.handleVectorSearch`"; Hylla shows the actual production callers are `normalizeSearchTypes`, `mcpServer.handleSearch`, `mcpServer.executeVectorSearch`, `tuiService.SearchGraph`. `handleVectorSearch` is replaced by `executeVectorSearch` and `SearchGraph` is missing. Scope decision unaffected; rewire is 1.9's job either way. Route to orchestrator for parent-level note.

## Hylla Feedback

- **Miss (keyword content search for caller-site verification).** Keyword search for `defaultHistoryArtifactLimit normalizeLimit` against `fields=["content"]` ranked `mcp_tools.go` handlers above `internal/cli/history.go`'s `parseHistoryArtifactsArgs` (the function literally containing both tokens). Worked via: `hylla_node_full(node_id=".../parseHistoryArtifactsArgs", traversal_scope=artifact)` which returned the function body and confirmed the `normalizeLimit(options.Limit, defaultHistoryArtifactLimit, maxHistoryRunLimit)` call. Suggestion: keyword content search should rank a node whose `content` literally contains both query tokens above nodes that merely reference one token via call edges. The current ranking optimizes for `tail_symbol` prominence over content-substring co-occurrence.
- **Ergonomic note (visibility filtering on negative results).** Confirmed again this turn: when a keyword query returns zero results, Hylla provides no indication whether the filter was `visibility_mode=public_only` (default) or `include_private`. A "filtered by visibility" hint on empty results would prevent retry loops — this matches the sub-drop 1.0 plan-QA feedback and the 1.0b planner's own feedback entry.
