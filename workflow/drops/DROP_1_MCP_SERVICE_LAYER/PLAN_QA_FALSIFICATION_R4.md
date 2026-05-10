# Drop 1 — PLAN-QA Falsification — Round 4

**Verdict:** fail
**Reviewed plan:** PLAN.md (post-qa-round-3 revision, 2026-05-09)
**Round-1 reference:** PLAN_QA_FALSIFICATION.md (FAIL — 4 unmitigated: A1, A2, A3, A14)
**Round-2 reference:** PLAN_QA_FALSIFICATION_R2.md (FAIL — 4 unmitigated: B1, B2, B3, B4 + minor B9)
**Round-3 reference:** PLAN_QA_FALSIFICATION_R3.md (FAIL — 3 unmitigated: D1, D2, D3 + minor D4, D5)

Round 4 was the cycle-break verification round. The planner adopted the bidirectional-walk methodology (R3 directive: walk BOTH `code.depends_on` AND `callers` from EVERY symbol the L1 plan touches) and reported 19 Hylla calls + 12 sub-drops + a new 1.0b normalize precursor. I performed an INDEPENDENT bidirectional walk against snapshot 3 (latest commit `497048e3`) using a DIFFERENT seed list per the round-4 spawn brief.

**Cycle-break verdict: STRUCTURAL FAILURE MODE confirmed.** Round 4 surfaces TWO new BLOCKER findings (E1, E2) plus TWO MINOR findings (E3, E4) — all of the **same propagation-orphan family** that A1 / B1 / B2 / B3 / B4 / D1 / D2 / D3 represented. The planner generalized the methodology in N.9 and walked extensively, but missed transitive symbol dependencies that fall outside the named-seed-symbol set: a typed-constant's underlying type alias (E1) and a DQL helper used across two service domains (E2). Per the round-4 spawn brief: when round-4 surfaces another propagation orphan of the same family, the failure mode is structural (Hylla snapshot freshness, L1-vs-L2 boundary) and the orchestrator should consider accepting residuals as L2 escalations rather than spawning round 5.

**Recommendation: do NOT spawn round 5.** Apply E1+E2 fixes inline (small text-edits to PLAN.md 1.0b + 1.0 sections), record E3+E4 + the structural-failure-mode caveat in N.7.j (new), then descend to Phase 3 (discuss + cleanup). Each Phase 1b sub-drop's L2 sub-planner brief MUST carry forward "verify the closed transitive call-graph against the live tree before authoring" — the L2-level walk has direct read access to the full file content (vs Hylla's per-symbol view) and will catch any further propagation orphans.

## Independent bidirectional call-graph walk (different seed set)

Walked via `hylla_node_full` against `github.com/evanmschultz/hylla@main` snapshot 3 (latest commit `497048e3`). Seed list per spawn-brief directive: 5+ symbols enumerated as ported (`joinFilterClauses`, `traversalFilter`, `dedupeStringList`, `normalizeLimit`, `searchSourceKeyword`, `parseHistoryArtifactsArgs`) + 5 transitively-discovered symbols the planner DIDN'T enumerate (`searchSource`, `latestVersionFilter`, `openVersionEnd`, `vectorSearchCandidateLimit`, `indentForNestedField`).

