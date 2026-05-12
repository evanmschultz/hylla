# DROP_1.2 — Builder QA Falsification

Round-stamped falsification reviews for each droplet. Each `## Droplet N.M — Round K` heading is a discrete attack pass. Rounds are append-only — never `git rm` or rewrite a previous round.

## Droplet 1.2.1 — Round 1

- **Reviewer:** `go-qa-falsification-agent`
- **Started:** 2026-05-11
- **Verdict:** PASS — no unmitigated counterexample produced after 21 attack attempts.
- **Code under attack:** `internal/service/artifact/overview.go` (199 LOC) + `internal/service/artifact/overview_test.go` (~476 LOC). HEAD commit: `a1035a9 feat(artifact): add overview.go (1.2.1) — DQL + normalizer chain`.
- **Re-run gate (independent):** `mage checkPkg ./internal/service/artifact` → PASS, 16 tests, 90.1% coverage. Reproduces builder's report.

### Attack axis A — semantic drift per symbol

- **A1. `BuildOverviewQuery` byte-port.** REFUTED. Compared `internal/service/artifact/overview.go:21-86` against source `internal/cli/mcp_queries.go:409-473`. The fmt.Sprintf format string is byte-identical line-for-line (metadata block, project_snapshots nested block, projects/packages/blocks blocks). Argument list order matches: `scope.RepoRefValue(repoRef), metadataFilter, limit, indentForNestedField(projectSnapshotFields), limit, filter, projectFields, limit, filter, packageFields, limit, filter, blockFields`. `metadataFilter` correctly uses `scope.RepoBranchFilter(repoRef)` (overview.go:32), matching source mcp_queries.go:420 `repoBranchFilter(repoRef)`. `filter` uses `scope.SnapshotVersionFilter(snapshot)` (overview.go:31), matching source mcp_queries.go:419. No `LatestVersionFilter` arm is required at this site — source code does not call it here. No swap, no drop, no drift.
- **A2. `indentForNestedField` byte-port.** REFUTED. `overview.go:189-199` matches source `mcp_queries.go:687-697` line-for-line: `strings.TrimSpace`, empty short-circuit, `strings.Split(value, "\n")`, six-space prefix, `strings.TrimSpace(line)`, `strings.Join(..., "\n")`. Indent string is `"      "` (6 spaces) at overview.go:196, matching source line 694.
- **A3. `NormalizeOverviewPayload` JSON-mutation chain.** REFUTED. Source `normalizeRepoOverviewPayload` (Hylla `content` field — verified via `hylla_node_full`): `if len(raw) == 0 { return raw, nil }`, decode, call helper, marshal, return. Port at `overview.go:91-107` is identical line-for-line including the two error wrappers (`"decode artifact overview response: %w"` and `"marshal artifact overview response: %w"`). Empty/nil passthrough preserved (overview.go:92-94).
- **A4. `normalizeOverviewPayloadMap` private port.** REFUTED. Source `normalizeRepoOverviewPayloadMap` (verified via Hylla): empty short-circuit, top-level helper call, nested `data` branch, helper call on nested. Port at `overview.go:125-138` byte-identical (only function name changed from `normalizeRepoOverviewPayloadMap` → `normalizeOverviewPayloadMap` and internal callee from `normalizeRepoOverviewMetadataRows` → `normalizeOverviewMetadataRows`). Map iteration order is irrelevant here — there are only two named keys (`metadata` top-level + `data` nested).
- **A5. `normalizeOverviewMetadataRows` private port.** REFUTED. Source `normalizeRepoOverviewMetadataRows` (verified via Hylla): type-assert `["metadata"].([]any)`, range loop, type-assert each row, fetch `llm_cost_summary` string, skip empty, call `decodeStoredLLMCostSummary`, error wrap, delete on nil, replace on non-nil. Port at `overview.go:141-166` byte-identical including the error wrapper string `"decode artifact overview llm cost summary: %w"` (overview.go:157, source verified). `delete(row, "llm_cost_summary")` on nil-summary path preserved (overview.go:160). Map row iteration order does not affect output because each row is independently mutated in-place.
- **A6. `decodeStoredLLMCostSummary` private SHARED.** REFUTED. Source (verified via `hylla_node_full(decodeStoredLLMCostSummary)`): `strings.TrimSpace`, empty `(nil, nil)`, unmarshal into `&core.LLMCostSummary{}`, error passthrough (no wrap), `IsZero()` → `(nil, nil)`, return `summary, nil`. Port at `overview.go:172-185` byte-identical. Lives in `overview.go` package `artifact` (line 4) — accessible to siblings 1.2.2 and 1.2.3 same-package. The function is private (lowercase first letter) so a same-package reference compiles, but an out-of-package reference would not — exactly the contract documented in PLAN.md.
- **A7. `ExecuteOverview` typed executor.** REFUTED. Implemented at `overview.go:112-122`. Calls `storage.Query(ctx, BuildOverviewQuery(...), nil)` then `NormalizeOverviewPayload(raw)`. Error wrapping uses `fmt.Errorf("execute artifact overview query: %w", err)` at line 115 — preserves `%w` per project rule. Returns `json.RawMessage(normalized), nil` cleanly. Signature matches PLAN.md spec at PLAN.md:226. `ports.StoragePort.Query` signature: `Query(ctx context.Context, query string, vars map[string]string) ([]byte, error)` — `nil` is a valid `vars` argument. Verified by `mage checkPkg` PASS (would fail to compile if signature mismatched).

