# PLAN_QA_FALSIFICATION — sub-drop 1.0b service/normalize — Round 2

**Working dir:** `/Users/evanschultz/Documents/Code/hylla/hylla/main`
**Sub-drop:** `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0b_SERVICE_NORMALIZE/`
**Plan under attack:** `./PLAN.md` (round-2 edits applied in place)
**Round:** 2
**Verdict:** **pass — all 5 round-1 findings closed; no new defects introduced**

## Premises

- Round 1 produced verdict `fail` with 5 findings: F1 (DedupeStringList caller count narrative), F2 (searchSource non-const caller count), C.1 (file:line anchors missing on byte-for-byte port AC bullets), C.2 (coverage threshold drift vs sub-drop 1.0's 90% precedent), C.3 (test-naming convention not enforced).
- Round-2 planner re-spawn applied all 5 fixes to PLAN.md in place.
- Round 2's mandate: verify every round-1 finding is closed AND hunt new defects introduced by the round-2 edits (AC renumbering drift, internal contradictions, coverage over-promise, `_BLOCKERS.toml` drift, etc.).
- Per N.7.j L2-walk-obligation, sub-planner re-walked closed transitive graph against the live tree.
- Per memory `feedback_hylla_feedback_rebuild_only.md`, `## Hylla Feedback` entries must surface current-MCP friction the rebuild must correct.

## Evidence (this turn)

- `Read` of `internal/cli/mcp_tools.go:1620-1680` — confirmed `normalizeSearchTypes` at lines 1625-1659 (matches anchor in 1.0b.1 AC #4); `normalizeEmbeddingField` at 1661-1670 (matches 1.0b.2 AC #3).
- `Read` of `internal/cli/mcp_tools.go:1570-1594` — confirmed `normalizeNodeType` at lines 1577-1584 (matches 1.0b.2 AC #2).
- `Read` of `internal/cli/mcp_tools.go:1808-1827` — confirmed `containsString` at lines 1813-1821 (matches 1.0b.2 AC #4).
- `Read` of `internal/cli/tui_adapter.go:3705-3749` — confirmed `normalizedGraphRefs` at lines 3711-3722 (matches 1.0b.3 AC #2); `dedupeStringList` at lines 3724-3740 (matches 1.0b.3 AC #1).
- `Read` of `internal/cli/mcp_queries.go:255-279` — confirmed `normalizeLimit` body at lines 261-273 with godoc at line 260 (matches 1.0b.2 AC #1 anchor `261-273`).
- `hylla_node_full` on `dedupeStringList` — 11 callers total (1 test `TestDedupeStringList` + 10 production: `Runner.runMCP` in `mcp.go`; `discoverSessionGraphRefs`, `ensureToolCallGraphRef`, `executeMCPToolCallAcrossGraphs`, `normalizedGraphRefs`, `tuiService.MCPChatCompletion`, `tuiService.attachRuntimeMCPInstances`, `tuiService.canonicalMCPGraphRefs` in `tui_adapter.go`; `tuiService.syncMCPRuntimeRegistry`, `upsertMCPRuntimeRegistryEntry` in `mcp_runtime_sync.go`). PLAN.md line 22 narrative "10 production + 1 test caller" matches Hylla exactly.
- `hylla_node_full` on `searchSource` — 7 callers (5 non-const: `buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`, `searchExecution`, `searchHit` + 2 const-defining: `searchSourceKeyword`, `searchSourceVector`). PLAN.md line 23 narrative "5 OTHER non-const callers" matches Hylla exactly.

## Trace or cases — round-2 re-attacks

### Section A — Re-attack round-1 closed findings

- **A.1 (F1 — DedupeStringList caller count narrative)** — REFUTED. PLAN.md line 22 now states `DedupeStringList (10 production + 1 test caller across MCP runtime + TUI adapter)`. Hylla `hylla_node_full` returns exactly 11 callers (1 test + 10 production). The 10 production callers split 1 in `mcp.go` + 7 in `tui_adapter.go` + 2 in `mcp_runtime_sync.go` — matches narrative scope of "MCP runtime + TUI adapter". Closure verified.
- **A.2 (F2 — searchSource non-const count)** — REFUTED. PLAN.md line 23 now states `5 OTHER non-const callers in mcp_search.go use searchSource as a field/return type`. Hylla `hylla_node_full` on `searchSource` returns exactly 5 non-const callers (`buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`, `searchExecution` struct, `searchHit` struct). All 5 live in `mcp_search.go`. Closure verified.
- **A.3 (C.1 — file:line anchors)** — REFUTED. Read of source files at every cited range:
  - 1.0b.1 AC #4: `mcp_tools.go:1625-1659` for `normalizeSearchTypes` — confirmed (function `normalizeSearchTypes` body spans exactly 1625-1659).
  - 1.0b.2 AC #1: `mcp_queries.go:261-273` for `normalizeLimit` — confirmed (function body 261-273).
  - 1.0b.2 AC #2: `mcp_tools.go:1577-1584` for `normalizeNodeType` — confirmed.
  - 1.0b.2 AC #3: `mcp_tools.go:1661-1670` for `normalizeEmbeddingField` — confirmed.
  - 1.0b.2 AC #4: `mcp_tools.go:1813-1821` for `containsString` — confirmed.
  - 1.0b.3 AC #1: `tui_adapter.go:3724-3740` for `dedupeStringList` — confirmed (includes godoc line 3724 + body).
  - 1.0b.3 AC #2: `tui_adapter.go:3711-3722` for `normalizedGraphRefs` — confirmed.
  All 7 anchors verified accurate by direct `Read`. Closure verified.
- **A.4 (C.2 — coverage ≥90% bump)** — REFUTED. PLAN.md lines 44 (1.0b.1 AC #7), 64 (1.0b.2 AC #7), 80 (1.0b.3 AC #5) all state `coverage ≥ 90%`. No remaining `≥ 70%` strings in any droplet's verification AC. Closure verified.
- **A.5 (C.3 — TestFunc_State_Expected naming)** — REFUTED. PLAN.md lines 43, 63, 79 each carry an explicit AC bullet stating `Test names follow TestFunc_State_Expected / TestFunc_Variants_ReturnsExpected per CLAUDE.md § Tests + sub-drop 1.0 precedent` with concrete examples per droplet (`TestNormalizeSearchTypes_Variants_ReturnsExpected`, `TestNormalizeLimit_Variants_ReturnsExpected` + `TestContainsString_Variants_ReturnsExpected`, `TestDedupeStringList_Variants_ReturnsExpected` + `TestNormalizedGraphRefs_Variants_ReturnsExpected`). Convention syntax cited correctly as `TestFunc_State_Expected`, not the inverted `TestState_Func_Expected`. Closure verified.

### Section B — New-defect attacks (round-2 edits could have introduced regressions)

- **B.1 — AC renumbering breakage / stale cross-references** — REFUTED. Round 2 added new AC bullets (#6 for test naming, bumped #6→#7 for coverage). Walked PLAN.md sections N.1-N.7 and Hylla Feedback: zero `AC #N` cross-references appear in any Notes section, Source-of-truth footnote, or N.3-N.7 prose. The footnotes reference functions / files by name only. No renumbering drift to fix.
- **B.2 — Coverage ≥90% over-promise on `NormalizeLimit`** — REFUTED. `normalizeLimit` source body (verified via Read at `mcp_queries.go:261-273`) has exactly 3 reachable branches: (a) value≤0 + defaultValue≤0 → first error; (b) value>max → second error; (c) valid value → success. All 3 branches trivially exercisable from table-driven tests. The AC #5 bullet for 1.0b.2 already enumerates "zero value, negative value, valid value, above-cap" cases — covers every branch. 100% coverage achievable; 90% threshold is conservative. No over-promise.
- **B.3 — AC internal contradiction (byte-for-byte port vs table-driven tests)** — REFUTED. Round 2's "byte-for-byte semantic port" wording applies to production function bodies (AC #4 of 1.0b.1, AC #1-#4 of 1.0b.2, AC #1-#2 of 1.0b.3). The "table-driven tests" wording (AC #5 of 1.0b.1, AC #5 of 1.0b.2, AC #3 of 1.0b.3) applies to NEW tests in the `internal/service/normalize/` package — these tests do not exist in `internal/cli/*.go` source files. There is no original test structure to preserve byte-for-byte (the existing `TestDedupeStringList` / `TestNormalizedGraphRefs` in `tui_adapter_test.go` are listed as "reference test shapes" only, per PLAN.md line 72). The two AC families address production source vs new tests respectively — no conflict.
- **B.4 — AC #1 of 1.0b.1 explanatory parenthetical accuracy** — REFUTED. AC #4 of 1.0b.1 says `switches on string(SearchSourceKeyword) and string(SearchSourceVector) — the constant usage pattern must match`. Read of `mcp_tools.go:1625-1659` confirms the function body uses `string(searchSourceKeyword)` and `string(searchSourceVector)` in the switch case (lines 1630, 1633, 1645). The Pascal-case rename guidance in N.3 maps the constant names correctly. Parenthetical is accurate.
- **B.5 — `_BLOCKERS.toml` drift** — REFUTED. Read of `_BLOCKERS.toml` shows 2 `[[blockers]]` rows (1.0b.2←1.0b.1; 1.0b.3←1.0b.2) with reasons matching PLAN.md `Blocked by:` bullets verbatim. Round 2 did not touch this file, and PLAN.md's blocker chain is unchanged. No drift.
- **B.6 — Anchor edge case (godoc-inclusive vs body-only line ranges)** — REFUTED. Two anchors include the godoc line (`tui_adapter.go:3711-3722` and `tui_adapter.go:3724-3740` start at the godoc comment line, not the `func` keyword); five anchors start at the `func` keyword (`mcp_tools.go:1625-1659`, `mcp_queries.go:261-273` start with the function body, godoc immediately above). The variance is harmless: every cited range contains the named function declaration and body, which is what "byte-for-byte semantic port" needs to identify. A builder reading any of these ranges sees the function clearly.
- **B.7 — 1.0b.3 AC #6 ("no `internal/cli` imports")** — REFUTED. Both `dedupeStringList` and `normalizedGraphRefs` bodies (verified at `tui_adapter.go:3711-3740`) reference only `strings.TrimSpace` (stdlib). Per Hylla `hylla_node_full` on `dedupeStringList`: `dependency_relations_stdlib: {"strings":["calls"]}`, no third-party or `internal/cli` deps. The "no `internal/cli` imports" AC is satisfiable.

### Section C — Unchanged-axis spot-checks (light pass — round 1 covered heavy testing)

- **C.1 — N.7.j L2-walk integrity** — REFUTED. Re-queried Hylla for `dedupeStringList` and `searchSource`; caller lists match what round 1 reported. No drift in the closed transitive call graph since round 1. The `internal/service/scope/` package (sub-drop 1.0, closed) remains free of 1.0b symbol references (per round-1 evidence, not re-verified this turn — light pass).
- **C.2 — Pure-additive invariant (N.7 read-only list)** — REFUTED. PLAN.md N.7 (lines 155-162) still lists 8 `internal/cli/*.go` files as read-only. Every droplet's `Paths:` list (lines 32-34, 50-54, 71-72) cites only `internal/service/normalize/*.go` entries. Pure-additive invariant preserved.

### Section D — Hylla Feedback substantiveness

- **D.1 — Round-2 Hylla Feedback entry on `start_line`/`end_line`** — REFUTED. PLAN.md line 170 surfaces: `hylla_node_full(detail_mode=summary)` response lacks `start_line` / `end_line` fields, forcing planners to scan source files with sequential `Read` calls to add `file:line` anchors. This is concrete rebuild-MCP friction: names the missing schema fields, ties to a reproducible user workflow (anchor-adding during plan revision), suggests a specific fix (expose `start_line` / `end_line` in `hylla_node_full` response). Passes the `feedback_hylla_feedback_rebuild_only.md` substantiveness bar — this is exactly the kind of MCP ergonomic gap a rebuild should fix.

## Conclusion

**Verdict: pass.**

All 5 round-1 findings are cleanly closed in the round-2 PLAN.md:

1. **F1** (DedupeStringList caller count narrative): now reads "10 production + 1 test caller" — matches Hylla exactly.
2. **F2** (searchSource non-const count): now reads "5 OTHER non-const callers" — matches Hylla exactly.
3. **C.1** (file:line anchors): all 7 byte-for-byte port AC bullets now carry verified line ranges. Read of each cited range confirms the named function declaration is present.
4. **C.2** (coverage ≥90%): all 3 droplets bumped from `≥ 70%` to `≥ 90%`, aligning with sub-drop 1.0's precedent.
5. **C.3** (`TestFunc_State_Expected`): all 3 droplets carry an explicit AC bullet enforcing the convention with concrete naming examples.

No new defects introduced. AC renumbering did not break any cross-references (none existed in Notes prose). The ≥90% coverage threshold is achievable on every function in scope. AC internal logic is consistent (production "byte-for-byte port" vs new "table-driven tests" address different concerns). `_BLOCKERS.toml` remains aligned with PLAN.md. Pure-additive invariant intact. Hylla Feedback substantive.

The cascade-tree shape is correct: 3-droplet Cut-B decomposition, complete same-package `blocked_by` chain, pure-additive write footprint, no cross-sub-drop residuals, N.7.j L2-walk verified, mage discipline compliant.

Plan is ready for Phase 4 (build) dispatch.

## Unknowns (routed)

- **U.1 — Round-1 parent-PLAN unknowns still unrouted.** Round 1 routed U.1/U.2/U.3 to orchestrator about parent PLAN.md narrative drift (line 23 "4 vs 5" off-by-one, line 92 "11 vs 10 production" drift, line 96 stale `handleVectorSearch` reference). These are parent-DROP_1 concerns, not 1.0b plan concerns, and remain orchestrator-owned. Re-route reminder: orchestrator should fold these into the next parent-DROP_1 plan-QA pass or close them out as minor narrative drift the cascade has moved past.
- **U.2 — Build-time coverage realism.** ≥90% is achievable on every function in scope per branch analysis, but the actual figure will only be known after `mage checkPkg internal/service/normalize` runs in Phase 5. If a function unexpectedly falls below 90% (e.g. an unreachable error path discovered during implementation), the builder-QA round should flag it, not retroactively pass at 70%. Route via the Phase 5 build-QA falsification dispatch.

## Hylla Feedback

- **Miss (round 2 — content-search for AC verification).** Searched for AC bullet verification by reading source files directly (sequential `Read` at targeted offsets). `hylla_search_keyword` was not useful for "does file X at lines Y-Z contain function F" — Hylla can confirm symbol→file mapping via `hylla_node_full` but not line ranges. Worked via: `Read` with explicit offset/limit per anchor candidate. Suggestion: same as 1.0b PLAN's round-2 Hylla Feedback entry (line 170) — expose `start_line` / `end_line` on `hylla_node_full` so plan-QA can verify anchors without source-file scans. This is a rebuild-MCP schema gap.
- **Ergonomic note (anchor verification roundtrip).** Verifying 7 file:line anchors required 7 separate `Read` calls (one per cited range). A future Hylla rebuild could expose a `hylla_resolve_anchors([{node_id, file_line_range}, ...])` batch tool that returns a pass/fail bitset for each anchor against the live tree, letting plan-QA validate all anchors in one call. The current sequential-Read pattern is workable but not scalable — sub-drops with 20+ anchors would amplify the round-trip cost.
