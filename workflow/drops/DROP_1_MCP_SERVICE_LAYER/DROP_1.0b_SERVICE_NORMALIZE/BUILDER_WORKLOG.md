# DROP_N — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet 1.0b.1 — Round 1

- **Builder agent:** go-builder-agent (claude-sonnet-4-6)
- **Started:** 2026-05-11
- **Verdict:** complete

### Files touched

- `internal/service/normalize/normalize.go` — new, 80 lines (package doc + `SearchSource` type + `SearchSourceKeyword`/`SearchSourceVector` constants + `NormalizeSearchTypes` function with Godoc)
- `internal/service/normalize/normalize_test.go` — new, 130 lines (table-driven `TestNormalizeSearchTypes_Variants_ReturnsExpected` with 9 subtests + helper)
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0b_SERVICE_NORMALIZE/PLAN.md` — droplet 1.0b.1 state `todo` → `in_progress` → `done`
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0b_SERVICE_NORMALIZE/BUILDER_WORKLOG.md` — this round appended

### Mage targets run

- `mage checkPkg ./internal/service/normalize` — **pass** (all stages green)
  - Format: gofumpt passed
  - Vet: passed
  - Lint: passed
  - Tests: 10 tests, 10 passed, 0 failed
  - Coverage: **95.5%** (≥ 90% sub-drop target, ≥ 70% project hard floor)

Pure-additive check: `git diff --stat HEAD -- internal/cli/` → empty (no cli/ files touched).

### Design notes

- **Argument format discovery:** PLAN.md says `mage checkPkg internal/service/normalize` but `go vet` treats bare paths as stdlib-relative. Correct syntax is `mage checkPkg ./internal/service/normalize` (with `./` prefix), confirmed from sub-drop 1.0 `BUILDER_WORKLOG.md` round-2 evidence (`mage checkPkg ./internal/service/scope`). The `vetPackages` helper in `magefile.go:858-863` passes the string directly to `go vet` with no prefix normalization.
- **Byte-for-byte port:** `NormalizeSearchTypes` is an exact semantic port of `normalizeSearchTypes` at `internal/cli/mcp_tools.go:1625-1659`. Control flow, error messages, and the `string(SearchSourceKeyword)` / `string(SearchSourceVector)` switch case pattern are preserved verbatim. The only changes are: symbol visibility (private → exported); constant references updated to use new exported names.
- **Type declaration:** `searchSource` in `mcp_search.go` is `type searchSource string` (defined type, not alias). Preserved as `type SearchSource string` — defined type, not `type SearchSource = string`. The AC spec correctly says `type SearchSource string`.
- **Test coverage:** 9 test cases cover all branches in the inference path (empty requested + keyword/vector/both/neither) and the validation path (dedup, normalize case+whitespace, unknown value, whitespace-only value). 95.5% coverage; the remaining 4.5% is the `len(types) == 0` guard at line 66 which is unreachable in the current switch structure (whitespace-only gets caught by `default:` as "unknown" before the empty check), but the check is preserved from the source-of-truth and is correct defensive code.
- **`containsSubstr` helper:** Added in test file to check error message substrings without importing `strings` in the `_test` package. Pure stdlib, no external deps.
- **No `internal/cli` imports:** `normalize.go` imports only `fmt` and `strings`. Confirmed by successful `go vet` pass.

### Hylla Feedback

- **Miss (magefile `checkPkg` argument format):** Attempted `hylla_search_keyword(query="checkPkg mage target")` to discover the correct `mage checkPkg` argument syntax. Returned unrelated results (activation, storage, TUI nodes). Magefile is not a regular Go file (build-tagged `//go:build mage`) and is not indexed by Hylla. Worked via: `Read(magefile.go, offset=487, limit=50)` to find `CheckPkg` implementation directly, then confirmed `./ ` prefix requirement from sub-drop 1.0 `BUILDER_WORKLOG.md`. Suggestion (rebuild-MCP friction): Hylla should expose a way to search build automation files (magefile, Makefile, scripts) as a separate index category — or at minimum the `hylla_search` response for non-Go-file queries should note "Hylla indexes Go files only; for build automation, read the file directly."