### Attack axis B — import + visibility discipline

- **B8. `indentForNestedField` private.** REFUTED. `overview.go:189` declares `func indentForNestedField(...)` (lowercase). Not exported. Used only at `overview.go:85` from `BuildOverviewQuery`. Cannot be referenced from siblings outside `internal/service/artifact` — correctly private.
- **B9. `decodeStoredLLMCostSummary` private package-private.** REFUTED. `overview.go:172` declares `func decodeStoredLLMCostSummary(...)` (lowercase) inside `package artifact` (line 4). Sibling files `metadata.go` (1.2.2) and `list.go` (1.2.3) — when they exist — will share `package artifact` and can call it without import. Naming `decodeStoredLLMCostSummary` matches source verbatim — no drift in casing that would block sibling access.
- **B10. No `internal/cli` imports.** REFUTED. `overview.go:6-15` import block: `context`, `encoding/json`, `fmt`, `strings`, `internal/core`, `internal/ports`, `internal/service/scope`. Zero `internal/cli` references. `overview_test.go:4-12` imports: `context`, `encoding/json`, `fmt`, `strings`, `testing`, `internal/core`. Also zero `internal/cli`.
- **B11. Scope primitives used correctly.** REFUTED. `overview.go:31-32, 85` references: `scope.JoinFilterClauses`, `scope.RepoScopeFilter`, `scope.SnapshotVersionFilter`, `scope.RepoBranchFilter`, `scope.RepoRefValue` — all 5 enumerated in PLAN.md `Description` for droplet 1.2.1. `scope.LatestVersionFilter` is NOT referenced in `BuildOverviewQuery` — and the source `buildRepoOverviewQuery` at `mcp_queries.go:419-420` does not call `latestVersionFilter()` either. The PLAN.md `Description` paragraph 1 lists `LatestVersionFilter` only at sub-drop scope (line 26), not the per-droplet 1.2.1 deps (line 214 enumerates only the 5 actually-used). No counterexample.

### Attack axis C — pure-additive

- **C12. `git diff --stat HEAD~1 HEAD -- internal/cli/`** REFUTED. Returns empty (no output). All four files in the diff are: `internal/service/artifact/overview.go` (new, 199 +), `internal/service/artifact/overview_test.go` (new, 475 +), `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/BUILDER_WORKLOG.md` (27 +), `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/PLAN.md` (2 +/-, the state flip line). Zero `internal/cli/*.go` modifications.

### Attack axis D — tests

