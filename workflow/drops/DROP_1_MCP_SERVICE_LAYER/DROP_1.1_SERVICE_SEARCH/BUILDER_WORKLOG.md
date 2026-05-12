# DROP_N — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet N.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** YYYY-MM-DD HH:MM
- **Files touched:** <list>
- **Mage targets run:** <e.g. `mage build` (pass), `mage checkPkg <pkg>` (pass), …>
- **Notes:** <design choices, surprises, library quirks, references to Context7 / `go doc` / LSP queries that mattered>

### Hylla Feedback

<Record any case where Hylla missed and a fallback (LSP / Read / Grep) was needed. Format: Query → Missed because → Worked via → Suggestion. Aggregated into `HYLLA_FEEDBACK.md` at closeout. Write `None — Hylla answered everything needed.` if clean — explicit no-miss is still useful signal.>

## Droplet 1.1.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-11
- **Files touched:**
  - `internal/service/search/dql.go` (new — 251 LOC)
  - `internal/service/search/dql_test.go` (new — 400 LOC)
  - `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.1_SERVICE_SEARCH/PLAN.md` (state update only)
- **Mage targets run:** `mage checkPkg ./internal/service/search` — PASS (74 tests, 96.1% coverage)
- **Notes:**
  - All 12 exported functions + 3 private helpers + 9 mode constants + 1 oversample factor constant ported byte-for-byte from `internal/cli/mcp_queries.go` at cited line ranges.
  - Private scope primitives (`repoScopeFilter`, `snapshotVersionFilter`, `joinFilterClauses`, `latestVersionFilter`) replaced by `scope.RepoScopeFilter`, `scope.SnapshotVersionFilter`, `scope.JoinFilterClauses`, `scope.LatestVersionFilter` from `internal/service/scope/filter.go`. The scope package was read directly from disk (snapshot-4 lag confirmed by PLAN.md note N.4).
  - `searchModeFilter` delegates to private `scope.JoinFilterClauses` (not the local joinFilterClauses from cli package) — same semantics, different call site.
  - Pure-additive invariant confirmed: `git diff --stat HEAD -- internal/cli/` returned empty.
  - Coverage 96.1% exceeds the 90% floor and matches the 1.0/1.0b precedent band.
  - 74 table-driven sub-tests with `t.Parallel()` at outer and inner levels covering all exported functions and mode-constant paths.

### Hylla Feedback

- **Query:** `hylla_node_full` with `artifact_ref=github.com/evanmschultz/hylla@main` for `internal/service/scope` exports.
  **Missed because:** Snapshot 4 predates the 1.0b commit where `internal/service/scope/filter.go` was created — symbols not yet in Hylla's index.
  **Worked via:** Direct `Read` of `internal/service/scope/filter.go` — found all 7 exported names immediately.
  **Suggestion:** Surface `commits_since_ingest` or `last_ingest_commit` in artifact metadata so agents can detect ingest-lag before attempting Hylla queries for recently-added symbols, avoiding a wasted round-trip.

## Droplet 1.1.2 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-11
- **Files touched:**
  - `internal/service/search/types.go` (new — 96 LOC)
  - `internal/service/search/decode.go` (new — 228 LOC)
  - `internal/service/search/decode_test.go` (new — 337 LOC)
  - `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.1_SERVICE_SEARCH/PLAN.md` (state update only)
