# DROP_1.2 — Builder QA Proof

Append a `## Droplet N.M — Round K` section per build-QA proof pass. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build QA (per droplet)" for proof-review obligations.

## Droplet 1.2.1 — Round 1

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-11
- **HEAD commit:** `a1035a9 feat(artifact): add overview.go (1.2.1) — DQL + normalizer chain`
- **Files under review:**
  - `internal/service/artifact/overview.go` (199 LOC per `git diff --stat`; 161 LOC of code per builder)
  - `internal/service/artifact/overview_test.go` (475 LOC per `git diff --stat`)
- **Mage gate re-run:** `mage checkPkg ./internal/service/artifact` → pass (16 tests, 90.1% coverage, lint clean)
- **Verdict:** **PASS**

### Premises

1. The 6 ported symbols (`BuildOverviewQuery`, `indentForNestedField`, `NormalizeOverviewPayload`, `normalizeOverviewPayloadMap`, `normalizeOverviewMetadataRows`, `decodeStoredLLMCostSummary`) are byte-for-byte equivalent to their CLI source-of-truth bodies modulo the agreed-on rename / scope-prefix / Godoc deltas.
2. The new symbol `ExecuteOverview` calls `storage.Query → NormalizeOverviewPayload` in that order with correct error wrapping.
3. Privacy: `indentForNestedField` and `decodeStoredLLMCostSummary` are package-private (lowercase); the design needs `decodeStoredLLMCostSummary` to be shared private within `internal/service/artifact` for droplets 1.2.2 / 1.2.3.
4. Imports correct (no `internal/cli/*`).
5. Pure-additive invariant: no edits to `internal/cli/`.
6. Test coverage: all 6 AC-required tests present, `mage checkPkg` green, coverage ≥ 90%.
7. Godoc on every exported declaration.

### Evidence

- **`BuildOverviewQuery` vs source-of-truth `buildRepoOverviewQuery`** — Read `internal/cli/mcp_queries.go:409-474` and `internal/service/artifact/overview.go:21-86`. Lines compared field-by-field. The DQL string body (lines 33-85 / 421-473), the `fields` / `projectOverviewFieldsList` / `projectFields` / `projectSnapshotFields` / `packageFields` / `blockFields` declarations, the `filter` / `metadataFilter` joiners, and the final `fmt.Sprintf` arg list are character-identical except: (a) Pascal-case function name; (b) the helper calls take a `scope.` package prefix (`scope.JoinFilterClauses`, `scope.RepoScopeFilter`, `scope.SnapshotVersionFilter`, `scope.RepoBranchFilter`, `scope.RepoRefValue` — verified each export exists in `internal/service/scope/filter.go`); (c) added Godoc lines 17-20.
- **`indentForNestedField` vs source-of-truth** — Read `internal/cli/mcp_queries.go:686-697` and `internal/service/artifact/overview.go:187-199`. Function bodies are byte-for-byte identical (`TrimSpace` → `Split("\n")` → six-space prefix → `Join`). Function name unchanged (lowercase). Godoc added.
- **`NormalizeOverviewPayload` vs `normalizeRepoOverviewPayload`** — Hylla `hylla_node_full` content for `github.com/evanmschultz/hylla/internal/cli/normalizeRepoOverviewPayload` returned: empty-input passthrough → `json.Unmarshal` (wrap `"decode artifact overview response: %w"`) → call `normalizeRepoOverviewPayloadMap(payload)` → `json.Marshal` (wrap `"marshal artifact overview response: %w"`) → return. `overview.go:91-107` matches body byte-for-byte modulo (a) Pascal-case rename; (b) inner call site `normalizeOverviewPayloadMap` (renamed package-private); (c) Godoc.
- **`normalizeOverviewPayloadMap` vs `normalizeRepoOverviewPayloadMap`** — Hylla content: empty-len passthrough → `normalizeRepoOverviewMetadataRows(payload)` → nested `payload["data"].(map[string]any)` block → return. `overview.go:125-138` matches body byte-for-byte modulo dropped `Repo` infix on the function name and inner call.
- **`normalizeOverviewMetadataRows` vs `normalizeRepoOverviewMetadataRows`** — Hylla content: assert `container["metadata"].([]any)` → range rows → assert each `row.(map[string]any)` → assert `row["llm_cost_summary"].(string)` with `TrimSpace == ""` skip → `decodeStoredLLMCostSummary` → wrap `"decode artifact overview llm cost summary: %w"` → delete on nil summary → assign on non-nil. `overview.go:141-166` is byte-identical except dropped `Repo` infix on the function name.
- **`decodeStoredLLMCostSummary`** — Hylla content for `github.com/evanmschultz/hylla/internal/cli/decodeStoredLLMCostSummary`: `TrimSpace` → empty returns `(nil, nil)` → `&core.LLMCostSummary{}` → `json.Unmarshal([]byte(raw), summary)` → `IsZero()` returns `(nil, nil)` → return `summary, nil`. `overview.go:172-185` matches byte-for-byte. Function name unchanged (lowercase), as required for shared package-private use.
- **`ExecuteOverview` (new symbol)** — `overview.go:112-122`. Call sequence:
  1. `storage.Query(ctx, BuildOverviewQuery(repoRef, snapshot, limit, includeSummary), nil)` — verified `ports.StoragePort.Query` signature at `internal/ports/storage.go:15` is `Query(ctx context.Context, query string, vars map[string]string) ([]byte, error)`. Signature match.
  2. Storage error wrapped with `fmt.Errorf("execute artifact overview query: %w", err)`.
  3. `NormalizeOverviewPayload(raw)` — propagates normalizer error unchanged (already wrapped).
  4. Returns `json.RawMessage(normalized), nil`.
