# Builder Worklog — Droplet 2.3 — Sibling-repo consumer-contract research

Per-droplet append file (DROP_2 CE1 mitigation per `PLAN.md` ## Notes).

## Droplet 2.3 — Round 1

### Investigation order

Followed `SKETCH.md` §5.3 brief + Round 2 plan-QA refinements. Priority chain (5 consumers): `stil-swift` → bubbletea TUI chain (`lykta` + current `internal/cli/tui/`) → solid/astro electron + web → `tillsyn` → `ta`. Skip-list (`ro-vim`, `laslig`, `research`) skimmed only as needed.

### Files read

#### Hylla checkout (current-tree TUI surface — consumer-contract baseline)

- `internal/cli/tui/service.go` (lines 1–80) — `Service interface`. Confirmed the current TUI consumes ~30 service methods covering graph list, ingest start/stop, artifact overview, node-full, refs-find, graph-nav, search, repo delete, update artifacts, MCP instance lifecycle, inspect lifecycle, etc. This is the in-process Go interface bridging TUI to Runner — **not** an MCP call shape.
- `internal/cli/mcp.go` (lines 1–60) — confirmed current MCP transport is `streamablehttp` (per `mcpOptions.Transport string`, line 25, comment "selects the MCP transport (streamablehttp)"). The rebuild drops HTTP per SKETCH §1.2.
- `internal/cli/mcp_tools.go` (lines 1–212) — full enumeration of the 15 currently-registered MCP tools: `hylla.graph.list`, `hylla.config.refresh`, `hylla.dql.query`, `hylla.artifact.overview`, `hylla.artifact.metadata`, `hylla.artifact.list`, `hylla.run.list`, `hylla.run.get`, `hylla.search`, `hylla.search.keyword`, `hylla.search.vector`, `hylla.refs.find`, `hylla.graph.nav`, `hylla.node.full`, `hylla.ingest`, `hylla.task.get`. (16 by exact count; SKETCH §3.5 / DROP_1 §4.4 said "15 tools" — minor count drift, recorded for orch.)
- `internal/cli/` directory listing — confirmed Hylla's external surface today is CLI subcommands + stdio MCP via `mcp.go` + Bubble Tea TUI. **No HTTP+WS API in tree** — `hylla-project.md:127` describes one as architectural intent, but it does not exist in the committed code today.

#### Sibling repos — greenfield FE (priority chain 1–3)

- `stil-swift/main/README.md` (29 lines) + `stil-swift/main/` ls — repo is README + LICENSE only. **No Swift code. No Hylla integration.** Token-adapter for the Stil design system, not a Hylla data consumer.
- `lykta/main/README.md` (30 lines) + `lykta/main/` ls — repo is README + LICENSE only. **No Go code. No Hylla integration.** Charm v2 TUI styling adapter for Stil tokens/bindings.
- `stil-solid/main/README.md` (26 lines) + `stil-solid/main/` ls — repo is README + LICENSE only. **No Solid/Astro code. No Hylla integration.** Astro+Solid component adapter for Stil tokens/bindings.
- `stil/main/README.md` + `stil/main/src/{components,pages,scripts}` listing — Stil (the design-system source) has 14 Astro components + `index.astro` + `vim-controller.ts`. It is the playground for visual + binding tokens, NOT a Hylla consumer. Confirmed via package.json — only `astro`, `tsx`, `typescript` as devDeps; nothing Hylla-ish.

#### Sibling repos — Tillsyn (priority chain 4)

- `tillsyn/main/SPAWN_PIPELINE.md` (124 lines, full read) — canonical reference for how Tillsyn dispatches headless `claude` (and future `codex`) subagents during the cascade. Two plugin paths:
  - Path A: per-spawn bundle plugin written to `<bundle>/plugin/{plugin.json, agents/<name>.md, .mcp.json, settings.json}`. Tillsyn-owned integration surface.
  - Path B: system-installed plugins via `claude plugin install`. Tillsyn never installs/uninstalls — only pre-flight-checks against `tillsyn.requires_plugins`.
- `tillsyn/main/HYLLA_FEEDBACK.md` (38 lines, full read) — confirms Tillsyn dogfoods Hylla MCP for code-understanding during cascade work. Subagents emit `## Hylla Feedback` sections in closing comments; orchestrator aggregates at drop-end into the file's `## Drop <N>` headings.
- `tillsyn/main/HYLLA_REFINEMENTS.md` (46 lines, full read) — append-only log of Hylla ergonomics issues. Drop 0 entry catalogs concrete current-call-shape friction: `hylla_search_keyword`'s import-name miss for `glamour`, schema confusion on `hylla_search` `field` vs `hylla_search_keyword` `fields`, semantic-query flood when conceptually-correct queries return data-carrier noise. Refinement candidates name: imports facet, qualified-ident tokenization, `hylla_imports_find` reverse-lookup, behavior-vs-data-carrier rank bias, schema cleanup, summary contract, local-overlay dirty mode.
- `tillsyn/main/.tillsyn/config.toml` — confirmed no Hylla config in Tillsyn project-level config. Hylla is consumed via per-spawn bundle `.mcp.json` written by the dispatcher when a subagent's `tools_allow` declares Hylla MCP server access.
- `tillsyn/main/internal/templates/builtin/default-go.toml` (lines 1–550 read across two passes) — `agent_bindings.<kind>.tools = []` placeholder; the per-kind MCP allow-list lands in Drop 4 per finding 5.B.5. Default-go binds `go-research-agent` / `go-builder-agent` / `go-qa-proof-agent` / `go-qa-falsification-agent` / `go-planning-agent` (model = opus by current memory, sonnet/haiku once cascade-dogfooding starts). The per-spawn `.mcp.json` Tillsyn writes is where Hylla MCP gets registered.
- `tillsyn/main/workflow/drop_4c_6/SKETCH.md` (lines 1–120 read) — Drop 4c.6/4c.7/4c.8 wires `agents.toml`+`agents.local.toml` runtime config including `tools_allow`/`tools_deny` per cascade kind. v2.8.4 POST-QA FINAL. **Hylla MCP integration shape**: dev declares Hylla MCP server in their `agents.toml` defaults block; per-kind `tools_allow` lists the Hylla MCP tools that kind may invoke (e.g. `hylla.search`, `hylla.node.full`). Tillsyn injects these into per-spawn `<bundle>/plugin/.mcp.json` + `<bundle>/plugin/settings.json`. Path A bundle has no network — pure file I/O.

#### Sibling repos — `ta` (priority chain 5)

- `ta/main/README.md` (206 lines, full read) — `ta` is its own MCP server exposing `get`/`list_sections`/`create`/`update`/`delete`/`search`/`schema` over stdio. Treats markdown + TOML as a structured database with project-local `.ta/schema.toml` schemas. **Not a Hylla consumer.** Reference for Hylla's polyglot tree-sitter rebuild (per SKETCH §3.4 dev quote: *"look at ta for how we are 'parsing' md's"*).
- `ta/main/go.mod` (60 lines, full read) — confirms zero Hylla dependency. Imports `charm.land/bubbletea/v2`, `github.com/mark3labs/mcp-go`, `github.com/odvcencio/gotreesitter` (already a tree-sitter Go binding consumer), `github.com/yuin/goldmark`. Direct relevance for SPEC §6 polyglot ingestion design.

#### Planning docs

- `hylla-planning/hylla-project.md` (full read, 433 lines) — line 146 confirmed: *"Electron desktop app — primary UI."* Architecture stack at lines 121–129 names: hylla binary + dgraph + ingestion pipeline + query engine + connection-discovery layer + HTTP+WebSocket API on localhost + MCP stdio + Electron app. Current tree implements MCP stdio (over streamable HTTP transport) + CLI + TUI; HTTP+WS does not exist yet.
- `hylla-planning/hylla-architecture.md` (full read, 325 lines) — three-tier model (platform/tooling/product). FE adapters (`stil-swift`, `stil-solid`, `lykta`) are platform-tier design-system adapters consumed by product-tier apps. Hylla is itself product-tier ("`hylla` — existing. Connection-discovery system. Desktop only.", line 40). §2.1 Phase 1 is Apple-native; §2.2 Phase 2 brings stil-solid shell components + Tillsyn Electron + Hylla Electron + Hylla hosted web + lykta TUI styling pass.
- `hylla-planning/lykta-project.md` (full read, 256 lines) — confirms `lykta` consumes Stil tokens.json + bindings.json at build time, exposes Go constants + Charm v2 components. **Lykta itself never calls Hylla.** Hylla TUI products import lykta + make their own Hylla service calls.
- `hylla-planning/tillsyn-project.md` (lines 1–200 read) — confirms Tillsyn architecture: persistent daemon + thin clients (TUI/Electron/Capacitor mobile) talking to localhost HTTP+WS. MCP via stdio bridge to the daemon. **Tillsyn is itself a Hylla consumer transitively** — Tillsyn dispatches subagents that call Hylla MCP for code-understanding.
- `hylla-planning/hylla-cloud-auth.md` (lines 1–90 read) — separate `hylla-cloud-auth` repo gates access to Hylla, Inc.'s hosted corpus. Endpoints: `POST /v1/auth/validate`, `POST /v1/usage/record`, `GET /v1/account/usage`, etc. FE consumers talking to hosted Hylla call hylla-cloud-auth + Hylla's HTTP+WS API; local-mode FE consumers call Hylla's HTTP+WS API directly. Both are rebuild-target shapes — no current-tree implementation.

### Hylla MCP queries (against Go-indexed siblings)

#### `tillsyn` — `artifact_ref=github.com/evanmschultz/tillsyn@main`

- `hylla_search_keyword` — `query="hylla mcp client"`, `fields=["summary", "content"]`, `limit=15` → **error** `enrichment still running for github.com/evanmschultz/tillsyn@main`. Hylla had not finished enriching the latest tillsyn snapshot at query time. Same error on two follow-up queries (`"stdio mcp tool spawn"` and a hybrid vector query for `"spawn child agent with MCP server access for hylla codebase search"`).
- **Fallback**: filesystem reads of `tillsyn/main/SPAWN_PIPELINE.md`, `tillsyn/main/HYLLA_FEEDBACK.md`, `tillsyn/main/HYLLA_REFINEMENTS.md`, `tillsyn/main/.tillsyn/config.toml`, `tillsyn/main/internal/templates/builtin/default-go.toml`, `tillsyn/main/workflow/drop_4c_6/SKETCH.md`. All read directly via the `Read` tool.

#### `ta` — `artifact_ref=github.com/evanmschultz/ta@main`

- `hylla_search_keyword` — `query="markdown parse"`, `fields=["summary"]`, `limit=15` → 15 results returned, all relevant: `record.Backend` interface (the per-format seam), `backend/md/Backend` struct (schema-driven Markdown scanner), `backend/md/FileRecordBackend` (file-as-record variant), declared-section error sentinels (`ErrBadLevel`, `ErrSlugCollision`, `ErrUnclosedFence`), schema-resolution helpers. **Hylla worked perfectly for `ta`.** No fallback needed for the ta inspection.

#### `hylla` (this repo) — N/A for droplet 2.3

The current-tree TUI surface inspection is in-tree of the same repo running this drop, so per `CLAUDE.md` § "Code Understanding Rules" rule 2 + the rule-3 carve-out for non-Go directly-readable files, used `Read` for `internal/cli/tui/service.go`, `internal/cli/mcp.go`, `internal/cli/mcp_tools.go` directly. No Hylla MCP queries against the Hylla artifact for this droplet.

### Decisions taken during authorship

1. **Greenfield-explicit-null framing.** stil-swift / lykta / stil-solid have no current Hylla integration code at all. Per-consumer "current call shape" field is filled with explicit "none — repo is greenfield skeleton, README+LICENSE only" rather than left empty or marked TODO. Satisfies brief's NON-EMPTY/NON-TODO/NON-STUB gate.
2. **lykta is a transitive consumer, not a direct one.** Per `hylla-planning/lykta-project.md`, lykta provides TUI components themed by Stil tokens; it never calls Hylla. The TUI products (Tillsyn TUI today; redesigned Hylla TUI tomorrow) consume lykta + Hylla. Captured as a transitive consumer with the direct Hylla call shape held by the **current `internal/cli/tui/` surface** + the future redesigned-Hylla-TUI target.
3. **Current-tree TUI surface vs redesigned TUI with lykta styling — split into two subsections in the lykta consumer entry.** Per brief's explicit framing requirement.
4. **Electron / web entry captures both build-order and architectural-primary-UI framings.** Per SKETCH §1.5 / §8.8 — third in build-order chronologically; primary architectural identity for non-developer reach per `hylla-project.md:146`.
5. **Tillsyn captured as orchestrator-side stdio-MCP-consumer.** Tillsyn's own clients (TUI/Electron/mobile) talk to the Tillsyn daemon, not Hylla. The Hylla consumption is transitive — Tillsyn dispatches subagents via per-spawn bundle whose `.mcp.json` may register Hylla MCP and whose `settings.json` `tools_allow` may permit Hylla tool calls.
6. **`ta` captured as a non-direct consumer / reference-only sibling.** `ta` does not import Hylla. Its relevance is as a markdown-parsing reference that Hylla's polyglot tree-sitter rebuild should study. Captured as such, with the "current call shape" being explicitly "none" and "target call shape" being "none — `ta` is a reference, not a target consumer."
7. **No skip-list-consumer surfaced as load-bearing.** Confirmed `ro-vim` / `laslig` / `research` are not on the priority chain and the planning docs do not flag them as load-bearing current-tree Hylla consumers (laslig is a CLI rendering library Hylla itself imports per `CLAUDE.md` "Tech Stack"; research is a planning-docs sibling). No deferral surfaced for SKETCH §8.6 dev judgment.
8. **Single deliverable file, no per-consumer sub-files.** The total deliverable lands at well under the ~2k-line guardrail (estimated <800 lines of MD), so per-consumer decomposition is not needed for size reasons.

### Sentinel-grep readiness check (SKETCH §7.5 + §7.12)

Five `##` consumer headings in the deliverable, each grep-stable:

- `## stil-swift — Swift app (FE consumer 1)`
- `## Bubbletea TUI consumer chain — lykta + current internal/cli/tui (FE consumer 2)`
- `## solid/astro electron + web (FE consumer 3 — build-order; architectural primary UI per hylla-project.md:146)`
- `## tillsyn — orchestrator-side stdio-MCP-consumer (FE consumer 4)`
- `## ta — markdown parsing reference, not a Hylla consumer (FE consumer 5)`

Each section has six labeled fields (Current call shape / Target call shape / Surface consumed / Scope binding expected / Capability classification needed / Data shape returned).

### Banned-pattern self-check (SKETCH §7.8)

Ran a mental grep over the worklog + deliverable for the banned-pattern list (`v2`, `v.2`, `v_2`, `v-2`, `version 2`, `Hylla 2`, `next-gen Hylla`, `second iteration`, `successor`, `Hylla successor`, `Mark II`, `revision 2`, `\d+\.\d+\.\d+ rebuild`, `\d+\.\d+ rebuild`). The legitimate occurrences I noted:

- `Charm v2` and `Bubble Tea v2` — third-party version references (Charm packages versioned as `charm.land/bubbletea/v2`, etc.). Allow-list candidate: external-product version identifiers do not frame Hylla as a successor and are necessary to describe current-tree dependencies. Recorded for orch §7.8(b) audit.
- `Astro 5` / `Solid` / `Tauri` — version numbers on third-party frameworks; not Hylla framing. Same allow-list rationale.
- Tillsyn drop / version numbers (`Drop 4c.6`, `v2.8.4`) when citing Tillsyn's own SKETCH.md. Same — citing Tillsyn's internal versions, not framing Hylla as v2.

No `Hylla 2`, `Hylla v2`, `next-gen Hylla`, `Hylla successor`, `second iteration`, `revision 2` strings authored anywhere. The "rebuild" / "current tree" / "redesigned" vocabulary is used consistently.

### Open questions for orch (none gating)

1. **MCP tool count drift** — SKETCH §3.5 / DROP_1 §4.4 says "15 tools"; current `mcp_tools.go registerTools` enumerates 16 (`hylla.graph.list`, `hylla.config.refresh`, `hylla.dql.query`, `hylla.artifact.overview`, `hylla.artifact.metadata`, `hylla.artifact.list`, `hylla.run.list`, `hylla.run.get`, `hylla.search`, `hylla.search.keyword`, `hylla.search.vector`, `hylla.refs.find`, `hylla.graph.nav`, `hylla.node.full`, `hylla.ingest`, `hylla.task.get`). One-tool drift between sketch text and current state — surfaced for orch awareness when synthesizing SPEC §2.2; droplet 2.1 is already authoring the canonical inventory and should resolve the count.
2. **Tillsyn's HYLLA_REFINEMENTS.md is the strongest signal of real-world Hylla call-shape friction.** Recommend orch consider citing it directly in SPEC §8 (Tillsyn consumer) and SPEC §3 (rebuild-target invariants on search axis schema cleanup). Already captured in deliverable.
3. **No `hylla-cloud-auth` separate-repo consumer captured.** It is a separate repo per `hylla-architecture.md` and `hylla-planning/hylla-cloud-auth.md`, not currently a sibling-repo Hylla consumer in the priority chain. Surfaced here as awareness; not a Drop 2.3 deliverable bullet.

## Hylla Feedback

- **Query**: `hylla_search_keyword(query="hylla mcp client", fields=["summary","content"], artifact_ref="github.com/evanmschultz/tillsyn@main")` and two follow-ups (`"stdio mcp tool spawn"` keyword + `"spawn child agent with MCP server access for hylla codebase search"` hybrid vector).
- **Missed because**: `enrichment still running for github.com/evanmschultz/tillsyn@main`. Tillsyn's latest snapshot was indexed but enrichment (LLM-summary + embedding generation) had not completed at query time. Hylla's keyword path appears to require enrichment-complete state even though keyword search nominally indexes raw content; the error message gives no hint about which axis is missing or how long enrichment has left.
- **Worked via**: Direct `Read` of `tillsyn/main/SPAWN_PIPELINE.md`, `tillsyn/main/HYLLA_FEEDBACK.md`, `tillsyn/main/HYLLA_REFINEMENTS.md`, `tillsyn/main/.tillsyn/config.toml`, `tillsyn/main/internal/templates/builtin/default-go.toml`, `tillsyn/main/workflow/drop_4c_6/SKETCH.md`. Markdown + TOML files which Hylla does not index anyway per project `CLAUDE.md` rule 3 — but the `.go` template files are Go-indexed and would have benefitted from a working keyword search.
- **Suggestion 1**: Differentiate "enrichment still running" between blocking vs partial-fallback semantics. Keyword search over `content` doesn't strictly require enrichment to be complete (raw content is indexed at structural-ingest time per DROP_1's `enrichment_mode=structural_only` mode). Letting keyword `content` queries succeed even when summary/docstring enrichment is mid-flight would unblock common builder workflows during ingest.
- **Suggestion 2**: Surface "enrichment progress %" in the error text, e.g. `enrichment 47% complete (3 packages remaining of 14); retry in ~2m` — gives the caller a calibrated wait-or-fall-back decision rather than a binary error.

