# Drop 1 — PLAN-QA Falsification — Round 2

**Verdict:** fail
**Reviewed plan:** PLAN.md (post-qa-round-1 revision, 2026-05-09)
**Round-1 reference:** PLAN_QA_FALSIFICATION.md (FAIL, 4 unmitigated: A1, A2, A3, A14)

Round 2 surfaces 4 new BLOCKER / MAJOR counterexamples (B1-B4), all of the same family round-1 A1 surfaced — the planner's helper-extraction sweep is scoped too narrowly and misses transitive private deps that cross file boundaries inside `internal/cli`. Two round-1 unmitigated findings (A1, A2/F1) close at the surface level only — the new B-family attacks are direct extensions of the same root cause.

## New attacks (round 2)

### B1 — Sub-drop 1.0's helper sweep misses `parseArtifactRef` (transitive dep in `mcp_queries.go`)

- **Severity:** blocker
- **PLAN.md target:** sub-drop 1.0 (line 36); Notes N.1 (line 141, A1 resolution claim)
- **Attack:** Sub-drop 1.0 promises to extract `ParseScopedRepoRef` and `ParseOptionalRepoRef` into `internal/service/scope/` so Phase 1b (1.1-1.7) can compile in isolation. The scope text says: *"Sub-planner walks each helper's transitive dependencies inside `internal/cli/mcp_tools.go` / `internal/cli/mcp_nav.go` and pulls any other strictly-private helpers required for the four exported functions to compile in isolation."*

  Hylla evidence directly disproves the "inside `mcp_tools.go` / `mcp_nav.go`" framing:
  - `parseScopedRepoRef` body (`mcp_tools.go`) calls `parseOptionalRepoRef`.
  - `parseOptionalRepoRef` body (`mcp_tools.go`) calls `parseArtifactRef`.
  - `parseArtifactRef` is defined in **`internal/cli/mcp_queries.go`**, NOT in `mcp_tools.go` or `mcp_nav.go` (verified via `hylla_node_full` on `parseOptionalRepoRef.code.depends_on` — points at `internal/cli/parseArtifactRef@internal/cli/mcp_queries.go`).
  - The full transitive closure of "what `ParseScopedRepoRef` needs to compile in isolation" therefore reaches `mcp_queries.go`.

  The 1.0 sub-planner brief, taken literally, will inspect only `mcp_tools.go` + `mcp_nav.go`, see `parseOptionalRepoRef` calling `parseArtifactRef`, fail to find `parseArtifactRef` in either named file, and either (a) assume it's a stdlib symbol and crash at build time, or (b) silently widen its sweep to `mcp_queries.go` (footprint expansion not declared in 1.0's `Paths`), or (c) duplicate `parseArtifactRef` into `internal/service/scope/` without realizing it already lives in the package being refactored. Each of (a)/(b)/(c) breaks a different invariant the round-1 A1 fix was supposed to close.

  This is the SAME root cause as round-1 A1: the planner did the helper-search sweep against named files, not against the actual call graph. The A1 fix added sub-drop 1.0 but did not generalize the sweep.

- **Evidence:**
  - `parseScopedRepoRef` content (Hylla `hylla_node_full`): `func parseScopedRepoRef(repoRefValue string, branchValue string) (core.ArtifactRef, error) { repoRef, err := parseOptionalRepoRef(repoRefValue); ... }` — confirms `parseOptionalRepoRef` is reached.
  - `parseOptionalRepoRef` content (Hylla `hylla_node_full`): `func parseOptionalRepoRef(value string) (core.ArtifactRef, error) { ... return parseArtifactRef(value) }` — confirms `parseArtifactRef` is reached.
  - `parseArtifactRef.file_path = "internal/cli/mcp_queries.go"` (Hylla `hylla_node_full`) — NOT in either of the two named files in 1.0's scope text.
  - PLAN.md 1.0 line 36: scope is restricted to "inside `internal/cli/mcp_tools.go` / `internal/cli/mcp_nav.go`".
- **Status:** Unmitigated.
- **Required revision:** Either (i) extend 1.0's scope text to "inside `mcp_tools.go`, `mcp_nav.go`, and any file the call graph reaches" + add `internal/cli/mcp_queries.go` to a read-only-reference list; OR (ii) explicitly enumerate `parseArtifactRef` (alongside the four named exports) as the fifth helper that 1.0 ports into `internal/service/scope/` as `ParseArtifactRef`. Notes N.1 + N.2 must be updated accordingly so 1.0's footprint is closed under the call graph, not just under file-name.

### B2 — Sub-drop 1.3's `mcp_refs.go` helper extraction is missing the package-level constants `traversalScopeArtifact` / `traversalScopeGlobal`

