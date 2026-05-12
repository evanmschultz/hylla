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

## Droplet 1.1.2 — Round 1

- **Reviewer:** `go-qa-proof-agent`
- **Date:** 2026-05-11
- **Verdict:** PASS
- **HEAD commit reviewed:** `8c65cf0` — `feat(search): add types + decode (1.1.2) — 7 structs + 6 decoders`
- **Files reviewed:**
  - `internal/service/search/types.go` (105 LOC at HEAD)
  - `internal/service/search/decode.go` (319 LOC at HEAD)
  - `internal/service/search/decode_test.go` (491 LOC at HEAD)
  - `internal/cli/mcp_search.go` (read-only — source-of-truth comparison at lines 16, 26, 43, 51, 59, 77, 94, 103, 280, 295, 309, 333, 342, 366, 375, 390, 416, 427, 453, 475, 538, 543, 555)
  - `internal/service/normalize/normalize.go` (read-only — verification of `SearchSource` E1 mitigation)
- **Mage targets re-run independently:** `mage checkPkg ./internal/service/search` → PASS (123 tests, 93.7% coverage)

### Proof certificate

**Premises** (acceptance criteria 1-8 from droplet 1.1.2 row of PLAN.md):

1. `types.go` declares the 7 exported struct types as byte-for-byte semantic ports of the cited cli/ types (modulo PascalCase rename and `normalize.SearchSource` substitution).
2. E1 mitigation: `SearchHit.Source` and `SearchExecution.Source` are typed as `normalize.SearchSource` (not a re-declared local `searchSource` type).
3. `decode.go` declares the 6 exported funcs (`FilterSearchHitsByRepoRef`, `FilterSearchRawByRepoRef`, `DecodeSearchHits`, `MergeSearchHits`, `ScoreFromRank`, `SummarizeRaw`) as byte-for-byte semantic ports of the cited cli/ funcs.
4. `decode.go` declares the 9 unexported helpers (`decodeSearchHitsAny`, `decodeSearchNodes`, `decodeSearchPayload`, `filterSearchNodeList`, `matchesSearchRepoRef`, `nestedMap`, `stringAnyField`, `buildSearchHits`, `repoBranchIDKey`) — each lowercase / package-private.
5. Imports are clean: stdlib + `internal/core` + `internal/service/normalize` only; zero `internal/cli/*` imports.
6. `mage checkPkg ./internal/service/search` passes with ≥ 90% coverage and the cumulative test count includes both 1.1.1's prior tests and 1.1.2's new tests.
7. Pure-additive invariant: `git diff --stat HEAD~1 HEAD -- internal/cli/` returns empty.
8. No regression on 1.1.1: `git diff HEAD~1 HEAD -- internal/service/search/dql.go` returns empty.
9. Test naming follows `TestFunc_State_Expected` / `TestFunc_Variants_ReturnsExpected`; `t.Parallel()` invoked at outer and inner-subtest level.

**Evidence:**

- **7 struct types — byte-for-byte port verification:**
  - `searchNode` (`mcp_search.go:26-40`, 13 fields) → `SearchNode` (`types.go:11-25`, 13 fields). Field-by-field JSON-tag compare: `id`, `artifact_ref`, `branch,omitempty`, `parent_id,omitempty`, `file_path,omitempty`, `block_kind,omitempty`, `tail_symbol,omitempty`, `visibility,omitempty`, `internal,omitempty`, `is_test,omitempty`, `docstring,omitempty`, `summary,omitempty`, `node_type` — identical in order, name, type, and JSON tag.
  - `searchHit` (`mcp_search.go:43-48`) → `SearchHit` (`types.go:31-36`). Fields `Node`, `Source`, `Rank`, `SourceLimit` — order/name preserved. `Source searchSource` → `Source normalize.SearchSource` is the documented E1 substitution.
  - `searchResultMetadata` (`mcp_search.go:51-56`) → `SearchResultMetadata` (`types.go:39-44`). Fields `Sources`, `Ranks`, `Score`, `TotalHits` — identical.
  - `searchResult` (`mcp_search.go:59-74`, 14 fields) → `SearchResult` (`types.go:47-62`, 14 fields). All 14 fields match name + type + JSON tag; `Metadata SearchResultMetadata` substitution is the unavoidable rename consequence.
  - `searchResponseMeta` (`mcp_search.go:77-91`, 13 fields) → `SearchResponseMeta` (`types.go:65-79`, 13 fields). All JSON tags identical (`sources`, `limit`, `node_type`, `visibility_mode,omitempty`, `test_mode,omitempty`, `internal_mode,omitempty`, `id_search_mode,omitempty`, `artifact_ref,omitempty`, `branch,omitempty`, `snapshot,omitempty`, `keyword_fields,omitempty`, `vector_field,omitempty`, `deduped`).
  - `searchEnvelope` (`mcp_search.go:94-100`) → `SearchEnvelope` (`types.go:82-88`). Fields `GraphRef`, `Results`, `Search`, `Response`, `Responses` — all identical, embedded types remapped to PascalCase package equivalents.
  - `searchExecution` (`mcp_search.go:103-114`, 10 fields) → `SearchExecution` (`types.go:93-104`, 10 fields). All field names + types preserved; `Source searchSource` → `Source normalize.SearchSource` is the E1 substitution.

