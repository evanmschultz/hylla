# PLAN_QA_PROOF_R2 — DROP_1.0b service/normalize

**Phase:** 2 — Plan QA (proof side).
**Round:** 2 (round-1 verdict PASS-with-nits routed F1/F2; round-1 falsification routed C.1/C.2/C.3; planner re-spawn applied all 5 findings).
**Sub-drop:** 1.0b service/normalize.
**Plan under review:** `./PLAN.md`.
**Round-1 artifacts (read-only audit context):** `./PLAN_QA_PROOF.md`, `./PLAN_QA_FALSIFICATION.md`.
**Verdict:** **pass** (all 5 round-1 findings closed correctly; no new defects introduced).

## Verdict summary

The planner re-spawn cleanly applied all 5 round-1 findings (F1, F2, C.1, C.2, C.3). Each AC bullet that previously cited a source file without a line range now carries a verified `file:line` anchor; the coverage threshold is aligned with sub-drop 1.0's 90% precedent across all three droplets; every droplet now enforces the `TestFunc_State_Expected` naming convention with an explicit AC bullet; the two prose accuracy nits (caller counts) are corrected. The cascade-tree integrity invariants (`_BLOCKERS.toml` ↔ `PLAN.md` alignment, AC numbering coherence, pure-additive `Paths:` footprint) survived the AC edits without drift.

Phase 4 (builder spawns) can proceed once the round-2 falsification twin's verdict lands.

## Round-1 finding closure verification

### F1 — `DedupeStringList` caller-count phrasing — CLOSED

- **Round-1 claim:** "11 production callers" should be "10 production callers + 1 test caller".
- **Round-2 PLAN.md line 22:** `\`DedupeStringList\` (10 production + 1 test caller across MCP runtime + TUI adapter).`
- **Hylla re-verify:** `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/cli/dedupeStringList", visibility_mode=include_private)` this turn returned 11 callers. Enumerated: 10 with `is_test=false` (`Runner.runMCP`, `discoverSessionGraphRefs`, `ensureToolCallGraphRef`, `executeMCPToolCallAcrossGraphs`, `normalizedGraphRefs`, `tuiService.MCPChatCompletion`, `tuiService.attachRuntimeMCPInstances`, `tuiService.canonicalMCPGraphRefs`, `tuiService.syncMCPRuntimeRegistry`, `upsertMCPRuntimeRegistryEntry`) and 1 with `is_test=true` (`TestDedupeStringList`). **Match: 10 production + 1 test.**

### F2 — `searchSource` "4 OTHER non-const callers" undercount — CLOSED

- **Round-1 claim:** "4 OTHER" should be "5 OTHER".
- **Round-2 PLAN.md line 23:** `Required because \`NormalizeSearchTypes\` switches on the constants and 5 OTHER non-const callers in \`mcp_search.go\` use \`searchSource\` as a field/return type.`
- **Hylla re-verify:** `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/cli/searchSource", visibility_mode=include_private)` this turn returned 7 callers. 2 are constants (`searchSourceKeyword`, `searchSourceVector`); 5 are non-const (`buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`, `searchExecution`, `searchHit`). **Match: 5 OTHER non-const.**

### C.1 — `file:line` anchors on byte-port AC bullets — CLOSED

All 6 byte-port AC bullets now carry verified `file:line` anchors. Spot-checked all 6 (read each cited range to confirm the function body is at that location):

| Droplet | AC | Symbol | Anchor in PLAN.md | Read-verified body location | Match |
|---|---|---|---|---|---|
| 1.0b.1 | #4 (line 41) | `NormalizeSearchTypes` | `internal/cli/mcp_tools.go:1625-1659` | line 1625 = godoc, 1626-1659 = function | yes |
| 1.0b.2 | #1 (line 58) | `NormalizeLimit` | `internal/cli/mcp_queries.go:261-273` | line 260 = godoc, 261-273 = function | yes (range covers function body; godoc on line above) |
| 1.0b.2 | #2 (line 59) | `NormalizeNodeType` | `internal/cli/mcp_tools.go:1577-1584` | line 1577 = godoc, 1578-1584 = function | yes |
| 1.0b.2 | #3 (line 60) | `NormalizeEmbeddingField` | `internal/cli/mcp_tools.go:1661-1670` | line 1661 = godoc, 1662-1670 = function | yes |
| 1.0b.2 | #4 (line 61) | `ContainsString` | `internal/cli/mcp_tools.go:1813-1821` | line 1813 = godoc, 1814-1821 = function | yes |
| 1.0b.3 | #1 (line 76) | `DedupeStringList` | `internal/cli/tui_adapter.go:3724-3740` | line 3724 = godoc, 3725-3740 = function | yes |
| 1.0b.3 | #2 (line 77) | `NormalizedGraphRefs` | `internal/cli/tui_adapter.go:3711-3722` | line 3711 = godoc, 3712-3722 = function | yes |

