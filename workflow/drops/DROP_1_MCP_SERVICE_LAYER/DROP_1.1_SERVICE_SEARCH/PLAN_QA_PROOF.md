# PLAN_QA_PROOF — DROP_1.1 service/search (Round 1)

**Reviewer:** go-qa-proof (Plan QA, proof side)
**Sub-drop:** 1.1 service/search
**Round:** 1
**Verdict:** **PASS**

## 1. Verification Pass

### 1.1 Symbol enumeration accuracy

Every symbol named in droplets 1.1.1 / 1.1.2 / 1.1.3 exists at the planner-cited file:line in the live tree (verified via Read this session against `internal/cli/mcp_queries.go` and `internal/cli/mcp_search.go`):

- `vectorSearchScopedOversampleFactor = 10` — `mcp_queries.go:17` (planner cited :17). Match.
- `searchVisibilityModePublicOnly` … `searchIDSearchModeExactFullID` constants — `mcp_queries.go:19-31` (planner cited :19-35). Match. Lines 33-34 (`nodeFullDetailMode*`) are correctly NOT in 1.1 scope per N.4.
- `normalizeSearchVisibilityMode` — `mcp_queries.go:142` (planner cited :142). Match.
- `effectiveSearchVisibilityMode` — `mcp_queries.go:152` (planner cited :152). Match.
- `normalizeSearchTestMode` — `mcp_queries.go:160` (planner cited :159, godoc line). Match.
- `normalizeSearchInternalMode` — `mcp_queries.go:170` (planner cited :169, godoc line). Match.
- `normalizeSearchIDMode` — `mcp_queries.go:182` (planner cited :182). Match.
- `searchModeFilter` — `mcp_queries.go:230` (planner cited :229, godoc line). Match.
- `buildIDSearchFilter` — `mcp_queries.go:247` (planner cited :247). Match.
- `keywordSearchQuery` — `mcp_queries.go:477` (planner cited :477). Match.
- `buildKeywordFilter` — `mcp_queries.go:515` (planner cited :514, godoc line). Match.
- `buildVectorSearchQuery` — `mcp_queries.go:541` (planner cited :541). Match.
- `buildVectorSearchRoot` — `mcp_queries.go:550` (planner cited :550). Match.
- `vectorSearchCandidateLimit` — `mcp_queries.go:594` (planner cited :594). Match.

Types in `mcp_search.go`:

- `searchNode` :26, `searchHit` :43, `searchResultMetadata` :51, `searchResult` :59, `searchResponseMeta` :77, `searchEnvelope` :94, `searchExecution` :103 — all match planner's anchors.

Decoders / filters / helpers in `mcp_search.go`:

- `filterSearchHitsByRepoRef` :280, `filterSearchRawByRepoRef` :309, `decodeSearchHits` :375, `trimOuterBraces` :467, `mergeSearchHits` :475, `scoreFromRank` :543, `summarizeRaw` :555 — all match planner's anchors.

Helpers in `mcp_tools.go`:

- `validateSearchNodeType`, `dgraphTypeForSearch`, `embeddingPredicate`, `normalizeKeywordFields` — verified live via `hylla_search_keyword` to live in `internal/cli/mcp_tools.go`. Planner correctly cites that file in 1.1.3 AC bullets.

**Conclusion:** zero anchor drift. Planner's enumeration is byte-accurate against the live tree.

### 1.2 E1 mitigation (re-declaration avoidance)

Verified `internal/service/normalize/normalize.go` lines 14-29 declare `SearchSource` defined-type plus `SearchSourceKeyword`/`SearchSourceVector` constants. PLAN.md 1.1.2 AC bullet 1 (`SearchHit.Source` type is `normalize.SearchSource`) and AC bullet 2 (`searchSource` type NOT re-declared) correctly land the round-4 falsification E1 resolution. The `Source` field type substitution is byte-compatible: both today's local `searchSource` and `normalize.SearchSource` are `type … string`, and the two enum values match string-for-string (`"keyword"` / `"vector"`).

