# DROP_1.4 — service/nav typed graph-nav extraction

**State:** planning
**Blocked by:** 1.3 (parent's 1.0 + 1.0b precursors closed 2026-05-11; 1.3 service/refs added 2026-05-12 per L2 cross-sub-drop coordination — see Notes N.4)
**Paths (expected):** `internal/service/nav/**` (new dir only)
**Packages (expected):** `internal/service/nav` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.4 row in parent DROP_1's Planner section (lines 130-137)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the `graph.nav` logic + nav-side DQL builder + nav-specific helpers from `internal/cli/mcp_logical_traversal.go` (669 LOC), `internal/cli/mcp_queries.go`, and `internal/cli/mcp_nav.go` (155 LOC) into a new `internal/service/nav/` package.

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.4 row (lines 130-137):

- **Logical traversal helpers** (`internal/cli/mcp_logical_traversal.go`): `logicalTraversalScope.navScopeFilter`, `logicalTraversalScope.nodeFullPayload` (cross-domain helpers that consume `scope.NavTraversalFilter` and `scope.TraversalFilter`).
- **Nav-side DQL builder** (`internal/cli/mcp_queries.go`): `buildGraphNavQuery` (calls `scope.NavTraversalFilter` + `scope.RootNodeFilter`).
- **Nav-specific helpers** (`internal/cli/mcp_nav.go`): `graphNavItem`, `graphNavDedupe`, `dedupeGraphNav`, `graphNavKey`, `graphNavPayload`, `decodeGraphNavPayload`.

**Cross-sub-drop dependency note**: `findReferencesTraversalFilter` (owned by sub-drop 1.3 service/refs) is called by `logicalTraversalScope.refsScopeFilter` in `mcp_logical_traversal.go`. This sub-drop (1.4) imports `internal/service/refs` for that filter — OR if sub-drop 1.3 places it in `scope/`, this imports `scope`. L2 sub-planner coordinates with 1.3's decision.

**Shared scope helpers** `stringField` / `boolField` (today in `mcp_nav.go`) are NOT re-copied; they come in via `internal/service/scope` (sub-drop 1.0). Traversal-filter assemblers (`scope.TraversalFilter`, `scope.NavTraversalFilter`) come from 1.0 too.

**External deps the new package will import**:
- `internal/service/scope` for traversal-filter assemblers + DQL primitives.
- `internal/service/normalize` for `NormalizeLimit`, `NormalizeNodeType` (used by `mcpServer.handleGraphNav`).
- `internal/service/refs` for `FindReferencesTraversalFilter` (cross-sub-drop coordination — verify final landing with 1.3 sub-planner).
- `core.ArtifactRef` and other types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.4 row for full enumeration.

## Planner

### Objective

Extract the `graph.nav` logical-traversal infrastructure from `internal/cli/mcp_logical_traversal.go` (669 LOC), `internal/cli/mcp_nav.go` (155 LOC), and `internal/cli/mcp_queries.go` (nav-specific `buildGraphNavQuery` only) into a new `internal/service/nav/` package. The package is purely additive — source files are NOT modified; their content is COPIED into the new package. Phase 2 sub-drop 1.8 deletes the originals. The `internal/service/nav` package will contain the complete logical-traversal infrastructure (`logicalTraversalScope` type + all methods) because the parent plan assigns the entire `mcp_logical_traversal.go` to this sub-drop.

### Walk Findings (N.7.j L2-walk-obligation)

**Seed symbols walked via direct file read (Hylla not used — files not yet in service/nav, ingest would be stale for new package).**

**mcp_nav.go symbols**:
- `graphNavItem` (lines 11-22): no internal deps beyond stdlib + `strings`/`fmt`/`encoding/json` ✓
- `graphNavDedupe` (lines 24-29): no deps ✓
- `dedupeGraphNav` (lines 32-96): calls `decodeGraphNavPayload` (same file), `graphNavKey` (same file), `stringField`/`boolField` (same file — MAPPED to `scope.StringField`/`scope.BoolField` in service/nav) ✓
- `graphNavKey` (lines 98-101): stdlib only ✓
- `graphNavPayload` (lines 103-106): stdlib only ✓
- `decodeGraphNavPayload` (lines 108-125): stdlib `encoding/json`/`fmt` only ✓
- `stringField` / `boolField` (lines 127-155): NOT extracted. Already exported as `scope.StringField` / `scope.BoolField` in `internal/service/scope/field.go`. `dedupeGraphNav` in service/nav calls these via `scope.StringField`/`scope.BoolField`.

**mcp_queries.go nav symbols**:
- `buildGraphNavQuery` (lines 634-659): calls `rootNodeFilter`/`navTraversalFilter` (both mapped to `scope.RootNodeFilter`/`scope.NavTraversalFilter`), calls `dqlQuote` (extracted to `service/nav/util.go`). No other internal deps. ✓
- `navTraversalFilter` (lines 354-368): NOT extracted. Already exported as `scope.NavTraversalFilter` in `internal/service/scope/traversal.go:94`. `buildGraphNavQuery` calls `scope.NavTraversalFilter`. ✓

**mcp_logical_traversal.go symbols (complete walk)**:
- `logicalTraversalNode` (lines 17-39): imports `internal/core` for zero deps; serialization only ✓
- `logicalTraversalEdgeRef` (lines 41-44): no deps ✓
- `logicalTraversalNodeFields` const (lines 46-68): no deps ✓
- `logicalTraversalScope` struct (lines 70-78): fields `storage ports.StoragePort`, `repoRef core.ArtifactRef` — imports `internal/ports` + `internal/core` ✓
- `loadRoot` (lines 80-94): calls `dqlQuote`, `queryLogicalTraversalNodes` (both in-package) ✓
- `refsScopeFilter` (lines 96-99): calls `findReferencesTraversalFilter` → **cross-sub-drop dep** (E1-class): lands as `refs.FindReferencesTraversalFilter` in `internal/service/refs` OR `scope.FindReferencesTraversalFilter` — TBD by sub-drop 1.3 planner. Builder for Droplet 1.4.5 must check where this symbol landed before importing. See Unknown N.4.
- `navScopeFilter` (lines 101-104): calls `navTraversalFilter` → mapped to `scope.NavTraversalFilter` ✓
- `findReferencesPayload` (lines 106-135): calls `loadRoot`, `refsScopeFilter`, `expandScopedEdge`, `marshalLogicalTraversalEnvelope`, `logicalNodesToMaps` — all in-package ✓
- `graphNavPayload` (lines 137-155): calls `loadRoot`, `expandNavNode`, `marshalLogicalTraversalEnvelope` — all in-package ✓
- `expandNavNode` (lines 157-193): calls `logicalNodeToMap`, `graphNavKey` (from `service/nav/types.go`), `cloneStringSet`, `expandScopedEdge` — all in-package ✓
- `nodeFullPayload` (lines 195-253): calls `loadRoot`, `loadNodeFullRootPayload`, `nodeFullRootNode`, `traversalFilter` → mapped to `scope.TraversalFilter`, `expandScopedEdge`, `logicalNodesToMaps` — all in-package ✓
- `expandScopedEdge` (lines 256-318): calls `queryLogicalNodesByScalarMatch`, `queryLegacyReverseEdge`, `queryLogicalNodesByIDs`, `mergeLogicalTraversalGroups` — all in-package; no external imports beyond stdlib + `internal/ports`/`internal/core` ✓
- `queryLegacyReverseEdge` (lines 320-337): calls `dqlQuote`, `dqlFirst`, `queryLogicalTraversalRefs` — all in-package ✓
- effectiveXXX receiver methods (lines 339-357): call `fallbackLogicalIDs`, `logicalTraversalEdgeIDs`, `firstNonEmptyLogicalTraversal`, `firstLogicalTraversalEdgeID` — all in-package ✓
- `queryLogicalNodesByIDs` (lines 359-382): calls `sanitizeLogicalIDs`, `joinFilterClauses` → mapped to `scope.JoinFilterClauses`, `buildLogicalIDFilter`, `queryLogicalTraversalNodes`, `dqlFirst` — all in-package ✓
- `queryLogicalNodesByScalarMatch` (lines 384-398): calls `dqlQuote`, `dqlFirst`, `joinFilterClauses` → mapped to `scope.JoinFilterClauses`, `queryLogicalTraversalNodes` — all in-package ✓
- `queryLogicalTraversalNodes` (lines 400-429): calls `storage.Query`, `dedupeLogicalTraversalNodes` — storage is a dep field ✓
- `queryLogicalTraversalRefs` (lines 431-468): calls `storage.Query`, `dedupeLogicalTraversalNodes` ✓
- `loadNodeFullRootPayload` (lines 470-487): calls `storage.Query`, `dqlQuote` ✓
- `nodeFullRootNode` (lines 489-504): no deps beyond stdlib ✓
- `logicalNodesToMaps` (lines 506-513): calls `logicalNodeToMap` ✓
- `logicalNodeToMap` (lines 515-530): stdlib only ✓
- `dedupeLogicalTraversalNodes` (lines 532-548): stdlib only ✓
- `mergeLogicalTraversalGroups` (lines 550-561): calls `dedupeLogicalTraversalNodes` ✓
- `marshalLogicalTraversalEnvelope` (lines 563-570): stdlib `encoding/json` only ✓
- `buildLogicalIDFilter` (lines 572-580): calls `sanitizeLogicalIDs`, `dqlQuote`, `fmt.Sprintf` ✓
- `sanitizeLogicalIDs` (lines 582-601): stdlib only ✓
- `fallbackLogicalIDs` (lines 603-609): calls `sanitizeLogicalIDs` ✓
- `logicalTraversalEdgeIDs` (lines 611-623): calls `sanitizeLogicalIDs` ✓
- `firstLogicalTraversalEdgeID` (lines 625-633): stdlib only ✓
- `firstNonEmptyLogicalTraversal` (lines 635-643): stdlib only ✓
- `dqlQuote` (lines 646-649): stdlib `strconv`/`strings` only; NOT in `service/scope` today → extracted to `service/nav/util.go` ✓
- `dqlFirst` (lines 651-657): stdlib `fmt` only; same → `service/nav/util.go` ✓
- `cloneStringSet` (lines 659-669): stdlib only ✓

**Symbols NOT extracted to service/nav** (resolved to existing service packages):
- `stringField`/`boolField` → `scope.StringField`/`scope.BoolField`
- `navTraversalFilter` → `scope.NavTraversalFilter`
- `traversalFilter` → `scope.TraversalFilter`
- `rootNodeFilter` → `scope.RootNodeFilter`
- `joinFilterClauses` → `scope.JoinFilterClauses`
- `findReferencesTraversalFilter` → `refs.FindReferencesTraversalFilter` OR `scope.FindReferencesTraversalFilter` (TBD by 1.3)
- `normalizeTraversalScope` → `scope.NormalizeTraversalScope`

### Decomposition Cut Rationale

**Cut B (per-symbol-cluster), 7 atomic droplets.** The 669+155+25 = ~850 LOC surface is too large for a single droplet (ceiling 200 LOC per the till-go template). Natural file-boundary clusters produce 7 non-overlapping droplets. All write to `internal/service/nav` → Go package compile-unit rule → full serial `blocked_by` chain.

No cascade recursion triggered. 7 droplets is within atomic-droplet capacity for a single planner spawn at this level.

### Droplet Rows

All droplets: `paths: ["internal/service/nav/<file>.go", "internal/service/nav/<file>_test.go"]`, `packages: ["internal/service/nav"]`, pure-additive (no source file modifications), verification: `mage checkPkg ./internal/service/nav`.

---

#### Droplet 1.4.1 — nav types + decode (new file, establishes package)

- **State:** todo
- **Paths:** `internal/service/nav/types.go`, `internal/service/nav/types_test.go`
- **Packages:** `internal/service/nav`
- **Blocked by:** sub-drop 1.0 (scope + normalize packages must exist), sub-drop 1.0b (if applicable)
- **Source:** `internal/cli/mcp_nav.go` lines 11-125
- **Acceptance criteria:**
  - `internal/service/nav` package compiles with `mage checkPkg ./internal/service/nav`.
  - `types.go` declares `GraphNavItem`, `GraphNavDedupe`, `GraphNavPayload` (exported); `GraphNavKey(item GraphNavItem) string`; `DecodeGraphNavPayload(raw []byte) (GraphNavPayload, error)`; `DedupeGraphNav(raw []byte, edge string) ([]GraphNavItem, GraphNavDedupe, error)`. Symbols are **new, not yet in tree** (package does not exist yet).
  - `DedupeGraphNav` calls `scope.StringField`/`scope.BoolField` (not private copies).
  - `TestDedupeGraphNav` in `types_test.go` passes: identical behavioral spec to `cli.TestDedupeGraphNav` in `mcp_nav_test.go` (`cli.TestDedupeGraphNav` at `internal/cli/mcp_nav_test.go:7`).
  - Coverage target ≥90% for the file; hard floor 70% per `mage check`.
  - No modification to `internal/cli/mcp_nav.go`.

---

#### Droplet 1.4.2 — nav DQL builder

- **State:** todo
- **Paths:** `internal/service/nav/dql.go`, `internal/service/nav/dql_test.go`
- **Packages:** `internal/service/nav`
- **Blocked by:** 1.4.1
- **Source:** `internal/cli/mcp_queries.go` lines 634-659 (`buildGraphNavQuery`)
- **Acceptance criteria:**
  - `dql.go` declares `BuildGraphNavQuery(edge string, inbound bool, repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int, depth int) string`. Symbol is **new, not yet in tree**.
  - `BuildGraphNavQuery` calls `scope.RootNodeFilter` and `scope.NavTraversalFilter` only. It embeds the `nodeID` via `fmt.Sprintf("... eq(id, %q) ...")` directly — no `dqlQuote` call in this function (`%q` does NOT call `strings.TrimSpace`; it is not identical to `dqlQuote`; do not conflate them).
  - `dql.go` also extracts `dqlQuote` and `dqlFirst` from `mcp_logical_traversal.go:646-657` into this file. These two helpers are needed by downstream droplets: `loadRoot` (1.4.5/`scope.go`, source `mcp_logical_traversal.go:84`), `queryLegacyReverseEdge` (1.4.5/`scope.go`, source `:323-336`), `loadNodeFullRootPayload` (1.4.7/`scope_payload.go`, source `:472-486`), `queryLogicalNodesByScalarMatch` (1.4.4/`query.go`, source `:393`), and `buildLogicalIDFilter` (1.4.3/`util.go`, source `:572-580`). Placing them in 1.4.2 ensures all downstream droplets can resolve them without circular deps.
  - Table-driven tests verify query output contains expected `@recurse`, `@filter`, `eq(id, ...)` clauses for inbound/outbound cases.
  - Coverage target ≥90% for the file; hard floor 70% per `mage check`.
  - No modification to `internal/cli/mcp_queries.go`.

---

#### Droplet 1.4.3 — logical traversal utilities (pure functions)

- **State:** todo
- **Paths:** `internal/service/nav/util.go`, `internal/service/nav/util_test.go`
- **Packages:** `internal/service/nav`
- **Blocked by:** 1.4.2
- **Source:** `internal/cli/mcp_logical_traversal.go` lines 532-643 + 659-669 (pure-function utilities)
- **Acceptance criteria:**
  - `util.go` exports: `DedupeLogicalTraversalNodes`, `MergeLogicalTraversalGroups`, `MarshalLogicalTraversalEnvelope`, `LogicalNodesToMaps`, `LogicalNodeToMap`. Symbols are **new, not yet in tree**.
  - `util.go` also contains (unexported — package-private helpers): `buildLogicalIDFilter`, `sanitizeLogicalIDs`, `fallbackLogicalIDs`, `logicalTraversalEdgeIDs`, `firstLogicalTraversalEdgeID`, `firstNonEmptyLogicalTraversal`, `cloneStringSet`. These remain lowercase since they are called only within `internal/service/nav`.
  - `DedupeLogicalTraversalNodes` deduplicate by `ArtifactRef+Branch+ID` key — verified by test with known input.
  - `MarshalLogicalTraversalEnvelope` wraps under `{"data": {"<key>": ...}}` — verified by test.
  - Coverage target ≥90% for the file; hard floor 70% per `mage check`.
  - **Note**: `dqlQuote` and `dqlFirst` moved to Droplet 1.4.2 (`dql.go`). `cloneStringSet` stays in `util.go` (this file) — called by `expandNavNode` (Droplet 1.4.6, same package).

---

#### Droplet 1.4.4 — logical traversal node type + query functions

- **State:** todo
- **Paths:** `internal/service/nav/query.go`, `internal/service/nav/query_test.go`
- **Packages:** `internal/service/nav`
- **Blocked by:** 1.4.3
- **Source:** `internal/cli/mcp_logical_traversal.go` lines 17-68 (types + const), lines 359-468 (query functions)
- **Acceptance criteria:**
  - `query.go` declares `LogicalTraversalNode` (exported struct, fields matching `logicalTraversalNode` at `mcp_logical_traversal.go:17-39`), `LogicalTraversalEdgeRef` (exported struct), `LogicalTraversalNodeFields` (exported const). Symbols are **new, not yet in tree**.
  - `query.go` declares `QueryLogicalNodesByIDs`, `QueryLogicalNodesByScalarMatch`, `QueryLogicalTraversalNodes`, `QueryLogicalTraversalRefs` (all exported). Symbols are **new, not yet in tree**.
  - `QueryLogicalTraversalNodes` sorts results by `ArtifactRef`, `Branch`, `ID` and deduplicates — verified by test with stub storage.
  - All four query functions use `ports.StoragePort` (no concrete Dgraph dep). Tests use a stub storage implementing `ports.StoragePort.Query`.
  - `QueryLogicalNodesByIDs` calls `scope.JoinFilterClauses` (not a local copy) — verified by import.
  - Coverage target ≥90% for the file; hard floor 70% per `mage check`.
  - No modification to `internal/cli/mcp_logical_traversal.go`.

---

#### Droplet 1.4.5 — logical traversal scope struct + loadRoot + effective* + scope filters

- **State:** todo
- **Paths:** `internal/service/nav/scope.go`, `internal/service/nav/scope_test.go`
- **Packages:** `internal/service/nav`
- **Blocked by:** 1.4.4. ALSO blocked by sub-drop 1.3 completing (N.4 resolved: `FindReferencesTraversalFilter` lands in `internal/service/refs` — 1.4.5 imports `refs.FindReferencesTraversalFilter`; see N.4).
- **Source:** `internal/cli/mcp_logical_traversal.go` lines 70-104 (struct + loadRoot + scope filters), lines 339-357 (effective* methods)
- **Acceptance criteria:**
  - `scope.go` declares `LogicalTraversalScope` (exported struct with fields `Storage ports.StoragePort`, `RepoRef core.ArtifactRef`, `SourceID string`, `Snapshot int64`, `Scope string`, `RootScope string`). Symbol is **new, not yet in tree**.
  - `LogicalTraversalScope.LoadRoot(ctx, nodeID string) (*LogicalTraversalNode, error)` — verified by test with stub storage returning known JSON.
  - `LogicalTraversalScope.NavScopeFilter() string` — calls `scope.NavTraversalFilter`; test verifies output matches expected DQL filter string.
  - `LogicalTraversalScope.RefsScopeFilter(edge string, inbound bool) string` — calls `refs.FindReferencesTraversalFilter` (per sub-drop 1.3 N.3 final decision; import `internal/service/refs`). No `scope.*` alternative.
  - `EffectiveContainsIDs`, `EffectiveDependsOnIDs`, `EffectiveDepsPackageIDs`, `EffectiveDefinesValueOfID` receiver methods on `LogicalTraversalNode` — exported; tested with table-driven tests.
  - `queryLegacyReverseEdge` unexported method on `LogicalTraversalScope` (lowercase — internal implementation detail of `expandScopedEdge`; source at `mcp_logical_traversal.go:320-337` is lowercase) — tested with stub storage.
  - Coverage target ≥90% for the file; hard floor 70% per `mage check`.

---

#### Droplet 1.4.6 — logical traversal expand methods (nav path)

- **State:** todo
- **Paths:** `internal/service/nav/scope_nav.go`, `internal/service/nav/scope_nav_test.go`
- **Packages:** `internal/service/nav`
- **Blocked by:** 1.4.5
- **Source:** `internal/cli/mcp_logical_traversal.go` lines 256-318 (`expandScopedEdge`), lines 157-193 (`expandNavNode`), lines 137-155 (`graphNavPayload`)
- **Acceptance criteria:**
  - `scope_nav.go` declares `(LogicalTraversalScope).ExpandScopedEdge(ctx, node LogicalTraversalNode, edge string, inbound bool, limit int, filter string) ([]LogicalTraversalNode, error)`. Symbol is **new, not yet in tree**.
  - `ExpandScopedEdge` handles all four cases: `code.contains`, `code.depends_on`, `code.depends_on_package`, `code.defines_value_of` (both inbound and outbound). Verified by table-driven tests with stub storage.
  - `(LogicalTraversalScope).ExpandNavNode(ctx, node LogicalTraversalNode, edge string, edgeField string, inbound bool, depth int, path map[string]struct{}) (map[string]any, error)`. Symbol is **new, not yet in tree**.
  - `ExpandNavNode` prevents path cycles via `GraphNavKey` and `cloneStringSet`. Loop-prevention verified by test.
  - `(LogicalTraversalScope).GraphNavPayload(ctx, nodeID string, edge string, inbound bool, limit int, depth int) ([]byte, error)`. Symbol is **new, not yet in tree**.
  - `GraphNavPayload` returns `{"data":{"nav":[]}}` envelope on missing root (verified by test with stub storage returning empty result).
  - Coverage target ≥90% for the file; hard floor 70% per `mage check`.

---

#### Droplet 1.4.7 — logical traversal payload methods (refs + node-full paths)

- **State:** todo
- **Paths:** `internal/service/nav/scope_payload.go`, `internal/service/nav/scope_payload_test.go`
- **Packages:** `internal/service/nav`
- **Blocked by:** 1.4.6
- **Source:** `internal/cli/mcp_logical_traversal.go` lines 106-135 (`findReferencesPayload`), lines 195-253 (`nodeFullPayload`), lines 470-504 (`loadNodeFullRootPayload` + `nodeFullRootNode`)
- **Acceptance criteria:**
  - `scope_payload.go` declares `(LogicalTraversalScope).FindReferencesPayload(ctx, nodeID string, edge string, inbound bool, limit int) ([]byte, error)`. Symbol is **new, not yet in tree**.
  - `FindReferencesPayload` returns `{"data":{"root":[]}}` envelope on missing root (verified by test).
  - `(LogicalTraversalScope).NodeFullPayload(ctx, nodeID string, limit int) ([]byte, error)`. Symbol is **new, not yet in tree**.
  - `NodeFullPayload` uses `scope.TraversalFilter` (not a private copy). Verified by import inspection.
  - `LoadNodeFullRootPayload(ctx, storage ports.StoragePort, nodeID string, rootFilter string) (map[string]any, error)` — unexported or exported package-level func. Symbol is **new, not yet in tree**.
  - `NodeFullRootNode(payload map[string]any) map[string]any` — package-level func. Symbol is **new, not yet in tree**.
  - Coverage target ≥90% for the file; hard floor 70% per `mage check`.
  - `mage checkPkg ./internal/service/nav` passes cleanly (all 7 droplets integrated).

---

### Droplet Summary Table

| Droplet | File | Source | LOC est. | Blocked by |
|---|---|---|---|---|
| 1.4.1 | `types.go` | `mcp_nav.go:11-125` | ~120+tests | 1.0, 1.0b |
| 1.4.2 | `dql.go` | `mcp_queries.go:634-659` + `mcp_logical_traversal.go:646-657` | ~40+tests | 1.4.1 |
| 1.4.3 | `util.go` | `mcp_logical_traversal.go:506-643, 659-669` (excl. 646-657 dqlQuote/dqlFirst → 1.4.2) | ~120+tests | 1.4.2 |
| 1.4.4 | `query.go` | `mcp_logical_traversal.go:17-68, 359-468` | ~130+tests | 1.4.3 |
| 1.4.5 | `scope.go` | `mcp_logical_traversal.go:70-104, 320-357` | ~100+tests | 1.4.4 + sub-drop 1.3 |
| 1.4.6 | `scope_nav.go` | `mcp_logical_traversal.go:137-318` | ~120+tests | 1.4.5 |
| 1.4.7 | `scope_payload.go` | `mcp_logical_traversal.go:106-135, 195-253, 470-504` | ~130+tests | 1.4.6 |

### Verification Target

`mage checkPkg ./internal/service/nav` — runs on each droplet's completion. Final drop-wide `mage check` at sub-drop closeout.

## Notes

### N.1 — Decomposition cut rationale

Cut B (per-symbol-cluster), 7 droplets. The 669+155+25 ≈ 850 LOC surface far exceeds the single-droplet ceiling (~200 LOC). Seven natural file-boundary clusters each stay within 80-130 LOC production code. Same-package serialization is mandatory (Go compile-unit rule for `internal/service/nav`).

### N.2 — Pure-additive invariant

All source files (`mcp_nav.go`, `mcp_logical_traversal.go`, `mcp_queries.go`) are **read-only** in Phase 1. Their content is COPIED into the new package with exported names and `scope.*` / `refs.*` call-site adaptations. Phase 2 sub-drop 1.8 handles the CLI-layer deletions and wires `mcpServer.handleGraphNav` (and related handlers) to call the new service package.

### N.3 — nodeFullPayload in service/nav

The entire `mcp_logical_traversal.go` is assigned to sub-drop 1.4 per parent PLAN.md. This includes `nodeFullPayload` (lines 195-253) which is semantically a node.full concern. The pure-additive Phase 1 contract means this method lives in `service/nav` now; Phase 2 or a future refactor can move it to `service/node` when the CLI is rewired. Sub-drop 1.5 handles the raw-query `buildNodeFullQuery` path independently.

### N.4 — Cross-sub-drop dep: FindReferencesTraversalFilter (RESOLVED 2026-05-12)

`logicalTraversalScope.refsScopeFilter` (Droplet 1.4.5) calls `findReferencesTraversalFilter`. Sub-drop 1.3 PLAN.md N.3 resolved the landing:

**`FindReferencesTraversalFilter` lands in `internal/service/refs` as `refs.FindReferencesTraversalFilter`.** Rationale (from 1.3 N.3): the function encodes refs-specific policy (special-casing `code.depends_on_package` inbound edge) and is NOT a generic traversal primitive; placing it in `internal/service/scope` would break cohesion.

Droplet 1.4.5 imports `internal/service/refs` and calls `refs.FindReferencesTraversalFilter` from `LogicalTraversalScope.RefsScopeFilter`. No circular dependency: `internal/service/refs` does not import `internal/service/nav`.

Sub-drop 1.4 is blocked by sub-drop 1.3 at the parent PLAN level (see header `Blocked by:` line and parent DROP_1 PLAN.md line 137). Droplet 1.4.5 must not begin until 1.3 is `done` and `internal/service/refs` compiles.

### N.5 — dqlQuote / dqlFirst placement

`dqlQuote` (lines 646-649) and `dqlFirst` (lines 651-657) in `mcp_logical_traversal.go` are small DQL-escaping helpers not present in `service/scope`. They are used by: `buildLogicalIDFilter`, `loadNodeFullRootPayload`, `queryLegacyReverseEdge`, `queryLogicalNodesByIDs`, `queryLogicalNodesByScalarMatch`. All callers land in `service/nav`. Decision: extract both to Droplet 1.4.2 (`dql.go`) alongside `BuildGraphNavQuery`. `cloneStringSet` goes to Droplet 1.4.3 (`util.go`) since it's a general utility called from `expandNavNode`.

### N.6 — _BLOCKERS.toml

`_BLOCKERS.toml` is required (≥2 immediate children). Content:

```toml
# _BLOCKERS.toml — workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.4_SERVICE_NAV/
# Immediate-children sibling blocker ledger.
# Mirrors inline `Blocked by:` bullets in PLAN.md; PLAN.md is truth.

[[blockers]]
node = "1.4.2"
blocked_by = ["1.4.1"]
reason = "same package internal/service/nav; 1.4.1 establishes the package"

[[blockers]]
node = "1.4.3"
blocked_by = ["1.4.2"]
reason = "same package; util.go uses dqlQuote/dqlFirst from dql.go; cloneStringSet serves expandNavNode in later droplets"

[[blockers]]
node = "1.4.4"
blocked_by = ["1.4.3"]
reason = "same package; query.go uses DedupeLogicalTraversalNodes (called by queryLogicalTraversalNodes + queryLogicalTraversalRefs), sanitizeLogicalIDs, and buildLogicalIDFilter (called by queryLogicalNodesByIDs) from util.go"

[[blockers]]
node = "1.4.5"
blocked_by = ["1.4.4"]
reason = "same package; scope.go uses LogicalTraversalNode type and QueryLogicalTraversalNodes from query.go; ALSO blocked by sub-drop 1.3 completing (N.4 resolved — 1.4.5 imports refs.FindReferencesTraversalFilter)"

[[blockers]]
node = "1.4.6"
blocked_by = ["1.4.5"]
reason = "same package; scope_nav.go calls ExpandScopedEdge + QueryLegacyReverseEdge on LogicalTraversalScope from scope.go"

[[blockers]]
node = "1.4.7"
blocked_by = ["1.4.6"]
reason = "same package; scope_payload.go calls FindReferencesPayload chain which uses ExpandScopedEdge from scope_nav.go"
```

## Hylla Feedback

### Round 1 (carried forward from PLAN_QA_FALSIFICATION.md)

- **Friction (not a miss):** `detail_mode=normal` returns `external_docs` and full `dependency_relations_*` JSON-string blobs — ~6–8 KB of noise per node for the planning-walk pattern. Rebuild-MCP ask: `detail_mode=concise` returning only `code.depends_on`, `callers`, `content`, `docstring`, `file_path`, `tail_symbol`.

### Round 2 (planner R2 revision pass)

N/A — all R2 fixes were applied via direct source `Read` of Go files (`mcp_queries.go:634-659`, `mcp_logical_traversal.go:80-99`, `mcp_logical_traversal.go:320-337`) and markdown `Read` of the 1.3 PLAN.md. No Hylla queries were needed for the spec-text corrections. This round touched no committed Go symbols requiring Hylla cross-check — the planner was correcting spec-text drift, not discovering new symbols.