- **Severity:** major
- **PLAN.md target:** sub-drop 1.3 (line 63); sub-drop 1.0 (line 36); Notes N.8
- **Attack:** Sub-drop 1.3's scope says it copies `defaultReferenceTraversalScope` (and 7 sibling refs helpers) from `internal/cli/mcp_refs.go` into `internal/service/refs/`. The function body reads two package-level `const` declarations:

  ```go
  func defaultReferenceTraversalScope(nodeType string, direction string) string {
      if strings.EqualFold(strings.TrimSpace(direction), "inbound") && strings.EqualFold(strings.TrimSpace(nodeType), "package") {
          return traversalScopeGlobal
      }
      return traversalScopeArtifact
  }
  ```

  `traversalScopeArtifact` and `traversalScopeGlobal` are defined in `internal/cli/mcp_tools.go` (verified via `hylla_search_keyword` — both rows show `block_kind: const, file_path: internal/cli/mcp_tools.go, parent_id: internal/cli`). They are NOT in `internal/service/scope/` per 1.0's scope text (1.0 only extracts the four exported functions). They are NOT in `mcp_refs.go` itself, so 1.3 can't pick them up by copying the file.

  When 1.3's L2 builder tries to compile `internal/service/refs/`, `defaultReferenceTraversalScope` will fail to find both constants. The sub-planner has three options, all of which break a sibling invariant:
  - Duplicate the constants into `internal/service/refs/` (DRY violation; the constants are shared with `internal/service/nav/` per `traversalScope*` usage in `mcp_logical_traversal.go`-shaped code, so 1.4 will duplicate them too).
  - Extend 1.0's scope to absorb the constants (PLAN.md doesn't direct this; sub-planner has no authority to amend a sibling sub-drop's scope at L2).
  - Import `internal/cli` from `internal/service/refs/` (forbidden by hexagonal architecture, per round-1 A1 §iii).

  Same root cause as B1 + round-1 A1: the helper sweep was done against function names, not against the symbol table of the file being copied. The constants are private symbols `mcp_refs.go` reads from `mcp_tools.go`, and they're invisible to `parseScopedRepoRef`/`parseOptionalRepoRef`/`stringField`/`boolField` (the four functions A1's option α targeted), so they were missed.

- **Evidence:**
  - `defaultReferenceTraversalScope.code.depends_on` (Hylla `hylla_node_full`): `traversalScopeArtifact`, `traversalScopeGlobal` — both in `internal/cli/mcp_tools.go`, both `block_kind: const`.
  - `hylla_search_keyword query="traversalScopeArtifact traversalScopeGlobal traversalScopeSource"` — three siblings: `traversalScopeGlobal`, `traversalScopeSource`, `traversalScopeArtifact`, all in `mcp_tools.go`.
  - `normalizeTraversalScope` (in `mcp_tools.go`) and `traversalFilter` / `navTraversalFilter` (in `mcp_queries.go`) almost certainly read the same constants — meaning 1.4's `internal/service/nav/` will also need them, and an unspecified shared sub-drop has to own the constants.
- **Status:** Unmitigated.
- **Required revision:** Either (i) extend sub-drop 1.0's scope to absorb the `traversalScope*` constants alongside the helper functions (rename to "scope helpers + scope constants"); OR (ii) carve out a new sub-drop 1.0a or expand 1.0 to cover ALL package-level shared symbols the Phase 1b sub-drops will touch. Path (i) is cheaper. Either way, Notes N.1 / N.2 must list the constants explicitly so the round-3 sub-planners don't repeat the miss.

### B3 — `internal/cli/mcp_types.go` is in NO sub-drop's `Paths` despite being the canonical home of every MCP arg struct