The anchors include the godoc line as the range start, which is the Go-conventional way to point at "this declaration with its documentation". A builder verifying byte-for-byte semantic port now has unambiguous source-of-truth coordinates for every port. **C.1 CLOSED.**

### C.2 — Coverage threshold ≥90% to match sub-drop 1.0 — CLOSED

All three droplets now cite `coverage ≥ 90%` instead of `≥ 70%`:

- 1.0b.1 AC #7 (line 44): `mage checkPkg internal/service/normalize passes (build + vet + test + coverage ≥ 90%).`
- 1.0b.2 AC #7 (line 64): `mage checkPkg internal/service/normalize passes green (covers all files including 1.0b.1 artifacts; coverage ≥ 90%).`
- 1.0b.3 AC #5 (line 80): `mage checkPkg internal/service/normalize passes green (all three droplets' files covered; coverage ≥ 90%).`

Aligned with sub-drop 1.0's `DROP_1.0_SERVICE_SCOPE/PLAN.md:45` precedent. **C.2 CLOSED.**

### C.3 — `TestFunc_State_Expected` naming convention — CLOSED

Each droplet now carries an explicit AC bullet enforcing the convention with a concrete example:

- 1.0b.1 AC #6 (line 43): `Test names follow TestFunc_State_Expected / TestFunc_Variants_ReturnsExpected per CLAUDE.md § Tests + sub-drop 1.0 precedent (e.g. TestNormalizeSearchTypes_Variants_ReturnsExpected).`
- 1.0b.2 AC #6 (line 63): `Test names follow TestFunc_State_Expected / TestFunc_Variants_ReturnsExpected per CLAUDE.md § Tests + sub-drop 1.0 precedent (e.g. TestNormalizeLimit_Variants_ReturnsExpected, TestContainsString_Variants_ReturnsExpected).`
- 1.0b.3 AC #4 (line 79): `Test names follow TestFunc_State_Expected / TestFunc_Variants_ReturnsExpected per CLAUDE.md § Tests + sub-drop 1.0 precedent (e.g. TestDedupeStringList_Variants_ReturnsExpected, TestNormalizedGraphRefs_Variants_ReturnsExpected).`

Each bullet cites the canonical rule source (`CLAUDE.md § Tests`) and the sibling-precedent rationale (sub-drop 1.0). Builders cannot drift to ad-hoc `TestX_Y` names without violating an AC. **C.3 CLOSED.**

## Cascade-tree integrity (post-edit)

### `_BLOCKERS.toml` ↔ PLAN.md alignment — preserved

`_BLOCKERS.toml` is identical to round 1 (read this turn, byte-compared mentally against round-1 PLAN_QA_PROOF.md V5 table). Chain: 1.0b.2 ← 1.0b.1, 1.0b.3 ← 1.0b.2. PLAN.md `Blocked by:` bullets at lines 36, 56, 74 match exactly. No droplet snuck in. No drift.

### AC numbering integrity — preserved

Round-2 added one AC bullet per droplet (the C.3 naming convention). Round-1 numbering vs round-2:

| Droplet | Round-1 AC count | Round-2 AC count | New bullet position |
|---|---|---|---|
| 1.0b.1 | 6 | 7 | #6 (naming convention); old #6 (`mage checkPkg`) shifted to #7 |
| 1.0b.2 | 6 | 7 | #6 (naming convention); old #6 (`mage checkPkg`) shifted to #7 |
| 1.0b.3 | 5 | 6 | #4 (naming convention); old #4-5 shifted to #5-6 |

Scanned the Notes section (N.1 through N.7, PLAN.md lines 84-161) for any positional AC reference (`AC #N`, `bullet N`, etc.). **None found.** The Notes reference AC contents by symbol/concept ("the function switches on the constants of the type"), never by ordinal index. The round-1 falsification file does reference round-1 AC ordinals (e.g. "1.0b.1 AC #4"), but that file is read-only audit context and intentionally captures the pre-edit indexing. **No orphan references introduced.**

### Pure-additive `Paths:` invariant — preserved

Re-scanned every `Paths:` line in PLAN.md:

- 1.0b.1 (lines 32-34): `internal/service/normalize/normalize.go`, `normalize_test.go`. New.
- 1.0b.2 (lines 50-54): `internal/service/normalize/limit.go`, `limit_test.go`, `normalizers.go`, `normalizers_test.go`. New.
- 1.0b.3 (lines 70-72): `internal/service/normalize/graph_refs.go`, `graph_refs_test.go`. New.

