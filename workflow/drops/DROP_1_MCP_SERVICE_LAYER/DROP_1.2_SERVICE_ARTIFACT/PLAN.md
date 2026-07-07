# DROP_1.2 — service/artifact typed artifact extraction

**State:** done
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11; both Phase 1a precursors complete)
**Paths (expected):** `internal/service/artifact/**` (new dir only)
**Packages (expected):** `internal/service/artifact` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.2 row in parent DROP_1's Planner section (lines 112-119)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** 2026-05-11

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the typed artifact service (`overview` / `metadata` / `list`) from the artifact-related handlers in `internal/cli/mcp_queries.go` plus the supporting DQL builder `buildRepoOverviewQuery` (which reaches `RepoScopeFilter` + `JoinFilterClauses` from sub-drop 1.0) into a new `internal/service/artifact/` package. NO modifications to `internal/cli/*.go` files in this sub-drop (originals stay until Phase 2 sub-drop 1.8 rewires callers and deletes duplicates).

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.2 row (line 116):

- **Typed service surface**: artifact `overview` / `metadata` / `list` executors.
- **DQL builder**: `buildRepoOverviewQuery` (in `internal/cli/mcp_queries.go`) — reaches `RepoScopeFilter` + `JoinFilterClauses` from `internal/service/scope`.
- **Plus the artifact-related handler logic** currently in `internal/cli/mcp_queries.go` that backs the three MCP tool calls.

**External deps the new package will import** (verified by L2 walk this round):
- `internal/service/scope` for scope parsers + DQL filter primitives (`RepoScopeFilter`, `JoinFilterClauses`, `SnapshotVersionFilter`, `RepoBranchFilter`, `RepoRefValue`, `LatestVersionFilter`).
- `internal/service/normalize` for `NormalizeLimit` (used by `repoList`).
- `core.ArtifactRef`, `core.ArtifactMetadata`, `core.LLMCostSummary`, and other domain types from `internal/core`.
- `internal/ports` for `StoragePort`.

See parent DROP_1 PLAN.md Sub-drop 1.2 row (lines 112-119) for full enumeration with `code.depends_on` + `callers` walks AND N.7.j L2-walk-obligation note (L2 sub-planner re-walks closed transitive graph against the live tree before authoring). **R2 walk executed and complete — see N.4 below.**

## Planner

### Specify

**Objective:**
Extract the typed artifact service from `internal/cli/mcp_tools.go` and `internal/cli/mcp_queries.go` into a new `internal/service/artifact/` package. The service exposes three executor functions (`ExecuteOverview`, `ExecuteMetadata`, `ExecuteList`) that accept `context.Context`, a `StoragePort`, and typed request parameters — no MCP types in signatures. Imports `internal/service/scope` for DQL filter primitives and `internal/service/normalize` for `NormalizeLimit`. Pure-additive: originals in `internal/cli` stay untouched until Phase 2 sub-drop 1.8. Three droplets (overview / metadata / list), each under the 200 LOC soft ceiling.

**AcceptanceCriteria:**
- `internal/service/artifact/` package compiles with `mage checkPkg ./internal/service/artifact`.
- `artifact.ExecuteOverview(ctx, storage, ref, snapshot, limit, includeSummary)` replicates the DQL query logic of `buildRepoOverviewQuery` (source: `mcp_queries.go:409-474`) and returns the normalized `json.RawMessage` payload.
- `artifact.ExecuteMetadata(ctx, storage, ref)` replicates the metadata-load + normalize logic of `handleRepoMetadata` and returns `(ArtifactMetadataItem, error)`.
- `artifact.ExecuteList(ctx, storage, limit)` replicates the metadata-row query + code.Project fallback logic of `handleRepoList` and returns `([]ArtifactListItem, error)`.
- `NormalizeOverviewPayload` correctly decodes nested `llm_cost_summary` JSON strings in overview payloads.
- `NormalizeMetadataItem` returns a fully-populated `ArtifactMetadataItem` struct (27 fields) matching the JSON tag semantics of the source `repoMetadataItem`.
- No `internal/cli` types or `mcp-go` types appear in any exported function signature.
- Coverage ≥ 90% (`mage checkPkg ./internal/service/artifact` enforces the 70% floor; builder targets 90%).

**ValidationPlan:**
- Builder runs `mage checkPkg ./internal/service/artifact` after each droplet. This target runs `go test -race -cover ./internal/service/artifact/...` plus formatting checks.
- Drop-end gate: `mage check` from worktree root.

