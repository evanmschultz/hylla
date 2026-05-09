# DROP_1 — MCP service-layer extraction (foundation for stdio + dynamic config + GDD)

**State:** planning
**Blocked by:** —
**Paths (expected):** `internal/service/**`, `internal/cli/mcp_*.go`, `internal/cli/tui_adapter.go`, `internal/cli/inspect.go`, `internal/cli/update.go`
**Packages (expected):** new `internal/service/{search,artifact,refs,nav,node,run,ingest}`; touch `internal/cli`
**PLAN.md ref:** `PLAN.md` → `DROP_1_MCP_SERVICE_LAYER` row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Sketch:** `SKETCH.md` in this dir
**Started:** 2026-05-09
**Closed:** —

## Scope

Extract a typed Go service layer from `internal/cli/mcp_*.go` so CLI, TUI, and MCP transports all become thin shells over a shared backend. Pure refactor — no behavior change. Foundation for Drops 2–5 (stdio transport, per-call dynamic config, scope binding, shadow / GDD primitives, tier shorthand). See `SKETCH.md` for the full multi-drop arc and the Drop 1 Specify block.

## Planner

**Decomposition cut: γ (two-phase, with shared-helper precursor).** Per SKETCH §6.7.6, sub-drop decomposition is mandatory (7 new packages > 1-package threshold per `AGENT_CASCADE_DESIGN.md §5.3`). Of the three offered cuts (α / β / γ), γ is selected because it is the only one with genuine parallelism: Phase 1 sub-drops 1.1–1.7 each write to brand-new `internal/service/<domain>/` directories (disjoint compile units, disjoint paths) so all seven service-package extractions run concurrently. α and β both have every sub-drop touching the shared `internal/cli` package, forcing total serialization. Phase 2 rewiring is unavoidable serial work on `internal/cli` regardless of cut; isolating it to three small sub-drops keeps the serialized critical path tight.

Plan-QA-falsification round 1 surfaced one foundational issue: each Phase 1 service package needs `parseScopedRepoRef` / `parseOptionalRepoRef` (today in `internal/cli/mcp_tools.go`) plus `stringField` / `boolField` (today in `internal/cli/mcp_nav.go`) — package-private helpers reachable from 11 handler methods + `tuiService.SearchGraph` + `resolveOptionalHistoryArtifactRef`. To preserve γ's parallelism claim AND honor the hexagonal-architecture rule (services cannot import `internal/cli`), a precursor sub-drop **1.0** creates a shared scope-helper package that 1.1–1.7 can all import. This makes Phase 1's effective shape `1.0 → {1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7}` — width 7 still holds AFTER 1.0 ships.

**Phase split:**

