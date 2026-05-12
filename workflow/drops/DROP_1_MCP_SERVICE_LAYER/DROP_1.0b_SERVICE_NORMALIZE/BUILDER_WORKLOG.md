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
