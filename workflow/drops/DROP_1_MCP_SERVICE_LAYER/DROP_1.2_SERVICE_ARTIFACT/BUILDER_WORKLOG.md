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

## Droplet 1.2.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-11
- **Files touched:**
  - `internal/service/artifact/overview.go` (new, 161 LOC)
  - `internal/service/artifact/overview_test.go` (new, 413 LOC after gofumpt)
  - `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/PLAN.md` (state: todo → in_progress → done)
  - `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/BUILDER_WORKLOG.md` (this file)
- **Mage targets run:**
  - `mage fix` (pass — gofumpt formatting)
  - `mage checkPkg ./internal/service/artifact` (pass — 16 tests, 90.1% coverage, vet + lint clean)
- **Pure-additive check:** `git diff --stat HEAD -- internal/cli/` → empty (no cli files touched)
- **Notes:**
  - All 7 symbols ported from their verified source locations. Source read directly via `Read` for all 4 JSON-mutation helpers in `mcp_tools.go` (Hylla `hylla_node_full` returned oversized payloads with `detail_mode=raw` — file was read directly as fallback).
  - `core.LLMCostSummary` struct verified: fields are `LatestRun` and `Lineage` (json: `"latest_run"`, `"lineage"`), each a `RunCostTotals`. `IsZero()` checks `SummaryCalls == 0` etc. Test JSON corrected accordingly.
  - `TestBuildOverviewQuery_Metadata` assertion corrected: `"summary"` appears in `"summary_available"` and `"llm_cost_summary"` metadata fields, so the standalone-field check uses a line-by-line comparison instead of `strings.Contains`.
  - `stubStorage` implements all 37 methods of `ports.StoragePort` (verified from `internal/ports/storage.go`).
  - `mage fix` was needed once after the initial `Write` — gofumpt required separation between consecutive method declarations.
  - Coverage: initial run 80.3%; added 3 branch-coverage tests (nested `data` block, invalid JSON, error path for bad `llm_cost_summary`); final 90.1%.
  - `indentForNestedField` remains private — sole production caller is `BuildOverviewQuery` in the same file.
  - `decodeStoredLLMCostSummary` placed in `overview.go` as package-private shared helper per design decision (1.2.2 and 1.2.3 access it as same-package private).

### Hylla Feedback

- **`hylla_node_full` with `detail_mode=raw` returns oversized payloads (53K+ tokens) for functions with standard library callers.**

## Droplet 1.2.2 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-11
- **Files touched:**
  - `internal/service/artifact/metadata.go` (new, 110 LOC)
  - `internal/service/artifact/metadata_test.go` (new, 230 LOC)
  - `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/PLAN.md` (state: todo → in_progress → done)
  - `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/BUILDER_WORKLOG.md` (this file)
- **Mage targets run:**
  - `mage fix` (pass — gofumpt formatting)
  - `mage checkPkg ./internal/service/artifact` (pass — 43 tests, 92.2% coverage, vet + lint clean)
- **Pure-additive check:** `git diff --stat HEAD -- internal/cli/` → empty (no cli files touched)
- **Notes:**
  - All source symbols verified via Hylla `hylla_node_full(detail_mode=summary)` before any authoring. Struct content (27 fields) confirmed from Hylla `content` field. Function body for `normalizeRepoMetadataItem` obtained from Hylla `content` field — exact field-by-field copy without needing a file read fallback.
  - `core.ArtifactMetadata` fields verified: `EnrichmentStatus` is type `core.EnrichmentStatus` (requires `string()` cast), timestamps are `time.Time` (zero check via `.IsZero()`), `LLMCostSummary` is a `string` (decoded via `decodeStoredLLMCostSummary`).
  - `LoadArtifactMetadata` returns `(core.ArtifactMetadata, bool, error)` — the `bool` not-found path produces a wrapped sentinel error in `ExecuteMetadata`.
  - `metadataTestStorage` embeds `*stubStorage` and overrides `LoadArtifactMetadata` via a function field, avoiding any modification of `overview_test.go`.
  - RED confirmed: `mage checkPkg` with only `metadata_test.go` present → `undefined: NormalizeMetadataItem` vet error. GREEN: all 43 tests pass after `metadata.go` written.
  - Coverage: 92.2% (exceeds 90% AC and 70% hard floor).