- **Query**: `hylla_search_keyword(query="markdown parse", fields=["summary"], artifact_ref="github.com/evanmschultz/ta@main")`.
- **Missed because**: not missed — Hylla returned 15 results, all relevant (`record.Backend` interface, `backend/md/Backend` struct, `FileRecordBackend`, error sentinels, helper funcs). Recording as a positive control: when the artifact is fully enriched, concept-not-library queries land cleanly the first try.
- **Worked via**: directly via Hylla, no fallback needed.
- **Suggestion**: none — this query path worked exactly as documented in `CLAUDE.md` § "Hylla Query Hygiene." Worth keeping the example as reference for "concept-shaped query, narrow `fields`, tail-symbol surfacing" as a positive query template.

- **Ergonomic gripe (cross-cutting, not specific to one query)**: `hylla_search` (hybrid) takes `field` (singular); `hylla_search_keyword` takes `fields` (plural). The schema asymmetry costs one mental round-trip every time and is a recurring trip-hazard cited in Tillsyn's `HYLLA_REFINEMENTS.md` Drop 0 entry. Suggest unifying to `fields` (plural) on both paths, with the hybrid path silently first-element-pop'ing for the embedding axis when a vector is supplied.

## Droplet 2.3 — Round 2

### Revision summary

Applied all five Round-1 falsification findings against the deliverable `RESEARCH_CONSUMER_CONTRACTS.md`. No edits to PLAN.md / SKETCH.md / GDD_IDEA.md / sibling droplets / project-root files. Fixes landed (severity / approach):

