# Drop 1 — MCP service-layer extraction (multi-drop initiative: Drops 1–5 — MCP stdio + per-call dynamic config + GDD primitives)

**Status**: pre-planning sketch — 2026-05-09 (**post-QA-round-7 PASS + §8 sign-off — sketch CONVERGED, Phase 1.2 planner spawn in progress**).

**Changelog — round-7 closure + §8 sign-off** (sketch-QA round 7 verdicts):

- **Sketch-QA round 7 PASS / PASS** — proof + falsification both PASS at `SKETCH_QA_PROOF_R7.md` + `SKETCH_QA_FALSIFICATION_R7.md`. F1 closure verified at all 3 sites (§6.7.6 line 253, §6.7.9 line 256, §6.8 line 264) with package-scope phrasing + 8-file enumeration matching `PLAN.md`. Falsification self-attack G1-G7 all stylistic-or-vacuous; cycle broken on round 6's catch + round-7 verification. Final trajectory: 4 → 5 → 2 → 1 → 1 → 1 → **0**.
- **§8 SIGN-OFF (dev 2026-05-09)** — all six remaining decisions LOCKED: 8.1 dot-style tool names; 8.2 `scoped-read` / `scoped-edit` / `full` (no `orch` alias); 8.3 shadow `auto_cleanup` default = `false`; 8.4 mutation tools = `hylla.graph_edit.{add_node, add_edge, update_metadata, remove_edge}`; 8.5 pre-bound param handling = (d) schema-rewriting (with (a) reject-on-conflict as fallback for params that can't be schema-stripped); 8.6 BOTH CLI flags + env vars supported. Per-decision LOCKED tags applied inline at §8.
- **Soft refinement (deferred to drop close, not blocking)** — falsification agent suggests codifying the 6-axis multi-axis post-fix audit checklist in `WORKFLOW.md` so Drop 2+ sketches start from the same discipline. **Candidate for `REFINEMENTS.md` at Phase 7 closeout**, not actioned now.

Phase 1.2 spawned: `go-planning-agent` reads this sketch + drop's `PLAN.md` template + locked §8 inputs and authors `PLAN.md` Planner section with sub-drop decomposition per §6.7.6 mandate (cut from α / β / γ — planner's call).

**Changelog — post-QA-round-6 revisions** (sketch-QA round 6 findings + orchestrator-side multi-axis propagation audit):

- **F1 (round-6 falsification UNMITIGATED) — required fix applied at 3 sites**: §6.7.9 + §6.8 + §6.7.6 closing all narrowed `AGENT_CASCADE_DESIGN.md §2.2`'s package-level serialization rule to `internal/cli/mcp_*.go` files. But Drop 1 also edits `tui_adapter.go` (per §6.4.2a — TUI explorer rewire) and `inspect.go` / `update.go` (per §6.4.3 — CLI ingest re-route), all in the same `internal/cli` package. Per §2.2, droplets sharing a PACKAGE (not files) MUST serialize. **Fix**: rewrote all three sites to package-scope phrasing + enumerated the actual files Drop 1 touches.
- **Orchestrator-side multi-axis propagation audit (post-F1, pre-round-7)**: per dev call, orchestrator extended the round-5 audit to six axes the falsification agent suggested as a checklist: (1) option-prescriptiveness — clean; (2) scope-narrowing — F1 was the only orphan, now fixed at 3 sites; (3) deictic branch references — clean (only historical changelog quotes); (4) count-staleness (tools / packages) — clean (16 tools, 7 packages everywhere); (5) attribution-staleness (`MCPInstanceConfig` Drop-1 leak) — clean; (6) terminology-drift — minor cosmetic only ("service-layer" vs "service layer" inconsistency; not actively confusing). **Result: only F1 found.** Cycle-breaking attempt; round 7 verifies.

Round-6 sketch-QA verdicts at `SKETCH_QA_PROOF_R6.md` (PASS) + `SKETCH_QA_FALSIFICATION_R6.md` (FAIL — F1 only blocker on a new axis [package-vs-file scope] not on round-5 audit). Round-7 sketch-QA spawns after this revision lands. Trajectory: 4 → 5 → 2 → 1 → 1 → 1 → ?; if round 7 lands 0, cycle broken; if 1+, structural fix needed.

**Changelog — post-QA-round-5 revisions** (sketch-QA round 5 findings + orchestrator-side propagation audit):

- **E1 (round-5 falsification UNMITIGATED) — required fix applied**: §6.7.9 Mitigation prose said "the planner emits one sub-drop per new service package" — verbatim option α from the pre-round-2 framing. Round-2 B4 softened §6.7.6 to "planner picks α/β/γ" but missed §6.7.9's sibling RiskNote. Same propagation-orphan failure mode as C2 (round 3) and D1 (round 4): a softening fix at site X leaves a sibling section Y referencing the pre-fix state. **Fix**: rewrite §6.7.9 Mitigation to be option-agnostic — covers all three cuts (α / β / γ) with the same `blocked_by` discipline.
- **D5 round-4 label OVERRIDE → Unmitigated, subsumed by E1**: round-4 falsification flagged D5 (§6.7.6 β option-framing residual) as Mitigated; round-5 self-attack overrode to Unmitigated as the symptom of the same E1 orphan. The E1 fix closes both.
- **Orchestrator-side propagation audit — performed before round-6 spawn**: per dev call, orchestrator visually-scanned the full SKETCH.md for stale references that softening fixes might have left behind. Patterns checked: α-prescriptive sub-drop wording ("one sub-drop per", "the planner SHOULD prefer"); deictic branch references ("current branch", "this branch"); v-naming ("v1", "v2", "version 1", "version 2"); stale tool counts ("15 tools"); stale package counts ("8 packages", `dql/`); stale `MCPInstanceConfig` Drop-1 attribution ("Drop 1 introduces the type"). **Result: only E1 (line 241) found.** All other prior fixes (D1, C1, C2, C3, C5, B1+B9, B2, B4, B7, A1, A2, A4, A10, F1-F9, F12, F14) verified consistent across the sketch.

Round-5 sketch-QA verdicts at `SKETCH_QA_PROOF_R5.md` (PASS) + `SKETCH_QA_FALSIFICATION_R5.md` (FAIL — E1 only blocker, D5 override; closed in this revision). Round-6 sketch-QA spawns after this revision lands. Trajectory: 4 → 5 → 2 → 1 → 1; round 6 expected to land 0 if the propagation-orphan cycle is broken.

**Changelog — post-QA-round-4 revisions** (sketch-QA round 4 findings):

- **D1 (round-4 falsification UNMITIGATED) — required fix applied**: §2.6 said "current branch" (deictic) where the round-3 C2 attack's required-revision phrasing recommended literal `main`. Same A4-pattern under-specification: a planner subagent reading SKETCH.md later (post-merge, in a different worktree) might resolve "current branch" to something other than the original intent. **Fix**: replaced 2 occurrences of "current branch" in §2.6 with `` `main` `` (backtick-formatted).
- **D2-D7 (round-4 falsification Mitigated / Accepted)**: agent's self-attack flagged these as non-blockers (§2.6 A4 self-citation phrasing, §4.16 forward-tense residual in §4 current-state section, "trajectory converging" optimism, §6.7.6 β option-framing residual, §8 vs §2.6 lock-vs-open asymmetry, §6.4.2(c) "remaining caller migrates in same droplet" sizing contingency). No revisions per dev sign-off; round-5 sketch-QA may surface fresh attacks if any actually land.

Round-4 sketch-QA verdicts at `SKETCH_QA_PROOF_R4.md` (PASS) + `SKETCH_QA_FALSIFICATION_R4.md` (FAIL — D1 only blocker; D2-D7 self-flagged non-blockers). Round-5 sketch-QA spawns after this revision lands.

**Changelog — post-QA-round-3 revisions** (sketch-QA round 3 findings):

