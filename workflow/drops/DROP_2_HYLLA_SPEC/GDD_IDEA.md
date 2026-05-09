# DROP_2 — Graph-Driven Development (GDD) idea / vision input for SPEC synthesis

**Status**: dev-stated vision, captured 2026-05-09 during DROP_2 build phase. Input to orch synthesis of `main/SPEC.md` §4 (cross-artifact graph + concept-edge model), §5 (capability axes + dynamic stdio MCP), §6 (polyglot tree-sitter), §8 (consumer contracts), §10 (migration / dogfooding). NOT a SPEC commitment in itself — orch absorbs into SPEC at synthesis time.

**Scope**: this doc captures the dev's rebuild GDD vision in enough detail that SPEC synthesis can reference it section-by-section. Orchestrator-authored from dev's verbal description + DROP_1 SKETCH.md (post-round-7 PASS, §8 LOCKED) + project memories `feedback_no_v2_naming.md`, `project_hylla_pre_mvp.md`, `project_hylla_rebuild_gdd_vision.md`, `feedback_hylla_feedback_rebuild_only.md`.

---

## 1. Vision statement

The rebuild is Hylla as a **flexible primitives provider** for graph-driven development. Each consumer (user / project / app) defines its own agents' MCP gate; Hylla never dictates what consumers expose. Consumers compose arbitrary GDD flows from the same primitives — the dev's example flow below is one of many valid shapes.

The five orthogonal MCP axes from DROP_1 SKETCH §5 (transport / tool list / scope binding / capability / shadow) become the **dynamic-config tuple** consumers configure per spawn. The rebuild keeps the primitives-not-policy boundary that DROP_1 §2 establishes.

When the rebuild + Tillsyn both ship, dogfood GDD-via-Tillsyn for all additional Hylla development.

---

## 2. Invariants the rebuild must preserve