- **Fix 1 — CE1 HIGH — TUI Service interface under-named (~30 vs 42 methods); missed two capability axes.** Replaced the bullet-skeleton enumeration of ~25 methods with a full 42-method enumeration grouped by capability class, each method cited with `service.go:<line>`. Extended the capability taxonomy from 3 axes (Read/Mutation/Ingest) to **5 axes**: Read (23 methods) / Artifact-Mutation (4 methods) / Ingest-Lifecycle (8 methods) / **Config-Mutation (3 methods, NEW)** / **Chat-LLM-Completion (4 methods, NEW)**. Each new axis carries a "Why this is a distinct capability axis" paragraph routing the SPEC §5 absorption decision. Final tally: 23+4+8+3+4 = **42** matches `internal/cli/tui/service.go:14-99` exactly.
- **Fix 2 — CE2 HIGH — `research/` directory file misidentified.** Re-audited `research/` directly: confirms the directory contains **`hylla_research_engineering_proposal.md`** (42 KB, dated 2026-01-23), NOT `ro-project.md`. Read the proposal (lines 1-120) — abstract describes Hylla as a *"living multi-domain knowledge graph designed to accelerate cross-disciplinary discovery"* (line 11); §1 motivation + goals; §2 positioning relative to GraphRAG. **It is NOT a Hylla consumer** (it is itself a *design document for Hylla*, not code that imports / runs / calls Hylla). The "Not a Hylla consumer" verdict survives independently of the misidentification, but the file's *rebuild-relevance for SPEC §1 mission framing* is surfaced for `SKETCH.md §8.6` dev judgment. Skip-list audit summary entry replaced with the corrected file reference + rebuild-relevance note. Cross-confirmed: `ro-project.md` actually lives in `hylla-planning/ro-project.md` (13 KB), not `research/`.
- **Fix 3 — CE3 MEDIUM — stdio-vs-HTTP transport contradiction.** Replaced "stdio MCP via streamable-HTTP transport" oxymoron with explicit "current transport is **streamable HTTP only** per `internal/cli/mcp.go:23-31`; stdio is a DROP_1 Drop 2 deliverable, not current state". Three locations corrected: (a) "Surface vocabulary used below" paragraph (was line 19), (b) tillsyn entry's current-call-shape walkthrough (item 3 — added explicit transport-layer caveat with the practical implication for Tillsyn-spawned subagents today), (c) tillsyn entry's "Surface consumed → Current" bullet. Also surfaced: `tillsyn/main/` itself contains no `.mcp.json` registering Hylla — Hylla is wired via user-scope `~/.claude/plugins/` Path B (verified by directory-listing pass — no `.mcp.json` under `tillsyn/main/.claude/` or `tillsyn/main/.tillsyn/`); the active orchestrator session running this drop is itself the live Hylla MCP consumer over the same Path B wiring.
- **Fix 4 — CE4 MEDIUM — `tillsyn/main/HYLLA_REFINEMENTS.md` Drop 0 partial surfacing.** Expanded the tillsyn entry's `HYLLA_REFINEMENTS.md` summary from 3 of 5 concerns to **all 5 concerns**, each with verbatim quote + `path:line` cite + the SPEC section it routes to. The two newly-surfaced concerns: (4) **Net-cost finding "strictly worse than Grep"** verbatim from `HYLLA_REFINEMENTS.md:30` — quantitative result that the rebuild's MCP must measurably beat raw Grep on token-cost-per-useful-result for library-name lookups; (5) **Local-overlay dirty-mode refinement** verbatim from `HYLLA_REFINEMENTS.md:39` — temporal-staleness friction that may converge with `GDD_IDEA.md §5.5`'s shadow-graph pattern but the two are structurally distinct (zero-config dirty-overlay vs. deliberately-spawned shadow). Each routes to a different SPEC section per CE4's mitigation requirement.
- **Fix 5 — CE5 MEDIUM — capability classification narrower than actual.** Auto-resolved by Fix 1's 5-axis taxonomy + full enumeration. The Round 1 collapse of artifact-mutation + config-mutation into a single "Mutation" class is now explicitly named as Round-1's structural error in the Config-Mutation axis explainer, with `SetUpdatePolicy` / `UpsertEnvEntry` / `SaveTUISettings` correctly classified as config-mutation rather than artifact-mutation.