- **Severity:** blocker
- **PLAN.md target:** sub-drops 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.8, 1.10; Notes N.8 (~5000 lines surface claim)
- **Attack:** PLAN.md sub-drop 1.8's `Paths (expected)` enumerates exactly five MCP-side handler files plus their helpers (`mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`, `mcp_refs.go`, `mcp_nav.go`) and the dispatch surface. **`internal/cli/mcp_types.go` is not in 1.8's paths or in any other sub-drop's paths.** Notes N.8 ("Corrected MCP-side line-total surface") explicitly recomputes the surface as 4724 + 121 (`mcp_refs.go`) + 155 (`mcp_nav.go`) = ~5000 lines, but does NOT add `mcp_types.go` (172 lines).

  Read of `internal/cli/mcp_types.go` confirms it carries every MCP arg struct: `dqlQueryArgs`, `repoOverviewArgs`, `repoMetadataArgs`, `repoListArgs`, `runListArgs`, `runGetArgs`, `searchArgs`, `keywordSearchArgs`, `vectorSearchArgs`, `findReferencesArgs`, `graphNavArgs`, `nodeFullArgs` (implied; immediately past the read window), `ingestArgs` (verified via `hylla_search_keyword` — `block_kind: struct, file_path: internal/cli/mcp_types.go`).

  These structs are how every MCP handler decodes its `mcp.CallToolRequest.Params.Arguments` map into typed Go values BEFORE forwarding to a typed service. Phase 1 sub-drops 1.1-1.7 can ignore them (they author fresh service-side request types, not MCP wire types) — that's fine. But **Phase 2 sub-drop 1.8 cannot** rewire MCP handlers without knowing how the args flow:
  - If 1.8 keeps the structs, they survive in `mcp_types.go` as MCP-decode types (handler bodies decode into `searchArgs`, then construct `service.SearchRequest` from the args, then call `service.Search`). `mcp_types.go` shrinks but does not vanish — and it IS edited (any field that was used by post-decode logic moved into `internal/service/search` becomes dead in the struct).
  - If 1.8 deletes the structs (handlers decode straight into `service.*Request`), `mcp_types.go` is fully deleted in 1.8.

  Either way, 1.8's footprint includes `mcp_types.go`. Sub-drop 1.10's scope ALSO references `ingestArgs` directly: *"Adapt `inspect_runtime_sync.go`'s `externalInspectTitleFromMCPArgs(args ingestArgs)` translator to the new ingest-service request type"* — so `mcp_types.go` (where `ingestArgs` lives) is in 1.10's footprint as well, OR 1.10 needs to know that 1.8 already removed `ingestArgs`. This is exactly the cross-sub-drop coupling that PLAN.md `Paths` is supposed to surface.

  Cross-check against PLAN.md's own A2/F1 closure logic (Notes N.8): the rule was *"sub-drops 1.3 / 1.4 / 1.8 `Paths` fields explicitly cover the `mcp_refs.go` / `mcp_nav.go` files"*. Same rule applies to `mcp_types.go`: 1.8 (and possibly 1.10) `Paths` MUST cover it. Round-1 A2 closure was incomplete — it caught the two files in `wc -l` distance but not the third file in symbol-graph distance.

- **Evidence:**
  - Read of `internal/cli/mcp_types.go` (172 lines) — confirms every MCP arg struct lives there.
  - Hylla `hylla_search_keyword query="externalInspectTitleFromMCPArgs ingestArgs"` — `ingestArgs` row: `file_path: internal/cli/mcp_types.go`. NOT in `mcp_ingest.go`.
  - Hylla `hylla_refs_find` for `ingestArgs` — 14 inbound callers including `mcpServer.runIngest` (`mcp_ingest.go`), `externalInspectTitleFromMCPArgs` (`inspect_runtime_sync.go`), `ingestFixtureRepo` (`mcp_multigraph_integration_test.go`), and 11 production tests (`mcp_ingest_test.go`).
  - PLAN.md sub-drop 1.8 line 109 (`Paths`) — does NOT list `mcp_types.go`.
  - PLAN.md sub-drop 1.10 line 127 (`Paths`) — does NOT list `mcp_types.go` despite scope explicitly naming `ingestArgs`.
  - PLAN.md Notes N.8 — line-total math omits `mcp_types.go` (172 lines); the corrected total is ~5172 lines, not ~5000.
- **Status:** Unmitigated.
- **Required revision:** Add `internal/cli/mcp_types.go` to sub-drop 1.8's `Paths (expected)` (the file IS edited or deleted by 1.8 either way). If 1.10 retains `ingestArgs` references after 1.8 closes, add `mcp_types.go` to 1.10's `Paths` too — otherwise document in 1.10 that 1.8 has already removed `ingestArgs` so 1.10's footprint is `inspect_runtime_sync.go` only. Notes N.8's line-total math: 4724 + 121 + 155 + 172 = **~5172 lines** of MCP-side surface, not ~5000. The phrasing "minor counting drift" in Notes N.8 is no longer accurate; another file is in scope.

### B4 — Sub-drop 1.7's `Paths` missing `internal/cli/mcp_types.go` despite ingest-arg parsing dependency

