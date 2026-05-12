# PLAN_QA_PROOF — DROP_1.0b service/normalize

**Phase:** 2 — Plan QA (proof side).
**Round:** 1.
**Sub-drop:** 1.0b service/normalize (parallel peer of sub-drop 1.0).
**Plan under review:** `./PLAN.md`.
**Parent PLAN.md:** `../PLAN.md` (sub-drop 1.0b row at lines 81-101).
**Verdict:** **pass** (with two minor accuracy nits — F1 / F2; neither blocks Phase 4).

## Verdict summary

The plan is evidence-backed and coherent. Every one of the 10 seed symbols was located at the file path the planner cites; every dependency edge under the L2-walk obligation (N.4) holds against Hylla's `code.depends_on` graph; the `_BLOCKERS.toml` ↔ `PLAN.md` ledger is in exact alignment; the pure-additive invariant is preserved (every droplet `Paths:` line targets `internal/service/normalize/**` only); the verification target is `mage checkPkg internal/service/normalize` everywhere a verification target is cited (no raw `go test`, no `mage install`); and the names sub-drop 1.1 will import (`SearchSourceKeyword`, `SearchSourceVector`, `ContainsString`) all appear in 1.0b.1 / 1.0b.2 acceptance with the exact case and spelling parent PLAN.md line 107 promised.

Two non-blocking accuracy nits surfaced (F1, F2 below). Both are caller-count drifts in the prose description of the scope; neither affects the build plan, the droplet decomposition, the `blocked_by` graph, or any acceptance bullet that a builder or build-QA agent would check against. Phase 4 can proceed once the falsification twin's verdict lands.

## Findings

### F1 — `DedupeStringList` caller-count phrasing is slightly inaccurate

- **Attack axis:** symbol-caller-count accuracy (spec § "What to verify" item 2).
- **PLAN.md location:** sub-drop `PLAN.md` line 23 — "`DedupeStringList` (11 production callers across MCP runtime + TUI adapter)."
- **Evidence:** Hylla `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/cli/dedupeStringList")` returns 11 callers total. Enumerating them: `Runner.runMCP` (`mcp.go`), `discoverSessionGraphRefs` / `ensureToolCallGraphRef` / `executeMCPToolCallAcrossGraphs` / `normalizedGraphRefs` / `tuiService.MCPChatCompletion` / `tuiService.attachRuntimeMCPInstances` / `tuiService.canonicalMCPGraphRefs` (`tui_adapter.go`), `tuiService.syncMCPRuntimeRegistry` / `upsertMCPRuntimeRegistryEntry` (`mcp_runtime_sync.go`), and `TestDedupeStringList` (`tui_adapter_test.go`, `is_test: true`). That is **10 production callers + 1 test caller** — totaling 11 callers, not "11 production callers". The spawn-prompt's verification axis even phrases it correctly as "10 prod + 1 test".
- **Severity:** minor (prose accuracy only; does not change droplet shape, file footprint, acceptance criteria, or blocker chain).
- **Recommended action:** in Phase 3 planner re-spawn, edit the scope sentence on line 23 to read "`DedupeStringList` (10 production callers + 1 test caller across MCP runtime + TUI adapter)." Alternatively, accept the drift and move on — the count discrepancy is purely descriptive and does not change Phase 4 work.

### F2 — `searchSource` "4 OTHER non-const callers" undercounts by one

- **Attack axis:** symbol-caller-count accuracy (spec § "What to verify" item 2).
- **PLAN.md location:** sub-drop `PLAN.md` line 23 — "Required because `NormalizeSearchTypes` switches on the constants and 4 OTHER non-const callers in `mcp_search.go` use `searchSource` as a field/return type."
- **Evidence:** Hylla `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/cli/searchSource")` returns 7 callers total: 2 are the `searchSourceKeyword` / `searchSourceVector` constants (`code.defines_value_of` direction), and 5 are non-const callers — `buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny` (functions) plus `searchExecution`, `searchHit` (structs with `Source searchSource` fields). The plan says "4 OTHER non-const callers"; Hylla returns 5. Parent PLAN.md line 94 enumerates the names as "`buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`, `searchExecution.Source` field, `searchHit.Source` field" — 5 names but labeled "4 OTHER". Off-by-one between the count and the enumeration.
- **Severity:** minor (the rationale for porting `searchSource` to `normalize` rests on "any non-const caller exists outside 1.0b's scope" — whether it is 4 or 5 does not change the port-it-because-the-constants-need-the-underlying-type conclusion).
- **Recommended action:** in Phase 3 planner re-spawn, edit line 23 to read "5 OTHER non-const callers" — alternatively let the count drift through with the understanding that the count is not load-bearing.

## Verifications performed

Every claim below traces to one or more `hylla_node_full` calls plus targeted `Read` calls against the working tree.

### V1 — 10 seed symbols exist at the cited file:line locations