- **Mage targets run:** `mage checkPkg ./internal/service/search` — PASS (123 tests, 93.7% coverage)
- **Notes:**
  - All 7 exported struct types ported byte-for-byte from `internal/cli/mcp_search.go` lines 26–114. `SearchHit.Source` and `SearchExecution.Source` use `normalize.SearchSource` (E1 mitigation confirmed working at compile time).
  - 6 exported functions + 9 unexported helpers ported from `mcp_search.go` lines 280–564. PascalCase rename applied to all exported symbols.
  - One test data correction: `matchesSearchRepoRef` compares `node.ArtifactRef` against `repoRef.String()`. When `repoRef.Branch == ""`, `repoRef.String()` returns just the artifact ID without `@branch` suffix. Initial test used `"github.com/foo/bar@main"` as node.ArtifactRef with a branchless repoRef — matched correctly after fixing node data to `"github.com/foo/bar"`. This is behavior-faithful to the source — the test data was wrong, not the port.
  - Pure-additive invariant confirmed: `git diff --stat HEAD -- internal/cli/` returned empty.
  - Coverage 93.7% exceeds the 90% floor.
  - 123 table-driven sub-tests with `t.Parallel()` at outer and inner levels.
  - `internal/core.ArtifactRef.String()` behavior confirmed by reading `internal/core/types.go` directly (snapshot-4 lag; not in Hylla).

### Hylla Feedback

N/A — task touched only non-Go file reads for source-porting purposes; all code understanding came from direct `Read` of source files (snapshot-4 lag means `internal/service/search` and `internal/service/normalize` are not yet in Hylla). No Hylla queries attempted for these symbols. `internal/core/types.go` read directly for `ArtifactRef.String()` semantics.

## Droplet 1.1.3 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-11
- **Files touched:**
  - `internal/service/search/executor.go` (new — 259 LOC)
  - `internal/service/search/executor_test.go` (new — 461 LOC)
  - `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.1_SERVICE_SEARCH/PLAN.md` (state update only)
- **Mage targets run:** `mage fix` (pass), `mage checkPkg ./internal/service/search` — PASS (181 tests, 91.9% coverage)
- **Notes:**
  - `Service` struct + `NewService` constructor follow hexagonal DI pattern with single `storage ports.StoragePort` field.
  - 5 exported leaf functions ported byte-for-byte from `internal/cli/mcp_tools.go` (lines 1615-1760) and `internal/cli/mcp_search.go` (line 466-472): `ValidateSearchNodeType`, `DgraphTypeForSearch`, `EmbeddingPredicate`, `NormalizeKeywordFields`, `TrimOuterBraces`.
  - `KeywordSearch` and `VectorSearch` typed equivalents of `executeKeywordSearch` / `executeVectorSearch` (mcp_search.go:117-277). Enrichment checks (`ensureQueryMetadata`, `ensureVectorMetadata`) and embedding computation (`embedQueryText`) excluded per N.3.2 — callers remain responsible.
  - `includeSummary` derived internally via `normalize.ContainsString(fields, "summary")` after `NormalizeKeywordFields` call (F-3 mitigation). NOT a caller parameter.
  - `RawDQL` uses private `normalizeDQLVarsLocal` helper (inlined 20-LOC port of `normalizeDQLVars` per N.3.3 — not ported as exported function since its only CLI caller is `handleDQLQuery`).
  - `VectorSearch` rejects empty `vector` with `fmt.Errorf("vector is required")` (defensive guard per falsification Attack 4).
  - Test data correction: `TrimOuterBraces` strips trailing brace independently of leading brace (source mcp_search.go:467-472 confirmed). Initial test expected-string was wrong; corrected to match actual source semantics.
  - Coverage lifted from 88.1% to 91.9% by adding: "any" node_type happy paths for both `KeywordSearch` and `VectorSearch`, summary-with-repoRef path, `RawDQL` nil-vars and pre-prefixed-vars cases.
  - Pure-additive invariant confirmed: `git diff --stat HEAD -- internal/cli/` empty.

### Hylla Feedback

N/A — task touched only non-Go files (PLAN.md + BUILDER_WORKLOG.md) and new files not yet in Hylla (snapshot-4 lag; `internal/service/search/executor.go` is new this session). All source-body reads used direct `Read` tool against `internal/cli/mcp_tools.go`, `internal/cli/mcp_search.go`, `internal/cli/mcp_queries.go`, `internal/service/normalize/normalize.go`, `internal/service/normalize/normalizers.go`, `internal/service/search/types.go`, and `internal/ports/storage.go`. No Hylla queries attempted — snapshot lag makes them unhelpful for intra-session new files.