- **C1 (round-3 proof + falsification, paired) — already closed by preemptive edit**: §7.2 line 255 had `Drop 1 already introduces the type stub`, contradicting §5.1's post-round-2 fix that moved the type intro to Drop 2. Orchestrator caught this between proof's return and falsification's read; the §7.2 paragraph was rewritten before falsification finished. Round 4 verifies in tree.
- **C2 (round-3 falsification UNMITIGATED) — required fix applied**: B7's resolution ("Drop 1 lands on current branch; DROP_2 is independent" — dev statement) was recorded only in the round-2 changelog + `SKETCH_QA_FALSIFICATION_R2.md`, not in the sketch body. The A4 precedent (round 1) established that load-bearing design facts go in the sketch body, not in QA artifacts. **Fix**: new §2.6 declaring the branch policy in the boundary section.
- **C3 (round-3 falsification Mitigated → tightened on dev call)**: §5.1's new B2 rule (Shadow × Tool list) has explicit "symmetric inverse" wording; rules 1+2 (Capability × Tools) have the same logic without the explicit inverse statement. **Fix**: one-sentence lead-in to §5.1's rule list — "All rules below are bidirectional."
- **C5 (round-3 falsification Mitigated → clarified on dev call)**: §4.16's "new `MCPInstanceConfig` field on `mcpServer`" implicitly assumed Drop 1 footprint; post-B1+B9 fix the field lands in Drop 2. **Fix**: §4.16 reframed as forward-looking — "introduced in Drop 2 per §5.1; extended in Drops 3-4."
- **C4 (round-3 falsification Accepted, no revision)**: §6.7.6's three-option list (α / β / γ) presents options as equivalent; γ (two-phase) is arguably higher-parallelism under cascade workflow. Accepted — planner has decomposition autonomy per `AGENT_CASCADE_DESIGN.md §5.3`.

Round-3 sketch-QA verdicts at `SKETCH_QA_PROOF_R3.md` (FAIL; C1 + C2 propagation orphans) + `SKETCH_QA_FALSIFICATION_R3.md` (FAIL; C1 + C2 unmitigated, C3 + C5 Mitigated, C4 Accepted). Round-4 sketch-QA spawns after this revision lands. Trajectory converging: round 2 had 5 unmitigated; round 3 has 2; both surgical.

**Changelog — post-QA-round-2 revisions** (sketch-QA round 2 findings):

- **B1 + B9 (round-2 falsification UNMITIGATED — paired)**: §5.1 + §6.8 referenced `core.MCPInstanceConfig` as a Drop 1 type intro, smuggling the type past §8 open decisions and contradicting Drop 1's "no behavior change" invariant. **Fix**: Drop 1 introduces NO new types. Type intro moves to Drop 2 (the first axis-introducing drop). §5.1 last paragraph rewritten; §6.8 `MCPInstanceConfig` ContextBlock deleted.
- **B2 (round-2 falsification UNMITIGATED)**: §5.1 join-validation rule list missing Shadow × Tool list. **Fix**: added 5th rule — `--allow-tools=hylla.shadow.*` requires shadow context; `--shadow-source=...` requires shadow tools allowed. Both directions fail-loud.
- **B4 (round-2 falsification UNMITIGATED)**: §6.7.6 prescribed "one sub-drop per service package" but all 7 sub-drops touch shared `mcp_*.go` files, serializing via `_BLOCKERS.toml` into effectively flat work. **Fix**: §6.7.6 softened — sub-drop decomposition still MANDATORY per `AGENT_CASCADE_DESIGN.md §5.3`, but the cut is the planner's call (3 natural cuts listed: by-service-package, by-source-file, two-phase).
- **B7 (round-2 falsification — RESOLVED by dev)**: DROP_2 branching ambiguity. Dev clarified DROP_2 is independent; Drop 1 lands on current branch. Recorded in `SKETCH_QA_FALSIFICATION_R2.md`; no sketch revision needed.
- **Advisory 5.1 from round-2 proof**: drop's `PLAN.md` line 6 listed 8 packages including `dql/`. **Fix**: updated to 7 packages (`dql/` merged into `search/` per round-1 fix, missed in PLAN.md). One-line tweak alongside revisions.

Round-2 sketch-QA verdicts at `SKETCH_QA_PROOF_R2.md` (PASS) + `SKETCH_QA_FALSIFICATION_R2.md` (FAIL — closed in this revision). Round-3 sketch-QA spawns after this revision lands.

**Changelog — post-QA-round-1 revisions** (sketch-QA round 1 findings — all required + recommended revisions accepted by dev; QA round naming uses `_R2` suffix per `WORKFLOW.md` convention):

- **F1 (proof BLOCKER)**: §4.13 + §6.7.2 + §6.7.6 sizing math fixed — "~71k LOC" etc. were byte sizes, not lines. Real counts: `mcp_tools.go` 1817, `mcp_search.go` 564, `mcp_queries.go` 697, `mcp_logical_traversal.go` 669, `mcp_ingest.go` 977 (total ~4724 lines). §6.7.6 reasoning chain rebuilt around `AGENT_CASCADE_DESIGN.md §5.3` package-count rule.
- **F2 (proof MAJOR)**: §4.4 "15 tools" → "16 tools" (the bullet enumeration already had 16; lead-in fixed).
- **A1 (falsification UNMITIGATED)**: §6.4.2 expanded from "drop in-process MCP envelope" to address all four `tuiService` MCP responsibilities — explorer in-process envelope (drop), `StartMCP`/`StopMCP` lifecycle (keep), `explorerMCPServer()` (delete after explorer migration), chat-planner HTTP client (unchanged). New ACs in §6.5 + RiskNotes in §6.7.
- **A2 (falsification UNMITIGATED)**: §5 reframed — "five orthogonal axes" → "five independent axes with join validation at instance startup; conflicting tuples fail-loud with structured errors." Added §5.1 specifying when validation fires.
- **A4 (falsification UNMITIGATED)**: §8.6 (by-domain vs flat package split) moved out of "open decisions" — locked as decided in §2.5. §6 + §9 already presupposed by-domain; locking removes the smuggling.
- **A10 (falsification UNMITIGATED)**: §6.8 ContextBlocks gained `_BLOCKERS.toml` discipline cue per `AGENT_CASCADE_DESIGN.md §2.2`. New ContextBlock + corresponding RiskNote in §6.7.
- **F3-F9 / A3 / A5 / A6 / A8 / A12 (proof minor + falsification mitigated)**: cite-precision and tactical fixes — `registerTools` line span (24-211 → 19-212 for function span), chat-planner cite points at `runMCPToolLoop`, §3.1 SPAWN_PIPELINE.md range tightened with explicit drop_4c_6 SKETCH:112 argv cite, §3.3 `agents.toml` snippet reformatted to single-line match source, till-gdd attribution corrected (§3.5 line 160), `dql/` package merged into `search/` (8 service packages → 7), §6.5.4 soft "≤ ~30 lines" target replaced with testable invariant ("no DQL string literals or post-query filter logic in handler body"), §11 cites Hylla `github.com/evanmschultz/hylla@main` artifact_ref, §8.5 gained option (d) — schema-rewriting / advertised-schema-strips-bound-params.
- **F14 (proof minor)**: §6.6 ValidationPlan gained five sentinels — grep for "ingest pipeline entry once outside service pkg," `go.mod` diff for "no new external deps," DQL-keyword grep in handler bodies, chat-planner integration test, `explorerMCPServer` deletion grep.
- **F12 (proof minor)**: §6.7.6 strengthened — "planner judges" → "§5.3 mandates."

Round-1 sketch-QA verdicts at `SKETCH_QA_PROOF.md` + `SKETCH_QA_FALSIFICATION.md`. Round-2 sketch-QA spawns after this revision lands.

**Scope of this dir**: Drop 1 only (service-layer extraction). The sketch covers Drops 1–5 as the broader arc so sketch-QA + dev can attack the trajectory, not just one wave. Each downstream drop will get its own SKETCH when its turn comes.

**Authoring**: orchestrator-authored from this conversation's research (Hylla MCP architecture survey + Tillsyn drop_4c_6 SKETCH read). The planner subagent (Phase 1.2 of `WORKFLOW.md`) consumes this sketch and authors `PLAN.md` with droplet decomposition for Drop 1 only. Sketch-QA must pass before the planner is spawned.

---

## 1. Goal

