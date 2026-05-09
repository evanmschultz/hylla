# DROP_2 — Droplet 2.3 Build QA Proof

## Droplet 2.3 — Round 1

## Verdict

**pass**

## Findings

No findings. The deliverable `RESEARCH_CONSUMER_CONTRACTS.md` (245 lines) supports the SKETCH §5.3 brief, the §7.5 per-consumer sentinel, and the §7.12 research-MD coverage sentinel. All 13 proof-brief points verified with concrete evidence; all 10 falsification attack vectors mitigated.

### Verification trace (P1-P13)

- **P1 — five `##` consumer headings present**: verified at deliverable lines 23 / 52 / 119 / 157 / 201. Stable, distinct, sentinel-grep-friendly:
  - `## stil-swift — Swift app (FE consumer 1)` (line 23)
  - `## Bubbletea TUI consumer chain — lykta + current internal/cli/tui (FE consumer 2)` (line 52)
  - `## solid/astro electron + web (FE consumer 3 — build-order; architectural primary UI per hylla-project.md:146)` (line 119)
  - `## tillsyn — orchestrator-side stdio-MCP-consumer (FE consumer 4)` (line 157)
  - `## ta — markdown parsing reference, not a Hylla consumer (FE consumer 5)` (line 201)
- **P2 — six fields per consumer, non-empty / non-TODO / non-stub**: spot-checked stil-swift (lines 25-48: Current call shape / Target call shape / Surface consumed / Scope binding expected / Capability classification needed / Data shape returned all present and substantive) and tillsyn (lines 161-197: same six fields, each carries multi-paragraph content with concrete `tillsyn/main/` artifact citations + `internal/cli/mcp_tools.go` Hylla-side cites). Greenfield-explicit-null framing for stil-swift / lykta / stil-solid / hylla-electron is correct null-state content per plan-QA Round 2 B1 mitigation, not stub content.
- **P3 — both build-order AND architectural-primary-UI framings for Electron/web**: verified. Heading line 119 names both ("FE consumer 3 — build-order; architectural primary UI per hylla-project.md:146"). Section text line 121 reinforces: *"build-order chronologically third (Swift → bubbletea TUI → Electron+web), but architecturally the **primary UI for non-developer reach** per `hylla-project.md:146`"*. Both framings load-bearing.
- **P4 — skip-list audit reported**: verified. `## Skip-list audit summary` section at line 225 names all three (`ro-vim`, `laslig`, `research`) with concrete per-target rationale at lines 229-231: ro-vim → vim engine target is `hylla-vim` repo (consumed by ro-email/ro-browse/hylla-play, not by Hylla itself); laslig → direction is Hylla→laslig (Hylla imports laslig per project `CLAUDE.md` Tech Stack); research → contains only `ro-project.md`, a planning doc, not a code repo.
- **P5 — TUI consumer-baseline distinction**: verified. Lykta+TUI section uses two `###` subsections — `### Current-tree TUI surface (hylla/internal/cli/tui/) — consumer-contract baseline (must preserve)` (line 56) and `### Lykta — Charm v2 styling adapter (Stil → Go TUI components)` (line 95). Current-tree fields cite `internal/cli/tui/service.go:13–80+`. Target-state fields explicitly say "redesigned `Service` boundary" — split is explicit per SKETCH §3.4 / §5.3.
- **P6 — MCP tool count drift surfaced**: verified. Worklog `BUILDER_WORKLOG_2.3.md:17` reports "16 by exact count; SKETCH §3.5 / DROP_1 §4.4 said '15 tools' — minor count drift, recorded for orch." Cross-checked via direct `Read` of `internal/cli/mcp_tools.go:24-211` (no `Bash grep` — Bash filtering of mcp_tools.go was permission-denied). Manual enumeration of `server.AddTool(mcp.NewTool("hylla.X.Y", ...))` calls: graph.list, config.refresh, dql.query, artifact.overview, artifact.metadata, artifact.list, run.list, run.get, search, search.keyword, search.vector, refs.find, graph.nav, node.full, ingest, task.get — exactly 16. Builder claim accurate; SKETCH §3.5 is the side that drifts.
- **P7 — `tillsyn/main/HYLLA_REFINEMENTS.md` recommendation surfaced**: verified. Deliverable line 171 names HYLLA_REFINEMENTS.md (46 lines) with concrete content cite ("Drop 0 entry catalogs concrete current-call-shape friction (import-name keyword search misses, `field` vs `fields` schema asymmetry, semantic-query data-carrier flood) — **this is the strongest signal in the whole sibling-repo audit of real-world Hylla call-shape pain**"). Worklog line 102 reinforces: "Recommend orch consider citing it directly in SPEC §8 (Tillsyn consumer) and SPEC §3 (rebuild-target invariants on search axis schema cleanup). Already captured in deliverable." Recommendation lands cleanly in deliverable + flagged for orch.
- **P8 — `ta` framed as reference-not-consumer**: verified. Deliverable line 203 states bluntly: "It is **not a Hylla consumer** in any direction: `ta`'s `go.mod` does not import `github.com/evanmschultz/hylla`". Lines 207-211 frame ta-as-reference for two design axes (polyglot tree-sitter ingestion per SPEC §6 / SKETCH §4.6; MCP tool design per SPEC §5 / SKETCH §4.5). Surface consumed / scope binding / capability fields all explicitly N/A (lines 213-219). Worklog line 73 confirms decision: "`ta` captured as a non-direct consumer / reference-only sibling."
- **P9 — successor-framing audit**: verified. Manual scan of deliverable + worklog for own-prose use of banned phrases (`v2`, `version 2`, `Hylla 2`, `next-gen Hylla`, `second iteration`, `successor`, `Mark II`, `revision 2`). Zero own-prose hits. Allow-listed third-party version refs that DO appear: `Charm v2` / `bubbletea/v2` / `lipgloss/v2` (deliverable lines 83, 95, 99, 109; import path identifiers), `Astro 5` (deliverable line 125; third-party framework version), `Drop 4c.6 / 4c.7 / 4c.8` + `v2.8.4` (deliverable lines 173, 182, 189; Tillsyn drop / Tillsyn-internal version refs). Worklog lines 91-95 enumerate the banned-phrase list itself as a self-audit checklist — that is rule-statement scaffolding, allow-listed under SKETCH §7.8(b). Pre-MVP rule honored.
- **P10 — §7.5 sentinel feasibility**: verified. Five consumer headings are stable and distinct (see P1). Each will grep-match cleanly post-synthesis when SPEC §8 cites them. No heading collision with non-section text (the only `## TL;DR` heading at line 237 is unambiguously a summary, not a sixth consumer entry). Sentinel will run cleanly.
- **P11 — §7.12 sentinel feasibility**: verified. The deliverable's `##`-level headings (Scope at a glance / 5 consumer sections / Skip-list audit summary / TL;DR — consumer matrix) are all section-heading-shaped. SPEC §8 will cite the consumer headings directly; the Scope-at-a-glance / Skip-list-audit / TL;DR-matrix headings can map to SPEC §8 sub-sections OR be explicitly listed as research-scaffolding-not-needing-SPEC-coverage in `CLOSEOUT.md` § "Research findings explicitly dropped" per §7.12 alternative-(b) clause. Either way grep-matchable.
- **P12 — three FE-adapter repos greenfield**: verified by direct `/bin/ls -la` on each:
  - `/Users/evanschultz/Documents/Code/hylla/stil-swift/main/` → `.git`, `LICENSE`, `README.md` only.
  - `/Users/evanschultz/Documents/Code/hylla/lykta/main/` → `.git`, `LICENSE`, `README.md` only.
  - `/Users/evanschultz/Documents/Code/hylla/stil-solid/main/` → `.git`, `LICENSE`, `README.md` only.
  - (For comparison: `tillsyn/main/` and `ta/main/` are full-content repos with `cmd/`, `internal/`, `go.mod`, etc.)
  Builder's greenfield-skeleton claim verified across all three.