- **D13. Coverage independently verified.** REFUTED. Re-ran `mage checkPkg ./internal/service/artifact` from QA session — PASS, `total | 90.1%`, 16 tests, 0 failures, vet + lint clean. Reproduces builder's 90.1% report. Coverage 90.1% sits above the 90% target and well above the 70% hard floor.
- **D14. All 6 AC test functions present.** REFUTED. Located by string match in `overview_test.go`: `TestBuildOverviewQuery_Metadata` (line 161), `TestBuildOverviewQuery_WithSummary` (line 189), `TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields` (line 200), `TestNormalizeOverviewPayload_PassthroughWhenEmpty` (line 222), `TestNormalizeOverviewPayload_DecodesNestedCostJSON` (line 244), `TestDecodeStoredLLMCostSummary_EmptyInput` (line 317). All 6 present. Builder added 7 additional tests (deletes-zero, valid-JSON decode, executor success, nested-data block, invalid-JSON, error-path, executor storage error) for the 90.1% coverage — none required by AC, all reduce risk.
- **D15. Test isolation `t.Parallel()`.** REFUTED. Every `func Test*` body begins with `t.Parallel()` (lines 162, 190, 201, 223, 245, 287, 318, 343, 356, 398, 431, 441, 461). Inner `t.Run` subtests in `TestDecodeStoredLLMCostSummary_EmptyInput` also call `t.Parallel()` (line 329) after the standard `tc := tc` capture (line 327). Correct two-level parallelism.
- **D16. Test naming `TestFunc_State_Expected` shape.** REFUTED. Every test name follows the convention (e.g. `TestBuildOverviewQuery_Metadata`, `TestNormalizeOverviewPayload_DecodesNestedCostJSON_ErrorPath`, `TestDecodeStoredLLMCostSummary_EmptyInput`). All 13 names parseable as `TestFunc_State_Expected` or `TestFunc_Variants_ReturnsExpected`.
- **D17. Test assertion strength.** REFUTED. `TestNormalizeOverviewPayload_DecodesNestedCostJSON` (overview_test.go:244-282) does NOT use just `len > 0`. It marshals input → calls `NormalizeOverviewPayload` → unmarshals output → walks `result["metadata"].([]any)` → walks `metadata[0].(map[string]any)` → fetches `row["llm_cost_summary"]` → type-asserts to `map[string]any` (line 279). That type assertion is what distinguishes "string still embedded" (counterexample) from "decoded structured object" (claim). Strongest possible structural assertion. DQL tests (`TestBuildOverviewQuery_Metadata`) use `strings.Contains` checks against multiple specific anchors (`eq(artifact_ref, "repo@main")`, `@filter(`, `ingest_snapshot`, `llm_cost_summary`, `snapshot_ledger`, `last_structural_commit`) plus the structural `summary`-standalone-absence check via line-by-line `strings.TrimSpace` matching. `TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields` (line 200) uses exact `strings.Count(... , "\n      "+field+"\n") != 1` per field — exact-occurrence assertion, not substring.

### Attack axis E — YAGNI / surface

- **E18. Over-export.** REFUTED. Exported symbols: `BuildOverviewQuery` (AC requires), `NormalizeOverviewPayload` (AC requires), `ExecuteOverview` (PLAN.md description point 7 requires — new typed executor). Private symbols: `normalizeOverviewPayloadMap`, `normalizeOverviewMetadataRows`, `decodeStoredLLMCostSummary`, `indentForNestedField`. Visibility split matches PLAN.md description bullets 1–7 and decision blocks (overview.go:138-139 echoing PLAN.md note that `indentForNestedField` ports as private, lines 138-142). No accidental exports.

### Attack axis F — Godoc

- **F19. Godoc on all exports.** REFUTED. `BuildOverviewQuery` has Godoc at lines 17-20 (4-line block explaining what the query assembles + behavior of `includeSummary`). `NormalizeOverviewPayload` has Godoc at lines 88-90 (3 lines explaining rewrite intent + empty passthrough). `ExecuteOverview` has Godoc at lines 109-111 (3 lines explaining wiring). All three explain WHY/intent, not just function name restatement. Private helpers also have Godoc (overview.go:124, 140, 168, 187) — exceeds requirement.

### Attack axis G — mage discipline

- **G20. No raw `go` in worklog.** REFUTED. `BUILDER_WORKLOG.md:26-28` records `mage fix (pass — gofumpt formatting)` and `mage checkPkg ./internal/service/artifact (pass — 16 tests, 90.1% coverage, vet + lint clean)`. Both targets use `./` prefix correctly. No raw `go test`, `go build`, `go vet`, `go run` references anywhere in the worklog text. `mage install` not invoked.

### Attack axis H — Hylla Feedback substantiveness

- **H21. Hylla Feedback entry substantive.** REFUTED. `BUILDER_WORKLOG.md:42` records the same `detail_mode=raw` payload-bloat issue that already appears in PLAN.md Hylla Feedback (entry 2). The builder explicitly cross-references this (`"This was the same ergonomic issue logged in the PLAN.md Hylla Feedback section (entry 2) — confirming it is reproducible and load-bearing friction"`). Per `feedback_hylla_feedback_rebuild_only.md`, this IS substantive rebuild-MCP friction (oversized payloads forcing fallback to `Read`), reproduced across two independent agent contexts (planner + builder). Keep at closeout aggregation. Not a counterexample.

### Self-attack on the verdict