No `internal/cli/*.go` write target. N.7 (lines 151-162) still enumerates the 8 read-only `internal/cli/*.go` files (`mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `tui_adapter.go`, `tui_adapter_test.go`, `history.go`, `mcp.go`, `mcp_runtime_sync.go`). **Pure-additive invariant intact.**

## Unchanged-from-round-1 spot-checks

### Symbol enumeration accuracy (10 seed symbols)

Re-verified via `hylla_node_full` this turn for `dedupeStringList` (10 prod + 1 test callers; `file_path: "internal/cli/tui_adapter.go"`) and `searchSource` (7 callers including 2 const + 5 non-const; `file_path: "internal/cli/mcp_search.go"`). Both match round-1 V1/V2 findings. The other 8 seed symbols were not re-queried this turn (no round-2 edits touched their citations), but round-1 PROOF V1/V2 verified them and the round-2 edits did not invalidate those verifications.

### Cross-sub-drop residual absence

No round-2 edit touched N.4 (lines 110-123) or the cross-sub-drop section. Round-1 V4 ("all callers in `internal/cli`") and round-1 falsification axis B.1/B.2 both confirmed zero residual. Round 2 preserves that conclusion.

## Verifications performed this turn

| Verification | Tool call | Result |
|---|---|---|
| F1 closure | `hylla_node_full(dedupeStringList, include_private)` + Read PLAN.md line 22 | 10 prod + 1 test confirmed; PLAN text matches |
| F2 closure | `hylla_node_full(searchSource, include_private)` + Read PLAN.md line 23 | 5 non-const + 2 const confirmed; PLAN text matches |
| C.1 anchor 1.0b.1 #4 | Read `internal/cli/mcp_tools.go:1620-1670` | `normalizeSearchTypes` body 1625-1659 matches `mcp_tools.go:1625-1659` |
| C.1 anchor 1.0b.2 #1 | Read `internal/cli/mcp_queries.go:255-280` | `normalizeLimit` body 260-273 matches `mcp_queries.go:261-273` |
| C.1 anchor 1.0b.2 #2 | Read `internal/cli/mcp_tools.go:1575-1590` | `normalizeNodeType` body 1577-1584 matches `mcp_tools.go:1577-1584` |
| C.1 anchor 1.0b.2 #3 | Read `internal/cli/mcp_tools.go:1660-1675` | `normalizeEmbeddingField` body 1661-1670 matches |
| C.1 anchor 1.0b.2 #4 | Read `internal/cli/mcp_tools.go:1808-1828` | `containsString` body 1813-1821 matches |
| C.1 anchor 1.0b.3 #1 | Read `internal/cli/tui_adapter.go:3700-3750` | `dedupeStringList` body 3724-3740 matches |
| C.1 anchor 1.0b.3 #2 | Read `internal/cli/tui_adapter.go:3700-3750` | `normalizedGraphRefs` body 3711-3722 matches |
| C.2 closure | Read PLAN.md lines 44, 64, 80 | All three cite `≥ 90%` |
| C.3 closure | Read PLAN.md lines 43, 63, 79 | All three cite convention with example |
| Blocker drift | Read `_BLOCKERS.toml` | Identical to round 1; no new droplet, same chain |
| AC ordinal orphan | Read PLAN.md Notes (lines 84-161) | Zero positional AC references in Notes |
| Pure-additive | Read PLAN.md Paths: lines | All `internal/service/normalize/**`; no `internal/cli` writes |

## Hylla Feedback

- **`hylla_node_full` line-range schema gap (rebuild-MCP friction, re-confirmed).** The planner's own round-2 feedback (PLAN.md line 170) notes the same friction: `hylla_node_full` responses do not expose `start_line` / `end_line` fields. Verifying the C.1 anchors this turn required 6 sequential `Read` calls into 3 source files at targeted offsets to confirm each function declaration is at the cited range. The rebuild MCP should expose `start_line` / `end_line` on every `hylla_node_full` response so reviewers can validate `file:line` anchors with a single tool call per symbol instead of one Read per spot-check. This is the same gap the planner hit during round-2 authoring — confirms the friction is real on both produce-side (planner) and consume-side (QA).
- **`is_test` filter for caller-count summaries (rebuild-MCP friction, re-confirmed from round 1).** Round-1 PROOF flagged the absence of `callers_prod_count` / `callers_test_count`; round-2 F1 verification required manually enumerating all 11 callers to confirm the 10+1 split. A summary count on the response shape would let reviewers verify "10 production + 1 test" claims in O(1) rather than O(callers). Re-affirming for the rebuild MCP backlog.
