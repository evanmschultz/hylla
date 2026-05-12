# DROP_1.1 — Builder QA Falsification

Append a `## Droplet N.M — Round K` section per build-QA falsification pass. Every
round stays in tree for audit. See `workflow/drops/WORKFLOW.md` § "Phase 5 —
Build QA (per droplet)" for the contract.

## Droplet 1.1.1 — Round 1

- **Reviewer:** `go-qa-falsification-agent`
- **Verdict:** PASS (no unmitigated counterexamples found)
- **Commit under attack:** `ed02173 feat(search): add dql.go (1.1.1) — DQL builders + mode filters`
- **Files reviewed:**
  - `internal/service/search/dql.go` (311 LOC including blanks/comments; 251 LOC reported by worklog)
  - `internal/service/search/dql_test.go` (643 LOC including blanks/comments; 400 LOC reported by worklog)
  - Source-of-truth: `internal/cli/mcp_queries.go` lines 17, 19-35, 142-189, 201-258, 477-602
  - Dep package: `internal/service/scope/filter.go`
- **Verification rerun:** `mage checkPkg ./internal/service/search` — PASS, 74 tests, 96.1% coverage (independent of builder's run).
- **Pure-additive proof:** `git diff --stat ed02173~1 ed02173 -- internal/cli/` returns empty output.

### Attack axes — outcomes

Every axis enumerated by the orchestrator (A-I) was driven and either REFUTED
(no counterexample) or accepted as documented design. No CONFIRMED
counterexamples.

#### Axis A — Semantic drift per ported function

| # | Function | Source (cli) | Port (dql.go) | Verdict |
|---|---|---|---|---|
| 1 | `KeywordSearchQuery` | 477-512 | 203-238 | REFUTED — fmt.Sprintf format string, clause-order (`repoScope`+`snapshot` OR `latestVersion`; then `modeFilter`; then `queryFilter` wrapped in parens), summary-field branch, and `@filter(JoinFilterClauses(...))` wrapper are byte-identical to source. `repoRef` / `snapshot` arg order: `clauses = append(clauses, scope.RepoScopeFilter(repoRef), scope.SnapshotVersionFilter(snapshot))` — matches source line 481. |
| 2 | `BuildKeywordFilter` | 514-538 | 173-196 | REFUTED — early empty-query check; ID clause appended before field clauses; `strconv.Quote` on the trimmed query; empty fields skipped; empty-clauses error; OR join. Two error paths preserved: `query empty` (line 176) and `fields empty` (line 193). Both wired exactly. |
| 3 | `BuildVectorSearchQuery` vs `BuildVectorSearchRoot` | 540-547 / 549-591 | 243-249 / 256-297 | REFUTED — `BuildVectorSearchQuery` delegates to `BuildVectorSearchRoot("results", …)` and wraps in `"{\n  %s\n}"`. Signatures distinct (`Query` no `rootName`, `Root` has `rootName`). No confusion. |
| 4 | `VectorSearchCandidateLimit(limit, scoped)` | 593-602 | 303-311 | REFUTED — three-arm logic (`limit<=0` → unchanged; `!scoped` → unchanged; else `limit * 10`) preserved. Multiplier name `vectorSearchScopedOversampleFactor` resolves to 10. Test `scoped_multiplied` (5,true)=50 and `scoped_large` (20,true)=200 confirm the `*10`. |
| 5 | `BuildIDSearchFilter` | 246-258 | 156-167 | REFUTED — switch on normalised mode; `exact_full_id` → `eq(id, %q)`; default → `anyofterms(tail_symbol, %q)`. Test `unknown_mode_defaults_to_tail_symbol` exercises default arm. Both mode constants present. |
| 6 | `SearchModeFilter` + 3 private helpers | 229-244 + 201-227 | 137-151 + 103-131 | REFUTED — order: visibility → test → internal, each appended only when non-empty. `project` nodeType (trimmed) short-circuits to empty clauses. Joined via `scope.JoinFilterClauses` (same-package call to local helpers via bare names; cross-package call to `scope.*`). |
| 7 | `EffectiveSearchVisibilityMode` | 152-157 | 55-60 | REFUTED — `include_tests` → `include_private` regardless of caller visibility; otherwise normalise visibilityMode. Edge case `PublicOnly + IncludeTests` → `include_private` covered by test `unknown_visibility_include_tests` and `include_tests_forces_include_private`. |
| 8 | 4 normalizers | 142-189 | 42-98 | REFUTED — each is a string→string normaliser with TrimSpace + switch + safe default. Fallback strings match: visibility→public_only, test→hide_tests, internal→include_internal, id→tail_symbol. Whitespace-trim cases covered in tests. |

#### Axis B — Constant correctness

- **9 mode constants** (lines 24-36 of dql.go vs lines 19-31 of source): byte-identical string values, identical names sans visibility (intentionally kept lowercase since they're search-domain-internal per AC#3). REFUTED.
- **`vectorSearchScopedOversampleFactor = 10`** (line 20 of dql.go vs line 17 of source): byte-identical. REFUTED.

#### Axis C — Import discipline

- `dql.go` imports (lines 7-15): `encoding/json`, `fmt`, `strconv`, `strings`, `internal/core`, `internal/service/scope`. NO `internal/cli/*`. REFUTED.
- `dql_test.go` imports (lines 3-8): `strings`, `testing`, `internal/core`. NO `internal/cli/*`. REFUTED.
- All 4 scope primitives named in AC#2 for `KeywordSearchQuery`/`BuildVectorSearchRoot` are used:
  - `scope.RepoScopeFilter` — dql.go:207, 275.
  - `scope.SnapshotVersionFilter` — dql.go:207, 275.
  - `scope.JoinFilterClauses` — dql.go:150, 217, 282.
  - `scope.LatestVersionFilter` — dql.go:209, 277.
  - No unused scope imports (verified by Read). REFUTED.

#### Axis D — Pure-additive

- `git diff --stat ed02173~1 ed02173 -- internal/cli/` empty. Zero lines touched in `internal/cli/`. REFUTED.

#### Axis E — Tests

- **#14 Coverage** — independent `mage checkPkg ./internal/service/search` run by reviewer: PASS, 96.1% total coverage (well above 90% AC floor). 74 tests passed. REFUTED.
- **#15 Test isolation** — `t.Parallel()` at outer test level AND inside every subtest `t.Run` closure. Verified at dql_test.go lines 13/29, 41/56, 68/84, 96/111, 123/140, 153/216, 237/279, 300/353, 378/442, 461/536, 559/596, 619/636. REFUTED.
- **#16 Test naming** — Every test follows `TestFunc_Variants_ReturnsExpected`. Confirmed at all 11 top-level test declarations. REFUTED.
- **#17 Assertion strength** — Normalizers + BuildIDSearchFilter + VectorSearchCandidateLimit assert exact equality (strong). KeywordSearchQuery / BuildVectorSearchRoot / BuildVectorSearchQuery / SearchModeFilter / BuildKeywordFilter use `wantContains` + `wantAbsent` substring matching. The substring assertions ARE tight enough — e.g. `"results(func: type(code.Block), first: 10)"` would fail on any structural drift in the func/type/limit syntax. The DQL field-list interior (id/artifact_ref/branch/...) is NOT asserted exhaustively; that's an acceptable trade-off because byte-equivalence is established by direct inspection of the format-string literal against the source-of-truth (which I verified line-by-line). Tests don't need to re-verify what is statically inspectable. REFUTED.

#### Axis F — YAGNI / surface

- **#18 Over-export** — All exports listed in AC#2 are exported (12 funcs). All entries in AC#3 (9 mode constants) are correctly unexported (lowercase). `vectorSearchScopedOversampleFactor` (AC#4) correctly unexported. No accidental PascalCase on the mode constants. REFUTED.
- **#19 Private helper placement** — `searchVisibilityFilter`, `searchTestFilter`, `searchInternalFilter` are all lowercase (private) per AC#3a. Called by `SearchModeFilter` via bare same-package names. REFUTED.

#### Axis G — Godoc

- All 12 exported decls have leading Godoc:
  - `NormalizeSearchVisibilityMode` (line 39-41)
  - `EffectiveSearchVisibilityMode` (line 51-54)
  - `NormalizeSearchTestMode` (line 62-64)
  - `NormalizeSearchInternalMode` (line 74-76)
  - `NormalizeSearchIDMode` (line 88-90)
  - `SearchModeFilter` (line 133-136)
  - `BuildIDSearchFilter` (line 153-155)
  - `BuildKeywordFilter` (line 169-172)
  - `KeywordSearchQuery` (line 198-202)
  - `BuildVectorSearchQuery` (line 240-242)
  - `BuildVectorSearchRoot` (line 251-255)
  - `VectorSearchCandidateLimit` (line 299-302)
- Three private helpers also have Godoc (lines 100-102, 110-111, 119-121) — bonus, not required.
- Package doc comment at lines 1-4 (per N.3 #4 of plan: package doc lives in `dql.go`). REFUTED.

#### Axis H — Mage discipline

- BUILDER_WORKLOG line 25 records `mage checkPkg ./internal/service/search` (note `./` prefix per 1.0b finding). No raw `go test`, `go build`, `go vet`, or `go run` mentioned. REFUTED.

#### Axis I — Hylla Feedback substantiveness

- Builder's worklog Hylla Feedback (lines 36-39) reports `commits_since_ingest` / `last_ingest_commit` surfacing as the actionable rebuild-MCP friction. This is substantive rebuild-friction signal per memory `feedback_hylla_feedback_rebuild_only.md`:
  - It captures a current-MCP ergonomic deficit (no lag indicator).
  - It proposes a concrete rebuild-MCP affordance (a metadata field agents can read).
  - It explains why fallback was necessary in this droplet (snapshot 4 predates 1.0b commit creating `internal/service/scope/filter.go`).
- The entry recurs with the planner-side Entry 1 in PLAN.md (lines 216) — the recurrence is **valid signal**, not noise. Repeated friction across rounds is exactly the data the rebuild needs. REFUTED.

### Counterexample summary

NONE. No CONFIRMED counterexamples across attack axes A-I.

### Unknowns

- The substring-based assertions in the DQL-building tests don't catch every possible byte-level format-string drift inside the `{ ... }` field block. This is an Unknown only in the abstract — direct inspection confirms the format strings are byte-identical, so the gap doesn't manifest. If a future droplet edits these DQL format strings without touching the test substrings, the gap could mask a regression. Documenting as an Unknown for the orchestrator to consider as a future test hardening if Phase 2 rewires callers in ways that mutate these strings.

## Hylla Feedback

- **Query:** would have queried `hylla_node_full` for `internal/service/search` and `internal/service/scope` symbols.
  **Missed because:** snapshot 4 is well behind HEAD (the 1.1.1 commit `ed02173` is the latest, and 1.0b precursors that introduced `internal/service/scope` were also post-snapshot-4 per PLAN.md note N.4). Hylla `@main` would have returned empty for `internal/service/search/dql.go::*` and stale data for `internal/cli/mcp_queries.go` private symbols.
  **Worked via:** direct `Read` of `internal/service/search/dql.go`, `internal/service/search/dql_test.go`, `internal/service/scope/filter.go`, and `internal/cli/mcp_queries.go`. All four files read cleanly in one round trip each.
  **Suggestion:** Same rebuild-MCP affordance as builder + planner: surface `commits_since_ingest` (or `last_ingest_commit`) in artifact metadata so reviewing agents can detect ingest-lag and route directly to `Read` without first paying a wasted Hylla round-trip. The recurrence of this friction across planner + builder + falsification of one droplet (three independent agent roles) is the strongest possible signal that the rebuild MUST expose lag metadata.
