# DROP_1.5 — service/node typed node-full extraction

**State:** planning
**Blocked by:** — (parent's 1.0 + 1.0b precursors closed 2026-05-11)
**Paths (expected):** `internal/service/node/**` (new dir only)
**Packages (expected):** `internal/service/node` (new)
**PLAN.md ref:** `../PLAN.md` → Sub-drop 1.5 row in parent DROP_1's Planner section (lines 139-146)
**Workflow:** `../../WORKFLOW.md`
**Cascade concept:** `../../../AGENT_CASCADE_DESIGN.md`
**Sketch:** `../SKETCH.md`
**Parent QA history (durable):** `../PLAN_QA_PROOF*.md`, `../PLAN_QA_FALSIFICATION*.md`, `../SKETCH_QA_*.md`
**Started:** 2026-05-11
**Closed:** —

## Scope

Phase 1b typed-service extraction. Pure-additive extraction of the `node.full` handler logic + supporting DQL builder `buildNodeFullQuery` from `internal/cli/mcp_queries.go` into a new `internal/service/node/` package.

Seed symbol surface per parent DROP_1 PLAN.md Sub-drop 1.5 row (lines 139-146):

- **DQL builder** (`internal/cli/mcp_queries.go`): `buildNodeFullQuery` (calls `scope.RootNodeFilter` + `scope.TraversalFilter` + `scope.RepoRefValue`).
- **Node-full handler logic** in `internal/cli/mcp_queries.go` or `mcp_tools.go` that backs the `node.full` MCP tool call (`mcpServer.handleNodeFull` + related decoders).
- **Detail-mode constants/normalizers** (per round-4 walk evidence in parent N.5 + sub-drop 1.1 escalation): `normalizeNodeFullDetailMode` + `nodeFullDetailModeNormal` / `nodeFullDetailModeRaw` constants are explicitly named as 1.5 scope by sub-drop 1.1's escalation note. L2 sub-planner verifies via Hylla.

**External deps the new package will import**:
- `internal/service/scope` for scope parsers + traversal-scope constants + `NormalizeTraversalScope` + DQL filter primitives + `TraversalFilter` (the traversal-filter assembler that `buildNodeFullQuery` reaches).
- `internal/service/normalize` for `NormalizeLimit` + `NormalizeNodeType` (used by `mcpServer.handleNodeFull`).
- `core.ArtifactRef` and other types from `internal/core`.

See parent DROP_1 PLAN.md Sub-drop 1.5 row for full enumeration.

## Planner

### Specify

**Objective**

Create a new `internal/service/node/` package by pure-additive extraction of all symbols exclusively owned by the `node.full` handler path from `internal/cli/mcp_queries.go` and `internal/cli/mcp_tools.go`. The package exports: `DetailModeNormal`, `DetailModeRaw`, `NormalizeDetailMode`, `BuildNodeFullQuery`, and `RedactResponse` — five symbols total. No `Request` struct in this sub-drop (deferred to Phase 2; see N.X note below). Nothing in `internal/cli/` is modified. Phase 2 (sub-drop 1.8/1.10) will delete the originals and rewire the call site.

**AcceptanceCriteria**

- `internal/service/node/node.go` exists and compiles; exports exactly 5 symbols: `DetailModeNormal`, `DetailModeRaw`, `NormalizeDetailMode`, `BuildNodeFullQuery`, `RedactResponse`. No `Request` struct.
- `BuildNodeFullQuery` signature matches extracted original (`internal/cli/mcp_queries.go:661-684`): `func BuildNodeFullQuery(repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int) string`.
- `RedactResponse` signature (adapted from `internal/cli/mcp_tools.go:1411-1447`): `func RedactResponse(raw []byte, metadata core.ArtifactMetadata) ([]byte, error)`.
- `NormalizeDetailMode(value string) string` (adapted from `internal/cli/mcp_queries.go:191-199`) returns `"raw"` iff trimmed input == `"raw"`, else `"normal"`.
- `mage checkPkg ./internal/service/node` passes green with ≥90% coverage on the new package.
- `mage check` passes green (no regressions across repo).

**ValidationPlan**

- Builder runs `mage checkPkg ./internal/service/node` after creating the file.
- Builder runs `mage check` for full-repo gate at handoff.
- Build-QA proof verifies file existence, exported symbols, and test coverage from the mage output.
- Build-QA falsification attacks: missing test cases for `NormalizeDetailMode` edge inputs, `RedactResponse` non-summary-available path, empty-raw fast-path, JSON error paths.

**RiskNotes**

- `buildNodeFullQuery` has no live handler caller (only 2 tests); extraction must carry the tests faithfully so existing coverage doesn't drop. Mark as copied from `mcp_queries.go:662`.
- `annotateEmbeddingField` and `embeddingDimensions` are internal helpers with no callers outside the `redactNodeFullResponse` → `annotateEmbeddingField` → `embeddingDimensions` chain; absorbing all three keeps the package self-contained.
- The `nodeFullArgs` struct is NOT exported into `service/node` — it is the MCP-layer deserialization type that stays in `internal/cli/mcp_types.go`. No `Request` struct is introduced in this sub-drop (deferred; see N.X note).
- `logicalTraversalScope.nodeFullPayload` (owned by sub-drop 1.4/`service/nav`) is NOT in scope here. `service/node` does not import `service/nav`. The caller (`handleNodeFull`) orchestrates: calls `service/nav.NodeFullPayload` for raw bytes, then `service/node.RedactResponse` for decoration. No `blocked_by: 1.4` needed.
- `normalizeLimit`, `normalizeTraversalScope`, `traversalScopeArtifact`, `parseScopedRepoRef` — all terminate into already-extracted packages (`service/normalize`, `service/scope`). Do not re-copy them.

**ContextBlocks**

- constraint (high): Pure-additive. `internal/cli/mcp_queries.go`, `internal/cli/mcp_tools.go`, `internal/cli/mcp_types.go`, `internal/cli/mcp_logical_traversal.go` are READ-ONLY references. Do not modify any `internal/cli/` file.
- constraint (high): `service/node` must NOT import `internal/service/nav`. Call-site orchestration is Phase 2 work.
- reference (normal): `buildNodeFullQuery` source at `internal/cli/mcp_queries.go:662`; existing tests at `internal/cli/mcp_queries_test.go` (`TestBuildNodeFullQuery_IncludesDefinesValueOf`, `TestBuildNodeFullQuery_SourceTraversalScope`) — copy and adapt as `internal/service/node/node_test.go`.
- reference (normal): `normalizeNodeFullDetailMode` source at `internal/cli/mcp_queries.go` (func body confirmed via Hylla); constants at `mcp_queries.go:33-34`.
- reference (normal): `redactNodeFullResponse` source at `internal/cli/mcp_tools.go`; `annotateEmbeddingField` + `embeddingDimensions` immediately follow in same file.
- reference (normal): `nodeFullArgs` at `internal/cli/mcp_types.go:133-143` — read-only field-shape reference for understanding the MCP wire structure. `nodeFullArgs` stays in `cli`; no `Request` struct in `service/node`. Phase 2 (sub-drop 1.8/1.10) will design the service-layer request carrier at rewire time when consumer call sites are concrete.
- decision (normal): Export `DetailModeNormal = "normal"` and `DetailModeRaw = "raw"` as package-level constants — callers should not hard-code string values.
- decision (normal): `annotateEmbeddingField` and `embeddingDimensions` are unexported helpers inside `node.go`; they are an implementation detail of `RedactResponse`.
- warning (high): Do not reproduce `normalizeLimit`, `parseScopedRepoRef`, or `normalizeTraversalScope` — those already live in `service/normalize` and `service/scope`. Importing those packages is correct.
- note (low): `service/node` imports: `internal/core` (for `ArtifactRef`, `ArtifactMetadata`, `EmbeddingModeContentDocstring`, `EmbeddingModeSummaryContentDocstring`), `internal/service/scope` (for `RootNodeFilter`, `TraversalFilter`, `RepoRefValue`), stdlib `encoding/json`, `fmt`, `strings`. No other project-local imports.

**KindPayload**

```
{
  "changes": [
    {
      "file": "internal/service/node/node.go",
      "symbol": "DetailModeNormal",
      "action": "add",
      "shape_hint": "const DetailModeNormal = \"normal\""
    },
    {
      "file": "internal/service/node/node.go",
      "symbol": "DetailModeRaw",
      "action": "add",
      "shape_hint": "const DetailModeRaw = \"raw\""
    },
    {
      "file": "internal/service/node/node.go",
      "symbol": "NormalizeDetailMode",
      "action": "add",
      "shape_hint": "func NormalizeDetailMode(value string) string — trims + maps to DetailModeRaw | DetailModeNormal"
    },
    {
      "file": "internal/service/node/node.go",
      "symbol": "BuildNodeFullQuery",
      "action": "add",
      "shape_hint": "func BuildNodeFullQuery(repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int) string — calls scope.RootNodeFilter, scope.TraversalFilter, scope.RepoRefValue"
    },
    {
      "file": "internal/service/node/node.go",
      "symbol": "RedactResponse",
      "action": "add",
      "shape_hint": "func RedactResponse(raw []byte, metadata core.ArtifactMetadata) ([]byte, error) — calls annotateEmbeddingField (unexported)"
    },
    {
      "file": "internal/service/node/node.go",
      "symbol": "annotateEmbeddingField",
      "action": "add",
      "shape_hint": "func annotateEmbeddingField(fields map[string]any, field string, allowed bool) — unexported, calls embeddingDimensions"
    },
    {
      "file": "internal/service/node/node.go",
      "symbol": "embeddingDimensions",
      "action": "add",
      "shape_hint": "func embeddingDimensions(value any) int — unexported, type-switch on []any/[]float32/[]float64"
    },
    {
      "file": "internal/service/node/node_test.go",
      "symbol": "TestBuildNodeFullQuery_IncludesDefinesValueOf",
      "action": "add",
      "shape_hint": "table-driven; adapted from internal/cli/mcp_queries_test.go — new, not yet in tree"
    },
    {
      "file": "internal/service/node/node_test.go",
      "symbol": "TestBuildNodeFullQuery_SourceTraversalScope",
      "action": "add",
      "shape_hint": "table-driven; adapted from internal/cli/mcp_queries_test.go — new, not yet in tree"
    },
    {
      "file": "internal/service/node/node_test.go",
      "symbol": "TestNormalizeDetailMode",
      "action": "add",
      "shape_hint": "table-driven: empty string → normal, \"raw\" → raw, whitespace-padded \"raw\" → raw, unknown → normal — new, not yet in tree"
    },
    {
      "file": "internal/service/node/node_test.go",
      "symbol": "TestRedactResponse",
      "action": "add",
      "shape_hint": "table-driven: empty raw passthrough, summary-unavailable deletions, embedding annotation, JSON error cases — new, not yet in tree"
    }
  ]
}
```

**CompletionContract**

- StartCriteria: `internal/service/scope` (1.0) and `internal/service/normalize` (1.0b) are in `done` state; `internal/service/node/` directory does not yet exist.
- CompletionCriteria: `internal/service/node/node.go` + `internal/service/node/node_test.go` exist; `mage checkPkg ./internal/service/node` green; `mage check` green; no `internal/cli/` files modified.
- CompletionChecklist:
  - [ ] All seven production symbols in KindPayload `node.go` changes are present and exported/unexported as specified (`DetailModeNormal`, `DetailModeRaw`, `NormalizeDetailMode`, `BuildNodeFullQuery`, `RedactResponse`, `annotateEmbeddingField`, `embeddingDimensions`). No `Request` struct.
  - [ ] Four test funcs in KindPayload `node_test.go` changes are present and all cases pass.
  - [ ] `mage checkPkg ./internal/service/node` reports ≥90% coverage.
  - [ ] `mage check` passes with no new errors or warnings.
  - [ ] No `internal/cli/` file is modified (pure-additive verified by `git diff --name-only`).

### Droplets

#### Droplet 1.5.1 — Create `internal/service/node` package (ATOMIC)

- **State:** todo
- **Irreducible:** true
- **Paths:** `internal/service/node/node.go`, `internal/service/node/node_test.go`
- **Packages:** `internal/service/node`
- **Blocked by:** (none — `service/scope` and `service/normalize` are already done; no dep on `service/nav`)
- **Description:**

  Create the `internal/service/node/` directory and two files.

  **`internal/service/node/node.go`** — package `node`, imports `internal/core`, `internal/service/scope`, `encoding/json`, `fmt`, `strings`. Symbols (all new, not yet in tree):

  1. `const DetailModeNormal = "normal"` / `const DetailModeRaw = "raw"` — exported string constants (copied from `internal/cli/mcp_queries.go:33-34`).
  2. `func NormalizeDetailMode(value string) string` — trims space, returns `DetailModeRaw` iff trimmed == `"raw"`, else `DetailModeNormal`. Adapted from `internal/cli/mcp_queries.go:191-199` `normalizeNodeFullDetailMode` func (content confirmed via Hylla: `case nodeFullDetailModeRaw: return nodeFullDetailModeRaw; default: return nodeFullDetailModeNormal`).
  3. `func BuildNodeFullQuery(repoRef core.ArtifactRef, sourceID string, snapshot int64, scope string, nodeID string, limit int) string` — calls `scope.RootNodeFilter`, `scope.TraversalFilter`, `scope.RepoRefValue`. Adapted from `internal/cli/mcp_queries.go:661-684` (content confirmed via Hylla). NOTE: use the `service/scope` exported names, not the old `internal/cli` private names.
  4. `func RedactResponse(raw []byte, metadata core.ArtifactMetadata) ([]byte, error)` — adapted from `internal/cli/mcp_tools.go:1411-1447` `redactNodeFullResponse` (content confirmed via Hylla). Uses `core.EmbeddingModeSummaryContentDocstring` and `core.EmbeddingModeContentDocstring`.
  5. `func annotateEmbeddingField(fields map[string]any, field string, allowed bool)` — unexported. Adapted from `internal/cli/mcp_tools.go:1449-1470` `annotateEmbeddingField` (content confirmed via Hylla).
  6. `func embeddingDimensions(value any) int` — unexported. Adapted from `internal/cli/mcp_tools.go:1472-1484` `embeddingDimensions` (content confirmed via Hylla: type-switch on `[]any`, `[]float32`, `[]float64`).

  **`internal/service/node/node_test.go`** — package `node_test`, table-driven tests (all new, not yet in tree):

  1. `TestBuildNodeFullQuery_IncludesDefinesValueOf` — adapted from `internal/cli/mcp_queries_test.go` (existing test `TestBuildNodeFullQuery_IncludesDefinesValueOf`, file confirmed via Hylla callers list).
  2. `TestBuildNodeFullQuery_SourceTraversalScope` — adapted from `internal/cli/mcp_queries_test.go` (existing test `TestBuildNodeFullQuery_SourceTraversalScope`, file confirmed via Hylla callers list).
  3. `TestNormalizeDetailMode` — table-driven with `t.Run` subnames: `EmptyString_ReturnsNormal`, `RawLower_ReturnsRaw`, `RawPaddedWhitespace_ReturnsRaw`, `RawMixedCase_ReturnsNormal` (case-sensitive), `UnknownInput_ReturnsNormal`.
  4. `TestRedactResponse` — table-driven with `t.Run` subnames: `EmptyRawPassthrough`, `SummaryUnavailable_DeletesFields`, `EmbeddingMode_SummaryContentDocstring_AnnotatesAll`, `EmbeddingMode_Unknown_HidesEmbeddings`, `MalformedJSON_ReturnsError`.

  **Verification:** `mage checkPkg ./internal/service/node` (must pass ≥90% coverage). Then `mage check`.

## Notes

**Decomposition cut**: single droplet (1.5.1). All absorb-targets are in `mcp_queries.go` or `mcp_tools.go` with sole-use to the `handleNodeFull` path. No shared callers with other handler paths (verified via Hylla callers lists). Estimated production LOC: ~80-100. Well within 200 LOC soft ceiling.

**`blocked_by` rationale**: no `blocked_by` among droplets (there is only one). No cross-sub-drop `blocked_by` either: `service/node` does not import `service/nav`. The `logicalTraversalScope.nodeFullPayload` call (1.4 scope) is orchestrated at the CLI call site, not inside this package.

**`_BLOCKERS.toml`**: not created — only one droplet.

**Pure-additive invariant**: no `internal/cli/` file is modified in this sub-drop. All source files (`mcp_queries.go`, `mcp_tools.go`, `mcp_types.go`, `mcp_logical_traversal.go`) are read-only references for adaptation.

**N.7.j walk findings**:

| Symbol | Source file | Classification | Notes |
|---|---|---|---|
| `buildNodeFullQuery` | `mcp_queries.go:662` | ABSORB | No live handler callers; tests only |
| `nodeFullDetailModeNormal` | `mcp_queries.go:33` | ABSORB | Used solely by normalizer |
| `nodeFullDetailModeRaw` | `mcp_queries.go:34` | ABSORB | Used solely by normalizer + handleNodeFull |
| `normalizeNodeFullDetailMode` | `mcp_queries.go` | ABSORB | Sole caller: handleNodeFull |
| `redactNodeFullResponse` | `mcp_tools.go` | ABSORB | Sole caller: handleNodeFull |
| `annotateEmbeddingField` | `mcp_tools.go` | ABSORB | Sole caller: redactNodeFullResponse |
| `embeddingDimensions` | `mcp_tools.go` | ABSORB | Sole caller: annotateEmbeddingField |
| `nodeFullArgs` | `mcp_types.go:133-143` | READ-ONLY ref | MCP deser type stays in cli; no `Request` in service/node (deferred to Phase 2 per N.X note) |
| `logicalTraversalScope.nodeFullPayload` | `mcp_logical_traversal.go` | E2 — 1.4 owns | service/node does NOT import service/nav; caller orchestrates |
| `loadNodeFullRootPayload` | `mcp_logical_traversal.go` | E2 — 1.4 owns | Called by nodeFullPayload; also NOT in 1.5 scope |
| `normalizeLimit` | `mcp_queries.go` | TERMINATE | → service/normalize (1.0b) |
| `normalizeTraversalScope` | `mcp_tools.go` | TERMINATE | → service/scope (1.0) |
| `traversalScopeArtifact` | `mcp_tools.go` | TERMINATE | → service/scope (1.0) |
| `parseScopedRepoRef` | `mcp_tools.go` | TERMINATE | → service/scope (1.0) |
| `rootNodeFilter` | `mcp_queries.go` | TERMINATE | → scope.RootNodeFilter (1.0) |
| `traversalFilter` | `mcp_queries.go` | TERMINATE | → scope.TraversalFilter (1.0) |
| `repoRefValue` | `mcp_queries.go` | TERMINATE | → scope.RepoRefValue (1.0) |
| `graphRegistry.selectGraph` / `graphTarget.*` | `mcp_graphs.go` | TERMINATE | MCP host infra; stays in cli |
| `activeSnapshotForMetadata` | `mcp_tools.go` | TERMINATE | MCP host infra; stays in cli |
| `toolError` / `toolResult` | `mcp_tools.go` | TERMINATE | MCP host infra; stays in cli |

**Cross-sub-drop residuals (E2)**:
- `logicalTraversalScope.nodeFullPayload` and its sub-tree (`loadNodeFullRootPayload`, `logicalNodesToMaps`, `marshalLogicalTraversalEnvelope`, `nodeFullRootNode`, `logicalTraversalScope.expandScopedEdge`, `logicalTraversalScope.loadRoot`) are sub-drop 1.4 scope. No escalation to parent needed — the cut is clean at the service boundary: `service/node` receives already-fetched bytes from the caller.

### N.X — `Request` struct deferred to Phase 2 (dev decision 2026-05-12 per R1 falsification C1+C2)

R1 plan proposed an exported `Request` struct mirroring a service-layer input shape. R1 falsification flagged:

(a) Field-set was internally inconsistent with the live `nodeFullArgs` wire shape (`internal/cli/mcp_types.go:133-143`): the proposed struct included `SourceID` (which is metadata-derived inside `handleNodeFull`, not a wire field) and omitted `Branch` and `GraphRef` (which are on the wire and consumed before reaching service functions).

(b) `Request` was YAGNI in this sub-drop — zero call-site consumers; the three exported functions (`BuildNodeFullQuery`, `RedactResponse`, `NormalizeDetailMode`) are all positional and none takes a `Request`.

Dev decision: drop `Request` entirely. This sub-drop ships the five positional exports + two unexported helpers — the smallest concrete design that the test surface can verify. Phase 2 (sub-drop 1.8/1.10) will design the service-layer request carrier at the rewire-site when the exact consumer call shape is known. Aligns with CLAUDE.md "smallest concrete design — no abstraction for hypothetical future variation."