### Hylla Feedback

- `hylla_node_full(detail_mode=summary)` on `repoMetadataItem` and `normalizeRepoMetadataItem` returned the full `content` field verbatim — no file read fallback needed. This is the correct query shape for 1.2.2 (no `detail_mode=raw` used, per 1.2.1 lesson).
- `hylla_node_full(detail_mode=summary)` on `core.ArtifactMetadata`, `core.LLMCostSummary`, `core.RunCostTotals`, and `core.LLMCostSummary.IsZero` all answered cleanly via Hylla `content` field.
- Zero Hylla misses this round — `detail_mode=summary` was sufficient for all Go struct and function content retrieval. Query: `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/cli/normalizeRepoOverviewPayload", detail_mode=raw)`. Missed because: `external_docs` embeds full Godoc for every stdlib symbol referenced (json, strings, fmt, etc.), ballooning the response to 132K characters. Worked via: direct `Read` of `internal/cli/mcp_tools.go` at the relevant line ranges. Suggestion: add `detail_mode=concise` (or make `detail_mode=summary` drop `external_docs` + `dependency_relations_*` JSON-string blobs while retaining `content`, `code.depends_on`, and `callers`). This was the same ergonomic issue logged in the PLAN.md Hylla Feedback section (entry 2) — confirming it is reproducible and load-bearing friction.

## Droplet 1.2.3 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-11
- **Files touched:**
  - `internal/service/artifact/list.go` (new, 233 LOC)
  - `internal/service/artifact/list_test.go` (new, 390 LOC)
  - `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/PLAN.md` (state: todo → in_progress → done)
  - `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/BUILDER_WORKLOG.md` (this file)
- **Mage targets run:**
  - `mage checkPkg ./internal/service/artifact` (pass — 74 tests, 93.1% coverage, vet + lint clean)
- **Pure-additive check:** `git diff --stat HEAD -- internal/cli/` → empty (no cli files touched)
- **Notes:**
  - All 9 symbols verified via Hylla `hylla_node_full(detail_mode=normal)` before authoring. Function bodies for `decodeRepoListMetadata`, `decodeRepoListProjectFallback`, `queryRepoMetadataRows`, and `artifactBranchKey` obtained from Hylla `content` field verbatim.
  - `handleRepoList` source read via `Read` at `mcp_tools.go:521-578` to confirm fallback-replace semantics (not merge), 3-tuple sort `(ArtifactRef, Branch, Source)`, and truncate-to-limit behavior.
  - `buildRepoListProjectFallbackQuery` source confirmed at `mcp_queries.go:399` — calls `latestVersionFilter()` which maps to `scope.LatestVersionFilter()` in the service layer.
  - `repoListMetadataRow` struct confirmed as 20 fields (all strings + int64 + bool), `LLMCostSummary` stored as string in Dgraph.
  - Test collision avoided: `overview_test.go` already defines `stubStorage` with a `queryFn` function field. Tests use closure-based `queryFn` injection rather than additional wrapper types.
  - First iteration RED was compile error (undefined symbols). First RED→GREEN run had 1 failure: `TestDecodeListMetadata_DecodesLLMCostSummary` used `{"total_cost":0.01}` — not a real `core.LLMCostSummary` field. Fix: use `{"latest_run":{"summary_calls":1}}` which matches the actual struct shape and makes `IsZero()` return false.
  - Coverage: 93.1% (exceeds 90% AC).
  - `ExecuteList` nil-storage path is handled by `queryMetadataRows` returning an error, so no explicit nil-check is needed in `ExecuteList` itself; the test verifies this path.

### Hylla Feedback

- `hylla_node_full(detail_mode=normal)` on all 9 source symbols returned `content` verbatim — no file-read fallbacks required for function bodies. The pattern from droplet 1.2.1 (`detail_mode=raw` is bloated; `detail_mode=normal` is sufficient) confirmed to hold here as well.
- `core.LLMCostSummary` and `core.RunCostTotals` structs returned cleanly from Hylla; discovering the actual JSON field names required the `content` field from `hylla_node_full` — worked well.
- One ergonomic note: when a test uses a struct literal to verify field count (compile-time check), Hylla cannot return the struct's exact field list unless `content` is present. `detail_mode=normal` returned `content` for all structs queried — this worked well. No miss to log.
