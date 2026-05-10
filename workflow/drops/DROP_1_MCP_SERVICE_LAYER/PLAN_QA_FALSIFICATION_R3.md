# Drop 1 — PLAN-QA Falsification — Round 3

**Verdict:** fail
**Reviewed plan:** PLAN.md (post-qa-round-2 revision, 2026-05-09)
**Round-1 reference:** PLAN_QA_FALSIFICATION.md (FAIL — 4 unmitigated: A1, A2, A3, A14)
**Round-2 reference:** PLAN_QA_FALSIFICATION_R2.md (FAIL — 4 unmitigated: B1, B2, B3, B4 + minor B9)

Round 3 was the cycle-break test. The planner adopted the call-graph walk methodology (N.9) and surfaced four new findings (C1-C4). I performed an INDEPENDENT call-graph walk against the same Hylla snapshot to verify the walk was complete. **The walk was NOT complete.** Round 3 surfaces three new BLOCKER / MAJOR findings (D1, D2, D3) — all of the same family round-1 A1, A2 and round-2 B1, B2, B3, B4 surfaced. The planner generalized the methodology in N.9 but did not apply it exhaustively: the walk inspected helpers / types / constants the L1 plan ALREADY NAMED, not the closed dependency closure rooted at the constants 1.0 ports.