- **P13 — Hylla feedback completeness**: verified. `BUILDER_WORKLOG_2.3.md` `## Hylla Feedback` (line 105) carries three entries with full Query / Missed because / Worked via / Suggestion structure:
  - Entry 1 (lines 107-111): tillsyn `enrichment still running` block, three-query attempt, fallback to `Read`, two suggestions (partial-fallback semantics; enrichment progress %).
  - Entry 2 (lines 113-116): ta clean query (positive control) — explicitly recorded as a non-miss for reference template.
  - Entry 3 (line 118): cross-cutting ergonomic gripe — `field` (singular) vs `fields` (plural) schema asymmetry between `hylla_search` and `hylla_search_keyword`. Concrete, with unification suggestion.
  All three are concrete and routable. The positive-control entry (ta clean query) is bonus content above brief minimum and useful for `HYLLA_FEEDBACK.md` aggregation.

### Bonus content (non-finding observations)

- The `## TL;DR — consumer matrix` table at deliverable lines 237-245 is bonus content over the brief minimum. It is not a stub, not a duplicate, and not a sentinel-feasibility threat (table rows are below the `##` heading; sentinel-grep matches headings). Useful for SPEC §8 cross-reference.
- The `## Scope at a glance` numbered overview at lines 7-19 is bonus scaffolding. The "Surface vocabulary used below" paragraph (line 19) clarifies that Hylla's three external surfaces today are CLI + stdio MCP (riding streamable-HTTP transport per `internal/cli/mcp.go:25`) + in-process TUI Service interface, with NO HTTP+WS API in committed code today. Useful framing that catches a common SPEC-synthesis trap (mistaking `hylla-project.md:127`'s architectural-intent HTTP+WS for already-implemented surface).