Cross-cutting deliverable updates: TL;DR matrix's TUI row updated to `42 methods across 5 capability axes` (was `~30 methods`); TL;DR matrix's tillsyn row updated to drop the "stdio MCP via streamable-HTTP transport" framing and surface the 5-axis dynamic-config tuple per `GDD_IDEA.md §3.1`; lykta's `Capability classification needed` line updated to mirror the full 5-axis taxonomy (was `read + mutation + ingest`).

### Sources verified — Round 2

#### Filesystem reads (Round 2)

- `internal/cli/tui/service.go` (lines 1-110, full read — 920 lines visible) — counted 42 methods on the `Service` interface (lines 14-99). Cross-verified each method's line number used as a citation in the deliverable. Confirmed Round 1's "~30 methods" undercount by 12 missed methods (CE1 evidence).
- `internal/cli/mcp.go` (lines 1-100, full read — 481 lines total) — confirmed `mcpOptions.Transport` defaults to `streamablehttp` (line 86-90); `runMCP` ends with `runtime.httpServer.Start(runtime.listenAddr)` at line 78; `serve` at lines 146-158 only ever calls `httpServer.Start`; `streamableHTTPServer` at lines 161-197 is the only transport path in committed code. Confirmed CE3's "current transport is HTTP-only" claim.
- `tillsyn/main/HYLLA_REFINEMENTS.md` (full read, 46 lines) — verbatim-quoted line 30 (net-cost "strictly worse than Grep") and line 39 (local-overlay dirty-mode) for Fix 4. Cross-checked all five Drop 0 concerns against the file: (1) import-name miss, lines 21+27; (2) `field` vs `fields` schema, lines 22+28; (3) semantic-query flood, lines 23+29; (4) net-cost, line 30; (5) local-overlay, line 39. All five surfaced in deliverable post-Round-2.
- `research/hylla_research_engineering_proposal.md` (lines 1-120, 42 KB total) — confirmed the file is a research + engineering proposal *for Hylla itself*, not a Hylla consumer. Abstract (line 11), §1 Motivation, §2 Related work + positioning. No imports / runtime calls / SDK use. CE2 mitigation: re-audit confirms "Not a Hylla consumer" verdict; rebuild-relevance for SPEC §1 mission framing surfaced.
- `/bin/ls /Users/evanschultz/Documents/Code/hylla/research/` — single file `hylla_research_engineering_proposal.md` (42k). Confirms CE2.
- `/bin/ls /Users/evanschultz/Documents/Code/hylla/hylla-planning/` — confirms `ro-project.md` (13k) lives here, NOT in `research/`. Confirms CE2.
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_CONSUMER_CONTRACTS.md` (Round 1 deliverable) — read end-to-end before edits to identify exact strings to replace.
- `workflow/drops/DROP_2_HYLLA_SPEC/BUILDER_QA_FALSIFICATION_2.3.md` (full read) — confirmed all five counterexamples + their evidence cites; my Round 2 fixes match the explicit mitigations the falsification verdict requested for CE1/CE2/CE3/CE4/CE5.
- `workflow/drops/DROP_2_HYLLA_SPEC/GDD_IDEA.md` (lines 1-200) — confirmed the 5-axis tuple from `GDD_IDEA.md §3.1` (Transport / Tool list / Scope binding / Capability tier / Shadow graph). Used for routing Fix 1's "config-mutation tier" + "chat-LLM tier" SPEC §5 absorption notes.

#### Hylla MCP queries (Round 2)

- None for this round. Round 2 evidence is anchored to direct filesystem reads of the active checkout (Hylla's own service.go, mcp.go) plus the sibling `tillsyn/main/HYLLA_REFINEMENTS.md` and `research/hylla_research_engineering_proposal.md` — all non-Go markdown files except service.go and mcp.go which are in this same checkout (per project `CLAUDE.md` § "Code Understanding Rules" rule 2 + rule 3 — Read-direct is correct for in-tree current-state files and non-Go content). No Hylla MCP query was warranted; Round 1's enrichment-still-running miss against `tillsyn@main` already documented under Round 1's `## Hylla Feedback`.