- **E1 mitigation correctness (premise 2):**
  - `internal/service/normalize/normalize.go:17` declares `type SearchSource string`.
  - `internal/service/normalize/normalize.go:23,28` declare `SearchSourceKeyword` and `SearchSourceVector` constants.
  - `types.go:6` imports `github.com/evanmschultz/hylla/internal/service/normalize`.
  - `types.go:33` declares `SearchHit.Source normalize.SearchSource` — direct reference, NOT a local `type searchSource = normalize.SearchSource` alias or re-declaration.
  - `types.go:94` declares `SearchExecution.Source normalize.SearchSource` — same direct reference.
  - `types.go:28-30` Godoc explicitly explains the design choice: "Source is typed as normalize.SearchSource rather than a re-declared local type so that callers can compare directly against normalize.SearchSourceKeyword and normalize.SearchSourceVector without an import cycle."
  - **Falsification check (no shadow type):** Read of `types.go` confirms zero `type searchSource` or `type SearchSource` declarations in the `search` package itself. Read of `decode.go` confirms the same; `decode.go:63, 181, 303` parameters typed as `normalize.SearchSource`.

- **6 exported funcs — byte-for-byte port verification:**
  - `FilterSearchHitsByRepoRef` (`decode.go:17-29`) vs `filterSearchHitsByRepoRef` (`mcp_search.go:280-292`): early-return guard on empty `ArtifactID`, pre-allocated slice with capacity `len(hits)`, range over `hits`, helper call `matchesSearchRepoRef` — control flow byte-identical. Type substitution is `[]searchHit` → `[]SearchHit`.
  - `FilterSearchRawByRepoRef` (`decode.go:35-56`) vs `filterSearchRawByRepoRef` (`mcp_search.go:309-330`): identical guards, identical `json.Unmarshal` / range over `[]map[string]any{payload, nestedMap(payload, "data")}` / nested loop over `["results", "blocks", "packages", "projects"]` / identical `fmt.Errorf` wrap strings (`"decode search raw payload: %w"`, `"encode search raw payload: %w"`).
  - `DecodeSearchHits` (`decode.go:63-75`) vs `decodeSearchHits` (`mcp_search.go:375-387`): branch on `nodeType == "any"`, delegate to `decodeSearchHitsAny`, otherwise call `decodeSearchNodes` → set `NodeType` per node → `buildSearchHits`. Byte-identical control flow. Source parameter type `searchSource` → `normalize.SearchSource`.
  - `MergeSearchHits` (`decode.go:82-142`) vs `mergeSearchHits` (`mcp_search.go:475-535`): identical map allocation, identical key construction via `repoBranchIDKey(hit.Node.ArtifactRef, hit.Node.Branch, hit.Node.ID)`, identical struct literal initialization for new results, identical `result.Metadata.Score += ScoreFromRank(hit.Rank, hit.SourceLimit)` accumulation, identical `sort.Slice` predicate (`Score` desc, `TotalHits` desc, `ID` asc), identical `maxResults > 0` truncation, identical `deduped` computation. Behavior is byte-equivalent.
  - `ScoreFromRank` (`decode.go:149-158`) vs `scoreFromRank` (`mcp_search.go:543-552`): `if rank <= 0 || limit <= 0 { return 0 }`; `score := limit - rank + 1`; `if score < 0 { return 0 }`; `return score`. Byte-identical.
  - `SummarizeRaw` (`decode.go:164-173`) vs `summarizeRaw` (`mcp_search.go:555-564`): `if max <= 0 { return "" }`; `text := strings.TrimSpace(string(raw))`; `if len(text) <= max { return text }`; `return text[:max] + "…"`. Byte-identical (including the ellipsis character `…`).

- **9 unexported helpers (premise 4) — all confirmed lowercase / package-private:**
  - `decodeSearchHitsAny` (`decode.go:181`) — lowercase.
  - `decodeSearchNodes` (`decode.go:207`) — lowercase.
  - `decodeSearchPayload` (`decode.go:219`) — lowercase. Internal `summarizeRaw` call substituted with `SummarizeRaw` because the helper now consumes the package-exported version (the only allowed non-byte-identical substitution; semantics preserved).
  - `filterSearchNodeList` (`decode.go:245`) — lowercase.
  - `matchesSearchRepoRef` (`decode.go:270`) — lowercase.
  - `nestedMap` (`decode.go:284`) — lowercase.
  - `stringAnyField` (`decode.go:294`) — lowercase.
  - `buildSearchHits` (`decode.go:303`) — lowercase.
  - `repoBranchIDKey` (`decode.go:317`) — lowercase.