- **Phase 1a — shared scope-helper package (sub-drop 1.0).** Pure-additive: creates `internal/service/scope/` with `ParseScopedRepoRef`, `ParseOptionalRepoRef`, `StringField`, `BoolField` (and any other private helpers found by sub-planner inspection of the four named functions' transitive dependencies inside `internal/cli/mcp_tools.go` and `internal/cli/mcp_nav.go`). Co-located tests. The original helpers in `internal/cli/mcp_tools.go` and `internal/cli/mcp_nav.go` STAY untouched in Phase 1 — Phase 2 sub-drop 1.8 rewires the eleven handler call sites + `tuiService.SearchGraph` + `resolveOptionalHistoryArtifactRef` to call `scope.ParseScopedRepoRef` and removes the duplicates. (The `scope` package name is chosen over `core/scope` because §4.6 calls these "scope" helpers and the new package's only responsibility is scope parsing — `internal/service/scope/` keeps the naming flat with the other six service packages.)
- **Phase 1b — service-package skeletons (sub-drops 1.1–1.7).** Pure-additive: each sub-drop creates one new `internal/service/<domain>/` package, copies the relevant logic (DQL builders, helpers, typed request/response shapes) out of `internal/cli/mcp_*.go`, imports `internal/service/scope` for shared helpers, writes co-located tests, and exposes a typed `service.Op(ctx, req)` API. Old code in `internal/cli/mcp_*.go` stays untouched and still compiles. Each Phase 1b sub-drop is `blocked_by: [1.0]`; no `blocked_by` between siblings.
- **Phase 2 — handler / TUI / CLI rewiring (sub-drops 1.8–1.10).** Mutates `internal/cli` to call the new services and delete the moved-out logic. All three Phase 2 sub-drops share the `internal/cli` package → they MUST serialize per `AGENT_CASCADE_DESIGN.md §2.2` (one Go package = one compile unit; parallel builders trip over each other's `mage checkPkg internal/cli` runs). Order: 1.8 (MCP handler rewire — natural anchor) → 1.9 (TUI explorer rewire) → 1.10 (CLI inspect/update rewire).

**Sub-drop count: 11** (1.0 + 1.1–1.7 + 1.8–1.10). Not direct droplets — each sub-drop gets its own L2 sub-planner spawn at Phase 1.2 of its own sub-drop dir. The L2 planners decompose into builder-sized droplets per `AGENT_CASCADE_DESIGN.md §2`.

### Sub-drop 1.0 — service/scope shared helpers

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.0_SERVICE_SCOPE/`
- **Scope:** Create `internal/service/scope/` package containing the canonical scope-resolution helpers that 1.1–1.7 all need. Copy `parseScopedRepoRef` and `parseOptionalRepoRef` (today in `internal/cli/mcp_tools.go`) plus `stringField` and `boolField` (today in `internal/cli/mcp_nav.go`) into the new package, exported as `ParseScopedRepoRef`, `ParseOptionalRepoRef`, `StringField`, `BoolField`. Sub-planner walks each helper's transitive dependencies inside `internal/cli/mcp_tools.go` / `internal/cli/mcp_nav.go` and pulls any other strictly-private helpers required for the four exported functions to compile in isolation. Co-located tests cover each exported helper. Pure-additive — `internal/cli/mcp_tools.go` and `internal/cli/mcp_nav.go` are NOT modified in this sub-drop. The duplicate helpers in `internal/cli` stay until Phase 2 sub-drop 1.8 rewires the 11 handler call sites + `tuiService.SearchGraph` + `resolveOptionalHistoryArtifactRef` and deletes the originals.
- **Paths (expected):** `internal/service/scope/**` (new dir only).
- **Packages (expected):** `internal/service/scope` (new).
- **Blocked by:** —

### Sub-drop 1.1 — service/search extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.1_SERVICE_SEARCH/`
- **Scope:** Create `internal/service/search/` package. Extract typed search service (Hybrid / Keyword / Vector) + RawDQL handler from `internal/cli/mcp_search.go` (564 lines). Imports `internal/service/scope` for `ParseScopedRepoRef` / `ParseOptionalRepoRef`. Co-located tests. Pure-additive — `internal/cli/mcp_search.go` not modified in this sub-drop.
- **Paths (expected):** `internal/service/search/**` (new dir only).
- **Packages (expected):** `internal/service/search` (new).
- **Blocked by:** 1.0.

### Sub-drop 1.2 — service/artifact extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.2_SERVICE_ARTIFACT/`
- **Scope:** Create `internal/service/artifact/` package. Extract typed artifact service (`overview` / `metadata` / `list`) from the artifact-related handlers in `internal/cli/mcp_queries.go`. Imports `internal/service/scope`. Co-located tests. Pure-additive — `mcp_queries.go` not modified.
- **Paths (expected):** `internal/service/artifact/**` (new dir only).
- **Packages (expected):** `internal/service/artifact` (new).
- **Blocked by:** 1.0.

### Sub-drop 1.3 — service/refs extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.3_SERVICE_REFS/`
- **Scope:** Create `internal/service/refs/` package. Extract `refs.find` handler + DQL builders from `internal/cli/mcp_queries.go` AND the refs-specific helpers (`referenceItem`, `referencesDedupe`, `findReferencesPayload`, `decodeFindReferencesPayload`, `flattenFindReferences`, `referenceItemFromNode`, `referenceItemKey`, `defaultReferenceTraversalScope`) that today live in `internal/cli/mcp_refs.go` (121 lines). Imports `internal/service/scope` for `StringField` (used by `referenceItemFromNode`) and the scope parsers. Co-located tests. Pure-additive — `mcp_queries.go` and `mcp_refs.go` are NOT modified; their content is COPIED into the new package and the duplicates wait for Phase 2 sub-drop 1.8 to delete.
- **Paths (expected):** `internal/service/refs/**` (new dir only). `internal/cli/mcp_refs.go` is read-only reference for the extraction; not in this sub-drop's write footprint.
- **Packages (expected):** `internal/service/refs` (new).
- **Blocked by:** 1.0.

### Sub-drop 1.4 — service/nav extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.4_SERVICE_NAV/`
- **Scope:** Create `internal/service/nav/` package. Extract `graph.nav` logic from `internal/cli/mcp_logical_traversal.go` (669 lines) AND the nav-specific helpers (`graphNavItem`, `graphNavDedupe`, `dedupeGraphNav`, `graphNavKey`, `graphNavPayload`, `decodeGraphNavPayload`) that today live in `internal/cli/mcp_nav.go` (155 lines). The shared scope helpers `stringField` / `boolField` (also today in `mcp_nav.go`) come in via `internal/service/scope` (sub-drop 1.0) — they do NOT get re-copied into `internal/service/nav`. Co-located tests. Pure-additive — `mcp_logical_traversal.go` and `mcp_nav.go` are NOT modified; their content is COPIED into the new package and the duplicates wait for Phase 2 sub-drop 1.8 to delete.
- **Paths (expected):** `internal/service/nav/**` (new dir only). `internal/cli/mcp_nav.go` is read-only reference for the extraction; not in this sub-drop's write footprint.
- **Packages (expected):** `internal/service/nav` (new).
- **Blocked by:** 1.0.

### Sub-drop 1.5 — service/node extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.5_SERVICE_NODE/`
- **Scope:** Create `internal/service/node/` package. Extract `node.full` handler from `internal/cli/mcp_queries.go`. Imports `internal/service/scope`. Co-located tests. Pure-additive — `mcp_queries.go` not modified.
- **Paths (expected):** `internal/service/node/**` (new dir only).
- **Packages (expected):** `internal/service/node` (new).
- **Blocked by:** 1.0.

### Sub-drop 1.6 — service/run extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.6_SERVICE_RUN/`
- **Scope:** Create `internal/service/run/` package. Extract `run.list` / `run.get` handlers from `internal/cli/mcp_queries.go`. Imports `internal/service/scope`. Co-located tests. Pure-additive — `mcp_queries.go` not modified.
- **Paths (expected):** `internal/service/run/**` (new dir only).
- **Packages (expected):** `internal/service/run` (new).
- **Blocked by:** 1.0.

### Sub-drop 1.7 — service/ingest extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.7_SERVICE_INGEST/`
- **Scope:** Create `internal/service/ingest/` package. Extract shared ingest-orchestration logic that today lives in `internal/cli/mcp_ingest.go` (977 lines) AND in the parallel arg-handling path in `internal/cli/inspect.go` / `internal/cli/update.go` (the SKETCH §4.11 duplication). Define one typed service surface that both call sites can adopt in Phase 2. May import `internal/service/scope` if scope parsers are needed for `artifact_ref` / `branch` arg handling. Co-located tests. Pure-additive — no `internal/cli` files modified yet. **Cascade-recursion authorization:** per `AGENT_CASCADE_DESIGN.md §5`, this sub-drop's L2 planner is explicitly authorized — not merely permitted — to decompose into sub-sub-drops if the extraction + arg-handling merge exceeds droplet sizing (~200 LOC / ~3 files soft ceiling). The merge of MCP `ingestArgs` argv shape with CLI `inspectOptions` / `updateOptions` flag shapes onto one typed service surface is the highest-risk design surface in Drop 1 (per SKETCH §6.7.2). N.7.e records this risk; the sub-planner brief at 1.7's Phase 1.2 carries it forward.
- **Paths (expected):** `internal/service/ingest/**` (new dir only).
- **Packages (expected):** `internal/service/ingest` (new).
- **Blocked by:** 1.0.

### Sub-drop 1.8 — MCP handler rewire

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.8_MCP_HANDLER_REWIRE/`
- **Scope:** Rewire MCP handler bodies in `internal/cli/mcp_search.go`, `internal/cli/mcp_queries.go`, `internal/cli/mcp_logical_traversal.go`, `internal/cli/mcp_ingest.go` (handler-side path), and the dispatch surface in `internal/cli/mcp_tools.go` to call the typed services from sub-drops 1.1–1.7. Rewire the eleven handler call sites of `parseScopedRepoRef` plus `tuiService.SearchGraph` plus `resolveOptionalHistoryArtifactRef` to call `internal/service/scope.ParseScopedRepoRef` (and `ParseOptionalRepoRef` callers similarly). Delete the moved-out logic from `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`, `mcp_refs.go`, `mcp_nav.go`, AND the duplicate `parseScopedRepoRef` / `parseOptionalRepoRef` definitions in `mcp_tools.go` AND the duplicate `stringField` / `boolField` definitions in `mcp_nav.go` (now living canonically in `internal/service/scope`). Schema declarations (option-builders) at `mcp_tools.go:19-212` stay unchanged (per SKETCH §6.4.1, §6.5.4, §6.7.5). Closes SKETCH ACs 6.5.1 / 6.5.4 / 6.5.6 (handler side) / 6.5.7 / 6.5.8 / 6.5.9. Note: this sub-drop intentionally bundles all handler files because `mcp_tools.go` schema/dispatch stays in lockstep with handler bodies — splitting this further would force the same dispatch table to be edited twice.
- **Paths (expected):** `internal/cli/mcp_tools.go`, `internal/cli/mcp_search.go`, `internal/cli/mcp_queries.go`, `internal/cli/mcp_logical_traversal.go`, `internal/cli/mcp_ingest.go` (handler-side body), `internal/cli/mcp_refs.go`, `internal/cli/mcp_nav.go`, and their `_test.go` companions.
- **Packages (expected):** `internal/cli`.
- **Blocked by:** 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7. (1.0 is upstream of all seven, so transitively required; not listed directly because the chain is complete via Phase 1b.)

### Sub-drop 1.9 — TUI explorer rewire + explorerMCPServer deletion

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.9_TUI_EXPLORER_REWIRE/`
- **Scope:** Replace `invokeExplorerTool` envelope round-trips in `internal/cli/tui_adapter.go` with direct `service.Op(ctx, typedReq)` calls for the six explorer paths (`SearchGraph` / `ArtifactList` / `ArtifactOverview` / `GraphNav` / `NodeFull` / `RefsFind`) per SKETCH §6.4.2a. Delete `tuiService.explorerMCPServer()` per §6.4.2c. Leave `StartMCP` / `StopMCP` / `App.startDefaultMCPWithAutoPort` UNCHANGED per §6.4.2b. Leave `mcpclient.NewStreamableHttpClient` / `runMCPToolLoop` (chat-planner HTTP path) UNCHANGED per §6.4.2d. Closes SKETCH ACs 6.5.5a / 6.5.5b / 6.5.5c / 6.5.5d. **Verification additions:** in addition to `mage checkPkg internal/cli` (covers `TestAppGolden_*` transitively under `./...` per N.4 evidence), this sub-drop's verification step adds an explicit `mage ui:vhs` run because TUI VHS scenarios (`TestTUIVHS_*`) require `HYLLA_TUI_VHS=1` and are NOT covered by `mage check` (per N.4 evidence). Goldens are covered by the standard test path.
- **Paths (expected):** `internal/cli/tui_adapter.go`, `internal/cli/tui_adapter_test.go`. **Decision (resolves round-1 hedge):** the per-op `args map[string]any → typed request` translators stay inline at the explorer call sites in `tui_adapter.go` itself (verified by reading lines 5803–6270: each translator is a 5–15 line `args := map[string]any{...}` literal directly above its `invokeExplorerTool` call site). The rewire DELETES these inline translators wholesale and replaces them with direct typed `service.Op(ctx, typedReq)` calls — there is no surviving `args map[string]any` translator that would justify a new helper file under `internal/cli/tui/`. So `internal/cli/tui/` is OUT of this sub-drop's write footprint.
- **Packages (expected):** `internal/cli`.
- **Blocked by:** 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.8.

### Sub-drop 1.10 — CLI inspect / update rewire

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.10_CLI_INSPECT_UPDATE_REWIRE/`
- **Scope:** Rewire `Runner.runInspect` in `internal/cli/inspect.go` and `Runner.runUpdate` in `internal/cli/update.go` to call `internal/service/ingest/Service` directly per SKETCH §6.4.3. Delete the parallel arg-handling layer (the §4.11 duplication). Adapt `inspect_runtime_sync.go`'s `externalInspectTitleFromMCPArgs(args ingestArgs)` translator to the new ingest-service request type (or move it into the service if the sub-planner judges that's cleaner — sub-planner's call within this sub-drop's footprint). Sentinel: ingest pipeline entry point appears exactly once outside the service package (per AC 6.5.6 / sentinel 6.6.6). After this sub-drop, `mcp_ingest.go` (already rewired in 1.8) and `inspect.go` / `update.go` / `inspect_runtime_sync.go` all share one ingest service.
- **Paths (expected):** `internal/cli/inspect.go`, `internal/cli/update.go`, `internal/cli/inspect_runtime_sync.go`, and their `_test.go` companions. **Decisions (resolves round-1 hedge):** (i) `internal/cli/inspect_runtime_sync.go` IS in the write footprint — verified by reading the file: it carries `externalInspectTitleFromMCPArgs(args ingestArgs)` and the inspect-runtime registry I/O (`upsertInspectRuntimeRegistryEntry`, `runWithExternalInspectRuntime`) shared by `runInspect` (CLI) and the `mcp_ingest.go` ingest handler. After 1.7+1.8 consolidate the ingest service, the registry-persistence layer is shared infrastructure that needs to follow the new typed surface here. (ii) `internal/cli/update_tui_adapter.go` is NOT in the write footprint — verified by reading the file: it contains `tuiService.UpdateArtifacts` / `runUpdateArtifacts` / `evaluateGroupedUpdateSourceSelection`, all of which call into `internal/update.Service` (not `internal/service/ingest`) and have no parallel arg-handling layer to delete. The TUI Update flow's interaction with the new ingest service is mediated through `runner.executePreparedArtifactUpdatePlan` which is unchanged by this drop.
- **Packages (expected):** `internal/cli`.
- **Blocked by:** 1.7, 1.8, 1.9.

## Notes

### N.1 — Why γ over α / β (with shared-helper precursor 1.0)

Per SKETCH §6.7.6, all three cuts share the same hard constraint: anything writing `internal/cli` serializes (one compile unit). The cuts differ in how much of the work *can* avoid `internal/cli` writes:

- **α (by service package, 7 sub-drops)** — each sub-drop both creates a new package AND rewires `mcp_tools.go` dispatch. All 7 share `internal/cli` → all 7 serialize. Effective parallel width = 1.
- **β (by source file, 5 sub-drops)** — each sub-drop owns one `mcp_*.go` source file's full extract+rewire cycle. All 5 share `internal/cli` → all 5 serialize. Effective parallel width = 1.
- **γ (two-phase + scope precursor, 11 sub-drops)** — Phase 1a (sub-drop 1.0) writes ONE new package `internal/service/scope/` (disjoint from everything in `internal/cli`). Phase 1b (1.1–1.7) writes only NEW `internal/service/<domain>/` directories, each importing `internal/service/scope` for shared scope helpers; no `internal/cli` writes; sub-drops 1.1–1.7 have disjoint compile units. Phase 1b parallel width = 7 (after 1.0 ships). Phase 2 (1.8–1.10) all share `internal/cli` → serialize, parallel width = 1, but the work is much smaller per sub-drop because the heavy code-movement happened in Phase 1.

The 1.0 precursor was added in plan-QA round 1 / falsification A1: each Phase 1b service package needs `parseScopedRepoRef` / `parseOptionalRepoRef` (today `internal/cli/mcp_tools.go`-private) plus `stringField` / `boolField` (today `internal/cli/mcp_nav.go`-private). Without 1.0, a sub-planner under 1.1–1.7 would have had to either (i) duplicate the helpers per package — DRY violation that 1.8 trips over, (ii) invent the shared package itself — but with no coordination with siblings, or (iii) import `internal/cli` from `internal/service/...` — forbidden by hexagonal architecture. Option α from the resolution menu was locked by the dev: explicit precursor sub-drop 1.0.

Total wall-time still favors γ: critical path is `1.0 → max(1.1..1.7) → 1.8 → 1.9 → 1.10` versus α's `1.0 → 1.1 → ... → 1.7 → 1.8 → 1.9 → 1.10` strictly serialized. As long as Phase 1b sub-planners hold the pure-additive line (no premature `internal/cli` writes), γ wins. The sub-planner brief at Phase 1.2 of each sub-drop must enforce this discipline.

### N.2 — Phase 1 pure-additive invariant (covers 1.0 + 1.1–1.7)

Sub-drops 1.0 and 1.1–1.7 MUST NOT modify any file under `internal/cli`. The duplicate scope helpers in `internal/cli/mcp_tools.go` and `internal/cli/mcp_nav.go` STAY untouched throughout Phase 1; the duplicate refs/nav helpers in `internal/cli/mcp_refs.go` and `internal/cli/mcp_nav.go` (the file-level helpers, not just the scope-helper subset that 1.0 absorbs) STAY untouched throughout Phase 1. All deletions land in Phase 2 sub-drop 1.8.

Tests that currently exercise `mcp_*.go` handlers stay where they are; Phase 1 sub-drops add NEW tests for the new service packages, exercising them through their typed APIs (no `mcp-go` types in test signatures per SKETCH AC 6.5.2). The plan-QA sweep at Phase 2 of each sub-drop must verify this invariant before approving the sub-plan. If a sub-planner finds it cannot extract cleanly without touching `internal/cli` (e.g. a helper function in a shared file is also called by an unrelated path that 1.0's footprint does not cover), the dependency rolls into Phase 2's 1.8 sub-drop instead of leaking back into Phase 1.

### N.3 — Behavior change is forbidden in Drop 1

SKETCH §6.1 + §6.5 + §6.8 (constraint, critical): pure refactor, no behavior change. Existing tests pass unchanged. Every sub-drop's plan-QA must attack this invariant. If a sub-planner thinks a "small" behavior tweak would simplify the extraction, the answer is no — defer to a follow-up drop and keep Drop 1 a clean refactor. SKETCH §6.7.1 (DQL builder extraction) and §6.7.2 (`mcp_ingest.go` arg-handling merge) are the highest-risk drift points.

### N.4 — `internal/cli/mcp_tools.go` schema declarations are frozen + `mage check` UI coverage evidence

Per SKETCH §6.4.1 / §6.5.4 / §6.7.5: the option-builder schema declarations at `mcp_tools.go:19-212` (`registerTools` function span; `AddTool` call sequence) STAY in `mcp_tools.go` unchanged. Only the handler bodies that those `AddTool` calls dispatch to change. Sub-drop 1.8 must show a near-zero-diff on the schema lines and a focused diff only on handler call paths. Plan-QA at 1.8 must attack this.

**`mage check` UI target evidence (resolves round-1 falsification A14, per SKETCH §6.7.7):** L1 planner spot-check performed on `magefile.go`. `Check()` (line 471) calls `runDeterministicChecks(printer, session, "./...")` (line 480) which runs Format / Vet / Lint / Fixtures / Tests / Coverage / Build only (lines 743–791). It does NOT invoke `(UI).Golden()` (line 598) or `(UI).VHS()` (line 611). Implications:
- `(UI).Golden()` runs `go test ./internal/cli/tui -count=1 -run ^TestAppGolden_`. Because `TestAppGolden_*` are normal Go tests with no env gate, they ALSO run under `mage check`'s `go test ./...` invocation transitively. So TUI golden coverage is included in `mage check` even though `mage ui:golden` is not invoked directly. Sub-drop 1.9's `mage checkPkg internal/cli` will catch golden churn.
- `(UI).VHS()` runs `go test ./internal/cli/tui -run TestTUIVHS_` with `HYLLA_TUI_VHS=1` env. The VHS scenarios are env-gated, so they are SKIPPED during `mage check`. Sub-drop 1.9's verification therefore adds an explicit `mage ui:vhs` step (now in 1.9's Scope field) to catch VHS regressions that `mage check` would miss.

### N.5 — `_BLOCKERS.toml` will live at this dir

Phase 1 step 4 of `WORKFLOW.md`: when the planner emits ≥ 2 immediate children at this dir, orch creates `_BLOCKERS.toml`. With 11 sub-drops emitted (1.0 + 1.1–1.7 + 1.8–1.10), this dir gets a `_BLOCKERS.toml` mirroring the inline `Blocked by:` bullets above. Mid-build the inline bullets are truth; the TOML is regenerated from them on demand. Per `WORKFLOW.md` § "`_BLOCKERS.toml` — Sibling Blocker Ledger", the file's scope is immediate children of THIS dir only; cross-level blockers ride on parent-close-waits-for-child semantics.

Expected shape after orch regenerates: 1.0 has no blocker entry (leaf precursor); 1.1 through 1.7 each have one entry blocked-by `["1.0"]`; 1.8 has `["1.1","1.2","1.3","1.4","1.5","1.6","1.7"]` (1.0 transitive via Phase 1b); 1.9 has `["1.1","1.2","1.3","1.4","1.5","1.6","1.8"]` (1.7 correctly excluded — explorer is read-only, no ingest); 1.10 has `["1.7","1.8","1.9"]` (and shares `internal/cli` with 1.8 + 1.9 so serializes after both per §2.2).

### N.6 — Sub-planner brief shape (orch reads this when spawning each sub-drop's L2 planner)

Each sub-drop's L2 planner spawn (Phase 1.2 inside the sub-drop's own dir) carries a brief that includes:

- The full text of SKETCH §6.1–§6.8 + §11 references.
- This dir's Planner section (the sub-drop row) — scope + paths + packages + blockers.
- The pure-additive invariant for Phase 1 sub-drops, or the `internal/cli` package-share serialization rule for Phase 2 sub-drops.
- The §8 LOCKED decisions (§8.1–§8.6 of SKETCH).
- The cross-surface-equivalence test obligation (SKETCH §6.6.4 / §9.3) — Phase 2 sub-drops own that, not Phase 1.
- AC scope: SKETCH §6.5 ACs are split across sub-drops as noted in each row's Scope. Sub-planners do NOT re-litigate which ACs belong to which sub-drop.

### N.7 — Risk surfaced beyond SKETCH §6.7

- **N.7.a (sub-planner discipline drift)** — γ's parallelism advantage relies on Phase 1 sub-planners holding the pure-additive line. A sub-planner that "naturally" decides "while I'm here, let me also delete the moved-out function" reintroduces an `internal/cli` write and breaks parallelism with siblings. Mitigation: the brief in N.6 calls this out; plan-QA at each sub-drop attacks it.
- **N.7.b (test-file co-location ambiguity)** — `internal/cli/mcp_search_test.go` etc. exist today and exercise the handlers. Phase 1 sub-drops do NOT modify them (those still cover the un-rewired handlers). Phase 2 sub-drops update them or migrate cases to the new service test files as the handlers thin down. The test-migration boundary is owned by the Phase 2 sub-planner that touches each file.
- **N.7.c (existing test suite size)** — `internal/cli/mcp_tools_test.go` is 51k, `internal/cli/inspect_test.go` is 65k, `internal/cli/tui_adapter_test.go` is 169k. Phase 2 sub-drops must keep these green throughout the rewire — the `## Droplet N.M — Round K` cycle in each sub-drop will likely run multiple builder rounds. Plan-QA at each Phase 2 sub-drop should explicitly size this risk in its findings.
- **N.7.d (γ Phase 2 ordering brittleness)** — 1.8 → 1.9 → 1.10 is a strict chain because all three share `internal/cli`. If 1.8 finds an extraction gap (a service is missing a method that a handler needs), it bounces back to the relevant Phase 1 sub-drop (per `AGENT_CASCADE_DESIGN.md §6` planner-edits-in-place). Mitigation: 1.8's L2 planner must attack the service surface completeness against the actual handler call sites BEFORE its builder phase starts.
- **N.7.e (1.7 ingest-merge design risk + cascade recursion)** — 1.7 (service/ingest extraction) is the highest-risk Phase 1 unit per SKETCH §6.7.2: it must merge MCP `ingestArgs` argv shape AND CLI `inspectOptions` / `updateOptions` flag shape onto ONE typed service surface that both call sites can adopt in 1.8 / 1.10. Strict 1.7 → 1.10 chain (1.10 `blocked_by: 1.7`) means a typed-surface miss bounces 1.10 back to 1.7. Mitigation: 1.7's sub-drop scope explicitly authorizes its L2 planner to invoke cascade recursion (sub-sub-drops) per `AGENT_CASCADE_DESIGN.md §5` if the design + skeleton work exceeds the ~200 LOC / ~3 files droplet ceiling. The orch's spawn brief for 1.7's L2 planner must carry this authorization forward, and 1.7's L2 plan-QA must attack the typed-surface fit against ALL three call sites (`mcp_ingest.go` handler, `runInspect`, `runUpdate`) before its builder phase starts.
- **N.7.f (test-suite migration footprint expansion in Phase 2)** — round-1 plan-QA-proof F5 noted that Phase 2 sub-drops' `Paths` should be readable as "primary-file footprint plus test-migration-as-needed" rather than an exhaustive list. The 1.10 row's enumerated paths cover the `inspect_runtime_sync.go` decision concretely; for the broader test-migration boundary across 1.8 / 1.9 / 1.10 (touching `mcp_*_test.go`, `tui_adapter_test.go`, etc.), each Phase 2 sub-planner brief at L2 must reaffirm this loose-`Paths` reading explicitly.

### N.8 — Corrected MCP-side line-total surface (round-1 falsification A2 / proof F1)

SKETCH §4.13 + §6.7.6 enumerate the MCP-side surface as `mcp_tools.go` (1817) + `mcp_search.go` (564) + `mcp_queries.go` (697) + `mcp_logical_traversal.go` (669) + `mcp_ingest.go` (977) = ~4724 lines. This omits two helper files that round-1 falsification A2 surfaced: `internal/cli/mcp_refs.go` (121 lines) and `internal/cli/mcp_nav.go` (155 lines). Adding them: 4724 + 121 + 155 = **~5000 lines** of MCP-side surface (close enough to the brief's "~4969" figure to be the same number — minor counting drift on `wc -l` semantics; the operative point is that the surface is ~5000 not ~4724).

SKETCH.md is converged + frozen post-§8 sign-off and is NOT being edited; the corrected total is recorded HERE and the sub-drops 1.3 / 1.4 / 1.8 `Paths` fields explicitly cover the `mcp_refs.go` / `mcp_nav.go` files. The corrected total does not alter γ's cut-choice rationale (the ratio of pure-additive Phase 1 work to serialized Phase 2 work is unchanged).
