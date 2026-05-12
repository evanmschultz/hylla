# DROP_1.1 — Closeout

Written at sub-drop close per `../../WORKFLOW.md` § "Phase 7 — Closeout". Sub-drop-local aggregation; parent DROP_1's Phase 7 rolls these findings up to project-root `HYLLA_FEEDBACK.md` and `REFINEMENTS.md`.

- **Closed:** 2026-05-11
- **Final droplet commit:** `feat(search): add executor.go (1.1.3) — Service + 3 methods`
- **QA-green commit (final droplet):** `docs(drop-1.1): droplet 1.1.3 qa green`
- **CI run:** n/a — sub-drops do not gate on CI; parent DROP_1's Phase 6 runs the whole-tree `mage check` + `git push` + `gh run watch`.

## Summary

Phase 1b typed-service sub-drop. Pure-additive extraction of the typed search service (Hybrid / Keyword / Vector + RawDQL) into the new `internal/service/search/` package via Cut B (per-symbol-cluster). Three droplets in strict serial `blocked_by` chain (same-package compile-unit rule, AGENT_CASCADE_DESIGN.md §2.2):

- **1.1.1** `dql.go` + `dql_test.go` — 12 exported DQL builders + mode-filter funcs (`KeywordSearchQuery`, `BuildKeywordFilter`, `BuildVectorSearchQuery`, `BuildVectorSearchRoot`, `VectorSearchCandidateLimit`, `BuildIDSearchFilter`, `SearchModeFilter`, `EffectiveSearchVisibilityMode`, `NormalizeSearchVisibilityMode`, `NormalizeSearchTestMode`, `NormalizeSearchInternalMode`, `NormalizeSearchIDMode`) + 3 private filter helpers (`searchVisibilityFilter`, `searchTestFilter`, `searchInternalFilter`) + 9 unexported mode-string constants + `vectorSearchScopedOversampleFactor`.
- **1.1.2** `types.go` + `decode.go` + `decode_test.go` — 7 exported struct types (`SearchNode`, `SearchHit`, `SearchResultMetadata`, `SearchResult`, `SearchResponseMeta`, `SearchEnvelope`, `SearchExecution`) + 6 exported decoder/filter funcs (`FilterSearchHitsByRepoRef`, `FilterSearchRawByRepoRef`, `DecodeSearchHits`, `MergeSearchHits`, `ScoreFromRank`, `SummarizeRaw`) + 9 unexported helpers.
- **1.1.3** `executor.go` + `executor_test.go` — `Service` struct + `NewService` constructor + 3 service methods (`KeywordSearch`, `VectorSearch`, `RawDQL`) + 5 exported leaf helpers (`ValidateSearchNodeType`, `DgraphTypeForSearch`, `EmbeddingPredicate`, `NormalizeKeywordFields`, `TrimOuterBraces`) + private `normalizeDQLVarsLocal` helper.

All three droplets passed `mage checkPkg ./internal/service/search` at every package round. Final cumulative coverage: **91.9%** across **181 tests** (~840 LOC production + ~1880 LOC tests).

Pure-additive invariant held: `git diff --stat` shows zero modifications to `internal/cli/{mcp_tools.go, mcp_search.go, mcp_queries.go}` across all three droplet commits. The originals stay until Phase 2 sub-drop 1.8 rewires callers and deletes them.

**E1 mitigation honored throughout.** Per sub-drop 1.0b round-4 falsification: `SearchHit.Source` and `SearchExecution.Source` use `normalize.SearchSource` (imported from sub-drop 1.0b) — no local re-declaration of `searchSource`. Verified by both QA twins.

**F-3 mitigation honored.** Per R1 falsification: `KeywordSearch.includeSummary` is internally derived via `normalize.ContainsString(fields, "summary")` — NOT a caller parameter — eliminating the `fields`/`includeSummary` mismatch foot-gun.

**Hexagonal pattern.** `Service` struct has a single injected field `storage ports.StoragePort` matching the precedent of `internal/ingest/activation/Service` and `internal/update/Service` (verified via Hylla).

**Contract shifts vs CLI source** (documented in method Godocs):
- No `ensureQueryMetadata` / `ensureVectorMetadata` enrichment checks — callers (Phase 2 sub-drop 1.8 rewires) remain responsible.
- No `embedQueryText` call in `VectorSearch` — caller passes pre-computed `[]float32`.
- No DQL `vars` auto-normalization — `RawDQL` accepts `$`-prefixed form (with safety bonus: local helper handles either form).

**Cascade rhythm.** L2 plan-QA needed 2 rounds (R1 PASS with 5 soft polish findings; R2 PASS after polish). All 3 droplet builders + QA twins ran clean (3 spawns per droplet = 9 build-phase spawns total). No builder-round-2 needed for any droplet. Total sub-drop 1.1 spawn count: ~14 (L2 sub-planner + 2 plan-QA + planner R2 + 2 plan-QA R2 + 3 × 3 build/QA).

## Hylla Feedback

Per-droplet `## Hylla Feedback` subsections were appended to `BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md` across 3 droplets + 2 plan-QA rounds + builder R2 + planner R2 = 5 roles total. Substantive items below (deduplicated; recurrences noted as reinforcement signals).