Make Hylla a flexible primitives provider so any orchestrator (Tillsyn first, but no Tillsyn-specific assumptions baked in) can:

1. **Spawn Hylla as a stdio MCP** alongside the existing HTTP MCP — same binary, same handlers, different transport.
2. **Configure each MCP instance dynamically** — tool subset, scope (artifact / branch / package / sub-tree), capability tier (read-only / mutation / ingest), shadow-graph context — via CLI flags / a TOML profile file referenced from `.mcp.json` / env-var overrides.
3. **Drive graph-driven development (GDD)** — clone an artifact's graph to a shadow `artifact_ref`, let mutation-class agents add / edit nodes, add / edit edges, edit metadata, with the prior version of every row preserved by the schema's existing `version_start` / `version_end` machinery.
4. **Stay primitives-only** — Hylla does NOT name "planner" / "builder" / "qa" / "orch" or any other agent kind. Hylla accepts a config tuple; the orchestrator's per-agent settings file (e.g. Tillsyn's `agents.toml`) decides which agents get which tuple.
5. **Refactor CLI / TUI / MCP into thin frontends** over a shared backend service layer, eliminating the CLI inspect ↔ MCP `hylla.ingest` parallel-arg-handling duplication and TUI's MCP-envelope round-trip.

This sketch's `SKETCH.md` lives in `DROP_1`'s dir, but covers the whole 5-drop arc. `DROP_1`'s `PLAN.md` (sibling file) scopes only Wave 1 — service-layer extraction.

---

## 2. Boundary — primitives vs policy (HARD invariant)

- 2.1 **Hylla never names an "agent kind."** No code path branches on "is this a planner agent?" — that's policy, owned by the orchestrator. Hylla accepts a per-instance config and serves accordingly.
- 2.2 **Hylla's call-point contract is five independent axes** (see §5 for the orthogonality framing + join-validation rules) that compose into one config tuple per `hylla mcp` invocation:
  - **Transport** — `stdio` (new in Drop 2) or `streamablehttp` (existing).
  - **Tool list** — subset of registered tools advertised by this instance (Drop 2).
  - **Scope binding** — pre-bound input values (`artifact_ref`, `branch`, `path_prefix`, `node_id` (+ `subtree_only`)) injected by the server into each tool call before the handler runs (Drop 3).
  - **Capability** — `read` (default) / `mutation` (gates `graph_edit.*` + `shadow.*` tools) / `ingest` (gates `hylla.ingest`) — gating set at instance creation (Drop 4).
  - **Shadow** — optional shadow-graph context: source artifact + shadow target + auto-copy + auto-cleanup (Drop 4).