**RiskNotes:**
- `normalizeRepoOverviewPayload` rewrites JSON in-place via a 3-level helper chain: `normalizeRepoOverviewPayload` → `normalizeRepoOverviewPayloadMap` → `normalizeRepoOverviewMetadataRows` → `decodeStoredLLMCostSummary`. Builder MUST read every function body before porting; a shape_hint summary is insufficient for JSON-mutation logic.
- `decodeStoredLLMCostSummary` is shared across overview and metadata/list paths. It lands in `overview.go` (1.2.1, first droplet) as a private helper; 1.2.2 and 1.2.3 access it as package-private (no import needed — same package).
- `normalizeRepoMetadataItem` converts `core.ArtifactMetadata` to a `repoMetadataItem` (27 fields). The ported `NormalizeMetadataItem` returns `ArtifactMetadataItem` — a full field-for-field port, NOT `map[string]any`. Builder must enumerate all 27 fields from `hylla_node_full` content for `repoMetadataItem`.
- `buildRepoListProjectFallbackQuery` calls `latestVersionFilter()` which is now `scope.LatestVersionFilter`. Builder must use the already-extracted `scope.LatestVersionFilter`, NOT redefine it.
- `activeSnapshotForMetadata` stays in `internal/cli/mcp_tools.go`. The typed service takes a pre-resolved `snapshot int64` parameter — the handler resolves it before calling the service.
- Droplet 1.2.3 (list) is ~210 LOC across 9 small functions — slightly over the 200 LOC soft ceiling. The list decode-and-execute path is tightly coupled (all 9 functions participate in one coherent behavior: decode DQL responses and run the list query); splitting further would produce a meaningless 3-function sub-droplet. This exception is intentional and documented.
- `repoListItem` and `repoMetadataItem` have callers in `history.go` and `tui_adapter.go` (outside the MCP handler) — Phase 2 (sub-drop 1.8) will rewire these callers to use `artifact.ArtifactListItem` and `artifact.ArtifactMetadataItem`. Not in scope for 1.2. Builder must NOT touch those callers.

**ContextBlocks:**

```
constraint (severity: critical)
Pure-additive invariant: builder writes ONLY to internal/service/artifact/**
and its _test.go files. internal/cli/*.go files are NOT in the write footprint.
```

```
constraint (severity: high)
Same-package compile-unit rule: all three droplets (1.2.1, 1.2.2, 1.2.3) write to
internal/service/artifact. They MUST serialize: 1.2.2 blocked_by [1.2.1],
1.2.3 blocked_by [1.2.2].
```

```
constraint (severity: high)
No re-extraction: latestVersionFilter / openVersionEnd / joinFilterClauses /
repoScopeFilter / snapshotVersionFilter / repoBranchFilter / repoRefValue
are ALREADY in internal/service/scope (sub-drop 1.0, state: done). Import them,
do not copy them.
```

```
reference (severity: normal)
Verified source locations from R2 L2 walk (all confirmed via hylla_node_full):
  buildRepoOverviewQuery              internal/cli/mcp_queries.go:408 (func:409)
  indentForNestedField                internal/cli/mcp_queries.go:686 (func:687)
  buildRepoListMetadataQuery          internal/cli/mcp_queries.go:371
  buildRepoListProjectFallbackQuery   internal/cli/mcp_queries.go:398 (func:399)
  normalizeRepoOverviewPayload        internal/cli/mcp_tools.go
  normalizeRepoOverviewPayloadMap     internal/cli/mcp_tools.go
  normalizeRepoOverviewMetadataRows   internal/cli/mcp_tools.go
  decodeStoredLLMCostSummary          internal/cli/mcp_tools.go
  normalizeRepoMetadataItem           internal/cli/mcp_tools.go
  repoMetadataItem (struct, 27 fields) internal/cli/mcp_tools.go
  queryRepoMetadataRows               internal/cli/mcp_tools.go
  decodeRepoListMetadata              internal/cli/mcp_tools.go
  repoListMetadataRow (struct, 20 fields) internal/cli/mcp_tools.go
  artifactBranchKey                   internal/cli/mcp_tools.go
  decodeRepoListProjectFallback       internal/cli/mcp_tools.go
  repoListItem (struct, 21 fields)    internal/cli/mcp_tools.go
  handleRepoOverview                  internal/cli/mcp_tools.go
  handleRepoMetadata                  internal/cli/mcp_tools.go
  handleRepoList                      internal/cli/mcp_tools.go
```

```
decision (severity: normal)
activeSnapshotForMetadata stays in internal/cli. The typed artifact.ExecuteOverview
takes snapshot int64 as input. The MCP handler resolves the snapshot via
activeSnapshotForMetadata before calling the service. This preserves hexagonal
architecture without porting a cli-infrastructure helper.
```