- **Imports (overview.go:6-15)** — `context`, `encoding/json`, `fmt`, `strings`, `internal/core`, `internal/ports`, `internal/service/scope`. **No `internal/cli/*` imports.**
- **Privacy (overview.go:189, 172)** — `indentForNestedField` and `decodeStoredLLMCostSummary` are both lowercase (package-private). Confirmed.
- **Pure-additive** — `git diff --stat HEAD~1 HEAD -- internal/cli/` returns empty (no output). The CLI tree was not touched.
- **AC test coverage** (overview_test.go reads):
  - `TestBuildOverviewQuery_Metadata` at line 161 ✓
  - `TestBuildOverviewQuery_WithSummary` at line 189 ✓
  - `TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields` at line 200 ✓
  - `TestNormalizeOverviewPayload_PassthroughWhenEmpty` at line 222 ✓
  - `TestNormalizeOverviewPayload_DecodesNestedCostJSON` at line 244 ✓
  - `TestDecodeStoredLLMCostSummary_EmptyInput` at line 317 (table-driven: `empty` / `spaces` / `tab`) ✓
  - Additional tests beyond AC: `_DeletesZeroCostEntry`, `_ValidJSON`, `_NestedDataBlock`, `_InvalidJSON`, `_DecodesNestedCostJSON_ErrorPath`, `_CallsStorageAndNormalize`, `_StorageError` (error-path + executor wiring coverage that pushes coverage from 80.3% baseline to 90.1%).
- **Test parallelism** — every outer `Test*` calls `t.Parallel()`; inner `t.Run` in `_EmptyInput` does `tc := tc` shadow + inner `t.Parallel()` (lines 327-329). Correct.
- **Godoc on exported declarations** — `BuildOverviewQuery` lines 17-20, `NormalizeOverviewPayload` lines 88-90, `ExecuteOverview` lines 109-111, package Godoc lines 1-3.
- **`mage checkPkg ./internal/service/artifact` re-run** — 16/16 tests pass, total coverage 90.1%, lint clean, vet clean (output captured in this session).

### Trace

- Trace 1 — `BuildOverviewQuery` happy path: caller passes `(repoRef, snapshot=7, limit=10, includeSummary=true)` → `fields` = `[id, artifact_ref, branch, docstring, summary]` → all 4 nested field lists built → `filter` = `scope.JoinFilterClauses(scope.RepoScopeFilter(repoRef), scope.SnapshotVersionFilter(7))` → `metadataFilter` = `scope.JoinFilterClauses("type(artifact.Metadata)", scope.RepoBranchFilter(repoRef))` → `fmt.Sprintf` returns DQL with `eq(artifact_ref, "repo@main")`, all metadata fields, project_snapshots nested via `indentForNestedField`, top-level projects/packages/blocks each scoped by filter. Verified by `TestBuildOverviewQuery_Metadata` (filter clauses, metadata fields) and `_ProjectSnapshotsNoDuplicateFields` (nested block field-count = 1 each).
- Trace 2 — `NormalizeOverviewPayload` happy path with nested cost JSON: caller passes a JSON byte slice containing `{"metadata":[{"artifact_ref":"repo@main","llm_cost_summary":"<inner JSON>"}]}` → `json.Unmarshal` populates `payload` map → `normalizeOverviewPayloadMap` calls `normalizeOverviewMetadataRows(payload)` → row assert succeeds → `decodeStoredLLMCostSummary(rawSummary)` returns `*core.LLMCostSummary` non-nil → `row["llm_cost_summary"] = summary` (replaces string with structured object) → `json.Marshal(payload)` → return. Verified by `TestNormalizeOverviewPayload_DecodesNestedCostJSON`.
- Trace 3 — `decodeStoredLLMCostSummary` zero-value path: caller passes `"{}"` → `TrimSpace` returns `"{}"` (non-empty) → `json.Unmarshal` succeeds with zero `LLMCostSummary` → `summary.IsZero()` returns true → return `(nil, nil)`. Upstream caller `normalizeOverviewMetadataRows` sees `summary == nil` → `delete(row, "llm_cost_summary")`. Verified by `TestNormalizeOverviewPayload_DeletesZeroCostEntry`.
- Trace 4 — `ExecuteOverview` error path on storage failure: `storage.Query` returns `(nil, errors.New("storage unavailable"))` → `fmt.Errorf("execute artifact overview query: %w", err)` → returned upstream. Verified by `TestExecuteOverview_StorageError` (line 460, asserts `strings.Contains(err.Error(), "storage unavailable")`).
- Trace 5 — Nested `data` block normalization: caller passes `{"data":{"metadata":[...]}}` → `normalizeOverviewPayloadMap` first calls `normalizeOverviewMetadataRows(payload)` (no top-level `metadata` key, returns nil) → asserts `payload["data"].(map[string]any)` → calls `normalizeOverviewMetadataRows(nested)` → cost JSON decoded as expected. Verified by `TestNormalizeOverviewPayload_NestedDataBlock`.