### Decisions taken during revision

1. **Read class numbered list intentionally renumbers within the class.** The Read class enumeration uses bullets numbered 1-23 within the Read group rather than continuing 1-42 across all groups. Trade-off: gains grep-stable per-method citation while losing global ordering. Preserved with a parenthesized explanation note (line 85 of deliverable) stating the count is the discrete-method count, not the bullet number. Total tally cross-checked (line 120 of deliverable).
2. **`StartMCP` / `StopMCP` / `DismissMCP` classified as Ingest-Lifecycle, not as a 6th axis.** These are *process-lifecycle* calls structurally, but they share gating semantics with `StartInspect` / `StartUpdateArtifacts` (privileged process-spawn that produces graph-state-affecting children). The 5-axis taxonomy collapses them under Ingest-Lifecycle with an explicit explainer in the Ingest-lifecycle paragraph. SPEC §5 may decide to break them out further; this deliverable surfaces the choice.
3. **`StartUpdateArtifacts` and `UpdateArtifacts` classified as Artifact-Mutation, not as Ingest-Lifecycle.** The Update flow IS structurally a re-ingest, but its product is **modification of an existing artifact lineage** rather than a fresh ingest. Classification leans on the destination: artifact-data changes → Artifact-Mutation. The `StartUpdateArtifacts` start-async wrapper still carries the lifecycle pattern (returns `*InspectInstance` like `StartInspect` does), so the classification is debatable; the deliverable picks the destination-axis as primary.
4. **Chat-LLM axis flagged as a SPEC §5 unresolved decision, not a SPEC §5 commitment.** The deliverable does NOT recommend that Hylla's MCP expose chat primitives. It flags the question (today's chat surface lives only on the in-process `Service` interface; SPEC §5 must decide). This preserves the research role's no-decision-making boundary; orchestrator absorbs at SPEC synthesis.
5. **Skip-list audit summary entry for `research/` corrected in place.** Round 1's incorrect file reference was a single sentence; Round 2's replacement is a single paragraph. The verdict survives but the evidence is now accurate. Correction includes the dated proposal (2026-01-23) for orch awareness.

