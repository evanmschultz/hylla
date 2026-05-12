# DROP_1.2 — service/artifact typed artifact extraction

**State:** planning
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11; both Phase 1a precursors complete)
**Paths (expected):** `internal/service/artifact/**` (new dir only)
**Packages (expected):** `internal/service/artifact` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.2 row in parent DROP_1's Planner section (lines 112-119)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the typed artifact service (`overview` / `metadata` / `list`) from the artifact-related handlers in `internal/cli/mcp_queries.go` plus the supporting DQL builder `buildRepoOverviewQuery` (which reaches `RepoScopeFilter` + `JoinFilterClauses` from sub-drop 1.0) into a new `internal/service/artifact/` package. NO modifications to `internal/cli/*.go` files in this sub-drop (originals stay until Phase 2 sub-drop 1.8 rewires callers and deletes duplicates).

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.2 row (line 116):

- **Typed service surface**: artifact `overview` / `metadata` / `list` executors.
- **DQL builder**: `buildRepoOverviewQuery` (in `internal/cli/mcp_queries.go`) — reaches `RepoScopeFilter` + `JoinFilterClauses` from `internal/service/scope`.
- **Plus the artifact-related handler logic** currently in `internal/cli/mcp_queries.go` that backs the three MCP tool calls.

**External deps the new package will import** (verified by parent's L1 walk):
- `internal/service/scope` for scope parsers + DQL filter primitives (`RepoScopeFilter`, `JoinFilterClauses`, etc.).
- `internal/service/normalize` for `NormalizeLimit` (used by `repoList`).
- `core.ArtifactRef` and other domain types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.2 row (lines 112-119) for full enumeration with `code.depends_on` + `callers` walks AND N.7.j L2-walk-obligation note (L2 sub-planner re-walks closed transitive graph against the live tree before authoring).

## Planner

### Specify

**Objective:**
Extract the typed artifact service from `internal/cli/mcp_tools.go` and `internal/cli/mcp_queries.go` into a new `internal/service/artifact/` package. The service exposes three executor functions (`ExecuteOverview`, `ExecuteMetadata`, `ExecuteList`) that accept `context.Context`, a `StoragePort`, and typed request parameters — no MCP types in signatures. Imports `internal/service/scope` for DQL filter primitives and `internal/service/normalize` for `NormalizeLimit`. Pure-additive: originals in `internal/cli` stay untouched until Phase 2 sub-drop 1.8.

**AcceptanceCriteria:**
- `internal/service/artifact/` package compiles with `mage checkPkg ./internal/service/artifact`.
- `artifact.ExecuteOverview(ctx, storage, ref, snapshot, limit, includeSummary)` replicates the DQL query logic of `buildRepoOverviewQuery` (verified by `mcp_queries.go:408-474`) and returns the normalized `json.RawMessage` payload.
- `artifact.ExecuteMetadata(ctx, storage, ref)` replicates the metadata-load + normalize logic of `handleRepoMetadata` and returns a normalized metadata item.
- `artifact.ExecuteList(ctx, storage, limit)` replicates the metadata-row query + code.Project fallback logic of `handleRepoList` and returns `[]ArtifactListItem`.
- Coverage ≥ 90% (`mage checkPkg ./internal/service/artifact` enforces the 70% floor; builder targets 90%).
- No `internal/cli` types or `mcp-go` types appear in any exported function signature.

**ValidationPlan:**
- Builder runs `mage checkPkg ./internal/service/artifact` after each droplet. This target runs `go test -race -cover ./internal/service/artifact/...` plus formatting checks.
- Drop-end gate: `mage check` from worktree root.

**RiskNotes:**
- `normalizeRepoOverviewPayload` rewrites JSON in-place (decodes + re-encodes). Builder must read the full function body in `mcp_tools.go` before porting; a shape_hint summary is not sufficient for JSON-mutation logic.
- `normalizeRepoMetadataItem` converts `core.ArtifactMetadata` to a stable map. Same risk — full read required before porting.
- `indentForNestedField` has exactly one caller (`buildRepoOverviewQuery`). It is artifact-specific DQL formatting, not a generic scope primitive. Must NOT be re-ported to `internal/service/scope`.
- `buildRepoListProjectFallbackQuery` calls `latestVersionFilter()` which is now `scope.LatestVersionFilter`. Builder must use the already-extracted `scope.LatestVersionFilter`, NOT redefine it.
- `activeSnapshotForMetadata` stays in `internal/cli/mcp_tools.go`. The typed service takes a pre-resolved `snapshot int64` parameter — the handler resolves it before calling the service. Builder must NOT port `activeSnapshotForMetadata` into 1.2.

**ContextBlocks:**

```
constraint (severity: critical)
Pure-additive invariant: builder writes ONLY to internal/service/artifact/**
and its _test.go files. internal/cli/*.go files are NOT in the write footprint.
```

```
constraint (severity: high)
Same-package compile-unit rule: both droplets (1.2.1, 1.2.2) write to
internal/service/artifact. They MUST serialize via blocked_by: [1.2.1] on 1.2.2.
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
Verified source locations from N.7.j walk:
  buildRepoOverviewQuery         internal/cli/mcp_queries.go:408
  indentForNestedField           internal/cli/mcp_queries.go:686
  buildRepoListMetadataQuery     internal/cli/mcp_queries.go:371
  buildRepoListProjectFallbackQuery  internal/cli/mcp_queries.go:398
  handleRepoOverview             internal/cli/mcp_tools.go
  handleRepoMetadata             internal/cli/mcp_tools.go
  handleRepoList                 internal/cli/mcp_tools.go
  normalizeRepoOverviewPayload   internal/cli/mcp_tools.go
  normalizeRepoMetadataItem      internal/cli/mcp_tools.go
  queryRepoMetadataRows          internal/cli/mcp_tools.go
  decodeRepoListProjectFallback  internal/cli/mcp_tools.go
  repoListItem (struct)          internal/cli/mcp_tools.go
```

```
decision (severity: normal)
activeSnapshotForMetadata stays in internal/cli. The typed artifact.ExecuteOverview
takes snapshot int64 as input. The MCP handler resolves the snapshot via
activeSnapshotForMetadata before calling the service. This preserves hexagonal
architecture without porting a cli-infrastructure helper.
```

```
warning (severity: high)
indentForNestedField has only one production caller (buildRepoOverviewQuery).
It is an artifact-DQL-specific formatting helper. It ports to
internal/service/artifact/overview.go as a private helper — NOT to scope or
to a shared utility.
```

```
note (severity: normal)
repoListItem struct must also port to internal/service/artifact/ (as a public
ArtifactListItem or equivalent) since it is the return element type for
ExecuteList. The name can be revised to follow public-symbol conventions.
```

**KindPayload (plan shape):**
```json
{
  "children": [
    {
      "kind": "build",
      "title": "1.2.1 — artifact overview DQL builder + normalizer",
      "blocked_by": []
    },
    {
      "kind": "build",
      "title": "1.2.2 — artifact metadata + list executors",
      "blocked_by": ["1.2.1"]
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
- [ ] `mage check` passes at drop-end.

---

### Decomposition

**Cut: Cut B (per-cluster) → 2 droplets.** The artifact surface has three distinct executor clusters separated by DQL-builder complexity. The overview cluster (1 DQL builder + 1 formatter + 1 normalizer + executor) is ~120 LOC of production code; the metadata+list cluster (2 DQL builders + 1 struct + 2 decode helpers + 1 normalizer + 2 executors) is ~140 LOC of production code. Splitting into 2 droplets keeps each under the 200 LOC soft ceiling and respects the 1-4 code-block rule. A single droplet spanning all three would touch ~260-280 LOC and 3-4 code blocks each, pushing past the ceiling.

Both droplets write to `internal/service/artifact` (same package). Serialized via `blocked_by`.

---

#### Droplet 1.2.1 — artifact overview DQL builder + normalizer

- **State:** todo
- **Paths:**
  - `internal/service/artifact/overview.go` (new — not yet in tree)
  - `internal/service/artifact/overview_test.go` (new — not yet in tree)
- **Packages:** `internal/service/artifact`
- **Blocked by:** — (no siblings yet; 1.0 and 1.0b are done)

**Description:**
Create `internal/service/artifact/overview.go`. Port the following symbols from their read-only source locations:

1. `buildRepoOverviewQuery` → `BuildOverviewQuery(repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) string` — source: `internal/cli/mcp_queries.go:408-474`. Depends on `scope.JoinFilterClauses`, `scope.RepoScopeFilter`, `scope.SnapshotVersionFilter`, `scope.RepoBranchFilter`, `scope.RepoRefValue` (all from `internal/service/scope`, sub-drop 1.0 done) and `indentForNestedField` (local private helper below). No other project-local deps.

2. `indentForNestedField` → private helper `indentForNestedField(value string) string` — source: `internal/cli/mcp_queries.go:686-698`. Sole production caller is `buildRepoOverviewQuery`. Stays private in `overview.go`. Pure stdlib `strings`.

3. `normalizeRepoOverviewPayload` → exported `NormalizeOverviewPayload(raw []byte) ([]byte, error)` — source: `internal/cli/mcp_tools.go`. Builder MUST read the full function body before porting (JSON-mutation logic; summary from Hylla is insufficient). Docstring: "NormalizeOverviewPayload rewrites overview metadata so encoded cost rollups are returned as structured JSON."

4. Define typed executor: `ExecuteOverview(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) (json.RawMessage, error)` — **new, not yet in tree**. Calls `storage.Query(ctx, BuildOverviewQuery(repoRef, snapshot, limit, includeSummary), nil)` then `NormalizeOverviewPayload(raw)`. Returns normalized JSON or wrapped error.

**Acceptance:**
- `mage checkPkg ./internal/service/artifact` passes.
- `TestBuildOverviewQuery_Metadata` — table-driven: given `repoRef`, `snapshot=0`, `limit=10`, `includeSummary=false` → DQL output contains `metadata(func: eq(artifact_ref` and `@filter(` clauses from `scope.RepoScopeFilter` + `scope.SnapshotVersionFilter`. (new, not yet in tree)
- `TestBuildOverviewQuery_WithSummary` — given `includeSummary=true` → DQL output contains `"summary"` field in field list. (new, not yet in tree)
- `TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields` — the project_snapshots nested block does not contain duplicate field names. Mirrors the existing `TestBuildRepoOverviewQuery_ProjectSnapshotsAvoidDuplicateFields` in `internal/cli/mcp_queries_test.go` (that test tests the original; this test tests the ported version). (new, not yet in tree)
- `TestNormalizeOverviewPayload_PassthroughWhenNoCostJSON` — given a raw JSON with no encoded cost string → output equals input (no panic, no error). (new, not yet in tree)
- `TestNormalizeOverviewPayload_DecodesNestedCostJSON` — given a raw JSON where `llm_cost_summary` is a JSON-escaped string → output has `llm_cost_summary` as a structured object. (new, not yet in tree)
- Coverage ≥ 90%.

**Mage target:** `mage checkPkg ./internal/service/artifact`

---

#### Droplet 1.2.2 — artifact metadata + list executors

- **State:** todo
- **Paths:**
  - `internal/service/artifact/metadata.go` (new — not yet in tree)
  - `internal/service/artifact/list.go` (new — not yet in tree)
  - `internal/service/artifact/artifact_test.go` (new — not yet in tree; covers metadata + list)
- **Packages:** `internal/service/artifact`
- **Blocked by:** 1.2.1 (same-package compile-unit rule)

**Description:**
Create `internal/service/artifact/metadata.go` and `internal/service/artifact/list.go`. Port the following symbols:

**`metadata.go`:**

1. `normalizeRepoMetadataItem` → exported `NormalizeMetadataItem(metadata core.ArtifactMetadata) (map[string]any, error)` — source: `internal/cli/mcp_tools.go`. Builder MUST read the full function body. Docstring: "NormalizeMetadataItem converts stored artifact metadata into one stable MCP response object."

2. Define typed executor: `ExecuteMetadata(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef) (map[string]any, error)` — **new, not yet in tree**. Calls `storage.LoadArtifactMetadata(ctx, repoRef)`, returns `("", false, err)` if not found (caller wraps into appropriate error), then `NormalizeMetadataItem(metadata)`.

**`list.go`:**

3. `buildRepoListMetadataQuery` → `BuildListMetadataQuery(limit int) string` — source: `internal/cli/mcp_queries.go:371-396`. No local project deps; uses only `fmt.Sprintf`. (new public name)

4. `buildRepoListProjectFallbackQuery` → `BuildListProjectFallbackQuery(limit int) string` — source: `internal/cli/mcp_queries.go:398-406`. Calls `scope.LatestVersionFilter` (from `internal/service/scope`, sub-drop 1.0 done). (new public name)

5. `repoListItem` struct → public `ArtifactListItem` struct — source: `internal/cli/mcp_tools.go`. Fields: `ArtifactRef string`, `Branch string`, `Source string` (and any other fields confirmed by reading the struct). (new public name; original stays in `mcp_tools.go` as private type)

6. `queryRepoMetadataRows` → private `queryMetadataRows(ctx context.Context, storage ports.StoragePort, query string) ([]ArtifactListItem, error)` — source: `internal/cli/mcp_tools.go`. Builder MUST read the full function body (decodes JSON, maps to list items). Private helper.

7. `decodeRepoListProjectFallback` → private `decodeProjectFallback(raw []byte) ([]ArtifactListItem, error)` — source: `internal/cli/mcp_tools.go`. Private helper.

8. Define typed executor: `ExecuteList(ctx context.Context, storage ports.StoragePort, limit int) ([]ArtifactListItem, error)` — **new, not yet in tree**. Calls `queryMetadataRows` + project-fallback path, sorts and truncates to limit. Sorting logic mirrors `handleRepoList`'s `sort.Slice` (confirmed from Hylla content field). Uses `normalize.NormalizeLimit` — no, wait: `limit` is pre-normalized by the caller (handler). The typed service takes an already-validated `limit int`. Builder confirms this from `handleRepoList` content.

**Acceptance:**
- `mage checkPkg ./internal/service/artifact` passes (covers both 1.2.1 and 1.2.2 together at this point).
- `TestBuildListMetadataQuery_Format` — given `limit=50` → output contains `type(artifact.Metadata)` and `first: 50`. (new, not yet in tree)
- `TestBuildListProjectFallbackQuery_Format` — given `limit=20` → output contains `type(code.Project)` and `first: 20` and a `@filter(` clause from `scope.LatestVersionFilter`. (new, not yet in tree)
- `TestNormalizeMetadataItem_RoundTrips` — given a `core.ArtifactMetadata` with known fields → output map contains matching values and no panics. (new, not yet in tree)
- `TestDecodeProjectFallback_ParsesRefs` — given a JSON payload from a `code.Project` DQL response → output slice has correct `ArtifactRef` and `Branch` values. (new, not yet in tree)
- Coverage ≥ 90%.

**Mage target:** `mage checkPkg ./internal/service/artifact`

## Notes

### N.1 — Sizing

Two droplets. Droplet 1.2.1 (~120 LOC production + tests). Droplet 1.2.2 (~140 LOC production + tests). Cut at the overview cluster boundary (one DQL builder + one formatting helper + one JSON normalizer + executor) vs. the metadata+list cluster (two DQL builders + one struct + two decode helpers + one row normalizer + two executors). Each droplet is 3-4 code blocks — within the till-go template ceiling.

### N.2 — Cut Rationale

Cut B (per-cluster) with 2 droplets. A single droplet would exceed the 200 LOC soft ceiling for production code (~260-280 LOC estimated). The overview cluster is self-contained: its only intra-package dep is `indentForNestedField` which is private. The metadata+list cluster shares `ArtifactListItem` as a type but that is internal to 1.2.2 and not a cross-droplet dependency.

### N.3 — Cross-Droplet Design

- `ArtifactListItem` (the renamed `repoListItem`) is defined in `list.go` (1.2.2). Only `list.go`-internal functions reference it.
- `overview.go` (1.2.1) has no runtime dependency on `metadata.go` or `list.go` symbols. The serialization is pure same-package compile-unit safety.
- Public API surface: `BuildOverviewQuery`, `NormalizeOverviewPayload`, `ExecuteOverview`, `BuildListMetadataQuery`, `BuildListProjectFallbackQuery`, `ArtifactListItem`, `ExecuteMetadata`, `NormalizeMetadataItem`, `ExecuteList`.

### N.4 — L2-Walk Findings

Walk performed against snapshot 4 (latest ingest). Findings:

- `buildRepoOverviewQuery` has 7 project deps, all confirmed going to `scope.*` (from 1.0). The single remaining non-scope dep is `indentForNestedField`, which is artifact-exclusive (1 caller only).
- `handleRepoOverview` depends on `activeSnapshotForMetadata` — this helper stays in `mcp_tools.go`. The typed service receives `snapshot int64` as a pre-resolved parameter from the handler.
- `handleRepoMetadata` depends on `normalizeRepoMetadataItem` — artifact-exclusive (`handleRepoMetadata` is its only non-test caller, per the `callers` walk).
- `handleRepoList` depends on `buildRepoListMetadataQuery`, `buildRepoListProjectFallbackQuery`, `queryRepoMetadataRows`, `decodeRepoListProjectFallback`, `repoListItem` — all confirmed artifact-exclusive.
- `buildRepoListProjectFallbackQuery` depends on `latestVersionFilter` which is `scope.LatestVersionFilter` (from 1.0, done).
- No cross-sub-drop residuals found. No E1/E2-class symbols surfaced. All deps are either going to `scope`, `normalize`, `core`, stdlib, or are artifact-exclusive helpers ported in 1.2 itself.

Cross-boundary note with sub-drop 1.1: the overlap file is `mcp_queries.go`. The artifact-relevant functions in that file are `buildRepoOverviewQuery` (lines 408-474), `buildRepoListMetadataQuery` (lines 371-396), `buildRepoListProjectFallbackQuery` (lines 398-406), and `indentForNestedField` (lines 686-698). None of these appear in the 1.1 symbol list. The boundary is clean.

### N.5 — `_BLOCKERS.toml` Shape

Two droplets, one serialization edge:

```toml
[[blocker]]
from = "1.2.2"
to   = "1.2.1"
reason = "same-package compile unit: internal/service/artifact"
```

File path: `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.2_SERVICE_ARTIFACT/_BLOCKERS.toml` (new, authored by orch after plan-QA).

### N.6 — Verification Target

`mage checkPkg ./internal/service/artifact` — runs `go test -race -cover ./internal/service/artifact/...` plus formatting checks. Run after each droplet. Drop-end full gate: `mage check`.

### N.7 — Pure-Additive Invariant

This sub-drop creates `internal/service/artifact/` only. No file in `internal/cli/` is modified. The originals (`buildRepoOverviewQuery`, `buildRepoListMetadataQuery`, `buildRepoListProjectFallbackQuery`, `indentForNestedField` in `mcp_queries.go`; `normalizeRepoOverviewPayload`, `normalizeRepoMetadataItem`, `queryRepoMetadataRows`, `decodeRepoListProjectFallback`, `repoListItem`, `handleRepoOverview`, `handleRepoMetadata`, `handleRepoList` in `mcp_tools.go`) remain present and compiling in `internal/cli` until Phase 2 sub-drop 1.8 rewires and deletes them. The `internal/cli` package continues to build cleanly throughout this sub-drop.