```
decision (severity: normal)
decodeStoredLLMCostSummary lands in internal/service/artifact/overview.go (1.2.1).
All 3 callers (normalizeRepoOverviewMetadataRows, normalizeRepoMetadataItem,
decodeRepoListMetadata) are in the 1.2 sub-drop scope. Landing in 1.2.1 ensures
it exists when 1.2.2 and 1.2.3 run. 1.2.2 and 1.2.3 access it as package-private
(same internal/service/artifact package — no import needed, no duplication).
```

```
decision (severity: normal)
NormalizeMetadataItem returns (ArtifactMetadataItem, error) — a typed struct with
all 27 fields from repoMetadataItem, exported as ArtifactMetadataItem. This matches
the ArtifactListItem pattern (repoListItem → ArtifactListItem) and preserves the
JSON tag semantics for Phase 2 callers (handleRepoMetadata, Runner.runHistoryArtifact,
renderArtifactHistoryDetail). map[string]any from R1 was a contract-breaking error.
```

```
warning (severity: high)
indentForNestedField has only one production caller (buildRepoOverviewQuery).
It is an artifact-DQL-specific formatting helper. It ports to
internal/service/artifact/overview.go as a PRIVATE helper — NOT to scope or
to a shared utility.
```

```
note (severity: normal)
Phase 2 caller scope: repoListItem has callers in tui_adapter.go
(artifactListItemsToTUI, tuiService.ArtifactList) and history.go
(renderArtifactHistoryList). repoMetadataItem has callers in history.go
(renderArtifactHistoryDetail). normalizeRepoMetadataItem has a caller in
history.go (Runner.runHistoryArtifact). Sub-drop 1.8 rewires all of these to
artifact.ArtifactListItem / artifact.ArtifactMetadataItem / artifact.NormalizeMetadataItem.
Builder for 1.2 must NOT touch any of these callers.
```

**KindPayload (plan shape):**
```json
{
  "children": [
    {
      "kind": "build",
      "title": "1.2.1 — artifact overview DQL builder + normalizer chain",
      "blocked_by": []
    },
    {
      "kind": "build",
      "title": "1.2.2 — artifact metadata struct + normalizer + executor",
      "blocked_by": ["1.2.1"]
    },
    {
      "kind": "build",
      "title": "1.2.3 — artifact list executors + decode chain",
      "blocked_by": ["1.2.2"]
    }
  ]
}
```

**CompletionContract:**

StartCriteria:
- `internal/service/scope/` exists and passes `mage checkPkg ./internal/service/scope` (sub-drop 1.0, state: done).
- `internal/service/normalize/` exists and passes `mage checkPkg ./internal/service/normalize` (sub-drop 1.0b, state: done).

CompletionCriteria:
- `mage checkPkg ./internal/service/artifact` passes with ≥ 90% coverage.
- No `internal/cli` files modified.

CompletionChecklist:
- [ ] Droplet 1.2.1 builder complete and build-QA passed.
- [ ] Droplet 1.2.2 builder complete and build-QA passed.
- [ ] Droplet 1.2.3 builder complete and build-QA passed.
- [ ] `mage check` passes at drop-end.

---

### Decomposition

**Cut: Cut B (per-cluster) → 3 droplets.** R2 L2 walk revealed the metadata+list cluster is ~300 LOC across 12 symbols — well above the 200 LOC soft ceiling. Split into: (1) overview cluster (1 DQL builder + 1 formatter + 3-level normalizer chain including `decodeStoredLLMCostSummary` + executor), (2) metadata cluster (1 struct + 1 normalizer + 1 executor), (3) list cluster (2 DQL builders + 2 DTO structs + 3 decode helpers + 1 key helper + 1 executor). All three write to `internal/service/artifact`. Serialized via `blocked_by` chain.

---

#### Droplet 1.2.1 — artifact overview DQL builder + normalizer chain

- **State:** done
- **Paths:**
  - `internal/service/artifact/overview.go` (new — not yet in tree)
  - `internal/service/artifact/overview_test.go` (new — not yet in tree)
- **Packages:** `internal/service/artifact`
- **Blocked by:** — (no siblings yet; 1.0 and 1.0b are done)

**Description:**
Create `internal/service/artifact/overview.go`. Port the following symbols from their read-only source locations. Builder MUST run `hylla_node_full` on each symbol for the current body before porting — do not rely on summaries alone.

1. `buildRepoOverviewQuery` → `BuildOverviewQuery(repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) string` — source: `internal/cli/mcp_queries.go:408` (func at :409). Depends on `scope.JoinFilterClauses`, `scope.RepoScopeFilter`, `scope.SnapshotVersionFilter`, `scope.RepoBranchFilter`, `scope.RepoRefValue` (all from `internal/service/scope`, sub-drop 1.0 done) and `indentForNestedField` (local private helper below). Signature is public.

