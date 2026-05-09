# Drop 1 — PLAN-QA Proof — Round 1

**Verdict:** pass
**Reviewed plan:** PLAN.md Planner section + Notes (post-L1-planner-spawn, 2026-05-09)

The L1 planner picked cut γ (two-phase, 10 sub-drops) from SKETCH §6.7.6's three options. Phase 1 (sub-drops 1.1-1.7) creates seven new service packages under `internal/service/` with no `internal/cli` writes — parallel width 7. Phase 2 (sub-drops 1.8-1.10) rewires `internal/cli` handlers, TUI, and CLI inspect/update to call the new services — serialized via `blocked_by` because they share the `internal/cli` compile unit. Decomposition is grounded in SKETCH evidence; AC coverage is complete; the blocker graph is a DAG; `_BLOCKERS.toml` mirrors the inline `Blocked by:` bullets exactly; no §8 LOCKED inputs leak into Drop 1 scope; the Phase 1 pure-additive invariant is achievable by construction (each Phase 1 sub-drop's `Paths` field names only `internal/service/<domain>/**` — no `internal/cli` write); all 7 Notes subsections trace to SKETCH evidence and are internally consistent.

Findings below are minor / nit only — none blocks descent to Phase 3 (discuss + cleanup) or Phase 4 (build).

## Findings

### F1 — `mcp_refs.go` and `mcp_nav.go` helper-file footprint not enumerated in sub-drop scopes

- **Severity:** minor
- **PLAN.md reference:** sub-drops 1.3 / 1.4 / 1.8 (`Paths` and `Scope` fields)
- **Claim:** Sub-drop 1.3 says "Extract `refs.find` handler + DQL builders from `internal/cli/mcp_queries.go`"; sub-drop 1.4 says "Extract `graph.nav` logic from `internal/cli/mcp_logical_traversal.go` (669 lines)"; sub-drop 1.8 enumerates 5 handler-body files (`mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`, `mcp_tools.go`).
- **Verification:** `internal/cli/mcp_refs.go` (121 lines) and `internal/cli/mcp_nav.go` (155 lines) exist as separate helper files in the repo today. Read confirmed: `mcp_refs.go` contains `referenceItem`, `referencesDedupe`, `findReferencesPayload`, `decodeFindReferencesPayload`, `flattenFindReferences`; `mcp_nav.go` contains `graphNavItem`, `graphNavDedupe`, `decodeGraphNavPayload`, `dedupeGraphNav`, `graphNavKey`. These helpers are reachable from the `refs.find` / `graph.nav` handler bodies that live in the larger files, so the new `internal/service/refs/` and `internal/service/nav/` packages will need to either (a) move the helpers, (b) import them from `internal/cli`, or (c) duplicate them. SKETCH §4.13's "mixed" file list omits them; SKETCH §4.1 lists them only as part of MCP code. Neither PLAN.md nor `_BLOCKERS.toml` names them. None of this is wrong as-stated, but the sub-planner brief (N.6) does not call them out, so an L2 planner under 1.3 / 1.4 might silently absorb a `mcp_refs.go` / `mcp_nav.go` write into a Phase 1 sub-drop and break pure-additive without realizing it (1.3 / 1.4 paths today say `internal/service/refs/**` / `nav/**` only). The risk is bounded — Phase 2 sub-drop 1.8's `Paths` field can absorb `mcp_refs.go` / `mcp_nav.go` deletions cleanly — but the question of where these helpers land should be explicit in the L2 planner brief, not left as silent guidance.
- **Status:** partially-supported. Recommend: when orch spawns L2 planners for 1.3 / 1.4 / 1.8, add a sentence to the brief: "If `mcp_refs.go` / `mcp_nav.go` helpers must migrate, the migration write to `internal/cli` lands in Phase 2 sub-drop 1.8, NOT in 1.3 / 1.4. Phase 1 sub-drops may import these helpers but MUST NOT delete them."

### F2 — Sub-drop 1.7 ingest scope is the largest Phase 1 unit; may need cascade recursion

