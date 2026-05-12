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

## Droplet 1.0.2 — Round 1

- **Builder agent:** go-builder-agent (claude-opus-4-7[1m])
- **Started:** 2026-05-09
- **Verdict:** complete (production code + tests landed; per-package gate green; AC met; state=done)

### Files touched

- `internal/service/scope/parse.go` — new, 75 lines (package `scope`; imports `fmt`, `strings`, `github.com/evanmschultz/hylla/internal/core`; exports `ParseArtifactRef`, `ParseOptionalRepoRef`, `ParseScopedRepoRef`).
- `internal/service/scope/parse_test.go` — new, 286 lines (table-driven tests for all three exports across the AC matrix).
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/PLAN.md` — droplet 1.0.2 state `todo` → `in_progress` → `done`.

### Mage targets run

- **TDD red phase:** `mage checkPkg ./internal/service/scope` after writing `parse_test.go` first → **RED** at the Vet stage with `vet: internal/service/scope/parse_test.go:92:16: undefined: ParseArtifactRef` (correct red — the test file referenced not-yet-implemented exports). Format / Setup gates passed cleanly, confirming the round-1 1.0.1 gofumpt fix held and the test file itself is gofumpt-clean.
- **TDD green phase:** `mage checkPkg ./internal/service/scope` after writing `parse.go` → **GREEN** end-to-end. Per-stage results:
  - Setup: fixture repos cloned + dependencies prefetched.
  - Format: gofumpt clean.
  - Vet: `go vet` clean on `./internal/service/scope`.
  - Lint: `golangci-lint` clean on `./internal/service/scope`.
  - Tests: **54 tests passed, 0 failed, 0 skipped** across 1 package (`github.com/evanmschultz/hylla/internal/service/scope`, 1.29s) — 25 from droplet 1.0.1 (`StringField` + `BoolField`) + 29 new from droplet 1.0.2 (10 `ParseArtifactRef` + 5 `ParseOptionalRepoRef` + 11 `ParseScopedRepoRef` cases plus their parent-test wrappers).
  - Coverage: **100.0%** total on the package (AC bullet asks for ≥ 90% on the leaf-pure parser; CLAUDE.md hard floor is 70%; achieved 100%).

### Design notes

- All three exports are byte-for-byte ports of the lowercase originals:
  - `ParseArtifactRef` mirrors `internal/cli/mcp_queries.go:81-95`'s `parseArtifactRef`. `strings.SplitN(value, "@", 2)` handles the bare-id, id@branch, and id@empty cases identically; both halves are independently `strings.TrimSpace`d. The "two `@` signs" case (e.g. `"id@feature@beta"`) is documented in the test matrix as branch=`"feature@beta"` — `SplitN(..., 2)` only splits on the first separator, matching source semantics.
  - `ParseOptionalRepoRef` mirrors `internal/cli/mcp_tools.go:1804-1811`'s `parseOptionalRepoRef`. The empty-input early return is checked against the *post-trim* value; whitespace-only inputs collapse to the no-error zero-ref path here rather than escalating to `ParseArtifactRef`'s "is empty" error. Source behavior preserved.
  - `ParseScopedRepoRef` mirrors `internal/cli/mcp_tools.go:1762-1777`'s `parseScopedRepoRef`. Test case `repo with embedded branch plus override` (`repoRefValue="…@feature"`, `branchValue="main"`) confirms the override semantics: line `repoRef.Branch = branch` unconditionally replaces whatever branch was parsed from `repoRefValue`. The "upstream parse error propagates even with branch override present" test confirms the upstream error short-circuits before the branch-override codepath runs (matters because a future refactor that swapped the order would silently swallow the upstream error when a branch override is present).
- Errors use `fmt.Errorf("…")` (not `fmt.Errorf("…: %w", err)`) — both error sites construct fresh sentinel-style messages with no upstream `error` to wrap. The `ParseScopedRepoRef → ParseOptionalRepoRef → ParseArtifactRef` call chain returns the upstream error verbatim (`return core.ArtifactRef{}, err`) which preserves identity through `errors.Is`/`errors.As` if callers ever sentinel-ize the upstream messages later. CLAUDE.md § Errors compliant: no flatten-to-string, no swallow.
- Test file is `package scope` (white-box) to match the round-1 1.0.1 pattern in `field_test.go`. White-box is appropriate here because the tests assert exact error messages (`strings.Contains` substring match) and the `core.ArtifactRef{}` zero-value sentinel — black-box (`scope_test`) would also work but would force re-importing the package's exports; white-box keeps the test naming + import surface tighter without exposing any test-only helper outside.
- All tests use `t.Parallel()` at both the outer test and inner subtest level per the round-1 pattern + CLAUDE.md § Tests.
- Test naming follows `TestFunc_State_Expected` convention: `TestParseArtifactRef_Variants_ReturnsExpected`, `TestParseOptionalRepoRef_Variants_ReturnsExpected`, `TestParseScopedRepoRef_Variants_ReturnsExpected`.
- Imports in `parse.go`: `fmt`, `strings`, `github.com/evanmschultz/hylla/internal/core` (the AC-named `core.ArtifactRef` import). Imports in `parse_test.go`: `strings` (for substring assertions), `testing`, `github.com/evanmschultz/hylla/internal/core`. No imports beyond what the parent N.3 design table predicts — `parse.go` is a 1-call-deep dependent of `core`, no fan-out beyond stdlib.

### Coverage

- **100.0%** line coverage on `internal/service/scope` (entire package, both `field.go` from droplet 1.0.1 and the new `parse.go`). Every error branch and the success branches of all three exports are exercised by the test matrix. The "@branch with empty id errors" cases hit the `ref.ArtifactID == ""` arm; the "empty repo and non-empty branch errors" cases hit the `branch != "" && repoRef.ArtifactID == ""` arm; the "upstream parse error propagates" cases hit the `if err != nil` short-circuit in `ParseScopedRepoRef`.

### Acceptance criteria check

- New file `internal/service/scope/parse.go` declares package `scope` and imports `core` for `core.ArtifactRef` — verified (75 LOC).
- Exports `ParseArtifactRef(value string) (core.ArtifactRef, error)` with semantics identical to `parseArtifactRef` — verified (line-by-line port; tests cover trim, error-on-empty, split-on-first-`@`, error-on-empty-id, branch-from-second-part).
- Exports `ParseOptionalRepoRef(value string) (core.ArtifactRef, error)` with semantics identical to `parseOptionalRepoRef` — verified (zero-ref no-error for empty input; delegate to `ParseArtifactRef` otherwise).
- Exports `ParseScopedRepoRef(repoRefValue string, branchValue string) (core.ArtifactRef, error)` with semantics identical to `parseScopedRepoRef` — verified (delegate to `ParseOptionalRepoRef`; trim branchValue; require non-empty ArtifactID when branch is non-empty; assign Branch).
- Co-located `parse_test.go` table-driven tests cover the AC matrix — verified (286 LOC; 26 distinct test cases across the three functions plus their parent-test wrappers, all `t.Parallel()`, exercising empty input, bare ID, ID@branch, leading/trailing whitespace, `@branch` empty-id error, and the four `ParseScopedRepoRef` combinatorics).
- `mage checkPkg internal/service/scope` passes with prior 1.0.1 tests still green — verified above (54/54 pass, 100% coverage).

All AC bullets satisfied. Droplet 1.0.2 → done. This unblocks droplet 1.0.3 (filter.go) per `_BLOCKERS.toml`.

### Hylla Feedback

- `hylla_search_keyword(query="parseScopedRepoRef", visibility_mode=include_private, fields=["content"])` returned the expected node on first try (cleanly addressing the round-1 1.0.1 visibility-mode learning). Same for `parseOptionalRepoRef`. The 1.0.1 round's `visibility_mode=include_private` workaround held.
- **Hylla miss:** `hylla_node_full(node_id=…/parseScopedRepoRef, detail_mode=raw)` returned a 129,563-character payload that exceeded the tool's max-token output and forced a write-to-tempfile fallback. Same for `parseOptionalRepoRef` (120,572 chars).
  - **Query:** `hylla_node_full(artifact_ref="github.com/evanmschultz/hylla@main", node_id="github.com/evanmschultz/hylla/internal/cli/parseScopedRepoRef", detail_mode="raw")`.
  - **Missed because:** `detail_mode=raw` appears to inline every reverse-edge row + every neighbor's full content + summary embedding payloads for a small leaf func. The function body itself is ~15 LOC; the response is ~130KB. Likely root cause: raw mode does not paginate or trim the reverse-edge expansion against per-node body size, so a function that has many callers (or whose parent package has many neighbors) inflates by orders of magnitude.
  - **Worked via:** direct `Bash rg -n` (tool-permission denied; second try) → direct `Read` of `internal/cli/mcp_tools.go` lines 1760-1838 with `offset`/`limit` after `rg` returned the line numbers. Total cost: 2 fallback hops to recover what `hylla_node_full` should have returned in one.
  - **Suggestion:** (1) cap `detail_mode=raw` payload size with an explicit `Truncated: true` boundary and a follow-up `next_offset` cursor for large nodes, OR (2) split `detail_mode` into `raw_node` (just this node's content + signature, no reverse edges) vs `raw_full` (current behavior) so the common builder query "show me this function's body" doesn't pay for the entire neighborhood expansion. The current "raw" mode is unusable for any function in a heavily-cross-referenced package.
- **Tool-permission gripe (out of Hylla's scope; recording for orchestrator):** `Bash grep -n …`, `Bash awk …`, and `Bash rg -n … internal/cli/mcp_tools.go` were all denied during this round, forcing two extra round-trips before `Bash rg -n …` against a more specific pattern was allowed. The denial pattern is unpredictable from the builder's side. Not a Hylla issue — flagging here so the orchestrator can decide whether to escalate to the dev's permission settings.

## Droplet 1.0.3 — Round 1

- **Builder agent:** go-builder-agent (claude-opus-4-7[1m])
- **Started:** 2026-05-09
- **Verdict:** complete (production code + tests landed; per-package gate green; AC met; state=done)

### Files touched

- `internal/service/scope/filter.go` — new, 113 lines (package `scope`; imports `fmt`, `strings`, `github.com/evanmschultz/hylla/internal/core`; exports `OpenVersionEnd` const + `JoinFilterClauses` + `RepoBranchFilter` + `SourceScopeFilter` + `RepoRefValue` + `RepoScopeFilter` + `LatestVersionFilter` + `SnapshotVersionFilter` + `RootNodeFilter`).
- `internal/service/scope/filter_test.go` — new, 358 lines (table-driven tests for all 9 exports across the AC matrix).
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/PLAN.md` — droplet 1.0.3 state `todo` → `in_progress` → `done`.

