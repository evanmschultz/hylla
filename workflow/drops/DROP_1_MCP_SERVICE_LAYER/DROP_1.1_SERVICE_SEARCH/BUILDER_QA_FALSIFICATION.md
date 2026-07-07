# DROP_1.1 — Builder QA Falsification

Append a `## Droplet N.M — Round K` section per build-QA falsification pass. Every
round stays in tree for audit. See `workflow/drops/WORKFLOW.md` § "Phase 5 —
Build QA (per droplet)" for the contract.

## Droplet 1.1.1 — Round 1

- **Reviewer:** `go-qa-falsification-agent`
- **Verdict:** PASS (no unmitigated counterexamples found)
- **Commit under attack:** `ed02173 feat(search): add dql.go (1.1.1) — DQL builders + mode filters`
- **Files reviewed:**
  - `internal/service/search/dql.go` (311 LOC including blanks/comments; 251 LOC reported by worklog)
  - `internal/service/search/dql_test.go` (643 LOC including blanks/comments; 400 LOC reported by worklog)
  - Source-of-truth: `internal/cli/mcp_queries.go` lines 17, 19-35, 142-189, 201-258, 477-602
  - Dep package: `internal/service/scope/filter.go`
- **Verification rerun:** `mage checkPkg ./internal/service/search` — PASS, 74 tests, 96.1% coverage (independent of builder's run).
- **Pure-additive proof:** `git diff --stat ed02173~1 ed02173 -- internal/cli/` returns empty output.

### Attack axes — outcomes

Every axis enumerated by the orchestrator (A-I) was driven and either REFUTED
(no counterexample) or accepted as documented design. No CONFIRMED
counterexamples.

#### Axis A — Semantic drift per ported function

| # | Function | Source (cli) | Port (dql.go) | Verdict |
|---|---|---|---|---|
| 1 | `KeywordSearchQuery` | 477-512 | 203-238 | REFUTED — fmt.Sprintf format string, clause-order (`repoScope`+`snapshot` OR `latestVersion`; then `modeFilter`; then `queryFilter` wrapped in parens), summary-field branch, and `@filter(JoinFilterClauses(...))` wrapper are byte-identical to source. `repoRef` / `snapshot` arg order: `clauses = append(clauses, scope.RepoScopeFilter(repoRef), scope.SnapshotVersionFilter(snapshot))` — matches source line 481. |
| 2 | `BuildKeywordFilter` | 514-538 | 173-196 | REFUTED — early empty-query check; ID clause appended before field clauses; `strconv.Quote` on the trimmed query; empty fields skipped; empty-clauses error; OR join. Two error paths preserved: `query empty` (line 176) and `fields empty` (line 193). Both wired exactly. |
| 3 | `BuildVectorSearchQuery` vs `BuildVectorSearchRoot` | 540-547 / 549-591 | 243-249 / 256-297 | REFUTED — `BuildVectorSearchQuery` delegates to `BuildVectorSearchRoot("results", …)` and wraps in `"{\n  %s\n}"`. Signatures distinct (`Query` no `rootName`, `Root` has `rootName`). No confusion. |
| 4 | `VectorSearchCandidateLimit(limit, scoped)` | 593-602 | 303-311 | REFUTED — three-arm logic (`limit<=0` → unchanged; `!scoped` → unchanged; else `limit * 10`) preserved. Multiplier name `vectorSearchScopedOversampleFactor` resolves to 10. Test `scoped_multiplied` (5,true)=50 and `scoped_large` (20,true)=200 confirm the `*10`. |
| 5 | `BuildIDSearchFilter` | 246-258 | 156-167 | REFUTED — switch on normalised mode; `exact_full_id` → `eq(id, %q)`; default → `anyofterms(tail_symbol, %q)`. Test `unknown_mode_defaults_to_tail_symbol` exercises default arm. Both mode constants present. |
| 6 | `SearchModeFilter` + 3 private helpers | 229-244 + 201-227 | 137-151 + 103-131 | REFUTED — order: visibility → test → internal, each appended only when non-empty. `project` nodeType (trimmed) short-circuits to empty clauses. Joined via `scope.JoinFilterClauses` (same-package call to local helpers via bare names; cross-package call to `scope.*`). |
| 7 | `EffectiveSearchVisibilityMode` | 152-157 | 55-60 | REFUTED — `include_tests` → `include_private` regardless of caller visibility; otherwise normalise visibilityMode. Edge case `PublicOnly + IncludeTests` → `include_private` covered by test `unknown_visibility_include_tests` and `include_tests_forces_include_private`. |
| 8 | 4 normalizers | 142-189 | 42-98 | REFUTED — each is a string→string normaliser with TrimSpace + switch + safe default. Fallback strings match: visibility→public_only, test→hide_tests, internal→include_internal, id→tail_symbol. Whitespace-trim cases covered in tests. |

#### Axis B — Constant correctness

- **9 mode constants** (lines 24-36 of dql.go vs lines 19-31 of source): byte-identical string values, identical names sans visibility (intentionally kept lowercase since they're search-domain-internal per AC#3). REFUTED.
- **`vectorSearchScopedOversampleFactor = 10`** (line 20 of dql.go vs line 17 of source): byte-identical. REFUTED.

#### Axis C — Import discipline

- `dql.go` imports (lines 7-15): `encoding/json`, `fmt`, `strconv`, `strings`, `internal/core`, `internal/service/scope`. NO `internal/cli/*`. REFUTED.
- `dql_test.go` imports (lines 3-8): `strings`, `testing`, `internal/core`. NO `internal/cli/*`. REFUTED.
- All 4 scope primitives named in AC#2 for `KeywordSearchQuery`/`BuildVectorSearchRoot` are used:
  - `scope.RepoScopeFilter` — dql.go:207, 275.
  - `scope.SnapshotVersionFilter` — dql.go:207, 275.
  - `scope.JoinFilterClauses` — dql.go:150, 217, 282.
  - `scope.LatestVersionFilter` — dql.go:209, 277.
  - No unused scope imports (verified by Read). REFUTED.

#### Axis D — Pure-additive

- `git diff --stat ed02173~1 ed02173 -- internal/cli/` empty. Zero lines touched in `internal/cli/`. REFUTED.

#### Axis E — Tests

- **#14 Coverage** — independent `mage checkPkg ./internal/service/search` run by reviewer: PASS, 96.1% total coverage (well above 90% AC floor). 74 tests passed. REFUTED.
- **#15 Test isolation** — `t.Parallel()` at outer test level AND inside every subtest `t.Run` closure. Verified at dql_test.go lines 13/29, 41/56, 68/84, 96/111, 123/140, 153/216, 237/279, 300/353, 378/442, 461/536, 559/596, 619/636. REFUTED.
- **#16 Test naming** — Every test follows `TestFunc_Variants_ReturnsExpected`. Confirmed at all 11 top-level test declarations. REFUTED.
- **#17 Assertion strength** — Normalizers + BuildIDSearchFilter + VectorSearchCandidateLimit assert exact equality (strong). KeywordSearchQuery / BuildVectorSearchRoot / BuildVectorSearchQuery / SearchModeFilter / BuildKeywordFilter use `wantContains` + `wantAbsent` substring matching. The substring assertions ARE tight enough — e.g. `"results(func: type(code.Block), first: 10)"` would fail on any structural drift in the func/type/limit syntax. The DQL field-list interior (id/artifact_ref/branch/...) is NOT asserted exhaustively; that's an acceptable trade-off because byte-equivalence is established by direct inspection of the format-string literal against the source-of-truth (which I verified line-by-line). Tests don't need to re-verify what is statically inspectable. REFUTED.

#### Axis F — YAGNI / surface

- **#18 Over-export** — All exports listed in AC#2 are exported (12 funcs). All entries in AC#3 (9 mode constants) are correctly unexported (lowercase). `vectorSearchScopedOversampleFactor` (AC#4) correctly unexported. No accidental PascalCase on the mode constants. REFUTED.
- **#19 Private helper placement** — `searchVisibilityFilter`, `searchTestFilter`, `searchInternalFilter` are all lowercase (private) per AC#3a. Called by `SearchModeFilter` via bare same-package names. REFUTED.

#### Axis G — Godoc

- All 12 exported decls have leading Godoc:
  - `NormalizeSearchVisibilityMode` (line 39-41)
  - `EffectiveSearchVisibilityMode` (line 51-54)
  - `NormalizeSearchTestMode` (line 62-64)
  - `NormalizeSearchInternalMode` (line 74-76)
  - `NormalizeSearchIDMode` (line 88-90)
  - `SearchModeFilter` (line 133-136)
  - `BuildIDSearchFilter` (line 153-155)
  - `BuildKeywordFilter` (line 169-172)
  - `KeywordSearchQuery` (line 198-202)
  - `BuildVectorSearchQuery` (line 240-242)
  - `BuildVectorSearchRoot` (line 251-255)
  - `VectorSearchCandidateLimit` (line 299-302)
- Three private helpers also have Godoc (lines 100-102, 110-111, 119-121) — bonus, not required.
- Package doc comment at lines 1-4 (per N.3 #4 of plan: package doc lives in `dql.go`). REFUTED.

#### Axis H — Mage discipline

- BUILDER_WORKLOG line 25 records `mage checkPkg ./internal/service/search` (note `./` prefix per 1.0b finding). No raw `go test`, `go build`, `go vet`, or `go run` mentioned. REFUTED.

#### Axis I — Hylla Feedback substantiveness

- Builder's worklog Hylla Feedback (lines 36-39) reports `commits_since_ingest` / `last_ingest_commit` surfacing as the actionable rebuild-MCP friction. This is substantive rebuild-friction signal per memory `feedback_hylla_feedback_rebuild_only.md`:
  - It captures a current-MCP ergonomic deficit (no lag indicator).
  - It proposes a concrete rebuild-MCP affordance (a metadata field agents can read).
  - It explains why fallback was necessary in this droplet (snapshot 4 predates 1.0b commit creating `internal/service/scope/filter.go`).
- The entry recurs with the planner-side Entry 1 in PLAN.md (lines 216) — the recurrence is **valid signal**, not noise. Repeated friction across rounds is exactly the data the rebuild needs. REFUTED.

### Counterexample summary

NONE. No CONFIRMED counterexamples across attack axes A-I.

### Unknowns

- The substring-based assertions in the DQL-building tests don't catch every possible byte-level format-string drift inside the `{ ... }` field block. This is an Unknown only in the abstract — direct inspection confirms the format strings are byte-identical, so the gap doesn't manifest. If a future droplet edits these DQL format strings without touching the test substrings, the gap could mask a regression. Documenting as an Unknown for the orchestrator to consider as a future test hardening if Phase 2 rewires callers in ways that mutate these strings.

## Hylla Feedback

- **Query:** would have queried `hylla_node_full` for `internal/service/search` and `internal/service/scope` symbols.
  **Missed because:** snapshot 4 is well behind HEAD (the 1.1.1 commit `ed02173` is the latest, and 1.0b precursors that introduced `internal/service/scope` were also post-snapshot-4 per PLAN.md note N.4). Hylla `@main` would have returned empty for `internal/service/search/dql.go::*` and stale data for `internal/cli/mcp_queries.go` private symbols.
  **Worked via:** direct `Read` of `internal/service/search/dql.go`, `internal/service/search/dql_test.go`, `internal/service/scope/filter.go`, and `internal/cli/mcp_queries.go`. All four files read cleanly in one round trip each.
  **Suggestion:** Same rebuild-MCP affordance as builder + planner: surface `commits_since_ingest` (or `last_ingest_commit`) in artifact metadata so reviewing agents can detect ingest-lag and route directly to `Read` without first paying a wasted Hylla round-trip. The recurrence of this friction across planner + builder + falsification of one droplet (three independent agent roles) is the strongest possible signal that the rebuild MUST expose lag metadata.

## Droplet 1.1.2 — Round 1

- **Reviewer:** `go-qa-falsification-agent`
- **Verdict:** PASS (no unmitigated counterexamples found)
- **Commit under attack:** `8c65cf0 feat(search): add types + decode (1.1.2) — 7 structs + 6 decoders`
- **Files reviewed:**
  - `internal/service/search/types.go` (104 LOC total / 96 LOC non-blank per builder)
  - `internal/service/search/decode.go` (319 LOC total / 228 LOC non-blank per builder)
  - `internal/service/search/decode_test.go` (491 LOC total / 337 LOC non-blank per builder)
  - Source-of-truth: `internal/cli/mcp_search.go` lines 26–114 (structs) + 280–564 (functions)
  - Dep: `internal/service/normalize/normalize.go` lines 17–29 (`SearchSource` type + constants)
- **Verification rerun:** `mage checkPkg ./internal/service/search` — PASS, **123 tests**, **93.7% coverage** (matches builder's claim exactly; ran independently in this session).
- **Pure-additive proof:** `git diff --stat 8c65cf0~1 8c65cf0 -- internal/cli/` returns empty output. `git diff --stat 8c65cf0~1 8c65cf0 -- internal/service/search/dql.go` returns empty output (no 1.1.1 regression).

### Attack axes — outcomes

Every axis enumerated by the orchestrator (A–H, 25 attack points) was driven and either REFUTED (no counterexample) or accepted as documented design. No CONFIRMED counterexamples.

#### Axis A — Semantic drift per ported struct/function (A1–A12)

| # | Symbol | Source (cli `mcp_search.go`) | Port (`types.go` / `decode.go`) | Verdict |
|---|---|---|---|---|
| A1 | `SearchNode` (13 fields) | :26–40 | types.go:11–25 | REFUTED — JSON tags byte-identical: `id`, `artifact_ref`, `branch,omitempty`, `parent_id,omitempty`, `file_path,omitempty`, `block_kind,omitempty`, `tail_symbol,omitempty`, `visibility,omitempty`, `internal,omitempty`, `is_test,omitempty`, `docstring,omitempty`, `summary,omitempty`, `node_type`. |
| A2 | `SearchHit` (4 fields) | :43–48 | types.go:31–36 | REFUTED — `Node`, `Source`, `Rank`, `SourceLimit`. E1 mitigation confirmed: `Source` is `normalize.SearchSource`, NOT a local re-declaration. |
| A3 | `SearchResultMetadata` (4 fields) | :51–56 | types.go:39–44 | REFUTED — `sources`, `ranks`, `score`, `total_hits` JSON tags byte-identical. |
| A4 | `SearchResult` (15 fields) | :59–74 | types.go:47–62 | REFUTED — all 14 SearchNode-derived fields plus nested `metadata` byte-identical. |
| A5 | `SearchResponseMeta` (13 fields) | :77–91 | types.go:65–79 | REFUTED — sources, limit, node_type, omitempty modes (visibility/test/internal/id_search), artifact_ref/branch/snapshot, keyword_fields/vector_field, deduped — all byte-identical. |
| A6 | `SearchEnvelope` (5 fields) | :94–100 | types.go:82–88 | REFUTED — `graph_ref`, `results`, `search`, `response,omitempty`, `responses,omitempty` (with `json.RawMessage`) byte-identical. |
| A7 | `SearchExecution` (10 fields) | :103–114 | types.go:93–104 | REFUTED — E1 mitigation: `Source` is `normalize.SearchSource`. All other field names/types match. |
| A8 | `FilterSearchHitsByRepoRef` | :280–292 | decode.go:17–29 | REFUTED — `TrimSpace(repoRef.ArtifactID) == ""` → return hits unchanged; otherwise iterate + filter via `matchesSearchRepoRef`. Pre-allocates `len(hits)` capacity. Byte-identical algorithm. |
| A9 | `FilterSearchRawByRepoRef` | :309–330 | decode.go:35–56 | REFUTED — empty-raw OR empty-ref short-circuit; unmarshal; iterate `[]map[string]any{payload, nestedMap(payload,"data")}`; filter keys `results`/`blocks`/`packages`/`projects`; remarshal. Two error sites preserved: `"decode search raw payload: %w"` and `"encode search raw payload: %w"`. Byte-identical. |
| A10 | `DecodeSearchHits` signature | :375 | decode.go:63 | REFUTED — `(raw []byte, nodeType string, source normalize.SearchSource, limit int) ([]SearchHit, error)`. E1 mitigation confirmed: `source` is `normalize.SearchSource`. Dispatch: `nodeType == "any"` → `decodeSearchHitsAny`; otherwise `decodeSearchNodes` + per-node `NodeType = nodeType` + `buildSearchHits`. |
| A11 | `MergeSearchHits` | :475–535 | decode.go:82–142 | REFUTED — `byID := make(map[string]*SearchResult, len(hits))`; skip empty IDs; `repoBranchIDKey` for composite key; metadata accumulation (`Sources[source]++`, `TotalHits++`, `Ranks[source]` updated when smaller, `Score += ScoreFromRank(...)`); sort by `Score` desc → `TotalHits` desc → `ID` asc; truncate via `maxResults > 0 && len(results) > maxResults`; `deduped` only set when `len(hits) > len(byID)`. Byte-identical. |
| A12 | `ScoreFromRank` + `SummarizeRaw` | :543–552 / :555–564 | decode.go:149–158 / :164–173 | REFUTED — ScoreFromRank: `rank<=0 || limit<=0 → 0`; `score := limit-rank+1`; `score<0 → 0`. SummarizeRaw: `max<=0 → ""`; `TrimSpace`; truncate at `max` + append `"…"`. Byte-identical. |

#### Axis B — 9 unexported helpers (B13)

All 9 helpers exist as lowercase in `decode.go`, each a byte-identical port of its `mcp_search.go` source:

| Helper | Source | Port | Notes |
|---|---|---|---|
| `decodeSearchHitsAny` | :390–413 | decode.go:181–204 | Multi-root decode with per-section NodeType assignment ("block"/"package"/"project"). |
| `decodeSearchNodes` | :416–424 | decode.go:207–215 | Single-root `Results` field. |
| `decodeSearchPayload` | :427–450 | decode.go:219–242 | Data/Errors envelope; empty-data fallback re-unmarshals raw into target. **Calls `SummarizeRaw` (PascalCase) on the same-package exported port** — the only capitalization-adjusted call relative to source. Semantically identical. |
| `filterSearchNodeList` | :342–363 | decode.go:245–266 | `[]any` cast, per-item `map[string]any` cast, partial `SearchNode` construction, scope match check. |
| `matchesSearchRepoRef` | :295–306 | decode.go:270–281 | TrimSpace + `repoRef.String()` comparison + branch lenience. |
| `nestedMap` | :333–339 | decode.go:284–290 | Nil-payload guard; `_, _ = payload[key].(map[string]any)` cast. |
| `stringAnyField` | :366–372 | decode.go:294–300 | Nil-fields guard; cast-or-zero; TrimSpace. |
| `buildSearchHits` | :453–464 | decode.go:303–314 | Pre-allocate; loop with `Rank: i+1`, `SourceLimit: limit`. |
| `repoBranchIDKey` | :538–540 | decode.go:317–319 | Three TrimSpace'd components joined with `"\x00"`. |

REFUTED for all 9.

#### Axis C — Import + visibility (C14–C16)

- **C14. No `internal/cli` imports.** `types.go:3-7` imports `encoding/json` + `internal/service/normalize` only. `decode.go:3-11` imports `encoding/json`, `fmt`, `sort`, `strings`, `internal/core`, `internal/service/normalize` only. `decode_test.go:3-10` imports `encoding/json`, `strings`, `testing`, `internal/core`, `internal/service/normalize` only. Zero `internal/cli` references in any of the three files. REFUTED.
- **C15. `normalize.SearchSource` referenced**: confirmed in `types.go:33` (`SearchHit.Source`), `:94` (`SearchExecution.Source`); in `decode.go:63` (`DecodeSearchHits` param), `:181` (`decodeSearchHitsAny` param), `:303` (`buildSearchHits` param). Verified `normalize.SearchSource` exists in source tree at `internal/service/normalize/normalize.go:17`. REFUTED.
- **C16. No local `searchSource` / `SearchSource` re-declaration.** Full Read of `types.go` and `decode.go` confirms zero `type SearchSource` or `type searchSource` declarations in the search package. The only `Source` references are as struct fields typed against the imported `normalize.SearchSource`. REFUTED.

#### Axis D — Pure-additive (D17–D18)

- **D17.** `git diff --stat 8c65cf0~1 8c65cf0 -- internal/cli/` empty. Zero lines touched in `internal/cli/`. REFUTED.
- **D18.** `git diff --stat 8c65cf0~1 8c65cf0 -- internal/service/search/dql.go` empty. 1.1.1 untouched. REFUTED.

#### Axis E — Tests (E19–E22)

- **E19. Coverage 93.7%.** Independent rerun: `mage checkPkg ./internal/service/search` PASS, 123 tests, total coverage **93.7%** (matches builder's report). Well above the 90% AC floor. REFUTED.
- **E20. Test isolation.** `t.Parallel()` at outer-test level on every `func Test*` (decode_test.go lines 41, 53, 69, 89, 101, 112, 135, 148, 176, 202, 210, 228, 247, 260, 272, 292, 323, 355, 391, 416, 441) AND inside every `t.Run` subtest closure (e.g. lines 309, 340, 357, 363, 370, 377, 405, 431, 484). REFUTED.
- **E21. Test naming.** All test functions follow `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected`. Examples: `TestFilterSearchHitsByRepoRef_EmptyRepoRef_ReturnsAll`, `TestDecodeSearchHits_SingleRoot_ReturnsHits`, `TestScoreFromRank_Variants_ReturnsExpected`. REFUTED.
- **E22. Test assertion strength.** Strong structured-field assertions throughout:
  - `TestDecodeSearchHits_SingleRoot_ReturnsHits` (decode_test.go:147–173) asserts `hits[0].Node.NodeType`, `hits[0].Source`, `hits[0].Rank`, `hits[1].Rank` — not just non-empty.
  - `TestDecodeSearchHits_AnyNodeType_DecodesMultiRoot` (:175–199) asserts presence of all 3 NodeTypes in result set.
  - `TestFilterSearchRawByRepoRef_Filters_Results` (:111–132) unmarshals output and asserts `len(results) == 1` plus structural shape.
  - `TestMergeSearchHits_SortsByScore` (:271–285) asserts deterministic ordering via `results[0].ID == "b"`.
  - `TestMergeSearchHits_Deduplication_MergesOnKey` (:227–244) asserts both result count AND `Metadata.TotalHits`.
  - REFUTED.

#### Axis F — YAGNI / surface (F23)

- **F23. Over-export.** Exports declared: 7 structs (all required for the Phase 2 caller-side wiring) + 6 functions (all named in droplet AC). 9 helpers correctly lowercase. No accidental PascalCase on helpers, no exported scratch types. REFUTED.

#### Axis G — Godoc (G24)

- All 7 exported structs carry leading Godoc starting with the symbol name: `SearchNode` (types.go:9), `SearchHit` (:27, includes E1-rationale paragraph), `SearchResultMetadata` (:38), `SearchResult` (:46), `SearchResponseMeta` (:64), `SearchEnvelope` (:81), `SearchExecution` (:90, includes E1 note).
- All 6 exported functions carry leading Godoc: `FilterSearchHitsByRepoRef` (decode.go:13), `FilterSearchRawByRepoRef` (:31), `DecodeSearchHits` (:58), `MergeSearchHits` (:77), `ScoreFromRank` (:144), `SummarizeRaw` (:160). Each names its source-of-truth as "byte-for-byte semantic port of … in internal/cli/mcp_search.go" — useful audit trail.
- 9 unexported helpers also carry Godoc (decode.go:179, 206, 217, 244, 268, 283, 292, 302, 316) — bonus, not required. REFUTED.

#### Axis H — Mage discipline (H25)

- BUILDER_WORKLOG line 50: `mage checkPkg ./internal/service/search` — PASS (123 tests, 93.7% coverage). The `./` prefix matches the 1.0b finding convention. No raw `go test` / `go build` / `go vet` / `go run` mentioned anywhere in the worklog. REFUTED.

### Counterexample summary

NONE. No CONFIRMED counterexamples across attack axes A–H (25 attack points).

### Unknowns

- **Worklog LOC reporting discrepancy (cosmetic).** Builder worklog reports `types.go = 96 LOC`, `decode.go = 228 LOC`, `decode_test.go = 337 LOC`, but `git diff --stat 8c65cf0~1 8c65cf0` shows 104 / 319 / 491 inserted lines respectively. The delta is consistent with builder's count excluding blank lines + comments. The files themselves match the source-of-truth byte-by-byte (verified inline above); this is purely a worklog convention question, not a code correctness counterexample. Documenting for orchestrator awareness; recommend standardising LOC-reporting convention in `workflow/drops/WORKFLOW.md` Phase 4 guidance.
- **Phase 2 caller wiring not yet attempted.** This droplet ships the porting layer; no Phase 2 caller in `internal/cli/` or elsewhere has been refactored to call `search.DecodeSearchHits` / `search.MergeSearchHits`. The current state means the cli package still has its own private copies. That's correct per the plan's segmentation (1.1 ports, Phase 2 rewires) but worth flagging: until Phase 2 wires the callers, the new `internal/service/search` package has no production caller (test-only). Not a falsification per se — pure-additive is the explicit AC — but the orchestrator should track that the "shipped-but-not-wired" risk pattern starts here and must be closed in Phase 2.

## Hylla Feedback

N/A — falsification used direct `Read` of source files (`internal/cli/mcp_search.go`, `internal/service/search/{types,decode,decode_test}.go`, `internal/service/normalize/normalize.go`) for byte-by-byte port comparison. No Hylla queries attempted because snapshot 4 predates both the 1.1.1 commit (`ed02173`) and the 1.1.2 commit (`8c65cf0`) — Hylla's index does not yet include `internal/service/search` or `internal/service/normalize.SearchSource`. Same `commits_since_ingest` / `last_ingest_commit` rebuild-MCP affordance previously surfaced by 1.1.1 planner + builder + falsification rounds applies; recording this as the **fourth consecutive agent role** to hit the ingest-lag friction strengthens the rebuild signal.

## Droplet 1.1.3 — Round 1

- **Reviewer:** `go-qa-falsification-agent`
- **Verdict:** PASS (no unmitigated counterexamples found)
- **Commit under attack:** `3d5320f feat(search): add executor.go (1.1.3) — Service + 3 methods`
- **Files reviewed:**
  - `internal/service/search/executor.go` (333 LOC w/ blanks/comments; 259 LOC reported by worklog)
  - `internal/service/search/executor_test.go` (793 LOC w/ blanks/comments; 461 LOC reported by worklog)
  - Source-of-truth: `internal/cli/mcp_tools.go:1615-1760`, `internal/cli/mcp_search.go:117-277`, `internal/cli/mcp_search.go:466-472`, `internal/cli/mcp_queries.go:274-295`
  - Dep packages: `internal/service/normalize/normalizers.go:46` (`ContainsString`), `internal/ports/storage.go` (`StoragePort`), `internal/core` (`ArtifactRef`)
- **Verification rerun:** `mage checkPkg ./internal/service/search` — PASS, 181 tests, 91.9% coverage (independent of builder's run; matches builder's reported numbers).
- **Pure-additive proof:** `git diff --stat 3d5320f~1 3d5320f -- internal/cli/` returns empty output. `git diff 3d5320f~1 3d5320f -- internal/service/search/dql.go internal/service/search/types.go internal/service/search/decode.go internal/service/search/dql_test.go internal/service/search/decode_test.go` returns empty output (1.1.1 + 1.1.2 untouched).

### Attack axes — outcomes

All 25 attack axes (A1–A2, B3–B7, C8–C12, D13, E14–E15, F16–F17, G18–G21, H22–H23, I24, J25) driven against the implementation. No CONFIRMED counterexamples.

#### Axis A — Service struct shape

- **A1. Single field discipline.** `Service` (executor.go:20-22) declares exactly one field: `storage ports.StoragePort`. No logger, embedder, tracer, or other ambient deps. AC#1 honoured. REFUTED.
- **A2. Constructor over-design.** `NewService` (executor.go:25-27) is a one-liner `return &Service{storage: storage}` — no defensive `if storage == nil` panic, no validation. Matches hexagonal-DI precedent (`internal/ingest/activation/Service`, `internal/update/Service`). REFUTED.

#### Axis B — 5 leaf function byte-port

- **B3. `ValidateSearchNodeType`.** Port (executor.go:35-42) vs source (mcp_tools.go:1616-1623): identical switch cases `block/package/project/any`, identical `strings.ToLower(strings.TrimSpace(...))` input normalisation, identical fallback `fmt.Errorf("unknown node_type %q", nodeType)`. Tests cover all 4 valid types, plus mixed case ("BLOCK", "Block"), empty, partial match ("bloc"), whitespace-only, unknown. REFUTED.
- **B4. `DgraphTypeForSearch`.** Port (executor.go:49-58) vs source (mcp_tools.go:1685-1694): identical raw-string switch (no `TrimSpace/ToLower` — matching source), identical fallback `"code.Block"`. Tests cover all 4 enum values plus `"any"`, `""`, `"blob"` (all default to `code.Block`). REFUTED.
- **B5. `EmbeddingPredicate`.** Port (executor.go:65-74) vs source (mcp_tools.go:1673-1682): identical raw-string switch (no normalisation), identical default `docstring_embedding`. Tests cover `summary`, `content`, `docstring` (defaults), `unknown`, `""`. REFUTED.
- **B6. `NormalizeKeywordFields` signature + behavior.** Port (executor.go:84-110) vs source (mcp_tools.go:1734-1760): signature `(fields []string, artifactScoped bool) ([]string, error)` — both args used. Empty-fields scope branch: `artifactScoped=true` returns `["summary","docstring","content"]`; `artifactScoped=false` returns `["docstring","content"]`. Non-empty path: `strings.ToLower(strings.TrimSpace(...))`, switch on `summary/docstring/content` with seen-map de-dupe, default returns `fmt.Errorf("unknown field %q", field)`. Empty-after-filter returns `fmt.Errorf("fields are empty")`. Tests cover both empty-arg variants, dedupe, mixed case, unknown field, whitespace-only (empty after filter). REFUTED.
- **B7. `TrimOuterBraces` leading vs trailing semantics.** Port (executor.go:118-123) vs source (mcp_search.go:467-472): identical 4-step pipeline (`TrimSpace` → `TrimPrefix("{")` → `TrimSuffix("}")` → `TrimSpace`). The leading brace and trailing brace are stripped **independently** — there is no requirement that both exist. Builder explicitly tested this with `"no leading brace trims trailing brace"` case (executor_test.go:413-416) which asserts `"results(func: type(code.Block)) { id }"` → `"results(func: type(code.Block)) { id"`. This matches source semantics exactly. Worklog note line 80 confirms this attack axis was anticipated. REFUTED.

#### Axis C — 3 service methods correctness

- **C8. `KeywordSearch` F-3 mitigation.** Method signature (executor.go:136-148) carries `fields []string` but NOT an `includeSummary bool` parameter. `includeSummary` is derived internally at executor.go:154 via `normalize.ContainsString(fields, "summary")` AFTER `NormalizeKeywordFields` runs. This eliminates the foot-gun where caller could pass `fields=["content"]` with `includeSummary=true` (or vice versa). REFUTED.
- **C9. `KeywordSearch` no enrichment call.** Method body (executor.go:148-208) searched for `ensureQueryMetadata` / `ensureVectorMetadata`: NONE found. Source mcp_search.go:141 calls `s.ensureQueryMetadata(ctx, graph, repoRef, queryNeeds{Summary: true})` after the `includeSummary && repoRef.ArtifactID == ""` check; port elides that call (per N.3.2 — callers remain responsible). Godoc at executor.go:128-130 documents the contract shift. REFUTED.
- **C10. `VectorSearch` no embedding call.** Method body (executor.go:230-294) searched for `embedQueryText` / `embedded`: NONE found. Source mcp_search.go:216-222 contains the `if len(vector) == 0 && queryText != ""` → `s.embedQueryText(...)` branch; port elides it entirely. Vector is treated strictly as a pre-computed `[]float32` parameter. REFUTED.
- **C11. `VectorSearch` empty-vector rejection.** Method body at executor.go:234-236 returns `fmt.Errorf("vector is required")` when `len(vector) == 0`. This is a **stronger** guard than the source (which falls back to embedding from queryText) — appropriate given embedding is intentionally elided. Tested at executor_test.go:540-553 (`TestVectorSearch_EmptyVector_ReturnsError`) using stub that errors on `Query` to prove no storage call occurs. REFUTED.
- **C12. `RawDQL` `$`-prefixed vars.** Method body (executor.go:301-308) calls `normalizeDQLVarsLocal(vars)` first (private helper at executor.go:313-332). The helper is a byte-port of `normalizeDQLVars` at mcp_queries.go:276-295: `len(vars)==0` → nil; for each entry, `TrimSpace` key, skip if empty, prepend `"$"` if not already prefixed. Tested for nil pass-through (`TestRawDQL_NilVars_PassedNilToStorage`), normalization (`TestRawDQL_VarsNormalized_PrefixAdded`), and already-prefixed pass-through without double-`$$` (`TestRawDQL_VarsAlreadyPrefixed_PassedThrough` line 691 asserts `$$type` is NOT a key). REFUTED.

#### Axis D — Storage access

- **D13. `s.storage` not parameter.** All 3 methods access storage via the receiver field: `s.storage.Query(...)` at executor.go:180, 183, 260, 270, 303. None accept a per-call `storage ports.StoragePort` parameter. Source executors (mcp_search.go:117 / 191) take storage as a function argument because they're methods on `mcpServer` with separate graph wiring; the port internalises that via the constructor. REFUTED.

#### Axis E — Imports + discipline

- **E14. No `internal/cli` imports.** Import block (executor.go:3-12): `context`, `encoding/json`, `fmt`, `strings`, `internal/core`, `internal/ports`, `internal/service/normalize`. No `internal/cli/*`. Test import block (executor_test.go:3-11): `context`, `encoding/json`, `errors`, `testing`, `internal/core`, `internal/ports`. No `internal/cli/*`. REFUTED.
- **E15. `internal/service/normalize.ContainsString` used.** `normalize.ContainsString` referenced at executor.go:154 (`includeSummary := normalize.ContainsString(fields, "summary")`). The function exists at `internal/service/normalize/normalizers.go:46` (confirmed via direct `Read`). F-3 dependency satisfied. REFUTED.

#### Axis F — Pure-additive + no regression

- **F16. `git diff --stat 3d5320f~1 3d5320f -- internal/cli/`** returns empty output (verified above). REFUTED.
- **F17. No regression of 1.1.1 / 1.1.2.** `git diff 3d5320f~1 3d5320f -- internal/service/search/dql.go internal/service/search/types.go internal/service/search/decode.go internal/service/search/dql_test.go internal/service/search/decode_test.go` returns 0 lines (empty). Prior droplet outputs untouched. REFUTED.

#### Axis G — Test attacks

- **G18. Coverage 91.9%.** Independently re-ran `mage checkPkg ./internal/service/search` — PASS, 181 tests, 91.9% coverage; exceeds the 90% AC floor. Builder's reported number reproduced exactly. The uncovered ~8.1% is concentrated in the `nodeType == "any"` branches of `KeywordSearch`/`VectorSearch` (the per-type `BuildVectorSearchRoot` error returns, which require a malformed-vector path that's unreachable with valid `[]float32`). Acceptable. REFUTED.
- **G19. Test isolation.** Outer `t.Parallel()` present on every Test function (executor_test.go:183, 209, 233, 261, 287, 307, 325, 397, 446, 457, 474, 487, 508, 529, 540, 558, 570, 590, 611, 632, 651, 673, 698, 719, 743, 764). Inner sub-tests use `tc := tc` capture + `t.Parallel()` inside `t.Run` blocks. No shared mutable state across stub instances (each test gets its own `&stubStorage{}`). REFUTED.
- **G20. Test naming.** All tests follow `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` per AC. Examples: `TestValidateSearchNodeType_Valid_ReturnsNil`, `TestDgraphTypeForSearch_Variants_ReturnsExpected`, `TestKeywordSearch_SummaryRequiresArtifactRef_ReturnsError`, `TestVectorSearch_EmptyVector_ReturnsError`. REFUTED.
- **G21. Integration tests opt-in; unit tests cover gate.** AC#4 explicitly states integration tests for `KeywordSearch`/`VectorSearch`/`RawDQL` are opt-in; unit tests with stub `StoragePort` are the primary gate. The `stubStorage` (executor_test.go:15-178) satisfies the full `ports.StoragePort` interface via the compile-time assertion at line 178 (`var _ ports.StoragePort = (*stubStorage)(nil)`); only `Query` is functional, the other 35+ methods return `errors.New(...)`. Stub-based unit tests cover every public method's primary error and happy paths. REFUTED.

#### Axis H — YAGNI / surface

- **H22. Over-export.** Exports: `Service`, `NewService`, `ValidateSearchNodeType`, `DgraphTypeForSearch`, `EmbeddingPredicate`, `NormalizeKeywordFields`, `TrimOuterBraces`, `(*Service).KeywordSearch`, `(*Service).VectorSearch`, `(*Service).RawDQL`. All 10 exports match AC#1/AC#2/AC#3. `normalizeDQLVarsLocal` correctly kept lowercase (per N.3.3 inline). No accidental Pascal-cased helper. REFUTED.
- **H23. Sentinel errors.** No `var Err...` declarations introduced. All errors are `fmt.Errorf("...", ...)` ad-hoc strings, matching the source's pattern. No new sentinel surface. REFUTED.

#### Axis I — Godoc

- **I24. Godoc on all exports.** `Service` (executor.go:14-19), `NewService` (executor.go:24), `ValidateSearchNodeType` (executor.go:29-34), `DgraphTypeForSearch` (executor.go:44-48), `EmbeddingPredicate` (executor.go:60-64), `NormalizeKeywordFields` (executor.go:76-83), `TrimOuterBraces` (executor.go:112-117), `KeywordSearch` (executor.go:125-135), `VectorSearch` (executor.go:210-218), `RawDQL` (executor.go:296-300). Each begins with the symbol name and explains why (port lineage, contract shift, etc.) per CLAUDE.md Go style rules. The private helper `normalizeDQLVarsLocal` also has Godoc (executor.go:310-312). REFUTED.

#### Axis J — Mage discipline

- **J25. No raw `go` in worklog.** BUILDER_WORKLOG.md droplet 1.1.3 entry line 72: `mage fix (pass), mage checkPkg ./internal/service/search — PASS (181 tests, 91.9% coverage)`. Both use the mage runner. The `./` prefix is the correct convention per 1.0b finding. No `go test`, `go build`, `go vet`, `go run`, or `mage install` references. REFUTED.

### Counterexample summary

NONE. No CONFIRMED counterexamples across attack axes A–J (25 attack points).

### Unknowns

- **`KeywordSearch_StorageError_Propagates` relies on identity propagation.** The port returns `s.storage.Query(...)` error unwrapped at executor.go:185-187 / 261-263 / 271-273 / 280-282 (no `%w`). `errors.Is(err, storageErr)` succeeds only because identity-equality is the base case of the wrap-chain walk. This matches source mcp_search.go:165-167 exactly (also unwrapped); not a port drift. Documenting as low-priority polish: future enhancement could wrap with `fmt.Errorf("search keyword: %w", err)` to give callers a typed wrap layer, but that would be a behavior change vs source — would need a deliberate AC update, not a falsification finding.
- **"any" `nodeType` branch uncovered fraction.** The 8.1% uncovered code is concentrated in `BuildVectorSearchRoot` error returns inside the `nodeType=="any"` branch of `VectorSearch` (executor.go:248-258). These require a `buildErr` from `BuildVectorSearchRoot` — only possible with a malformed vector (e.g. NaN encoding failure). Stubbing this would mean replacing `BuildVectorSearchRoot` directly, but it's an internal call, not interface-dispatched. Not blocking — coverage is over the 90% AC floor — but flagging for orchestrator awareness in case future refactor isolates that branch for direct test injection.
- **Shipped-but-not-wired risk pattern continues.** Same caveat as 1.1.2 falsification: `internal/service/search.Service` has zero production callers (test-only). Pure-additive is the explicit AC for sub-drop 1.1; Phase 2 sub-drop 1.8 closes the wiring gap. Orchestrator should track that 1.1.3 lands the final piece of the porting layer — closing 1.8 is now load-bearing for closing the broader shipped-but-not-wired risk on the whole `internal/service/search` package.

## Hylla Feedback

N/A — falsification used direct `Read` of source files (`internal/cli/mcp_tools.go`, `internal/cli/mcp_search.go`, `internal/cli/mcp_queries.go`, `internal/service/search/executor.go`, `internal/service/search/executor_test.go`, `internal/service/normalize/normalizers.go`) for byte-by-byte port comparison and `rg` for symbol location. Hylla snapshot 4 predates all of `internal/service/search/*`, so no Hylla queries attempted against the new package. One probe (`hylla_search_keyword` for `func validateSearchNodeType`) confirmed snapshot lag — symbol not in index. Same `commits_since_ingest` / `last_ingest_commit` rebuild-MCP affordance previously surfaced by 1.1.1 + 1.1.2 rounds applies; this is the **fifth consecutive agent role** to hit the snapshot-lag friction within drop 1.1 alone.