- **Severity:** minor
- **PLAN.md reference:** sub-drop 1.7 (`Scope` field)
- **Claim:** "Extract shared ingest-orchestration logic that today lives in `internal/cli/mcp_ingest.go` (977 lines) AND in the parallel arg-handling path in `internal/cli/inspect.go` / `internal/cli/update.go` (the SKETCH §4.11 duplication). Define one typed service surface that both call sites can adopt in Phase 2."
- **Verification:** `mcp_ingest.go` (977 lines) is by far the largest source file in the §4.13 "mixed" list. The SKETCH §6.7.2 RiskNote flags it as the highest behavior-drift point: "the only place where the CLI/MCP duplication is non-trivial. Risk of merging two arg-handling layers and losing a CLI-specific flag or MCP-specific arg." Per `AGENT_CASCADE_DESIGN.md §2.1` (droplet soft ceiling ~200 LOC, ~3 files), a single sub-drop attempting to design + skeleton the typed service surface for an ingest-pipeline service of this size will likely exceed droplet bounds. The expected outcome is that the L2 planner inside `DROP_1.7_SERVICE_INGEST/` will itself decompose into sub-sub-drops (cascade recursion per `AGENT_CASCADE_DESIGN.md §5`). Notes N.7.c implicitly anticipates this risk on the test-suite axis but doesn't name 1.7's design surface specifically.
- **Status:** confirmed. Cascade recursion is built into the workflow; nothing in the plan prevents the L2 planner from emitting sub-sub-drops if needed. Recommend: when orch spawns the L2 planner for 1.7, the brief explicitly authorizes (does not just permit) further decomposition.

### F3 — `mcp_logical_traversal.go` may contain more than just `graph.nav` logic

- **Severity:** nit
- **PLAN.md reference:** sub-drop 1.4 (`Scope`)
- **Claim:** "Extract `graph.nav` logic from `internal/cli/mcp_logical_traversal.go` (669 lines)."
- **Verification:** The file is 669 lines per `wc -l`. The name "logical_traversal" suggests it may contain traversal helpers shared with `mcp_refs.go` (refs traversal) or with the upcoming `internal/service/nav/`. PLAN.md doesn't disambiguate whether the entire file's content belongs to `graph.nav` or whether some helpers belong to refs / search. The SKETCH §6.4.1 sentence that schemas (option-builders) stay in `mcp_tools.go` resolves the schema axis, but not the helper-sharing axis between `mcp_logical_traversal.go` and the new packages. Sub-planner judgment per N.6 covers this implicitly, but it's not explicit.
- **Status:** unsupported only at the level of "is the file 100% `graph.nav` or partially shared?" — the L2 planner under 1.4 reads the actual file and decides. Nit, not a blocker.

### F4 — Sub-drop 1.9 ordering on 1.7 is correct but brittle to discovery-of-fact

- **Severity:** nit
- **PLAN.md reference:** sub-drop 1.9 (`Blocked by:` field) + `_BLOCKERS.toml` lines 18-21
- **Claim:** Sub-drop 1.9 is blocked by `1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.8` — but NOT 1.7. The TOML reason: "TUI explorer rewire calls into 6 services (search/artifact/refs/nav/node/run; not ingest — explorer is read-only)."
- **Verification:** Today's TUI explorer screens are read-only — confirmed by SKETCH §6.4.2(a) which enumerates the six explorer paths (`SearchGraph` / `ArtifactList` / `ArtifactOverview` / `GraphNav` / `NodeFull` / `RefsFind`). None of those is an ingest write. The omission of 1.7 from 1.9's blockers is sound. However, if a sub-planner under 1.9 discovers an unexpected ingest call inside an explorer screen (e.g. an "auto-refresh" path that re-ingests on stale data), the missing dependency on 1.7 would surface mid-build. N.7.d ("γ Phase 2 ordering brittleness") covers the general case but doesn't call out this specific edge.
- **Status:** confirmed but nit-flagged as a watch item for the L2 planner under 1.9 — should attack the assumption "explorer is purely read-only" before its builder phase starts.

### F5 — Notes N.7.b's test-migration boundary is ambiguous in the absence of a per-test-file owner

