# DROP_1.3 — service/refs typed find-references extraction

**State:** planning
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11)
**Paths (expected):** `internal/service/refs/**` (new dir only)
**Packages (expected):** `internal/service/refs` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.3 row in parent DROP_1's Planner section (lines 121-128)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the `refs.find` handler + DQL builders + refs-specific helpers from `internal/cli/mcp_queries.go` and `internal/cli/mcp_refs.go` (121 LOC) into a new `internal/service/refs/` package.

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.3 row (lines 121-128):

- **DQL builders** (`internal/cli/mcp_queries.go`): `buildFindReferencesQuery`, `findReferencesTraversalFilter`.
- **Refs-specific helpers** (`internal/cli/mcp_refs.go`): `referenceItem`, `referencesDedupe`, `findReferencesPayload`, `decodeFindReferencesPayload`, `flattenFindReferences`, `referenceItemFromNode`, `referenceItemKey`, `defaultReferenceTraversalScope`.

**Cross-domain dependency note** (per parent's round-4 walk): `findReferencesTraversalFilter` has 2 callers — `buildFindReferencesQuery` (in 1.3 scope) AND `logicalTraversalScope.refsScopeFilter` (in sub-drop 1.4 nav scope). The function ports here as `refs.FindReferencesTraversalFilter`; 1.4 imports `internal/service/refs` for it. (Sub-planner at L2 may alternatively decide to place it in `internal/service/scope` if lighter-weight — document the call.)

**External deps the new package will import**:
- `internal/service/scope` for `StringField`, scope parsers, traversal-scope constants (`TraversalScopeArtifact` / `TraversalScopeGlobal` / `TraversalScopeSource`), `NormalizeTraversalScope`, `TraversalFilter`, `InboundPackageTraversalFilter`.
- `internal/service/normalize` for `NormalizeLimit`, `NormalizeNodeType` (used by `mcpServer.handleFindReferences`).
- `core.ArtifactRef` and other types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.3 row for the full enumeration + cross-domain caller flag.

## Planner

### Specify

**Objective:**
Extract the `refs.find` DQL builder, traversal-filter selector, and all refs-specific response-parsing helpers from `internal/cli/mcp_queries.go` and `internal/cli/mcp_refs.go` into a new `internal/service/refs/` package. The package exports: `BuildFindReferencesQuery`, `FindReferencesTraversalFilter`, `DefaultReferenceTraversalScope`, the `ReferenceItem` / `ReferencesDedupe` types, `FlattenFindReferences`, `DecodeFindReferencesPayload`, `ReferenceItemFromNode`, `ReferenceItemKey`. Imports `internal/service/scope` for `TraversalFilter`, `InboundPackageTraversalFilter`, `RootNodeFilter`, `TraversalScopeGlobal`, `TraversalScopeArtifact`, and `StringField`. Pure-additive: originals in `internal/cli` stay untouched until Phase 2 sub-drop 1.8.

Sub-drop 1.4 (`service/nav`) imports `refs.FindReferencesTraversalFilter` — this cross-domain caller means 1.4 must be `blocked_by [1.3]` at the sub-drop level. **Orchestrator must update the parent PLAN.md 1.4 row to add `blocked_by: [1.3]`.**

**AcceptanceCriteria:**
- `internal/service/refs/` package compiles with `mage checkPkg ./internal/service/refs`.
- `refs.BuildFindReferencesQuery(edge, inbound, repoRef, sourceID, snapshot, scope, nodeID, limit)` produces a DQL query whose root filter and edge filter match the originals: source-scope test mirrors `TestBuildFindReferencesQuery_SourceTraversalScope` behavior; global-scope inbound-package test mirrors `TestBuildFindReferencesQuery_GlobalTraversalScope` behavior.
- `refs.FindReferencesTraversalFilter(edge, inbound, scope, repoRef, sourceID, snapshot)` returns `scope.InboundPackageTraversalFilter(...)` when `inbound && edge == "code.depends_on_package"`, else `scope.TraversalFilter(...)`.
- `refs.DefaultReferenceTraversalScope(nodeType, direction)` returns `scope.TraversalScopeGlobal` for `(nodeType="package", direction="inbound")` and `scope.TraversalScopeArtifact` otherwise.
- `refs.FlattenFindReferences(raw)` returns matching root node, deduped refs, and dedupe counts as the original `flattenFindReferences`.
- `refs.ReferenceItemFromNode(node)` uses `scope.StringField` for all field extractions.
- No `internal/cli` types appear in any exported function signature.
- Coverage ≥ 90% (`mage checkPkg ./internal/service/refs` enforces the 70% floor; builder targets 90%).

**ValidationPlan:**
- Builder runs `mage checkPkg ./internal/service/refs` after each droplet.
- Drop-end gate: `mage check` from worktree root.

**RiskNotes:**
- `defaultReferenceTraversalScope` uses `traversalScopeGlobal` and `traversalScopeArtifact` constants directly (lines 119-120, `mcp_refs.go`). In the port, substitute `scope.TraversalScopeGlobal` / `scope.TraversalScopeArtifact`. Builder MUST NOT re-define those constants in `internal/service/refs`.
- `referenceItemFromNode` calls `stringField` (in `mcp_nav.go`). In the port, substitute `scope.StringField`. Builder MUST NOT copy `stringField` into `refs`.
- `findReferencesTraversalFilter` calls `inboundPackageTraversalFilter` and `traversalFilter` (in `mcp_queries.go`). Both already ported to `scope.InboundPackageTraversalFilter` / `scope.TraversalFilter`. Builder MUST NOT copy them; import `internal/service/scope`.
- `buildFindReferencesQuery` has no production callers in the current snapshot (only 2 test callers in `mcp_queries_test.go`). Port it anyway — it is a valid DQL builder, tested, and may be activated in Phase 2 / Drop 2. Mark it as exported.
- `findReferencesPayload` is an internal struct name (`mcp_refs.go:29`). Port it as a private `findRefsPayload` in `helpers.go` (lowercase) to avoid name collision with the `logicalTraversalScope.findReferencesPayload` method in `mcp_logical_traversal.go` scope. The exported struct is `ReferenceItem` (the result type), not this internal decode wrapper. Alternatively keep the decode struct private `findReferencesPayload` — no collision risk since it's package-private. Builder's call; document in BUILDER_WORKLOG.

**ContextBlocks:**

```
constraint (severity: critical)
Pure-additive invariant: builder writes ONLY to internal/service/refs/**
and its _test.go files. internal/cli/*.go files are NOT in the write footprint.
```

```
constraint (severity: high)
Same-package compile-unit rule: droplets 1.3.1 and 1.3.2 both write to
internal/service/refs. They MUST serialize: 1.3.2 blocked_by [1.3.1].
```

```
constraint (severity: high)
No re-extraction: scope.TraversalFilter, scope.InboundPackageTraversalFilter,
scope.RootNodeFilter, scope.StringField, scope.TraversalScopeGlobal,
scope.TraversalScopeArtifact are ALREADY in internal/service/scope (sub-drop
1.0, state: done). Import them; do not copy or redefine them.
```

```
reference (severity: normal)
Verified source locations (hylla_node_full + Read, snapshot 4):
  buildFindReferencesQuery       internal/cli/mcp_queries.go:604 (func at :605)
  findReferencesTraversalFilter  internal/cli/mcp_queries.go:347 (func at :347)
  referenceItem (struct)         internal/cli/mcp_refs.go:11
  referencesDedupe (struct)      internal/cli/mcp_refs.go:22
  findReferencesPayload (struct) internal/cli/mcp_refs.go:29
  decodeFindReferencesPayload    internal/cli/mcp_refs.go:34
  flattenFindReferences          internal/cli/mcp_refs.go:53
  referenceItemFromNode          internal/cli/mcp_refs.go:98
  referenceItemKey               internal/cli/mcp_refs.go:111
  defaultReferenceTraversalScope internal/cli/mcp_refs.go:116
```

```
decision (severity: normal)
findReferencesTraversalFilter lands in internal/service/refs as
refs.FindReferencesTraversalFilter (option a). Sub-drop 1.4 (service/nav)
imports internal/service/refs to access it via logicalTraversalScope.refsScopeFilter.
No circular import: nav imports refs, not the reverse. refs does not import nav.
Option (b) — move to scope — was rejected because the function encodes
refs-specific policy (the edge == "code.depends_on_package" branch), not
a generic DQL primitive.
```

```
decision (severity: normal)
defaultReferenceTraversalScope ports to refs.DefaultReferenceTraversalScope.
It is refs-domain policy (selects default traversal scope for refs.find
based on nodeType + direction). The MCP handler (handleFindReferences in
mcp_tools.go) calls it; after Phase 2 rewire the handler will call
refs.DefaultReferenceTraversalScope directly.
```

```
warning (severity: high)
Cross-sub-drop blocker: sub-drop 1.4 (service/nav) MUST be blocked_by [1.3]
because logicalTraversalScope.refsScopeFilter calls findReferencesTraversalFilter
which ports to refs.FindReferencesTraversalFilter. The parent DROP_1 PLAN.md
row for 1.4 currently lists blocked_by [1.0, 1.0b] — orchestrator must add
blocked_by [1.3] to that row before 1.4 starts building.
```

```
note (severity: low)
buildFindReferencesQuery has only test callers in current snapshot (2 tests
in mcp_queries_test.go: TestBuildFindReferencesQuery_SourceTraversalScope
and TestBuildFindReferencesQuery_GlobalTraversalScope). No production callers
found in snapshot 4. Port and export anyway — tests prove correctness, and
Drop 2 may activate the direct-DQL path.
```

**KindPayload (plan shape):**
```json
{
  "children": [
    {
      "kind": "build",
      "title": "1.3.1 — refs DQL builder + traversal filter",
      "blocked_by": []
    },
    {
      "kind": "build",
      "title": "1.3.2 — refs response helpers + default scope selector",
      "blocked_by": ["1.3.1"]
    }
  ]
}
```

**CompletionContract:**

StartCriteria:
- `internal/service/scope/` exists and passes `mage checkPkg ./internal/service/scope` (sub-drop 1.0, state: done).
- `internal/service/normalize/` exists and passes `mage checkPkg ./internal/service/normalize` (sub-drop 1.0b, state: done).

CompletionCriteria:
- `mage checkPkg ./internal/service/refs` passes with ≥ 90% coverage.
- No `internal/cli` files modified.

CompletionChecklist:
- [ ] Droplet 1.3.1 builder complete and build-QA passed.
- [ ] Droplet 1.3.2 builder complete and build-QA passed.
- [ ] `mage check` passes at drop-end.

---

### Decomposition

**Cut: Cut A (per-source-file) → 2 droplets.** The two source files represent genuinely distinct concerns: DQL query construction (`mcp_queries.go` symbols: ~40 LOC) vs response parsing and result flattening (`mcp_refs.go` symbols: ~121 LOC). The two clusters have no symbol dependencies on each other (the helpers in `mcp_refs.go` do not call `buildFindReferencesQuery` or `findReferencesTraversalFilter`). Both droplets write to `internal/service/refs` and must serialize due to the same-package compile-unit rule.

---

#### Droplet 1.3.1 — refs DQL builder + traversal filter

- **State:** todo
- **Paths:**
  - `internal/service/refs/query.go` (new — not yet in tree)
  - `internal/service/refs/query_test.go` (new — not yet in tree)
- **Packages:** `internal/service/refs`
- **Blocked by:** — (no 1.3-siblings yet; precursors 1.0 and 1.0b are done)

**Description:**
Create `internal/service/refs/query.go`. Port the following symbols from `internal/cli/mcp_queries.go`. Builder MUST run `hylla_node_full` on each symbol for the current body before porting.

1. `findReferencesTraversalFilter` → exported `FindReferencesTraversalFilter(edge string, inbound bool, scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string` — source: `internal/cli/mcp_queries.go:347`. Calls `scope.InboundPackageTraversalFilter(scope, repoRef, sourceID, snapshot)` (from `internal/service/scope`) when `inbound && edge == "code.depends_on_package"`, else `scope.TraversalFilter(scope, repoRef, sourceID, snapshot)`. Do NOT copy `inboundPackageTraversalFilter` or `traversalFilter` — import `internal/service/scope`. Godoc: "FindReferencesTraversalFilter returns the edge-expansion filter for refs.find queries."

2. `buildFindReferencesQuery` → exported `BuildFindReferencesQuery(edge string, inbound bool, repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int) string` — source: `internal/cli/mcp_queries.go:604` (func at :605). Calls `scope.RootNodeFilter(repoRef, snapshot)` (from `internal/service/scope`) and `FindReferencesTraversalFilter(...)` (above). Stdlib: `fmt`, `strings`. Godoc: "BuildFindReferencesQuery builds a DQL query to find references via a given edge."

**Acceptance:**
- `mage checkPkg ./internal/service/refs` passes.
- `TestBuildFindReferencesQuery_SourceTraversalScope` — table-driven: given `edge="code.depends_on"`, `inbound=true`, `repoRef={ArtifactID:"repo",Branch:"main"}`, `sourceID="github.com/acme/repo"`, `snapshot=7`, `scope="source"`, `nodeID="node"`, `limit=3` → output contains `root(func: eq(id, "node"), first: 1) @filter(eq(artifact_ref, "repo@main") AND eq(branch, "main") AND` and source-scoped edge filter. (new, not yet in tree)
- `TestBuildFindReferencesQuery_GlobalTraversalScope` — given `edge="code.depends_on_package"`, `inbound=true`, `scope="global"`, `snapshot=7` → output contains `@filter(((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7))))` on the refs edge. (new, not yet in tree)
- `TestFindReferencesTraversalFilter_InboundPackage` — given `edge="code.depends_on_package"`, `inbound=true` → returns `scope.InboundPackageTraversalFilter(...)` output. (new, not yet in tree)
- `TestFindReferencesTraversalFilter_OutboundOrNonPackage` — given `edge="code.depends_on"`, `inbound=true` → returns `scope.TraversalFilter(...)` output. (new, not yet in tree)
- Coverage ≥ 90%.

**Mage target:** `mage checkPkg ./internal/service/refs`

---

#### Droplet 1.3.2 — refs response helpers + default scope selector

- **State:** todo
- **Paths:**
  - `internal/service/refs/helpers.go` (new — not yet in tree)
  - `internal/service/refs/helpers_test.go` (new — not yet in tree)
- **Packages:** `internal/service/refs`
- **Blocked by:** 1.3.1 (same-package compile-unit rule: `internal/service/refs`)

**Description:**
Create `internal/service/refs/helpers.go`. Port the following symbols from `internal/cli/mcp_refs.go`. Builder MUST read each function body via `hylla_node_full` before porting.

1. `referenceItem` → exported `ReferenceItem` struct — source: `internal/cli/mcp_refs.go:11`. 7 fields (`ID`, `ArtifactRef`, `Branch`, `SourceID`, `ParentID`, `FilePath`, `BlockKind`) with identical JSON tags (`id`, `artifact_ref`, `branch`, `source_id`, `parent_id`, `file_path`, `block_kind`). Deps: `encoding/json` only. Godoc: "ReferenceItem captures one flattened refs.find result row."

2. `referencesDedupe` → exported `ReferencesDedupe` struct — source: `internal/cli/mcp_refs.go:22`. 3 fields (`Total int json:"total"`, `Unique int json:"unique"`, `Duplicates int json:"duplicates"`). Godoc: "ReferencesDedupe summarizes flattened refs.find counts."

3. Private `findReferencesPayload` struct (keep name lowercase) — source: `internal/cli/mcp_refs.go:29`. Internal decode wrapper: `Root []map[string]any json:"root"`. Not exported.

4. `decodeFindReferencesPayload` → exported `DecodeFindReferencesPayload(raw []byte) (findReferencesPayload, error)` — source: `internal/cli/mcp_refs.go:34`. Deps: `encoding/json`, `fmt`. Handles double-envelope (`{"data": ...}`) and raw forms. Godoc: "DecodeFindReferencesPayload extracts the refs.find payload from a Dgraph response."

5. `flattenFindReferences` → exported `FlattenFindReferences(raw []byte) (*ReferenceItem, []ReferenceItem, ReferencesDedupe, error)` — source: `internal/cli/mcp_refs.go:53`. Calls `DecodeFindReferencesPayload`, `ReferenceItemFromNode`, `ReferenceItemKey`. Builder MUST read full function body (deduplication map logic). Godoc: "FlattenFindReferences returns the root node, unique refs, and dedupe counts for refs.find output."

6. `referenceItemFromNode` → exported `ReferenceItemFromNode(node map[string]any) ReferenceItem` — source: `internal/cli/mcp_refs.go:98`. Calls `stringField` from `mcp_nav.go`; substitute with `scope.StringField(node, field)` from `internal/service/scope`. Godoc: "ReferenceItemFromNode converts one decoded Dgraph node into a flattened refs item."

7. `referenceItemKey` → exported `ReferenceItemKey(item ReferenceItem) string` — source: `internal/cli/mcp_refs.go:111`. Stdlib `strings.TrimSpace` only. Returns `ArtifactRef + "\x00" + Branch + "\x00" + ID`. Godoc: "ReferenceItemKey returns a stable dedupe key for refs items."

8. `defaultReferenceTraversalScope` → exported `DefaultReferenceTraversalScope(nodeType string, direction string) string` — source: `internal/cli/mcp_refs.go:116`. Uses `traversalScopeGlobal` and `traversalScopeArtifact` — substitute with `scope.TraversalScopeGlobal` / `scope.TraversalScopeArtifact`. Stdlib `strings`. Godoc: "DefaultReferenceTraversalScope selects the least-surprising default scope for refs.find."

**Acceptance:**
- `mage checkPkg ./internal/service/refs` passes (covers 1.3.1 and 1.3.2 together).
- `TestDecodeFindReferencesPayload_DataEnvelope` — given a JSON with outer `{"data": ...}` wrapping → returns decoded payload with non-empty `Root`. (new, not yet in tree)
- `TestDecodeFindReferencesPayload_RawForm` — given a JSON without outer envelope → returns decoded payload directly. (new, not yet in tree)
- `TestFlattenFindReferences_DeduplicatesRefs` — given raw JSON with duplicate child IDs → returned `[]ReferenceItem` has no duplicates; `ReferencesDedupe.Duplicates` is positive. (new, not yet in tree)
- `TestFlattenFindReferences_EmptyPayload` — given raw JSON with no root entries → returns `(nil, nil, zero-dedupe, nil)`. (new, not yet in tree)
- `TestReferenceItemFromNode_AllFields` — given a `map[string]any` with all fields populated → returned `ReferenceItem` has matching values. (new, not yet in tree)
- `TestReferenceItemKey_Stable` — given a `ReferenceItem` → returned key is `"artifactRef\x00branch\x00id"` with trimmed whitespace. (new, not yet in tree)
- `TestDefaultReferenceTraversalScope_InboundPackage` — given `("package", "inbound")` → returns `scope.TraversalScopeGlobal`. (new, not yet in tree)
- `TestDefaultReferenceTraversalScope_BlockInbound` — given `("block", "inbound")` → returns `scope.TraversalScopeArtifact`. (new, not yet in tree)
- Coverage ≥ 90%.

**Mage target:** `mage checkPkg ./internal/service/refs`

---

## Notes

### N.1 — Sizing

Two droplets. Droplet 1.3.1: ~40 LOC production code (2 functions). Droplet 1.3.2: ~121 LOC production code (3 structs + 5 functions). Both well under the 200 LOC soft ceiling. Each droplet has its own test file.

### N.2 — Cut Rationale

Cut A (per-source-file) with 2 droplets. The two source files encode genuinely distinct concerns: DQL query construction (`mcp_queries.go` symbols) vs response parsing/flattening/deduplication (`mcp_refs.go` symbols). The `mcp_refs.go` helpers have zero symbol dependencies on `buildFindReferencesQuery` or `findReferencesTraversalFilter` — they are semantically independent. This makes Cut A natural and clean; no artificial sequencing is needed beyond the same-package compile-unit rule.

A single-droplet alternative (~161 LOC combined) would also pass the atomic-droplet size rule, but the two-file split makes Builder review easier and QA coverage attribution cleaner.

### N.3 — Cross-Droplet and Cross-Sub-Drop Design

**Within 1.3:** No symbol in 1.3.2 (`mcp_refs.go` cluster) calls any symbol in 1.3.1 (`mcp_queries.go` cluster). The `blocked_by [1.3.1]` on 1.3.2 is purely the same-package compile-unit rule, not a semantic dependency.

**Cross-sub-drop (`findReferencesTraversalFilter` decision):** `FindReferencesTraversalFilter` ports to `internal/service/refs` (option a). Rationale:
- The function encodes refs-specific policy (special-casing the `code.depends_on_package` inbound edge) — it is NOT a generic traversal primitive.
- `internal/service/scope` already contains the three generic traversal-filter assemblers it calls (`TraversalFilter`, `InboundPackageTraversalFilter`, `NavTraversalFilter`). Adding a refs-specific policy function there would break cohesion.
- Sub-drop 1.4 (`service/nav`) uses it via `logicalTraversalScope.refsScopeFilter` — 1.4 imports `internal/service/refs`. No circular dependency exists: refs does not import nav.
- **Required parent PLAN.md update:** the 1.4 row currently lists `blocked_by [1.0, 1.0b]`. It MUST also list `blocked_by [1.3]`. Escalated to orchestrator.

**Public API surface of `internal/service/refs`:**
`BuildFindReferencesQuery`, `FindReferencesTraversalFilter`, `ReferenceItem`, `ReferencesDedupe`, `DecodeFindReferencesPayload`, `FlattenFindReferences`, `ReferenceItemFromNode`, `ReferenceItemKey`, `DefaultReferenceTraversalScope`.

### N.4 — L2-Walk Findings

Walk executed this planning round against Hylla snapshot 4 (latest ingest, commit `92a2445d`). All node IDs resolved via `hylla_node_full(visibility_mode=include_private, detail_mode=summary)`.

**`mcp_queries.go` cluster (`buildFindReferencesQuery`, `findReferencesTraversalFilter`):**
- `buildFindReferencesQuery.code.depends_on`: `findReferencesTraversalFilter` (1.3 scope), `rootNodeFilter` (→ `scope.RootNodeFilter`, done), `core.ArtifactRef` (public terminus). Stdlib: `fmt`, `strings`. CLOSED.
- `findReferencesTraversalFilter.code.depends_on`: `inboundPackageTraversalFilter` (→ `scope.InboundPackageTraversalFilter`, done), `traversalFilter` (→ `scope.TraversalFilter`, done), `core.ArtifactRef` (public terminus). CLOSED.
- `findReferencesTraversalFilter.callers`: `buildFindReferencesQuery` (1.3.1 scope) + `logicalTraversalScope.refsScopeFilter` (1.4 nav scope — cross-sub-drop residual, see N.3).
- `buildFindReferencesQuery.callers`: `TestBuildFindReferencesQuery_GlobalTraversalScope` + `TestBuildFindReferencesQuery_SourceTraversalScope` (both test-only). No production callers in snapshot 4.

**`mcp_refs.go` cluster (all 8 symbols):**
- `referenceItem` → stdlib JSON tags only. CLOSED.
- `referencesDedupe` → stdlib JSON tags only. CLOSED.
- `findReferencesPayload` → stdlib JSON tags only. CLOSED.
- `decodeFindReferencesPayload` → calls `findReferencesPayload` (same file, 1.3.2 scope). Stdlib: `encoding/json`, `fmt`. CLOSED.
- `flattenFindReferences` → calls `decodeFindReferencesPayload`, `referenceItemFromNode`, `referenceItemKey` (all same file, 1.3.2 scope). CLOSED.
- `referenceItemFromNode` → calls `stringField` (in `mcp_nav.go` → `scope.StringField`, done). Uses `referenceItem` (same file). CLOSED.
- `referenceItemKey` → stdlib `strings` only. CLOSED.
- `defaultReferenceTraversalScope` → uses `traversalScopeGlobal` / `traversalScopeArtifact` (in `mcp_tools.go` → `scope.TraversalScopeGlobal` / `scope.TraversalScopeArtifact`, done). Stdlib: `strings`. CLOSED.

**All transitive branches terminate at:** `internal/service/scope` (done), `internal/core` (public), stdlib. No `internal/cli/*` private symbol escapes the 1.3 enumeration.

**Extra note:** `referenceEdge` (`mcp_tools.go`) is called by `handleFindReferences` and maps `nodeType` → DQL predicate. It is NOT in the 1.3 seed symbol set and stays in `internal/cli` until Phase 2. The handler resolves it before constructing the `logicalTraversalScope`; `service/refs` does not need it.

### N.5 — `_BLOCKERS.toml` Shape

Two droplets, one serialization edge:

```toml
[[blockers]]
node = "1.3.2"
blocked_by = ["1.3.1"]
reason = "same-package compile unit: internal/service/refs"
```

File path: `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.3_SERVICE_REFS/_BLOCKERS.toml` (to be created when Phase 4 build starts).

### N.6 — Verification Target

`mage checkPkg ./internal/service/refs` — runs `go test -race -cover ./internal/service/refs/...` plus formatting checks. Run after each droplet. Drop-end full gate: `mage check`.

Note: `./` prefix on package path is required per 1.0b builder discovery (mage targets require the `./` prefix).

### N.7 — Pure-Additive Invariant

This sub-drop creates `internal/service/refs/` only. No file in `internal/cli/` is modified. The originals remain present and compiling in `internal/cli` until Phase 2 sub-drop 1.8 rewires and deletes them. The `internal/cli` package continues to build cleanly throughout this sub-drop.

## Hylla Feedback

- **`hylla_node_full` with `visibility_mode=include_private, detail_mode=summary` resolved all 10 seed symbols on first call without fallback.** The `callers` field was load-bearing for confirming the `findReferencesTraversalFilter` cross-sub-drop caller (`logicalTraversalScope.refsScopeFilter`) — confirmed in one call. No additional `hylla_refs_find` calls needed.
- **`detail_mode=summary` still includes `external_docs` and full `dependency_relations_*` JSON string blobs** — these add ~6-8 KB per node and are ~95% noise for transitive-closure walks. The rebuild MCP ergonomic ask: add `detail_mode=concise` that returns `code.depends_on`, `callers`, `content`, `docstring`, `file_path`, `tail_symbol` only — dropping `external_docs`, `dependency_relations_*`, `commit_membership`, and `scc_*` fields. This would cut payload by ~75-80% for the planning walk pattern. (Same feedback as reported in 1.2 N.7 Hylla Feedback; resubmitting as this remains the primary ergonomic friction for L2 planners.)
- No fallbacks to `Read` / `Grep` / `Glob` for Go semantic queries this round. Used `Read` only for PLAN.md, source files (to verify line numbers and content directly), and test files (to confirm existing test names — `mcp_queries_test.go:91`, `mcp_queries_test.go:104`). Hylla answered all symbol-level questions.