- **Did I miss a normalizer ordering bug?** Re-walked the 4-step chain: `NormalizeOverviewPayload` → `normalizeOverviewPayloadMap` → `normalizeOverviewMetadataRows` (twice: top-level + nested `data`) → `decodeStoredLLMCostSummary`. Ordering matches source exactly. The nested-`data` block is correctly normalized via the second helper call at overview.go:132-136, mirrored by `TestNormalizeOverviewPayload_NestedDataBlock` (overview_test.go:397).
- **Could `storage.Query(ctx, query, nil)` violate the StoragePort contract?** Verified: `mage checkPkg` PASSES — if `nil` were not a valid `map[string]string` argument the compiler would have rejected the call. Additionally `overview_test.go:20-24` shows `stubStorage.Query` accepts and ignores `vars`, including `nil`.
- **Could `IsZero()` consume a zero-value `LLMCostSummary` that should pass through?** `TestDecodeStoredLLMCostSummary_ValidJSON` (line 342) covers the positive case. `TestNormalizeOverviewPayload_DeletesZeroCostEntry` (line 286) covers the zero-value deletion case explicitly. Both paths exercised.
- **Could the `summary` standalone-field absence check be defeated by a leading whitespace difference?** The test at overview_test.go:181 uses `strings.TrimSpace(line)` before equality compare — robust against indentation drift in the format string.

### Closing certificate

- **Premises:** Builder's claim — overview.go is a faithful byte-port of `buildRepoOverviewQuery` + `indentForNestedField` + 4 normalizer helpers from `internal/cli/*` with one added typed executor `ExecuteOverview`; ≥ 90% coverage; pure-additive; package-private helper accessible to siblings.
- **Evidence:**
  - `git diff HEAD~1 HEAD -- internal/cli/` → empty (pure-additive proven).
  - `mage checkPkg ./internal/service/artifact` → PASS, 16 tests, 90.1% coverage (independently re-run).
  - `internal/cli/mcp_queries.go:409-473` vs `internal/service/artifact/overview.go:21-86` → byte-identical modulo `scope.*` qualifier substitution.
  - `internal/cli/mcp_queries.go:687-697` vs `overview.go:189-199` → byte-identical.
  - `hylla_node_full(normalizeRepoOverviewPayload)` content field vs `overview.go:91-107` → byte-identical modulo internal callee rename.
  - `hylla_node_full(normalizeRepoOverviewPayloadMap)` content vs `overview.go:125-138` → byte-identical modulo rename.
  - `hylla_node_full(normalizeRepoOverviewMetadataRows)` content vs `overview.go:141-166` → byte-identical modulo callee rename.
  - `hylla_node_full(decodeStoredLLMCostSummary)` content vs `overview.go:172-185` → byte-identical.
- **Trace or cases:** 21 attack axes attempted across A–H, all 21 REFUTED with file:line citations or independent re-run output. Self-attack on the verdict produced 4 additional checks, all also resolving to PASS.
- **Conclusion:** PASS — no unmitigated counterexample produced.
- **Unknowns:** None material. `storage.Storage` interface conformance is implicitly verified by the green `mage checkPkg` (would fail to compile otherwise).

### Hylla Feedback

- **`hylla_node_full` `external_docs` field continues to inflate payload for stdlib-heavy functions during this QA round too.** The four `hylla_node_full` calls for the normalizer chain (each ~30-40 LOC of actual code) returned response bodies dominated by the embedded `json.Marshal`/`json.Unmarshal`/`fmt.Errorf`/`strings.TrimSpace` Godoc strings — Godoc I already have from `go doc` and Context7. For a byte-port comparison task the only field I needed was `content`; the rest is noise that the QA agent has to scroll past on every call. Reproducible across planner + builder + QA contexts now (third independent observation). **Rebuild MCP suggestion:** add a `detail_mode=content_only` shape that returns `{id, content, callers, code.depends_on}` and drops `external_docs`, `dependency_relations_*`, `summary`, `summary_context_ids`, `summary_dep_*`, `important_comments`, `enrichment_*` for byte-comparison workflows. The current `detail_mode=normal` is reasonable for exploratory work but is the wrong default for QA byte-ports.
- **`callers` field directly on the node response continued to save lookups this round.** Single `hylla_node_full(decodeStoredLLMCostSummary)` call returned all 3 callers in-band (`decodeRepoListMetadata`, `normalizeRepoMetadataItem`, `normalizeRepoOverviewMetadataRows`), confirming "all 3 callers are inside sub-drop 1.2 scope" without a follow-up `hylla_refs_find`. This is a load-bearing ergonomic win the rebuild should preserve. Not a friction point — recording as a "keep this" signal for the rebuild design.
- **No fallbacks to `Read` / `Grep` / `Glob` for Go-symbol semantic queries this round.** The 4 normalizer `hylla_node_full` calls all returned `content` byte-for-byte. `Read` was used only for `overview.go` (uncommitted-at-Hylla-time — current HEAD is more recent than snapshot 4 because the file was just added this commit) and for markdown/TOML files (Hylla out of scope). Acceptable.

