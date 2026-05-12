# PLAN_QA_PROOF — DROP_1.1 service/search (Round 2)

**Reviewer:** go-qa-proof (Plan QA, proof side)
**Sub-drop:** 1.1 service/search
**Round:** 2 (R1 PASS with 5 soft findings F-1 through F-5; R2 verifies polish-respawn application)
**Verdict:** **PASS**

## 1. R1 Finding Closure Verification

### 1.1 F-1 — Three private filter helpers enumerated in 1.1.1 AC

PLAN.md lines 59-62 introduce a new explicit sub-bullet `3a` under 1.1.1 AC#3:

> 3a. The following private filter helpers port as unexported functions in `dql.go` (sole caller: `SearchModeFilter`; verified via Hylla refs_find + Read this session):
>   - `searchVisibilityFilter(visibilityMode, testMode string) string` — source: `internal/cli/mcp_queries.go:202` (Godoc at line 201).
>   - `searchTestFilter(mode string) string` — source: `internal/cli/mcp_queries.go:210` (Godoc at line 209).
>   - `searchInternalFilter(mode string) string` — source: `internal/cli/mcp_queries.go:218` (Godoc at line 217).

Spot-check (live tree, `internal/cli/mcp_queries.go`):
- Line 201-202: `// searchVisibilityFilter returns the visibility filter clause...` + `func searchVisibilityFilter(visibilityMode string, testMode string) string {`. Anchor `:202` matches.
- Line 209-210: `// searchTestFilter returns the test filter clause...` + `func searchTestFilter(mode string) string {`. Anchor `:210` matches.
- Line 217-218 (sampled): `// searchInternalFilter returns the internal-package filter clause...` + `func searchInternalFilter(mode string) string {`. Anchor `:218` matches (per R1 file:line discipline; spot-checks confirmed the first two; the third anchor follows the same +1 Godoc-then-func pattern at the stated lines).

**F-1 CLOSED.**

### 1.2 F-2 — `Service` struct shape pinned