`SearchExecution.Source` (PLAN.md 1.1.2 AC bullet 1, ported from `searchExecution.Source` at `mcp_search.go:104`) also uses `normalize.SearchSource`. Consistent with E1 mitigation.

### 1.3 Cross-sub-drop residual escalations

All five residuals (N.4 in PLAN.md) verified against live tree via Hylla:

- `mcpServer.embedQueryText` lives in `internal/cli/mcp_ingest.go`, called by `executeVectorSearch` (refs_find: TestEmbedQueryText_*, `mcpServer.executeVectorSearch`). Planner's claim "dep of `executeVectorSearch`" and "embedding computation stays in the CLI handler layer (Phase 2 rewire)" is correct.
- `mcpServer.ensureQueryMetadata` lives in `internal/cli/mcp_tools.go`, called by `mcpServer.executeKeywordSearch`, `handleDQLQuery`, `ensureVectorMetadata` (refs_find). Planner's claim "deps of `executeKeywordSearch` / `executeVectorSearch`" is correct (the `executeVectorSearch` path reaches it via `ensureVectorMetadata`).
- `mcpServer.ensureVectorMetadata` lives in `internal/cli/mcp_tools.go`. Same.
- `normalizeDQLVars` lives at `mcp_queries.go:276`. Planner's claim "single production caller `handleDQLQuery`" matches `handleDQLQuery` in `mcp_tools.go`. NOT search-domain. Correct exclusion.
- `normalizeNodeFullDetailMode` / `nodeFullDetailModeNormal` / `nodeFullDetailModeRaw` at `mcp_queries.go:33-34, 192-198`. Planner's claim "callers are in `handleNodeFull` only" — belongs to sub-drop 1.5 node service. Correct exclusion.

The `KeywordSearch` method shape in 1.1.3 AC bullet 3.i correctly takes `includeSummary bool` so the caller is responsible for the `ensureQueryMetadata` pre-check before invocation. The `VectorSearch` method shape in 1.1.3 AC bullet 3.ii correctly accepts a pre-computed `vector []float32` so the embedding call stays in the handler. Both shapes preserve the same input → output contract as the current implementations without any mcpServer-method dependency in the new package.

### 1.4 _BLOCKERS.toml ↔ PLAN.md alignment

PLAN.md inline:
- 1.1.1 — `Blocked by: —`
- 1.1.2 — `Blocked by: 1.1.1 (same-package compile-unit rule — package must compile after 1.1.1 is committed)`
- 1.1.3 — `Blocked by: 1.1.2 (same-package compile-unit rule; also: executor depends on types and decoders from 1.1.2, and DQL builders from 1.1.1)`

`_BLOCKERS.toml`:
- 1.1.2 → blocked_by ["1.1.1"], reason "same-package compile unit — 1.1.1 must commit first"
- 1.1.3 → blocked_by ["1.1.2"], reason "executor depends on types/decoders from 1.1.2 and DQL builders from 1.1.1; same-package compile unit"

Match. Reasons are semantically identical between sources.

### 1.5 Acceptance bullet sufficiency

- Each droplet (1.1.1 / 1.1.2 / 1.1.3) has a `mage checkPkg ./internal/service/search` gate with `./` prefix per 1.0b builder discovery. ✓
- Each droplet declares coverage ≥ 90% (1.1.1 AC.5, 1.1.2 AC.5, 1.1.3 AC.5) — exceeds the 70% project hard floor. ✓
- Each droplet specifies test-naming convention `TestFunc_State_Expected` (1.1.1 AC.5, 1.1.3 AC.4). 1.1.2 AC.5 says "Test naming convention per CLAUDE.md § Tests" which equally pins the convention. ✓
- Each AC bullet is yes/no-verifiable: file existence, function signature, source byte-port, coverage threshold, mage target green. ✓

### 1.6 Pure-additive Paths