**Cycle-break verdict: round 4 needed.** The methodological directive worked AT WHAT IT WAS POINTED AT (parseArtifactRef found, history.go found, resolveUpdateArtifactRef found). It missed THREE additional propagation orphans (`normalizeTraversalScope`, `traversalFilter` family, normalization-helper family used by tui_adapter.go's SearchGraph) because the walk was rooted at named symbols rather than at every symbol that touches the constants/scope-helpers being moved. The failure is methodological-residual, not procedural-noise.

## Independent call-graph walk audit

Walked via `hylla_node_full` against `github.com/evanmschultz/hylla@main` snapshot 3 (latest commit `497048e3`).

| Symbol | code.depends_on (live) | callers (live, non-test) | All enumerated in PLAN.md? |
|---|---|---|---|
| `parseScopedRepoRef` | `parseOptionalRepoRef`, `core.ArtifactRef` | 11 mcpServer handlers (`mcp_tools.go`) + `tuiService.SearchGraph` (`tui_adapter.go`) + `resolveOptionalHistoryArtifactRef` (`history.go`) — **13 total** | **Yes** (PLAN.md 1.8 enumerates all 13 explicitly post-C2) ✓ |
| `parseOptionalRepoRef` | `parseArtifactRef`, `core.ArtifactRef` | `parseScopedRepoRef` only | Yes ✓ |
| `parseArtifactRef` | `core.ArtifactRef` (leaf) | `parseOptionalRepoRef` (transitive) + `resolveUpdateArtifactRef` (`update.go`) + 1 test | **Yes** (PLAN.md 1.10 enumerates `resolveUpdateArtifactRef` rewire post-C1) ✓ |
| `stringField` | leaf | `dedupeGraphNav` (`mcp_nav.go`), `referenceItemFromNode` (`mcp_refs.go`) | Yes (1.0 ports; 1.3/1.4 import) ✓ |
| `boolField` | leaf | `dedupeGraphNav` (`mcp_nav.go`) | Yes ✓ |
| `defaultReferenceTraversalScope` | `traversalScopeArtifact`, `traversalScopeGlobal` | `mcpServer.handleFindReferences` only | Yes (1.3 ports) ✓ |
| `resolveUpdateArtifactRef` | `parseArtifactRef`, `resolveArtifactBranch`, `core.ArtifactRef`, `ports.Logger`, `ports.StoragePort` | 7 production callers (`planArtifactUpdates`, `runHistoryArtifact`, `runUpdatePolicySet`, `runUpdatePolicyShow`, `resolveOptionalHistoryArtifactRef`, `tuiService.SetUpdatePolicy`, `tuiService.runUpdateArtifacts`) + 1 test | **Partial.** PLAN.md N.9 line 234 says "5 non-test, 1 test" — actual is **7 non-test**. Counts wrong but downstream impact zero (function stays in `update.go`; only its `parseArtifactRef` call is rewired). Logged as **D4 minor**. |
| `ingestArgs` | leaf (struct) | `externalInspectTitleFromMCPArgs` (`inspect_runtime_sync.go`) + 3 in `mcp_ingest.go` (`handleIngest`, `runIngest`, `runIngestCore`) — **4 production** + 13 test | Yes (matches PLAN.md N.9; transport-layer adapter decision recorded in 1.8) ✓ |
| `inspectOptions` | `dgraphStartOptions` (in `internal/cli/dgraph_start.go`) | 11 production callers + 14 test (incl. `Runner.executeArtifactUpdatePlan`, `Runner.runInspectEnrichment`, `inspectOptionsFromPlan` in `tui_adapter.go`, `parseInspectArgs`, `mcpServer.runFullEnrichment` in `mcp_ingest.go`, `externalInspectTitleFromMCPArgs`, `externalInspectTitleFromOptions`, `runInspectWithOptionsForUpdate`) | **No.** PLAN.md 1.7 line 110 lists `inspect.go` / `update.go` as read-only, but does NOT enumerate `dgraph_start.go`. **`inspectOptions` embeds `dgraphStartOptions`** so the L2 sub-planner cannot read the struct's full shape without `dgraph_start.go`. **D2 finding.** |
| `updateOptions` | leaf | 5 production methods on `Runner` + `parseUpdateArgs` + `externalUpdateTitle` (`inspect_runtime_sync.go`) + `tuiService.runUpdateArtifacts` | Read-only ref enumerated; no D-finding here. ✓ |
| `externalInspectTitleFromMCPArgs` | `externalInspectTitleFromOptions`, `ingestArgs`, `inspectOptions` | 1 caller: `mcpServer.runIngest` (`mcp_ingest.go`) | Yes (signature retained per C3) ✓ |
| `traversalScopeSource` | leaf (const, value `"source"`) | **8 callers** (5 production: `inboundPackageTraversalFilter`, `mcpServer.registerTools`, `navTraversalFilter`, `normalizeTraversalScope`, `traversalFilter`; plus 3 test). Note: `defaultReferenceTraversalScope` is NOT a caller of `traversalScopeSource`. | **No.** PLAN.md C4 hedges 1.0 "ports it conditionally — port if it exists AND any reachable code references it." It DOES exist. **5 production functions reference it** (none of which 1.0 ports today). The conditional escape hatch fires "yes, port it" but PLAN.md doesn't mark it as a hard requirement. **Subset of D1.** |
| `traversalScopeArtifact` | leaf (const, `"artifact"`) | **9 callers** (6 production: `defaultReferenceTraversalScope`, `inboundPackageTraversalFilter`, `mcpServer.registerTools`, `navTraversalFilter`, `normalizeTraversalScope`, `traversalFilter`; + 3 test) | Partial — 1.0 ports the constant per R2.2, but the L1 plan says only `defaultReferenceTraversalScope` reaches it. **5 additional production callers exist that PLAN.md does NOT enumerate.** Subset of D1. |
| `traversalScopeGlobal` | leaf (const, `"global"`) | **8 callers** (6 production: `defaultReferenceTraversalScope`, `inboundPackageTraversalFilter`, `mcpServer.registerTools`, `navTraversalFilter`, `normalizeTraversalScope`, `traversalFilter`; + 2 test) | Same as above — subset of D1. |
| `normalizeTraversalScope` | reads ALL THREE `traversalScope*` constants + stdlib | 6 production callers (`inboundPackageTraversalFilter`, `mcpServer.handleFindReferences`, `mcpServer.handleGraphNav`, `mcpServer.handleNodeFull`, `navTraversalFilter`, `traversalFilter`) + 1 test | **No.** PLAN.md does NOT enumerate this function in 1.0's port list, in 1.3's helpers list, in 1.4's helpers list, or anywhere else. It lives in `mcp_tools.go`. The constants 1.0 ports become orphaned at this caller unless `normalizeTraversalScope` is also ported. **D1 finding.** |
| `traversalFilter` | reads ALL THREE constants, calls `normalizeTraversalScope`, `joinFilterClauses`, `repoBranchFilter`, `rootNodeFilter`, `snapshotVersionFilter`, `sourceScopeFilter` | 3 production callers (`buildNodeFullQuery` in `mcp_queries.go`, `findReferencesTraversalFilter` in `mcp_queries.go`, `logicalTraversalScope.nodeFullPayload` in `mcp_logical_traversal.go`) | **No.** Same as above — DQL helper in `mcp_queries.go` reaches the constants 1.0 ports. **D1 finding.** |
| `navTraversalFilter` | reads ALL THREE constants, calls `normalizeTraversalScope`, `joinFilterClauses`, `repoBranchFilter`, `rootNodeFilter`, `snapshotVersionFilter`, `sourceScopeFilter` | 2 production callers (`buildGraphNavQuery`, `logicalTraversalScope.navScopeFilter`) | **No.** Same family — D1. |
| `inboundPackageTraversalFilter` | reads ALL THREE constants, calls `normalizeTraversalScope`, `joinFilterClauses`, `repoBranchFilter`, `repoScopeFilter`, `snapshotVersionFilter`, `sourceScopeFilter` | 1 production caller (`findReferencesTraversalFilter`) | **No.** Same family — D1. |
| `tuiService.SearchGraph` (sample of TUI explorer methods) | calls `normalizeLimit`, `normalizeSearchTypes`, `normalizeNodeType`, `normalizeEmbeddingField`, `containsString`, `normalizedGraphRefs`, `appendUniqueStrings`, `parseScopedRepoRef`, plus types `searchEnvelope`, `searchResponseMeta`, `searchSourceVector`, `tui.SearchRequest`, `tui.SearchResponse`, `mcpServer.handleSearch` (the dispatch the rewire DELETES) | `tuiService.SearchContext` | **No.** PLAN.md 1.9's footprint is "delete `invokeExplorerTool` flow, replace with direct service calls." But the helper functions `normalizeLimit`/`normalizeSearchTypes`/`normalizeNodeType`/`normalizeEmbeddingField`/`containsString`/`normalizedGraphRefs` live in `mcp_tools.go`/`mcp_search.go`/`mcp_queries.go`/`tui_adapter.go`. After 1.9 deletes `mcpServer.handleSearch` (1.8 already did this), `SearchGraph` still calls these normalization helpers BEFORE its typed-service call — UNLESS the typed `service.search.Search(req)` performs normalization internally. PLAN.md doesn't say which side owns the normalization. **D3 finding.** |

**Walk summary:** 6 of the 17 entries above are NOT fully enumerated in PLAN.md. That's 35% of the symbols the L1 plan touches — meaningfully short of the methodology N.9 promised.

## Re-attack of all prior unmitigated findings

| Finding | Round | Genuinely closed? | Notes |
|---|---|---|---|
| **A1** (Phase 1 disjoint-compile-units broken by shared `internal/cli`-private helpers) | 1 | **Yes for the four named helpers + constants R2.2 covered.** But the same root-cause methodology (sweep against named files / named symbols, not closed call graph) leaks into D1 + D2 + D3 below. The 1.0 sub-drop addition is *necessary* — it just isn't *sufficient* if 1.0's port set itself is incomplete. |
| **A2 / F1** (`mcp_refs.go`/`mcp_nav.go` paths) | 1 | **Yes.** Both files now in 1.3/1.4 (read-only) and 1.8 (write). Round-2 R2.3 added `mcp_types.go`. Round-3 C2 added `history.go`. So far so good — but `mcp_queries.go`'s traversal-helpers (`traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`) now surface in D1 as the same-family next missed file's content (the file is enumerated; specific helpers within it are NOT). |
| **A3** (1.10 hedge resolution) | 1 | **Yes.** 1.10's IN/OUT decision is concrete (post-R2). Re-verified by reading `update_tui_adapter.go` callers — none call `internal/service/ingest`; all call `internal/update.Service`. C1 (round 3) adds `resolveUpdateArtifactRef` rewire site without violating the IN/OUT decision (the function lives in `update.go`, which IS in 1.10's footprint). ✓ |
| **A14** (mage check UI evidence) | 1 | **Yes.** N.4 spot-check matches my read of magefile.go semantics. ✓ |
| **B1** (`parseArtifactRef` in `mcp_queries.go`) | 2 | **Yes.** PLAN.md 1.0 line 39 + N.9 line 227 + R2.1 fix close this exactly. ✓ |
| **B2** (`traversalScope*` constants) | 2 | **Partially.** R2.2 ports `traversalScopeArtifact` + `traversalScopeGlobal` into 1.0. C4 hedges `traversalScopeSource` ("port if it exists AND any reachable code references it"). My walk confirms `traversalScopeSource` exists AND has 5 production callers. PLAN.md should have made it non-conditional. **Subset of D1.** |
| **B3** (`mcp_types.go` enumeration) | 2 | **Yes.** R2.3 fix adds `mcp_types.go` to 1.8's `Paths`. C3 records the disposition decision (KEEP as transport-layer adapter). ✓ |
| **B4** (1.7 ingest design read-only refs) | 2 | **Partially.** R2.4 fix adds `mcp_types.go`, `mcp_ingest.go`, `inspect.go`, `update.go` as read-only refs for 1.7's L2 design. **Misses `dgraph_start.go`** (where `dgraphStartOptions` lives, embedded inside `inspectOptions`). **D2 finding.** |
| **B9** (8-vs-7 packages clarification) | 2 | **Yes.** R2.5 + N.1 line 157 explicit "utility-vs-typed-service distinction" section closes this. ✓ |
| **C1** (`resolveUpdateArtifactRef` rewire) | 3 | Verified via Hylla `parseArtifactRef.callers` — `resolveUpdateArtifactRef` IS one of the two non-test callers. The 1.10 fix is correct. ✓ |
| **C2** (`history.go` enumeration) | 3 | Verified via Hylla `parseScopedRepoRef.callers` — `resolveOptionalHistoryArtifactRef` IS one of the 13 callers and lives in `history.go`. The 1.8 fix is correct. ✓ |
| **C3** (`mcp_types.go` arg-struct disposition) | 3 | Decision is internally coherent: `mcp_types.go` arg structs become transport-layer adapters; handler bodies decode into them, then convert to typed `service.<Domain>Request`. SKETCH AC 6.5.2 ("no `mcp-go` types in service signatures") preserved. ✓ |
| **C4** (`traversalScopeSource` conditional port) | 3 | **Insufficient.** My Hylla walk confirms the constant exists with 5 production callers. C4 leaves the decision to L2 sub-planner; given the production callers, the port is unconditionally required, NOT conditional. **Subset of D1.** |