| Symbol | code.depends_on (live) | callers (live, non-test) | All enumerated in PLAN.md? |
|---|---|---|---|
| `joinFilterClauses` | leaf (stdlib `strings`) | 11 production: `buildRepoOverviewQuery`, `buildVectorSearchRoot`, `inboundPackageTraversalFilter`, `keywordSearchQuery`, `navTraversalFilter`, `queryLogicalNodesByIDs`, `queryLogicalNodesByScalarMatch`, `repoScopeFilter`, `rootNodeFilter`, `searchModeFilter`, `traversalFilter` | **Yes** (PLAN.md 1.0 ports + N.9 line 324 enumerates all 11) ✓ |
| `traversalFilter` | reads all 3 traversal-scope constants, calls `normalizeTraversalScope` + 5 DQL primitives, uses `core.ArtifactRef` | 3 production: `buildNodeFullQuery`, `findReferencesTraversalFilter`, `logicalTraversalScope.nodeFullPayload` | **Yes** (PLAN.md 1.0 ports it; N.9 line 321 enumerates all 3 callers) ✓ |
| `dedupeStringList` | leaf (stdlib `strings`) | 11 production: `Runner.runMCP` (`mcp.go`), `discoverSessionGraphRefs`, `ensureToolCallGraphRef`, `executeMCPToolCallAcrossGraphs`, `normalizedGraphRefs`, `tuiService.MCPChatCompletion`, `tuiService.attachRuntimeMCPInstances`, `tuiService.canonicalMCPGraphRefs` (all `tui_adapter.go`), `tuiService.syncMCPRuntimeRegistry` + `upsertMCPRuntimeRegistryEntry` (`mcp_runtime_sync.go`) | **Yes** (PLAN.md 1.0b ports + N.9 line 335 + 1.9's footprint adds `mcp.go` + `mcp_runtime_sync.go`) ✓ |
| `normalizeLimit` | leaf (stdlib `fmt`) | 17 callers (14 production + 3 test): 9 mcpServer handlers, 2 history.go funcs, 6 tuiService methods | **Yes** (PLAN.md 1.0b ports + N.9 line 329 enumerates) ✓ |
| `searchSourceKeyword` | **`searchSource` (type_alias) ← critical** | 5 (4 production): `mcpServer.executeKeywordSearch`, `mcpServer.handleSearch`, `normalizeSearchTypes` + 2 tests | **Partial.** PLAN.md 1.0b ports the constant but `code.depends_on=[searchSource]` is missed. **E1 finding.** |
| `parseHistoryArtifactsArgs` | `defaultHistoryArtifactLimit`, `historyArtifactsOptions`, `maxHistoryRunLimit`, `normalizeLimit` | 1 production: `Runner.runHistoryArtifacts` | **Yes** (history.go limit constants STAY per 1.8 line 175) ✓ |
| `searchSource` (type_alias, transitive from searchSourceKeyword) | leaf | 6 production: `buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`, `searchExecution` (struct field), `searchHit` (struct field), `mcpServer.executeVectorSearch` (callers list also includes the constant defs) | **No.** Type underlies both `searchSourceKeyword` + `searchSourceVector`; PLAN.md never names the type. **E1 finding.** |
| `latestVersionFilter` (transitive from `keywordSearchQuery.depends_on`) | `openVersionEnd` (const) | 4 production: `keywordSearchQuery` (1.1 search), `buildVectorSearchRoot` (1.1 search), `buildRepoListProjectFallbackQuery` (1.2 artifact), `snapshotVersionFilter` (1.0) | **No.** DQL primitive used across 2 service domains (1.1, 1.2) AND already-ported `snapshotVersionFilter`. PLAN.md 1.0 enumerates 7 DQL primitives; this is the 8th. **E2 finding.** |
| `openVersionEnd` (transitive const dep of `latestVersionFilter`) | leaf | `latestVersionFilter` only | **No.** Same orphan family as `searchSource`: a const used by a function the planner is moving. **E2 finding.** |
| `vectorSearchCandidateLimit` (transitive from `buildVectorSearchRoot.depends_on`) | leaf | `buildVectorSearchRoot` + `buildVectorSearchQuery` | **No.** Search-domain helper used only by 1.1 search. **E3 minor finding.** |
| `indentForNestedField` (transitive from `buildRepoOverviewQuery.depends_on`) | (not walked, leaf-likely) | `buildRepoOverviewQuery` | **No.** Used only by 1.2 artifact. **E4 minor finding.** |

**Walk summary:** 4 of 11 walked symbols (36%) surface propagation-orphan misses in the L1 plan. Of these, 2 are blockers (E1, E2) and 2 are minor (E3, E4). E3+E4 are minor because each is consumed by ONE service domain — the L2 sub-planner can absorb them inside the domain's own scope without forcing a 1.0/1.0b expansion. E1+E2 are blockers because each crosses sub-drop boundaries (E1: 1.0b's constants need a type defined in 1.1's domain; E2: a DQL helper bridges 1.1 and 1.2 with no canonical home).

## Re-attack of all prior unmitigated findings

| Finding | Round | Genuinely closed in round-4 PLAN.md? | Notes |
|---|---|---|---|
| **A1** (Phase 1 disjoint-compile-units broken by shared `internal/cli`-private helpers) | 1 | **Yes for the named symbols.** Same root-cause failure-mode propagated forward into B-family, D-family, and now E-family. The 1.0 + 1.0b precursor approach is sound; the gap is that each round closes the named-symbol misses while leaving transitive-dep misses for the next round. |
| **A2 / F1** (`mcp_refs.go` / `mcp_nav.go` paths) | 1 | **Yes.** Both files in 1.3 / 1.4 (read-only) and 1.8 (write). |
| **A3** (1.10 + 1.9 hedge resolution) | 1 | **Yes.** Decisions intact. |
| **A14** (mage check UI evidence) | 1 | **Yes.** N.4 line 234 intact. |
| **B1** (`parseArtifactRef` in `mcp_queries.go`) | 2 | **Yes.** PLAN.md line 51 + N.9 line 297. |
| **B2** (`traversalScope*` constants) | 2 | **Yes** for D1's expansion to all 3 constants unconditional. |
| **B3** (`mcp_types.go` enumeration) | 2 | **Yes.** 1.8's Paths line 176 + scope line 174. |
| **B4** (1.7 ingest design read-only refs) | 2 | **Yes** post-D2 fix. 1.7's read-only refs (lines 159-164) explicitly enumerate `dgraph_start.go`. |
| **B9** (8-vs-9 packages clarification) | 2 | **Yes.** N.1 line 210 explicit utility-vs-typed-service distinction. Updated for 1.0b: "9 (2 utility + 7 typed services)". |
| **C1** (`resolveUpdateArtifactRef` rewire) | 3 | **Yes.** 1.10 line 195 explicit. |
| **C2** (`history.go` enumeration) | 3 | **Yes.** 1.8 lines 175-176. |
| **C3** (`mcp_types.go` arg-struct disposition) | 3 | **Yes.** 1.8 line 174. |
| **C4** (`traversalScopeSource` conditional port) | 3 | **Yes.** Resolved unconditionally per D1. PLAN.md line 58 explicit. |
| **D1** (traversal-filter assemblers + `normalizeTraversalScope` to 1.0) | 3 | **Yes.** PLAN.md 1.0 lines 60-72 explicit. |
| **D2** (`dgraph_start.go` in 1.7 read-only refs) | 3 | **Yes.** 1.7 line 164 explicit. |
| **D3** (normalization-helper boundary) | 3 | **Yes** at the architectural-decision level — 1.0b created as separate utility package per dev-locked option (b). 1.9's normalize-helper rewire enumerated explicitly (line 184). |
| **D4** (`resolveUpdateArtifactRef` caller-count typo) | 3 | **Yes.** N.9 line 303 corrected to "7 non-test, 1 test." |
| **D5** (TOML C-label alignment) | 3 | **Yes.** TOML lines 21-26 add the C-label legend; row 1.8 reason cites C3 + C2 correctly per PLAN.md N.9. |

All prior findings: **closed**. The structural failure mode is NOT regression on prior closures — it is **the SAME methodological residual** that round 3's verdict predicted: "If round 4 surfaces a sixth propagation orphan, the failure mode is genuinely deeper than methodological-residual — likely a snapshot freshness issue or an L1-vs-L2 boundary issue."

## Attacks on round-4 revisions

### 1.0b sub-drop scope completeness

PLAN.md 1.0b (lines 79-98) ports 6 helpers + `dedupeStringList` (transitive) + 2 enum constants (`searchSourceKeyword`, `searchSourceVector`). The sub-drop is internally well-decomposed but misses the type alias `searchSource` — see E1 below. Otherwise the scope is correct: each helper has its callers enumerated, the transitive `dedupeStringList` is captured, and the rationale for porting the constants with the function (rather than leaving them in 1.1 search) is documented.

### 1.0 surface expansion (~16 symbols, 4-5 source files)

PLAN.md N.7.g (line 271) sizes the 1.0 surface explicitly and gives explicit cascade-recursion authorization to the L2 sub-planner if the surface is too large for one sub-drop's atomic-droplet sizing. Reasoning is sound; the per-symbol grouping (parse.go / traversal.go / filter.go / field.go) is a clean L2 default. **Not a finding** — the L1 surface is honest about the size and provides the escape hatch.

### DQL filter primitives in 1.0 (NOT separate `service/dql/`)

PLAN.md N.1 line 212 + 1.0 line 60-68 explain the consolidation: 7 DQL primitives used by 6 service domains; consolidating into `scope` avoids 6-way duplication that 1.8 would have to delete N times. Sound. The primitives all share `core.ArtifactRef` as their single project dep; they're a natural cluster. **Not a finding** — consolidation is correct. (E2 below adds an 8th primitive missed in this list, not an attack on the consolidation choice itself.)

### `dedupeStringList` callsite distribution in 1.9 paths

PLAN.md 1.9 line 185 explicitly adds `mcp.go` + `mcp_runtime_sync.go` to the rewire footprint. My Hylla walk on `dedupeStringList.callers` returns exactly the 11 production callers PLAN.md enumerates: `Runner.runMCP` (`mcp.go`), `tuiService.syncMCPRuntimeRegistry` + `upsertMCPRuntimeRegistryEntry` (`mcp_runtime_sync.go`), 8 sites in `tui_adapter.go`. **No additional `internal/cli/` files have callers.** ✓

### `parseHistoryArtifactsArgs` / `parseHistoryRunsArgs` callers

My walk: `parseHistoryArtifactsArgs.callers` = `Runner.runHistoryArtifacts` (1 production); `parseHistoryRunsArgs.callers` = `Runner.runHistoryRuns` (1 production). Both callers are in `history.go` and stay in `history.go` — they're not part of any service-package extraction. The history.go limit constants (`defaultHistoryArtifactLimit`, `defaultHistoryRunLimit`, `maxHistoryRunLimit`) STAY per 1.8 line 175. **No additional rewire sites.** ✓

## New attacks (round 4)

### E1 — `searchSource` type alias missing from 1.0b (BLOCKER, same family as A1 / D1)

- **Severity:** blocker. Same propagation-orphan family as A1, B1, B2, D1, D3. The constants `searchSourceKeyword` and `searchSourceVector` cannot compile without the type `searchSource` in scope. PLAN.md 1.0b ports the constants but never enumerates the type.
- **PLAN.md target:** sub-drop 1.0b (lines 36, 91-94); Notes N.9 line 336.
- **Attack:** Hylla `hylla_node_full` on `internal/cli/searchSourceKeyword` returns `code.depends_on: [searchSource]` (a `type_alias` block defined as `type searchSource string` in `mcp_search.go`, line `type searchSource string`). The constant declaration is `const searchSourceKeyword searchSource = "keyword"` — the constant has type `searchSource`, not just an untyped string literal. Same for `searchSourceVector`. When PLAN.md 1.0b moves these constants into `internal/service/normalize/`, the type `searchSource` MUST move with them OR the constants need to be redeclared as untyped string literals (which would break callers that currently switch on `case string(searchSourceKeyword), string(searchSourceVector):` since the conversion is from `searchSource` to `string`). 
  
  Worse: `searchSource` has 4 OTHER non-const callers visible in Hylla's `searchSource.callers`: `buildSearchHits` (signature `func buildSearchHits(nodes []searchNode, source searchSource, limit int)`), `decodeSearchHits` (signature includes `source searchSource` parameter), `decodeSearchHitsAny`, `searchExecution.Source` field (`Source searchSource`), `searchHit.Source` field. All five live in `mcp_search.go` and PLAN.md 1.1 line 104 enumerates them as ported to `internal/service/search/`. That creates a 1.0b-vs-1.1 ordering problem:

  - **(a) Port `searchSource` to 1.0b alongside the constants.** The type's name is search-domain ("source of search hit"), not normalization-domain. Naming smell — `internal/service/normalize/SearchSource` reads awkwardly. And then 1.1's `buildSearchHits`, `decodeSearchHits`, `searchExecution`, `searchHit` need to import `internal/service/normalize` for a TYPE (not for behavior). Architecturally mixed.
  - **(b) Port `searchSource` to 1.1 service/search.** But then 1.0b's `NormalizeSearchTypes` function needs to import `internal/service/search` for the type — VIOLATING the 1.0b → 1.1 ordering (1.1 `blocked_by [1.0, 1.0b]`, so 1.0b cannot import 1.1).
  - **(c) Leave `searchSource` in `internal/cli`, move only the constants.** Impossible: the constants need the type's identifier in scope, and the constants are moving to `internal/service/normalize/`, which is a different package — the constant declaration `searchSourceKeyword searchSource = "keyword"` cannot reference `searchSource` from `internal/cli` without importing it (creating the same hexagonal-import-back violation A1 was created to avoid).
  - **(d) Inline the type into 1.0b (rename to e.g. `SearchSourceLabel`) + re-define in 1.1 too.** Introduces a duplicate type declaration that 1.8 must reconcile. Type-identity mismatch: a `normalize.SearchSourceLabel("keyword")` ≠ a `search.SearchSource("keyword")` even though both are string-typed. Behavior risk: every existing comparison (e.g. `string(searchSourceKeyword)`) would change semantics depending on which type's value is being stringified.

  PLAN.md does not even mention `searchSource` exists. The L2 sub-planner under 1.0b walks the constant's `code.depends_on` and discovers the type, but at that point the L1's `Blocked by:` graph forces a choice the L1 plan didn't make — exactly the failure mode A1 + D1 were meant to prevent.

- **Evidence:**
  - `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/searchSourceKeyword` — `code.depends_on: [{id: github.com/evanmschultz/hylla/internal/cli/searchSource, block_kind: type_alias, file_path: internal/cli/mcp_search.go}]`; `defines_value_of_id: github.com/evanmschultz/hylla/internal/cli/searchSource`.
  - `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/searchSource` — `block_kind: type_alias`, `content: "type searchSource string"`, `callers`: `buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`, `searchExecution`, `searchHit`, `searchSourceKeyword`, `searchSourceVector` (7 total — 4 production functions/structs + 2 const defs + 1 const dep traversal already counted).
  - `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/searchSourceVector` — same `code.depends_on: [searchSource]`.
  - PLAN.md 1.0b lines 91-93 enumerate the constants but never the type.
  - PLAN.md 1.1 line 104 enumerates `searchExecution`, `decodeSearchHits` etc. as ported but never the type they depend on.
  - PLAN.md N.9 line 336 records the constants port to 1.0b but doesn't surface the type dep.
- **Status:** Unmitigated. Lock the resolution at L1, do NOT defer to L2 sub-planner — the choice spans 1.0b and 1.1 boundaries.
- **Required revision:**
  - **R4.1**: PLAN.md 1.0b scope — add `searchSource` (the type_alias) to the port list. Recommended: option (a) — port the type to `internal/service/normalize/` alongside the constants, rename to `normalize.SearchSource` (Go convention: exported type aliased from a private one becomes the public surface). 1.1 imports `internal/service/normalize` for the `SearchSource` type when porting `searchExecution`, `searchHit`, `buildSearchHits`, `decodeSearchHits`, `decodeSearchHitsAny`. This keeps the constants self-contained in `normalize` and the type available everywhere it's needed without 1.0b → 1.1 import inversion.
  - Alternative locked decision: option (d) with explicit type-identity reconciliation in 1.8 (rename + re-define + 1.8 deletes both originals + every caller switches to the new fully-qualified type). More work, more risk.
  - The L1 plan must record one of the two options explicitly. Without it, sub-drops 1.0b and 1.1 will independently choose differently and Phase 2 1.8 will discover the type-identity mismatch at compile time.

### E2 — `latestVersionFilter` + `openVersionEnd` constant: DQL primitive used across 1.1 + 1.2, missing from 1.0 (BLOCKER, same family as D1)

- **Severity:** blocker. Same family as D1 (DQL filter primitives consolidated to 1.0 to avoid N-way duplication across service domains). PLAN.md 1.0 enumerates 7 DQL primitives but misses `latestVersionFilter` — which is reached by `keywordSearchQuery` (1.1 search), `buildVectorSearchRoot` (1.1 search), AND `buildRepoListProjectFallbackQuery` (1.2 artifact). Same architectural pattern as the 7 enumerated primitives.
- **PLAN.md target:** sub-drop 1.0 (lines 60-68 — DQL filter primitives list); Notes N.9 lines 324-326 (DQL primitives walk).
- **Attack:** Hylla `hylla_node_full` on `internal/cli/keywordSearchQuery` returns `code.depends_on` including `joinFilterClauses`, `latestVersionFilter`, `repoScopeFilter`, `snapshotVersionFilter`, `core.ArtifactRef`. Of these 5, the L1 plan ports 4 to `internal/service/scope/` (`joinFilterClauses` + `repoScopeFilter` + `snapshotVersionFilter` per N.9 line 324, plus `core.ArtifactRef` is the module-boundary type) — **but `latestVersionFilter` is NOT in the 1.0 port list.**

  Hylla `hylla_node_full` on `internal/cli/latestVersionFilter` returns:
  - `callers` (4 production): `buildRepoListProjectFallbackQuery` (`mcp_queries.go`, called by `mcpServer.handleRepoList` — 1.2 artifact territory), `buildVectorSearchRoot` (`mcp_queries.go`, called by `mcpServer.executeVectorSearch` — 1.1 search), `keywordSearchQuery` (`mcp_queries.go`, called by `mcpServer.executeKeywordSearch` — 1.1 search), `snapshotVersionFilter` (a 1.0-ported primitive — actually no, `latestVersionFilter` is NOT called by `snapshotVersionFilter`; the calling relation goes the other way per the dep edges — but the inverse query confirms shared usage across 1.0 + 1.1 + 1.2).
  - `code.depends_on`: `[openVersionEnd]` (a const in `mcp_queries.go`, value used in DQL expression).

  Same architectural pattern as the 7 DQL primitives 1.0 ports. PLAN.md N.1 line 212 says: "The DQL filter primitives (`joinFilterClauses`, `repoBranchFilter`, etc.) port for the same reason: they're shared by 1.1 search, 1.2 artifact, 1.3 refs, 1.4 nav, 1.5 node, 1.6 run — consolidation in `scope` (the only place every service can DRY-import) avoids the per-service-package duplication that Phase 2 1.8 would otherwise need to delete N times." `latestVersionFilter` matches the same criterion (shared by 1.1 + 1.2) but is missing.

  Without porting `latestVersionFilter` to 1.0:

  - **(i)** 1.1 search ports `latestVersionFilter` into `internal/service/search/`, 1.2 artifact ports a duplicate into `internal/service/artifact/`. Phase 2 1.8 has 2 duplicate definitions to delete (vs the consolidated-to-1.0 alternative which has 1). Plus the original in `mcp_queries.go` (3 deletions instead of 1).
  - **(ii)** 1.1 search ports it; 1.2 artifact imports `internal/service/search` for one DQL helper. `internal/service/search` is NOT designed as a utility package (it's a typed-service package with DI surface) — importing it from 1.2 artifact for one helper crosses the typed-service vs utility boundary that R2.5 / N.1 line 210 explicitly carved out.
  - **(iii)** Both services keep calling the original `internal/cli/latestVersionFilter` after the rewire — but 1.8 deletes the rewired sites and the original; the deletion order forces a compile break unless the helper is moved.

  Same root-cause failure mode as D1 (D1 found the traversal-filter assembler family that 1.0 originally missed; this finding finds the version-filter helper family that the same walk continued to miss because `latestVersionFilter` is reached only via `keywordSearchQuery`'s deps and `buildVectorSearchRoot`'s deps — neither of which were among the round-4 named-seed symbols).

  Plus `openVersionEnd` (the const dep of `latestVersionFilter`) MUST move with it — same story as D1's traversal-scope constants and E1's `searchSource` type. PLAN.md mentions neither.

- **Evidence:**
  - `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/keywordSearchQuery` — `code.depends_on` includes `latestVersionFilter`.
  - `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/buildVectorSearchRoot` — `code.depends_on` includes `latestVersionFilter` + `vectorSearchCandidateLimit` (E3 below).
  - `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/latestVersionFilter` — `code.depends_on: [openVersionEnd]`; `callers` (4 production): `buildRepoListProjectFallbackQuery`, `buildVectorSearchRoot`, `keywordSearchQuery`, `snapshotVersionFilter` (the snapshotVersionFilter caller surfaces in the test set via `TestSnapshotVersionFilter`; in the production set the 3 unique callers are `buildRepoListProjectFallbackQuery` + `buildVectorSearchRoot` + `keywordSearchQuery`).
  - `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/buildRepoListProjectFallbackQuery` — `code.depends_on: [latestVersionFilter]`; `callers`: `mcpServer.handleRepoList` (1.2 artifact territory).
  - `hylla_node_full` on `github.com/evanmschultz/hylla/internal/cli/buildRepoOverviewQuery` — `code.depends_on` includes `joinFilterClauses` + `repoBranchFilter` + `repoRefValue` + `repoScopeFilter` + `snapshotVersionFilter` + `indentForNestedField` (E4 below). Note: `latestVersionFilter` is NOT in `buildRepoOverviewQuery`'s deps directly — but the OTHER artifact-side query `buildRepoListProjectFallbackQuery` does use it.
  - PLAN.md 1.0 lines 60-68 enumerate exactly 7 DQL primitives: `joinFilterClauses`, `repoBranchFilter`, `rootNodeFilter`, `snapshotVersionFilter`, `sourceScopeFilter`, `repoScopeFilter`, `repoRefValue`. `latestVersionFilter` is the 8th, missing.
  - PLAN.md N.9 line 324 explicitly enumerates `joinFilterClauses.callers` ("11 production: `buildRepoOverviewQuery`, `buildVectorSearchRoot`, `inboundPackageTraversalFilter`, `keywordSearchQuery`, `navTraversalFilter`, `queryLogicalNodesByIDs`, `queryLogicalNodesByScalarMatch`, `repoScopeFilter`, `rootNodeFilter`, `searchModeFilter`, `traversalFilter`"). The walk records the callers but the dual walk on each caller's `code.depends_on` (which would surface `latestVersionFilter`) was not done — exactly the methodological gap round 3 → round 4 was supposed to close.
- **Status:** Unmitigated. Same fix template as D1.
- **Required revision:**
  - **R4.2**: PLAN.md 1.0 scope — add `latestVersionFilter` to the DQL filter primitives list (becomes the 8th primitive). Add `openVersionEnd` (the const dep) to the constants list. Both port to `internal/service/scope/` as `scope.LatestVersionFilter` and `scope.OpenVersionEnd`. PLAN.md 1.1 search scope (line 104) updates the import list to add `LatestVersionFilter` (used by `keywordSearchQuery`, `buildVectorSearchRoot`). PLAN.md 1.2 artifact scope (line 113) updates the import list to add `LatestVersionFilter` (used by `buildRepoListProjectFallbackQuery`). PLAN.md 1.8 deletion list (line 173) adds `latestVersionFilter` + `openVersionEnd` to the duplicate-delete clause.
  - **R4.3**: PLAN.md N.9 — extend the bidirectional walk methodology note to require dual walks on EVERY caller's `code.depends_on` (not just the seed symbol's own deps). The round-4 walk caught the 7 enumerated DQL primitives but not the 8th because the walk depth bottomed out at the immediate `joinFilterClauses` caller list and never continued through each caller's own deps.

### E3 — `vectorSearchCandidateLimit` missing from 1.1 search scope (MINOR, single-domain)

- **Severity:** minor. Same propagation-orphan family but consumed by ONE service domain (1.1 search), so the L2 sub-planner under 1.1 can absorb it inside the domain's own port set without forcing a 1.0 expansion.
- **PLAN.md target:** sub-drop 1.1 (line 104).
- **Attack:** Hylla `hylla_node_full` on `internal/cli/buildVectorSearchRoot` returns `code.depends_on` including `vectorSearchCandidateLimit` (a helper in `mcp_queries.go` that adjusts the candidate limit for ANN oversampling). PLAN.md 1.1 line 104 enumerates many helpers but NOT `vectorSearchCandidateLimit`. The L2 sub-planner walking `buildVectorSearchRoot` will discover it. The fix is local (port to `internal/service/search/` alongside `buildVectorSearchRoot`), so this doesn't require a 1.0 surface expansion. Recording for L2 awareness.
- **Evidence:** `hylla_node_full` on `internal/cli/buildVectorSearchRoot` — `deps_project` includes `vectorSearchCandidateLimit`. PLAN.md 1.1 line 104's enumeration does not contain it.
- **Status:** Unmitigated, but L2-fixable. Add to 1.1's scope or leave as L2-discovery.
- **Required revision:**
  - **R4.4**: PLAN.md 1.1 scope (line 104) — add `vectorSearchCandidateLimit` to the explicit helper list, OR add a Notes-line acknowledging that 1.1's L2 sub-planner will walk `buildVectorSearchRoot`'s closed transitive deps and pull in any additional search-domain helpers like `vectorSearchCandidateLimit`. Either is acceptable; the explicit add reduces L2 surprise.

### E4 — `indentForNestedField` missing from 1.2 artifact scope (MINOR, single-domain)

- **Severity:** minor. Same family as E3 — single-domain consumer, L2-absorbable.
- **PLAN.md target:** sub-drop 1.2 (line 113).
- **Attack:** Hylla `hylla_node_full` on `internal/cli/buildRepoOverviewQuery` returns `code.depends_on` including `indentForNestedField` (a `mcp_queries.go` helper for DQL nested-field indentation). PLAN.md 1.2 line 113 enumerates `buildRepoOverviewQuery` but does not list its sub-helpers. Same fix-template as E3.
- **Evidence:** `hylla_node_full` on `internal/cli/buildRepoOverviewQuery` — `deps_project` includes `indentForNestedField`. PLAN.md 1.2 line 113 names only `buildRepoOverviewQuery`, no sub-helpers.
- **Status:** Unmitigated, L2-fixable.
- **Required revision:**
  - **R4.5**: PLAN.md 1.2 scope (line 113) — add `indentForNestedField` explicitly OR rely on L2 walk-discovery. Same disposition as E3.

### E5 — Methodological note for round-4 walk completeness

- **Severity:** documentation / reflection.
- **Attack:** PLAN.md N.9 line 324 records the bidirectional walk on `joinFilterClauses` returning 11 production callers. The walk enumerates the callers but does NOT record the dual walk on each caller's `code.depends_on` — exactly the failure mode E2 surfaces. The methodology generalization N.7.i (line 273) names the directive ("walk BIDIRECTIONALLY (callers + deps) from EVERY symbol the L1 plan touches") but the actual walks recorded in N.9 (lines 313-336) cover the planner-named seed symbols + 1-deep transitive expansion — not the recursive closure.
- **Evidence:** Compare PLAN.md N.9 line 324 (records `joinFilterClauses.callers` as 11) vs line 321 (records `traversalFilter.code.depends_on` as 5 + `traversalFilter.callers` as 3). The walks ARE bidirectional on the seed symbols, but the recursion stops at depth 1 — the discovered callers are not themselves walked for their own deps. E2 lives at depth-2 (`joinFilterClauses → keywordSearchQuery → latestVersionFilter`).
- **Status:** Acknowledged. Round 5 isn't the answer (per the cycle-break verdict — see §3 below); the L2 sub-planner brief carries the recursive-walk obligation.
- **Required revision:**
  - **R4.6**: PLAN.md N.7.j (new) — "Round-4 cycle-break verdict: structural failure mode confirmed. The L1 plan cannot fully enumerate every transitive symbol via Hylla without unbounded recursion. Each Phase 1 sub-drop's L2 sub-planner brief MUST carry forward: 'Walk the closed transitive call-graph from every helper / type / constant / function in this sub-drop's scope, recursively, terminating only at module-boundary types (`core.*`, `ports.*`, stdlib) OR at an enumerated cross-sub-drop reference. Pull any newly-discovered transitive deps into the sub-drop's port list before authoring builders. If a transitive dep is consumed by another sub-drop too, escalate back to L1 via planner-edits-in-place per `AGENT_CASCADE_DESIGN.md §6`.'"

## Required attacks

| Attack | Result |
|---|---|
| Missing `blocked_by` between shared-file/package siblings | **No new failure here.** TOML row 1.8 covers all Phase 1b → 1.8 edges; row 1.9 covers Phase 1b + 1.8 → 1.9; row 1.10 covers 1.7 + 1.8 + 1.9 → 1.10. Phase 1a (1.0, 1.0b) parallel — no `blocked_by` between them, both leaf precursors. **E1+E2 do NOT introduce new edges; they expand existing port footprints.** |
| Cycles in `blocked_by` | **None.** Walked the 12-node graph fresh: `{1.0, 1.0b}` (parallel) → `{1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7}` (each blocked_by `[1.0, 1.0b]`) → `1.8` (blocked_by `[1.1..1.7]`) → `1.9` (blocked_by `[1.1..1.6, 1.8]`) → `1.10` (blocked_by `[1.7, 1.8, 1.9]`). Acyclic ✓ (matches R3 confirmation, with 1.0b added in parallel to 1.0). |
| `_BLOCKERS.toml` / PLAN.md drift | **D5 fix verified.** TOML lines 21-26 add the C-label legend; row 1.8 reason cites C3 + C2 correctly per PLAN.md N.9. **NEW R4 drift check:** TOML row 1.0b is implicit (no entry per leaf-precursor convention) — PLAN.md N.5 line 245 documents this explicitly ("1.0b has no blocker entry — leaf precursor — Phase 1a, parallel with 1.0"). Consistent ✓. **NEW R4 finding:** the 12-sub-drop count (1.0 + 1.0b + 1.1-1.7 + 1.8-1.10) is recorded in PLAN.md line 41 + N.5 line 244 + TOML lines 12, 18 — all coherent. ✓ |

## Memory + adjacent

- **v1/v2 leak.** Read full PLAN.md (post-R3 revision). No `v1`/`v2`/`version 1`/`version 2` patterns. (`DGraph v25` in CLAUDE.md tech stack is unrelated.) Clean. ✓
- **§8 LOCKED leak.** Re-scanned PLAN.md for tier names (`scoped-read` / `scoped-edit` / `full`), transport flags (`--transport=stdio` / `streamablehttp`), tool-allowlist flags (`--allow-tools=*`), capability flags (`--allow-mutation` / `--allow-ingest`), shadow flags (`--shadow-*`), mutation tools (`hylla.graph_edit.*` / `hylla.shadow.*`), env-var overrides (`HYLLA_SCOPE_*`), `MCPInstanceConfig`. Zero matches. (`HYLLA_TUI_VHS=1` in N.4 is a verification env var, not a §8 axis.) Clean. ✓
- **DROP_2 cross-impact.** PLAN.md scope (line 16) + N.3 invariant explicitly forbid behavior change. The E-findings stay within Drop 1's pure-refactor framing. None push axis decisions into Drop 2. ✓

## Cycle-break verdict

The methodological directive (bidirectional walk per N.9 round-4 expansion) **partially worked**. It correctly closed D1 (constants + traversal-filter assemblers), D2 (`dgraph_start.go`), D3 (normalize package), D4 (caller-count typo), D5 (TOML labels). It **partially failed** on a SUBTLER axis: the bidirectional walk recursion bottomed out at depth-1 transitive expansion. E2 (`latestVersionFilter`) lives at depth-2 (`joinFilterClauses.callers → keywordSearchQuery.code.depends_on → latestVersionFilter`). E1 (`searchSource`) lives at depth-1 but on the `code.depends_on` axis from a constant — Hylla's `defines_value_of` predicate makes this surface immediate, but the walk apparently filtered it out.

**Per the spawn brief: when round 4 surfaces another propagation orphan of the same family, the failure mode is structural and the orchestrator should consider accepting residuals as L2 escalations rather than spawning round 5.** The pattern (rounds 1-4: each closes the named misses, each surfaces a new transitive-dep miss) is the Hylla snapshot's per-symbol view interacting with an L1-vs-L2 boundary issue: at L1, the planner walks symbol-by-symbol and depth-by-depth; the closure is unbounded for any non-trivial refactor; round-by-round the walk depth grows but never quite catches the next-level-down.

**The L2 sub-planner has direct read access to the full file content.** Each Phase 1b sub-drop's L2 walk on the live tree (gopls / Read / Hylla) catches transitive deps that the L1 plan's symbol-by-symbol walk misses. The cost: each Phase 1b sub-planner spends extra cycles on its own walk; the benefit: no further round-N at L1.

**Recommended path:**

1. **Apply E1 + E2 fixes inline** to PLAN.md 1.0b and 1.0 (small text-edits; locks the architectural decision before L2 spawn). E3 + E4 can be either inlined into 1.1 / 1.2 explicitly OR deferred to L2 with the N.7.j obligation.
2. **Add Notes N.7.j** (per R4.6 above) recording the round-4 cycle-break verdict + L2 walk obligation.
3. **Descend to Phase 3** (discuss + cleanup, then plan-QA verifies the inline fix) — do NOT spawn round 5.
4. Each Phase 1b sub-planner brief at Phase 1.2 of its own sub-drop carries the "walk closed transitive deps before authoring; escalate cross-sub-drop misses back to L1" obligation.

If a Phase 1b sub-planner discovers a 5th-tier propagation orphan (E1+E2's depth-2 recursion was missed at L1; the sub-planner could find a depth-3+ miss), the planner-edits-in-place mechanism per `AGENT_CASCADE_DESIGN.md §6` handles it without forcing another L1 round.

## Hylla Feedback

Round-4 evidence-gathering was carried entirely by `hylla_node_full`. Two frictions:

- **Query**: `hylla_node_full node_id="github.com/evanmschultz/hylla/internal/cli/searchSourceKeyword" artifact_ref="github.com/evanmschultz/hylla@main"`. **Worked first try** — the constant's `code.depends_on` field returned the type alias cleanly. Hylla's `dependency_relations_project` JSON for the constant returned `{"github.com/evanmschultz/hylla/internal/cli/searchSource":["uses_type"]}` — explicitly recording the type relationship. Useful detail. **No miss.**

- **Query**: `hylla_node_full node_id="github.com/evanmschultz/hylla/internal/cli/joinFilterClauses"`. **Worked first try** — caller list returned 11 production sites cleanly. No miss.

- **Query**: `hylla_node_full node_id="github.com/evanmschultz/hylla/internal/cli/keywordSearchQuery"`. **Worked first try** — the response includes `latestVersionFilter` in `code.depends_on` AND in the `dependency_relations_project` JSON as `{"github.com/evanmschultz/hylla/internal/cli/latestVersionFilter":["calls"]}`. **The data is in Hylla; the planner's walk just didn't recurse to it.** No Hylla miss; this is a planner-walk-completeness issue, not a Hylla data issue.

- **Ergonomic (not a bug):** the response's `important_comments` field on `latestVersionFilter` carried the docstring's contextual note ("Legacy rows may still only carry version_* intervals, so overview/search/traversal queries keep a compatibility fallback until the DB is fully rebuilt") which is exactly the kind of design-context information that would be load-bearing for an L2 sub-planner deciding the helper's port destination. Praise: this is genuinely useful.

- **Ergonomic gripe (mild)**: `hylla_node_full`'s response shape for type-aliased constants carries both `code.depends_on: [searchSource]` AND `defines_value_of: [searchSource]` — the latter is almost-redundant (same node), and a reader has to know the difference between `code.depends_on` (the constant USES the type) and `defines_value_of` (the constant DEFINES a VALUE OF the type). The Dgraph predicate model is technically precise but consumers would benefit from a single `type_of` predicate that surfaces the type relationship in one place. **Suggestion**: add a `type_of_id` field on constants (and on struct fields) that resolves to the canonical type ID, alongside the existing predicates. Today the consumer has to either (a) walk `code.depends_on` and filter for `block_kind: type_alias|struct|interface`, or (b) read `defines_value_of` — neither is obvious from the tool description.

Otherwise `hylla_node_full` carried this round's review cleanly. No fallback to LSP / Read needed.