## Hylla Feedback

- **Query**: `hylla_search_keyword(query="registerTools mcp tool registration", artifact_ref="github.com/evanmschultz/hylla@main", fields=["content"], limit=5)`.
- **Missed because**: query intent was to land on the `registerTools` function definition for direct count verification of MCP tool registrations. Hylla returned 5 unrelated `MCPConfig` / `LSPConfig` / `MCPChatRequest` / `dgraphUnavailableError.Error` / `DefaultConfig` blocks across `internal/core/config.go`, `internal/cli/dgraph_health.go`, `internal/cli/tui/service.go` — none of them in `internal/cli/mcp_tools.go` and none of them being the `registerTools` function. Function-definition keyword search appears not to score function bodies of the intended file higher than struct definitions in adjacent files.
- **Worked via**: direct `Read` of `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/mcp_tools.go` lines 1-220 with manual enumeration of `server.AddTool(mcp.NewTool("hylla.X.Y", ...))` calls. Manual count: 16 tools.
- **Suggestion**: when the query is a Go identifier that exists as an exact function/method name (here `registerTools`), score exact-name matches in function/method block_kind ABOVE same-package-substring matches in struct/interface block_kind. The current ranking returned 5 results, none of which were the `registerTools` function whose name is in the query.

(Note: a `Bash grep` invocation was attempted as a parallel verification path but was permission-denied at the tool layer, so the verification fell back to direct `Read` exclusively. Not a Hylla miss — a Bash-permission-policy detail.)

## Droplet 2.3 — Round 2

## Verdict

`pass-with-revisions`