| Symbol | Hylla file_path | Plan claim | Match |
|---|---|---|---|
| `normalizeLimit` | `internal/cli/mcp_queries.go` (verified body at line 261-273 via `Read`) | `internal/cli/mcp_queries.go:261-273` | yes |
| `normalizeSearchTypes` | `internal/cli/mcp_tools.go` | `internal/cli/mcp_tools.go` | yes |
| `normalizeNodeType` | `internal/cli/mcp_tools.go` | `internal/cli/mcp_tools.go` | yes |
| `normalizeEmbeddingField` | `internal/cli/mcp_tools.go` | `internal/cli/mcp_tools.go` | yes |
| `containsString` | `internal/cli/mcp_tools.go` | `internal/cli/mcp_tools.go` | yes |
| `normalizedGraphRefs` | `internal/cli/tui_adapter.go` | `internal/cli/tui_adapter.go` | yes |
| `dedupeStringList` | `internal/cli/tui_adapter.go` | `internal/cli/tui_adapter.go` | yes |
| `searchSource` (`type searchSource string`) | `internal/cli/mcp_search.go` | `internal/cli/mcp_search.go` | yes |
| `searchSourceKeyword = "keyword"` | `internal/cli/mcp_search.go` | `internal/cli/mcp_search.go` | yes |
| `searchSourceVector = "vector"` | `internal/cli/mcp_search.go` | `internal/cli/mcp_search.go` | yes |

All 10 symbols are private (lowercase identifiers) — queries used the default `visibility_mode` and still resolved because `hylla_node_full(node_id=...)` is an exact-id lookup, not a visibility-filtered search. (Note for future planners: this resolution path bypassed the visibility-filter trap that was noted in the sub-drop `PLAN.md` Hylla Feedback section.)

### V2 — Caller counts (spot-checked 3 of 10 per spec)

- `normalizeLimit` — plan claims **17 callers across MCP handlers + history.go + tuiService**. Hylla returns exactly 17 caller blocks: 9 `mcpServer.handle*` methods in `mcp_tools.go` (`handleFindReferences`, `handleGraphNav`, `handleKeywordSearch`, `handleNodeFull`, `handleRepoList`, `handleRepoOverview`, `handleRunList`, `handleSearch`, `handleVectorSearch`), 2 functions in `history.go` (`parseHistoryArtifactsArgs`, `parseHistoryRunsArgs`), and 6 `tuiService` methods in `tui_adapter.go` (`ArtifactList`, `ArtifactOverview`, `GraphNav`, `NodeFull`, `RefsFind`, `SearchGraph`). 9 + 2 + 6 = 17. **Match.**
- `containsString` — plan claims **4 callers (`mcpServer.executeKeywordSearch`, `mcpServer.handleSearch`, `tuiService.SearchGraph`, plus `TestMCP_BranchScopedIngest_PreservesRepoRef`)**. Hylla returns exactly 4 callers with those names. **Match.**
- `dedupeStringList` — plan claims **11 production callers** (see F1 above). Hylla returns 11 caller blocks, but one is `TestDedupeStringList` (`is_test: true`). So actually 10 production + 1 test. **Mostly matches with phrasing nit captured in F1.**

### V3 — `code.depends_on` accuracy for within-1.0b residual claims

- `normalizeSearchTypes → searchSourceKeyword`, `searchSourceVector`. Hylla `code.depends_on` array on `normalizeSearchTypes` lists both constants by full id. Both constants are in 1.0b.1's port set. **Match.**
- `normalizedGraphRefs → dedupeStringList`. Hylla `code.depends_on` array on `normalizedGraphRefs` lists `dedupeStringList` by full id (the only project dep; `strings.TrimSpace` is the only stdlib dep). Both functions are in 1.0b.3's port set. **Match.**

Both within-1.0b residual edges are absorbed into the sub-drop scope per plan N.4. No within-1.0b residual is left unported.

### V4 — Cross-sub-drop residuals: all callers in `internal/cli`

Sampled 3 caller file paths from the verified Hylla `callers` arrays above:

- `Runner.runMCP` (caller of `dedupeStringList`) — Hylla `file_path: "internal/cli/mcp.go"`. Lives in `internal/cli`. **Match.**
- `parseHistoryArtifactsArgs` (caller of `normalizeLimit`) — Hylla `file_path: "internal/cli/history.go"`. Lives in `internal/cli`. **Match.**
- `tuiService.SearchGraph` (caller of `normalizeSearchTypes`, `normalizeNodeType`, `normalizeEmbeddingField`, `containsString`, `normalizedGraphRefs`) — Hylla `file_path: "internal/cli/tui_adapter.go"`. Lives in `internal/cli`. **Match.**

Plan N.4 claim "All callers of all 10 symbols live in `internal/cli`" — sampling supports it; no caller surfaced from outside `internal/cli`. (Test callers in `mcp_search_test.go`, `mcp_multigraph_integration_test.go`, `tui_adapter_test.go` also live in `internal/cli`.)

### V5 — `_BLOCKERS.toml` ↔ `PLAN.md` alignment

| droplet | `PLAN.md` `Blocked by:` | `_BLOCKERS.toml` `[[blockers]]` | Match |
|---|---|---|---|
| 1.0b.1 | — (leaf) | not present (leaf — correct per WORKFLOW.md) | yes |
| 1.0b.2 | `1.0b.1` (PLAN.md line 55) | `node = "1.0b.2"`, `blocked_by = ["1.0b.1"]` (TOML lines 16-19) | yes |
| 1.0b.3 | `1.0b.2` (PLAN.md line 72) | `node = "1.0b.3"`, `blocked_by = ["1.0b.2"]` (TOML lines 21-24) | yes |