- **Severity:** nit
- **PLAN.md reference:** Notes N.7.b
- **Claim:** "Phase 1 sub-drops do NOT modify them. Phase 2 sub-drops update them or migrate cases to the new service test files as the handlers thin down. The test-migration boundary is owned by the Phase 2 sub-planner that touches each file."
- **Verification:** `internal/cli/mcp_search_test.go`, `mcp_queries_test.go`, `mcp_ingest_test.go`, `mcp_tools_test.go` all share the `internal/cli` compile unit. Phase 2 sub-drops 1.8 / 1.9 / 1.10 collectively touch every one of these test files. But the inline `Paths` field for each Phase 2 sub-drop only names the production `.go` file plus its `_test.go` companion, not the cross-cutting test files (e.g. `mcp_tools_test.go` is only referenced from sub-drop 1.8 implicitly via the `mcp_tools.go` reference). If sub-drop 1.9 migrates a test from `tui_adapter_test.go` (169k) into `internal/service/search/service_test.go`, that's a Phase 1 service-package edit happening in Phase 2 — not a violation of the pure-additive rule (Phase 1 already closed) but a footprint expansion not declared in 1.9's `Paths`.
- **Status:** unsupported only as a strict-`Paths` claim — the actual rule (N.7.b) makes the sub-planner the owner of test-migration scope. The `Paths` fields in Phase 2 sub-drops should be readable as "primary-file footprint, plus test-migration-as-needed" rather than an exhaustive list. Recommend the L2 planner brief reaffirms this loose-`Paths` reading for Phase 2 only.

## Coverage Maps

### §6.5 AC coverage (9 ACs → sub-drops)

| AC | Closed by sub-drop(s) | Status |
|---|---|---|
| 6.5.1 — 7 service packages exist with package docstrings; `dql.query` served by `search.RawDQL` | 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7 (each creates one of the 7 packages) | covered |
| 6.5.2 — no `mcp-go` types in `internal/service/**` signatures | 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7 (each enforces in its own package) | covered |
| 6.5.3 — no Cobra / Bubbletea types in `internal/service/**` signatures | 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7 | covered |
| 6.5.4 — no DQL literals / post-filter / response normalization in handler bodies | 1.8 (handler rewire deletes the literals; sub-drop scope cites this AC explicitly) | covered |
| 6.5.5a — `tuiService.{Search,ArtifactList,ArtifactOverview,GraphNav,NodeFull,RefsFind}Graph` call `service.*` directly; `invokeExplorerTool` callers gone | 1.9 (cited explicitly; per §6.4.2a) | covered |
| 6.5.5b — TUI's `StartMCP` / `StopMCP` server lifecycle UNCHANGED; chat planner connects after refactor | 1.9 (explicit "leave UNCHANGED" per §6.4.2b) | covered |
| 6.5.5c — `tuiService.explorerMCPServer()` deleted | 1.9 (cited explicitly per §6.4.2c) | covered |
| 6.5.5d — chat-planner HTTP client path intact; `mcpclient.NewStreamableHttpClient` callers unchanged | 1.9 (explicit "leave UNCHANGED" per §6.4.2d) | covered |
| 6.5.6 — CLI inspect / update + MCP `hylla.ingest` both call `internal/service/ingest/Service`; pipeline entry exactly once outside service pkg | 1.10 (CLI side; cites sentinel 6.6.6) + 1.8 (MCP handler-side; cites AC 6.5.6) | covered |
| 6.5.7 — `mage check` green from clean tree | drop-end Phase 6 | covered (workflow-level) |
| 6.5.8 — coverage ≥ 70%; delta zero or positive | every sub-drop via per-package `mage checkPkg` | covered |
| 6.5.9 — no new external deps (`go.mod` diff) | every sub-drop; verified at drop close | covered |

All 9 §6.5 ACs (12 with 6.5.5 sub-letters expanded) covered. No AC double-counted. No gaps.

### §6.4 surface contract coverage (3 sections → sub-drops)