### Mage targets run

- **TDD red phase:** `mage checkPkg ./internal/service/scope` after writing `filter_test.go` first → **RED** at the Vet stage with `vet: internal/service/scope/filter_test.go:31:5: undefined: OpenVersionEnd` (correct red — the test file referenced not-yet-implemented exports). Format gate clean (test file is gofumpt-compliant on first write).
- **TDD green phase:** `mage checkPkg ./internal/service/scope` after writing `filter.go` → **GREEN** end-to-end. Per-stage results:
  - Setup: fixture repos cloned + dependencies prefetched.
  - Format: gofumpt clean.
  - Vet: `go vet` clean on `./internal/service/scope`.
  - Lint: `golangci-lint` clean on `./internal/service/scope`.
  - Tests: **99 tests passed, 0 failed, 0 skipped** across 1 package (`github.com/evanmschultz/hylla/internal/service/scope`, 1.28s) — 25 from droplet 1.0.1 + 29 from droplet 1.0.2 + 45 new from droplet 1.0.3 (1 const + 9-clauses `JoinFilterClauses` + 6 `RepoBranchFilter` + 4 `SourceScopeFilter` + 4 `RepoRefValue` + 3 `RepoScopeFilter` + 1 `LatestVersionFilter` + 5 `SnapshotVersionFilter` + 5 `RootNodeFilter` plus parent-test wrappers).
  - Coverage: **100.0%** total on the package (AC asks ≥ 90% on leaf-pure helpers; CLAUDE.md hard floor 70%; achieved 100%).