## Droplet 1.0b.2 — Round 1

- **Builder agent:** go-builder-agent (claude-sonnet-4-6)
- **Started:** 2026-05-11
- **Verdict:** complete

### Files touched

- `internal/service/normalize/limit.go` — new, 26 lines (`NormalizeLimit` with Godoc)
- `internal/service/normalize/limit_test.go` — new, 109 lines (table-driven `TestNormalizeLimit_Variants_ReturnsExpected` with 8 subtests)
- `internal/service/normalize/normalizers.go` — new, 54 lines (`NormalizeNodeType`, `NormalizeEmbeddingField`, `ContainsString` with Godoc)
- `internal/service/normalize/normalizers_test.go` — new, 170 lines (three table-driven tests: `TestNormalizeNodeType_Variants_ReturnsExpected` 5 cases, `TestNormalizeEmbeddingField_Variants_ReturnsExpected` 7 cases, `TestContainsString_Variants_ReturnsExpected` 7 cases)
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0b_SERVICE_NORMALIZE/PLAN.md` — droplet 1.0b.2 state `todo` → `in_progress` → `done`
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0b_SERVICE_NORMALIZE/BUILDER_WORKLOG.md` — this round appended

### Mage targets run

- `mage checkPkg ./internal/service/normalize` — **pass** (all stages green; cumulative across package, now including 1.0b.1 + 1.0b.2 artifacts)
  - Format: gofumpt passed
  - Vet: passed
  - Lint: passed
  - Tests: 41 tests, 41 passed, 0 failed (31 new from this droplet + 10 from 1.0b.1)
  - Coverage: **97.6%** (≥ 90% sub-drop target, ≥ 70% project hard floor)

Pure-additive check: `git diff --stat HEAD -- internal/cli/` → empty (no cli/ files touched).

### Design notes

- **Byte-for-byte port confirmed:** All four functions are exact semantic ports with visibility as the only change. Source reads confirmed before writing: `normalizeLimit` at `mcp_queries.go:261-273`, `normalizeNodeType` at `mcp_tools.go:1577-1584`, `normalizeEmbeddingField` at `mcp_tools.go:1661-1670`, `containsString` at `mcp_tools.go:1813-1821`.
- **TDD red-green confirmed:** Tests written before implementations; `mage checkPkg` confirmed compile failure (undefined symbols) before implementations were written, then all 41 tests passed after implementation.
- **`NormalizeEmbeddingField` valid values:** Inline `switch` over `"summary"`, `"content"`, `"docstring"` — no const block in source; straightforward enum-in-switch. Returns `""` for all other inputs including empty string. Tests cover all 3 valid values + invalid + empty + case-normalization + whitespace-trimming.
- **`NormalizeNodeType` vs `validateSearchNodeType`:** The source `normalizeNodeType` does NOT validate against any enum — it just lowercases/trims and falls back on empty. A separate `validateSearchNodeType` function in the source enforces the four-value enum. The port faithfully replicates the non-validating behavior; Godoc documents this explicitly so callers know validation is separate.
- **No stdlib imports beyond `fmt`/`strings`:** `limit.go` imports only `fmt`; `normalizers.go` imports only `strings`. Zero internal-package deps confirmed by vet pass.
- **Test coverage note:** 97.6% cumulative across the full package (10 from 1.0b.1 + 31 new). The slight gap from 100% is the same `len(types) == 0` guard in `NormalizeSearchTypes` noted in the 1.0b.1 worklog — it is unreachable in the current switch structure and is preserved from the source-of-truth as correct defensive code.

### Hylla Feedback

None — task touched only files in `internal/service/normalize`. All source-of-truth lookups used direct `Read` calls on known file paths (per evidence order: non-Go files + files changed since last ingest go directly to Read). No Hylla queries were needed or attempted for this droplet.

## Droplet 1.0b.3 — Round 1