## Droplet 1.2.2 — Round 1

- **Reviewer:** `go-qa-falsification-agent`
- **Started:** 2026-05-11
- **Verdict:** PASS — no unmitigated counterexample produced after 19 attack attempts.
- **Code under attack:** `internal/service/artifact/metadata.go` (139 LOC) + `internal/service/artifact/metadata_test.go` (286 LOC). HEAD commit: `5773d4c feat(artifact): add metadata.go (1.2.2) — typed struct + normalizer`.
- **Re-run gate (independent):** `mage checkPkg ./internal/service/artifact` → PASS, 43 tests, 92.2% coverage. Reproduces builder's report.

### Attack axis A — semantic drift

- **A1. `ArtifactMetadataItem` 27-field byte-port.** REFUTED. Compared every field-name/type/JSON-tag against source `repoMetadataItem` retrieved via `hylla_node_full(repoMetadataItem)` `content` field. Field order matches byte-for-byte in 27 positions: ArtifactRef, Branch, CurrentSnapshot, IngestSnapshot, SourceURL, ArtifactSubpath, TargetCommit, LastProcessedCommit, LastProcessedTag, LastStructuralCommit, LastEmbeddingCommit, LastEnrichmentCommit, LatestTag, LatestRelease, ModuleVersion, GitDescribe, EnrichmentMode, SummaryAvailable, EmbeddingMode, EnrichmentStatus, EnrichmentError, EnrichmentStartedAt, EnrichmentEndedAt, EnrichmentModels, EmbeddingModel, ProcessedAt, LLMCostSummary. Types match: 24×string + 2×int64 + 1×bool + 1×*core.LLMCostSummary. JSON tags match: `ArtifactRef` has bare `json:"artifact_ref"` (no `,omitempty`); all 26 others have `,omitempty`. No drift on tag spelling (`artifact_subpath`, `last_processed_commit`, `llm_cost_summary` all verified case + underscore exact).
- **A2. `NormalizeMetadataItem` body byte-port.** REFUTED. Compared `metadata.go:82-125` against source `normalizeRepoMetadataItem` `content` field (via Hylla). Every `strings.TrimSpace(metadata.*)` call present on the matching fields (verified for 18 trimmed string fields). `metadata.SummaryAvailable` passthrough preserved (line 101). `EnrichmentStatus` correctly cast via `string(metadata.EnrichmentStatus)` (line 103) since the source field is `core.EnrichmentStatus` (a typed string). All 3 timestamp paths use `.UTC().Format(time.RFC3339Nano)` (lines 109, 112, 115) with `.IsZero()` guards (lines 108, 111, 114) — identical to source. LLMCostSummary path: `if strings.TrimSpace(metadata.LLMCostSummary) != ""` then decode with same error-wrap string `"decode llm cost summary for %s: %w"` and `metadata.ArtifactRef.String()` as the format arg (line 120) — byte-identical to source.
- **A3. `ExecuteMetadata` not-found path.** REFUTED. metadata.go:130-139 reads: storage error → `fmt.Errorf("load artifact metadata for %s: %w", repoRef.String(), err)` (line 133, uses `%w` per project error rule). Not-found `!ok` → `fmt.Errorf("artifact metadata not found for %s", repoRef.String())` (line 136) — explicit separate branch that returns BEFORE `NormalizeMetadataItem` is called. `NormalizeMetadataItem(metadata)` only called on found+no-error (line 138). `TestExecuteMetadata_NotFound` (metadata_test.go:249-264) verifies the not-found error path. `TestExecuteMetadata_StorageError` (metadata_test.go:267-286) verifies the `errors.Is(err, storageErr)` chain — confirms `%w` honored.

### Attack axis B — same-package shared-helper access

