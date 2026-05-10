# Drop 2 — Hylla SPEC.md (foundational specification for the rebuild on a new branch)

**Status**: pre-planning sketch — draft 3 (2026-05-09; revised after sketch-QA Round 2).

**Scope of this dir**: Drop 2 only — author `main/SPEC.md`. The rebuild itself spans many future drops downstream of the SPEC.

**Authoring**: orchestrator-authored from this conversation's scoping pass + sketch-QA Round 1 + Round 2 verdicts. The planner subagent (Phase 1.2 of `WORKFLOW.md`) consumes this sketch and authors `PLAN.md` with droplet decomposition for Drop 2 only. No Round 3 sketch-QA planned (Round 2 verdicts were `pass-with-revisions` / `pass-with-mitigations`; revisions in draft 3 are mechanical).

**Hylla is pre-MVP.** This sketch deliberately avoids successor-framing ("v2", "version 2", "next-gen Hylla", "Hylla 2", "second iteration", "successor", "Hylla successor", "Mark II", "revision 2"). The rebuild is *the design*; functionality parity is for internal continuity only. See `feedback_no_v2_naming.md` in orch memory.

---

## 1. Goal

Produce one durable artifact — `main/SPEC.md` — that:

1. **Inventories every contract + surface** Hylla currently exposes (CLI subcommands + flags, MCP tools, TUI screens, `internal/ports/*` interface methods, public service entrypoints, config seams, error classes, non-Go contract artifacts). Implementation internals are **out of scope** for the SPEC; they live in rebuild drop SKETCHes downstream.
2. **States the rebuild's invariants** as testable design constraints — no HTTP MCP transport, stdio-native with dynamic per-call config, polyglot tree-sitter ingestion from day one, GDD primitives core, primitives-not-policy boundary, hexagonal architecture with interface-first ports, "0.x.y forever" semver discipline per `hylla-architecture.md §6.3`.
3. **Absorbs the DROP_1 5-drop arc** as the rebuild's MCP baseline (stdio + tool allowlist + scope binding + capability + shadow / GDD primitives). Drop 1 is happening on the current tree as a refactor; the rebuild starts from the post-Drop-5 capability surface.
4. **Surfaces the cross-artifact graph + concept/category-edge model** from `hylla-planning/hylla-project.md` and `hylla-architecture.md` as a load-bearing design axis — Hylla must support edges between artifacts of different kinds (codebases ↔ codebases, codebases ↔ research papers, research papers ↔ research papers across domains) driven by category / concept / algorithm classifications.
5. **Names every consumer's contract** across the FE consumer roadmap. Build-order sequencing per dev: Swift app first (`stil-swift`), bubbletea TUI second (`lykta`-styled per `hylla-architecture.md §1.1` + `§2.2`), solid/astro electron + web third. Architectural identity per `hylla-architecture.md §1.1` and `hylla-project.md:146`: Electron is the primary UI for non-developer reach; Swift / TUI are platform-specific frontends. SPEC §8 captures both framings.
6. **Drives spec-driven development of the rebuild**, with each rebuild drop's SKETCH citing the SPEC section it implements. Formal methodology research + CLAUDE.md / WORKFLOW.md edits for spec-driven dev are **deferred** per dev decision during scoping. The §4 outline below is an **interim spec shape** — orchestrator-authored numbered-section format chosen to be content-equivalent across **narrative** methodologies (GitHub Spec Kit, RFC 7322 / IETF spec style). **Strict-schema methodologies** (OpenAPI-for-MCP, JSON-Schema-style) would require manual domain-to-schema remapping; the §4 domain-tagging keeps the remap straightforward but not fully mechanical. The dev's later methodology drop picks one and re-formats accordingly.

---

## 2. Boundary — what this drop is and is not

- 2.1 **This drop produces SPEC.md only.** No Go code. No new packages. No CLAUDE.md / WORKFLOW.md edits. No PLAN.md changes beyond adding the DROP_2 row.
- 2.2 **The SPEC describes contracts and surfaces, not implementations.** Every external surface is named with current behavior + rebuild target behavior. "How `hylla.search` is implemented today" → DROP_1's province; "what `hylla.search` is supposed to do" → SPEC.
- 2.3 **The SPEC is the truth-source for the rebuild's drops.** Every rebuild drop's SKETCH cites the SPEC section it implements. The SPEC is durable across rebuild drops; rebuild SKETCHes are per-drop.
- 2.4 **The SPEC does NOT prescribe implementation.** It states *what* must hold (contracts, invariants, acceptance shape), not *how* to write the Go.
- 2.5 **Spec-driven-development methodology research is OUT OF SCOPE per dev decision.** Run as its own initiative later. SPEC.md is authored under current cascade rules + the §1.6 interim shape acknowledgment.
- 2.6 **The rebuild itself is OUT OF SCOPE.** Future drops (DROP_3+) on a new git branch named after the work content (per `feedback_no_v2_naming.md`).
- 2.7 **No successor-framing anywhere.** Pre-MVP rule. Drop dir name, SPEC.md content, agent prompts, commits — all use "rebuild" / "redesign" / "current tree" / "the new tree" / "the foundation".

---

## 3. Inputs (research substrate the SPEC must absorb)