2. `indentForNestedField` → private helper `indentForNestedField(value string) string` — source: `internal/cli/mcp_queries.go:686` (func at :687). Sole production caller is `buildRepoOverviewQuery`. Stays private in `overview.go`. Pure stdlib `strings`.

3. `normalizeRepoOverviewPayload` → exported `NormalizeOverviewPayload(raw []byte) ([]byte, error)` — source: `internal/cli/mcp_tools.go`. Calls `normalizeRepoOverviewPayloadMap` (local private helper below). Builder MUST read the full function body (JSON-mutation logic).

4. `normalizeRepoOverviewPayloadMap` → private `normalizeOverviewPayloadMap(payload map[string]any) error` — source: `internal/cli/mcp_tools.go`. Sole caller: `normalizeRepoOverviewPayload`. Calls `normalizeRepoOverviewMetadataRows` (local private helper below).

5. `normalizeRepoOverviewMetadataRows` → private `normalizeOverviewMetadataRows(container map[string]any) error` — source: `internal/cli/mcp_tools.go`. Sole caller: `normalizeRepoOverviewPayloadMap`. Calls `decodeStoredLLMCostSummary` (private helper below).

6. `decodeStoredLLMCostSummary` → private `decodeStoredLLMCostSummary(raw string) (*core.LLMCostSummary, error)` — source: `internal/cli/mcp_tools.go`. **Shared private helper**: also needed by 1.2.2 (`NormalizeMetadataItem`) and 1.2.3 (`decodeRepoListMetadata`). Lands here in `overview.go` because 1.2.1 sequences first; 1.2.2 and 1.2.3 access it as package-private (same package, no import needed, no duplication). Deps: `core.LLMCostSummary` (public, from `internal/core`), stdlib `strings` + `encoding/json`.

7. Define typed executor: `ExecuteOverview(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) (json.RawMessage, error)` — **new, not yet in tree**. Calls `storage.Query(ctx, BuildOverviewQuery(repoRef, snapshot, limit, includeSummary), nil)` then `NormalizeOverviewPayload(raw)`. Returns normalized JSON or wrapped error.

**Acceptance:**
- `mage checkPkg ./internal/service/artifact` passes.
- `TestBuildOverviewQuery_Metadata` — table-driven: given `repoRef`, `snapshot=0`, `limit=10`, `includeSummary=false` → DQL output contains `metadata(func: eq(artifact_ref` and `@filter(` clauses from scope filters. (new, not yet in tree)
- `TestBuildOverviewQuery_WithSummary` — given `includeSummary=true` → DQL output contains `"summary"` field in field list. (new, not yet in tree)
- `TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields` — the project_snapshots nested block does not contain duplicate field names. Mirrors `TestBuildRepoOverviewQuery_ProjectSnapshotsAvoidDuplicateFields` in `internal/cli/mcp_queries_test.go` (that test tests the original; this tests the port). (new, not yet in tree)
- `TestNormalizeOverviewPayload_PassthroughWhenEmpty` — given empty `raw` → returns `(raw, nil)` unchanged. (new, not yet in tree)
- `TestNormalizeOverviewPayload_DecodesNestedCostJSON` — given a raw JSON where `llm_cost_summary` is a JSON-escaped string → output has `llm_cost_summary` as a structured object. (new, not yet in tree)
- `TestDecodeStoredLLMCostSummary_EmptyInput` — given empty/whitespace input → returns `(nil, nil)`. (new, not yet in tree)
- Coverage ≥ 90%.

**Mage target:** `mage checkPkg ./internal/service/artifact`

---

#### Droplet 1.2.2 — artifact metadata struct + normalizer + executor

- **State:** done
- **Paths:**
  - `internal/service/artifact/metadata.go` (new — not yet in tree)
  - `internal/service/artifact/metadata_test.go` (new — not yet in tree)
- **Packages:** `internal/service/artifact`
- **Blocked by:** 1.2.1 (same-package compile-unit rule; also needs `decodeStoredLLMCostSummary` defined in `overview.go`)

**Description:**
Create `internal/service/artifact/metadata.go`. Port the following symbols:

