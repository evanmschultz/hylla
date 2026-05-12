# DROP_1.1 — Builder QA Proof

Per-droplet proof-side QA. Each round appended as a new `## Droplet N.M — Round K` section. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build QA (per droplet)" for required content.

## Droplet 1.1.1 — Round 1

- **Reviewer:** `go-qa-proof-agent`
- **Date:** 2026-05-11
- **Verdict:** PASS
- **Files reviewed:**
  - `internal/service/search/dql.go` (HEAD = `ed02173`, 311 LOC)
  - `internal/service/search/dql_test.go` (HEAD = `ed02173`, 643 LOC)
  - `internal/service/scope/filter.go` (read-only — primitive signature verification)
  - `internal/cli/mcp_queries.go` (read-only — source-of-truth comparison)
- **Mage targets re-run independently:** `mage checkPkg ./internal/service/search` → PASS (74 tests, 96.1% coverage)

### Proof certificate

**Premises** (acceptance criteria 1-6 from droplet 1.1.1 row of PLAN.md):

1. Package declaration + Godoc present on `dql.go`.
2. 12 exported functions are byte-for-byte semantic ports of the cited sources at `internal/cli/mcp_queries.go:142, 152, 159, 169, 182, 202, 210, 218, 229, 247, 477, 514, 541, 550, 594` (12 exported + 3 unexported helpers).
3a. 3 private filter helpers (`searchVisibilityFilter`, `searchTestFilter`, `searchInternalFilter`) ported as unexported.
3. 9 unexported mode-string constants declared.
4. `vectorSearchScopedOversampleFactor = 10` declared.
5. Table-driven tests; naming `TestFunc_*_*` convention; ≥ 90% coverage.
6. `mage checkPkg ./internal/service/search` passes.
7. (Implicit, from N.7) Pure-additive: `internal/cli/` untouched.
8. (Implicit, from N.3#6) Zero `internal/cli` imports.

**Evidence:**

- **Package decl + Godoc:** `dql.go:1-5` — `// Package search provides typed search operations against the Hylla graph store. ... package search`.
- **Imports clean of internal/cli:** `dql.go:7-15` lists only `encoding/json`, `fmt`, `strconv`, `strings`, `github.com/evanmschultz/hylla/internal/core`, `github.com/evanmschultz/hylla/internal/service/scope`. `dql_test.go:3-8` lists only `strings`, `testing`, `github.com/evanmschultz/hylla/internal/core`. Verified by Read.
- **Byte-for-byte function compare** (4+ samples required; 5 performed):
  - `KeywordSearchQuery` (`dql.go:203-238`) vs `keywordSearchQuery` (`mcp_queries.go:477-512`): control flow + DQL `fmt.Sprintf` template byte-identical; substitutions limited to PascalCase rename and `scope.` prefix on the 4 scope primitives.
  - `BuildKeywordFilter` (`dql.go:173-196`) vs `buildKeywordFilter` (`mcp_queries.go:515-538`): control flow byte-identical; `buildIDSearchFilter` → `BuildIDSearchFilter` rename; error messages identical.
  - `SearchModeFilter` (`dql.go:137-151`) vs `searchModeFilter` (`mcp_queries.go:230-244`): control flow byte-identical; `joinFilterClauses` → `scope.JoinFilterClauses`.
  - `searchVisibilityFilter` (private, `dql.go:103-108`) vs `searchVisibilityFilter` (`mcp_queries.go:202-207`): byte-identical modulo `effectiveSearchVisibilityMode` → `EffectiveSearchVisibilityMode` (same package, now exported).
  - `BuildVectorSearchRoot` (`dql.go:256-297`) vs `buildVectorSearchRoot` (`mcp_queries.go:550-591`): control flow + DQL template byte-identical; `vectorSearchCandidateLimit` → `VectorSearchCandidateLimit` (same package, now exported); `joinFilterClauses`, `repoScopeFilter`, `snapshotVersionFilter`, `latestVersionFilter` → `scope.*` equivalents.
- **9 mode constants** (`dql.go:25-36`) byte-match `mcp_queries.go:20-31` name-for-name and value-for-value.
- **Oversample factor** (`dql.go:20`): `vectorSearchScopedOversampleFactor = 10` matches `mcp_queries.go:17`.
- **Scope primitive signatures** (Read of `internal/service/scope/filter.go`):
  - `RepoScopeFilter(ref core.ArtifactRef) string` — line 74.
  - `SnapshotVersionFilter(snapshot int64) string` — line 103.
  - `JoinFilterClauses(clauses ...string) string` — line 23 (variadic; matches `clauses...` spread at call sites in `dql.go:150, 207, 217, 275, 282`).
  - `LatestVersionFilter() string` — line 91.
  All four exist with signatures matching every call site in `dql.go`.
- **Pure-additive invariant:** `git diff --stat ed02173^ ed02173 -- internal/cli/` returns empty. The port commit `ed02173` touched only `internal/service/search/{dql.go,dql_test.go}` plus two workflow MDs (per `git show --stat ed02173`).
- **Mage gate (independent re-run):** `mage checkPkg ./internal/service/search` returned PASS with 74/74 tests, package coverage 96.1% (exceeds 90% floor specified in PLAN.md N.6).
- **Godoc on all 12 exported declarations:** verified by Read at lines `dql.go:42, 55, 65, 77, 91, 137, 156, 173, 203, 243, 256, 303`. Each exported func has a preceding Godoc comment beginning with the func's name.
- **Test naming + parallelism:** all 12 `Test*` outer funcs in `dql_test.go` use the `TestFunc_Variants_ReturnsExpected` or `TestFunc_State_Expected` pattern (e.g. `TestNormalizeSearchVisibilityMode_Variants_ReturnsExpected:12`, `TestBuildIDSearchFilter_Variants_ReturnsExpected:236`). `t.Parallel()` invoked at every outer body (lines 13, 41, 68, 96, 123, 153, 237, 300, 378, 461, 559, 619) AND inside every `t.Run` subtest body. Verified by Read.

**Trace / cases:**

- Premise (1) — package decl + Godoc: covered by `dql.go:1-5` evidence.
- Premise (2) — 12 exported funcs byte-ported: covered by the 5-sample byte-compare above plus full file Read (the remaining 7 exported funcs are `EffectiveSearchVisibilityMode`, `NormalizeSearchTestMode`, `NormalizeSearchInternalMode`, `NormalizeSearchIDMode`, `BuildIDSearchFilter`, `BuildVectorSearchQuery`, `VectorSearchCandidateLimit` — each visually scanned during the full-file Read and found to be straight ports with Godoc).
- Premise (3a) — 3 private helpers: verified by Read at `dql.go:103, 112, 122` against `mcp_queries.go:202, 210, 218`.
- Premise (3) — 9 mode constants: name-for-name + value-for-value compare above.
- Premise (4) — oversample factor: direct line compare.
- Premise (5) — tests + coverage: mage gate output `74 tests passed across 1 package`, `Total coverage is 96.1%`.
- Premise (6) — mage checkPkg passes: independent re-run output captured.
- Premise (7) — pure-additive: empty diff stat for `internal/cli/`.
- Premise (8) — zero `internal/cli` imports: import block Read.

**Conclusion:** Every premise has direct file:line evidence. The port is a faithful PascalCase-rename + `scope.` prefix substitution of the cited source ranges. Mage gate passes independently. Pure-additive invariant holds. **PASS.**

**Unknowns:**

- **LOC discrepancy (non-blocking).** Spawn prompt and `BUILDER_WORKLOG.md` line 22-23 record `dql.go` at 251 LOC and `dql_test.go` at 400 LOC. Actual file LOC at HEAD = `ed02173`: `dql.go` 311, `dql_test.go` 643. Difference is attributable to Godoc verbosity (the builder added more documentation than the bare-port minimum) and additional table-driven test cases beyond the 1-per-mode minimum (the 74-test count is itself larger than a tight per-function table would produce). This does NOT affect any acceptance criterion — coverage 96.1% exceeds the 90% floor, test naming is correct, no functional behavior changed. Route: surface to orchestrator as a cosmetic worklog correction for builder to fix during Phase 6 closeout-prep, not as a blocking finding. The 80-120 LOC droplet "soft ceiling" lives in `CLAUDE.md` § "Drops and Droplets" — 311 production LOC for a port of 15 functions is within reasonable atomic-droplet bounds given each function is a 5-20 LOC leaf.

### Hylla Feedback

None — this proof review used only Read + Bash + `git` against on-disk state plus the mage gate. No Hylla queries were attempted because (a) the comparison files are well-known by path and line range from the spawn prompt + PLAN.md, (b) snapshot lag is already documented in `BUILDER_WORKLOG.md` Hylla Feedback (snapshot 4 predates `internal/service/scope/filter.go`), making Hylla a worse evidence source than Read for this specific verification. This is the correct discipline per the Hylla Query Hygiene rule "Skip Hylla entirely for ... files changed since last ingest" — both `internal/service/search/dql.go` and `internal/service/scope/filter.go` post-date the active snapshot.