- **Builder agent:** go-builder-agent (claude-sonnet-4-6)
- **Started:** 2026-05-11
- **Verdict:** complete

### Files touched

- `internal/service/normalize/graph_refs.go` — new, 40 lines (`DedupeStringList` + `NormalizedGraphRefs` with Godoc)
- `internal/service/normalize/graph_refs_test.go` — new, 125 lines (table-driven `TestDedupeStringList_Variants_ReturnsExpected` 6 cases + `TestNormalizedGraphRefs_Variants_ReturnsExpected` 6 cases; both use `t.Parallel()` at outer and inner levels)
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0b_SERVICE_NORMALIZE/PLAN.md` — droplet 1.0b.3 state `todo` → `in_progress` → `done`
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0b_SERVICE_NORMALIZE/BUILDER_WORKLOG.md` — this round appended

### Mage targets run

- `mage fix` — gofumpt auto-format applied to test file before mage checkPkg
- `mage checkPkg ./internal/service/normalize` — **pass** (all stages green; cumulative across package, now including 1.0b.1 + 1.0b.2 + 1.0b.3 artifacts)
  - Format: gofumpt passed
  - Vet: passed
  - Lint: passed
  - Tests: 55 tests, 55 passed, 0 failed (14 new from this droplet + 41 from 1.0b.1+1.0b.2)
  - Coverage: **98.3%** (≥ 90% sub-drop target, ≥ 70% project hard floor)

Pure-additive check: `git diff --stat HEAD -- internal/cli/` → empty (no cli/ files touched).

### Design notes

- **TDD red-green confirmed:** Test file written first; `mage checkPkg` confirmed compile failure (`undefined: normalize.DedupeStringList`) before implementation. All 55 tests passed after implementation.
- **Byte-for-byte port confirmed:** Both functions are exact semantic ports of `dedupeStringList` (lines 3724-3740) and `normalizedGraphRefs` (lines 3711-3722) in `internal/cli/tui_adapter.go`. Only change is symbol visibility (private → exported) and `dedupeStringList` call updated to `DedupeStringList` (same package, no qualifier needed).
- **Intra-group dep:** `NormalizedGraphRefs` calls `DedupeStringList` directly (no package qualifier — same package). `DedupeStringList` was implemented first as the leaf callee; `NormalizedGraphRefs` implemented second as the caller.
- **`DedupeStringList` return on empty/nil input:** Returns `[]string{}` (non-nil empty slice from `make([]string, 0, 0)`). Tests use `len(got) == 0` comparison for these cases, not nil-equality, matching the actual return value.
- **`NormalizedGraphRefs` nil return:** Source returns literal `nil` (not `[]string{}`). Tests for "empty list with empty default" and "whitespace-only default" cases assert `got != nil` after result check — `nil` is the exact return value.
- **gofumpt auto-format:** Initial test file had a multi-space field alignment in the struct literal (`name  string` / `input []string` / `want  []string`). `mage fix` removed the extra spaces to single-space alignment. Production file passed gofumpt on first write.
- **No `internal/cli` imports:** `graph_refs.go` imports only `strings`. Confirmed by successful vet pass.

### Hylla Feedback

- **Hylla hit (test shape via `hylla_node_full`):** Both reference test functions (`TestDedupeStringList` and `TestNormalizedGraphRefs`) were located via `hylla_search_keyword` with `test_mode=include_tests`, then their full body was retrieved via `hylla_node_full`. The `content` field returned the exact test body verbatim. This was a successful Hylla-first lookup — no fallback to Read needed for the reference tests.
- **Miss (test_mode default hides test functions):** First `hylla_search_keyword` call without `test_mode=include_tests` returned zero results for `TestDedupeStringList`. Adding `test_mode=include_tests` immediately found both functions. The default `hide_tests` mode silently omits test functions with no indication in the response that relevant results were filtered. Suggestion (rebuild-MCP friction): when a keyword query returns zero results and the query terms are plausibly test function names (e.g. start with `Test`), the response should hint that results may be hidden by `test_mode=hide_tests` and suggest adding `test_mode=include_tests`.