1. `repoMetadataItem` → exported `ArtifactMetadataItem` struct — source: `internal/cli/mcp_tools.go`. Builder MUST read the live struct definition via `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/cli/repoMetadataItem", visibility_mode=include_private)` and port ALL 27 fields verbatim with identical JSON tags. The 27 fields (confirmed by R2 walk from Hylla content):
   - `ArtifactRef string json:"artifact_ref"`
   - `Branch string json:"branch,omitempty"`
   - `CurrentSnapshot int64 json:"current_snapshot,omitempty"`
   - `IngestSnapshot int64 json:"ingest_snapshot,omitempty"`
   - `SourceURL string json:"source_url,omitempty"`
   - `ArtifactSubpath string json:"artifact_subpath,omitempty"`
   - `TargetCommit string json:"target_commit,omitempty"`
   - `LastProcessedCommit string json:"last_processed_commit,omitempty"`
   - `LastProcessedTag string json:"last_processed_tag,omitempty"`
   - `LastStructuralCommit string json:"last_structural_commit,omitempty"`
   - `LastEmbeddingCommit string json:"last_embedding_commit,omitempty"`
   - `LastEnrichmentCommit string json:"last_enrichment_commit,omitempty"`
   - `LatestTag string json:"latest_tag,omitempty"`
   - `LatestRelease string json:"latest_release,omitempty"`
   - `ModuleVersion string json:"module_version,omitempty"`
   - `GitDescribe string json:"git_describe,omitempty"`
   - `EnrichmentMode string json:"enrichment_mode,omitempty"`
   - `SummaryAvailable bool json:"summary_available,omitempty"`
   - `EmbeddingMode string json:"embedding_mode,omitempty"`
   - `EnrichmentStatus string json:"enrichment_status,omitempty"`
   - `EnrichmentError string json:"enrichment_error,omitempty"`
   - `EnrichmentStartedAt string json:"enrichment_started_at,omitempty"`
   - `EnrichmentEndedAt string json:"enrichment_ended_at,omitempty"`
   - `EnrichmentModels string json:"enrichment_models,omitempty"`
   - `EmbeddingModel string json:"embedding_model,omitempty"`
   - `ProcessedAt string json:"processed_at,omitempty"`
   - `LLMCostSummary *core.LLMCostSummary json:"llm_cost_summary,omitempty"`

2. `normalizeRepoMetadataItem` → exported `NormalizeMetadataItem(metadata core.ArtifactMetadata) (ArtifactMetadataItem, error)` — source: `internal/cli/mcp_tools.go`. Builder MUST read the full function body (copies all fields, formats timestamps, decodes `LLMCostSummary` via `decodeStoredLLMCostSummary` from `overview.go`). Return type is `ArtifactMetadataItem`, NOT `map[string]any`. Docstring: "NormalizeMetadataItem converts stored artifact metadata into one stable MCP response object."

3. Define typed executor: `ExecuteMetadata(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef) (ArtifactMetadataItem, error)` — **new, not yet in tree**. Calls `storage.LoadArtifactMetadata(ctx, repoRef)`. If not found, returns wrapped error. Otherwise calls `NormalizeMetadataItem(metadata)`.

**Acceptance:**
- `mage checkPkg ./internal/service/artifact` passes.
- `TestNormalizeMetadataItem_AllFieldsPopulated` — given a `core.ArtifactMetadata` with all fields set → output `ArtifactMetadataItem` has matching values for string fields (trimmed), formatted timestamps, and decoded `LLMCostSummary`. (new, not yet in tree)
- `TestNormalizeMetadataItem_ZeroTimestampsOmitted` — given a metadata with zero-value timestamps → output `EnrichmentStartedAt`, `EnrichmentEndedAt`, `ProcessedAt` are empty strings. (new, not yet in tree)
- `TestNormalizeMetadataItem_EmptyCostSummary` — given metadata with empty `LLMCostSummary` string → output `LLMCostSummary` is nil. (new, not yet in tree)
- `ArtifactMetadataItem` struct field count matches source `repoMetadataItem` (27 fields). Verified by `hylla_node_full` on source.
- Coverage ≥ 90%.

**Mage target:** `mage checkPkg ./internal/service/artifact`

---

#### Droplet 1.2.3 — artifact list executors + decode chain

- **State:** done
- **Paths:**
  - `internal/service/artifact/list.go` (new — not yet in tree)
  - `internal/service/artifact/list_test.go` (new — not yet in tree)
- **Packages:** `internal/service/artifact`
- **Blocked by:** 1.2.2 (same-package compile-unit rule; serializes on 1.2.2 which serializes on 1.2.1)

**Description:**
Create `internal/service/artifact/list.go`. Port the following symbols:

**DQL builders:**

1. `buildRepoListMetadataQuery` → `BuildListMetadataQuery(limit int) string` — source: `internal/cli/mcp_queries.go:371`. No local project deps; uses only `fmt.Sprintf`. Public.

2. `buildRepoListProjectFallbackQuery` → `BuildListProjectFallbackQuery(limit int) string` — source: `internal/cli/mcp_queries.go:398` (func at :399). Calls `scope.LatestVersionFilter` (from `internal/service/scope`, sub-drop 1.0 done). Public.

**DTO structs:**