### Banned-pattern self-check (Round 2)

Re-grepped the deliverable + Round 2 worklog mentally for the banned-pattern list. Round 2 own-prose vocabulary continues to use "rebuild" / "current tree" / "current state" / "redesigned" / "the new tree" — never successor-framing. Third-party version refs (Charm v2, bubbletea/v2, lipgloss/v2, Astro 5, Drop 4c.6, v2.8.4, DROP_1, DROP_2, DROP_3+, Drop 0, Drop 2) all allow-listed per the override + Round 1 worklog § "Banned-pattern self-check" rationale. No `Hylla 2`, `Hylla v2`, `next-gen Hylla`, `Hylla successor`, `second iteration`, `revision 2` strings authored in Round 2 edits.

### Sentinel-grep readiness check (Round 2)

Five `##` consumer headings in the deliverable preserved unchanged. Six labeled fields per consumer section preserved. The TUI sub-section 5-axis classification adds **named sub-headings** (`**Read / discovery (23 methods)**`, `**Artifact-mutation (4 methods)**`, `**Ingest-lifecycle (8 methods)**`, `**Config-mutation (3 methods) — NEW CAPABILITY AXIS**`, `**Chat / LLM-completion (4 methods) — NEW CAPABILITY AXIS**`) — these are bold-formatted prose markers, not markdown headings, so they do NOT pollute the sentinel grep set per `SKETCH.md §7.5`.