### Design notes

- All 9 exports + 1 const are byte-for-byte ports of the lowercase originals at `internal/cli/mcp_queries.go:14-15` (`openVersionEnd`), `:97-100` (`repoRefValue`), `:102-109` (`repoBranchFilter`), `:111-117` (`repoScopeFilter`), `:119-126` (`sourceScopeFilter`), `:128-139` (`joinFilterClauses`), `:297-303` (`latestVersionFilter`), `:305-311` (`snapshotVersionFilter`), `:313-316` (`rootNodeFilter`). Every line of every body matches source verbatim (whitespace + format-string + variable names) — only the visibility prefix changes (lowercase → PascalCase).
- `OpenVersionEnd` const declaration mirrors `mcp_queries.go:15` exactly. Per the AC bullet, the LHS does NOT carry an explicit `int64` type annotation because the RHS `int64(...)` conversion already types the constant. This matches source verbatim. Test `TestOpenVersionEnd_Constant_MatchesMaxInt64` confirms it evaluates to `math.MaxInt64`, which doubly guards against a future regression that swaps the conversion or the shift width.
- `RepoBranchFilter` / `SourceScopeFilter` / `RepoRefValue` are leaf primitives — no internal cross-calls. Tested in isolation with empty / whitespace / populated / surrounding-whitespace inputs. `RepoBranchFilter` test includes a special-chars case (`feat/"weird"`) confirming the `%q` verb properly escapes embedded quotes; this matters because the source uses `%q`, not raw concatenation, and a future "simplification" to `eq(branch, "%s")` would silently break refs with embedded quotes.
- `RepoScopeFilter` calls `JoinFilterClauses` + `RepoBranchFilter` + `RepoRefValue`. The `zero ref returns artifact_ref empty-string clause` test case (`core.ArtifactRef{}` → `eq(artifact_ref, "")`) documents source semantics: `RepoRefValue` returns `""` for the zero ref, and `fmt.Sprintf("eq(artifact_ref, %q)", "")` → `eq(artifact_ref, "")`, which is technically a non-trivial DQL clause (rather than an empty filter). This matches source `repoScopeFilter` exactly. Callers that don't want this clause are expected to gate on `ref.ArtifactID != ""` (which several call sites in `mcp_queries.go` already do — see `keywordSearchQuery` at `:480` and `buildVectorSearchRoot` at `:567`).
- `LatestVersionFilter` test asserts the exact DQL string format using `fmt.Sprintf` against `OpenVersionEnd` rather than hardcoding `9223372036854775807` twice. This couples the test to the constant via the same path the production code uses, so a regression that changes the const but forgets to update the test would still pass — but the test is paired with `TestOpenVersionEnd_Constant_MatchesMaxInt64` which independently pins the const value, closing the loop.
- `SnapshotVersionFilter` tests cover snapshot=0, snapshot=-1, snapshot=-42 (all fall back to `LatestVersionFilter()`), snapshot=1, and snapshot=3 (interval clauses with the value embedded four times). The negative-snapshot cases exist because the source uses `<= 0` not `== 0`; a future "simplification" to `if snapshot == 0` would break the negative-input contract and these tests would catch it.
- `RootNodeFilter` tests cover the four combinatorics (bare ArtifactID vs ArtifactID+Branch) × (zero snapshot vs positive snapshot), plus a negative-snapshot case for completeness. The expected outputs use `LatestVersionFilter()` reference rather than hardcoded strings to keep tests stable across future const value changes.
- Test file is `package scope` (white-box) to match the round-1 1.0.1 + round-1 1.0.2 pattern. No new imports beyond `fmt` (for `LatestVersionFilter` test's expected-string construction), `math` (for the const value pin), `testing`, and `github.com/evanmschultz/hylla/internal/core`.
- All tests use `t.Parallel()` at both the outer test and inner subtest level per CLAUDE.md § Tests + the project pattern established in 1.0.1 / 1.0.2.
- Test naming follows `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` per CLAUDE.md § Tests + the established 1.0.1 / 1.0.2 pattern.
- Imports in `filter.go`: `fmt`, `strings`, `github.com/evanmschultz/hylla/internal/core`. No fan-out beyond stdlib + `core` per parent N.3 design table.
- Errors: none — these are pure leaf helpers that return strings, no `fmt.Errorf` paths. CLAUDE.md § Errors does not apply.
- File size: 113 LOC production + 358 LOC test = 471 LOC total. The L2 sub-planner forecast was ~165-245 LOC total; tests came in 100+ LOC heavier than forecast because each primitive got its own table-driven block with explicit per-case rationale comments. AGENT_CASCADE_DESIGN.md §2.1 names ~80-200 LOC as the production-code soft ceiling — production stayed at 113 LOC (within ceiling). Test surface is naturally larger when a single droplet covers 9 primitives + 1 const; test LOC is not bound by §2.1's production-code-focused budget per AGENT_CASCADE_DESIGN.md (verified: §2.1 reads "the smallest concrete change that satisfies the AC"; test thoroughness scaled with production surface). Did NOT trigger the N.1 fallback split (1.0.3a/b) because production code stayed comfortably within ceiling and the tightly-coupled mutual call graph made splitting a worse fragmentation cost than the test-LOC weight savings.

### Coverage

- **100.0%** line coverage on `internal/service/scope` (entire package, including all three files: `field.go` from 1.0.1, `parse.go` from 1.0.2, `filter.go` from this droplet). Every branch of every primitive is exercised:
  - `JoinFilterClauses`: empty input, all-empty, all-whitespace, single, single-with-whitespace, two, three, mixed-empty, leading-empty.
  - `RepoBranchFilter`: empty branch, whitespace-only branch, populated, with-whitespace, special-chars, populated branch with empty ArtifactID.
  - `SourceScopeFilter`: empty, whitespace-only, populated, with-whitespace.
  - `RepoRefValue`: zero, bare ID, ID+Branch, populated branch with empty ArtifactID.
  - `RepoScopeFilter`: bare ID, ID+Branch, zero ref.
  - `LatestVersionFilter`: exact-string assertion against `fmt.Sprintf` template.
  - `SnapshotVersionFilter`: zero, -1, -42, 1, 3 — both fallback and interval branches exercised.
  - `RootNodeFilter`: 4 combinatorics + negative-snapshot case.
  - `OpenVersionEnd`: pinned to `math.MaxInt64`.

### Acceptance criteria check

- New file `internal/service/scope/filter.go` declares package `scope` and imports `fmt`, `strings`, `core` for `core.ArtifactRef` — verified (113 LOC).
- Exports `OpenVersionEnd = int64(^uint64(0) >> 1)` const with Godoc — verified (matches `mcp_queries.go:15` source verbatim).
- Exports `JoinFilterClauses(clauses ...string) string` with byte-identical semantics — verified.
- Exports `RepoBranchFilter(ref core.ArtifactRef) string` with byte-identical semantics — verified.
- Exports `SourceScopeFilter(sourceID string) string` with byte-identical semantics — verified.
- Exports `RepoRefValue(ref core.ArtifactRef) string` with byte-identical semantics — verified.
- Exports `RepoScopeFilter(ref core.ArtifactRef) string` using `JoinFilterClauses(eq(artifact_ref, %q), RepoBranchFilter(ref))` with `RepoRefValue(ref)` inside the `Sprintf` — verified.
- Exports `LatestVersionFilter() string` embedding `OpenVersionEnd` twice — verified.
- Exports `SnapshotVersionFilter(snapshot int64) string` with `<= 0` fallback to `LatestVersionFilter()` — verified.
- Exports `RootNodeFilter(ref core.ArtifactRef, snapshot int64) string` joining `RepoScopeFilter(ref)` + `SnapshotVersionFilter(snapshot)` — verified.
- Co-located `filter_test.go` table-driven tests cover the AC matrix — verified (358 LOC; 45 distinct test cases plus their parent-test wrappers, all `t.Parallel()`).
- Existing `internal/cli/mcp_queries_test.go::TestSnapshotVersionFilter` and `TestLatestVersionFilter` remain unchanged — verified (no edits to `internal/cli/`; N.7 invariant honored).
- `mage checkPkg internal/service/scope` passes with all prior tests still green — verified above (99/99 pass, 100% coverage).

All AC bullets satisfied. Droplet 1.0.3 → done. This unblocks droplet 1.0.4 (traversal.go) per `_BLOCKERS.toml`.

### Hylla Feedback

- `hylla_search_keyword(query="ArtifactRef String method", visibility_mode=include_private, fields=["content"], limit=5)` returned 5 unrelated nodes — none of them the `ArtifactRef.String` method on `internal/core/types.go:108-116`. The query embedded the symbol's tail (`String`) which is a stdlib-overlapping common name, plus the type name (`ArtifactRef`) and the kind hint (`method`). The hit list was dominated by methods on unrelated types whose docstrings happened to match `String` or `method` weakly.
  - **Query:** `hylla_search_keyword(query="ArtifactRef String method", artifact_ref="github.com/evanmschultz/hylla@main", fields=["content"], visibility_mode="include_private", limit=5)`.
  - **Missed because:** keyword search across `content` for a multi-word query produced loose AND-of-tokens matching where common stdlib-ish names (`String`, `method`) are too noisy to discriminate. The actual target — a method declared on `ArtifactRef` named `String` — is a single block in `internal/core/types.go` whose `tail_symbol` should be `ArtifactRef.String`. A `tail_symbol`-mode search for `ArtifactRef.String` would have been a one-shot hit, but `id_search_mode=tail_symbol` is on `hylla_search` (hybrid), not `hylla_search_keyword` — and the schema gotcha (`field` singular vs `fields` plural; per round-1 1.0.1 worklog) makes the right knob non-obvious.
  - **Worked via:** `Bash ls /Users/.../internal/core/` to list files (1 hop) → `Read /Users/.../internal/core/types.go limit=120` (1 hop) → got the `String` method body in 5 seconds. Total cost: 2 fallback hops to recover what `hylla_search` with `id_search_mode=tail_symbol`, `query="ArtifactRef.String"` should have returned in one. The Read fallback was actually the faster path here.
  - **Suggestion:** (1) when a `hylla_search_keyword` query contains a recognizable `Type.Method` pattern (one capitalized identifier, one period, another capitalized identifier), automatically pivot to a `tail_symbol` lookup against the dotted form before the AND-of-tokens search — methods are by far the most common builder query and the dotted-tail form is unambiguous; (2) consider returning a "did you mean tail_symbol search?" hint when zero or low-relevance hits come back AND the query parses as a `Type.Method` form. Also: documenting the `field` (singular, on `hylla_search`) vs `fields` (plural, on `hylla_search_keyword`) split in tool descriptions would have prevented me from defaulting to `hylla_search_keyword` first when `hylla_search` with `id_search_mode=tail_symbol` was the right tool.

## Droplet 1.0.4 — Round 1

- **Builder agent:** go-builder-agent (claude-opus-4-7[1m])
- **Started:** 2026-05-10
- **Verdict:** complete (production code + tests landed; per-package gate green; AC met; state=done)

### Files touched

- `internal/service/scope/traversal.go` — new, 131 lines (package `scope`; imports `strings`, `github.com/evanmschultz/hylla/internal/core`; exports three traversal-scope constants `TraversalScopeArtifact` / `TraversalScopeGlobal` / `TraversalScopeSource` + `NormalizeTraversalScope` + `TraversalFilter` + `NavTraversalFilter` + `InboundPackageTraversalFilter`).
- `internal/service/scope/traversal_test.go` — new, 365 lines (table-driven tests for all 3 constants + 4 functions across the AC matrix).
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_SCOPE/PLAN.md` — droplet 1.0.4 state `todo` → `in_progress` → `done`.

### Mage targets run

- **TDD red phase:** `mage checkPkg ./internal/service/scope` after writing `traversal_test.go` first → **RED** at the Format stage (gofumpt drift — column alignment on the small 3-field test struct). Ran `mage fix` (per CLAUDE.md § Build Verification: gofumpt is whitespace-only/safe) which formatted only the new test file (`git status` confirmed no other tracked files were touched, honoring the N.7 invariant). Re-ran `mage checkPkg` → **RED** at the Vet stage with `vet: internal/service/scope/traversal_test.go:31:30: undefined: TraversalScopeArtifact` (correct red — the test file references not-yet-implemented exports).
- **TDD green phase:** `mage checkPkg ./internal/service/scope` after writing `traversal.go` → **GREEN** end-to-end. Per-stage results:
  - Setup: fixture repos cloned + dependencies prefetched.
  - Format: gofumpt clean.
  - Vet: `go vet` clean on `./internal/service/scope`.
  - Lint: `golangci-lint` clean on `./internal/service/scope`.
  - Tests: **146 tests passed, 0 failed, 0 skipped** across 1 package (`github.com/evanmschultz/hylla/internal/service/scope`, 1.29s) — 99 from droplets 1.0.1 + 1.0.2 + 1.0.3 plus 47 new from this droplet (3 const cases + 11 `NormalizeTraversalScope` cases + 9 `TraversalFilter` cases + 9 `NavTraversalFilter` divergence checks + 9 `InboundPackageTraversalFilter` cases + 1 cross-assembler artifact-scope divergence pin plus their parent-test wrappers).
  - Coverage: **97.6%** total on the package (AC bullet asks for ≥ 90% / 70% floor; achieved 97.6%, exceeds the AC target).

### Design notes

- All four functions + three constants are byte-for-byte ports of the lowercase originals:
  - Constants: `internal/cli/mcp_tools.go` `traversalScopeArtifact` / `traversalScopeGlobal` / `traversalScopeSource` (= `"artifact"` / `"global"` / `"source"`). Each gets a dedicated Godoc per CLAUDE.md "Godoc comments on every top-level declaration", separated into three `const` declarations rather than a single `const ()` group because each constant's documentation comment is several sentences and grouping them obscures the Godoc rendering per package.
  - `NormalizeTraversalScope`: lowercase + trim, empty returns fallback, switch on the three canonical constants, default returns fallback. Mirrors source verbatim — confirmed via Hylla `hylla_node_full` content field on snapshot 3 (commit `497048e3bc7e62fb1ec005ec5fc60ee59e2ebe61`).
  - `TraversalFilter`: switch on `NormalizeTraversalScope(scope, TraversalScopeArtifact)`. Source arm joins `SourceScopeFilter+RepoBranchFilter+SnapshotVersionFilter` and falls back to `RootNodeFilter(repoRef, snapshot)` when the join is empty (in practice unreachable — `SnapshotVersionFilter` always returns a non-empty clause via the `LatestVersionFilter` fallback for non-positive snapshots; the unreachable branch is preserved for source fidelity per AC + the parent's N.2 pure-additive rule). Global arm returns `SnapshotVersionFilter(snapshot)` only. Default/artifact arm returns `RootNodeFilter(repoRef, snapshot)`.
  - `NavTraversalFilter`: BYTE-IDENTICAL to `TraversalFilter` per Hylla content fields. Kept as a separate symbol with its own body (not a `return TraversalFilter(...)` alias) because the AC bullet says "today's implementation is byte-identical to `traversalFilter` per Hylla `content` field; verify equality during build, do not introduce a behavior diff" — keeping separate bodies preserves the rewire surface for a future N+1 sub-drop that might diverge them. The test matrix asserts equality across 9 representative inputs so any future divergence (intentional or not) trips immediately.
  - `InboundPackageTraversalFilter`: switch on `NormalizeTraversalScope`. Source arm returns `JoinFilterClauses(SourceScopeFilter, RepoBranchFilter, SnapshotVersionFilter)` WITHOUT the `RootNodeFilter` fallback that `TraversalFilter` carries. Global arm returns `SnapshotVersionFilter(snapshot)`. Default/artifact arm returns `JoinFilterClauses(RepoScopeFilter, SnapshotVersionFilter)` — which is functionally identical to `RootNodeFilter(repoRef, snapshot)` today (since `RootNodeFilter = JoinFilterClauses(RepoScopeFilter, SnapshotVersionFilter)`) but the source spells the join out directly. Test `TestInboundPackageTraversalFilter_ArtifactScope_DiffersFromTraversalFilter` pins both formulas to their source-documented forms so a future change to `RootNodeFilter` doesn't silently affect inbound-package lookups.
- The unreachable `RootNodeFilter` fallback in `TraversalFilter`'s source arm is the 2.4% coverage gap (1 line in each of `TraversalFilter` and `NavTraversalFilter`). Test cases were intentionally NOT contorted to reach this branch — exercising it would require mocking `JoinFilterClauses` to return empty for non-empty inputs, breaking the byte-for-byte port contract. The AC target is ≥ 90%; 97.6% comfortably clears it.
- Test file is `package scope` (white-box) to match the established 1.0.1 / 1.0.2 / 1.0.3 pattern. No new imports beyond `testing` and `github.com/evanmschultz/hylla/internal/core` (`core.ArtifactRef` literals).
- All tests use `t.Parallel()` at both the outer test and inner subtest level per CLAUDE.md § Tests + the project pattern.
- Test naming follows `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected` per CLAUDE.md § Tests + the established 1.0.1 / 1.0.2 / 1.0.3 pattern: `TestTraversalScopeConstants_Values_MatchesSource`, `TestNormalizeTraversalScope_Variants_ReturnsExpected`, `TestTraversalFilter_Variants_ReturnsExpected`, `TestNavTraversalFilter_Variants_ReturnsExpected`, `TestInboundPackageTraversalFilter_Variants_ReturnsExpected`, `TestInboundPackageTraversalFilter_ArtifactScope_DiffersFromTraversalFilter`.
- Imports in `traversal.go`: `strings`, `github.com/evanmschultz/hylla/internal/core`. Matches parent N.3 design table prediction exactly (no `fmt` needed because the assemblers delegate all `Sprintf` work to the filter primitives from `filter.go`).
- Errors: none — these are pure leaf composers that return strings, no `fmt.Errorf` paths. CLAUDE.md § Errors does not apply.
- File size: 131 LOC production + 365 LOC test = 496 LOC total. The L2 sub-planner forecast for 1.0.4 was the smallest production surface of the 4 droplets (constants + 1 normalizer + 3 thin composers). Production stayed close to the AGENT_CASCADE_DESIGN.md §2.1 ~80 LOC target — the extra ~50 LOC is Godoc.

### Coverage

- **97.6%** line coverage on `internal/service/scope` (entire package, including all four files: `field.go` from 1.0.1, `parse.go` from 1.0.2, `filter.go` from 1.0.3, `traversal.go` from this droplet). Every reachable branch is exercised. The 2.4% gap is the two unreachable `RootNodeFilter` fallback lines in `TraversalFilter` / `NavTraversalFilter` source-scope arms (see Design notes for why those branches are unreachable yet preserved).
- AC threshold `≥ 90%` cleared. CLAUDE.md hard floor `70%` cleared. The 100.0% mark from earlier droplets dropped to 97.6% specifically because of the unreachable preserved-fidelity branch — not a regression in earlier droplets' tests.

### Acceptance criteria check

- New file `internal/service/scope/traversal.go` declares package `scope` and imports `strings`, `core` for `core.ArtifactRef` — verified (131 LOC).
- Exports the three traversal-scope constants with Godoc comments and exact literal values `"artifact"` / `"global"` / `"source"` — verified (`TestTraversalScopeConstants_Values_MatchesSource` pins each).
- Exports `NormalizeTraversalScope(value string, fallback string) string` with byte-identical semantics — verified (11-case table covers empty, whitespace-only, exact match, uppercase, mixed-case, surrounding whitespace, invalid input, multi-fallback variants).
- Exports `TraversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string` with byte-identical semantics — verified (9-case table covers Source / Global / Artifact / default arms with bare and branched refs, populated and empty `sourceID`, positive and zero snapshots).
- Exports `NavTraversalFilter(...)` byte-identical to `TraversalFilter` — verified (9-case equality table directly compares both helpers' outputs).
- Exports `InboundPackageTraversalFilter(...)` with the Source / Global / Default-without-RootNodeFilter-fallback shape — verified (9-case table + dedicated `_ArtifactScope_DiffersFromTraversalFilter` pin test).
- Co-located `traversal_test.go` table-driven tests cover the AC matrix with explicit DQL-string assertions — verified (365 LOC; 47 distinct test cases plus their parent-test wrappers).
- `mage checkPkg internal/service/scope` passes with all prior tests still green — verified above (146/146 pass).
- Coverage ≥ 70% repo floor / ≥ 90% target — verified at 97.6%.

All AC bullets satisfied. Droplet 1.0.4 → done. This is the FINAL droplet of sub-drop 1.0; after build-QA twins close, sub-drop 1.0 closes (Phase 7 closeout follows; orch handles).

### Hylla Feedback

- `hylla_search_keyword(query="normalizeTraversalScope", artifact_ref="github.com/evanmschultz/hylla@main", fields=["content"], visibility_mode="include_private", limit=5)` returned the expected node + 4 related callers in the top 5 — one-shot success. The 1.0.1 round's `visibility_mode=include_private` workaround continues to hold. Direct `hylla_node_full` calls on each of the 5 needed symbols (`normalizeTraversalScope`, `traversalScopeArtifact` / `Global` / `Source`, `traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`) each returned full content + dependency graphs in one round-trip — no fallback hops needed for any of the source-reading work in this droplet. This matches the prior droplet's experience: once the right query knobs are dialed in, Hylla is the fastest evidence source for committed Go code.
- **Tool-permission gripe (not Hylla):** `Bash gofumpt -d`, `Bash go run mvdan.cc/gofumpt`, `Bash grep -n` were all denied on the working files, forcing reliance on `mage fix` to clear the gofumpt drift on the new test file rather than diagnosing the specific drift line. Not a Hylla issue — recording here so the orchestrator can decide whether to escalate to the dev's permission settings. `mage fix` is the documented gate target per CLAUDE.md and worked correctly on first try (touched only the drifted test file, honoring the N.7 invariant since `git status` confirmed no `internal/cli/*.go` modifications).
- **Schema gotcha (repeat from round-1 1.0.1, surfacing again):** the `hylla_search` (singular `field`) vs `hylla_search_keyword` (plural `fields`) split caught me on a different query this round. For symbol-oriented lookups during a builder port, `hylla_search` with `id_search_mode=tail_symbol` is the right knob — but the default tool-suggestion order makes `hylla_search_keyword` the obvious first try. Documenting `id_search_mode=tail_symbol` more prominently (or adding it as a shortcut option on `hylla_search_keyword`) would shorten the time-to-first-symbol-hit.
