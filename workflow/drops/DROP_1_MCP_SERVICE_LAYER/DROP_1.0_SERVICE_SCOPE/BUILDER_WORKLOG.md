# DROP_1.0 — Builder Worklog

Append a `## Droplet 1.0.M — Round K` section per build attempt. See `../../WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

<No builder rounds yet — L2 planner decomposition pending.>

## Droplet 1.0.1 — Round 1

- **Builder agent:** go-builder-agent (claude-opus-4-7[1m])
- **Started:** 2026-05-09
- **Verdict:** blocked (production code complete + tests written; verification gated by pre-existing project-wide gofumpt drift on files outside this droplet's scope)

### Files touched

- `internal/service/scope/field.go` — new, 60 lines (package doc + `StringField` + `BoolField` exports).
- `internal/service/scope/field_test.go` — new, 188 lines (table-driven tests covering both exports).
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/PLAN.md` — droplet 1.0.1 state `todo` → `in_progress`.

### Mage targets run

- `mage -l` — discovered `checkPkg` as the canonical per-package verification target.
- `mage checkPkg ./internal/service/scope` — **failed** at the `Format` stage. Failure cause is **pre-existing** project-wide gofumpt drift on files outside this droplet's scope:
  - `internal/adapters/storage/dgraph/storage.go`
  - `internal/cli/activation_helpers.go`
  - `internal/cli/mcp.go`
  - `internal/cli/mcp_tools.go` (FORBIDDEN by sub-drop 1.0 N.7 invariant)
  - `internal/cli/repo_source.go`
  - `internal/cli/run_cost_log.go`
  - `internal/cli/tui/chat.go`
  - `internal/cli/tui/repo_delete_screen.go`
  - `internal/cli/tui/update_screen.go`

  `magefile.go:830-855` shows `fmtCheck` runs `goFiles(".")` (project-wide) before per-package vet/lint/test. There is no narrower verification target. `mage fix` (`magefile.go:161-178`) would gofumpt-write all listed files including the N.7-forbidden `internal/cli/mcp_tools.go`. `git diff --stat HEAD -- internal/` confirms my round touched only `internal/service/scope/`; the drift was in tree before this round started (visible at `HEAD = 5404d25`).

### Design notes

- `field.go` declares `package scope` and carries the package doc comment per the AC bullet (one paragraph summarizing the package as the shared scope-resolution helpers, traversal-scope constants, and DQL filter primitives extracted from `internal/cli`).
- `StringField` and `BoolField` are byte-for-byte ports of the lowercase `stringField` / `boolField` private helpers at `internal/cli/mcp_nav.go:127-155`. The Godoc comments make the lossy-but-permissive `fmt.Sprint` fallback explicit so future readers do not "fix" what looks like a bug.
- The `default:` arm of `BoolField` is exercised in the test matrix via `json.Number("1")` (returns `false`), `int(0)` (returns `false`), and a custom struct value (returns `false` because `fmt.Sprint` of an unexported-fielded struct does not stringify to "true"). A struct that printed exactly "true" via a `String()` method would return `true`, which mirrors the source semantics — that case is documented in the `BoolField` Godoc rather than added to the test matrix to avoid baking "Stringer trick" into the contract.
- The test file uses `t.Parallel()` at both the outer test and inner subtest level per CLAUDE.md § Tests "behavior-oriented assertions" + project pattern.
- Test naming follows `TestFunc_State_Expected` per CLAUDE.md § Tests (`TestStringField_Variants_ReturnsExpected`, `TestBoolField_Variants_ReturnsExpected`).
- No imports beyond `fmt` + `strings` in `field.go`; tests add `encoding/json` for `json.Number` cases. No `core` dependency, confirming `field.go` is the dependency leaf of the package per parent N.3.

### Coverage

- Unable to measure — `mage checkPkg` blocked at the Format stage before reaching the Tests stage. Test surface (~14 `StringField` cases + ~14 `BoolField` cases) is structured to exercise every branch of both functions including the `default:` arms; expected coverage is 100% line on `field.go` once the gofumpt block clears.

### Hylla Feedback

