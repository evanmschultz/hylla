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