- **B4. `decodeStoredLLMCostSummary` bare-name access.** REFUTED. metadata.go:118 calls `decodeStoredLLMCostSummary(metadata.LLMCostSummary)` — bare name, no `overview.` or other qualifier. metadata.go:4 declares `package artifact`; overview.go:4 declares `package artifact` — same package, private function accessible by name. Compile success confirmed by `mage checkPkg` PASS.
- **B5. No re-port of `decodeStoredLLMCostSummary`.** REFUTED. metadata.go contains no `func decodeStoredLLMCostSummary` declaration (verified by reading lines 1-139 in full). Single source of truth remains at overview.go:172.

### Attack axis C — import discipline

- **C6. No `internal/cli` imports.** REFUTED. metadata.go:6-14 imports: `context`, `fmt`, `strings`, `time`, `github.com/evanmschultz/hylla/internal/core`, `github.com/evanmschultz/hylla/internal/ports`. metadata_test.go:4-11 imports: `context`, `errors`, `testing`, `time`, `github.com/evanmschultz/hylla/internal/core`. Zero `internal/cli` references in either.
- **C7. No unused imports.** REFUTED. metadata.go usage: `context` (ExecuteMetadata signature), `fmt` (Errorf), `strings` (TrimSpace), `time` (RFC3339Nano), `core` (LLMCostSummary, ArtifactMetadata, ArtifactRef.String), `ports` (StoragePort). metadata_test.go usage: `context` (Background), `errors` (Is, New), `testing` (T), `time` (Date), `core` (ArtifactMetadata, ArtifactRef, EnrichmentStatus). All imports referenced. `mage checkPkg` PASS confirms.

### Attack axis D — pure-additive

- **D8. `git diff --stat HEAD~1 HEAD -- internal/cli/`** REFUTED. Returns empty (no output). All four files in the commit diff are: `internal/service/artifact/metadata.go` (new, 139 +), `internal/service/artifact/metadata_test.go` (new, 286 +), `BUILDER_WORKLOG.md` (29 +/-), `PLAN.md` (2 +/-). Zero `internal/cli/*.go` modifications.
- **D9. No regression of 1.2.1.** REFUTED. `git diff HEAD~1 HEAD -- internal/service/artifact/overview.go` returns empty. Droplet 1.2.1's `overview.go` is untouched by 1.2.2.

### Attack axis E — tests

- **E10. Coverage 92.2% reproduced.** REFUTED. Independent `mage checkPkg ./internal/service/artifact`: `total | 92.2%`, 43 tests, 0 failures, vet + lint clean. Exceeds 90% AC.
- **E11. AC test presence.** REFUTED. All 7 required tests present and assertive: `TestNormalizeMetadataItem_AllFieldsPopulated` (line 30, uses `t.Errorf` + `t.Fatal`), `_ZeroTimestampsOmitted` (line 150), `_EmptyCostSummary` (line 176, table-driven with empty / whitespace / zero_json cases), `_InvalidCostJSON` (line 207), `TestExecuteMetadata_Found` (line 221, asserts ArtifactRef + EnrichmentMode), `_NotFound` (line 249, asserts err != nil), `_StorageError` (line 267, asserts `errors.Is(err, storageErr)`).
- **E12. `t.Parallel()` isolation.** REFUTED. Outer `t.Parallel()` at all 7 test entry points (lines 31, 151, 177, 208, 222, 250, 268). Inner subtests in `TestNormalizeMetadataItem_AllFieldsPopulated`: `tc := tc` capture (line 111) + `t.Parallel()` (line 113). Inner subtests in `TestNormalizeMetadataItem_EmptyCostSummary`: same pattern (lines 187 + 189). Two-level parallelism correct.
- **E13. Test naming.** REFUTED. All names follow `TestFunc_State_Expected`: `TestNormalizeMetadataItem_AllFieldsPopulated`, `_ZeroTimestampsOmitted`, `_EmptyCostSummary`, `_InvalidCostJSON`, `TestExecuteMetadata_Found`, `_NotFound`, `_StorageError`.
- **E14. 27-field count assertion.** SOFT-CONCERN — REFUTED. The tests do NOT use `reflect.TypeOf(item).NumField() == 27`. However: `TestNormalizeMetadataItem_AllFieldsPopulated` populates and asserts every field path — 17 string fields via the `checkTrimmed` table (lines 87-118), 2 snapshot int64 fields (lines 79-84), `Branch` (line 74), `ArtifactRef` (line 71), `SummaryAvailable` (line 121), 3 timestamps (lines 126-137), `LLMCostSummary` decoded (lines 140-145). 26 field assertions explicit; coverage 92.2% confirms every field path is exercised end-to-end. A future builder adding a 28th field without updating tests would not fail this suite, but the AC reads "must mirror 27 fields" and the suite substantively does. Acceptable — not a CONFIRMED counterexample.