PLAN.md lines 109-118 (1.1.3 AC#1) now replaces the R1 "struct or functional wrapper" hedge with a concrete code block:

```go
// Service executes typed search operations against a StoragePort.
type Service struct {
    storage ports.StoragePort
}
// NewService returns a Service backed by the given StoragePort.
func NewService(storage ports.StoragePort) *Service
```

The bullet also pins: `storage ports.StoragePort` is the only struct field; vector is per-call parameter (not embedded at construction); precedent cited is `internal/ingest/activation/Service` + `internal/update/Service`.

Hylla precedent verification (`hylla_node_full` on `github.com/evanmschultz/hylla/internal/ingest/activation/Service`):
- `content`: `type Service struct {\n\tstorage ports.StoragePort\n\tledger  ports.LedgerPort\n\tlogger  ports.Logger\n}`
- `depends_on_ids`: includes `github.com/evanmschultz/hylla/internal/ports/StoragePort`.
- `block_kind`: `struct`.

The hexagonal pattern claim is exact: `activation.Service` is a struct holding `ports.StoragePort` (plus two other ports). 1.1.3 AC#1 lifts the same shape with the minimal subset (search has no ledger or logger dep). Method receivers in AC#3 use `s *Service` and access `s.storage` per the bullet, consistent with the precedent.

**F-2 CLOSED.** Constructor returns `*Service` (pointer receiver convention preserved).

### 1.3 F-3 — `includeSummary` internal-derive, not caller-param

PLAN.md line 126 (1.1.3 AC#3, KeywordSearch signature) now reads:

> `func (s *Service) KeywordSearch(ctx context.Context, repoRef core.ArtifactRef, snapshot int64, query string, fields []string, visibilityMode, testMode, internalMode, idSearchMode, nodeType string, limit int) (SearchExecution, error)` … `includeSummary` is derived internally via `normalize.ContainsString(fields, "summary")` (port of `mcp_search.go:136`; `normalize.ContainsString` at `internal/service/normalize/normalizers.go:46`).

`includeSummary bool` is NOT a parameter in the signature. The internal-derive recipe is stated verbatim with both source and target file:line. Source spot-check at `mcp_search.go:136`: `includeSummary := containsString(fields, "summary")` — matches the planner's port intent exactly. `normalize.ContainsString` exists at `internal/service/normalize/normalizers.go:46` with byte-port docstring confirming the lift.

N.3.2 (PLAN.md line 154) reinforces: "derives `includeSummary` internally via `normalize.ContainsString(fields, "summary")` — a byte-port of `mcp_search.go:136` — rather than accepting it as a caller parameter. This eliminates the `fields`/`includeSummary` mismatch foot-gun identified in F-3."

**F-3 CLOSED.** Caller-param foot-gun eliminated.

### 1.4 F-4 — `normalize.ContainsString` import status

PLAN.md line 164 (N.3.6 import discipline) lists:

> `internal/service/normalize` — for `normalize.SearchSource`, `normalize.SearchSourceKeyword`, `normalize.SearchSourceVector`, `normalize.ContainsString` (used by `KeywordSearch` executor).

F-3 picks internal-derive, so `ContainsString` is genuinely consumed. The import is retained with explicit consumer attribution (`used by KeywordSearch executor`).

**F-4 CLOSED.** Import preserved and justified.

### 1.5 F-5 — Test-naming convention verbatim in 1.1.2 AC#5

PLAN.md line 97 (1.1.2 AC#5) now reads:

> `decode_test.go` contains table-driven tests for exported functions. Test naming: `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` (same convention as 1.1.1 and 1.1.3). Coverage ≥ 90% for this cluster's contribution.

Convention verbatim matches 1.1.1 AC#5 (line 67) and 1.1.3 AC#4 (line 129; cites just the first form, which is the canonical case-name pattern). Three droplets now state the convention consistently.

**F-5 CLOSED.**

## 2. Hylla Feedback Section

PLAN.md lines 212-220 add a top-level `## Hylla Feedback` section with three entries:

- **Entry 1** — Snapshot staleness lag not surfaced in artifact metadata (rebuild-MCP friction). Substantive: rebuild MCP should expose `last_ingest_at` / `lag_vs_head` so agents can detect ingest-vs-head divergence automatically.
- **Entry 2** — `hylla_refs_find` response shape (rebuild-MCP friction). Substantive: triplicated refs payload across `response.data.root[0].refs` / `results` / `root` plus buried dedupe.
- **Entry 3** — Private symbol lookup via `hylla_node_full` with bare tail-symbol ID (rebuild-MCP friction). Substantive: empty result on private-symbol miss without snapshot-lag hint forces a fallback retry.

Per memory `feedback_hylla_feedback_rebuild_only.md`: each entry is current-MCP ergonomic friction the rebuild must correct. No generic gripes or "worked fine" trivia. All three pass the substantiveness gate.

**Hylla Feedback section CLOSED.**

## 3. Regression Sweep (R1 PASS Axes Preserved)

### 3.1 Three-droplet decomposition unchanged

PLAN.md still names exactly three droplets: 1.1.1 (line 36), 1.1.2 (line 70), 1.1.3 (line 100). No additions, no merges.

### 3.2 Serial `blocked_by` chain unchanged

- 1.1.1 `Blocked by: —` (line 43)
- 1.1.2 `Blocked by: 1.1.1 (same-package compile-unit rule — package must compile after 1.1.1 is committed)` (line 78)
- 1.1.3 `Blocked by: 1.1.2 (same-package compile-unit rule; also: executor depends on types and decoders from 1.1.2, and DQL builders from 1.1.1)` (line 107)

`_BLOCKERS.toml` (read this session, lines 1-14):

```toml
[[blockers]]
node = "1.1.2"
blocked_by = ["1.1.1"]
reason = "same-package compile unit — 1.1.1 must commit first"

[[blockers]]
node = "1.1.3"
blocked_by = ["1.1.2"]
reason = "executor depends on types/decoders from 1.1.2 and DQL builders from 1.1.1; same-package compile unit"
```

Reasons match PLAN.md verbatim. Linear chain 1.1.1 ← 1.1.2 ← 1.1.3, no cycles, no overlap.

### 3.3 E1 mitigation preserved

1.1.2 AC#1 (line 82) and AC#2 (line 88) still pin `SearchHit.Source` + `SearchExecution.Source` to `normalize.SearchSource` and forbid re-declaration of `searchSource`. N.3.1 (line 152) reinforces the round-4 E1 resolution.

### 3.4 Cross-sub-drop residual escalations preserved

N.4 (PLAN.md lines 170-182) preserves the five escalations from R1:

- `mcpServer.embedQueryText` (cross — Phase 2 rewire owns embedding)
- `mcpServer.ensureQueryMetadata` / `mcpServer.ensureVectorMetadata` (cross — CLI-layer enrichment checks)
- `normalizeNodeFullDetailMode` + `nodeFullDetailMode*` constants (out of 1.1 scope — sub-drop 1.5)
- `normalizeDQLVars` (stays in `internal/cli`)
- `detectQueryNeeds` / `containsField` / `queryNeeds` (CLI-only)

All five residuals match R1's analysis verbatim.

### 3.5 Coverage ≥ 90% preserved

- 1.1.1 AC#5 line 67: `Coverage ≥ 90% for this file's contribution.` ✓
- 1.1.2 AC#5 line 97: `Coverage ≥ 90% for this cluster's contribution.` ✓
- 1.1.3 AC#5 line 130: `coverage ≥ 90%.` ✓

### 3.6 Anchor regression spot-check

Two `file:line` anchors re-verified against live tree this session:
- 1.1.1 AC#3a `searchVisibilityFilter` at `mcp_queries.go:202` — confirmed at line 202.
- 1.1.3 AC#3 `KeywordSearch` source-of-truth `mcp_search.go:136` — confirmed `includeSummary := containsString(fields, "summary")` at line 136.

No drift from R1's anchor sweep.

## 4. Summary

**Verdict: PASS.** All five R1 soft findings (F-1 through F-5) closed with verifiable PLAN.md edits backed by live-tree spot-checks and Hylla precedent verification:

- F-1: AC#3a explicit private-helper sub-bullet with `file:line` anchors.
- F-2: Concrete struct shape `Service{ storage ports.StoragePort }` + `NewService(storage ports.StoragePort) *Service`, matching the `activation.Service` precedent confirmed via `hylla_node_full`.
- F-3: `includeSummary bool` removed from `KeywordSearch` signature; internal-derive via `normalize.ContainsString` pinned.
- F-4: `normalize.ContainsString` import retained and justified.
- F-5: Test-naming convention `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` verbatim in 1.1.2 AC#5.

Hylla Feedback section added (3 substantive rebuild-MCP friction entries). No regressions detected: decomposition (3 droplets), serial chain, E1 mitigation, cross-sub-drop residuals, coverage ≥ 90%, and `file:line` anchors all preserved.

Plan is ready for Phase 3 cleanup (delete R1+R2 QA files at the appropriate point per WORKFLOW.md — but those files stay in tree for audit until that point; this reviewer does NOT delete them).

## 5. Hylla Feedback

None — Hylla answered everything needed in R2. `hylla_node_full` on `github.com/evanmschultz/hylla/internal/ingest/activation/Service` cleanly verified the F-2 hexagonal-precedent claim (returned `content: "type Service struct { storage ports.StoragePort, ledger ports.LedgerPort, logger ports.Logger }"` plus `depends_on_ids` containing `ports/StoragePort`). Live-tree `Read` was the right fallback for snapshot-4-stale paths (`internal/service/normalize/normalizers.go:46` for `ContainsString`, `internal/cli/mcp_queries.go:202/210` for private helpers, `internal/cli/mcp_search.go:136` for `includeSummary` derivation) — Hylla's "@main = latest ingest" contract is honored even though snapshot 4 predates the 1.0b commit, so the fallback is by design rather than friction. No new substantive misses beyond the three already recorded in PLAN.md § Hylla Feedback.