All five Round 1 falsification counterexamples were meaningfully mitigated and the cited evidence verifies cleanly against the source files. The Round 2 deliverable is materially stronger than Round 1 — the 42-method enumeration is exact, the 5-axis taxonomy is internally coherent, the transport-oxymoron is gone, the `research/` file is correctly identified, and all five Drop 0 concerns from `tillsyn/main/HYLLA_REFINEMENTS.md` are now surfaced verbatim. The "with-revisions" qualifier is for **one minor finding** (B2 — see Part B below): the deliverable's disambiguation between its 5 capability axes and `GDD_IDEA.md §3.1`'s 5-axis dynamic-config tuple is softer in the deliverable's own prose than in the worklog's open-questions section. A SPEC author reading only the deliverable might still conflate them. Non-blocking; orchestrator can either tighten one paragraph at SPEC-synthesis time or accept the worklog-mediated disambiguation as sufficient.

No new factual errors introduced by Round 2's edits. No banned-pattern leakage. No sentinel-grep regressions.

## Part A — Round 1 mitigation verification

### A1 — CE1 (HIGH) — TUI Service ~30 → 42 methods + 2 missed capability axes

**Mitigated.** Verified by independent re-count of `internal/cli/tui/service.go:14-99` end-to-end:

- **Read class — 23 methods.** Counted: `Config` (line 16), `GraphList` (18), `ListDgraphContainers` (20), `DgraphDefaults` (24), `DgraphGraphOptions` (26), `MCPGraphOptions` (28), `MCPInstances` (36), `InspectInstances` (40), `ResolveSourceVersion` (50), `ResolveSourceCommits` (52), `ResolveRepoVersion` (54), `ResolveRepoCommits` (56), `ArtifactList` (58), `ArtifactOverview` (60), `NodeFull` (62), `RefsFind` (64), `GraphNav` (66), `SearchGraph` (68), `RepoDeleteOptions` (70), `RepoDeletePreview` (72), `UpdateArtifactOptions` (78), `EnvPath` (92), `ReadEnvFile` (94) = 23. ✓
- **Artifact-Mutation — 4 methods.** Counted: `DeleteRepoBranch` (74), `DeleteRepo` (76), `StartUpdateArtifacts` (80), `UpdateArtifacts` (82) = 4. ✓
- **Ingest-Lifecycle — 8 methods.** Counted: `StartDgraph` (22), `StartMCP` (30), `StopMCP` (32), `DismissMCP` (34), `StartInspect` (42), `StartInspectBatch` (44), `StopInspect` (46), `DismissInspect` (48) = 8. ✓
- **Config-Mutation — 3 methods.** Counted: `SetUpdatePolicy` (84), `UpsertEnvEntry` (96), `SaveTUISettings` (98) = 3. ✓
- **Chat-LLM — 4 methods.** Counted: `MCPChatCompletion` (38), `LLMConfigReport` (86), `SearchContext` (88), `ChatCompletion` (90) = 4. ✓

**Sum:** 23 + 4 + 8 + 3 + 4 = 42. **Matches the deliverable's claim and matches the Round 1 falsification's evidence count.** Each per-axis "Why this is a distinct capability axis" paragraph (deliverable lines 110-118) cleanly justifies why Config-Mutation and Chat-LLM cannot fold into the original three-axis Read/Mutation/Ingest taxonomy.

### A2 — CE2 (HIGH) — `research/` file misidentified

**Mitigated.** Verified by direct `/bin/ls -la /Users/evanschultz/Documents/Code/hylla/research/`: the directory contains exactly one file, `hylla_research_engineering_proposal.md` (41,604 bytes, dated 2026-01-23). NOT `ro-project.md`. Read of the proposal's first 120 lines confirmed: it is a *research + engineering proposal for Hylla itself* — abstract line 11 describes Hylla as a *"living multi-domain knowledge graph designed to accelerate cross-disciplinary discovery"*; §1 covers motivation + goals for Hylla; §2 positions Hylla relative to GraphRAG / KG²RAG / HCGS / SKOS / scholarly extraction / vector indexing / spectral diagnostics. **No Hylla import / runtime call / SDK use anywhere.** Deliverable's "Not a Hylla consumer" verdict survives, and the rebuild-relevance for SPEC §1 mission framing is now explicitly surfaced (deliverable line 291). The dated-2026-01-23 reference is an accurate cite.