### Falsification (proof-side adversarial pass)

- **Attack 1 — Could a DQL field be silently dropped vs source-of-truth?** Refuted: side-by-side Read of `mcp_queries.go:421-473` and `overview.go:33-85` shows every metadata field (`source_id`, `source_kind`, … 34 lines) preserved in order. `TestBuildOverviewQuery_Metadata` asserts specifically `ingest_snapshot`, `snapshot_ledger`, `last_structural_commit`, `llm_cost_summary` — all present in the rendered output.
- **Attack 2 — Could `decodeStoredLLMCostSummary` return a non-nil pointer for an empty/whitespace input?** Refuted: source-of-truth body asserts `if raw == ""` then `return nil, nil` after `TrimSpace`. Ported body line 174 matches byte-for-byte. `TestDecodeStoredLLMCostSummary_EmptyInput` runs three table-driven cases including pure-whitespace input and asserts `got == nil`.
- **Attack 3 — Could `ExecuteOverview` skip normalization on the successful path?** Refuted: `overview.go:117-121` shows the normalizer is the second of two return paths; only an error from `storage.Query` short-circuits. `TestExecuteOverview_CallsStorageAndNormalize` verifies the returned payload contains a *decoded* (map) cost summary, not a raw string.
- **Attack 4 — Could a CLI file have been touched in this commit?** Refuted: `git diff --stat HEAD~1 HEAD -- internal/cli/` returns empty.
- **Attack 5 — Could coverage be below 90% on a critical branch?** Refuted: mage re-run reports 90.1%; error-path tests for invalid JSON (`_InvalidJSON`) and storage failure (`_StorageError`) and the nested-data block (`_NestedDataBlock`) collectively cover every error/branch in the normalizer chain.
- **Attack 6 — Could the `scope.` prefix on helper calls invoke a function with different behavior than the CLI lowercase original?** Refuted: each export in `internal/service/scope/filter.go` carries the explicit `"Behavior is byte-for-byte identical to the lowercase <name> helper in internal/cli/mcp_queries.go that this function extracts."` Godoc. That extraction was ratified in droplet 1.1, which closed green with its own QA pair.

### Conclusion

PASS. All 7 symbols are correctly ported / introduced. The new `ExecuteOverview` symbol composes `storage.Query` + `NormalizeOverviewPayload` with proper error wrapping and a matching `ports.StoragePort.Query` signature. Privacy decisions (`indentForNestedField` private, `decodeStoredLLMCostSummary` package-private as shared helper) match the droplet 1.2.1 design intent recorded in the sub-drop `PLAN.md`. Pure-additive invariant holds: no `internal/cli/` deltas. `mage checkPkg ./internal/service/artifact` green at 16/16 with 90.1% coverage. All 6 AC-required tests are present, plus 5 supplementary tests that lift coverage from 80.3% baseline to 90.1%. Godoc on every exported declaration. Imports are clean (no CLI imports).

### Unknowns

- None blocking. One observation routed back to the orchestrator (not blocking): the builder named one test `TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields` and the docstring comment cites a CLI test as the mirror (`TestBuildRepoOverviewQuery_ProjectSnapshotsAvoidDuplicateFields`). Behavior is correct; naming asymmetry is harmless. No action required.

### Hylla Feedback

- **`hylla_node_full` with `detail_mode=normal` includes a full `external_docs` JSON blob** with every stdlib symbol's complete Godoc, ballooning each node response to ~10K tokens even for tiny 12-line functions. Query: `hylla_node_full(node_id=".../decodeStoredLLMCostSummary", detail_mode=normal)`. Missed because: the `external_docs` and `dependency_relations_*` blob fields are always included in `normal` mode. Worked via: paying the cost on each fetch (3 calls × ~10K tokens) because `detail_mode=summary` drops `content`, which is the very field I needed for byte-for-byte port verification. Suggestion: introduce `detail_mode=concise` that keeps `content`, `docstring`, `code.depends_on`, `callers`, `code.depends_on_package`, but drops `external_docs`, `dependency_relations_*`, `summary_context_ids`, `summary_dep_*`. This is the same ergonomic friction logged in the builder's worklog Hylla Feedback (different angle — the builder hit it on `detail_mode=raw`, I hit it on `detail_mode=normal` for the same reason). Reproducible across both build and QA phases.