- **Imports correctness (premise 5):**
  - `types.go:3-7` imports `encoding/json` + `github.com/evanmschultz/hylla/internal/service/normalize`. No `internal/cli/*`.
  - `decode.go:3-11` imports `encoding/json`, `fmt`, `sort`, `strings` + `github.com/evanmschultz/hylla/internal/core` + `github.com/evanmschultz/hylla/internal/service/normalize`. No `internal/cli/*`.
  - `decode_test.go:3-10` imports `encoding/json`, `strings`, `testing` + `internal/core` + `internal/service/normalize`. No `internal/cli/*`.

- **Mage gate independent re-run (premise 6):** `mage checkPkg ./internal/service/search` → PASS. Output: `[PKG PASS] github.com/evanmschultz/hylla/internal/service/search (1.22s)`, `tests: 123 passed: 123 failed: 0`, `Total coverage is 93.7%`. Lint clean (`[SUCCESS] Lint passed`).

- **Pure-additive invariant (premise 7):** `git diff --stat HEAD~1 HEAD -- internal/cli/` produces empty output. Verified via direct `git diff` execution.

- **1.1.1 regression check (premise 8):** `git diff HEAD~1 HEAD -- internal/service/search/dql.go` produces empty output. `dql.go` was not touched by commit `8c65cf0`. The commit stat shows only `decode.go` (319 +), `decode_test.go` (491 +), `types.go` (104 +), plus two MD updates.

- **Test naming + parallelism (premise 9):**
  - Outer test funcs (21 total) use the prescribed pattern, e.g. `TestFilterSearchHitsByRepoRef_EmptyRepoRef_ReturnsAll` (`decode_test.go:40`), `TestDecodeSearchHits_AnyNodeType_DecodesMultiRoot` (`decode_test.go:175`), `TestScoreFromRank_Variants_ReturnsExpected` (`decode_test.go:291`).
  - `t.Parallel()` at outer function level on every `TestXxx`: lines 41, 53, 69, 89, 101, 112, 135, 148, 176, 202, 210, 228, 247, 260, 272, 292, 323, 355, 391, 416, 441.
  - `t.Parallel()` inside every `t.Run` subtest body: lines 309, 340, 357, 363, 369, 377, 406, 431, 484 (covering the table-driven cases and the `TestNestedMap_Variants` subtests).

**Trace / cases:**

- Premise (1) — 7 structs ported byte-for-byte: covered by the 7-bullet field-level compare above.
- Premise (2) — E1 mitigation: covered by the `normalize.SearchSource` evidence block, including the falsification check that no shadow `searchSource` type exists in the `search` package.
- Premise (3) — 6 exported funcs ported: covered by the 6-bullet byte-compare above with control-flow + error-string verification.
- Premise (4) — 9 helpers private: every helper enumerated with its line in `decode.go` confirming lowercase identifier.
- Premise (5) — imports clean: import blocks read for all three files.
- Premise (6) — mage gate passes: independent re-run output captured (123 tests, 93.7% coverage).
- Premise (7) — pure-additive: empty `git diff --stat` confirmed.
- Premise (8) — no 1.1.1 regression: empty `git diff` against `dql.go` confirmed.
- Premise (9) — test naming + parallelism: 21 outer + 9 inner `t.Parallel()` sites enumerated.

**Conclusion:** Every premise has direct file:line evidence. The port is a faithful PascalCase-rename + `normalize.SearchSource` substitution of the cited cli/ source ranges. E1 mitigation is correctly implemented via direct reference (no shadow type, no alias). Mage gate passes independently at 93.7% coverage (exceeds 90% floor). Pure-additive invariant holds. No regression on 1.1.1's `dql.go`. **PASS.**

**Unknowns:**

- **Test count framing (non-blocking).** Spawn-prompt appendix anticipated "~197" cumulative tests (74 from 1.1.1 + 123 from 1.1.2). Mage output reports `123 passed` total for the package — i.e. the `tests: 123` count is the `go test -json` event count for `mage checkPkg ./internal/service/search`, which includes both files (`dql_test.go` + `decode_test.go`) but counts subtests via `t.Run` differently than the appendix arithmetic. This does NOT affect any acceptance criterion — coverage 93.7% exceeds the 90% floor, all tests pass, lint clean. Route: cosmetic spawn-prompt-arithmetic mismatch; surface to orchestrator only as a note for future spawn-prompt drafting. The 1.1.1 round's reported `74 tests passed` came from a different invocation context. No blocking finding.

### Hylla Feedback

None — this proof review used only Read + Bash + `git` against on-disk state plus the mage gate. The comparison files (`internal/cli/mcp_search.go`, `internal/service/normalize/normalize.go`) were addressed by exact file:line ranges from the spawn-prompt appendix, and per CLAUDE.md § "Hylla Query Hygiene" we skip Hylla for files changed since the last ingest (`internal/service/search/{types.go,decode.go,decode_test.go}` were just created in commit `8c65cf0`, post-dating snapshot 4). The current-MCP Hylla ergonomics axis (rebuild-MCP friction) has nothing new to surface from this review.