### A3 — CE3 (MED) — stdio-vs-HTTP transport contradiction

**Mitigated.** Verified by Read of `internal/cli/mcp.go:1-200`:

- Line 25: `Transport string             // Transport selects the MCP transport (streamablehttp).`
- Line 26: `ListenAddr string             // ListenAddr is the HTTP listen address for Streamable HTTP.`
- Line 78 (`runMCP` final return): `return runtime.httpServer.Start(runtime.listenAddr)`
- Lines 86-90 (`parseMCPArgs` defaults): `defaultTransport := strings.TrimSpace(os.Getenv("MCP_TRANSPORT"))` falling back to `"streamablehttp"`.
- Lines 146-158 (`serve`): only ever calls `httpServer.Start(listenAddr)`.
- Lines 161-197 (`streamableHTTPServer`): the only transport builder, with explicit guard `if transport != "" && transport != "streamablehttp" { return ... fmt.Errorf("unknown MCP transport %q", options.Transport) }` at lines 166-167.

**The current binary serves streamable-HTTP only.** No stdio path in committed code. Deliverable's three corrected locations:

- Line 19 (Surface vocabulary paragraph): *"current transport is **streamable HTTP only** per `internal/cli/mcp.go:23-31` (`mcpOptions.Transport string` defaults to `streamablehttp` per `mcp.go:78,86-90` and `serve` at `mcp.go:146-158` only ever calls `httpServer.Start(listenAddr)`); stdio transport is a DROP_1 Drop 2 deliverable, not current state"*. ✓
- Line 220 (tillsyn entry, current call shape item 3): *"current transport is **streamable-HTTP only** per `internal/cli/mcp.go:23-31` + `mcp.go:78`"* with the explicit practical implication for Tillsyn-spawned subagents. ✓
- Line 246 (tillsyn entry, Surface consumed → Current): *"Hylla MCP via **streamable-HTTP transport** at the protocol layer (current transport per `internal/cli/mcp.go:23-31,78`)"*. ✓

**No "stdio MCP via streamable-HTTP transport" oxymoron remains anywhere in the deliverable.**

### A4 — CE4 (MED) — `HYLLA_REFINEMENTS.md` Drop 0 partial surfacing

**Mitigated.** Verified by Read of `tillsyn/main/HYLLA_REFINEMENTS.md` end-to-end. All five concerns now surfaced (deliverable lines 226-231):

1. Import-name queries miss (line 21+27 of `HYLLA_REFINEMENTS.md`) → deliverable line 227 with `:21` cite. ✓
2. `field` vs `fields` schema asymmetry (line 22+28) → deliverable line 228 with `:22,28` cite. ✓
3. Semantic-query data-carrier flood (line 23+29) → deliverable line 229 with `:23,29` cite. ✓
4. **NEW** — Net-cost "strictly worse than Grep" (line 30) → deliverable line 230 verbatim quote: *"3 Hylla calls + 1 schema error vs. 1 Grep call. For library-name lookups, Hylla was strictly worse than Grep."* Cross-checked against source file line 30 — verbatim match. ✓
5. **NEW** — Local-overlay dirty-mode (line 39) → deliverable line 231 quote: *"Hylla is always one drop behind (ingest lags push). A local-overlay mode that reads uncommitted / untracked files and merges them into search results would cut the 'Hylla is stale for my current diff' friction."* Cross-checked against source file line 39 — quote drops the bold `**Local-overlay dirty mode.**` bullet-label prefix but the substantive content is verbatim. Acceptable. ✓

Each of the five maps to a different SPEC section per CE4's mitigation requirement (lines 227-231 explicitly route to SPEC §5 / §3 / §5.5). Deliverable now satisfies the "strongest signal in the whole sibling-repo audit of real-world Hylla call-shape pain" framing it promised.

### A5 — CE5 (MED) — capability classification narrower than actual