- 3.1 **Current Hylla committed Go.** Queryable via Hylla MCP (`artifact_ref=github.com/evanmschultz/hylla@main`). Source for SPEC §2 (functional inventory). Top-level packages: `cmd/hylla`, `internal/{adapters,cli,core,ingest,lang,ports,projectpath,testutil,update}`. Largest sub-package: `internal/cli/` (~171 entries). Repo-root `magefile.go` is a separate surface (mage targets, including the `dgraph:*` family). Non-Go contract artifacts also count as inputs — see §5.1(h).
- 3.2 **DROP_1 sketch (`workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md`).** Sketch covering Drops 1–5 of the MCP arc. The SPEC absorbs the post-Drop-5 capability surface — stdio transport, tool allowlist, five orthogonal axes (transport / tool list / scope binding / capability / shadow), wrapper-injection pattern, capability-named graph-edit tools.
- 3.3 **`hylla-planning/*` planning docs** at `/Users/evanschultz/Documents/Code/hylla/hylla-planning/` (literal `ls` snapshot — Agent B re-runs `ls` as Step 0 per §5.2 brief; if Agent B finds a planning doc not on this list, surface it as additional input):
  - `README.md` — index for the planning dir.
  - `hylla-project.md` — overall vision (cross-artifact graph + concept/category-edge model; cloud + auth boundary touchpoints; FE consumer "primary UI" framing).
  - `hylla-cloud-auth.md` — cloud authentication boundary; informs how multi-user / shared-graph access works.
  - `hylla-architecture.md` — three-tier model (platform / tooling / product) per §1.1; cross-repo dependency DAG per §4; "0.x.y forever, never go to 1.0" semver invariant per §6.3; product-phase split per §2 (Apple-native first; lykta styling pass deferred); lykta as bubbletea TUI styling adapter per §1.1 + §2.2.
  - `NEXT.md` — active near-term priorities; live priority list maintained by dev.
  - `github-org-followups.md` — GitHub org-level follow-ups; informs CI / repo-tier obligations.
  - `license-server.md` — license-server tooling tier per `hylla-architecture.md §1.2`.
  - `hylla-investor.md`, `hylla-brand-surfaces.md`, `apple-developer-enrollment.md` — read for context where they touch cross-artifact-graph + consumer roadmap; otherwise skim.
  - `renovate-setup.md` — minor; CI dep-update config.
  - Per-consumer planning files (`stil-project.md`, `lykta-project.md`, `ro-project.md`, `tillsyn-project.md`, `ro-email-project.md`, `stil-mobile-chrome.md`) — what each consumer needs from Hylla.