3. `repoListItem` → exported `ArtifactListItem` struct — source: `internal/cli/mcp_tools.go`. Builder MUST read the live struct definition via `hylla_node_full` and port ALL 21 fields verbatim with identical JSON tags. The 21 fields (confirmed by R2 walk from Hylla content):
   - `ArtifactRef string json:"artifact_ref"`
   - `Branch string json:"branch,omitempty"`
   - `CurrentSnapshot int64 json:"current_snapshot,omitempty"`
   - `IngestSnapshot int64 json:"ingest_snapshot,omitempty"`
   - `LLMCostSummary *core.LLMCostSummary json:"llm_cost_summary,omitempty"`
   - `LatestTag string json:"latest_tag,omitempty"`
   - `LatestRelease string json:"latest_release,omitempty"`
   - `SourceURL string json:"source_url,omitempty"`
   - `ArtifactSubpath string json:"artifact_subpath,omitempty"`
   - `TargetCommit string json:"target_commit,omitempty"`
   - `LastProcessedCommit string json:"last_processed_commit,omitempty"`
   - `LastProcessedTag string json:"last_processed_tag,omitempty"`
   - `LastStructuralCommit string json:"last_structural_commit,omitempty"`
   - `ModuleVersion string json:"module_version,omitempty"`
   - `GitDescribe string json:"git_describe,omitempty"`
   - `UpdatePolicy string json:"update_policy,omitempty"`
   - `EnrichmentMode string json:"enrichment_mode,omitempty"`
   - `EnrichmentStatus string json:"enrichment_status,omitempty"`
   - `SummaryAvailable bool json:"summary_available,omitempty"`
   - `ProcessedAt string json:"processed_at,omitempty"`
   - `Source string json:"source"`

4. `repoListMetadataRow` → private `repoListMetadataRow` struct (keep same name) — source: `internal/cli/mcp_tools.go`. Raw DTO for `artifact.Metadata` DQL responses; 20 fields (all strings / int64 / bool matching JSON tags). Builder ports verbatim from `hylla_node_full` content. Private package-level struct (NOT a local type inside `decodeRepoListMetadata`).

**Decode helpers:**

5. `artifactBranchKey` → private `artifactBranchKey(artifactRef string, branch string) string` — source: `internal/cli/mcp_tools.go`. Pure stdlib `strings`. Two callers in this droplet: `decodeListMetadata` and `decodeProjectFallback`.

6. `decodeRepoListMetadata` → private `decodeListMetadata(raw []byte) ([]ArtifactListItem, error)` — source: `internal/cli/mcp_tools.go`. Builder MUST read full function body. Unmarshals DQL response into `[]repoListMetadataRow`, deduplicates by `artifactBranchKey`, decodes `LLMCostSummary` via `decodeStoredLLMCostSummary` (package-private from `overview.go`), returns `[]ArtifactListItem`. Uses local anonymous `payload` struct for JSON unmarshal.

7. `decodeRepoListProjectFallback` → private `decodeProjectFallback(raw []byte) ([]ArtifactListItem, error)` — source: `internal/cli/mcp_tools.go`. Builder MUST read full function body. Parses `code.Project` fallback DQL responses into minimal `ArtifactListItem` rows (only `ArtifactRef`, `Branch`, `Source="code.Project"`). Uses `artifactBranchKey` for dedup. Uses local anonymous `projectRow` and `payload` structs.

8. `queryRepoMetadataRows` → private `queryMetadataRows(ctx context.Context, storage ports.StoragePort, query string) ([]ArtifactListItem, error)` — source: `internal/cli/mcp_tools.go`. Validates non-nil storage, calls `storage.Query`, delegates to `decodeListMetadata`.

**Executor:**

9. Define typed executor: `ExecuteList(ctx context.Context, storage ports.StoragePort, limit int) ([]ArtifactListItem, error)` — **new, not yet in tree**. Mirrors `handleRepoList` (mcp_tools.go:521-578): calls `queryMetadataRows` with `BuildListMetadataQuery(limit)` for the primary `artifact.Metadata` path; if the result is empty, falls back to `decodeProjectFallback(projectsRaw)` — replacing `repos` entirely, NOT merging — via `BuildListProjectFallbackQuery(limit)` (live: `if len(repos) == 0 { repos = decodeProjectFallback(...) }`, mcp_tools.go:547-558). Sorts by the 3-tuple `(ArtifactRef, Branch, Source)` (mirroring `sort.Slice` at mcp_tools.go:559-567, where `Source` is the ternary tiebreaker). Truncates to `limit` (mcp_tools.go:568-570). Builder confirms all three behaviors from `handleRepoList` body before porting.