- `hylla_search_keyword` with `query="stringField boolField"` (space-separated) returned zero results even though both symbols exist as private functions in `internal/cli/mcp_nav.go` indexed in snapshot 3. Splitting into `query="stringField"` and adding `visibility_mode=include_private` returned the expected node.
  - **Query**: `hylla_search_keyword(query="stringField boolField", artifact_ref=...@main, fields=["content"], limit=5)`. Default `visibility_mode=public_only` (per response shape).
  - **Missed because**: (a) the multi-word keyword query appears to AND across whole-word tokens, but the symbol names are camelCase identifiers — neither `stringField` nor `boolField` matches a token boundary if the indexer splits camelCase. (b) Default `visibility_mode=public_only` excluded the lowercase private helpers — these are package-private Go functions, not exported, so they were filtered out before any keyword match could land.
  - **Worked via**: `hylla_search_keyword(query="stringField", visibility_mode="include_private")` returned the node on first try.
  - **Suggestion**: either default `visibility_mode` to `include_private` for `id_search_mode=tail_symbol` (the most common builder query is "find this symbol I am about to port"), or have the response shape carry a hint when zero results came back AND `visibility_mode` was `public_only` ("0 results; private symbols would have matched if visibility_mode=include_private"). Also consider treating multi-word queries as OR-of-tail-symbols when `id_search_mode=tail_symbol` since that mode is symbol-oriented and the AND interpretation is rarely useful for symbol lookup.

### Blocked-by

- Pre-existing project-wide gofumpt drift on 9 files outside this droplet's `paths`. None of the 9 files were modified by this round. The N.7 invariant forbids modifying `internal/cli/mcp_tools.go`. Orchestrator needs to decide:
  1. authorize a scoped `gofumpt -w` on the 8 non-N.7-forbidden files (excluding `internal/cli/mcp_tools.go`) before unblocking droplet 1.0.1, OR
  2. authorize `mage fix` against the full set including `internal/cli/mcp_tools.go` on the grounds that gofumpt is whitespace-only and does not change semantics, treating the "no-modify" invariant as semantic-only, OR
  3. accept verification by `go test -race ./internal/service/scope/...` directly (raw-go bypass, normally forbidden by CLAUDE.md § Build Discipline) as a one-time exception for this droplet, with a follow-up REFINEMENTS.md entry to fix the gate.
- Recommended path: option 1 (or 2 if N.7 is read as semantic-only). Both are pre-existing issues that should not be charged to this droplet's plan.

## Droplet 1.0.1 — Round 2

- **Builder agent:** go-builder-agent (claude-opus-4-7[1m])
- **Started:** 2026-05-09
- **Verdict:** complete (verification-only round; gate green after orchestrator's gofumpt unblock)

### Context

Round 2 was VERIFICATION ONLY — no production code or test edits. Orchestrator commit `74a8ee4` (`chore(fmt): apply gofumpt to pre-existing drift`) cleared the project-wide gofumpt drift on 9 files outside this droplet's scope. With the Format gate unblocked, this round re-ran `mage checkPkg ./internal/service/scope` to confirm all stages clear and the droplet's acceptance criteria are satisfied.

### Files touched

- None (production source files from round 1 unmodified).
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/PLAN.md` — droplet 1.0.1 state `in_progress` → `done`.
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/BUILDER_WORKLOG.md` — this round-2 section appended.

### Mage targets run

- `mage checkPkg ./internal/service/scope` — **PASS**. Per-stage results:
  - Setup: fixture repos cloned + dependencies prefetched.
  - Format: gofumpt clean (the round-1 blocker is gone).
  - Vet: `go vet` clean on `./internal/service/scope`.
  - Lint: `golangci-lint` clean on `./internal/service/scope`.
  - Tests: 25 tests passed, 0 failed, 0 skipped across 1 package (`github.com/evanmschultz/hylla/internal/service/scope`, 1.28s).
  - Coverage: **100.0%** total on the package (AC bullet asks for ≥ 90%; CLAUDE.md hard floor is 70%; achieved 100%).

### Coverage

- 100.0% line coverage on `internal/service/scope/field.go` — exceeds the AC's 90% target and well above the 70% repo floor. Both `StringField` and `BoolField` have every branch (including `default:` arms via `json.Number`, `int`, struct values) exercised.

### Hylla Feedback

None — this verification-only round did not query Hylla.

### Acceptance criteria check

- New file `internal/service/scope/field.go` declares package `scope` with package doc — verified by file presence (58 LOC).
- Exports `StringField` + `BoolField` with documented semantics — verified via Tests stage (25/25 pass exercising every branch).
- Co-located `field_test.go` table-driven tests cover the AC matrix — verified (203 LOC; 25 test cases enumerate the documented variants).
- `mage checkPkg internal/service/scope` passes — verified above.
- Coverage on the new file ≥ 90% — verified at 100.0%.

All AC bullets satisfied. Droplet 1.0.1 → done. This unblocks droplet 1.0.2 (parse.go) per `_BLOCKERS.toml`.