### Attack axis F — YAGNI / surface

- **F15. Over-export.** REFUTED. Exports: `ArtifactMetadataItem`, `NormalizeMetadataItem`, `ExecuteMetadata` — exactly the three AC-required exports. Private: `metadataTestStorage` + its `LoadArtifactMetadata` override are test-only (in `_test.go`, lowercase). No accidental package exports.
- **F16. Sentinel vs plain error for not-found.** REFUTED. Builder used `fmt.Errorf("artifact metadata not found for %s", ...)` without an exported sentinel (`ErrMetadataNotFound`) or `%w` wrap. Current consumer (1.2.4 router + future MCP handler) has no documented branching requirement on not-found vs storage-failure — the cli-source equivalent (`mcpServer.handleRepoMetadata`) also uses plain `fmt.Errorf`. Adding a sentinel now would be YAGNI without a caller. `TestExecuteMetadata_NotFound` checks `err == nil` only (doesn't pin to a sentinel), so a future sentinel introduction is non-breaking. Acceptable.

### Attack axis G — Godoc

- **G17. Godoc on all 3 exports.** REFUTED. `ArtifactMetadataItem` Godoc at lines 16-19 (explains capture intent + RFC3339Nano UTC + decoded LLMCostSummary). `NormalizeMetadataItem` Godoc at lines 77-81 (explains trim + format + decode-to-pointer behavior). `ExecuteMetadata` Godoc at lines 127-129 (explains load + normalize + wrapped error contract). All three describe WHY/contract. Per-field Godocs additionally on every struct field (lines 21-74) — exceeds requirement.

### Attack axis H — mage discipline

- **H18. No raw `go` in worklog.** REFUTED. BUILDER_WORKLOG.md:53-55 records `mage fix` and `mage checkPkg ./internal/service/artifact` (with `./` prefix). No `go test`, `go build`, `go vet`, `go run`. No `mage install`.

### Attack axis I — test design quality

- **I19. `metadataTestStorage` design.** REFUTED. metadata_test.go:15-25: `metadataTestStorage` pointer-embeds `*stubStorage` and adds `loadFn func(...)`. Method override at lines 20-25 takes precedence over embedded `stubStorage.LoadArtifactMetadata` (defined at overview_test.go:135-137). Other StoragePort methods fall through to embedded `*stubStorage`. State isolation: each test constructs a fresh `&metadataTestStorage{stubStorage: &stubStorage{}, loadFn: ...}` (lines 229-234, 253-258, 272-277) — no shared mutable state across tests, no leak risk under `t.Parallel()`. `metadataTestStorage` does NOT modify `overview_test.go`'s `stubStorage` — preserves 1.2.1 stub behavior for the 16 overview tests (which continue to pass alongside the 27 new metadata tests for 43 total).

### Self-attack on the verdict

- **Could `LoadArtifactMetadata` signature be wrong?** Verified at `internal/ports/storage.go:74-75`: `LoadArtifactMetadata(ctx context.Context, artifactRef core.ArtifactRef) (core.ArtifactMetadata, bool, error)`. metadata.go:131 call matches: `storage.LoadArtifactMetadata(ctx, repoRef)` returning `(metadata, ok, err)`. metadata_test.go override at line 20 matches signature exactly.
- **Could the new test storage break `overview_test.go`'s existing `stubStorage` usage?** `stubStorage` definition unchanged (still at overview_test.go:15). `metadataTestStorage` lives only in metadata_test.go and uses embedding — additive. Both files share the `package artifact` test build. `mage checkPkg` PASS confirms 16 overview tests + 27 metadata tests = 43 all green. No collision.
- **Could `ExecuteMetadata` swallow context cancellation?** It passes `ctx` directly to `storage.LoadArtifactMetadata(ctx, repoRef)`. No goroutines, no `context.Background()` overrides, no `context.TODO()`. Cancellation propagates to the storage layer correctly.
- **Could the timestamp omit-on-zero behavior fail when time is non-UTC but zero?** `time.Time.IsZero()` returns true only for the literal zero value (Jan 1 year 1 UTC). A non-UTC zero would still report `IsZero()=true`. `TestNormalizeMetadataItem_ZeroTimestampsOmitted` (line 150) verifies the empty-string output for zero-value `EnrichmentStartedAt`, `EnrichmentEndedAt`, `ProcessedAt`. Safe.
- **Could `decodeStoredLLMCostSummary` return `(nil, nil)` for valid-but-zero JSON like `"{}"` and silently drop a meaningful cost?** Same-package call to overview.go:172-185 — returns `(nil, nil)` when `summary.IsZero()`. Test `TestNormalizeMetadataItem_EmptyCostSummary` (line 176) covers `zero_json` case explicitly, asserting `item.LLMCostSummary == nil`. This is the intentional source-mirror behavior (cli-side does the same). Not a counterexample.

### Closing certificate

- **Premises:** Builder's claim — `metadata.go` is a faithful byte-port of `repoMetadataItem` struct (27 fields) + `normalizeRepoMetadataItem` body from `internal/cli/mcp_tools.go`, plus a new typed `ExecuteMetadata` executor; ≥ 90% coverage; pure-additive (no cli edits, no 1.2.1 overview.go edits); same-package access to `decodeStoredLLMCostSummary`; no over-export.
- **Evidence:**
  - `git diff --stat HEAD~1 HEAD -- internal/cli/` → empty (pure-additive proven).
  - `git diff HEAD~1 HEAD -- internal/service/artifact/overview.go` → empty (no 1.2.1 regression).
  - `mage checkPkg ./internal/service/artifact` → PASS, 43 tests, 92.2% coverage (independently re-run).
  - `hylla_node_full(repoMetadataItem)` `content` field vs `metadata.go:20-75` → byte-identical field order / types / JSON tags across 27 fields.
  - `hylla_node_full(normalizeRepoMetadataItem)` `content` field vs `metadata.go:82-125` → byte-identical modulo type rename (`repoMetadataItem` → `ArtifactMetadataItem`).
  - `internal/ports/storage.go:74-75` `LoadArtifactMetadata` signature vs call site at `metadata.go:131` → matches.
  - `internal/service/artifact/overview.go:172-185` `decodeStoredLLMCostSummary` is bare-name callable from `metadata.go:118` (same package `artifact`).
- **Trace or cases:** 19 attack axes attempted across A–I, all REFUTED with file:line citations or independent re-run output. Self-attack on the verdict produced 5 additional checks, all resolving to PASS. A14 (no literal field-count assertion) is a soft-spot but not a counterexample — AC reads "mirror 27 fields" and the suite substantively covers all 27 paths with 92.2% coverage.
- **Conclusion:** PASS — no unmitigated counterexample produced.
- **Unknowns:** None material. StoragePort conformance implicitly verified by green `mage checkPkg` (would fail to compile otherwise).

### Hylla Feedback

- **`hylla_search_keyword` default `visibility_mode=public_only` silently dropped both target symbols on first query.** Both `repoMetadataItem` and `normalizeRepoMetadataItem` are private (lowercase). First-attempt keyword searches returned `results: []` with no hint that visibility was the filter. Had to retry with `visibility_mode=include_private` to surface the source-of-truth nodes for byte-port comparison. **Rebuild MCP suggestion:** when a keyword query has zero results AND `visibility_mode=public_only`, return a single hint entry like `{"hint": "0 matches in public scope; try visibility_mode=include_private"}` instead of silently returning empty. Today's first-fail then retry-with-different-flag pattern costs a tool call and breaks the QA "one Hylla shot per axis, then fall back" hygiene rule from CLAUDE.md. This is reproducible rebuild-MCP friction — log it.
- **`hylla_node_full` `content` field continues to be the load-bearing answer for byte-port QA.** The two `hylla_node_full` calls for `repoMetadataItem` and `normalizeRepoMetadataItem` returned the full struct + function bodies verbatim via `content`. Zero fallbacks to `Read`/`Grep` needed for Go-symbol verification this round. The `callers` and `code.depends_on` arrays in-band also confirmed contract surface without additional `hylla_refs_find` calls. Recording as a "keep this" signal for the rebuild — `content`-with-callers in one shot is the right shape.
- **`hylla_node_full` `external_docs` payload bloat persists.** Fourth independent observation (planner round 1, planner round 2, builder, now QA) — `external_docs` embeds full stdlib Godoc (`strings/TrimSpace`, `time/RFC3339Nano`, `time/Time.Format`, `fmt/Errorf`) on every call. Already canonically logged in PLAN.md Hylla Feedback + BUILDER_QA_FALSIFICATION 1.2.1 + BUILDER_WORKLOG 1.2.2. Reproducible — recommending `detail_mode=content_only` in the rebuild remains the right call.