- **Severity:** major (subset / sibling of B3 but specific to 1.7's design surface)
- **PLAN.md target:** sub-drop 1.7 (line 100); Notes N.7.e
- **Attack:** Sub-drop 1.7 is supposed to design ONE typed service surface that the MCP `hylla.ingest` handler AND the CLI `runInspect` / `runUpdate` paths all consume. The MCP side's argv shape is `ingestArgs` (defined in `mcp_types.go`); the CLI side's flag shape is `inspectOptions` / `updateOptions` (defined in `inspect.go` / `update.go`). 1.7's scope text walks straight into the merge problem (per N.7.e: *"merge of MCP `ingestArgs` argv shape with CLI `inspectOptions` / `updateOptions` flag shapes"*) — but 1.7's `Paths (expected)` says only `internal/service/ingest/**`. The L2 sub-planner cannot do its design work without reading `mcp_types.go` to see `ingestArgs`. PLAN.md doesn't list it as even a read-only reference.

  N.7.e (the cascade-recursion authorization) further compounds this: it tells the L2 planner the merge is "the highest-risk design surface in Drop 1." But it does not tell the L2 planner where to look for `ingestArgs`. A planner that searches `mcp_ingest.go` for `ingestArgs` will miss the struct entirely (it's referenced there but defined elsewhere) — exactly the same Hylla-search-miss pattern as round-1 A1.

- **Evidence:**
  - PLAN.md 1.7 line 100: `Paths (expected): internal/service/ingest/** (new dir only).`
  - PLAN.md 1.7 line 99 (scope): explicitly references `inspectOptions` / `updateOptions` (where? — they're in `internal/cli/inspect.go` / `internal/cli/update.go`, not enumerated as read-only).
  - PLAN.md N.7.e line 186: explicitly references `ingestArgs` (where? — `internal/cli/mcp_types.go`, not enumerated as read-only).
  - Hylla `ingestArgs.file_path = "internal/cli/mcp_types.go"`.
- **Status:** Unmitigated.
- **Required revision:** Add a "Read-only references for design" sub-bullet to sub-drop 1.7's row enumerating `internal/cli/mcp_types.go` (for `ingestArgs`), `internal/cli/mcp_ingest.go` (for handler logic), `internal/cli/inspect.go` (for `inspectOptions` + `runInspect`), `internal/cli/update.go` (for `updateOptions` + `runUpdate`). These do NOT enter 1.7's write footprint (Phase 1 pure-additive holds), but they DO enter the L2 planner's design surface and the L2 builder's read surface. Mirror the same fix at sub-drop 1.10 for `mcp_types.go` (writable) and at 1.8 for `mcp_types.go` (writable).

### B5 — N.5's `_BLOCKERS.toml` shape claim about 1.0 is correct but 1.5 + 1.6 imports of `service/scope` are unverified by the planner

- **Severity:** minor (advisory)
- **PLAN.md target:** Notes N.5 (line 167); sub-drops 1.5 / 1.6 (lines 83, 91); `_BLOCKERS.toml` rows 41-48
- **Attack:** `_BLOCKERS.toml` rows 41-48 have 1.5 / 1.6 `blocked_by: ["1.0"]` with reason `"service/node imports internal/service/scope"` and `"service/run imports internal/service/scope"`. Sub-drops 1.5 / 1.6 each handle ONE handler family (`node.full` for 1.5; `run.list` + `run.get` for 1.6). Reading the corresponding handler bodies through Hylla:
  - `handleNodeFull` (`mcp_tools.go`) — confirmed caller of `parseScopedRepoRef`. 1.5 will need `service/scope`. ✓
  - `handleRunList` and `handleRunGet` (`mcp_tools.go`) — confirmed callers of `parseScopedRepoRef`. 1.6 will need `service/scope`. ✓
  But Hylla's `parseScopedRepoRef.callers` set lists 11 handlers all in `mcp_tools.go` plus `tuiService.SearchGraph` plus `resolveOptionalHistoryArtifactRef` — and `tuiService.SearchGraph` is sub-drop 1.9's territory, `resolveOptionalHistoryArtifactRef` is in `internal/cli/history.go`. The 1.0 sub-drop's deletion in 1.8 covers handler call sites + `tuiService.SearchGraph` + `resolveOptionalHistoryArtifactRef`, but the dependency is correctly declared via 1.9 `blocked_by 1.8` (1.9 inherits the rewire after 1.8 has consolidated the helper). No counterexample lands here — the chain is correct — but the pattern surfaces a weaker version of B1: the planner's verification of "which sub-drops depend on 1.0" was done by example (handlers in `mcp_tools.go`) not by exhaustive Hylla `callers` walk.
- **Evidence:** Hylla `parseScopedRepoRef` callers (12 total: 11 handlers in `mcp_tools.go` + `SearchGraph` + `resolveOptionalHistoryArtifactRef`).
- **Status:** Mitigated (chain is correct via transitive blockers; advisory only).

### B6 — Sub-drop sizing imbalance between 1.0 and 1.7 is acceptable given cascade recursion authorization

- **Severity:** —
- **PLAN.md target:** sub-drops 1.0 (line 32) vs 1.7 (line 95); Notes N.7.e (line 184)
- **Attack:** 1.0 (4 functions, ~80-100 LOC ported + tests) is dramatically smaller than 1.7 (977-line ingest extraction + arg-handling merge with `inspect.go` / `update.go`). Required-attack 9 asks whether the size disparity is a cascade-flow scheduling problem.

  Steel-man: cascade-recursion is the answer. 1.7's scope explicitly authorizes its L2 planner to decompose into sub-sub-drops per `AGENT_CASCADE_DESIGN.md §5`. That means 1.7 is NOT a single droplet — it's a sub-tree whose effective LOC matches whatever L3 droplets it emits. 1.0 is a leaf precursor; 1.7 is a sub-plan. They sit at the same L2 level only nominally. No counterexample lands.

  The size disparity ALSO has a positive scheduling property: 1.0's L2 builder finishes fast (small precursor), unblocking 1.1-1.7 quickly. The big work happens in parallel with 1.0 already done.
- **Evidence:** PLAN.md N.7.e line 186 (cascade recursion authorization); `AGENT_CASCADE_DESIGN.md §5` (recursive planner-calls-planner).
- **Status:** Mitigated.

### B7 — Round-2 DAG depth (3 levels) does NOT block parallel L2 sub-planner spawns

- **Severity:** —
- **PLAN.md target:** Planner phase split (line 24); Notes N.5 (line 167)
- **Attack:** Required-attack 12. Round-1 graph was effectively 2-level: (Phase 1 leaves) → (Phase 2 chain). Round-2 graph is 3-level: 1.0 → Phase 1b leaves → Phase 2 chain. Question: can the orchestrator spawn 1.0 and Phase 1b sub-planners concurrently?

  Per `WORKFLOW.md` Phase 1.2 spawning rule (cited in PLAN.md N.6): each sub-drop's L2 sub-planner reads the parent dir's PLAN.md + the sub-drop's own template + the SKETCH. The L2 sub-planner does NOT need 1.0's L2 builder to have finished; it only needs to know that `internal/service/scope/` will exist (which is declared in 1.0's PLAN.md row).

  But: Phase 1b's L2 BUILDERS need 1.0's L2 builder to have produced a usable `internal/service/scope/` package. The `_BLOCKERS.toml` rows 20-53 enforce this via `blocked_by: ["1.0"]` on each Phase 1b sub-drop — at the build phase, not the plan phase.

  Net: planning is parallelizable; building is serialized through 1.0. PLAN.md does not say this explicitly, but the inline blocker semantics are correct. WORKFLOW.md's Phase 1.2 sub-planner-spawn rule covers the parallelism window. No counterexample lands.

  However: a clarifying line in N.5 (or N.7.h) saying "1.0 and 1.1-1.7 L2 PLANNERS may spawn concurrently; their L2 BUILDERS serialize per `_BLOCKERS.toml`" would close the residual ambiguity for the orchestrator's spawn brief.
- **Evidence:** `WORKFLOW.md` Phase 1.2; PLAN.md N.5; `_BLOCKERS.toml` rows 20-53.
- **Status:** Mitigated (advisory clarification welcome but not blocking).

### B8 — `internal/service/scope/` package naming under hexagonal architecture: defensible

- **Severity:** —
- **PLAN.md target:** sub-drop 1.0 (line 32); Notes N.1 (parenthetical justification at line 26)
- **Attack:** Required-attack 6. The 1.0 sub-drop puts shared helpers under `internal/service/scope/`. The `service` directory is the new hexagonal-architecture service-layer root (per SKETCH §6.3). The shared helpers (`ParseScopedRepoRef`, etc.) are pure functions with no I/O — no DB, no MCP, no presentation. By strict hexagonal-architecture reading, pure utility functions belong in `internal/core/` (the domain layer), not in `internal/service/` (the use-case layer).

  Counterargument: SKETCH §6.3.4 says "One responsibility per package." The `scope` package has one responsibility: artifact-ref scope parsing. It does NOT belong with `internal/core/types.go` (`ArtifactRef`) because that's the type definition; `scope` is the parsing of strings INTO that type. Putting the parser next to the type would mean the type definition's package depends on `strings` / `fmt` (which `internal/core/types.go` does not today), or putting the parser into `internal/core` separately would create `internal/core/scope/` — which is also defensible.

  PLAN.md's own justification (line 26 parenthetical) cites SKETCH §4.6 calling these "scope helpers" + the practical consideration that all six sibling service packages will import from one place; placing scope under `internal/service/` keeps the import graph flat. This is a judgment call, not a design error. No counterexample lands.

  However: a sub-planner brief at 1.0's L2 spawn that explicitly says "scope is in `internal/service/scope/` because all six sibling Phase 1b service packages need it; alternative `internal/core/scope/` is rejected because pure-function utilities for service-layer parsers belong with the service layer, not the domain layer" would close the residual question for the L2 planner.
- **Evidence:** SKETCH §6.3.3 (hexagonal architecture); SKETCH §6.3.4 (one responsibility per package); SKETCH §4.6 (scope helpers).
- **Status:** Mitigated.

### B9 — §6.5 AC 6.5.1 wording with 8 packages instead of 7 needs one-line N.8 update

- **Severity:** minor (notes coherence)
- **PLAN.md target:** Notes (no AC 6.5.1 update); SKETCH §6.5.1 (referenced from sub-drops 1.1-1.7)
- **Attack:** Required-attack 7. SKETCH §6.5.1 says "7 service packages exist with package docstrings." Round-1 PLAN_QA_PROOF.md AC coverage table line 58 maps AC 6.5.1 to sub-drops 1.1-1.7 (each creates one of 7 packages). Round-2 added sub-drop 1.0 which creates `internal/service/scope/` — an EIGHTH package. Now: does AC 6.5.1's "7 service packages" become "8 service packages" or does `internal/service/scope/` not count as a "service package" for AC purposes?

  Two readings, both defensible:
  - **Strict reading**: 1.0 creates an eighth package, AC 6.5.1's "7" is now stale. PLAN.md Notes should record "post-A1 fix, AC 6.5.1's count became 7 service packages + 1 shared helper package = 8 total under `internal/service/`."
  - **Spirit reading**: AC 6.5.1's "7 service packages" means seven domain-aligned typed-service packages (search/artifact/refs/nav/node/run/ingest); `internal/service/scope/` is NOT a typed-service package — it's a utility package. AC 6.5.1 still passes with 7.

  Spirit reading is more defensible (1.0 doesn't define a `Service` type; SKETCH §6.5.2's "no `mcp-go` types in `internal/service/**` signatures" is what 1.0 is testing). But PLAN.md Notes does not pick a side. Sub-planner under 1.0 may be confused about whether its package needs a `Service` type and a typed API surface, OR whether it's a flat utility package with package-level functions.

- **Evidence:** SKETCH §6.5.1 (referenced via sub-drops); round-1 PLAN_QA_PROOF.md AC coverage table line 58.
- **Status:** Unmitigated (minor).
- **Required revision:** Add a one-line clarification to Notes N.8 (or new N.7.g) saying: "AC 6.5.1's 'seven service packages' refers to the seven domain-aligned typed-service packages created by 1.1-1.7. `internal/service/scope/` (created by 1.0) is a shared utility package, not a typed-service package; it is not subject to AC 6.5.1 / 6.5.2 / 6.5.3's typed-API requirements but IS subject to package docstring coverage."

### B10 — §8 LOCKED leak check: clean (re-verified post-revision)

- **Severity:** —
- **PLAN.md target:** all sub-drops + Notes
- **Attack:** Required-attack 10. Re-scanned the round-2 PLAN.md for §8 terms (tier names `scoped-read` / `scoped-edit` / `full`, transport flags `--transport=stdio`/`streamablehttp`, scope flags `--scope-*`, mutation tools `graph_edit.*`, env vars `HYLLA_*`, `MCPInstanceConfig`). Zero matches. The 1.0 addition is a Drop-1-internal restructuring that does not pull §8 axes forward. Clean.
- **Evidence:** PLAN.md round-2 read; no §8 terms appear.
- **Status:** Mitigated.

### B11 — Phase 1 pure-additive invariant survives 1.0 addition

- **Severity:** —
- **PLAN.md target:** Notes N.2 (line 147)
- **Attack:** Required-attack 11. Phase 1's "pure-additive" invariant says no sub-drop modifies any file under `internal/cli`. With 1.0 added: 1.0's `Paths` is `internal/service/scope/**` (new dir only). 1.1-1.7 still write only to `internal/service/<domain>/**`. None of 1.0-1.7 touches `internal/cli`. The invariant holds.

  Subtler attack: the round-1 falsification A1 issue forced `internal/service/scope/` into existence as a NEW package that 1.1-1.7 must import. This means 1.1-1.7 are no longer "pure-additive in isolation" — they depend on 1.0 having been built first. But N.2's invariant is "Phase 1 sub-drops do NOT modify `internal/cli`," not "Phase 1 sub-drops are mutually independent." 1.0 → 1.1-1.7 IS additive overall (additive to the codebase, additive to the import graph). The invariant survives.

- **Evidence:** PLAN.md N.2; sub-drop 1.0 line 35 (`Blocked by: —`); sub-drops 1.1-1.7 each `Blocked by: 1.0`.
- **Status:** Mitigated.

## Re-attack of round-1 unmitigated findings

| Finding | Genuinely closed? | Notes |
|---|---|---|
| **A1** (shared helpers no upstream home) | **Partially.** The 1.0 sub-drop addition resolves the foundational issue (Phase 1b sub-drops 1.1-1.7 now have a canonical home for `ParseScopedRepoRef` etc.). BUT the SAME root-cause sweep miss leaks into B1 (`parseArtifactRef` missed) and B2 (`traversalScope*` constants missed). The fix patched the surface symptom; the planner's helper-search methodology (named files, not call graph) was not generalized. Round-3 must verify B1 + B2 closure. |
| **A2 / F1** (`mcp_refs.go` / `mcp_nav.go` paths) | **Partially.** Both files now appear in sub-drops 1.3 / 1.4 (read-only) and 1.8 (write footprint), and Notes N.8 records the corrected line total. BUT B3 surfaces `mcp_types.go` as the THIRD missed file — same family, different file. The A2/F1 closure caught what `wc -l` would surface but not what symbol-graph traversal would surface. |
| **A3** (1.10 hedge resolution) | **Closed.** 1.10's `Paths (expected)` now explicitly says `inspect_runtime_sync.go` IS in the write footprint and `update_tui_adapter.go` is NOT, with read-of-file evidence. Independently verified: `inspect_runtime_sync.go` (595 lines) carries `externalInspectTitleFromMCPArgs(args ingestArgs)` (Hylla `hylla_search_keyword`) — confirms 1.10's IN claim. Read of `update_tui_adapter.go` (473 lines) confirms it routes through `internal/update.Service.PlanAllGroups` (`updatepkg`) — NOT through `internal/service/ingest`; confirms 1.10's OUT claim. 1.9's hedge ("`internal/cli/tui/` is OUT") similarly resolved by reading lines 5803-5950 of `tui_adapter.go` — every translator above an `invokeExplorerTool` call is a 5-15 line `args := map[string]any{...}` literal. The rewire deletes them inline; no helper file under `internal/cli/tui/` is needed. ✓ |
| **A14** (`mage check` UI evidence) | **Closed.** N.4's claim verified independently against `magefile.go`: `Check()` (line 471) → `runDeterministicChecks` (line 480) → Format/Vet/Lint/Fixtures/Tests/Coverage/Build (lines 743-791); `(UI).Golden()` (line 598) runs `go test ./internal/cli/tui -count=1 -run ^TestAppGolden_` — `TestAppGolden_*` are normal Go tests with no env gate, so they run transitively under `mage check`'s `go test ./...` invocation. `(UI).VHS()` (line 611) runs `go test ./internal/cli/tui -run TestTUIVHS_`; the VHS scenarios have explicit env-gating (Hylla `vhsEnabledEnv` constant + `runVHSCase` function in `internal/cli/tui/vhs_test.go`) so they SKIP under `mage check`. Sub-drop 1.9's added `mage ui:vhs` step is therefore necessary and correct. ✓ |

## Required attacks

| Attack | Result |
|---|---|
| Missing `blocked_by` between shared-file/package siblings | **B3 lands.** `mcp_types.go` is a shared file across 1.7 (read), 1.8 (write), 1.10 (potential write). Currently NEITHER PLAN.md row lists it. `_BLOCKERS.toml` mirrors 1.10 `blocked_by 1.7,1.8,1.9` and 1.8 `blocked_by 1.1-1.7` — chain ordering through `internal/cli` package shared-package serialization is correct (1.8 → 1.10 ordering enforces serial access to `mcp_types.go`), so the runtime contention IS prevented by the chain. But the declarative `Paths` contract is broken: `mcp_types.go` should appear explicitly. Same family as round-1 A2/F1. **B4 lands.** 1.7 needs `mcp_types.go` as a read-only reference for design; not enumerated. |
| Cycles in `blocked_by` | **None.** Walked the 11-node graph: 1.0 (no blockers) → 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7 (each blocked_by 1.0) → 1.8 (blocked_by 1.1-1.7) → 1.9 (blocked_by 1.1-1.6, 1.8) → 1.10 (blocked_by 1.7, 1.8, 1.9). Acyclic ✓. |
| `_BLOCKERS.toml` / PLAN.md drift | **Clean.** Walked each `[[blockers]]` row vs PLAN.md `Blocked by:` bullet. 1.1-1.7 each `["1.0"]` ↔ `1.0` ✓. 1.8 `["1.1","1.2","1.3","1.4","1.5","1.6","1.7"]` ↔ matching ✓. 1.9 `["1.1","1.2","1.3","1.4","1.5","1.6","1.8"]` ↔ matching ✓. 1.10 `["1.7","1.8","1.9"]` ↔ matching ✓. 1.0 has no `[[blockers]]` row ↔ `Blocked by: —` in PLAN.md ✓. TOML reasons are consistent with PLAN.md scope sentences. No drift. |

## Verdict rationale

Round-2 verdict is **fail** because:
1. **B1 (BLOCKER)** — 1.0's helper sweep is restricted to `mcp_tools.go` + `mcp_nav.go` but `parseArtifactRef` (transitive dep of `parseOptionalRepoRef`) is in `mcp_queries.go`. Builder will hit a missing symbol at `mage checkPkg internal/service/scope` time.
2. **B3 (BLOCKER)** — `mcp_types.go` is in zero sub-drop's `Paths` despite being the canonical home of every MCP arg struct including `ingestArgs` (which 1.10's scope explicitly references). `Paths` is the L1 contract for sibling file-overlap detection per `AGENT_CASCADE_DESIGN.md §2.2`; missing `mcp_types.go` from 1.8's write footprint is an undeclared-edit hazard.
3. **B2 (MAJOR)** — `traversalScope*` constants in `mcp_tools.go` are needed by 1.3's `defaultReferenceTraversalScope` extraction; not in 1.0's scope; not in any other sub-drop's plan. Same cause as B1.
4. **B4 (MAJOR)** — 1.7's L2 design surface includes `ingestArgs` (`mcp_types.go`); not enumerated as read-only reference. L2 planner won't know where to look.
5. **A1 / A2 closure is partial** — round-1 fixes patched specific cases but did not generalize the underlying methodology (helper sweep against named files vs. against call graph + symbol graph).

Required revisions to clear round 2:
- **R2.1** — Sub-drop 1.0 scope text: replace "inside `internal/cli/mcp_tools.go` / `internal/cli/mcp_nav.go`" with "inside `internal/cli/{mcp_tools.go, mcp_nav.go, mcp_queries.go}` and any file the call graph reaches." Explicitly enumerate `parseArtifactRef` as the fifth helper to port (or add a Notes line saying 1.0 exports `ParseArtifactRef` alongside the four named).
- **R2.2** — Sub-drop 1.0 scope text + Notes N.1 / N.2: extend coverage to include `traversalScopeArtifact`, `traversalScopeGlobal`, and `traversalScopeSource` constants. Either land them in `internal/service/scope/` (preferred — they're scope-related) or create a sibling Phase 1a sub-drop 1.0a for them.
- **R2.3** — Sub-drop 1.8 `Paths`: add `internal/cli/mcp_types.go`. Notes N.8 line-total math: 4724 + 121 + 155 + 172 = ~5172 lines (not ~5000). Rephrase "minor counting drift" prose accordingly.
- **R2.4** — Sub-drop 1.7's row: add a "Read-only references for design" sub-bullet enumerating `internal/cli/{mcp_types.go, mcp_ingest.go, inspect.go, update.go}`. (1.7's WRITE footprint stays at `internal/service/ingest/**`; `mcp_types.go` is read-only here. The actual edit / deletion of `mcp_types.go` happens in 1.8.)
- **R2.5 (minor)** — Notes N.7 (or N.8): one-line clarification distinguishing `internal/service/scope/` (utility package, not subject to AC 6.5.1's typed-`Service` requirement) from the seven typed-service packages. Closes B9.

## Hylla Feedback

Hylla's `hylla_node_full` was the load-bearing tool for B1 / B2 / B4 (returned `code.depends_on` chain reaching files NOT named in PLAN.md). `hylla_search_keyword` for `traversalScope*` correctly surfaced both constants AND `mcp_refs.go`'s `defaultReferenceTraversalScope` in one shot. `hylla_refs_find` for `ingestArgs` cleanly enumerated all 14 callers across `mcp_ingest.go`, `inspect_runtime_sync.go`, and tests — exactly the cross-file coupling B3 + B4 land on. Two minor frictions (carried from round-1 falsification's Hylla feedback section, not reproduced here):

- **Query**: `hylla_search_keyword query="mcp_types.go" fields=["content"]`. **Missed because**: zero hits — keyword search apparently does not match against file paths or file-path tokens, only block content. **Worked via**: `hylla_node_full` on `ingestArgs` showed the file path as a node attribute. **Suggestion**: support file-path-as-keyword queries (or document that file-path lookup is `hylla_search.metadata.file_path`-style filter only). Today users hit a dead end if they search by file name and get back nothing rather than a "file path not in keyword index" hint.

- **Query**: initial vector / hybrid attempts at "scope helpers" / "scope parsers" did not surface `parseArtifactRef` near the top — round-1 falsification's keyword-camelCase friction recurred. **Worked via**: `hylla_search_keyword query="parseArtifactRef"` once the symbol name was known. **Suggestion**: same as round-1 — handle compound camelCase queries via AND-of-tokens.

Otherwise Hylla carried this round's review cleanly.