- 3.4 **Sibling repos** at `/Users/evanschultz/Documents/Code/hylla/`:
  - **Primary read** — `stil-swift` (first FE consumer per dev), `lykta` (Go TUI styling adapter consumed by Tillsyn TUI and the future Hylla TUI per `hylla-architecture.md §1.1`), `tillsyn` (orchestrator-side stdio-MCP-consumer integration), `ta` (markdown parsing reference per dev: *"look at ta for how we are 'parsing' md's"*).
  - **Bubbletea TUI consumer chain context** — current `internal/cli/tui/` is the **current-tree TUI surface** (must keep working); the **redesigned TUI with lykta styling** is the rebuild target (per `hylla-architecture.md §2.2`'s "Apple-native first; lykta styling pass deferred" product-phase split). Distinguish "current-tree TUI surface" (consumer-contract baseline; must preserve) from "redesigned TUI with lykta styling" (target only, no implementation in DROP_2).
  - **Web/Electron consumer prep** — `stil-solid`, `stil` directories + any newer FE dirs. Skim for what surface they consume.
  - **Skim only unless planning docs flag as load-bearing current-tree consumers** — `ro-vim`, `laslig`, `research`. (Note: `stil-mobile-chrome.md` is a planning doc in §3.3, NOT a sibling repo — no such directory on disk.)
- 3.5 **Hylla MCP itself.** Treat its current 15 tools (per DROP_1 sketch §4.4) as the contract floor; the SPEC's §2.2 (MCP surface) starts from this list and adds the post-Drop-5 capabilities.

---

## 4. SPEC.md target outline (what `main/SPEC.md` will contain)

This is the authoring contract. Each numbered section below maps to a section of the final SPEC. Per §1.6, this outline is an *interim* shape; retro-formatting onto a strict-schema methodology requires manual domain-to-schema remapping but the §4 domain tags keep the remap traceable.

- 4.1 **§1 Mission + invariants.** What Hylla is for. The pre-MVP rebuild's hard invariants (stdio MCP only, polyglot tree-sitter day one, GDD primitives core, primitives-not-policy, hexagonal + interface-first, no HTTP MCP, "0.x.y forever" semver). Each invariant phrased as a falsifiable design constraint.
- 4.2 **§2 Functional inventory — current tree.** Every external surface, named:
  - 4.2.1 CLI subcommands + flags (every `hylla <cmd>`, every flag, every env-var override, every config field at every layer of the resolve order).
  - 4.2.2 MCP tools — current 15 + the Drop 4 graph-edit + shadow additions. Per-tool: name, inputs, outputs, scope-binding behavior, capability classification required.
  - 4.2.3 TUI screens — every screen / model / message in `internal/cli/tui/`; what data it consumes and from which service. Public-state shape only; internal helpers excluded.
  - 4.2.4 `internal/ports/*` interface methods — every method on every port (`StoragePort`, `LedgerPort`, `Logger`, etc). The port surface IS the rebuild's adapter contract.
  - 4.2.5 Public service entrypoints in `internal/ingest/activation/`, `internal/ingest/pipeline/`, `internal/core/`, etc — anything called from outside its declaring package.
  - 4.2.6 Error contracts — typed errors and exported sentinels (e.g. `internal/cli/errors.go`, `internal/cli/tui/errors.go`), plus typed errors returned by public methods even when the var is private. Error contract is part of the surface.
  - 4.2.7 Magefile target surface — every `mage <target>` consumers / dev workflow depends on, including the `dgraph:*` family.
  - 4.2.8 Non-Go contract artifacts — `.goreleaser.yml` (release/distribution surface), `.golangci.yml` (lint contract), `.github/workflows/*` (CI surfaces consumers depend on), `resources/schema/*.dql` (DGraph schema surfaces — `dgraph_v25.dql` is current).
- 4.3 **§3 Functional invariants — rebuild target.** What must still be true after the rebuild. Most of §2 carries forward; some surfaces drop (HTTP MCP transport), some get redesigned (TUI re-authored as a thin frontend over services). Per-surface "carry forward as-is" / "redesign keeping contract" / "drop entirely" classification — including every config field per §7.13 sentinel.
- 4.4 **§4 Cross-artifact graph + concept/category-edge model.** From `hylla-planning/hylla-project.md` + `hylla-architecture.md`. How do edges between codebases get computed (algorithm classifications)? How do edges between research papers across domains (biology ↔ math etc.) get computed (concept/category edges)? What's the storage shape? What's the API for callers to query "show me artifacts X-related to artifact Y" or "show me concepts shared across these N artifacts"? Three-tier model (platform / tooling / product) and dependency DAG land here too. This section is the rebuild's most novel design axis; the SPEC names *what* must be supported, not *how*.
- 4.5 **§5 Capability axes + dynamic stdio MCP.** Absorbs DROP_1 sketch §5 — the five orthogonal axes (transport / tool list / scope binding / capability / shadow). HTTP transport is **dropped** in the rebuild (only stdio); tool list axis stays; scope binding stays; capability stays; shadow / GDD stays. Plus: dynamic stdio MCP spawning — how a user / project (e.g. Tillsyn) describes the capability tuple they want and Hylla spins up a stdio MCP child with that tuple.
- 4.6 **§6 Polyglot tree-sitter ingestion.** The single biggest greenfield design axis. Today `internal/lang/` has Go-only parsing; the rebuild treats every tree-sitter grammar as a first-class plug-in. SPEC names: per-language ingestion contract, structural-node taxonomy that survives polyglotism (functions / types / methods / refs / imports / docstrings — each grammar-mapped), enrichment hooks that don't assume Go semantics, MCP search shape that works across all ingested languages.
- 4.7 **§7 Quality bars (testability / maintainability / extensibility).** Concrete metrics, not platitudes:
  - 4.7.1 Testability — every port has a fake; every service has unit tests + a real-integration test (testcontainers-go); coverage floor 70% per package, target 90% for service packages.
  - 4.7.2 Maintainability — service-package size cap (rough LOC ceiling per package); cycle-free `internal/` import graph (verifiable via `go vet` + cycle test); per-domain package boundaries (search ≠ artifact ≠ refs ≠ nav ≠ node ≠ run ≠ dql ≠ ingest ≠ graph_edit ≠ shadow ≠ lang).
  - 4.7.3 Extensibility — adding a tree-sitter grammar = registering a `lang.Grammar` adapter + structural-node mapper, no core code change; adding an MCP tool = registering in the tool slice + writing a service entry; adding a consumer = writing a thin frontend over services, no service-layer change.
- 4.8 **§8 Consumer contracts.** Per consumer (Swift app, bubbletea TUI, solid/astro electron + web, Tillsyn-as-orchestrator, raw `.mcp.json` adopters): both *current call shape* and *target call shape*; surface consumed; minimum capability classification needed; scope binding expected; data shape returned. Build-order vs primary-UI framings both captured per §1.5.
- 4.9 **§9 Cloud + auth boundary.** From `hylla-planning/hylla-cloud-auth.md`. How shared graphs work; auth seam; what's local-only vs cloud-shared; what happens when a stdio MCP child needs cloud-shared data.
- 4.10 **§10 Migration path (internal continuity only).** How dev / tests / Tillsyn stay working as the rebuild lands on a new branch. NOT a user-migration plan (no users yet). Internal-continuity bullets only — what tests need to keep passing, what Tillsyn integration touchpoint stays stable, when the new branch supersedes `main`.
- 4.11 **§11 Deferred / out-of-scope.** Daemon mode (DROP_1 §7.5); cross-language LSP integration; spec-driven-development methodology adoption; cross-artifact graph algorithm choices (the SPEC names what must be supported, not which algorithms run by default); anything explicitly called YAGNI.
- 4.12 **§12 References.** All cited code paths, planning doc paths, sibling repo paths, DROP_1 sketch refs, candidate methodologies considered (Spec Kit, RFC 7322, OpenAPI-for-MCP). Verbatim quotes for the load-bearing claims.

---

## 5. Research fan-out — three parallel agents

Spawned background-mode (per global CLAUDE.md). Each agent writes its findings to a named MD file inside this drop dir. Agents do NOT write to `SPEC.md` directly — that's orch's synthesis job (§6).

- 5.1 **Agent A — Hylla current-tree functional inventory.** `go-research-agent`.
  - **Brief**: enumerate every external surface in committed Hylla Go code, organized by surface family with explicit per-family decomposition:
    - (a) **CLI subcommands** — `cmd/hylla` + `internal/cli/commands.go` + flag wiring; every flag, every env-var override, every config field at every layer of the resolve order.
    - (b) **MCP tools** — `internal/cli/mcp_tools.go registerTools` enumeration; per-tool name / inputs / outputs / capability classification (read / mutation / ingest) / scope-binding behavior.
    - (c) **TUI screens** — Bubble Tea models in `internal/cli/tui/` with public-state shape only (NOT internal helpers); per-screen what data it consumes from which service.
    - (d) **`internal/ports/*` interfaces** — every method on every port (`StoragePort`, `LedgerPort`, `Logger`, plus any other interfaces in `internal/ports/`).
    - (e) **Public service entrypoints** — anything called from outside its declaring package in `internal/ingest/activation/`, `internal/ingest/pipeline/`, `internal/core/`, etc.
    - (f) **Error contracts** — typed errors and exported sentinels from `internal/cli/errors.go`, `internal/cli/tui/errors.go`, plus any unnamed-but-returned typed errors from public methods (grep `errors.New` / `fmt.Errorf` / `*Error` struct types in public APIs).
    - (g) **Mage targets** — full `mage -l` enumeration with per-target capability description; the `dgraph:*` family is its own CLI-as-mage-target surface.
    - (h) **Non-Go contract artifacts** — `.goreleaser.yml` (release / distribution surface), `.golangci.yml` (lint contract), `.github/workflows/*` (CI surfaces consumers depend on), `resources/schema/*.dql` (DGraph schema surfaces — `dgraph_v25.dql` is current). Each is a contract surface even though it's not Go.
    For each surface: name, current input/output contract, current capability classification (read / mutation / ingest), current scope-binding behavior, behavioral oddities the rebuild should preserve or fix.
  - **Tools**: Hylla MCP first (`artifact_ref=github.com/evanmschultz/hylla@main`); fallbacks to Read / Grep / Bash / LSP with Hylla-miss recording per project CLAUDE.md § "Hylla Query Hygiene" + § "Code Understanding Rules".
  - **Output**: `RESEARCH_HYLLA_INVENTORY.md` in this drop dir.
  - **Scope guardrail**: contracts and surfaces only — DO NOT enumerate every internal helper. If research grows past ~2k lines of MD, decompose into sub-files; **prioritize CLI / MCP / ports / mage / non-Go artifacts** (external-contract surfaces) over TUI (consumer-of-services) and errors (depends on public methods enumerated by other families). Even under size pressure, do NOT skip TUI or errors entirely — produce shorter coverage rather than zero coverage.
- 5.2 **Agent B — Planning-docs vision audit.** `go-research-agent`.
  - **Brief**:
    - **Step 0**: run `ls /Users/evanschultz/Documents/Code/hylla/hylla-planning/*.md` first; cross-reference against §3.3's snapshot. If any doc exists on disk but not in §3.3, treat it as additional input and surface in the output. Then read every planning doc.
    - Distill the rebuild's design constraints across these named axes:
    - (a) **Cross-artifact graph + concept/category-edge model** — edges between codebases, between research papers across domains, by category / concept / algorithm classification.
    - (b) **Three-tier model** (platform / tooling / product) per `hylla-architecture.md §1.1`.
    - (c) **Cross-repo dependency DAG** per `hylla-architecture.md §4`.
    - (d) **Versioning invariants** — notably "0.x.y forever, never go to 1.0" per `hylla-architecture.md §6.3`.
    - (e) **Per-ecosystem workspace linking + cross-ecosystem propagation** discipline per `hylla-architecture.md §7`.
    - (f) **Cloud + auth boundary** per `hylla-cloud-auth.md`.
    - (g) **Product-phase split** (Apple-native first; lykta styling pass deferred) per `hylla-architecture.md §2`.
    Each axis: name, planning-doc citation (path:line, verbatim quote if load-bearing), constraints implied for the rebuild. Add an "additional axes found" section for anything not pre-named that surfaces during the read.
  - **Tools**: Read + Grep + Bash + Context7 + WebFetch (for verifying external standards referenced — tree-sitter spec, MCP spec, dgraph schema, gomobile bind, OpenAlex / arXiv / PubMed Central APIs). Hylla MCP not relevant for non-Go markdown.
  - **Output**: `RESEARCH_VISION_DISTILLATION.md` in this drop dir; one section heading per axis (so §7.4 acceptance grep can match heading-by-heading).
  - **Scope guardrail**: vision distillation, not full text reproduction. Verbatim quotes for load-bearing claims with path:line cites; otherwise summarize. If a planning doc references an external standard, verify via Context7 / WebFetch before treating it as a load-bearing constraint; capture the citation.
- 5.3 **Agent C — Sibling-repo consumer-contract audit.** `go-research-agent` (consistent with A and B; Read covers any-language file; Hylla MCP useful for `ta` and `tillsyn` Go-indexed siblings).
  - **Brief**: per-consumer, what does the consumer NEED from Hylla? Capture both *current call shape* (what the consumer already calls today) and *target call shape* (what it should call after rebuild). Priority chain:
    - (1) `stil-swift` — Swift app, dev's stated first FE consumer.
    - (2) Bubbletea TUI consumer chain — `lykta` (Go TUI styling adapter, consumed by Tillsyn TUI and the future Hylla TUI per `hylla-architecture.md §1.1`); plus the **current Hylla TUI surface at `internal/cli/tui/` (current-tree surface that must keep working)**. Distinguish "current-tree TUI surface" (consumer-contract baseline; must preserve) from "redesigned TUI with lykta styling" (target only, no implementation).
    - (3) Solid/astro electron + web — third in build order per dev. Note: `hylla-project.md:146` frames Electron as "primary UI" — both framings get captured (Electron is architectural primary identity for non-developer reach; Swift / TUI come first chronologically per build sequencing).
    - (4) `tillsyn` — orchestrator-side stdio-MCP-consumer integration per `tillsyn/main/SPAWN_PIPELINE.md` and `tillsyn/main/workflow/drop_4c_6/SKETCH.md` (`agents.toml tools_allow` shape). Hylla-indexed.
    - (5) `ta` — markdown parsing reference; Hylla-indexed.
  - **Tools**: Read + Grep + Bash + WebFetch (for Swift / Capacitor / Electron / Tauri SDK docs) + Hylla MCP for Go-indexed siblings.
  - **Output**: `RESEARCH_CONSUMER_CONTRACTS.md` in this drop dir; one section per consumer with: current call shape, target call shape, surface consumed, scope binding expected, capability classification needed, data shape returned.
  - **Scope guardrail**: consumer-contract granularity — what surface, what scope, what capability. NOT a full repo audit. **Skip-list (skim-only unless planning docs flag them as load-bearing current-tree consumers)**: `ro-vim`, `laslig`, `research`. (`lykta` is at priority chain (2) per `hylla-architecture.md §1.1`; `stil-mobile-chrome` is a planning doc at §3.3, not a sibling repo.)

**Why three agents, not four**: spec-driven-development methodology research (Agent D in the scoping proposal) was explicitly **deferred** per dev decision. The §4 outline acknowledges itself as the interim methodology choice (§1.6). Adopting a formal methodology happens as its own initiative later.

**Why background mode**: per global CLAUDE.md "spawn agents with `run_in_background: true` by default" — agents run independently; foreground would just block the orch on no value.

**Why these specific agent types**:
- A → `go-research-agent` — has Hylla MCP + Context7 + Read + Bash + Grep + Write/Edit (within drop scope). Built for exactly this task.
- B → `go-research-agent` — same agent; markdown-reading task is well within its tool list. Single agent type for A + B keeps the spawn pattern consistent.
- C → `go-research-agent` — consistent with A and B; Read covers any-language file; Hylla MCP useful for Go-indexed `ta` and `tillsyn`. Decided sketch-QA Round 1: project agent-bindings table flagged the original `general-purpose` choice as a deviation from the Research-subagent rule; `go-research-agent` honors cross-agent consistency without losing tool breadth (Read/WebFetch handle non-Go siblings).

---

## 6. Synthesis — orch authors `main/SPEC.md` directly (orch-direct, decided sketch-QA Round 1)

Per dev decision during sketch-QA Round 1: orch-direct authoring, not framed as a builder droplet. Markdown drops have no compile-unit pressure; the cascade's droplet sizing rule was framed for code work; the build-QA pair attacks the SPEC after orch authors it (that IS the fresh-context attack — orch authors, then proof + falsification agents see SPEC.md cold and attack).

After Phase 5 confirms the three research MDs (`RESEARCH_HYLLA_INVENTORY.md`, `RESEARCH_VISION_DISTILLATION.md`, `RESEARCH_CONSUMER_CONTRACTS.md`) are sound and dev OKs the findings:

- 6.1 Orch reads all three research MDs in this drop dir.
- 6.2 Orch authors `main/SPEC.md` per the §4 outline. Every claim cites a research MD section (which itself cites a path:line). Inline verbatim quotes for load-bearing claims.
- 6.3 Orch records cited sources in `CLOSEOUT.md` § "Sources Synthesized" at drop close. **No `BUILDER_WORKLOG.md` entries for synthesis** — orch-direct authoring; the markdown drop has no real "build."
- 6.4 Build-QA pair (proof + falsification, parallel, opus, `go-qa-proof-agent` + `go-qa-falsification-agent`) attacks `main/SPEC.md` afresh: missing surfaces, drift between research findings and SPEC text, unsupported invariants, vision claims unsupported by `hylla-planning/*`, consumer-contract gaps. Each agent reads SPEC.md cold (no chat history) — that is the fresh-context attack the cascade earns. **Build-QA's known limitation per Round 2 falsification C9**: catches written errors and missing-surface omissions, but not framing bias the orch authored in. Mitigation accepted by dev; reversal path (builder-spawn instead of orch-direct) documented in §9.8.
- 6.5 Synthesis is blocked on the three research outputs landing complete and dev-OK'd. Synthesis cannot start until all three are accepted.

---

## 7. Drop 2 acceptance criteria

Each yes/no-verifiable.

- 7.1 `main/SPEC.md` exists and is committed.
- 7.2 `SPEC.md` contains the 12 content domains per §4 (mission + invariants → references). Domain-level coverage matches; ordering is the planner's call.
- 7.3 Every external surface from Agent A's `RESEARCH_HYLLA_INVENTORY.md` appears in `SPEC.md` §2 with at least: (a) name, (b) current-behavior input/output contract, (c) capability classification (read / mutation / ingest), (d) scope-binding behavior. Each sub-field must be **non-empty, non-TODO, non-stub** content (no "TBD", "TODO", "stub", "WIP" placeholders that pass presence-check but defer the actual content). Verifiable: per-surface sentinel check that each surface name in `RESEARCH_HYLLA_INVENTORY.md` has a `SPEC.md §2` entry containing all four sub-fields with substantive content; build-QA falsification additionally attacks placeholder content.
- 7.4 Every section heading in Agent B's `RESEARCH_VISION_DISTILLATION.md` (one heading per design axis named in §5.2(a)–(g) plus any "additional axes found") has a matching cite in `SPEC.md` §1 (invariants) / §3 (rebuild-target invariants) / §4 (cross-artifact graph) / §9 (cloud + auth) / §10 (migration) / §11 (deferred). Verifiable: grep heading strings in both files. Agent B's brief puts the load-bearing judgment on Agent B (it picks which axes to surface as headings); §7.4 mechanically verifies SPEC coverage of those headings.
- 7.5 Every consumer in Agent C's `RESEARCH_CONSUMER_CONTRACTS.md` appears in `SPEC.md` §8 with at least: (a) consumer name, (b) current call shape, (c) target call shape, (d) surface consumed, (e) capability classification needed. Verifiable: per-consumer sentinel check.
- 7.6 The DROP_1 5-drop arc (stdio + tool list + scope binding + capability + shadow) is named explicitly in `SPEC.md` §5 with a cite back to `workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md`.
- 7.7 The polyglot tree-sitter day-one rule appears in `SPEC.md` §1 (invariants) AND §6 (polyglot ingestion).
- 7.8 No successor-framing in `SPEC.md` text or drop dir text. The rule forbids framing the rebuild as a successor to a prior versioned product. Verifiable in two passes:
  - (a) **Banned-pattern grep** returning zero across `main/SPEC.md` + `workflow/drops/DROP_2_HYLLA_SPEC/`: `[Vv]2`, `[Vv]\.2`, `[Vv]_2`, `[Vv]-2`, `version 2`, `Hylla 2`, `next-gen Hylla`, `second iteration`, `successor`, `Hylla successor`, `Mark II`, `revision 2`, `[0-9]+\.[0-9]+\.[0-9]+ rebuild`, `[0-9]+\.[0-9]+ rebuild`. Case-insensitive (run as `grep -iE`).
  - (b) **Allow-list audit** — any `[Vv][12]` match that does appear must be on the allow-list of legitimate references (planning-doc verbatim quotes; sketch-QA file body that names the forbidden phrases as a rule statement; `hylla-architecture.md §6.3` "0.x.y forever" semver context). Orchestrator self-reviews at closeout; allow-list documented in `CLOSEOUT.md`.
- 7.9 No HTTP MCP transport described as a target capability anywhere in `SPEC.md` (HTTP MCP appears only in §10 migration / §11 deferred where it's marked dropped).
- 7.10 *(REMOVED per dev direction 2026-05-09)* — formerly required `mage check` green at drop end. Removed: this is a research-only drop; the code-gate doesn't apply. The rebuild branch will get its own magefile + verification gates when there's actual rebuild code to check. The current-tree magefile drift (gofumpt drift on 9 unrelated files) is a separate concern, not DROP_2's job.
- 7.11 Hylla self-reingest succeeds at closeout per `WORKFLOW.md` § Phase 7.
- 7.12 **Research-MD coverage sentinel.** Every section heading in `RESEARCH_HYLLA_INVENTORY.md`, `RESEARCH_VISION_DISTILLATION.md`, and `RESEARCH_CONSUMER_CONTRACTS.md` is either (a) cited in `SPEC.md` (in any section) OR (b) explicitly listed as dropped/deferred in `CLOSEOUT.md` § "Research findings explicitly dropped". Catches silent omissions during synthesis. Verifiable: heading-string grep across the three research MDs vs. SPEC + CLOSEOUT.
- 7.13 **Config-field migration labels.** Every config field surfaced by Agent A's `RESEARCH_HYLLA_INVENTORY.md` (CLI flag, env var, `.hylla/config.toml` field) has an explicit "carry forward as-is" / "redesign keeping contract" / "drop entirely" label in `SPEC.md` §3 (rebuild-target invariants). Catches silent config-field drops during the rebuild. Verifiable: per-field sentinel check.

---

## 8. Open decisions — most resolved during sketch-QA Round 1; remainder for Phase 3

- 8.1 **Drop dir name confirmed: `DROP_2_HYLLA_SPEC`.** Minimal, content-descriptive, no successor-framing.
- 8.2 **Research MDs stay in drop dir or get promoted.** Recommend stay in drop dir — they are the audit trail for the SPEC. SPEC.md cites them. If dev wants them at project root for visibility, easy to move at closeout.
- 8.3 **Synthesis authoring agent: DECIDED.** Orch-direct authoring (not a builder droplet). Decided sketch-QA Round 1. Build-QA proof + falsification pair attacks SPEC.md afresh — that's the fresh-context attack the cascade earns. See §6.
- 8.4 **Cross-artifact graph design depth.** SPEC §4 names *what* must be supported. Open question: how detailed is "what" — does it include the algorithm family (e.g. "embedding-cosine for code-code, concept-coverage for paper-paper") or only "an edge between any two artifacts is supported with a relation kind + algo provenance"? Recommend the latter (less commitment); algorithm choice is a rebuild-drop concern. Defer to Phase 3.
- 8.5 **Consumer-contract depth: DECIDED.** Both — current-state for parity baseline, target for rebuild guidance. See §1.5 + §5.3 brief + §7.5 acceptance.
- 8.6 **Sibling-repo audit deferrals.** If Agent C surfaces a current-tree consumer not on the priority list, it's a candidate to add to §8. Defer this judgment to dev during Phase 3 discuss.
- 8.7 **Spec-driven-development methodology adoption: DEFERRED + ACKNOWLEDGED.** Formal methodology research deferred. The §4 outline IS an interim methodology choice (orchestrator-authored numbered-section format) — explicitly acknowledged in §1.6. Retro-format cost recognized: narrative methodologies (Spec Kit, RFC 7322) are content-equivalent; strict-schema methodologies (OpenAPI, JSON-Schema) require manual remap.
- 8.8 **FE consumer order: DECIDED.** Build-order sequencing per dev (Swift → bubbletea TUI → Electron); architectural primary-UI identity per `hylla-project.md:146` (Electron primary). Both framings captured per §1.5 + §5.3 + §7.5. Decided sketch-QA Round 1.

---

## 9. Risks

- 9.1 **Current-tree Hylla inventory is the largest single Hylla MCP workout to date.** Risk: Hylla misses are common, Agent A wastes time on fallback grepping. Mitigation: Agent A's brief invokes the project CLAUDE.md § "Hylla Query Hygiene" rules (concept-not-library queries; one Hylla shot per axis then fall back; `## Hylla Feedback` aggregation per miss). Misses become `HYLLA_FEEDBACK.md` entries — net-positive even when Hylla underperforms.
- 9.2 **Cross-artifact graph + multi-axis vision is non-obvious from planning docs alone.** Risk: Agent B reads `hylla-project.md` and misses implicit constraints across the seven named axes. Mitigation: Agent B's brief mandates verbatim quotes for load-bearing claims, named axes explicitly, and an "additional axes found" section for anything that surfaces. Implicit constraints surface as design questions for Phase 3.
- 9.3 **Sibling-repo audit scope creep.** Risk: Agent C reads everything, returns 10k LOC of MD. Mitigation: explicit skip-list in §5.3 (`ro-vim` / `laslig` / `research` skim-only); priority-ordered scope (Swift → TUI chain incl. lykta → Electron/web → Tillsyn → ta).
- 9.4 **SPEC synthesis is large** — SPEC.md will likely be 800–1500 lines. Risk: orch authoring it in one shot drops sections or makes unsupported claims. Mitigation: §7 acceptance criteria are sentinel-verifiable per surface / per axis / per consumer; §7.12 catches research-MD silent omissions; §7.13 catches config-field silent drops; build-QA falsification additionally attacks placeholder/TODO content per §7.3 strengthening. Build-QA pair sees SPEC.md cold (no chat history) — fresh-context attack mitigation per §6.4.
- 9.5 **Pre-MVP "no successor-framing" rule is easy to violate accidentally.** Risk: variable name, file name, doc text, commit message uses successor-framing by reflex. Mitigation: §7.8 banned-pattern grep + allow-list audit; agent prompts include the rule verbatim; orch self-checks before each commit.
- 9.6 **DROP_1 sketch may evolve mid-DROP_2** (DROP_1 is parallel — its plan-QA loop hasn't run yet). Risk: SPEC.md cites DROP_1 §X but DROP_1 §X gets renumbered. Mitigation: SPEC cites DROP_1 sketch by content, not by section number. Reciprocal: DROP_1's evolution may surface design questions for the SPEC; surface them as new §11 deferrals.
- 9.7 **`hylla-planning/*` doc paths may move.** Confirmed paths today via `/bin/ls`. If dev reorganizes the planning dir during DROP_2, Agent B's brief breaks. Mitigation: Agent B's brief takes the `hylla-planning` root path as a parameter; §5.2 Step 0 instructs Agent B to re-`ls` the dir; if files missing, agent reports back, orch updates, respawn.
- 9.8 **Orch-direct authoring loses fresh-context isolation during authoring.** Falsification C9 (Round 1) raised this; Falsification R2-3 reinforced (build-QA catches written errors but not silent omissions or framing bias). Mitigation: build-QA pair (§6.4) reads SPEC.md cold; §7.12 catches silent omissions; §7.3 strengthening catches placeholder content. Reversal path documented: if dev later prefers builder-spawn for synthesis (cascade-discipline-aligned), reverse §6 in a future drop revision; Agent A/B/C's research outputs are the same input either way.

---

## 10. Out of scope (this drop)

- Rebuild code itself — DROP_3+ on a new branch named after the work content (per `feedback_no_v2_naming.md`).
- Spec-driven-development methodology research — deferred per dev decision; interim shape acknowledged in §1.6.
- CLAUDE.md / WORKFLOW.md edits — deferred along with the methodology research.
- Cross-artifact graph algorithm choices — SPEC names "what must be supported," not "which algorithm runs by default."
- Daemon-mode rebuild question — DROP_1 §7.5 deferred; SPEC §11 carries the deferral forward.
- DROP_1 itself — parallel, not blocked-by, not blocked-on.
- Any change to `main/PLAN.md` beyond adding the DROP_2 row.

---

## 11. References

### Hylla orch-side context (sketch authoring)

- `main/PLAN.md` — drop tree index; DROP_2 row added by this drop's scaffold.
- `main/CLAUDE.md` — orchestrator role boundaries, agent bindings, Hylla query hygiene.
- `main/AGENT_CASCADE_DESIGN.md` — droplet sizing rules; planner-calls-planner; depth-driven-by-domain.
- `main/workflow/drops/WORKFLOW.md` — phase order; file lifecycles; Agent Spawn Contract preamble.
- `main/workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md` — 5-drop MCP arc the SPEC absorbs.
- `~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/feedback_no_v2_naming.md` — pre-MVP rule.
- `~/.claude/projects/-Users-evanschultz-Documents-Code-hylla-hylla/memory/project_hylla_pre_mvp.md` — pre-MVP project status.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH_QA_PROOF.md` — sketch-QA Round 1 proof verdict (`pass-with-revisions`, 8 findings); informed draft 2.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH_QA_FALSIFICATION.md` — sketch-QA Round 1 falsification verdict (`fail`, 9 counterexamples); informed draft 2.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH_QA_PROOF_R2.md` — sketch-QA Round 2 proof verdict (`pass-with-revisions`, 16/17 R1 mitigated, 5 new issues); informed draft 3.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH_QA_FALSIFICATION_R2.md` — sketch-QA Round 2 falsification verdict (`pass-with-mitigations`, 12/17 R1 real-mitigated, 3 new failure modes, 1 untouched axis); informed draft 3.

### Research substrate (consumed by the three agents in §5)

- `internal/` packages of `github.com/evanmschultz/hylla@main` — Agent A.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/*.md` — Agent B (literal ls snapshot in §3.3; Agent B re-runs `ls` as Step 0).
- `/Users/evanschultz/Documents/Code/hylla/{stil-swift, lykta, tillsyn, ta}` — Agent C primary.
- `/Users/evanschultz/Documents/Code/hylla/{stil-solid, stil}` — Agent C web/Electron context.
- `/Users/evanschultz/Documents/Code/hylla/{ro-vim, laslig, research}` — Agent C skim-only.
- `github.com/evanmschultz/ta@main` (Hylla-indexed) — Agent C, for markdown parsing pattern.
- `github.com/evanmschultz/tillsyn@main` (Hylla-indexed) — Agent C, for stdio-MCP-consumer integration.

### Candidate methodologies considered (informing §1.6 / §4 interim shape)

- GitHub Spec Kit — `requirements/design/tasks` triple per RFC. Narrative; content-equivalent to §4.
- RFC 7322 / IETF spec style — section-numbered specs with normative language. Narrative; content-equivalent to §4.
- OpenAPI-for-MCP — formal interface description with a strict object schema. Strict-schema; would require manual domain-to-schema remapping per §1.6.

The §4 outline is content-equivalent across narrative methodologies; the dev's later methodology drop picks one. Strict-schema methodologies need a remap, not a re-format.

---

## 12. Pending updates

This sketch is at draft 3 — Round 2 verdicts (proof `pass-with-revisions`, falsification `pass-with-mitigations`) consumed. **No Round 3 sketch-QA planned**: Round 2 mitigations are real (12 of 17 Round 1 issues real-mitigated; 5 dev-acknowledged-incomplete with §6.4 / §9.8 fallbacks; 3 new R2 failure modes + 1 untouched axis all addressed in draft 3 via §3.3 / §3.4 / §5.1(h) / §5.2 Step 0 / §7.3 strengthening / §7.4 expansion / §7.8 banned-list expansion / §7.12 / §7.13 / §1.6 narrative-vs-strict softening).

1. Dev sign-off on draft 3.
2. Dev sign-off on §8 remaining open decisions (8.4 cross-artifact graph design depth + 8.6 sibling-repo audit deferrals; surface during Phase 3).
3. Then: Phase 1.2 of `WORKFLOW.md` — orchestrator spawns the planner subagent with this sketch + drop's `PLAN.md` reference; planner authors `PLAN.md` Planner section with droplet decomposition (likely `2.1` Hylla inventory research, `2.2` planning-docs vision research, `2.3` consumer-contracts research; orch-direct synthesis is not a droplet — happens after `2.1`/`2.2`/`2.3` close).

NO research-agent fan-out until §12.3 lands.