No drift between the two files. Same-package serialization rationale (one Go compile unit) is documented in both files identically (TOML lines 7-13 header comment; PLAN.md N.5 / N.2). No cycle — chain is 1.0b.1 → 1.0b.2 → 1.0b.3, linear.

### V6 — Acceptance criteria are yes/no-verifiable

Spot-checked one acceptance bullet from each droplet:

- 1.0b.1 bullet 4 (line 41): signature-line `func NormalizeSearchTypes(requested []string, query string, queryText string, vector []float32) ([]string, error)` is an exact black-box check; either the function with that signature exists or it does not.
- 1.0b.2 bullet 1 (line 57): `func NormalizeLimit(value int, defaultValue int, max int) (int, error)` plus "byte-for-byte semantic port of `normalizeLimit` at `internal/cli/mcp_queries.go:261-273`" — both signature and body parity are checkable by reading the built file + comparing to the verified source-of-truth at the cited line range (which I confirmed above in V1).
- 1.0b.3 bullet 5 (line 78): "No import of any `internal/cli` package (pure extract — no circular dependency)" — checkable by reading the new file's import block.

All other acceptance bullets follow the same pattern: signature lines, semantic-port claims to specific source-of-truth file/line ranges, coverage-threshold claims (≥ 70% enforced by `mage checkPkg`), and file-existence claims. Every bullet is verifiable.

### V7 — Pure-additive invariant

Every droplet's `Paths:` line targets `internal/service/normalize/**`:

- 1.0b.1 (PLAN.md lines 32-34): `internal/service/normalize/normalize.go` (new), `internal/service/normalize/normalize_test.go` (new).
- 1.0b.2 (PLAN.md lines 49-53): `internal/service/normalize/limit.go` (new), `limit_test.go` (new), `normalizers.go` (new), `normalizers_test.go` (new).
- 1.0b.3 (PLAN.md lines 68-70): `internal/service/normalize/graph_refs.go` (new), `graph_refs_test.go` (new).

No droplet writes to `internal/cli/**`. N.7 (PLAN.md lines 148-161) explicitly enumerates the 8 `internal/cli/*.go` files as read-only for this sub-drop, mirroring the parent's "pure-additive" promise.

### V8 — Mage discipline

Every verification-target reference in PLAN.md cites `mage checkPkg internal/service/normalize` (lines 43, 62, 77 — once per droplet's acceptance + once per N.6 verification section at line 144). No reference to raw `go test`, `go build`, `go vet`, or `mage install`. `mage -l` (run in this turn) confirms `checkPkg` is a real target and `install` is dev-only ("builds the Hylla CLI and copies it into the active Go bin directory"). N.6 also specifies the drop-end gate as `mage check`, matching `WORKFLOW.md` Phase 6.

### V9 — Sub-drop 1.1 import-name match

Parent `PLAN.md` line 107 promises sub-drop 1.1 will import from `internal/service/normalize`: **`SearchSourceKeyword`**, **`SearchSourceVector`**, **`ContainsString`**.

- 1.0b.1 acceptance bullet 3 (line 40): `const SearchSourceKeyword SearchSource = "keyword"` and `const SearchSourceVector SearchSource = "vector"` — names + case match parent expectation. **Match.**
- 1.0b.2 acceptance bullet 4 (line 60): `func ContainsString(values []string, target string) bool` — name + case match parent expectation. **Match.**

All three names sub-drop 1.1 needs are produced by sub-drop 1.0b with the exact spelling and Pascal-case the parent PLAN.md promised. The 1.0b N.3 cross-droplet rename map (line 103) preserves the 1:1 lowercase→Pascal mapping.

## Hylla Feedback

- **Off-by-one in caller-count enumeration vs label** (rebuild-MCP friction): the current MCP's `hylla_node_full` returns a flat `callers` array that mixes production and test callers without a count summary. Reviewers (and planners) must enumerate by hand to decide whether the prose "11 production callers" is accurate or whether one of those 11 is a test. A `callers_prod_count` / `callers_test_count` pair on `hylla_node_full` responses, or a `--exclude-tests` filter, would prevent F1-style phrasing drift at the source. The rebuild should ship this counter or filter as part of the default response shape.
- **`searchSource` "non-const callers" filter gap** (rebuild-MCP friction): when verifying F2, distinguishing "callers that USE the type as a field/return" from "constants that DEFINE values of the type" required reading both the `callers` array and the `code.defines_value_of` reverse edge by hand. A future MCP shape distinction between value-defining usage (constants) and consumer-side usage (functions, struct fields) on type-alias nodes would make plan-level claims like "4 OTHER non-const callers" self-verifying. The rebuild should split the `callers` view by "defines-value-of" vs "uses-type".

(Both observations are substantive ergonomic friction the rebuild MCP should address, not generic "worked fine" gripes.)
