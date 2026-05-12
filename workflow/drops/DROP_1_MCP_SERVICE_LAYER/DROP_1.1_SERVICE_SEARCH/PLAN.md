# DROP_1.1 — service/search typed search extraction

**State:** done
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11; both Phase 1a precursors complete)
**Paths (expected):** `internal/service/search/**` (new dir only)
**Packages (expected):** `internal/service/search` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.1 row in parent DROP_1's Planner section (lines 103-110)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** 2026-05-11

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the typed search service (Hybrid / Keyword / Vector + RawDQL handler) plus search-side DQL builders from `internal/cli/mcp_search.go` (~564 LOC) and parts of `internal/cli/mcp_queries.go` into a new `internal/service/search/` package. NO modifications to `internal/cli/*.go` files in this sub-drop (originals stay until Phase 2 sub-drop 1.8 rewires callers and deletes duplicates).

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.1 row (line 107):

- **Search execution + builders** (in `internal/cli/mcp_search.go`): `keywordSearchQuery`, `buildVectorSearchRoot`, `buildKeywordFilter`, `searchModeFilter`, `effectiveSearchVisibilityMode`, `normalizeSearchIDMode`, `normalizeSearchInternalMode`, `normalizeSearchTestMode`, `validateSearchNodeType`, `decodeSearchHits`, `filterSearchHitsByRepoRef`, `filterSearchRawByRepoRef`, `dgraphTypeForSearch`, `normalizeKeywordFields`, `trimOuterBraces`.
- **Search types** (in `internal/cli/mcp_search.go`): `searchExecution`, `queryNeeds` (per parent's enumeration).
- **Typed service surface**: Hybrid / Keyword / Vector executors + RawDQL handler.

**External deps the new package will import** (verified by parent's L1 walk):
- `internal/service/scope` for `ParseScopedRepoRef`, `ParseOptionalRepoRef`, `RepoBranchFilter`, `RepoRefValue`, `JoinFilterClauses`, `RepoScopeFilter`, `RootNodeFilter`, `SnapshotVersionFilter` (DQL primitives reached by `keywordSearchQuery` + `buildVectorSearchRoot`).
- `internal/service/normalize` for `SearchSourceKeyword`, `SearchSourceVector` constants + `ContainsString` (used by `executeKeywordSearch`).
- `core.ArtifactRef` and other domain types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.1 row (lines 103-110) for full enumeration with `code.depends_on` + `callers` walks AND N.7.j L2-walk-obligation note (L2 sub-planner re-walks the closed transitive graph against the live tree before authoring).

## Planner

**Decomposition cut: Cut B (per-symbol-cluster).** Three logical clusters map to disjoint files with clean dependency ordering. All write to `internal/service/search` (one new package) — same-package compile-unit rule mandates serial `blocked_by` chain for all droplets.

### Droplet 1.1.1 — Search DQL builders + mode-filter cluster

- **State:** done
- **Paths:**
  - `internal/service/search/dql.go` (new — all DQL builder functions and search-mode filter helpers, plus mode-string constants)
  - `internal/service/search/dql_test.go` (new — table-driven tests)
- **Packages:** `internal/service/search`
- **Blocked by:** —
- **Acceptance:**
  1. `internal/service/search/dql.go` exists with `package search` declaration and a package-level Godoc comment.
  2. The following functions are exported with Godoc, each a byte-for-byte semantic port of the named source:
     - `func KeywordSearchQuery(nodeType, queryFilter, modeFilter string, repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) string` — port of `keywordSearchQuery` at `internal/cli/mcp_queries.go:477`. Imports `internal/service/scope` for `RepoScopeFilter`, `SnapshotVersionFilter`, `JoinFilterClauses`, `LatestVersionFilter`.
     - `func BuildKeywordFilter(fields []string, query, idSearchMode string) (string, error)` — port of `buildKeywordFilter` at `internal/cli/mcp_queries.go:514`.
     - `func BuildVectorSearchQuery(nodeType, predicate, modeFilter string, repoRef core.ArtifactRef, snapshot int64, limit int, vector []float32) (string, error)` — port of `buildVectorSearchQuery` at `internal/cli/mcp_queries.go:541`.
     - `func BuildVectorSearchRoot(rootName, nodeType, predicate, modeFilter string, repoRef core.ArtifactRef, snapshot int64, limit int, vector []float32) (string, error)` — port of `buildVectorSearchRoot` at `internal/cli/mcp_queries.go:550`. Imports `internal/service/scope` for `RepoScopeFilter`, `SnapshotVersionFilter`, `JoinFilterClauses`, `LatestVersionFilter`.
     - `func VectorSearchCandidateLimit(limit int, scoped bool) int` — port of `vectorSearchCandidateLimit` at `internal/cli/mcp_queries.go:594`.
     - `func BuildIDSearchFilter(mode, query string) (string, error)` — port of `buildIDSearchFilter` at `internal/cli/mcp_queries.go:247`.
     - `func SearchModeFilter(nodeType, visibilityMode, testMode, internalMode string) string` — port of `searchModeFilter` at `internal/cli/mcp_queries.go:229`. Calls the three private filter helpers listed in AC#3a below.
     - `func EffectiveSearchVisibilityMode(visibilityMode, testMode string) string` — port of `effectiveSearchVisibilityMode` at `internal/cli/mcp_queries.go:152`.
     - `func NormalizeSearchVisibilityMode(value string) string` — port of `normalizeSearchVisibilityMode` at `internal/cli/mcp_queries.go:142`.
     - `func NormalizeSearchTestMode(value string) string` — port of `normalizeSearchTestMode` at `internal/cli/mcp_queries.go:159`.
     - `func NormalizeSearchInternalMode(value string) string` — port of `normalizeSearchInternalMode` at `internal/cli/mcp_queries.go:169`.
     - `func NormalizeSearchIDMode(value string) string` — port of `normalizeSearchIDMode` at `internal/cli/mcp_queries.go:182`.
  3a. The following private filter helpers port as unexported functions in `dql.go` (sole caller: `SearchModeFilter`; verified via Hylla refs_find + Read this session):
     - `searchVisibilityFilter(visibilityMode, testMode string) string` — source: `internal/cli/mcp_queries.go:202` (Godoc at line 201).
     - `searchTestFilter(mode string) string` — source: `internal/cli/mcp_queries.go:210` (Godoc at line 209).
     - `searchInternalFilter(mode string) string` — source: `internal/cli/mcp_queries.go:218` (Godoc at line 217).
  3. The following unexported mode-string constants are declared in `dql.go` (they are search-domain internal values used only within this package):
     - `searchVisibilityModePublicOnly`, `searchVisibilityModeIncludePrivate`, `searchTestModeHideTests`, `searchTestModeIncludeTests`, `searchInternalModeIncludeInternal`, `searchInternalModeOnlyInternal`, `searchInternalModeExcludeInternal`, `searchIDSearchModeTailSymbol`, `searchIDSearchModeExactFullID`
     - Source: `internal/cli/mcp_queries.go:19-35` (verified via Read this session).
  4. The unexported const `vectorSearchScopedOversampleFactor = 10` is declared (source: `internal/cli/mcp_queries.go:17`).
  5. `dql_test.go` contains table-driven tests for each exported function. Test naming: `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected`. Coverage ≥ 90% for this file's contribution.
  6. `mage checkPkg ./internal/service/search` passes (note `./` prefix; confirmed by 1.0b builder discovery).

### Droplet 1.1.2 — Search types + decoder/filter cluster

- **State:** done
- **Paths:**
  - `internal/service/search/types.go` (new — all search struct types)
  - `internal/service/search/decode.go` (new — decoder and filter functions)
  - `internal/service/search/decode_test.go` (new — table-driven tests)
- **Packages:** `internal/service/search`
- **Blocked by:** 1.1.1 (same-package compile-unit rule — package must compile after 1.1.1 is committed)
- **Acceptance:**
  1. `types.go` declares the following exported struct types, each a byte-for-byte semantic port of the corresponding source in `internal/cli/mcp_search.go`:
     - `SearchNode` — port of `searchNode` at `internal/cli/mcp_search.go:26`. JSON tags preserved exactly.
     - `SearchHit` — port of `searchHit` at `internal/cli/mcp_search.go:43`. Field `Source` has type `normalize.SearchSource` (imports `internal/service/normalize`) — NOT a re-declared local type.
     - `SearchResultMetadata` — port of `searchResultMetadata` at `internal/cli/mcp_search.go:51`.
     - `SearchResult` — port of `searchResult` at `internal/cli/mcp_search.go:58`.
     - `SearchResponseMeta` — port of `searchResponseMeta` at `internal/cli/mcp_search.go:76`.
     - `SearchEnvelope` — port of `searchEnvelope` at `internal/cli/mcp_search.go:93`.
     - `SearchExecution` — port of `searchExecution` at `internal/cli/mcp_search.go:102`. Field `Source` has type `normalize.SearchSource`.
  2. The `searchSource` type from `mcp_search.go` is NOT re-declared in `internal/service/search`. `SearchHit.Source` and `SearchExecution.Source` use `normalize.SearchSource` from `internal/service/normalize`. This is the E1 mitigation from 1.0b round-4 falsification.
  3. `decode.go` declares the following exported functions, each a byte-for-byte semantic port:
     - `func FilterSearchHitsByRepoRef(hits []SearchHit, repoRef core.ArtifactRef) []SearchHit` — port of `filterSearchHitsByRepoRef` at `internal/cli/mcp_search.go:280`.
     - `func FilterSearchRawByRepoRef(raw []byte, repoRef core.ArtifactRef) ([]byte, error)` — port of `filterSearchRawByRepoRef` at `internal/cli/mcp_search.go:309`.
     - `func DecodeSearchHits(raw []byte, nodeType string, source normalize.SearchSource, limit int) ([]SearchHit, error)` — port of `decodeSearchHits` at `internal/cli/mcp_search.go:375`.
     - `func MergeSearchHits(hits []SearchHit, maxResults int) ([]SearchResult, int)` — port of `mergeSearchHits` at `internal/cli/mcp_search.go:475`.
     - `func ScoreFromRank(rank int, limit int) int` — port of `scoreFromRank` at `internal/cli/mcp_search.go:543`.
     - `func SummarizeRaw(raw []byte, max int) string` — port of `summarizeRaw` at `internal/cli/mcp_search.go:555`.
  4. The following unexported helpers live in `decode.go`: `decodeSearchHitsAny`, `decodeSearchNodes`, `decodeSearchPayload`, `filterSearchNodeList`, `matchesSearchRepoRef`, `nestedMap`, `stringAnyField`, `buildSearchHits`, `repoBranchIDKey` (source: `internal/cli/mcp_search.go`, verified via Read this session).
  5. `decode_test.go` contains table-driven tests for exported functions. Test naming: `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` (same convention as 1.1.1 and 1.1.3). Coverage ≥ 90% for this cluster's contribution.
  6. `mage checkPkg ./internal/service/search` passes.

### Droplet 1.1.3 — Search executors + helpers + RawDQL op

- **State:** done
- **Paths:**
  - `internal/service/search/executor.go` (new — KeywordSearch executor, VectorSearch executor, EmbeddingPredicate, NormalizeKeywordFields, ValidateSearchNodeType, DgraphTypeForSearch, TrimOuterBraces, RawDQL op, service type definition)
  - `internal/service/search/executor_test.go` (new — table-driven tests)
- **Packages:** `internal/service/search`
- **Blocked by:** 1.1.2 (same-package compile-unit rule; also: executor depends on types and decoders from 1.1.2, and DQL builders from 1.1.1)
- **Acceptance:**
  1. A `Service` struct is declared with a single injected field matching hylla's hexagonal pattern (verified against `internal/ingest/activation/Service` and `internal/update/Service` via Hylla `hylla_node_full` this session):
     ```go
     // Service executes typed search operations against a StoragePort.
     type Service struct {
         storage ports.StoragePort
     }
     // NewService returns a Service backed by the given StoragePort.
     func NewService(storage ports.StoragePort) *Service
     ```
     `storage ports.StoragePort` is the only struct field — embedding for vector search is not injected at construction time; the pre-computed `[]float32` vector is a per-call parameter on `VectorSearch`. This API shape is marked **new, not yet in tree**.
  2. The following exported functions are declared and documented:
     - `func ValidateSearchNodeType(nodeType string) error` — port of `validateSearchNodeType` at `internal/cli/mcp_tools.go` (verified via Hylla: stdlib-only leaf). New, not yet in tree.
     - `func DgraphTypeForSearch(nodeType string) string` — port of `dgraphTypeForSearch` at `internal/cli/mcp_tools.go`. New, not yet in tree.
     - `func EmbeddingPredicate(field string) string` — port of `embeddingPredicate` at `internal/cli/mcp_tools.go`. Callers: only `executeVectorSearch` (verified via Hylla). New, not yet in tree.
     - `func NormalizeKeywordFields(fields []string, artifactScoped bool) ([]string, error)` — port of `normalizeKeywordFields` at `internal/cli/mcp_tools.go`. Caller: only `executeKeywordSearch` (verified via Hylla). New, not yet in tree.
     - `func TrimOuterBraces(query string) string` — port of `trimOuterBraces` at `internal/cli/mcp_search.go:466`. New, not yet in tree.
  3. The `Service` type exposes at minimum:
     - `func (s *Service) KeywordSearch(ctx context.Context, repoRef core.ArtifactRef, snapshot int64, query string, fields []string, visibilityMode, testMode, internalMode, idSearchMode, nodeType string, limit int) (SearchExecution, error)` — typed equivalent of `mcpServer.executeKeywordSearch` without enrichment checks. **New, not yet in tree.** `includeSummary` is derived internally via `normalize.ContainsString(fields, "summary")` (port of `mcp_search.go:136`; `normalize.ContainsString` at `internal/service/normalize/normalizers.go:46`). The method does NOT call `ensureQueryMetadata` — callers (Phase 2 CLI rewire) remain responsible for validating enrichment availability before passing `"summary"` in `fields`. Note: `storage` is accessed via the receiver field `s.storage`, not a per-call parameter.
     - `func (s *Service) VectorSearch(ctx context.Context, repoRef core.ArtifactRef, snapshot int64, field string, vector []float32, visibilityMode, testMode, internalMode, nodeType string, limit int) (SearchExecution, error)` — typed equivalent of `mcpServer.executeVectorSearch` without the embedding call. Accepts a pre-computed vector. **New, not yet in tree.** Caller computes the vector from queryText before calling. `storage` is accessed via `s.storage`.
     - `func (s *Service) RawDQL(ctx context.Context, query string, vars map[string]string) (json.RawMessage, error)` — guardrailed DQL pass-through. The `vars` map is accepted in `$`-prefixed form (the caller is responsible for prefixing; builder may optionally inline the normalization). `storage` is accessed via `s.storage`. **New, not yet in tree.**
  4. `executor_test.go` contains table-driven tests for exported leaf functions (`ValidateSearchNodeType`, `DgraphTypeForSearch`, `EmbeddingPredicate`, `NormalizeKeywordFields`, `TrimOuterBraces`). Integration tests for `KeywordSearch`/`VectorSearch`/`RawDQL` are opt-in (require live Dgraph) — unit test with a mock/stub `ports.StoragePort` is acceptable as the primary gate. Test naming: `TestFunc_State_Expected`.
  5. `mage checkPkg ./internal/service/search` passes; coverage ≥ 90%.

## Notes

### N.1 Sizing

- Droplet 1.1.1 (DQL builders): ~180 LOC production + ~120 LOC tests. 1 production file + 1 test file. Within atomic sizing.
- Droplet 1.1.2 (types + decoders): ~240 LOC production across 2 files + ~150 LOC tests. 2 production files + 1 test file. Acceptable (two production files per CLAUDE.md droplet-sizing rule for cross-file changes).
- Droplet 1.1.3 (executors): ~130 LOC production + ~100 LOC tests. 1 production file + 1 test file. Within atomic sizing.
- Total: ~550 LOC production. Well within sub-drop scope.

### N.2 Cut Rationale

Cut B (per-symbol-cluster) chosen over Cut A (per source file) because:
- The two source files have a logical cluster structure that does not align with per-file splitting:
  - `mcp_queries.go` contributes DQL builders (1.1.1 scope) AND artifact service symbols (1.2 scope) AND shared filter/traversal helpers (now in `scope/`) — splitting by source file would bundle 1.2-owned symbols into 1.1.
  - `mcp_search.go` contributes types/decoders (1.1.2 scope) AND executor methods (1.1.3 scope) — cleaner to separate.
- Cut B gives 3 atomic droplets with clear dependency ordering and no over-bundling.
- Cascade recursion (sub-sub-drops) not needed — all droplets are within atomic sizing.

### N.3 Cross-Droplet Design Decisions

1. **`searchSource` re-declaration avoided.** `types.go` uses `normalize.SearchSource` (from `internal/service/normalize`) for all `Source` fields. The `searchSource` type in `internal/cli/mcp_search.go` is NOT redeclared. This is the correct resolution of 1.0b round-4 falsification E1.

2. **`queryNeeds`/`detectQueryNeeds`/`containsField` NOT ported.** These are CLI-layer enrichment-check helpers. The typed search service does not perform enrichment validation. The `KeywordSearch` method derives `includeSummary` internally via `normalize.ContainsString(fields, "summary")` — a byte-port of `mcp_search.go:136` — rather than accepting it as a caller parameter. This eliminates the `fields`/`includeSummary` mismatch foot-gun identified in F-3. The method does NOT gate on enrichment availability; callers (Phase 2 CLI rewire) remain responsible for calling `ensureQueryMetadata` before passing `"summary"` in `fields`. This keeps `internal/service/search` pure: it runs queries against a StoragePort and decodes results; enrichment orchestration stays in `internal/cli`.

3. **`normalizeDQLVars` NOT ported.** Its only production caller is `handleDQLQuery` in `internal/cli/mcp_tools.go`. The `RawDQL` service op either accepts pre-normalized vars or the builder inlines the 20-LOC normalization logic as a private helper in `executor.go`.

4. **Package doc placement.** Package doc goes in `dql.go` (first droplet). Subsequent files use `package search` only.

5. **Pascal-case rename.** All ported symbols receive PascalCase exported names. The exact signature shapes in the Acceptance section are guidance; builder may adjust parameter ordering or naming as long as the acceptance criteria are met.

6. **Import discipline.** `internal/service/search` imports:
   - `internal/service/scope` — for `RepoScopeFilter`, `SnapshotVersionFilter`, `JoinFilterClauses`, `LatestVersionFilter`, `RepoRefValue`, `RepoBranchFilter`, `RootNodeFilter` (DQL primitives used by `KeywordSearchQuery`, `BuildVectorSearchRoot`).
   - `internal/service/normalize` — for `normalize.SearchSource`, `normalize.SearchSourceKeyword`, `normalize.SearchSourceVector`, `normalize.ContainsString` (used by `KeywordSearch` executor).
   - `internal/core` — for `core.ArtifactRef`.
   - `internal/ports` — for `ports.StoragePort`.
   - Standard library and `encoding/json` only. No import of `internal/cli` (hexagonal rule).

### N.4 L2-Walk Findings

Walk performed via Hylla `hylla_node_full` + Read this session.

**Within-1.1 residuals (E3-class — absorbed):** All symbols enumerated above trace to pure search-domain callers or are leaf functions with stdlib deps only.

**Cross-sub-drop residuals (E1/E2-class — escalated):**
- `mcpServer.embedQueryText` (in `internal/cli/mcp_ingest.go`): dep of `executeVectorSearch`. Resolution: typed `VectorSearch` service method accepts a pre-computed `[]float32` vector; embedding computation stays in the CLI handler layer (Phase 2 rewire). **Not a blocker for 1.1.**
- `mcpServer.ensureQueryMetadata` / `mcpServer.ensureVectorMetadata` (both in `internal/cli/mcp_tools.go`): deps of `executeKeywordSearch` / `executeVectorSearch`. Resolution: service methods accept pre-validated inputs; enrichment checks remain CLI-layer responsibility. **Not a blocker for 1.1.**
- `normalizeNodeFullDetailMode` + `nodeFullDetailModeNormal` / `nodeFullDetailModeRaw` constants (in `internal/cli/mcp_queries.go`): callers are in `handleNodeFull` only (NOT in search domain). Belong with sub-drop 1.5 (node service). **Not in 1.1 scope.**
- `normalizeDQLVars` (in `internal/cli/mcp_queries.go`): single production caller `handleDQLQuery`. Stays in `internal/cli`. **Not ported.**
- `detectQueryNeeds` / `containsField` / `queryNeeds` (in `internal/cli/mcp_queries.go`): single caller `handleDQLQuery`. Not search-service logic. **Not ported.**

**No unresolved cross-sub-drop residuals that block 1.1.**

### N.5 `_BLOCKERS.toml` Shape

```toml
# _BLOCKERS.toml — workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.1_SERVICE_SEARCH/
# Immediate-children sibling blocker ledger.
# Mirrors inline `Blocked by:` bullets in PLAN.md; PLAN.md is truth.

[[blockers]]
node = "1.1.2"
blocked_by = ["1.1.1"]
reason = "same-package compile unit — 1.1.1 must commit first"

[[blockers]]
node = "1.1.3"
blocked_by = ["1.1.2"]
reason = "executor depends on types/decoders from 1.1.2 and DQL builders from 1.1.1; same-package compile unit"
```

### N.6 Verification Target

Per-droplet verification: `mage checkPkg ./internal/service/search` (note `./` prefix — confirmed by 1.0b builder as required for `checkPkg`).
Drop-end: `mage check` from worktree root.
Coverage floor: ≥ 90% (per sub-drop 1.0/1.0b precedent — exceeds the 70% project hard floor).

### N.7 Pure-Additive Invariant

`internal/cli/mcp_search.go` and `internal/cli/mcp_queries.go` are NOT modified in sub-drop 1.1. The originals remain fully compilable. No callers in `internal/cli` are rewired until Phase 2 sub-drop 1.8. The new `internal/service/search/` package is purely additive — new files in a new directory.

## Hylla Feedback

Aggregated from R1 QA falsification + R2 planner pass. Entries reflect rebuild-MCP friction only.

**Entry 1 (from R1 falsification) — Snapshot staleness lag not surfaced in artifact metadata** (rebuild-MCP friction): Hylla `hylla_search_keyword` missed `normalize.ContainsString` + `normalize.NormalizeLimit` (exist in tree at `internal/service/normalize/normalizers.go:46` and `internal/service/normalize/limit.go:14` respectively) because snapshot 4 predates the 1.0b commit. The "@main resolves to latest ingest" contract is technically honored but the gap is invisible to agents — a reviewer has to cross-check filesystem against Hylla to confirm dependencies exist. **Suggestion:** expose `last_ingest_at` and `commits_since_ingest` (or `lag_vs_head`) in the artifact metadata response so agents can detect and report ingest lag automatically rather than via fallback-tool divergence.

**Entry 2 (from R1 falsification) — `hylla_refs_find` response shape** (rebuild-MCP friction): the response duplicates the ref list across multiple top-level keys (`response.data.root[0].refs`, `results`, and the `root` block). The dedupe count is buried in a nested `dedupe` object. For agents iterating quickly across many symbols, the triplicated payload creates parsing overhead. **Suggestion:** a flatter shape — one canonical `refs[]` list with a top-level `unique_count` integer — would reduce per-call cognitive load and round-trip latency in agent reasoning.

**Entry 3 (from R2 planner) — Private symbol lookup via `hylla_node_full` with bare tail-symbol ID** (rebuild-MCP friction): querying `hylla_node_full` with `node_id="internal/cli/mcp_queries.go::searchVisibilityFilter"` (path-scoped private symbol) returned empty. Snapshot staleness is the likely cause (private symbols in `mcp_queries.go` were not in snapshot 4). Fallback to direct `Read` found all three helpers immediately. **Suggestion:** when `hylla_node_full` returns empty for a private-symbol query, surface a hint indicating whether the miss is due to snapshot lag vs. symbol-not-found, so agents don't waste a retry on an ingestion-lag miss they should route directly to `Read`.
