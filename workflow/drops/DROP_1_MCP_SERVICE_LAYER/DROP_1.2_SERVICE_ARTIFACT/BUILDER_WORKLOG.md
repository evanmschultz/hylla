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

- **`hylla_node_full` with `detail_mode=raw` returns oversized payloads (53K+ tokens) for functions with standard library callers.** Query: `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/cli/normalizeRepoOverviewPayload", detail_mode=raw)`. Missed because: `external_docs` embeds full Godoc for every stdlib symbol referenced (json, strings, fmt, etc.), ballooning the response to 132K characters. Worked via: direct `Read` of `internal/cli/mcp_tools.go` at the relevant line ranges. Suggestion: add `detail_mode=concise` (or make `detail_mode=summary` drop `external_docs` + `dependency_relations_*` JSON-string blobs while retaining `content`, `code.depends_on`, and `callers`). This was the same ergonomic issue logged in the PLAN.md Hylla Feedback section (entry 2) — confirming it is reproducible and load-bearing friction.