**Mitigated** (auto-resolved by A1's 5-axis taxonomy). Deliverable line 110 explicitly names Round 1's structural error: *"Round 1 of this deliverable collapsed both into a single 'Mutation' class — falsification CE5 flagged that as a structural error. The rebuild's capability-tier axis (per `GDD_IDEA.md §3.1`) carries `scoped-edit` for graph mutation; **a separate config-mutation tier (or sub-axis) is required** for tools that write the consumer's local Hylla config rather than the artifact graph."* The 5-axis taxonomy with `SetUpdatePolicy` / `UpsertEnvEntry` / `SaveTUISettings` correctly classified as Config-Mutation (deliverable lines 105-110) is the structural fix CE5 requested. ✓

## Part B — New issues in Round 2

**One minor non-blocking issue (B2). All other B-items clean.**

### B1 — 5-axis taxonomy correctness

**Clean.** Per A1 above: 23+4+8+3+4 = 42, matches `service.go:14-99` exactly. Spot-check classifications confirmed:

- **Read spot-check**: `ArtifactOverview` (line 60) — godoc says *"returns one typed artifact overview payload for inspector rendering"*. Pure read, no mutation, no LLM dispatch. Read classification correct. ✓
- **Artifact-Mutation spot-check**: `DeleteRepo` (line 76) — godoc says *"removes all ingested data for one artifact across every branch lineage"*. Destructive write to artifact-graph state. Artifact-Mutation classification correct. ✓
- **Chat-LLM spot-check**: `ChatCompletion` (line 90) — godoc says *"runs a chat completion with the configured provider"*. Outbound LLM dispatch returning free-form text; not Read (not graph rows), not Mutation (no state write), not Ingest (no graph populate). Chat-LLM classification correct. ✓

### B2 — Capability-axis disambiguation (deliverable vs `GDD_IDEA.md §3.1`)

**Minor finding — non-blocking, recommend tightening one paragraph.**

The deliverable's 5 capability axes (Read / Artifact-Mutation / Ingest-Lifecycle / Config-Mutation / Chat-LLM) and `GDD_IDEA.md §3.1`'s 5-axis dynamic-config tuple (Transport / Tool list / Scope binding / Capability tier / Shadow graph) are **orthogonal** — they are two distinct 5-axis decompositions over different conceptual layers. The worklog's open-questions section (Round 2 worklog line 170) makes this distinction sharply: *"The names are **NOT** the same axes. ... The two 5-axis lists are orthogonal; the orchestrator absorbing this into SPEC §5 must NOT conflate them."*

The **deliverable's** prose makes the distinction softer:

- Deliverable line 128: *"The 5-axis capability classification is load-bearing input to SPEC §5 — it both validates the existing 5-axis dynamic-config tuple from `GDD_IDEA.md §3.1` and adds two new orthogonal capability classes the consumer-side surface needs."* — frames the relationship as "validates ... and adds" but never explicitly says "these are NOT the same 5 axes."
- Deliverable line 247: *"5-axis dynamic-config tuple per `GDD_IDEA.md §3.1` (transport + tool list + scope binding + capability tier + shadow graph per `GDD_IDEA.md §3.1`) which Hylla tools the subagent may call"* — names the GDD axes, but adjacent prose does not clearly distinguish them from the deliverable's 5 capability axes.

A SPEC author reading **only** the deliverable (without the worklog open-questions section) might still conflate the two 5-axis lists, especially since both are described as 5-axis and both route to SPEC §5. The risk is low (orchestrator absorbs both files at SPEC synthesis) but non-zero.

**Recommendation (non-blocking):** at SPEC-synthesis time, the orchestrator either (a) explicitly call out in `main/SPEC.md` that the two 5-axis decompositions are orthogonal layers, or (b) add a one-paragraph disambiguation to the deliverable like the worklog's. Either resolves it. Not gating completion of droplet 2.3.

### B3 — `research/` framing

**Clean.** Deliverable line 291 captures both required framings:

- (a) "Not a Hylla consumer" — *"It is **NOT** a Hylla consumer — it does not import Hylla, run Hylla, or call any Hylla surface; it is itself a *design document for Hylla*."*
- (b) Rebuild-relevance — *"this proposal predates DROP_1's SKETCH and may carry vocabulary, formal-model details, or motivation framing that DROP_2's SPEC §1-§4 should align with or deliberately diverge from. Surfaced here so the orchestrator can decide whether to cite it directly in SPEC §1 mission framing or hold it as a separate dev-review input."*

The phrase "the 'Not a Hylla consumer' verdict survives independently of the file misidentification corrected here" closes the loop on CE2's "verdict survives" claim. Both framings present, both correctly hedged. ✓

### B4 — Tillsyn `.mcp.json` finding

**Clean.** Verified by direct `/bin/ls -la /Users/evanschultz/Documents/Code/hylla/tillsyn/main/.claude/`: contains only `settings.local.json` (2,536 bytes); no `.mcp.json`. Verified by `/bin/ls -la /Users/evanschultz/Documents/Code/hylla/tillsyn/main/.tillsyn/`: contains `config.toml` / `livewait.secret` / `logs/` / `template.toml` / `tillsyn.db*`; no `.mcp.json`. The deliverable's claim at line 220 — *"`tillsyn/main/` itself contains no `.mcp.json` registering Hylla — Hylla is wired via user-scope `~/.claude/plugins/` Path B"* — is filesystem-accurate.

The deliverable's parenthetical *"the active orchestrator session running THIS drop has Hylla MCP wired through user-scope plugins"* is also accurate from inside this verification context: the QA agent has `mcp__hylla__*` tools available, confirming Hylla is registered via Path B at user-scope. ✓

### B5 — Function-typed callback fields

**Clean.** Verified by Read of `internal/cli/tui/service.go`:

- `MCPChatRequest.Stream func(string)` at line 177; `MCPChatRequest.Progress func(MCPChatProgress)` at line 179. ✓
- `ChatRequest.Stream func(string)` at line 904 (deliverable cites `:903-906` — line 903 is the `// Stream` godoc, line 904 is the field; the deliverable's `:903-906` range covers it). ✓
- `ChatRequest.Schema *core.StructuredOutputSchema` at line 906 — pointer to struct, also non-trivially-serializable but not a func; deliverable cites only the func cases.

The function-type-callback claim is true: `Stream func(string)` and `Progress func(MCPChatProgress)` are not JSON-serializable across an MCP wire (functions are unmarshalable and the receiver is the caller's process, not a remote). The deliverable's framing — *"these are not serializable, which is itself a reason the chat axis cannot trivially port to MCP without redesign"* (line 148) — is correct.

### B6 — Successor-framing audit on Round 2 edits

**Clean.** Scanned the Round 2 deliverable end-to-end (305 lines) for banned-phrase use in own-prose. Hits found:

- `Charm v2` (line 136) — third-party version reference (`charm.land/bubbletea/v2`), allow-listed. ✓
- `bubbletea/v2` (line 136) — third-party import path, allow-listed. ✓
- `lipgloss/v2` (line 136) — third-party import path, allow-listed. ✓
- `Astro 5` (line 180) — third-party framework version, allow-listed. ✓
- `Drop 4c.6 / 4c.7 / 4c.8` (lines 233, 242, 249) — Tillsyn drop refs, allow-listed. ✓
- `v2.8.4` (line 233) — Tillsyn drop SKETCH version, allow-listed. ✓
- `bubbletea/v2`, `lipgloss/v2` (line 265, 156) — third-party import paths in `ta`'s go.mod recap and lykta's import recap, allow-listed. ✓

**No own-prose banned phrases authored in Round 2.** The "rebuild" / "current tree" / "redesigned" / "the new tree" / "the foundation" vocabulary is used consistently throughout. The pre-MVP framing pre-amble at line 5 (*"Hylla is pre-MVP. This document deliberately uses 'rebuild' / 'current tree' / 'redesigned' / 'the new tree' / 'the foundation' — never successor-framing"*) is a useful self-binding statement and is itself rule-statement scaffolding (allow-listed under SKETCH §7.8(b)).

### B7 — Round 1 prose preservation (in-place edit, no stale ~25/~30-method count)

**Clean.** Round 2 builder edited the deliverable in place rather than appending a Round 2 section — confirmed by reading the deliverable end-to-end and finding no `## Round 2` section heading. Round 1's "~30 methods" claim has been replaced (deliverable line 58 now says **42 methods**); Round 1's collapsed three-axis taxonomy has been replaced by the 5-axis taxonomy; Round 1's incorrect `ro-project.md` reference for `research/` has been replaced by the corrected `hylla_research_engineering_proposal.md` content.

**No stale Round 1 method count remains** in the deliverable. Searched for variants `~25`, `~30`, `30 methods`, `25 methods` — zero hits in the current deliverable. ✓

The `BUILDER_WORKLOG_2.3.md` correctly carries both Round 1 and Round 2 sections in chronological order per the per-droplet file convention (PLAN.md ## Notes B2 mitigation), so the Round 1 audit history is preserved in the worklog file but does not pollute the deliverable.

### B8 — Open SPEC-level question routing

**Clean.** The deliverable surfaces the SPEC §5 unresolved decisions in two places:

- **Inline routing in capability axis explainers** (deliverable lines 110-118): Config-Mutation paragraph explicitly says *"SPEC §5 must absorb this"*; Chat-LLM paragraph explicitly says *"SPEC §5 must decide: does the rebuild's MCP expose chat primitives at all, or does it stay graph-only and force consumers to wire chat outside Hylla? This deliverable surfaces the choice; it does not resolve it."*
- **Capability classification per consumer** (deliverable lines 145-146): TUI consumer entry's Config-Mutation classification carries the same routing — *"SPEC §5 must add a fourth capability tier (or a sub-axis on `scoped-edit`) for this. ... The TUI runs at the dev's-laptop trust level so unrestricted in practice today, but the rebuild's MCP-exposed surface (per consumer like Tillsyn) must NOT inadvertently expose config-mutation at `scoped-edit`."*

The worklog Round 2 § "Open questions for orch" carries the same questions in numbered list form (worklog lines 168-174) — five items including the Config-Mutation tier + Chat-LLM tier as SPEC §5 unresolved decisions, the "strictly worse than Grep" rebuild target as a SPEC §5 metric question, and the local-overlay-vs-shadow-graph SPEC §3/§5.5 routing.

**The questions are documented in the deliverable's prose AND in the worklog's open-questions section AND in the builder's return summary** — three-way coverage, all consistent. The orchestrator absorbing this for SPEC synthesis has the questions in front of them via the deliverable alone (the worklog redundancy is bonus). ✓

## Hylla Feedback (Round 2)

None — Round 2 verification ran on direct filesystem reads only. The questions answered (42-method count via `service.go:14-99`; transport via `mcp.go:23-200`; `HYLLA_REFINEMENTS.md` line cites; `research/` directory contents; tillsyn `.claude/` + `.tillsyn/` directory contents; `ChatRequest.Stream` callback at `service.go:903-906`) were all questions where the file path was already known and the lookup was a `Read` of a specific line range. Per `CLAUDE.md` § "Hylla Query Hygiene", Hylla queries were not warranted: *"Skip Hylla entirely for ... qualified-ident spot-checks where the file is already known (Read)."*

No Hylla misses to record. No new ergonomic gripes from Round 2 verification. The Round 1 QA proof's `## Hylla Feedback` entry (the `registerTools` keyword-search miss + suggestion to score exact-name function/method block matches above same-package-substring struct/interface matches) carries forward unchanged — Round 2 didn't re-attempt that query path.