- 2.3 **"Full MCP for orch" is not a separate code path.** It's `--tier=full` (or fine-grained `--allow-tools=* --allow-mutation --allow-ingest --no-scope`) — one configuration of the same primitives the gated agents use.
- 2.4 **No baked-in Tillsyn knowledge.** Hylla supports stdio MCP because that's the standard `.mcp.json` shape Claude Code (and any other CLI host) uses; not because Tillsyn-the-orchestrator wants it. A devops adopter who wants to spawn Hylla from a shell script with `--allow-tools=hylla.search` should get the same behavior with no Tillsyn in the picture.
- 2.5 **By-domain service-layer package split is LOCKED.** Drop 1 creates 7 new packages at `internal/service/{search,artifact,refs,nav,node,run,ingest}/`. The flat-package alternative was considered and rejected: by-domain wins on testability (each package owns its table-driven test suite + DI), package-level documentation (one role per package), and isolation (a search-package change can't accidentally touch the ingest package). The flat alternative shortens the grep but worsens maintainability. Locked here so §6 / §9 don't presuppose the answer to a still-open decision.
- 2.6 **Drop 1 lands on `main`.** DROP_2 (per project `PLAN.md` — "Hylla SPEC.md, foundational specification for the rebuild on a new branch") is independent of Drop 1 and tracked separately. Drop 1's service-layer extraction stands alone on `main`; the rebuild branch is DROP_2's territory. Per the A4 precedent established in §2.5, load-bearing branch policy goes in the sketch body — not in changelogs or QA artifacts — so a planner subagent reading `SKETCH.md` standalone has full branching context.

---

## 3. Tillsyn-side anchor (where Hylla plugs in, evidence-cited)

Hylla doesn't need this section to be correct — Hylla is primitives-only. But the design must FIT Tillsyn's existing spawn-pipeline contract so dogfood adoption is one-line registration, not a porting exercise.

- 3.1 **Tillsyn writes `<bundle>/plugin/.mcp.json` per spawn** as the sole MCP injection seam (`/Users/evanschultz/Documents/Code/hylla/tillsyn/main/SPAWN_PIPELINE.md:51`). The spawned `claude` invocation uses `--bare --strict-mcp-config --mcp-config <bundle>/plugin/.mcp.json` (`tillsyn/main/workflow/drop_4c_6/SKETCH.md` §2 line 112), so the bundle's `.mcp.json` is the COMPLETE MCP surface — system + project + user `.mcp.json` files are skipped.
- 3.2 **Today only Tillsyn-MCP is registered in the bundle** (`SPAWN_PIPELINE.md:51`: `# Tillsyn-MCP self-registration (stdio child)`). Hylla is not wired in. Tillsyn's plan defers Hylla wiring to (a) Tillsyn dogfood overrides at `<this-repo>/.tillsyn/agents/` and (b) future `till-gdd` group, both post-dogfood.
- 3.3 **Tillsyn's `agents.toml` `tools_allow` lists tools by canonical name** including MCP-prefixed entries (`tillsyn/main/workflow/drop_4c_6/SKETCH.md` §4.2 line 205, verbatim — single line in source, reproduced single-line here):
  ```toml
  [agents.plan]
  tools_allow = ["Read", "Grep", "Glob", "Bash", "LSP", "mcp__plugin_context7_context7__resolve-library-id", "mcp__plugin_context7_context7__query-docs", "mcp__tillsyn__till_action_item", "mcp__tillsyn__till_comment"]
  ```
  Hylla tools would appear as `mcp__hylla__hylla_search`, `mcp__hylla__hylla_node_full`, etc. (verified against this session's env header — Hylla's own MCP tools surface to the orchestrator with the `mcp__hylla__hylla_*` canonical form, confirming `mcp-go`'s dot-to-underscore mapping).
- 3.4 **Tillsyn dogfood overrides ADD `mcp__hylla__*` to `tools_allow`** (drop_4c_6 SKETCH §26.W4-C line 1063 — quoted): *"Overrides ADD Hylla as top-priority evidence source; ADD `mcp__hylla__*` to tools_allow; ADD cross-references to WIKI.md + CLAUDE.md."* But the bundle `.mcp.json` doesn't yet register Hylla — that registration step is on Tillsyn's side and is a follow-up after Hylla ships stdio.
- 3.5 **`till-gdd` group is post-dogfood placeholder** (drop_4c_6 SKETCH §3.5 line 160 — `till-gdd` is "POST-DOGFOOD; Hylla-graph-driven; placeholder"). Hylla can ship stdio + scope + GDD primitives ahead of Tillsyn's till-gdd group — when Tillsyn turns till-gdd into substantive content it wires Hylla in.

---

## 4. Hylla-side current state (research findings, evidence-cited)

Findings below are from the Hylla MCP architecture survey conducted earlier in this conversation. Each claim cites a `path:line` or short snippet.

- 4.1 **MCP code lives in `internal/cli/mcp_*.go`**, NOT a separate `internal/mcp/` package. Files: `mcp.go`, `mcp_tools.go`, `mcp_runtime.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_graphs.go`, `mcp_runtime_sync.go`, `mcp_ingest.go`, `mcp_logical_traversal.go`, etc.
- 4.2 **Library**: `mark3labs/mcp-go` v0.46.0 (`internal/cli/mcp.go:16-17`). `NewStdioServer` is provided upstream; exact API surface in v0.46.0 needs Context7 verification before Drop 2.
- 4.3 **Transport: streamable HTTP only.** `internal/cli/mcp.go:165-168` rejects anything else: `if transport != "" && transport != "streamablehttp" { return ... fmt.Errorf("unknown MCP transport %q", options.Transport) }`. Default listen `:7389`, endpoint `/mcp`.
- 4.4 **16 tools registered as a static hard-coded sequence** in `internal/cli/mcp_tools.go:registerTools` (function span lines 19-212; `AddTool` call sequence lines 24-211). Each entry is a `server.AddTool(mcp.NewTool(name, ...options), handler)` call. No registry, no map, no init-time loop. Tools today:
  - `hylla.graph.list`, `hylla.config.refresh`, `hylla.dql.query`
  - `hylla.artifact.overview`, `hylla.artifact.metadata`, `hylla.artifact.list`
  - `hylla.run.list`, `hylla.run.get`
  - `hylla.search`, `hylla.search.keyword`, `hylla.search.vector`
  - `hylla.refs.find`, `hylla.graph.nav`, `hylla.node.full`
  - `hylla.ingest`, `hylla.task.get`
- 4.5 **`hylla.ingest` is the only mutating tool** today, and it mutates only via the structural+enrichment pipeline. No node-level / edge-level / metadata-level mutation tool exists.
- 4.6 **`artifact_ref` (+ optional `branch`) is the existing scope filter**, enforced at three layers (defense in depth): tool-handler `parseScopedRepoRef` + `resolveScopedRepoRef`, DQL `artifactBranchFilter` predicates, post-query `filterSearchHitsByRepoRef`. Required on `artifact.overview`, `artifact.metadata`, `refs.find`, `graph.nav`, `node.full`; required for vector search (`mcp_search.go:207-209`); optional elsewhere. (Phase 1 planner spot-check: the four scope-helper function names are package-private; sketch-QA-proof flagged them as Hylla-search misses; planner verifies during droplet authoring.)
- 4.7 **No `path_prefix` / `node_id` / `subtree_only` input on read tools today.** Schema has `artifact_subpath: string` (`resources/schema/dgraph_v25.dql:11`) but no tool surfaces it. Sub-package scoping requires (a) new tool inputs, (b) new DQL filter predicates — both modest changes.
- 4.8 **Mutation primitives at `ports.StoragePort`** (`internal/ports/storage.go`): `WriteStructural`, `WriteEnrichment`, `UpsertArtifactMetadata`, `UpsertArtifactIndex`, `CopyBranch(ctx, source, target ArtifactRef)`, `DeleteBranch(ctx, ArtifactRef)`, `TouchOpenStructuralMetadata`, `Close*Definition` family, `DeleteRun`, `ClearRunID`. **None exposed via MCP today.**
- 4.9 **`Service.CopyBranch` is the natural shadow-clone primitive** (`internal/ingest/activation/service.go:14-33`). It validates source/target same `artifact_id` + different ref, calls `storage.CopyBranch` ("duplicates all code nodes and edges from source to target with new UIDs" per `ports.StoragePort:87`), copies metadata, upserts artifact index. Already used by `tryBootstrapBranchBaseline` in `internal/cli/ingest_bootstrap.go`.
- 4.10 **Schema's `version_start` / `version_end` + `snapshot_start` / `snapshot_end` already implement "old version stays intact"** (`resources/schema/dgraph_v25.dql:23-39`). Mutations close the prior row (set `version_end := now()`) and write a new row (set `version_start := now()`); `delete` closes without write. Reads default to "current" (rows where `version_end IS NULL`); a future `as_of_version` query input would let callers see a prior row.
- 4.11 **Surface duplication: CLI inspect ↔ MCP `hylla.ingest`.** `Runner.runInspect` (`internal/cli/inspect.go`) and `mcp_ingest.go` both drive `internal/ingest/pipeline/Runner` but maintain SEPARATE arg-parsing / orchestration layers. Largest current duplication point.
- 4.12 **Query operations are NOT duplicated.** TUI explorer screens call MCP handlers in-process via `invokeExplorerTool` (`internal/cli/tui_adapter.go`) — same handler bodies as the HTTP MCP. Drift risk on read ops is low. Chat planner uses real HTTP MCP via `mcpclient.NewStreamableHttpClient` (called from `runMCPToolLoop` in `tui_adapter.go`).
- 4.13 **Service-layer candidates already clean** (no presentation/transport): `internal/ports/`, `internal/core/`, `internal/ingest/activation/Service`, `internal/ingest/pipeline/`, `internal/adapters/storage/dgraph/`. **Mixed (refactor candidates)**: `internal/cli/mcp_tools.go` (1817 lines), `internal/cli/mcp_search.go` (564 lines), `internal/cli/mcp_queries.go` (697 lines), `internal/cli/mcp_logical_traversal.go` (669 lines), `internal/cli/mcp_ingest.go` (977 lines) — ~4724 lines total across 5 files (line counts via `wc -l`).
- 4.14 **Per-process dgo client.** No long-lived daemon; `dgraph.NewStorage` opens a fresh gRPC connection per `hylla` process. Going from 1 dev session to N concurrent stdio children multiplies connections; tolerable for dogfood-scale (≤ ~10 concurrent agents).
- 4.15 **Tool schemas are hand-written via `mark3labs/mcp-go` option-builders.** No codegen. Pre-binding a parameter (locking `artifact_ref` to a specific value at instance creation) means cloning the option list with the bound builder removed and wrapping the handler to inject the bound value before the real handler runs.
- 4.16 **Config flow is layered already**: `core.DefaultConfig` → resolved file (`HYLLA_CONFIG` env > `--config PATH` > `.hylla/config.toml` > stable home) → `.hylla/.env` → env-var overrides → CLI-flag overrides (`internal/cli/config.go:58-87`). The future per-MCP-instance config layer (allowlist + scope + capability + shadow) is a localized addition — introduced in Drop 2 per §5.1, extended in Drops 3-4 — via new flags on `parseMCPArgs` + a new config layer on `mcpServer`. Drop 1 introduces NO new config types; this paragraph describes the slot Drops 2-4 fill.

---

## 5. Five independent axes with join validation — design summary

The five axes below are independent in API surface (each has its own flags / config keys / docs) but interact via validation rules. **Conflicting tuples fail-loud at instance startup with a structured error citing the violated invariant** — they don't propagate into runtime behavior.

| Axis | Today | Drop introducing it |
|---|---|---|
| Transport | streamablehttp only | **2** |
| Tool list | static 16 (no filter) | **2** |
| Scope binding | `artifact_ref` + `branch` only; required-or-not per tool | **3** |
| Capability gating | implicit (read + ingest); no UI | **4** |
| Shadow graph | none (`Service.CopyBranch` exists; no MCP surface) | **4** |

### 5.1 Join validation — when conflicts fire

`hylla mcp` parses CLI flags / profile file at startup, builds the `MCPInstanceConfig`, and runs join-validation BEFORE registering any tool. **All rules below are bidirectional** — a config tuple violates the rule whichever side is missing. The explicit "symmetric inverse" phrasing on rule 4 (Shadow × Tool list) is illustrative; the same logic applies to every rule. Known join constraints:

- **Capability × Tool list**: `--allow-tools=hylla.graph_edit.*` requires `--allow-mutation`. If absent → fail-loud with `mutation tool requested without --allow-mutation`.
- **Capability × Tool list**: `--allow-tools=hylla.ingest` requires `--allow-ingest`. Same fail-loud shape.
- **Shadow × Capability**: `--shadow-auto-copy=true` requires `--allow-mutation` (auto-copy is itself a mutation). Without mutation → fail-loud rather than silently no-op.
- **Shadow × Tool list**: `--allow-tools=hylla.shadow.*` requires shadow context (`--shadow-source=` + `--shadow-target=` or equivalent profile-file fields). Without shadow config, shadow tools have no source/target to operate on — fail-loud. Symmetric inverse: `--shadow-source=...` declared with NO `hylla.shadow.*` tool allowed is a dead config (shadow context with no tool to use it) — also fail-loud.
- **Scope × Tool list**: scope binding to a tool that doesn't accept the bound param (e.g. `--scope-path-prefix=...` with `--allow-tools=hylla.config.refresh`) → fail-loud at startup so agents don't get a half-bound surface.

Drops 2–4 each add the join rules for the axes they introduce; the rule set is finite and known at design time. **Drop 1 introduces NO new types and NO new axes** — pure refactor. The first axis-introducing drop (Drop 2 — transport + tool list) introduces `core.MCPInstanceConfig` and its validation entry point alongside the first axis it represents. Drops 3–4 extend the type with their respective fields + add their join rules.

---

## 6. Drop 1 — service-layer extraction (THIS DROP — Specify block)

### 6.1 Objective

Extract a typed Go service layer from `internal/cli/mcp_*.go` so CLI, TUI, and MCP transports all become thin shells over shared backend services. **Pure refactor. No behavior change.** Foundation for Drops 2–5: scope binding (Drop 3) needs a clean handler-to-service edge for the wrapper-injection pattern, and the shadow-graph primitives (Drop 4) need `internal/service/graph_edit/` to live somewhere coherent.

### 6.2 Proposed package layout

```
internal/service/
├── search/        # extract from internal/cli/mcp_search.go
│   ├── service.go        # Hybrid / Keyword / Vector + RawDQL (guarded)
│   ├── service_test.go
│   └── types.go          # SearchRequest / SearchResponse / Hit / RawDQLRequest / RawDQLResponse
├── artifact/      # extract from mcp_queries.go (overview/metadata/list)
├── refs/          # extract refs.find handler + DQL builders
├── nav/           # extract from mcp_logical_traversal.go (graph.nav)
├── node/          # extract node.full handler
├── run/           # extract run.list / run.get handlers
└── ingest/        # extract shared logic from mcp_ingest.go + inspect.go
```

`internal/service/graph_edit/` is NOT created in Drop 1 — that's Drop 4's deliverable (new MCP surface, not a refactor of existing code).

The `hylla.dql.query` handler lives at `internal/service/search/Service.RawDQL` (guarded raw DQL is part of the search domain — read-class access alongside typed search). No separate `dql/` package — `handleDQLQuery` is small and shares the search package's DI surface.

### 6.3 Each service package — invariants

- 6.3.1 **No `mcp-go` types in package signatures.** No `mcp.CallToolRequest`, no `mcp.CallToolResult`, no `mcp.NewTool`. Services accept typed Go structs and return typed Go structs.
- 6.3.2 **No Cobra types, no Bubble Tea types.** Services are surface-agnostic. CLI / TUI / MCP wire their own arg-parsing.
- 6.3.3 **Dependencies via `internal/ports/` interfaces.** `StoragePort`, `LedgerPort`, `Logger`, etc. — same DI pattern as existing clean packages (`internal/ingest/activation/Service`).
- 6.3.4 **One responsibility per package.** Search package does search (+ raw DQL). Artifact package does artifact metadata. No cross-package fan-out.
- 6.3.5 **Tests co-located** as `*_test.go`. Behavior-oriented assertions per `CLAUDE.md` § Tests.

### 6.4 Surface re-wiring

- 6.4.1 **MCP**: each handler shrinks: parse `mcp-go` args into the service's typed request struct → call `service.Op(ctx, req)` → marshal the typed response into `mcp.CallToolResult`. Schema declarations (option-builders) stay in `mcp_tools.go`.
- 6.4.2 **TUI**: `tuiService` owns four MCP-related responsibilities; this drop addresses all four explicitly so the refactor doesn't leave any silently destabilized.
  - **(a) Explorer screens — REWIRE.** Drop the `invokeExplorerTool` envelope round-trip in `tuiService.SearchGraph` / `ArtifactList` / `ArtifactOverview` / `GraphNav` / `NodeFull` / `RefsFind`. Each becomes a direct `service.Op(ctx, typedReq)` call. The translation from `args map[string]any` to typed request structs becomes a small per-op helper in `tui_adapter.go` (or `internal/cli/tui/` per planner's choice).
  - **(b) MCP server lifecycle (`StartMCP` / `StopMCP`) — UNCHANGED.** The TUI starts an HTTP MCP server (`App.startDefaultMCPWithAutoPort`) so the chat planner has something to talk to over the wire. Drop 1 does NOT change this; the lifecycle methods on `tuiService` keep their current behavior.
  - **(c) `tuiService.explorerMCPServer()` — DELETE after (a) lands.** This helper exists today only to construct an mcp-server instance whose handler functions `invokeExplorerTool` calls in-process. Once explorer screens migrate to direct service calls, no caller of `explorerMCPServer()` remains; delete it. If a builder finds a remaining caller during extraction, the planner is alerted and the call site migrates to direct service calls in the same droplet.
  - **(d) Chat-planner HTTP client — UNCHANGED.** Chat planner uses `mcpclient.NewStreamableHttpClient` (called from `runMCPToolLoop` in `tui_adapter.go`; tool-loop and notification client around lines 99 and 122-124). Drop 1 does NOT touch this path. ACs in §6.5 require integration coverage to confirm chat planner still works end-to-end after refactor.
- 6.4.3 **CLI**: `Runner.runInspect` and `Runner.runUpdate` call `internal/service/ingest/Service` directly. `mcp_ingest.go` becomes a thin transport-shape wrapper around the same service. Eliminates the parallel arg-handling duplication called out in §4.11.

### 6.5 AcceptanceCriteria (each is yes/no-verifiable)

- 6.5.1 7 service packages exist at `internal/service/{search,artifact,refs,nav,node,run,ingest}/` with package docstrings explaining role. The `hylla.dql.query` handler is served by `internal/service/search/Service.RawDQL`.
- 6.5.2 Every public function in `internal/service/**` has zero references to `mcp-go` types (`grep -rn 'mark3labs/mcp-go' internal/service/` returns empty).
- 6.5.3 Every public function in `internal/service/**` has zero references to Cobra (`spf13/cobra`) or Bubble Tea (`charmbracelet/bubbletea`) types in its signature.
- 6.5.4 No MCP handler in `internal/cli/mcp_*.go` contains DQL string literals, post-query filter logic, or DQL response normalization. Handlers parse `mcp-go` args, call a `service.Op(ctx, req)` function, and marshal the typed response. Verified by grep for DQL keywords (`uid(`, `eq(`, `func:`, `@filter`) — must return zero matches in handler-body files (option-builder schema declarations remain in `mcp_tools.go` and may include literal type names in arg specs; the grep targets handler bodies, not schema declarations).
- 6.5.5 **TUI's four MCP responsibilities** (per §6.4.2) verified independently:
  - **(a)** `tuiService.SearchGraph` / `ArtifactList` / `ArtifactOverview` / `GraphNav` / `NodeFull` / `RefsFind` call `service.*` directly; `grep -rn 'invokeExplorerTool' internal/cli/` returns no callers in the explorer-screen code.
  - **(b)** TUI's `StartMCP` / `StopMCP` server lifecycle is unchanged; `App.startDefaultMCPWithAutoPort` still launches the HTTP MCP server. Verified by integration test (`6.6.9`) that the chat planner connects after refactor.
  - **(c)** `tuiService.explorerMCPServer()` is deleted; `grep -rn 'explorerMCPServer' internal/cli/` returns no production callers (test-file-only matches OK if they reference deletion).
  - **(d)** Chat-planner HTTP client path is intact; `mcpclient.NewStreamableHttpClient` callers are unchanged.
- 6.5.6 CLI inspect / update + MCP `hylla.ingest` both call `internal/service/ingest/Service` — verified by grep that the ingest pipeline entry point (`pipeline.Runner` constructor or equivalent) appears exactly once outside the service package (in tests).
- 6.5.7 `mage check` green from a clean tree.
- 6.5.8 Coverage stays ≥ 70% per `CLAUDE.md` § Build Verification. Coverage delta on touched packages should be zero or positive.
- 6.5.9 No new external deps. Verified by `go.mod` diff: zero added module lines vs. the drop-start commit.

### 6.6 ValidationPlan

- 6.6.1 **Existing test suite passes unchanged.** Pure refactor invariant — if a test fails after extraction, the extraction broke behavior.
- 6.6.2 **New per-service-package tests** with table-driven cases for each public function. Coverage target ≥ 70% for every new package.
- 6.6.3 **Sentinel grep test in CI**: `grep -rn 'mark3labs/mcp-go\|spf13/cobra\|charmbracelet/bubbletea' internal/service/` must return no matches. Encoded as a magefile target if not already present. Validates 6.5.2 + 6.5.3.
- 6.6.4 **Cross-surface equivalence test**: spin up an MCP server in test, call `hylla.search` via the MCP client, also call `service.Search` directly, also call the TUI's `tuiService.SearchGraph` — assert all three return identical results for the same input. One test per query operation.
- 6.6.5 `mage check` from primary worktree per `WORKFLOW.md` Phase 6. `gh run watch --exit-status` until CI green. Validates 6.5.7.
- 6.6.6 **Ingest pipeline grep sentinel** (validates 6.5.6): `grep -rn '<pipeline-entry-symbol>' internal/ --include='*.go' | grep -v '_test.go' | grep -v 'internal/service/ingest'` returns zero matches.
- 6.6.7 **`go.mod` diff sentinel** (validates 6.5.9): `git diff <drop-start-sha>..HEAD -- go.mod` shows zero added `require` lines.
- 6.6.8 **DQL keyword grep in handlers** (validates 6.5.4): `grep -rn 'uid(\|eq(\|func:\|@filter' internal/cli/mcp_*.go` excluding option-builder schema lines returns zero matches in handler bodies.
- 6.6.9 **Chat-planner end-to-end integration test** (validates 6.5.5b + 6.5.5d): spin up TUI in test mode, send a chat-planner-routed query that uses MCP tools (e.g. ask the planner to search the graph), assert response is non-empty + no errors. Confirms HTTP MCP path + chat-planner remain intact.
- 6.6.10 **`explorerMCPServer` deletion grep** (validates 6.5.5c): `grep -rn 'explorerMCPServer' internal/cli/` excluding deletion-comment files returns zero production callers.

### 6.7 RiskNotes

- 6.7.1 **DQL builders in `mcp_search.go` / `mcp_queries.go` are intricate.** Risk of subtle behavior change during extraction (off-by-one in query construction, lost `artifactBranchFilter` predicate, wrong post-filter ordering). Mitigation: extract DQL builders verbatim where possible; behavior-focused tests catch drift.
- 6.7.2 **`mcp_ingest.go` is the largest single-file extraction** (977 lines) and the only place where the CLI/MCP duplication is non-trivial. Risk of merging two arg-handling layers and losing a CLI-specific flag or MCP-specific arg. Mitigation: line-by-line audit; sentinel CLI-flag test + MCP-arg test for every existing input.
- 6.7.3 **TUI `tuiService.SearchGraph` snippet today**: `invokeExplorerTool(ctx, "hylla.search", args, server.handleSearch)`. Replacing with `service.Search(ctx, req)` requires translating `args map[string]any` to a typed request struct — that translator becomes a new TUI-side function. Risk: forgetting an optional arg. Mitigation: every `args` field today has an explicit translator-function input; sentinel TUI integration test confirms parity.
- 6.7.4 **Chat planner uses real HTTP MCP via `mcpclient.NewStreamableHttpClient`** (called from `runMCPToolLoop` in `tui_adapter.go`). That path expects a server interface, NOT direct service calls. Drop 1 must NOT change it. Mitigation: explicit AcceptanceCriterion 6.5.5d; integration test 6.6.9 that chat planner still works against the HTTP server.
- 6.7.5 **The static `registerTools` sequence is hand-built option-builders**; refactoring handler bodies must NOT mutate the schema declarations. Schema stays at `mcp_tools.go:24-211`; only the handler call-path changes. Mitigation: review explicit schema-line-count diff (should be near zero).
- 6.7.6 **Sub-drop decomposition is MANDATORY; the cut is the planner's call.** Drop 1 spans 5 source files (`internal/cli/mcp_tools.go` 1817 lines, `mcp_search.go` 564, `mcp_queries.go` 697, `mcp_logical_traversal.go` 669, `mcp_ingest.go` 977 — total ~4724 lines) being decomposed into 7 new service packages. Per `AGENT_CASCADE_DESIGN.md §5.3` ("if a planner node's output contains more than one Go package OR more than one distinct domain concern OR more than ~10 droplets, it must decompose into child planners instead of emitting droplets directly"), 7 new packages exceeds the 1-package threshold and **MANDATES sub-drop decomposition**. Three natural cuts the planner can choose between:
  - **(α) By service package** — 7 sub-drops, one per `internal/service/<domain>/`. Clean domain boundary, but every sub-drop edits shared `internal/cli/mcp_tools.go` handlers — sub-drops serialize via `_BLOCKERS.toml` per §6.7.9. Effective parallelism low; sub-drop bookkeeping non-trivial.
  - **(β) By source file** — 5 sub-drops, one per `mcp_*.go` source file (`mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_tools.go` rewiring, `mcp_ingest.go`). Each sub-drop owns one source file's extraction. Higher parallelism on the per-source-file extraction; the `mcp_tools.go` sub-drop is the rewiring pass that touches every service package.
  - **(γ) Two-phase** — Phase 1: service-package skeletons (parallel droplets, one per package, no shared-file edits). Phase 2: handler rewiring (serialized droplets editing `mcp_tools.go`, `mcp_ingest.go`). Maximizes parallelism on Phase 1; tightest sequencing on Phase 2.
  - The planner determines the optimal cut at Phase 1.2 given the shared-package serialization constraint per §6.7.9 + the cascade design's "depth driven by domain, not constant" rule (`AGENT_CASCADE_DESIGN.md §5.3`). Whatever the cut, sub-drops sharing the `internal/cli` package — which Drop 1 touches via `mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`, `tui_adapter.go` (per §6.4.2a), and `inspect.go` / `update.go` (per §6.4.3) — MUST serialize via explicit `blocked_by` per §6.7.9.
- 6.7.7 **`mage check` runs `mage ui:golden` + `mage ui:vhs`** which exercise TUI surfaces (sketch-QA-proof flagged this transitivity claim as unverified — Phase 1 planner spot-check: confirm via `mage -l` and the magefile's `Check` target). Risk that direct-service-call refactor in TUI breaks a golden file. Mitigation: golden review per `tui-golden-review` skill if a golden flips during builder rounds.
- 6.7.8 **TUI's `tuiService` owns four MCP roles** (per §6.4.2). Risk: rewiring (a) without addressing (b)(c)(d) silently destabilizes chat planner or leaves dead code. Mitigation: ACs 6.5.5a-d each verified independently; integration test 6.6.9 closes the chat-planner risk.
- 6.7.9 **`_BLOCKERS.toml` discipline.** Drop 1's footprint inside the `internal/cli` package spans `mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go` (handler bodies + DQL builders), `tui_adapter.go` (per §6.4.2a — TUI explorer rewire + `explorerMCPServer` deletion), and `inspect.go` / `update.go` (per §6.4.3 — CLI ingest re-route). Per `AGENT_CASCADE_DESIGN.md §2.2`, droplets sharing a package MUST have explicit `blocked_by` (a Go package is one compile unit; parallel builders trip over each other's `mage checkPkg <pkg>` runs). Mitigation: per §6.7.6, sub-drop decomposition is required and the planner picks the cut (α / β / γ). Whichever cut: droplets sharing the `internal/cli` package MUST serialize via explicit `blocked_by` — recorded inline in the relevant `PLAN.md` and in `_BLOCKERS.toml` per `WORKFLOW.md` § "_BLOCKERS.toml — Sibling Blocker Ledger." For α / β where multiple sub-drops touch the same package, sibling sub-drop blockers mirror the rule at the higher level; for γ, the rewiring phase serializes internally.

### 6.8 ContextBlocks

- **constraint** (critical): no behavior change. Pure refactor. Existing tests pass unchanged.
- **constraint** (critical): no `mcp-go` / Cobra / Bubble Tea types appear in `internal/service/**` package signatures.
- **constraint** (critical): TUI's `StartMCP` / `StopMCP` server lifecycle is UNCHANGED. Chat planner uses HTTP MCP — that path stays intact end-to-end. Only TUI explorer screens drop the in-process MCP envelope; `tuiService.explorerMCPServer()` is deleted after explorer migration.
- **constraint** (high): MCP schema declarations (option-builders) stay in `mcp_tools.go`; only handler bodies move.
- **constraint** (high): droplets touching the `internal/cli` package (mcp_*.go schema/handler files, `tui_adapter.go` for TUI rewire per §6.4.2a, `inspect.go` / `update.go` for CLI ingest re-route per §6.4.3) MUST be serialized via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2` (droplets sharing a package MUST have explicit `blocked_by` — a Go package is one compile unit). Sub-drop decomposition is required per §6.7.6 — the planner determines the optimal cut from options α (by service package) / β (by source file) / γ (two-phase) given this package-level serialization constraint. Sibling sub-drops with disjoint `paths` / `packages` may run in parallel.
- **decision** (normal): by-domain package split is LOCKED — 7 packages: `search`, `artifact`, `refs`, `nav`, `node`, `run`, `ingest`. The `hylla.dql.query` handler is served by `search.RawDQL` (guarded raw DQL is part of the search domain). See §2.5.
- **decision** (normal): `internal/service/graph_edit/` deferred to Drop 4 (it's new surface, not a refactor of existing code).
- **decision** (normal): tool names stay dot-style (`hylla.search`); `mcp-go` maps to `mcp__hylla__hylla_search` canonical form. No rename. Context7 verification of `mark3labs/mcp-go` v0.46.0 dot-name handling deferred to Drop 2's first droplet per §7.1.
- **reference** (normal): research findings from this conversation's Hylla MCP architecture survey.
- **reference** (normal): `AGENT_CASCADE_DESIGN.md` §2 — droplet sizing; §2.2 — droplets-share-package serialization; §5.3 — sub-drop decomposition mandate.
- **warning** (high): DQL builder extraction is the highest behavior-drift risk; sentinel cross-surface equivalence tests are load-bearing.

---

## 7. Drops 2–5 — sketched at high level (each gets its own SKETCH later)

These are NOT specified at Specify-block depth here. The point is to anchor the arc trajectory so sketch-QA can attack "is Drop 1's refactor actually the right foundation for the downstream work?" Each downstream drop will get a dedicated SKETCH when its turn comes.

### 7.1 Drop 2 — stdio transport + tool allowlist

- Add `--transport=stdio` via `mark3labs/mcp-go`'s `NewStdioServer`. **Context7 check on v0.46.0's exact API surface is the first droplet.**
- Lift `registerTools` to a filterable slice of `{name, schemaOptions, handler}` entries.
- New CLI flags: `--transport={stdio|streamablehttp}` (default `streamablehttp` for back-compat), `--allow-tools=hylla.search,hylla.refs.find,...`, `--deny-tools=hylla.ingest`.
- Test target: `hylla mcp --transport=stdio --allow-tools=hylla.search` works as a Claude-Code-spawnable stdio child registered via `.mcp.json`.
- Sizing: small (~150–250 LOC + Context7 verification + tests). Single sub-drop probably; planner judges.

### 7.2 Drop 3 — scope binding + new tool inputs

- Extend `core.MCPInstanceConfig` with scope + capability + shadow fields. Drop 2 introduces the type with transport + tool-list fields (per §5.1); Drop 3 extends; Drop 4 adds shadow-mutation fields. Drop 1 introduces NO new types.
- Wrapper-injection pattern at the handler-to-service edge: pre-bound `artifact_ref` / `branch` / `path_prefix` / `node_id` / `subtree_only` injected into the typed request before the service call. User-supplied values for bound params handled per open decision §8.5.
- New tool inputs: `path_prefix`, `node_id`, `subtree_only` on `search`, `search.keyword`, `search.vector`, `refs.find`, `node.full`. (`graph.nav` already supports node-anchored traversal.)
- New CLI flags: `--scope-artifact-ref=`, `--scope-branch=`, `--scope-path-prefix=`, `--scope-node-id=`, `--scope-subtree-only`.
- TOML profile file: `--profile <path>` reads a single file expressing the full per-instance config; CLI flags still work for one-off invocations.
- Sizing: medium. Touches every read tool's handler + DQL builder.

### 7.3 Drop 4 — shadow graph + GDD primitives

- New `internal/service/graph_edit/Service` (this is the package deferred from Drop 1).
- New MCP tools (registered only when `--allow-mutation`):
  - `hylla.graph_edit.add_node` — input: `artifact_ref`, node spec → node ID.
  - `hylla.graph_edit.add_edge` — input: `artifact_ref`, src, tgt, relation → edge ID.
  - `hylla.graph_edit.update_metadata` — closes prior version, writes new version. Old row remains via `version_start/end`.
  - `hylla.graph_edit.remove_edge`.
- New MCP tools (shadow lifecycle):
  - `hylla.shadow.copy` — wraps `Service.CopyBranch`.
  - `hylla.shadow.delete` — wraps `Service.DeleteBranch`.
  - `hylla.shadow.diff` — what changed in shadow vs source (orchestrator review aid).
  - `hylla.shadow.merge` — apply shadow → source (gated additionally by `--allow-shadow-merge`; default off).
- `--shadow-auto-copy` triggers `Service.CopyBranch(source, shadow)` on first mutation if shadow ref absent. `--shadow-auto-cleanup` triggers `Service.DeleteBranch(shadow)` on graceful shutdown (default `false` — audit trail wins).
- Naming: capability-named (`graph_edit.*` works on shadow OR live; scope binding decides), NOT scope-named (`shadow.add_node` would bake scope into the tool name).
- Sizing: largest after Drop 1. Schema mutation surface; many tests.

### 7.4 Drop 5 — tier shorthand + Tillsyn integration docs

- `--tier=scoped-read | scoped-edit | full` shorthand for common (allow-tools + capability) combinations. Fine-grained flags remain authoritative.
- Documentation: how an orchestrator (Tillsyn or otherwise) writes `.mcp.json` to register Hylla. Includes example bundles per tier.
- No code beyond the tier-flag plumbing; mostly docs.
- Sizing: small.

### 7.5 Drop 6 (DEFERRED — out of MVP)

- Optional daemon mode if connection pressure becomes a real problem.
- Trigger criterion: ≥ ~10 concurrent agent spawns on a single dev machine OR measured DGraph connection-pool exhaustion in production dogfood telemetry.
- Out of MVP scope. Listed here so the arc is complete, not as a commitment.

---

## 8. Open decisions for the dev — ALL SIGNED OFF (2026-05-09)

**Status: ALL SIX DECISIONS LOCKED.** Original count was seven; §8.6 (by-domain vs flat package split) was locked in §2.5 per A4 round-1 fix. The remaining six were signed off by the dev on 2026-05-09 in one bundled accept. Per-decision resolutions below carry a `[LOCKED]` tag with the chosen option.

- 8.1 **Tool-name dot-vs-underscore. [LOCKED: dot-style.]** Hylla tools stay dot-style (`hylla.search`). `mcp-go` maps to `mcp__hylla__hylla_search` canonical form (verified). Rename would have broken TUI in-process callers + dev sessions that have `hylla.*` muscle memory.
- 8.2 **Capability tier names. [LOCKED: `scoped-read` / `scoped-edit` / `full`. NO `orch` alias.]** Tier names are pure-capability descriptors. The "orch" alias was rejected: `--tier=orch` would import a role concept, violating §2.1's primitives-only invariant.
- 8.3 **Shadow `auto_cleanup` default. [LOCKED: `false`.]** Shadows are retained until explicit cleanup; audit trail wins. Aligns with Tillsyn's archive-not-delete pattern (`feedback_tillsyn_enforces_templates`).
- 8.4 **Mutation tool naming. [LOCKED: `hylla.graph_edit.{add_node, add_edge, update_metadata, remove_edge}`.]** Capability-named (scope-orthogonal — same tool works on shadow or live; scope binding decides). Scope-named alternative (`hylla.shadow.add_node`) was rejected as it would bake scope into the tool name.
- 8.5 **User-supplied values for pre-bound params. [LOCKED: option (d) schema-rewriting; option (a) reject-on-conflict as fallback.]** Bound params are STRIPPED from the advertised tool input schema, so agents physically cannot send a value for a bound param (their MCP client would refuse with a schema error). Agent prompt errors get caught client-side rather than propagating to the server. Option (a) reject-on-conflict is the fallback for any param that can't be schema-stripped (e.g. a required-by-construction param whose schema doesn't allow optional removal).
- 8.6 **CLI-flag vs env-var support. [LOCKED: BOTH.]** Tillsyn uses CLI flags via `args` field in `.mcp.json`; env vars (`HYLLA_SCOPE_ARTIFACT_REF=`, `HYLLA_ALLOW_TOOLS=`, etc.) are supported for ad-hoc dev shells.

---

## 9. Test plan (Drop 1 specific; Drops 2–5 will define their own)

- 9.1 **Existing test suite passes unchanged.** Pure-refactor invariant; if a test fails, the extraction broke behavior.
- 9.2 **Per-service-package tests** with table-driven cases. Every public function in `internal/service/{search,artifact,refs,nav,node,run,ingest}/` has at least one happy-path test + one error-path test. Coverage target ≥ 70%.
- 9.3 **Cross-surface equivalence tests.** For each query operation (search, refs.find, graph.nav, node.full, artifact.overview, artifact.metadata, run.list, run.get): one test that calls the operation via (a) MCP client over HTTP, (b) `service.Op` directly, (c) TUI's `tuiService.OpName` — and asserts identical results.
- 9.4 **Sentinel grep target.** Magefile target (or CI script) that fails on `grep -rn 'mark3labs/mcp-go\|spf13/cobra\|charmbracelet/bubbletea' internal/service/`. Catches accidental transport-type leaks during future development.
- 9.5 **`mage check` green** from primary worktree. `gh run watch --exit-status` until CI green.
- 9.6 **`mage integration` is opt-in** — only run if a droplet's scope explicitly touches live provider / config / MCP enrichment behavior. Drop 1 should not need it.

---

## 10. Out of scope (this drop)

- Stdio transport — Drop 2.
- Tool allowlist / denylist — Drop 2.
- Scope binding (pre-bound `artifact_ref` etc.) — Drop 3.
- New tool inputs (`path_prefix` / `node_id` / `subtree_only`) — Drop 3.
- TOML profile file — Drop 3.
- Capability gating UI — Drop 4.
- Shadow-graph MCP tools — Drop 4.
- Graph-edit MCP tools — Drop 4.
- Tier shorthand — Drop 5.
- Tillsyn-side `.mcp.json` registration — Tillsyn's responsibility (their dogfood overrides + future till-gdd group).
- Daemon mode — Drop 6 (deferred).

---

## 11. References

### Hylla code (cited above; orchestrator-owned context for sketch-QA)

- `internal/cli/mcp.go:16-17` — `mark3labs/mcp-go` import.
- `internal/cli/mcp.go:165-168` — transport reject (`streamablehttp` only).
- `internal/cli/mcp_tools.go:19-212` — `registerTools` function span. `AddTool` call sequence at lines 24-211.
- `internal/cli/mcp_search.go:207-209` — vector-search `artifact_ref` requirement.
- `internal/cli/tui_adapter.go` — `invokeExplorerTool` envelope round-trip.
- `internal/cli/tui_adapter.go` `runMCPToolLoop` — chat-planner HTTP MCP client (`mcpclient.NewStreamableHttpClient`) callsite. Tool-loop and notification client around lines 99 and 122-124.
- `internal/cli/inspect.go` + `internal/cli/mcp_ingest.go` — CLI ↔ MCP ingest duplication.
- `internal/ingest/activation/service.go:14-33` — `Service.CopyBranch`.
- `internal/cli/ingest_bootstrap.go` — `tryBootstrapBranchBaseline` is the only current `CopyBranch` caller.
- `internal/ports/storage.go:11-90` — full `StoragePort` (95 methods, mutation primitives).
- `resources/schema/dgraph_v25.dql:4-12` — `artifact_id`, `artifact_kind`, `artifact_ref`, `branch` indexed predicates.
- `resources/schema/dgraph_v25.dql:11` — `artifact_subpath` predicate (unused by tools today).
- `resources/schema/dgraph_v25.dql:23-39` — `version_start/end`, `snapshot_start/end` machinery.
- `internal/cli/config.go:58-87` — `ResolveConfig` layered config flow.

### Tillsyn-side anchors (cited above; quoted verbatim)

- `tillsyn/main/SPAWN_PIPELINE.md:51` — bundle `.mcp.json` self-registers Tillsyn-MCP only.
- `tillsyn/main/SPAWN_PIPELINE.md:26-31` — Path A vs Path B plugin-load distinction.
- `tillsyn/main/workflow/drop_4c_6/SKETCH.md` §2 line 112 — `--bare --strict-mcp-config --mcp-config` argv shape.
- `tillsyn/main/workflow/drop_4c_6/SKETCH.md` §3.5 line 160 — `till-gdd` is post-dogfood placeholder ("placeholder; populate post-dogfood").
- `tillsyn/main/workflow/drop_4c_6/SKETCH.md` §4.2 line 205 — `agents.toml [agents.<kind>] tools_allow` example (single-line in source; MCP tools listed by canonical name).
- `tillsyn/main/workflow/drop_4c_6/SKETCH.md` §26.W4-C line 1063 — Tillsyn dogfood overrides ADD `mcp__hylla__*`.

### Hylla project rules

- `CLAUDE.md` — orchestrator role boundary, agent bindings, build verification, Go development rules.
- `AGENT_CASCADE_DESIGN.md` — droplet sizing, planner-calls-planner, depth-driven-by-domain.
- `workflow/drops/WORKFLOW.md` — phase order, file lifecycle, Agent Spawn Contract.
- **Hylla self-ingest source**: `github.com/evanmschultz/hylla@main` (per `CLAUDE.md § Hylla Self-Ingest Baseline`; the only artifact_ref Hylla queries should target).

---

## 12. Status — sketch CONVERGED, Phase 1.2 in progress

1. ✓ Sketch-QA round 1 — landed; first revision applied.
2. ✓ Sketch-QA round 2 — landed (proof PASS / falsification FAIL B1+B9, B2, B4, B7); second revision applied.
3. ✓ Sketch-QA round 3 — landed (FAIL/FAIL C1, C2, C3, C5; C4 accepted); third revision applied.
4. ✓ Sketch-QA round 4 — landed (proof PASS / falsification FAIL D1; D2-D7 non-blockers); fourth revision applied.
5. ✓ Sketch-QA round 5 — landed (proof PASS / falsification FAIL E1; D5 override subsumed); fifth revision applied + 5-axis propagation audit.
6. ✓ Sketch-QA round 6 — landed (proof PASS / falsification FAIL F1, package-vs-file scope orphan); sixth revision applied F1 at 3 sites + 6-axis propagation audit.
7. ✓ Sketch-QA round 7 — landed (proof PASS / falsification PASS; G1-G7 all stylistic-or-vacuous). **Cycle broken on round 6's catch + round-7 verification**. Trajectory: 4 → 5 → 2 → 1 → 1 → 1 → **0**.
8. ✓ Dev sign-off on the six remaining §8 open decisions (2026-05-09): 8.1-8.6 all LOCKED as recommended (see §8 inline tags).
9. **NOW: Phase 1.2 of `WORKFLOW.md`** — orchestrator spawned `go-planning-agent` (round 1, L1) with this sketch + drop's `PLAN.md` reference + §8 LOCKED inputs. Planner authors `PLAN.md` Planner section with sub-drop decomposition for Drop 1 (per §6.7.6 mandate — cut from options α/β/γ given shared-package serialization constraint per §6.7.9).
10. Phase 2 (plan-QA twins on planner output) spawns after planner returns.
11. Loop Phase 1-3 until plan-QA passes; flip drop's `PLAN.md` header `state: building`; Phase 4-7 follow.

Soft refinement deferred to Phase 7 closeout: codify the 6-axis multi-axis post-fix audit checklist in `WORKFLOW.md` so Drop 2+ sketches start from the same discipline.

NO code changes until Phase 4 builds the first droplet.