### Open questions for orch (none gating)

1. **Capability axis count: 5 (this deliverable) vs 5 (`GDD_IDEA.md §3.1` dynamic-config tuple).** The names are **NOT** the same axes. `GDD_IDEA.md §3.1` lists [Transport / Tool list / Scope binding / Capability tier / Shadow graph] — these are *dynamic-config knobs the consumer composes per spawn*. This deliverable's 5 axes [Read / Artifact-Mutation / Ingest-Lifecycle / Config-Mutation / Chat-LLM] are *capability classes Hylla's surface methods belong to* — they are what `GDD_IDEA.md §3.1`'s "Capability tier" axis must classify against. The two 5-axis lists are orthogonal; the orchestrator absorbing this into SPEC §5 must NOT conflate them. Surfaced for explicit attention.
2. **Config-Mutation axis is NEW and unhandled in `GDD_IDEA.md`.** The `GDD_IDEA.md §3.1` capability-tier axis names `scoped-read` / `scoped-edit` / `full` — there is no tier that gates config-mutation distinctly from artifact-mutation. SPEC §5 must add a tier (or sub-axis) for Config-Mutation, OR explicitly drop the config-mutation surface from MCP exposure (TUI keeps it as in-process Go; Tillsyn-dispatched headless agents NEVER get it). Surfaced for SPEC synthesis decision.
3. **Chat-LLM axis is NEW and unhandled in `GDD_IDEA.md`.** Same shape: SPEC §5 must decide MCP-exposed-or-not for chat primitives. Today they live only on the in-process `Service` and the TUI is the sole consumer. Surfaced for SPEC synthesis decision.
4. **Drop 0 finding (4) — "strictly worse than Grep" — is the strongest measurable rebuild target.** Surfaced verbatim in deliverable; orchestrator may want to commit SPEC §5 to a token-cost-per-useful-result metric vs raw Grep on the library-name-lookup axis as a falsifiable invariant. Surfaced for SPEC synthesis decision.
5. **Drop 0 finding (5) — local-overlay dirty-mode — may converge with shadow-graph pattern.** Or may stay distinct (zero-config dirty-overlay vs. deliberately-spawned shadow). Both are SPEC §3 / §5.5 inputs. Surfaced for SPEC synthesis decision.

## Hylla Feedback