| Section | Closed by sub-drop(s) | Status |
|---|---|---|
| §6.4.1 — MCP handler shrink (parse args → `service.Op` → marshal); schema-declarations stay in `mcp_tools.go` | 1.8 (handler rewire; sub-drop scope cites §6.4.1 + §6.5.4 + §6.7.5; schema-stay-frozen also covered by Notes N.4) | covered |
| §6.4.2(a) — Explorer screens REWIRE | 1.9 (explicit `invokeExplorerTool` envelope drop) | covered |
| §6.4.2(b) — MCP server lifecycle UNCHANGED | 1.9 (explicit "leave UNCHANGED") | covered |
| §6.4.2(c) — `explorerMCPServer()` DELETE | 1.9 (explicit deletion) | covered |
| §6.4.2(d) — Chat-planner HTTP client UNCHANGED | 1.9 (explicit "leave UNCHANGED") | covered |
| §6.4.3 — CLI inspect/update call `internal/service/ingest/Service` directly; eliminate §4.11 duplication | 1.10 (explicit; cites SKETCH §6.4.3 + AC 6.5.6 + sentinel 6.6.6) | covered |

All §6.4 sub-sections covered.

## Blocker Graph Verification

| Node | PLAN.md `Blocked by:` | `_BLOCKERS.toml` entry | DAG check |
|---|---|---|---|
| 1.1 | — | (none — Phase 1) | leaf |
| 1.2 | — | (none — Phase 1) | leaf |
| 1.3 | — | (none — Phase 1) | leaf |
| 1.4 | — | (none — Phase 1) | leaf |
| 1.5 | — | (none — Phase 1) | leaf |
| 1.6 | — | (none — Phase 1) | leaf |
| 1.7 | — | (none — Phase 1) | leaf |
| 1.8 | 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7 | `[[blockers]] node="1.8" blocked_by=["1.1","1.2","1.3","1.4","1.5","1.6","1.7"]` | matches; no cycle |
| 1.9 | 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.8 | `[[blockers]] node="1.9" blocked_by=["1.1","1.2","1.3","1.4","1.5","1.6","1.8"]` | matches; no cycle (1.7 correctly excluded — explorer is read-only) |
| 1.10 | 1.7, 1.8, 1.9 | `[[blockers]] node="1.10" blocked_by=["1.7","1.8","1.9"]` | matches; no cycle |

**`_BLOCKERS.toml` ↔ PLAN.md consistency:** every `Blocked by:` bullet has a matching `[[blockers]]` row, and every `[[blockers]]` row has a matching bullet. PLAN.md is truth (per WORKFLOW.md § "_BLOCKERS.toml — Sibling Blocker Ledger"); the TOML mirrors it exactly. Phase 1 sub-drops correctly have neither a `Blocked by:` bullet nor a TOML row — the TOML's leading comment explains.

**DAG verification:** walked from each Phase 2 node back to its dependencies — 1.10 → {1.7, 1.8, 1.9}; 1.9 → {1.1-1.6, 1.8}; 1.8 → {1.1-1.7}. No node reaches itself; no cycles. Acyclic ✓.

**Pure-additive invariant (§H):** every Phase 1 sub-drop's `Paths (expected)` line names only `internal/service/<domain>/**` (new dir only) — no `internal/cli` writes claimed. Sub-drop scope sentences each reaffirm "Pure-additive — `<file>` not modified." The invariant is achievable by construction. Whether it survives sub-planner discipline is the L2-planner-brief enforcement question (covered by N.7.a + the recommended F1 brief addition).

**§8 LOCKED leak check (§G):** scanned every sub-drop scope and every Notes subsection for tier names (`scoped-read` / `scoped-edit` / `full`), transport flags (`--transport=stdio`), tool-allowlist flags (`--allow-tools=*`), capability flags (`--allow-mutation` / `--allow-ingest`), shadow flags (`--shadow-*`), mutation tools (`hylla.graph_edit.*` / `hylla.shadow.*`), env-var overrides (`HYLLA_SCOPE_*`), and `MCPInstanceConfig`. **Zero matches.** Drop 1 scope is pure refactor; §8 LOCKED inputs land in Drops 2-5 only. Clean.

## Hylla Feedback

None — Hylla was not queried in this review. The plan-QA proof for an L1 plan operates on markdown documents (PLAN.md, SKETCH.md, `_BLOCKERS.toml`, WORKFLOW.md, AGENT_CASCADE_DESIGN.md) plus filesystem facts (the existence of `internal/service/` and the line counts of named source files). All evidence was gathered via `Read` and `Bash` (`wc -l`, `ls`); Hylla's Go-symbol indexing was not on the critical path. N/A — review touched non-Go files only (markdown plan docs) and a few Go-helper-file existence checks resolved by `Read` directly.