- 2.1 **Primitives, not policy.** Hylla never names "planner" / "builder" / "qa" / "orch" or any other agent kind. Hylla accepts a config tuple per spawn; the consumer's per-agent settings file (e.g. Tillsyn's `agents.toml`) decides which agents get which tuple. Carried verbatim from DROP_1 SKETCH §2.1.
- 2.2 **Consumer-defined gating.** Hylla does not decide what its consumers' agents may access. Consumers gate by project / repo / version / snapshot / branch / package / sub-tree / specific node IDs / tool subset / capability tier. Hylla supports the gates; consumers choose them.
- 2.3 **No HTTP MCP transport in the rebuild.** Stdio only. `streamablehttp` is the current-tree path that DROPS_1's Drop 2 adds stdio alongside — the rebuild starts post-DROP_5 with HTTP gone.
- 2.4 **Polyglot tree-sitter from day one.** The current-tree parser at `internal/adapters/parser/treesitter/parser.go` already uses `tree-sitter/go-tree-sitter` (NOT Go-AST as the DROP_2 inventory initially mis-stated — see plan-QA-Round-1-2.1 Finding 1.1). The polyglot work is grammar registration + language-agnostic DTOs + per-language structural mappers, NOT an engine swap. `LSPPort` and `ParserPort` couple to `internal/lang/go` DTOs today; rebuild replaces those with grammar-neutral DTOs.
- 2.5 **Hexagonal architecture, interface-first ports, decoupling.** Per `~/.claude/projects/.../memory/project_hylla_rebuild_gdd_vision.md`. Service-layer extraction from DROP_1 is the foundation; the rebuild deepens it.
- 2.6 **GDD primitives are first-class.** `hylla.graph_edit.{add_node, add_edge, update_metadata, remove_edge}` (LOCKED in DROP_1 §8.4) + `hylla.shadow.{copy, delete, diff, merge}` are core surfaces, not bolt-ons.
- 2.7 **Token efficiency is non-negotiable.** The MCP must be (a) low-token to use, (b) clear / easy, (c) cover ALL NECESSARY functionality without bloat, (d) dynamically generated per consumer config so agents are gate-kept by construction (no token waste deciding what's allowed; no overreach).
- 2.8 **`0.x.y` forever** semver per `hylla-architecture.md §6.3`. Pre-MVP rebuild stays pre-1.0.

---

## 3. Consumer-defined MCP gating model

### 3.1 The five orthogonal axes (DROP_1 SKETCH §2.2 + §5)

| Axis | What the consumer chooses | LOCKED via |
|---|---|---|
| **Transport** | `stdio` (only choice in the rebuild — HTTP dropped) | rebuild invariant |
| **Tool list** | Subset of registered tools advertised by this instance (e.g. `--allow-tools=hylla.search,hylla.refs.find`) | DROP_1 §5 / §8.4 |
| **Scope binding** | Pre-bound input values injected before the handler runs: `artifact_ref`, `branch`, `path_prefix`, `node_id`, `subtree_only` | DROP_1 §5 / §8.5 schema-rewriting |
| **Capability tier** | `scoped-read` (default) / `scoped-edit` (gates `graph_edit.*` + `shadow.*`) / `full` (also `hylla.ingest` allowed) | DROP_1 §8.2 — no `orch` alias |
| **Shadow graph** | Source artifact + shadow target + `auto-copy` + `auto-cleanup` (default `false` per DROP_1 §8.3) | DROP_1 §8.3 |

The five axes are **independent in API surface** but **joined via validation rules at instance startup** (DROP_1 §5.1 — bidirectional fail-loud with structured errors).

### 3.2 Consumer-side gate composition

A consumer's config produces one tuple per spawn. Examples:

- **Read-only narrow planner**: `--transport=stdio --allow-tools=hylla.search,hylla.refs.find,hylla.node.full --tier=scoped-read --scope-artifact-ref=github.com/me/myproj@main --scope-path-prefix=internal/core/`
- **Mutation-class agent for shadow GDD**: `--transport=stdio --allow-tools=hylla.graph_edit.*,hylla.shadow.* --tier=scoped-edit --scope-artifact-ref=github.com/me/myproj@main --shadow-auto-copy=true --shadow-target=github.com/me/myproj@plan-shadow-2026-05-09`
- **Orchestrator-tier (Tillsyn dispatcher itself)**: `--transport=stdio --allow-tools=* --tier=full` (full surface, no scope binding — used by the orchestrator that decides what the gated agents get)

Consumers express tuples via:
- **CLI flags** (one-off invocations, dev shells).
- **TOML profile file** referenced from `.mcp.json` `args` (Tillsyn's pattern).
- **Env-var overrides** (per DROP_1 §8.6 — both supported).

### 3.3 Hylla's role: provide, never dictate

Hylla validates the consumer's tuple at startup, fails loud on conflicts (per §5.1 join rules), and serves the gated surface. It does NOT:
- Decide which agents get which tuple — that's the consumer's `agents.toml` / equivalent.
- Branch code on agent kind — there's no "is this a planner?" check anywhere.
- Bake in flow semantics — there's no "this is a plan-pass" assumption.

A consumer that wants a non-GDD flow (e.g. read-only debugging assistant; a static-analysis batch job) gets the same primitives and composes its own surface.

---

## 4. Dynamic MCP endpoint generation

### 4.1 The advertised-schema-rewriting pattern

Per DROP_1 §8.5 LOCKED: when scope binding pre-binds a parameter, the advertised tool schema **strips** the bound parameter from its input shape. An agent calling `hylla.search` against an instance bound to `artifact_ref=X` does NOT see `artifact_ref` as an input — saving tokens both at tool-discovery time (smaller schema) and at call time (one fewer parameter to think about).

The rebuild generalizes this:
- Bound params are stripped from the advertised input schema.
- Disallowed tools never appear in the advertised tool list.
- Capability-gated tools appear only when their tier is unlocked.
- Shadow tools only appear when shadow context is configured.

### 4.2 What the agent sees

The MCP an agent sees is **exactly the agent's allowed surface** — no more, no less. The agent never reads "this tool exists but you can't use it" — that tool simply isn't advertised. Token efficiency wins:
- No tokens spent ignoring inaccessible tools.
- No tokens spent passing parameters the server already knows.
- No tokens spent debugging permission errors that surface mid-call rather than at tool-discovery.

### 4.3 Validation at construction, not at call

All gating decisions happen at instance startup. Once the MCP is up, every advertised call is by-construction valid. Runtime errors are real errors (Dgraph down, malformed input the agent generated, etc.), not "this tool isn't allowed here."

This is what "agents gate-kept properly and not waste tokens" means in practice: the gate is in the schema, not in the response.

---

## 5. GDD flow — the dev's example

This is **one** valid flow. Consumers compose their own.

### 5.1 Spawn

- Consumer requests a temp graph copy. Default: `main` branch + latest commit. Configurable to any branch / version / snapshot the consumer can name.
- Hylla provides the primitive — `hylla.shadow.copy` (DROP_1 §7.3 / Drop 4) — wrapping `Service.CopyBranch` (DROP_1 §4.9 — `internal/ingest/activation/service.go:14-33`).
- The consumer's per-spawn config names source + shadow target + auto-cleanup policy.

### 5.2 Plan pass

- Planner agents make / update nodes-with-metadata in the shadow graph via `hylla.graph_edit.{add_node, update_metadata}`.
- Schema's `version_start` / `version_end` machinery (DROP_1 §4.10, `resources/schema/dgraph_v25.dql:23-39`) preserves prior rows automatically — every node mutation closes the old row and writes a new one. Time-travel is built in.
- Planner's agent kind is unknown to Hylla. Hylla just sees `mutation`-tier calls against the shadow.

### 5.3 Plan QA

- QA agents navigate the shadow graph via `hylla.graph.nav` + `hylla.refs.find` + `hylla.node.full` to verify the plan's structural completeness.
- All edges and metadata the planner added are queryable in the shadow without affecting the source (`main`) graph.
- QA agent's tier is `scoped-read` against the shadow.

### 5.4 Build pass

- Builder agents take new / updated nodes from the shadow → update specific code.
- This is the cross-graph step: the planner annotated NODES; the builder edits CODE based on those annotations.
- The builder writes Go (or any polyglot language). The shadow graph captured intent; the builder realizes intent in code.

### 5.5 Build QA

- QA sees `git diff` (the builder's actual code edits) + the actual code + a fresh Hylla ingest of the changed files with embeddings.
- Default ingest mode at this gate: **embeddings**. Configurable to `structural` (faster, no embeddings) or `full_enrichment` (LLM-summarized, slowest).
- The fresh ingest gives QA a current view of the post-edit graph alongside the planned shadow graph for diff.

### 5.6 Drop close

- Consumer commits + pushes the build pass's edits. The "drop" is whatever unit of work the consumer defined.
- Hylla doesn't know about the cascade workflow's drop concept — it just sees a `git push` and a (possibly) follow-up `hylla.ingest` from the consumer.

### 5.7 Post-commit ingest

- Graph updated with summaries per the user's enrichment setting:
  - `structural` — fast, no LLM.
  - `embeddings` — embeddings only (default for build-QA gate).
  - `full_enrichment` — LLM summaries for nodes / artifacts (slowest, most token-spending).
- The user's enrichment-mode config is per-artifact, not per-spawn — set at the project / repo level.

### 5.8 Cleanup

- Shadow auto-cleanup defaults to `false` (DROP_1 §8.3). Audit-trail wins; the shadow graph stays until explicit `hylla.shadow.delete`.
- Some consumers will want auto-cleanup; they can opt in.

---

## 6. Customization axes

The dev's flow above is one shape. The rebuild must allow others through composable primitives. Customization axes:

- 6.1 **Phase ordering**: a consumer that wants build-before-plan, or interleaved plan/build, or plan-without-shadow, gets the same primitives and composes its own ordering.
- 6.2 **Number of agent kinds**: 1, 3 (plan / build / qa), or N. Hylla doesn't care.
- 6.3 **Shadow scope**: full-artifact, sub-tree, single-node, or none. Per-spawn choice.
- 6.4 **Mutation surface**: read-only flows skip mutation tier entirely. Mutation flows pick which `graph_edit.*` tools they need.
- 6.5 **Enrichment cadence**: every commit, drop-end only, or never. Per-artifact config.
- 6.6 **QA depth**: structural-only QA, embedding-grep QA, full-LLM QA — composable from the same `search.*` / `nav` / `node.full` primitives.
- 6.7 **Multi-artifact flows**: a single consumer spawn can scope to N artifacts (cross-codebase analysis, codebase ↔ research-paper edges, etc.). The cross-artifact graph (SPEC §4) is the substrate; consumer flows traverse it.
- 6.8 **Custom tools**: out-of-scope for the rebuild (Hylla provides a fixed primitive set), but `hylla.dql.query` already gives a power-user escape hatch for arbitrary DQL queries when the named primitives don't fit.

---

## 7. Token-efficiency requirements (load-bearing)

- 7.1 **Schema-stripping**: bound params don't appear in advertised input schemas (DROP_1 §8.5).
- 7.2 **Tool-list filtering**: disallowed tools don't appear in `tools/list` responses.
- 7.3 **Capability-tier filtering**: tools above the tier don't appear.
- 7.4 **No "hidden" surface**: agents never see "this exists but you can't use it" — what's advertised IS what's allowed.
- 7.5 **Concise tool names**: dot-style `hylla.graph_edit.add_node` (LOCKED at DROP_1 §8.1). Each call's name is short enough that the orchestrator's `tools_allow` config stays manageable.
- 7.6 **Concise schemas**: input/output shapes carry only the fields the agent needs. Internal fields (`uid`, server-managed timestamps) are not exposed.
- 7.7 **Error messages name the rule**: when fail-loud fires, the error names the violated invariant (e.g. `mutation tool requested without --allow-mutation`) so the consumer's config gets fixed in one round-trip rather than guesswork.
- 7.8 **`## Hylla Feedback` corpus** (per `feedback_hylla_feedback_rebuild_only.md`) is the friction-evidence the rebuild MCP design must close. Every miss recorded during DROP_2's research droplets is input to a token-efficiency improvement in DROP_3+.

---

## 8. Dogfooding plan

After the rebuild + Tillsyn both ship:

- 8.1 Hylla itself becomes a Hylla consumer for its own dev. Tillsyn dispatches Hylla-rebuild dev agents with their per-kind tuples.
- 8.2 The Tillsyn `agents.toml` shape (DROP_1 §3.3) lists `mcp__hylla__*` tools per agent kind. Hylla-rebuild's own dev gets:
  - `plan` agents — `scoped-read` tier, `--scope-artifact-ref=github.com/evanmschultz/hylla@<branch>`, full `hylla.search.*` / `nav` / `node.full` / `refs.find` surface.
  - `build` agents — `scoped-edit` tier with shadow context, `graph_edit.*` for plan-time annotations, then code edits via the consumer's code-edit primitives.
  - `qa` agents — `scoped-read` against the shadow + the source, plus `git diff` from outside Hylla.
- 8.3 The polyglot work (DROP_3+) is dogfood-tested against Hylla's own Go code first; then sibling repos (`tillsyn`, `ta`); then cross-language consumer artifacts.
- 8.4 The customizability is dogfood-validated — Hylla's own dev flow is one shape; we test the primitives by building at least one other shape (a research-paper-graph dev flow, or similar) before declaring DROP_3+ MVP-ready.

---

## 9. How this informs the SPEC

The SPEC will absorb this doc at orch synthesis time:

- 9.1 **SPEC §1 (mission + invariants)**: §2.1–2.8 above carry forward as falsifiable design constraints.
- 9.2 **SPEC §3 (rebuild target invariants)**: per-surface "carry forward / redesign / drop" classification — most of the current-tree functional inventory carries forward; HTTP transport drops; polyglot DTOs replace Go-only DTOs.
- 9.3 **SPEC §4 (cross-artifact graph + concept-edge model)**: §5.7 (post-commit ingest) and §6.7 (multi-artifact flows) are the load-bearing inputs.
- 9.4 **SPEC §5 (capability axes + dynamic stdio MCP)**: §3 (gating model) + §4 (dynamic generation) + §7 (token efficiency) are the load-bearing inputs. The 5-axis tuple from DROP_1 §5 is the canonical capability model.
- 9.5 **SPEC §6 (polyglot tree-sitter)**: §2.4 above carries forward; the parser-mis-naming finding from DROP_2 plan-QA-1-2.1 Finding 1.1 sharpens the design (grammar registration + language-neutral DTOs, NOT engine swap).
- 9.6 **SPEC §7 (quality bars)**: testability / maintainability / extensibility metrics include "consumer can compose a non-GDD flow without code change" as an extensibility test.
- 9.7 **SPEC §8 (consumer contracts)**: §3.2 example tuples per consumer roadmap (Swift / TUI / Electron / Tillsyn / dogfood) — current call shapes (mostly "none" — three FE adapters are greenfield per droplet 2.3) and target call shapes (per the gating model).
- 9.8 **SPEC §10 (migration / dogfooding)**: §8 above is the dogfooding plan. Migration covers Tillsyn's existing `.mcp.json` registration shape — it stays compatible across DROP_3+ work.

---

## 10. Open design questions (for SPEC §11 deferred or later DROPs)

- 10.1 **Cross-artifact graph algorithm choices**. SPEC §4 names *what* must be supported (edges between any two artifacts with relation kind + algo provenance). The actual algorithms (embedding-cosine for code-code, concept-coverage for paper-paper, etc.) are rebuild-drop concerns. SKETCH §8.4 deferred this.
- 10.2 **Sibling-repo audit deferrals**. Per SKETCH §8.6 — Agent C surfaced none.
- 10.3 **Daemon-mode question**. DROP_1 §7.5 deferred. The rebuild ships per-process dgo clients (DROP_1 §4.14); daemon mode is a future refinement when concurrency pressure measurably bites.
- 10.4 **Cloud + auth boundary depth**. SPEC §9 covers this; `hylla-cloud-auth.md` is the planning input.
- 10.5 **Spec-driven development methodology adoption**. Per SKETCH §1.6 — narrative methodology for the SPEC interim shape; strict-schema methodology adoption deferred.
- 10.6 **Custom tool registration**. Out of scope for the rebuild — `hylla.dql.query` is the escape hatch. Possible future work.
- 10.7 **Tillsyn integration cadence**. Tillsyn's drop_4c_6 (referenced in DROP_1 §3) is in flight in parallel; the rebuild + Tillsyn dogfooding plan assumes both ship before sharing the dogfood path.
- 10.8 **Consumer-side flow metadata**. Should Hylla support an optional `flow_id` / `phase_id` per call (so consumers can correlate calls into their own flow record) without naming the flow itself? Recommend **yes** — allows consumer-side flow tracing without violating §2.1 primitives-not-policy. Surface as an optional MCP-level metadata field, not a tool input.

---

## 11. References

### Hylla orch context

- `~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/feedback_no_v2_naming.md`
- `~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/project_hylla_pre_mvp.md`
- `~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/feedback_hylla_feedback_rebuild_only.md`
- `~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/project_hylla_rebuild_gdd_vision.md`

### DROP_1 inputs (post-round-7 PASS, §8 LOCKED)

- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md` §1 (goal — primitives provider with 5 capability axes)
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md` §2 (boundary — primitives vs policy hard invariant)
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md` §5 (5 independent axes + join validation rules)
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md` §8 (LOCKED decisions: dot-style names, scoped-read/scoped-edit/full tiers, shadow auto_cleanup=false, graph_edit tool names, schema-rewriting pre-bind, both flags + env vars)

### DROP_2 inputs

- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md` (draft 3 — esp. §1 mission, §4 SPEC outline, §5 research fan-out)
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY.md` (current-tree inventory; 16 MCP tools, 8 surface families)
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_VISION_DISTILLATION.md` (planning-doc axes; 7+3 = 10 axes)
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_CONSUMER_CONTRACTS.md` (5-consumer priority chain; 3 FE adapters greenfield)
- `workflow/drops/DROP_2_HYLLA_SPEC/BUILDER_QA_PROOF_2.1.md` (treesitter parser-mis-naming finding — informs §2.4 above)

### Planning docs (consumed by Agent B; relevant to GDD vision)

- `hylla-planning/hylla-project.md` — overall vision, "Electron primary UI" framing, cross-artifact graph
- `hylla-planning/hylla-architecture.md` — three-tier model, dependency DAG, "0.x.y forever" semver, lykta as TUI adapter, Phase 1/2 split
- `hylla-planning/hylla-cloud-auth.md` — cloud + auth boundary

---

## 12. Open for orch synthesis

When orch authors `main/SPEC.md` after all 3 research droplets close:

- Read this file alongside the three `RESEARCH_*.md` deliverables.
- Use this doc as the substrate for SPEC §4 / §5 / §6 / §7.3 (extensibility metric) / §8 (consumer contract framing) / §10 (dogfooding).
- Carry forward the 5-axis tuple, the dynamic-schema-rewriting pattern, the consumer-defined gating principle, the GDD flow as ONE example (clearly marked as one shape, not the only shape), and the token-efficiency requirements verbatim.
- Open questions §10.1–10.8 land in SPEC §11 deferred unless dev resolves any during Phase 3 discuss.
- Per `feedback_hylla_feedback_rebuild_only.md`, each design choice in the SPEC's MCP sections must trace to either (a) a current-tree contract carried forward, or (b) a `## Hylla Feedback` entry the rebuild's design closes. No new constraints without evidence.