**Acceptance:**
- `mage checkPkg ./internal/service/artifact` passes (covers 1.2.1, 1.2.2, and 1.2.3 together).
- `TestBuildListMetadataQuery_Format` — given `limit=50` → output contains `type(artifact.Metadata)` and `first: 50`. (new, not yet in tree)
- `TestBuildListProjectFallbackQuery_Format` — given `limit=20` → output contains `type(code.Project)` and `first: 20` and a `@filter(` clause from `scope.LatestVersionFilter`. (new, not yet in tree)
- `TestDecodeListMetadata_ParsesRows` — given a JSON payload with `repos` array → output slice has matching `ArtifactRef`, `Branch`, `Source="artifact.Metadata"` values. (new, not yet in tree)
- `TestDecodeListMetadata_DeduplicatesRows` — given a JSON payload with duplicate `artifact_ref+branch` → output slice has no duplicates. (new, not yet in tree)
- `TestDecodeProjectFallback_ParsesRefs` — given a JSON payload from a `code.Project` DQL response → output slice has correct `ArtifactRef`, `Branch`, `Source="code.Project"` values. (new, not yet in tree)
- `ArtifactListItem` struct field count matches source `repoListItem` (21 fields). Verified by `hylla_node_full` on source.
- Coverage ≥ 90%.

**Mage target:** `mage checkPkg ./internal/service/artifact`

## Notes

### N.1 — Sizing

Three droplets. Droplet 1.2.1 (~142 LOC production). Droplet 1.2.2 (~89 LOC production). Droplet 1.2.3 (~211 LOC production — see N.2 for exception justification). Each droplet has its own test file. Cut at the overview cluster boundary / metadata-only boundary / list-decode-execute cluster.

### N.2 — Cut Rationale

Cut B (per-cluster) with 3 droplets. R2 L2 walk revealed the original 1.2.2 (metadata+list) cluster is ~300 LOC — above the 200 LOC soft ceiling. Split into metadata-only (1.2.2, ~89 LOC) and list (1.2.3, ~211 LOC). The list cluster is slightly above the 200 LOC soft ceiling, but splitting it further would produce a meaningless 2-3 function sub-droplet. All 9 list functions participate in one coherent decode-and-execute behavior. Exception documented; plan-QA falsification may still flag it — if so, builder can extract `artifactBranchKey` + `repoListMetadataRow` + `decodeListMetadata` into a `list_decode.go` sub-droplet (but this adds complexity for ~3 LOC of gain).

### N.3 — Cross-Droplet Design

- `ArtifactMetadataItem` (renamed `repoMetadataItem`) is defined in `metadata.go` (1.2.2). `NormalizeMetadataItem` and `ExecuteMetadata` return it.
- `ArtifactListItem` (renamed `repoListItem`) is defined in `list.go` (1.2.3). `ExecuteList` and all list-internal functions reference it.
- `decodeStoredLLMCostSummary` is defined in `overview.go` (1.2.1) as a private helper. `metadata.go` (1.2.2) and `list.go` (1.2.3) access it as package-private (same package).
- Public API surface: `BuildOverviewQuery`, `NormalizeOverviewPayload`, `ExecuteOverview`, `NormalizeMetadataItem`, `ArtifactMetadataItem`, `ExecuteMetadata`, `BuildListMetadataQuery`, `BuildListProjectFallbackQuery`, `ArtifactListItem`, `ExecuteList`.

### N.4 — L2-Walk Findings (R2, complete)

Walk executed this round (R2, 2026-05-11) against Hylla snapshot (latest ingest). All node IDs resolved via `hylla_node_full` with `visibility_mode=include_private`.

**Overview cluster transitive closure:**
- `normalizeRepoOverviewPayload` → `normalizeRepoOverviewPayloadMap` → `normalizeRepoOverviewMetadataRows` → `decodeStoredLLMCostSummary` → `core.LLMCostSummary` (terminus — public).
- All intermediate nodes are artifact-private (`internal/cli/mcp_tools.go`).

**Metadata cluster transitive closure:**
- `normalizeRepoMetadataItem` → `decodeStoredLLMCostSummary` (shared, see above) + `repoMetadataItem` (struct, 27 fields) → `core.LLMCostSummary` (terminus) + `core.ArtifactMetadata`, `core.ArtifactRef`, `core.ArtifactRef.String` (public termini).

**List cluster transitive closure:**
- `queryRepoMetadataRows` → `decodeRepoListMetadata` + `repoListItem`.
- `decodeRepoListMetadata` → `artifactBranchKey` + `decodeStoredLLMCostSummary` (shared) + `repoListItem` + `repoListMetadataRow`.
- `repoListMetadataRow` → no project deps (terminus — stdlib JSON only).
- `artifactBranchKey` → stdlib `strings` only (terminus).
- `repoListItem` → `core.LLMCostSummary` (terminus).
- `decodeRepoListProjectFallback` → `artifactBranchKey` + `repoListItem` (both covered).