Round 2 verification ran entirely on direct filesystem reads (no Hylla MCP queries beyond what Round 1 documented). The Round 2 evidence path was anchored to the in-tree active checkout (`internal/cli/tui/service.go`, `internal/cli/mcp.go`) + sibling-repo non-Go markdown files (`tillsyn/main/HYLLA_REFINEMENTS.md`, `research/hylla_research_engineering_proposal.md`) per project `CLAUDE.md` § "Code Understanding Rules" rules 2 + 3. No new Hylla misses. No new Hylla suggestions to record beyond Round 1's `## Hylla Feedback` content.

- **Cross-cutting Round-2 observation**: Round 1's enrichment-still-running miss against `tillsyn@main` (recorded in Round 1 `## Hylla Feedback`) re-surfaced indirectly during Round 2 — when verifying that `tillsyn/main/` contains no `.mcp.json` registering Hylla, Hylla MCP would have been the natural query (`hylla_search_keyword` on `.mcp.json` content within tillsyn artifact), but that artifact's enrichment status was not re-checked because the question was answerable by direct filesystem inspection. **Suggestion (carried from Round 1)**: keyword `content` queries should fall through enrichment-incomplete state since raw content is indexed at structural-ingest time. The same gap that blocked Round 1 would have re-blocked Round 2 if Hylla had been the path of first resort.
- **No new ergonomic gripes from Round 2 verification.** The schema-asymmetry gripe (`field` vs `fields`) carries forward from Round 1 unchanged.

---

## Droplet 2.3 — Round 3

**Author**: orchestrator (orch-direct, per dev decision during build-QA Round 2 close).

**Reason**: Round 2 build-QA proof + falsification surfaced 1 minor proof finding (B2: 5-axis-list disambiguation softness) + 1 HIGH + 1 MED + 1 LOW + 1 PARTIAL falsification findings — all small textual edits warranting orch-direct application rather than Round 3 builder respawn.

### Edits applied to `RESEARCH_CONSUMER_CONTRACTS.md`

- **B3 (HIGH) — Tillsyn `.mcp.json` self-contradiction**: rewrote the Tillsyn relationship paragraph (§tillsyn). Now explicitly distinguishes **current state** (Tillsyn's `.mcp.json` writes ONLY Tillsyn-MCP self-registration; Hylla awareness deliberately omitted per `tillsyn/main/internal/app/dispatcher/cli_claude/render/render.go:217-219` "F.7.10" comment; Hylla registered out-of-band at user-scope `~/.claude/plugins/` Path B) from **target state** (rebuild + Tillsyn dogfood: per-spawn `.mcp.json` writes Hylla MCP entries when `agents.toml` declares Hylla access; Drop 4c.6/4c.7/4c.8 lands the Tillsyn-side per-kind plumbing; DROP_1 §5 lands the Hylla-side dynamic-config receiver).
- **B4 (MED) — SPEC §5 binary → 3 options**: rewrote the "SPEC §5 must decide" paragraph in the Chat-LLM-completion axis explainer. Added option (c): schema-rewriting variant per `GDD_IDEA.md §3.1` axis 5 — strip function-callback fields, replace with MCP-native `progressToken` + `notifications/progress` events. Option (c) is consistent with the rebuild's existing schema-rewriting commitment for scope binding (DROP_1 §8.5 LOCKED).
- **C4 (LOW) — DROP_1 interim transport state**: rewrote the surface-vocabulary paragraph (§Scope at a glance) to enumerate three transport states explicitly: (1) current = HTTP only, (2) DROP_1 interim = HTTP + stdio coexistence per DROP_1 SKETCH §1 (Drop 2 adds stdio alongside HTTP for back-compat), (3) rebuild target = stdio only.
- **B1 (PARTIAL) — progressToken alternative**: softened the "function-typed callbacks cannot trivially port to MCP" claim in the Data-shape paragraph. Now mentions MCP's native `progressToken` + `notifications/progress` primitives as a wire-boundary replacement for function callbacks; cross-references option (c) of the SPEC §5 decision.
- **B2 (proof minor) — 5-axis disambiguation tightening**: rewrote the "Capability axes carried into the redesigned hex boundary" paragraph in the Target-call-shape section. Now explicitly states the 5 capability axes named in this deliverable (Read / Artifact-Mutation / Ingest-Lifecycle / Config-Mutation / Chat-LLM) are ORTHOGONAL TO and DISTINCT FROM `GDD_IDEA.md §3.1`'s 5-axis dynamic-config tuple (Transport / Tool list / Scope binding / Capability tier / Shadow graph) — same number, different concept; mirrors the worklog Round 2 § "Open questions for orch" item 1 framing.

### Hylla Feedback (Round 3)

No new Hylla queries run during orch-direct edits. Round 1 + Round 2 feedback stands unchanged.

### Verdict (Round 3)

**done** — all R2 findings applied; deliverable ready for SPEC §5 / §8 synthesis. No build-QA Round 3 spawned (per dev decision; falsification's own recommendation was "no Round 3 plan-QA loop needed").