## New attacks (round 3)

### D1 — `normalizeTraversalScope` + `traversalFilter` family + `traversalScopeSource` constant: orphaned reach into the 1.0 port set

- **Severity:** blocker (same family as A1, B1, B2 — the constants 1.0 ports become unreachable from production code that today reads them, OR the constants get duplicated, OR `internal/cli` re-imports `internal/service/scope` to avoid duplication).
- **PLAN.md target:** sub-drop 1.0 (line 42 — port `traversalScopeArtifact` + `traversalScopeGlobal`); Notes N.9 line 230 (round-3 walk on `defaultReferenceTraversalScope`); sub-drop 1.3 (refs); sub-drop 1.4 (nav); sub-drop 1.5 (node).
- **Attack:** PLAN.md sub-drop 1.0 ports `traversalScopeArtifact` + `traversalScopeGlobal` (and conditionally `traversalScopeSource`) into `internal/service/scope/` because `defaultReferenceTraversalScope` (in `mcp_refs.go`, ported by 1.3) reads them. Round-3 walk N.9 was scoped to "what does `defaultReferenceTraversalScope` depend on?" Hylla `defaultReferenceTraversalScope.code.depends_on` returns exactly two constants (matches PLAN.md). But Hylla `traversalScopeArtifact.callers` returns **6 production functions**:

  1. `defaultReferenceTraversalScope` (in `mcp_refs.go`) — sub-drop 1.3 ports.
  2. `inboundPackageTraversalFilter` (in `mcp_queries.go`) — sub-drop 1.3 territory (refs DQL).
  3. `mcpServer.registerTools` (in `mcp_tools.go`) — sub-drop 1.8 (handler dispatch / `AddTool` schema-builder area; lines 19-212 are FROZEN per N.4 — the tool-spec block uses traversal scope literals as default-value strings in the schema declaration).
  4. `navTraversalFilter` (in `mcp_queries.go`) — sub-drop 1.4 territory (nav DQL).
  5. `normalizeTraversalScope` (in `mcp_tools.go`) — **NOT enumerated anywhere in PLAN.md as ported.**
  6. `traversalFilter` (in `mcp_queries.go`) — sub-drop 1.3 / 1.5 territory (refs.find + node.full DQL).

  Each of `traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`, `normalizeTraversalScope` reads ALL THREE `traversalScope*` constants. Once 1.0 moves the constants into `internal/service/scope/`, these functions become broken UNLESS one of:

  - **(i)** They are also ported into the matching service package (1.3 for refs/`traversalFilter`/`inboundPackageTraversalFilter`; 1.4 for `navTraversalFilter`; 1.5 for the `node.full` path through `traversalFilter`; `normalizeTraversalScope` ports somewhere — likely 1.0 since it's a pure utility on the same constants). PLAN.md does NOT enumerate this in 1.3 / 1.4 / 1.5 / 1.0 scopes.
  - **(ii)** Constants stay duplicated in `internal/cli` AND the new copies in `internal/service/scope/` exist as the canonical version — but then 1.8 (which deletes the duplicates per line 121: "the duplicate `traversalScopeArtifact` / `traversalScopeGlobal` (and `traversalScopeSource` if 1.0 ports it) constants in `mcp_tools.go`") trips at compile time because `traversalFilter` / `navTraversalFilter` / `inboundPackageTraversalFilter` / `normalizeTraversalScope` STILL read them.
  - **(iii)** `mcp_queries.go` and `mcp_tools.go` import `internal/service/scope` to keep reading the constants — same hexagonal-architecture violation as A1 §iii (services depend on `core` / `ports`, not the other way around — but `internal/cli` importing `internal/service/scope` is FINE; the 1.8 rewire effectively does this). However, this would mean `traversalFilter` etc. CHANGE: `case traversalScopeSource:` becomes `case scope.TraversalScopeSource:`. PLAN.md 1.8's deletion list does NOT include this rewrite for `mcp_queries.go`'s 4 traversal-helper functions, only the deletion of moved-out logic.

  Same root cause as A1 + B1 + B2: the planner walked from named functions outward, finding the constants. It did NOT walk from the constants outward to find ALL consumers. Round-3 walk N.9 explicitly says "Walk each helper's `code.depends_on` to leaf or to ported package. Walk each type's `callers` to find all consumers." For the constants, only the FIRST half was done (`defaultReferenceTraversalScope.depends_on` → constants); the SECOND half (`constants.callers` → all consumers) was NOT performed.

  Additionally: `normalizeTraversalScope` itself is the most upstream of the four affected functions — it's called by `traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`, plus 4 `mcpServer.handle*` methods directly. If the constants move and `normalizeTraversalScope` doesn't move with them, the constant migration cascade is unstable.

- **Evidence:**
  - Hylla `hylla_node_full` on `internal/cli/traversalScopeArtifact` — `callers` includes `inboundPackageTraversalFilter`, `mcpServer.registerTools`, `navTraversalFilter`, `normalizeTraversalScope`, `traversalFilter` (5 production beyond `defaultReferenceTraversalScope`).
  - Hylla `hylla_node_full` on `internal/cli/traversalScopeGlobal` — same 5 production callers + `defaultReferenceTraversalScope`.
  - Hylla `hylla_node_full` on `internal/cli/traversalScopeSource` — same 5 production callers (note: `defaultReferenceTraversalScope` does NOT read this one; only the other 5 do).
  - Hylla `hylla_node_full` on `internal/cli/normalizeTraversalScope` — `code.depends_on` includes all 3 `traversalScope*` constants; `callers` includes `traversalFilter`, `navTraversalFilter`, `inboundPackageTraversalFilter`, plus 4 mcpServer handlers.
  - Hylla `hylla_node_full` on `internal/cli/traversalFilter` — `code.depends_on` includes all 3 `traversalScope*` constants AND `normalizeTraversalScope` AND `joinFilterClauses` / `repoBranchFilter` / `rootNodeFilter` / `snapshotVersionFilter` / `sourceScopeFilter`. `callers`: `buildNodeFullQuery`, `findReferencesTraversalFilter`, `logicalTraversalScope.nodeFullPayload`.
  - Hylla `hylla_node_full` on `internal/cli/navTraversalFilter` — same constants in deps; `callers`: `buildGraphNavQuery`, `logicalTraversalScope.navScopeFilter`.
  - Hylla `hylla_node_full` on `internal/cli/inboundPackageTraversalFilter` — same constants; `callers`: `findReferencesTraversalFilter`.
  - PLAN.md sub-drop 1.0 line 42 (Round-2 R2.2) — only ports `traversalScopeArtifact` + `traversalScopeGlobal`, conditionally `traversalScopeSource`.
  - PLAN.md sub-drops 1.3 / 1.4 / 1.5 — do NOT enumerate `traversalFilter` / `navTraversalFilter` / `inboundPackageTraversalFilter` / `normalizeTraversalScope` as ported helpers.
  - PLAN.md sub-drop 1.8 line 121 — deletion list includes the constants but NOT a parallel rewrite of `mcp_queries.go`'s traversal-helper bodies to call `scope.TraversalScopeArtifact` etc.
- **Status:** Unmitigated.
- **Required revision:**
  - **R3.1**: Sub-drop 1.0 — make `traversalScopeSource` UNCONDITIONAL (5 production callers exist). Also port `normalizeTraversalScope` into `internal/service/scope/` as `scope.NormalizeTraversalScope` since it is a pure utility on the three constants and is itself a peer of `defaultReferenceTraversalScope` in semantic level.
  - **R3.2**: Sub-drops 1.3 / 1.4 / 1.5 — explicitly enumerate `traversalFilter` (1.3 + 1.5), `navTraversalFilter` (1.4), `inboundPackageTraversalFilter` (1.3) as ported helpers. They each move from `internal/cli/mcp_queries.go` into the matching `internal/service/<domain>/` package. Each ported copy imports `internal/service/scope` for the constants and `NormalizeTraversalScope`.
  - **R3.3**: Sub-drop 1.8 deletion list — extend the constant-deletion clause to specify which call sites in the `mcp_queries.go` file remain (the four helpers ported by 1.3/1.4/1.5; the `mcpServer.registerTools` schema-declaration uses are FROZEN per N.4 / SKETCH §6.7.5 and need a different treatment: either keep the constants in `mcp_tools.go` for the schema-declaration-only use case, or migrate the schema-declaration to `scope.TraversalScopeArtifact` etc. — explicit decision required, not implicit).
  - **R3.4** (alternative path): Notes N.9 — explicitly state which of the three resolution options (i / ii / iii) is locked. Without an explicit choice, sub-planners under 1.3 / 1.4 / 1.5 / 1.8 will independently choose differently and the result is incoherent.

### D2 — Sub-drop 1.7's L2 design surface missing `internal/cli/dgraph_start.go` (where `dgraphStartOptions` is defined)

- **Severity:** major (subset of B4 / same family as A2/B3 — file not enumerated even though directly reached by struct embedding).
- **PLAN.md target:** sub-drop 1.7 (line 110); Notes N.7.e (line 207).
- **Attack:** PLAN.md sub-drop 1.7's R2.4 fix enumerates `internal/cli/{mcp_types.go, mcp_ingest.go, inspect.go, update.go}` as read-only references for the L2 design surface (because `inspectOptions` is in `inspect.go`, `updateOptions` in `update.go`, etc.). But Hylla `inspectOptions.code.depends_on` returns ONE entry: `dgraphStartOptions`, defined in `internal/cli/dgraph_start.go`. The struct LITERAL embeds the type:

  ```go
  type inspectOptions struct {
      ...
      DgraphStart dgraphStartOptions // DgraphStart configures Docker startup overrides.
      ...
  }
  ```

  Without reading `dgraph_start.go`, the L2 sub-planner cannot enumerate `dgraphStartOptions`'s fields when designing the typed `ingest.Request` shape. The ingest service surface needs to either retain the embedded `dgraphStartOptions` (as a re-exported type from `internal/service/ingest/types.go` or as a public `core.DgraphStartOptions`) or flatten its fields into the typed request — and the right call requires reading the struct definition.

  Same family as A2 (`mcp_refs.go` / `mcp_nav.go` initially missed — files reached by struct/function definition that the planner didn't enumerate) and B3 (`mcp_types.go` initially missed — file holding the canonical struct definition).

- **Evidence:**
  - Hylla `hylla_node_full` on `internal/cli/inspectOptions` — `code.depends_on` is exactly `[internal/cli/dgraphStartOptions]`. `dgraphStartOptions.file_path` is `internal/cli/dgraph_start.go`.
  - PLAN.md sub-drop 1.7 line 108-112 — R2.4 enumeration omits `dgraph_start.go`.
- **Status:** Unmitigated.
- **Required revision:**
  - **R3.5**: Sub-drop 1.7's "Read-only references for L2 design surface" sub-bullet — add `internal/cli/dgraph_start.go` (where `dgraphStartOptions` is defined). The L2 sub-planner reads the struct's full field shape when deciding whether to flatten Docker-startup overrides into `ingest.Request` or expose them as a nested `ingest.DgraphStartOptions`.

### D3 — Sub-drop 1.9's TUI rewire surface missing the normalization-helper boundary decision

- **Severity:** major (design-surface clarity gap rather than missing-symbol; sub-planner under 1.9 cannot complete its build phase without resolving who owns normalization).
- **PLAN.md target:** sub-drop 1.9 (line 132-134); SKETCH §6.4.2a (six explorer paths).
- **Attack:** PLAN.md sub-drop 1.9 says: *"Replace `invokeExplorerTool` envelope round-trips in `internal/cli/tui_adapter.go` with direct `service.Op(ctx, typedReq)` calls for the six explorer paths..."* and *"the per-op `args map[string]any → typed request` translators stay inline at the explorer call sites in `tui_adapter.go` itself...The rewire DELETES these inline translators wholesale and replaces them with direct typed `service.Op(ctx, typedReq)` calls."*

  The actual `tuiService.SearchGraph` body (verified via Hylla `hylla_node_full`) is **125+ lines** of which the inline `args := map[string]any{...}` translator is ~15 lines — but the surrounding code does substantial **input normalization** BEFORE reaching the translator:

  1. `normalizedGraphRefs(req.GraphRefs, s.runner.config.MCP.DefaultGraph)` (in `tui_adapter.go`).
  2. `normalizeLimit(req.Limit, 10, 50)` (in `mcp_queries.go`).
  3. `normalizeSearchTypes(req.SearchTypes, req.Query, req.QueryText, req.Vector)` (in `mcp_tools.go`).
  4. `normalizeNodeType(req.NodeType, "block")` (in `mcp_tools.go`).
  5. `normalizeEmbeddingField(req.Field)` (in `mcp_tools.go`).
  6. `containsString(searchTypes, string(searchSourceVector))` (in `mcp_tools.go`).
  7. `parseScopedRepoRef(req.ArtifactRef, req.Branch)` — covered by 1.0 ✓.

  Helpers 1-6 live in 4 different files in `internal/cli`. Today they're called from BOTH the MCP handler bodies (e.g. `mcpServer.handleSearch`) AND the TUI adapter (`tuiService.SearchGraph`). After 1.8 rewires MCP handlers to call into `service.search.Search(ctx, req)`, normalization must live SOMEWHERE — either:

  - **(a)** Normalization moves INTO `service.search.Search` (the typed-service contract is "request goes in raw, the service normalizes and validates internally"). 1.9's TUI rewire then drops the explicit normalization calls in `tuiService.SearchGraph` because the service does it. PLAN.md does not say this.
  - **(b)** Normalization stays as `internal/cli` helpers and BOTH MCP handlers (rewired to thin shells) AND TUI adapters call them BEFORE constructing the typed `service.SearchRequest`. Then `service.search.Search` accepts pre-normalized inputs. PLAN.md does not say this either.

  Without an explicit decision recorded at L1, sub-drop 1.8's L2 builder for handler shells and sub-drop 1.9's L2 builder for TUI rewire will independently choose differently, and the resulting code path will either:

  - **Double-normalize** (handler normalizes, then service re-normalizes) — wasted CPU, possibly different fixed-point semantics if the normalizers aren't idempotent.
  - **Skip normalization entirely on one path** (handler passes raw, TUI normalizes first, service accepts both) — divergent input contracts, observable behavior change in Drop 1 (which N.3 explicitly forbids).

  Same family as A1 (no canonical home for shared utility) extended to a different shared-utility class (normalization vs scope-parsing). 1.0 solved scope-parsing via the shared `internal/service/scope/` package; the same architectural question hasn't been asked for normalization helpers.

- **Evidence:**
  - Hylla `hylla_node_full` on `internal/cli/tuiService.SearchGraph` — `code.depends_on` includes `normalizeLimit`, `normalizeSearchTypes`, `normalizeNodeType`, `normalizeEmbeddingField`, `containsString`, `normalizedGraphRefs`, `appendUniqueStrings`, `parseScopedRepoRef`. The TUI explorer call goes BEYOND the inline translator into the normalization pipeline.
  - PLAN.md sub-drop 1.9 lines 132-134 — only addresses translator deletion, not normalization-helper migration.
  - SKETCH AC 6.5.4 — "no DQL literals, no post-query filter logic, no DQL response normalization in handler bodies" addresses one normalization class (post-query response shaping) but not the input-normalization class above.
- **Status:** Unmitigated.
- **Required revision:**
  - **R3.6**: Sub-drop 1.9 (or new Notes N.7.g) — explicitly state which side owns input normalization. Recommended option (a): typed services own normalization; the typed `service.search.SearchRequest` accepts raw inputs, the service normalizes internally. This gives both MCP and TUI callers identical contracts. Sub-drop 1.9's footprint then includes the deletion of the explicit normalization calls in `tuiService.SearchGraph` (and the matching 5 explorer methods); sub-drop 1.8's footprint includes the deletion of the same calls in handler bodies.
  - Alternatively (option b): normalization helpers move into `internal/service/scope/` (or a sibling utility package) and are called explicitly by every caller. The L1 plan must record either choice; sub-planners cannot.

### D4 — Caller-count drift in N.9 (`resolveUpdateArtifactRef`: PLAN.md says 5 non-test, actual is 7)

- **Severity:** minor (count-drift, no behavior implication).
- **PLAN.md target:** Notes N.9 line 234.
- **Attack:** PLAN.md N.9 walk records: *"`resolveUpdateArtifactRef` — outbound: ... Inbound (5 non-test, 1 test): `Runner.planArtifactUpdates`, `Runner.runHistoryArtifact`, `Runner.runUpdatePolicySet`, `Runner.runUpdatePolicyShow`, `resolveOptionalHistoryArtifactRef`, `tuiService.SetUpdatePolicy`, `tuiService.runUpdateArtifacts`."* The list ENUMERATES 7 names but the count says 5. Hylla `resolveUpdateArtifactRef.callers` confirms 7 production + 1 test. Most likely typo. Doesn't affect any sub-drop's footprint (function stays in `update.go`; only its `parseArtifactRef` call is rewired in 1.10).
- **Evidence:** Hylla `hylla_node_full` on `internal/cli/resolveUpdateArtifactRef` — `callers` array length 8 (7 production + 1 test). PLAN.md text says "5 non-test" but enumerates 7.
- **Status:** Unmitigated (minor; cosmetic).
- **Required revision:**
  - **R3.7**: Notes N.9 line 234 — change "Inbound (5 non-test, 1 test)" to "Inbound (7 non-test, 1 test)".

### D5 — `_BLOCKERS.toml` 1.8 reason mislabels round-3 finding for arg structs

- **Severity:** minor (label drift; runtime behavior unaffected).
- **PLAN.md target:** `_BLOCKERS.toml` line 58.
- **Attack:** TOML 1.8's reason says: *"Touches mcp_types.go (per round-3 C1; arg structs KEPT as transport adapters) + history.go (per round-3 C2; resolveOptionalHistoryArtifactRef rewire)"*. PLAN.md labels the arg-struct-disposition decision as C3 (line 240, "C3 — `mcp_types.go` arg-struct disposition. Decided KEEP (transport-layer adapter)..."), and labels the `resolveUpdateArtifactRef` rewire as C1 (line 238). The TOML reverses the labels — calls the arg-struct decision C1 and the history.go enumeration C2. PLAN.md is truth per `WORKFLOW.md` § "_BLOCKERS.toml — Sibling Blocker Ledger." TOML's reason text drifts.
- **Evidence:** PLAN.md line 238 (C1 = `resolveUpdateArtifactRef` in `update.go`); line 239 (C2 = `history.go`); line 240 (C3 = arg-struct disposition); line 241 (C4 = `traversalScopeSource`). TOML line 58 says "C1; arg structs" and "C2; resolveOptionalHistoryArtifactRef" — labels swapped vs PLAN.md.
- **Status:** Unmitigated (minor).
- **Required revision:**
  - **R3.8**: `_BLOCKERS.toml` line 58 — relabel: "Touches mcp_types.go (per round-3 C3; arg structs KEPT as transport adapters) + history.go (per round-3 C2; resolveOptionalHistoryArtifactRef rewire)".

### D6 — `internal/update/parseArtifactRef` (separate package) is NOT a Drop 1 footprint problem but is worth noting

- **Severity:** — (not a finding; methodology check).
- **PLAN.md target:** Notes N.9.
- **Attack:** Hylla `hylla_search_keyword query="parseArtifactRef" id_search_mode="tail_symbol"` returns TWO production hits: `internal/cli/parseArtifactRef` (`mcp_queries.go`) AND `internal/update/parseArtifactRef` (`internal/update/service.go`). The second is a SEPARATE function in a SEPARATE package (`internal/update`, NOT `internal/cli`). PLAN.md correctly references only the `internal/cli` one (the duplicate in `internal/update` is unrelated to Drop 1's `internal/cli` refactor). No counterexample lands — but this surfaces a methodological reminder: when running `tail_symbol` searches, two-package-namespaces collisions can quietly mislead. The 1.0 sub-planner brief at L2 should explicitly say "port `internal/cli/parseArtifactRef` only; leave `internal/update/parseArtifactRef` alone."
- **Evidence:** Hylla `hylla_search_keyword query="parseArtifactRef" tail_symbol` — 2 hits with disjoint `parent_id` (cli vs update).
- **Status:** Mitigated (no counterexample; methodology nudge for the L2 sub-planner brief).

## Required attacks

| Attack | Result |
|---|---|
| Missing `blocked_by` between shared-file/package siblings | **D1, D2, D3 land.** Same family as A1 / B1 / B2 / B3 / B4 — production callers that read symbols 1.0 ports are NOT enumerated, leaving a sub-drop unable to compile. D2: file `dgraph_start.go` not in 1.7's read-only refs even though `inspectOptions` embeds `dgraphStartOptions`. D3: normalization-helper home unspecified. |
| Cycles in `blocked_by` | **None.** Walked the 11-node graph fresh: 1.0 (no blockers) → {1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7} (each blocked_by 1.0) → 1.8 (blocked_by 1.1-1.7) → 1.9 (blocked_by 1.1-1.6, 1.8) → 1.10 (blocked_by 1.7, 1.8, 1.9). Acyclic ✓ (matches round-1 A15, round-2 confirmation). |
| `_BLOCKERS.toml` / PLAN.md drift | **Mostly clean; D5 minor.** All 11 sub-drop rows match between PLAN.md `Blocked by:` bullets and TOML `[[blockers]]` entries. TOML 1.8 reason has the round-3 finding labels swapped (C1↔C3) — pure cosmetic, no runtime impact. |

## Memory + adjacent

- **v1/v2 leak.** Read full PLAN.md. No `v1`/`v2`/`version 1`/`version 2` patterns. (Project-level `DGraph v25` in CLAUDE.md is unrelated.) Clean. ✓
- **§8 LOCKED leak.** Re-scanned PLAN.md for tier names (`scoped-read` / `scoped-edit` / `full`), transport flags (`--transport=stdio` / `streamablehttp`), tool-allowlist flags (`--allow-tools=*`), capability flags (`--allow-mutation` / `--allow-ingest`), shadow flags (`--shadow-*`), mutation tools (`hylla.graph_edit.*` / `hylla.shadow.*`), env-var overrides (`HYLLA_SCOPE_*`), `MCPInstanceConfig`. Zero matches. (`HYLLA_TUI_VHS=1` in N.4 is a verification env var, not a §8 axis.) Clean. ✓
- **DROP_2 cross-impact.** PLAN.md scope (line 16) + N.3 invariant explicitly forbid behavior change. No DROP_2 entanglement. The D-findings above all stay within Drop 1's pure-refactor framing — fixes either land in 1.0/1.3/1.4/1.5/1.7/1.9 scope expansions OR in additional Notes lines. None of them push axis decisions forward into Drop 2. ✓

## Cycle-break verdict

The methodological directive (call-graph walk per N.9) **partially worked**. It landed three correct findings (C1, C2, the C3 disposition decision). It **partially failed**: C4's hedge on `traversalScopeSource` should have been resolved (5 production callers exist) and three new propagation-orphans (D1, D2, D3) of the same A1/B1/B2/B3/B4 family slipped through.

**Round 4 is needed.** The next planner re-spawn must:

1. Apply the constants-outward walk (R3.1-R3.4) to close D1.
2. Close D2 (`dgraph_start.go` enumeration) — straightforward additive.
3. Close D3 (normalization-helper boundary decision) — requires an explicit L1 architectural call (option a vs option b).
4. Close D4-D5 cosmetic fixes.

The structural failure mode is NOT methodological — N.9's framework is correct. The structural failure mode is **walk completeness**: the planner walked the helpers it ALREADY KNEW about (the named symbols in PLAN.md text) instead of seeding the walk from the TARGETS (constants 1.0 ports, files 1.0 enumerates, helpers 1.3/1.4/1.5/1.7 promise to extract) and asking "who else reaches these?"

**Suggested round-4 directive:** for every symbol the L1 plan promises to MOVE or TOUCH (every entry in 1.0's port list, every file in 1.8's `Paths`, every helper in 1.3/1.4/1.5/1.7's scope), run `hylla_node_full` and walk BOTH `code.depends_on` (downstream — what you need) AND `callers` (upstream — who else needs you). The walk is closed when every dep + every caller is either (a) inside the moved set, (b) inside `core` / `ports` / stdlib, or (c) explicitly enumerated in another sub-drop's footprint. Round 3 walked direction (a) for the named helpers; it did not walk direction (b) for the constants and shared utilities those helpers reach.

If round 4 surfaces a sixth propagation orphan, the failure mode is genuinely deeper than methodological-residual — likely a snapshot freshness issue (Hylla snapshot 3 vs the live tree drift) or an L1-vs-L2 boundary issue (some of these enumerations belong inside 1.7's L2 sub-planner brief rather than the L1 plan). At that point, a fallback pass via `LSP` and `Read` against the live tree at L2 would replace the L1 enumeration burden.

## Hylla Feedback

Hylla `hylla_node_full` was the load-bearing tool for the entire walk audit. Returns `code.depends_on`, `callers`, `content`, `file_path`, `dependency_relations_project` reliably for every symbol queried. Two minor frictions during this round:

- **Query**: `hylla_node_full node_id="internal/cli/parseScopedRepoRef" artifact_ref="github.com/evanmschultz/hylla@main"`. **Missed because**: returned an empty `node` array. The node IDs apparently require the full prefix `github.com/evanmschultz/hylla/internal/cli/parseScopedRepoRef`, not the shorter `internal/cli/parseScopedRepoRef` form. **Worked via**: keyword search first (`hylla_search_keyword query="parseScopedRepoRef" id_search_mode="tail_symbol"`) to recover the canonical ID, then re-call `hylla_node_full` with the full ID. **Suggestion**: accept both prefixed and unprefixed forms in `node_id`, OR return a hint when an unprefixed lookup misses (e.g. "did you mean `github.com/evanmschultz/hylla/internal/cli/parseScopedRepoRef`?").
- **Query**: `hylla_search_keyword query="traversalScopeSource"`. Returned 6 hits including the constant itself, but the search has to be re-run multiple times to reach `inboundPackageTraversalFilter` / `traversalFilter` / `navTraversalFilter` because the keyword search ranks fuzzy matches (`mcpServer.registerTools`) above exact callers. **Worked via**: `hylla_node_full` on the constant, then `callers` array gave the exhaustive list immediately. **Suggestion**: when `id_search_mode="tail_symbol"` matches an exact const/var/func, prefer returning that node's `callers` set as the dominant signal rather than fuzzy-keyword hits in unrelated functions. Today the user has to chain two calls (search → node_full) when one walk would suffice.

Hylla's `dependency_relations_project` JSON object on each node was load-bearing for D1 — the `"reads"` and `"calls"` predicates let me distinguish constants-as-reads from functions-as-calls without parsing the content. Useful detail.