**All transitive branches terminate at**: stdlib / `core.*` (public) / `ports.StoragePort` (public) / `scope.*` (sub-drop 1.0, done). No `internal/cli/*` private symbol escapes the enumeration.

**`decodeStoredLLMCostSummary` caller verification (Hylla `callers` field):**
- Callers: `decodeRepoListMetadata`, `normalizeRepoMetadataItem`, `normalizeRepoOverviewMetadataRows`. All three are in 1.2 sub-drop scope. No callers outside artifact domain.

**Extra caller note (Phase 2 scope — does not affect 1.2):**
- `repoListItem` is also used by `artifactListItemsToTUI` (tui_adapter.go), `tuiService.ArtifactList` (tui_adapter.go), `renderArtifactHistoryList` (history.go), `Runner.runHistoryArtifacts` (history.go).
- `repoMetadataItem` is also used by `renderArtifactHistoryDetail` (history.go).
- `normalizeRepoMetadataItem` is also called by `Runner.runHistoryArtifact` (history.go).
- Sub-drop 1.8 rewires all of these to `artifact.*` equivalents. 1.2 builder does NOT touch them.

Cross-boundary note with sub-drop 1.1: unchanged from R1. 1.1 owns `mcp_queries.go` lines :152, :159, :169, :182, :229, :247, :477, :514, :541, :550, :594. 1.2 owns :371, :398, :408, :686. Disjoint.

### N.5 — `_BLOCKERS.toml` Shape

Three droplets, two serialization edges (canonical WORKFLOW.md schema):

```toml
[[blockers]]
node = "1.2.2"
blocked_by = ["1.2.1"]
reason = "same-package compile unit: internal/service/artifact"

[[blockers]]
node = "1.2.3"
blocked_by = ["1.2.2"]
reason = "same-package compile unit: internal/service/artifact"
```

File path: `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/_BLOCKERS.toml` (rewritten to canonical schema this round).

### N.6 — Verification Target

`mage checkPkg ./internal/service/artifact` — runs `go test -race -cover ./internal/service/artifact/...` plus formatting checks. Run after each droplet. Drop-end full gate: `mage check`.

### N.7 — Pure-Additive Invariant

This sub-drop creates `internal/service/artifact/` only. No file in `internal/cli/` is modified. The originals remain present and compiling in `internal/cli` until Phase 2 sub-drop 1.8 rewires and deletes them. The `internal/cli` package continues to build cleanly throughout this sub-drop.

## Hylla Feedback

> **Closeout aggregation note:** entries 1 and 4 below are success-reports ("worked on first try", "no fallbacks needed"), not rebuild-MCP friction. Per `feedback_hylla_feedback_rebuild_only.md`, drop them when aggregating into project-root `HYLLA_FEEDBACK.md` at Phase 7 closeout. Keep entries 2 and 3.

- **Private-symbol walk with `visibility_mode=include_private` worked correctly.** All private helper functions (`normalizeRepoOverviewPayloadMap`, `normalizeRepoOverviewMetadataRows`, `decodeStoredLLMCostSummary`, `repoMetadataItem`, `repoListMetadataRow`, `artifactBranchKey`, `decodeRepoListMetadata`, `decodeRepoListProjectFallback`) resolved on first `hylla_node_full` call without fallback. The explicit `visibility_mode=include_private` flag is load-bearing — R1 failure was rooted in incomplete walks likely missing this parameter.

- **`hylla_node_full` `external_docs` field creates noise for transitive-closure walks.** For a ~30 LOC function, the response payload carries ~6-8 KB of `external_docs` (full Godoc for every stdlib symbol referenced: `json.Unmarshal`, `fmt.Errorf`, `strings.TrimSpace`, etc.). For the "what does this function depend on?" query pattern, `external_docs` is ~95% noise. A `detail_mode=summary` variant that drops `external_docs` and `dependency_relations_*` JSON-string blobs (while retaining `code.depends_on`, `callers`, and `content`) would cut payload by ~80%. **Rebuild MCP ergonomic friction**: add `detail_mode=concise` or make `detail_mode=summary` drop `external_docs`.

- **`callers` field in `hylla_node_full` response is load-bearing for shared-helper detection.** `decodeStoredLLMCostSummary` had 3 callers — confirmed all were artifact-private in one call. No additional `hylla_refs_find` inbound calls needed. The callers array being present directly in the node response saved 3 additional MCP calls. Keep this in the rebuild.

- **No fallbacks to `Read` / `Grep` / `Glob` for Go semantic queries this round.** All Go symbol resolution went through Hylla. Used `Read` only for PLAN.md, `_BLOCKERS.toml`, and QA files (markdown/TOML — Hylla out of scope for these).