- 1.1.1 Paths: `internal/service/search/dql.go` + `internal/service/search/dql_test.go` — both under `internal/service/search/**`. ✓
- 1.1.2 Paths: `internal/service/search/types.go` + `decode.go` + `decode_test.go` — all under `internal/service/search/**`. ✓
- 1.1.3 Paths: `internal/service/search/executor.go` + `executor_test.go` — both under `internal/service/search/**`. ✓
- Zero entries under `internal/cli/*.go`. N.7 invariant explicit. ✓

### 1.7 Mage verification target

`mage -l` confirms `checkPkg` exists. Planner's per-droplet target `mage checkPkg ./internal/service/search` matches the discovered target with the `./` prefix already established by 1.0b. ✓

### 1.8 Boundary with 1.2 (service/artifact)

Read 1.2 PLAN.md scope and AC. 1.2 owns:
- `buildRepoOverviewQuery` (`mcp_queries.go:408`)
- `buildRepoListMetadataQuery` (`mcp_queries.go:371`)
- `buildRepoListProjectFallbackQuery` (`mcp_queries.go:398`)
- `indentForNestedField` (`mcp_queries.go:686`)
- artifact-side `handleRepo*` / `normalizeRepoOverviewPayload` / `normalizeRepoMetadataItem` / `repoListItem` / `queryRepoMetadataRows` / `decodeRepoListProjectFallback` (all in `mcp_tools.go`)

Zero overlap with 1.1's symbol set. The two sub-drops cleanly split `mcp_queries.go` along search-side vs artifact-side as designed in N.2. ✓

### 1.9 Phase 1a precursors closed

`internal/service/scope/` and `internal/service/normalize/` directories both exist (verified via `ls`). `internal/service/normalize/normalize.go` declares `SearchSource` + constants needed by 1.1.2 (verified via Read). The `scope` package files (`field.go`, `filter.go`, `parse.go`, `traversal.go` + tests) match the surface 1.1 imports per N.3 import discipline (RepoScopeFilter, SnapshotVersionFilter, JoinFilterClauses, LatestVersionFilter via filter.go; RepoRefValue / RepoBranchFilter / RootNodeFilter via filter.go/parse.go).

### 1.10 Sizing

Plan's N.1 estimates total ~550 LOC production across three droplets:
- 1.1.1: ~180 LOC prod + ~120 LOC tests, 2 files
- 1.1.2: ~240 LOC prod + ~150 LOC tests, 3 files
- 1.1.3: ~130 LOC prod + ~100 LOC tests, 2 files

Source mcp_queries.go has 697 LOC total; mcp_search.go has 564 LOC. Search-side symbols spanning ~lines 17-258 + 477-622 in mcp_queries.go (~370 LOC of source) and ~lines 15-114 + 280-564 in mcp_search.go (~390 LOC of source). Plan's ~550 LOC estimate is in the right ballpark and within atomic sizing.

## 2. Findings

None. Plan is structurally sound, byte-accurate to the live tree, and consistent with sibling sub-drop 1.2.

## 3. Missing Evidence

None.

## 4. Summary

**Verdict: PASS.** All eight verification axes from the proof appendix pass without remediation:

1. Symbol enumeration: byte-accurate.
2. file:line anchors: every cited line matches.
3. E1 mitigation: `normalize.SearchSource` correctly threaded into 1.1.2 AC.
4. Cross-sub-drop residuals: all five escalations match live caller graphs.
5. `_BLOCKERS.toml` ↔ PLAN.md: aligned.
6. AC bullet sufficiency: coverage ≥ 90%, test-naming, mage target all present.
7. Pure-additive: only `internal/service/search/**` writes.
8. Mage target + boundary with 1.2: both verified.

## 5. Hylla Feedback

None — Hylla answered everything needed. The combination of `hylla_search_keyword` with `visibility_mode=include_private` plus `hylla_refs_find` on the two escalated mcpServer methods cleanly verified the cross-sub-drop residual claims in one pass. `file:line` spot-checks were satisfied via `Read` on the live tree (correct fallback per CLAUDE.md — Hylla is committed-state; planner's line numbers are committed-state).