- **Query:** `hylla_search_keyword` / `hylla_node_full` against any symbol in `internal/service/{scope,normalize,search}` (artifact `github.com/evanmschultz/hylla@main`).
  **Missed because:** Snapshot-4 staleness. Hylla's last ingest predates the sub-drop 1.0/1.0b/1.1 code commits. Queries against the new packages return zero hits.
  **Worked via:** direct `Read` of `internal/service/{scope,normalize}/*.go` and prior droplets' source. **Five recurrences across sub-drop 1.1 (R1 planner, R2 falsification, 1.1.1 builder, 1.1.2 builder, 1.1.3 builder).** Strongest single signal.
  **Suggestion:** Hylla artifact metadata should expose `last_ingest_commit` and/or `commits_since_ingest` so agents can short-circuit Hylla queries for files known to be post-last-ingest without wasting round-trips. Likely the single highest-impact rebuild-MCP friction reduction.

- **Query:** `hylla_node_full(detail_mode=raw)` against any function referencing stdlib packages (`json`, `strings`, `fmt`).
  **Missed because:** `external_docs` field embeds full Godoc for every stdlib symbol referenced — payloads exceeded 53K+ tokens / 132K+ characters on routine queries.
  **Worked via:** `detail_mode=summary` + targeted `Read` of source file. **Three+ recurrences (builder + QA observations across all 3 droplets).**
  **Suggestion:** Either (a) split `detail_mode` into `raw_node` (this node only) vs `raw_full` (current with neighbors), OR (b) add `detail_mode=concise` that suppresses `external_docs` + `dependency_relations_*` blobs while keeping `content`, `code.depends_on`, `callers`. The summary mode is the preferred fallback for planning — `detail_mode=concise` would close the gap for builders.

- **Query:** `hylla_refs_find(...)`.
  **Missed because:** response triplicates the same ref list across `response.data.root[0].refs`, `results`, and `root`; the dedupe count is buried in `dedupe.*`.
  **Worked via:** parsing one of the three lists.
  **Suggestion:** flatter response shape with one `refs[]` array + `unique_count` int would reduce reviewer round-trip friction.

- **Query:** `hylla_search_keyword` without `test_mode=include_tests` for any `Test*` function lookup.
  **Missed because:** default `test_mode=hide_tests` silently filters test-function hits with no hint.
  **Worked via:** adding `test_mode=include_tests`. **Recurrence from sub-drop 1.0b** — still active.
  **Suggestion:** when zero-result query terms match a test-function naming pattern (`Test*`, `Benchmark*`, `Example*`), the response should hint to add `test_mode=include_tests`.

### Recurrences from prior sub-drops (reinforcement signals — already aggregated in 1.0/1.0b CLOSEOUTs)

- `visibility_mode=public_only` default no-hint on private-symbol queries.
- `hylla_search` (singular `field`) vs `hylla_search_keyword` (plural `fields`) parameter asymmetry.
- `Type.Method` keyword queries match noise — should auto-pivot to `tail_symbol` lookup.

## Refinements

- **5 R1 soft findings closed in R2 polish:** F-1 (private filter helpers enumeration), F-2 (`Service` struct shape pinned to hexagonal `storage ports.StoragePort`), F-3 (`includeSummary` foot-gun eliminated via internal-derive), F-4 (import discipline), F-5 (test-naming convention restated verbatim in 1.1.2). All cascade-level lessons.
- **Cosmetic F-6 from R2 falsification (accepted as-is):** AC#3a sub-bullet precedes AC#3 in numbering — mildly unconventional readability nit. No cross-references broken. Optional Phase 3 tidying for future drops if dev cares.
- **Cosmetic 1.1.3 stale doc-comment (accepted as-is):** `executor_test.go:609` has a stale doc-comment ("`TestRawDQL_EmptyQuery_ReturnsError`") on a function actually named `TestRawDQL_StorageError_Propagates`. Test logic correct; comment is copy-paste vestige. Optional cleanup.
- **Worklog LOC convention drift:** Two QA falsification rounds noted that builder-reported LOC numbers in `BUILDER_WORKLOG.md` underreport actual file LOC (1.1.1: 251/400 reported vs 311/643 actual; 1.1.2: 96/228/337 reported vs 104/319/491 actual). Consistent with excluding blank/comment lines from count. Future workflow refinement: standardize LOC convention in `workflow/drops/WORKFLOW.md` Phase 4 guidance.
- **Cascade pattern validated again** (4th sub-drop with N.7.j L2-walk-obligation). Sub-drop 1.1 took 2 rounds of plan-QA (vs sub-drop 1.0's 1 round, sub-drop 1.0b's 2 rounds). All within the L2 envelope; well below L1's 4-round propagation-orphan cycle. The pattern continues to hold.
- **Shipped-but-not-wired pattern starts here.** `internal/service/search` has no production callers post-1.1.3 (test-only consumption). Correct per plan (port now, rewire in Phase 2 sub-drop 1.8). **Track at DROP_1 closeout time** — sub-drop 1.8 must wire all callers OR Phase 6 `mage check` may fail on dead-code lint.

## Hylla Self-Reingest

Sub-drops do NOT trigger reingest individually. Parent DROP_1's Phase 7 owns the single drop-end reingest after whole-tree `mage check` + `git push` + `gh run watch --exit-status` green.
