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

**Decomposition cut: γ (two-phase).** Per SKETCH §6.7.6, sub-drop decomposition is mandatory (7 new packages > 1-package threshold per `AGENT_CASCADE_DESIGN.md §5.3`). Of the three offered cuts (α / β / γ), γ is selected because it is the only one with genuine parallelism: Phase 1 sub-drops write to brand-new `internal/service/<domain>/` directories (disjoint compile units, disjoint paths), so all seven service-package extractions can run concurrently. α and β both have every sub-drop touching the shared `internal/cli` package, forcing total serialization. Phase 2 rewiring is unavoidable serial work on `internal/cli` regardless of cut; isolating it to three small sub-drops keeps the serialized critical path tight.

**Phase split:**

- **Phase 1 — service-package skeletons (sub-drops 1.1–1.7).** Pure-additive: each sub-drop creates one new `internal/service/<domain>/` package, copies the relevant logic (DQL builders, helpers, typed request/response shapes) out of `internal/cli/mcp_*.go`, writes co-located tests, and exposes a typed `service.Op(ctx, req)` API. Old code in `internal/cli/mcp_*.go` stays untouched and still compiles — no behavior change. No sub-drop in Phase 1 writes to any file under `internal/cli`. Therefore Phase 1 sub-drops have NO `blocked_by` relationships with each other and run fully in parallel.
- **Phase 2 — handler / TUI / CLI rewiring (sub-drops 1.8–1.10).** Mutates `internal/cli` to call the new services and delete the moved-out logic. All three Phase 2 sub-drops share the `internal/cli` package → they MUST serialize per `AGENT_CASCADE_DESIGN.md §2.2` (one Go package = one compile unit; parallel builders trip over each other's `mage checkPkg internal/cli` runs). Order: 1.8 (MCP handler rewire — natural anchor) → 1.9 (TUI explorer rewire) → 1.10 (CLI inspect/update rewire).

**Sub-drop count: 10.** Not direct droplets — each sub-drop gets its own L2 sub-planner spawn at Phase 1.2 of its own sub-drop dir. The L2 planners decompose into builder-sized droplets per `AGENT_CASCADE_DESIGN.md §2`.

### Sub-drop 1.1 — service/search extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.1_SERVICE_SEARCH/`
- **Scope:** Create `internal/service/search/` package. Extract typed search service (Hybrid / Keyword / Vector) + RawDQL handler from `internal/cli/mcp_search.go` (564 lines). Co-located tests. Pure-additive — `internal/cli/mcp_search.go` not modified in this sub-drop.
- **Paths (expected):** `internal/service/search/**` (new dir only).
- **Packages (expected):** `internal/service/search` (new).
- **Blocked by:** —

### Sub-drop 1.2 — service/artifact extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.2_SERVICE_ARTIFACT/`
- **Scope:** Create `internal/service/artifact/` package. Extract typed artifact service (`overview` / `metadata` / `list`) from the artifact-related handlers in `internal/cli/mcp_queries.go`. Co-located tests. Pure-additive — `mcp_queries.go` not modified.
- **Paths (expected):** `internal/service/artifact/**` (new dir only).
- **Packages (expected):** `internal/service/artifact` (new).
- **Blocked by:** —

### Sub-drop 1.3 — service/refs extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.3_SERVICE_REFS/`
- **Scope:** Create `internal/service/refs/` package. Extract `refs.find` handler + DQL builders from `internal/cli/mcp_queries.go`. Co-located tests. Pure-additive — `mcp_queries.go` not modified.
- **Paths (expected):** `internal/service/refs/**` (new dir only).
- **Packages (expected):** `internal/service/refs` (new).
- **Blocked by:** —

### Sub-drop 1.4 — service/nav extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.4_SERVICE_NAV/`
- **Scope:** Create `internal/service/nav/` package. Extract `graph.nav` logic from `internal/cli/mcp_logical_traversal.go` (669 lines). Co-located tests. Pure-additive — `mcp_logical_traversal.go` not modified.
- **Paths (expected):** `internal/service/nav/**` (new dir only).
- **Packages (expected):** `internal/service/nav` (new).
- **Blocked by:** —

### Sub-drop 1.5 — service/node extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.5_SERVICE_NODE/`
- **Scope:** Create `internal/service/node/` package. Extract `node.full` handler from `internal/cli/mcp_queries.go`. Co-located tests. Pure-additive — `mcp_queries.go` not modified.
- **Paths (expected):** `internal/service/node/**` (new dir only).
- **Packages (expected):** `internal/service/node` (new).
- **Blocked by:** —

### Sub-drop 1.6 — service/run extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.6_SERVICE_RUN/`
- **Scope:** Create `internal/service/run/` package. Extract `run.list` / `run.get` handlers from `internal/cli/mcp_queries.go`. Co-located tests. Pure-additive — `mcp_queries.go` not modified.
- **Paths (expected):** `internal/service/run/**` (new dir only).
- **Packages (expected):** `internal/service/run` (new).
- **Blocked by:** —

### Sub-drop 1.7 — service/ingest extraction

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.7_SERVICE_INGEST/`
- **Scope:** Create `internal/service/ingest/` package. Extract shared ingest-orchestration logic that today lives in `internal/cli/mcp_ingest.go` (977 lines) AND in the parallel arg-handling path in `internal/cli/inspect.go` / `internal/cli/update.go` (the SKETCH §4.11 duplication). Define one typed service surface that both call sites can adopt in Phase 2. Co-located tests. Pure-additive — no `internal/cli` files modified yet.
- **Paths (expected):** `internal/service/ingest/**` (new dir only).
- **Packages (expected):** `internal/service/ingest` (new).
- **Blocked by:** —

### Sub-drop 1.8 — MCP handler rewire

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.8_MCP_HANDLER_REWIRE/`
- **Scope:** Rewire MCP handler bodies in `internal/cli/mcp_search.go`, `internal/cli/mcp_queries.go`, `internal/cli/mcp_logical_traversal.go`, `internal/cli/mcp_ingest.go` (handler-side path), and the dispatch surface in `internal/cli/mcp_tools.go` to call the typed services from sub-drops 1.1–1.7. Delete the moved-out logic from those files. Schema declarations (option-builders) at `mcp_tools.go:19-212` stay unchanged (per SKETCH §6.4.1, §6.5.4, §6.7.5). Closes SKETCH ACs 6.5.1 / 6.5.4 / 6.5.6 (handler side) / 6.5.7 / 6.5.8 / 6.5.9. Note: this sub-drop intentionally bundles all handler files because `mcp_tools.go` schema/dispatch stays in lockstep with handler bodies — splitting this further would force the same dispatch table to be edited twice.
- **Paths (expected):** `internal/cli/mcp_tools.go`, `internal/cli/mcp_search.go`, `internal/cli/mcp_queries.go`, `internal/cli/mcp_logical_traversal.go`, `internal/cli/mcp_ingest.go` (handler-side body), and their `_test.go` companions.
- **Packages (expected):** `internal/cli`.
- **Blocked by:** 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7.

### Sub-drop 1.9 — TUI explorer rewire + explorerMCPServer deletion

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.9_TUI_EXPLORER_REWIRE/`
- **Scope:** Replace `invokeExplorerTool` envelope round-trips in `internal/cli/tui_adapter.go` with direct `service.Op(ctx, typedReq)` calls for the six explorer paths (`SearchGraph` / `ArtifactList` / `ArtifactOverview` / `GraphNav` / `NodeFull` / `RefsFind`) per SKETCH §6.4.2a. Delete `tuiService.explorerMCPServer()` per §6.4.2c. Leave `StartMCP` / `StopMCP` / `App.startDefaultMCPWithAutoPort` UNCHANGED per §6.4.2b. Leave `mcpclient.NewStreamableHttpClient` / `runMCPToolLoop` (chat-planner HTTP path) UNCHANGED per §6.4.2d. Closes SKETCH ACs 6.5.5a / 6.5.5b / 6.5.5c / 6.5.5d.
- **Paths (expected):** `internal/cli/tui_adapter.go` and `internal/cli/tui_adapter_test.go`. Possibly small helper files under `internal/cli/tui/` if the sub-planner judges the per-op `args map[string]any → typed request` translators belong there (sub-planner's call).
- **Packages (expected):** `internal/cli` (and `internal/cli/tui` if helpers land there).
- **Blocked by:** 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.8.

### Sub-drop 1.10 — CLI inspect / update rewire

- **State:** planning
- **Directory:** `workflow/drops/DROP_1.10_CLI_INSPECT_UPDATE_REWIRE/`
- **Scope:** Rewire `Runner.runInspect` in `internal/cli/inspect.go` and `Runner.runUpdate` in `internal/cli/update.go` to call `internal/service/ingest/Service` directly per SKETCH §6.4.3. Delete the parallel arg-handling layer (the §4.11 duplication). Sentinel: ingest pipeline entry point appears exactly once outside the service package (per AC 6.5.6 / sentinel 6.6.6). After this sub-drop, `mcp_ingest.go` (already rewired in 1.8) and `inspect.go` / `update.go` all share one ingest service.
- **Paths (expected):** `internal/cli/inspect.go`, `internal/cli/update.go`, and their `_test.go` companions. Possibly also `internal/cli/update_tui_adapter.go` and `internal/cli/inspect_runtime_sync.go` if the sub-planner finds parallel arg-handling there (sub-planner's call after reading the actual code).
- **Packages (expected):** `internal/cli`.
- **Blocked by:** 1.7, 1.8, 1.9.

## Notes

### N.1 — Why γ over α / β

Per SKETCH §6.7.6, all three cuts share the same hard constraint: anything writing `internal/cli` serializes (one compile unit). The cuts differ in how much of the work *can* avoid `internal/cli` writes:

- **α (by service package, 7 sub-drops)** — each sub-drop both creates a new package AND rewires `mcp_tools.go` dispatch. All 7 share `internal/cli` → all 7 serialize. Effective parallel width = 1.
- **β (by source file, 5 sub-drops)** — each sub-drop owns one `mcp_*.go` source file's full extract+rewire cycle. All 5 share `internal/cli` → all 5 serialize. Effective parallel width = 1.
- **γ (two-phase, 10 sub-drops)** — Phase 1 (1.1–1.7) writes only NEW `internal/service/<domain>/` directories; no `internal/cli` writes; sub-drops have disjoint compile units. Effective parallel width = 7. Phase 2 (1.8–1.10) all share `internal/cli` → serialize, parallel width = 1, but the work is much smaller per sub-drop because the heavy code-movement happened in Phase 1.

Total wall-time wins go to γ as long as sub-planners land Phase 1 sub-drops as truly pure-additive (no premature `internal/cli` writes). The sub-planner brief at Phase 1.2 of each sub-drop must enforce this discipline.

### N.2 — Phase 1 pure-additive invariant

Sub-drops 1.1–1.7 MUST NOT modify any file under `internal/cli`. Tests that currently exercise `mcp_*.go` handlers stay where they are; Phase 1 sub-drops add NEW tests for the new service packages, exercising them through their typed APIs (no `mcp-go` types in test signatures per SKETCH AC 6.5.2). The plan-QA sweep at Phase 2 of each sub-drop must verify this invariant before approving the sub-plan. If a sub-planner finds it cannot extract cleanly without touching `internal/cli` (e.g. a helper function in a shared file is also called by an unrelated path), the dependency rolls into Phase 2's 1.8 sub-drop instead of leaking back into Phase 1.

### N.3 — Behavior change is forbidden in Drop 1

SKETCH §6.1 + §6.5 + §6.8 (constraint, critical): pure refactor, no behavior change. Existing tests pass unchanged. Every sub-drop's plan-QA must attack this invariant. If a sub-planner thinks a "small" behavior tweak would simplify the extraction, the answer is no — defer to a follow-up drop and keep Drop 1 a clean refactor. SKETCH §6.7.1 (DQL builder extraction) and §6.7.2 (`mcp_ingest.go` arg-handling merge) are the highest-risk drift points.

### N.4 — `internal/cli/mcp_tools.go` schema declarations are frozen

Per SKETCH §6.4.1 / §6.5.4 / §6.7.5: the option-builder schema declarations at `mcp_tools.go:19-212` (`registerTools` function span; `AddTool` call sequence) STAY in `mcp_tools.go` unchanged. Only the handler bodies that those `AddTool` calls dispatch to change. Sub-drop 1.8 must show a near-zero-diff on the schema lines and a focused diff only on handler call paths. Plan-QA at 1.8 must attack this.

### N.5 — `_BLOCKERS.toml` will live at this dir

Phase 1 step 4 of `WORKFLOW.md`: when the planner emits ≥ 2 immediate children at this dir, orch creates `_BLOCKERS.toml`. With 10 sub-drops emitted, this dir gets a `_BLOCKERS.toml` mirroring the inline `Blocked by:` bullets above. Mid-build the inline bullets are truth; the TOML is regenerated from them on demand. Per `WORKFLOW.md` § "`_BLOCKERS.toml` — Sibling Blocker Ledger", the file's scope is immediate children of THIS dir only; cross-level blockers ride on parent-close-waits-for-child semantics.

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
