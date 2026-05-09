# DROP_2 — Droplet 2.3 Build QA Falsification

## Droplet 2.3 — Round 1

## Verdict

`fail`

Five confirmed counterexamples (two HIGH, three MEDIUM). Two of them surface concrete factual errors in the deliverable (F5 under-counts the TUI Service surface by ~30%; F14 misidentifies the file in `research/`). Two surface omitted-content gaps that affect downstream SPEC §8 fidelity (F6 internal incoherence on Hylla MCP transport, F11 partial surfacing of the audit's strongest signal). One (F7) overlaps F5's surface-undercounting evidence.

## Counterexamples

### CE1 — F5: TUI Service interface under-named (~30 vs 42 methods); missed capability classes

- **Severity**: HIGH.
- **Attack**: Deliverable line 58 says the current-tree TUI `Service` interface (`internal/cli/tui/service.go:13–80+`) defines "~30 methods." The actual interface declares **42 methods**. The deliverable's bulleted enumeration in lines 60-69 names only ~25 methods explicitly, omitting an entire surface class.
- **Evidence**: `internal/cli/tui/service.go:13–99` (lines 14–99 of the file). Methods declared (counted from the file content):
  1. `Config`, 2. `GraphList`, 3. `ListDgraphContainers`, 4. `StartDgraph`, 5. **`DgraphDefaults`**, 6. **`DgraphGraphOptions`**, 7. **`MCPGraphOptions`**, 8. `StartMCP`, 9. `StopMCP`, 10. `DismissMCP`, 11. `MCPInstances`, 12. `MCPChatCompletion`, 13. `InspectInstances`, 14. `StartInspect`, 15. `StartInspectBatch`, 16. `StopInspect`, 17. `DismissInspect`, 18. `ResolveSourceVersion`, 19. `ResolveSourceCommits`, 20. `ResolveRepoVersion`, 21. `ResolveRepoCommits`, 22. `ArtifactList`, 23. `ArtifactOverview`, 24. `NodeFull`, 25. `RefsFind`, 26. `GraphNav`, 27. `SearchGraph`, 28. `RepoDeleteOptions`, 29. `RepoDeletePreview`, 30. `DeleteRepoBranch`, 31. `DeleteRepo`, 32. `UpdateArtifactOptions`, 33. `StartUpdateArtifacts`, 34. **`UpdateArtifacts`**, 35. **`SetUpdatePolicy`**, 36. **`LLMConfigReport`**, 37. **`SearchContext`**, 38. **`ChatCompletion`**, 39. **`EnvPath`**, 40. **`ReadEnvFile`**, 41. **`UpsertEnvEntry`**, 42. **`SaveTUISettings`**.
- **Bolded methods are ENTIRELY missing from the deliverable's enumeration AND classification.** The undercount is ~30%, but more importantly the class of missing methods reveals a missed capability axis:
  - **Config-mutation surface** (`UpsertEnvEntry`, `SaveTUISettings`, `SetUpdatePolicy`) — the TUI WRITES the user's `config.toml` and env files. Deliverable lines 87-91 only classify Mutation = `DeleteRepo` + `DeleteRepoBranch` (artifact-data mutation). Config mutation is a structurally different capability class — different scope, different durable state, different blast radius.
  - **Chat / LLM-completion surface** (`MCPChatCompletion`, `ChatCompletion`, `LLMConfigReport`, `SearchContext`) — the TUI is a chat client too. Deliverable mentions `MCPChatCompletion` once at line 64 but never classifies it. Chat/LLM is not Read/Mutation/Ingest — it's an outbound LLM call that consumes graph context. That's a fourth capability axis the deliverable's three-class taxonomy doesn't model.
  - **Discovery / configuration-resolution sub-surface** (`DgraphDefaults`, `DgraphGraphOptions`, `MCPGraphOptions`) — adjacent to `GraphList` but distinct in semantics (defaults vs filtered selection). Deliverable says only "`GraphList`" without naming the related discovery methods.
- **Mitigation**: the deliverable's "consumer-contract baseline (must preserve)" framing for the current TUI is the load-bearing claim downstream SPEC §8 will absorb. Under-naming the surface by 30% and missing two capability axes (config mutation + chat) means SPEC §8's TUI-consumer contract will silently lose those surfaces unless this is corrected. Builder must (a) replace "~30 methods" with the actual count and the full surface enumeration (or a categorized reference like "all 42 methods grouped by surface class"), (b) extend the capability classification taxonomy to include config-mutation as a distinct class from artifact-mutation, and (c) classify the chat/LLM-completion surface explicitly (whether as a fourth class or as a documented exclusion).

### CE2 — F14: `research/` directory file misidentified

- **Severity**: HIGH (factual error).
- **Attack**: Deliverable line 231 says `research/` "contains only a single file `ro-project.md` — a planning doc, not a code repo. Not a Hylla consumer." This is wrong on two counts: the directory's actual file is **`hylla_research_engineering_proposal.md`** (42 KB), and `ro-project.md` lives in a different directory (`hylla-planning/ro-project.md`).
- **Evidence**:
  - `/bin/ls /Users/evanschultz/Documents/Code/hylla/research/` returns a single file: `hylla_research_engineering_proposal.md` (42k size). NO `ro-project.md`.
  - `/bin/ls /Users/evanschultz/Documents/Code/hylla/hylla-planning/` includes `ro-project.md` — that's where the file actually lives. SKETCH.md §3.3 (line 52) lists `ro-project.md` as one of the per-consumer planning files in `hylla-planning/`.
  - The deliverable's audit of `research/` therefore (a) cites a file that isn't there, (b) drops the file that IS there from any consideration, and (c) confuses two distinct directories (`research/` engineering proposal vs `hylla-planning/` per-consumer planning docs).
- The dropped file is non-trivial: at 42 KB it is the largest item in the audit's skip-list and may itself contain rebuild-relevant content (the filename `hylla_research_engineering_proposal.md` suggests engineering proposal content for Hylla itself). The deliverable's "Not a Hylla consumer" verdict for `research/` may be correct, but it's reached by reasoning about the wrong file.
- **Mitigation**: Builder must re-audit `research/` against its actual contents. Either (a) confirm `hylla_research_engineering_proposal.md` is not a current-tree Hylla consumer (most likely; a markdown engineering proposal isn't code that calls Hylla), or (b) surface its rebuild-relevance for SPEC §8 dev judgment per `SKETCH.md §8.6`. The fix is one paragraph; the cost of leaving it is a load-bearing audit fact built on a hallucinated filename.

### CE3 — F6: "stdio MCP via streamable-HTTP transport" is internally incoherent

- **Severity**: MEDIUM.
- **Attack**: Deliverable line 19 says "the stdio MCP server invoked via `hylla mcp` — which today still rides on **streamable HTTP transport** per `internal/cli/mcp.go:25`". Deliverable line 186 (tillsyn entry's "Surface consumed → Current") repeats: "Hylla stdio MCP via streamable-HTTP transport at the protocol layer (today's transport per `internal/cli/mcp.go:25`)". Calling something a "stdio MCP server" while admitting its transport is HTTP is a contradiction in terms — either the protocol is stdio (line-delimited JSON over stdin/stdout) or it is streamable HTTP (HTTP POST + SSE response stream). They are the two mutually-exclusive MCP transport classes named in the spec.
- **Evidence**: `internal/cli/mcp.go:23-31` declares `mcpOptions` with field `Transport string // Transport selects the MCP transport (streamablehttp).` and `ListenAddr string // ListenAddr is the HTTP listen address for Streamable HTTP.` `runMCP` at line 78 ends with `return runtime.httpServer.Start(runtime.listenAddr)` — the only transport path in `runMCP` is HTTP. The current `hylla mcp` is **NOT** a stdio MCP server today; it is a streamable-HTTP MCP server. The rebuild's target is to make it stdio (per `SKETCH.md §1.2`).
- **Downstream effect on tillsyn entry accuracy**: deliverable lines 161-167 describe the current call shape as "Subagent calls `hylla.search`, `hylla.node.full`, `hylla.refs.find`, `hylla.graph.nav`, etc. via stdio MCP to a `hylla mcp` child process." If `hylla mcp` is HTTP-only today, then a Tillsyn-spawned subagent calling `hylla mcp` is either using HTTP (not stdio), or using a different binary path entirely (Path B system-installed plugin per `tillsyn/main/SPAWN_PIPELINE.md`). The deliverable does not disambiguate.
- **Mitigation**: Builder must (a) reconcile the "stdio MCP" framing with the actual streamable-HTTP-only current transport, (b) clarify which transport Tillsyn-dispatched subagents actually use today (likely HTTP if they invoke `hylla mcp` directly, or whatever the system-installed plugin uses if Path B), and (c) state the rebuild's stdio-target as a delta against current HTTP, not as a re-statement of current behavior.

### CE4 — F11: Drop 0 entry partial surfacing — strongest-signal claim drops two of five concerns

- **Severity**: MEDIUM.
- **Attack**: Deliverable lines 170-171 say the Drop 0 entry in `tillsyn/main/HYLLA_REFINEMENTS.md` catalogs "concrete current-call-shape friction (import-name keyword search misses, `field` vs `fields` schema asymmetry, semantic-query data-carrier flood)" — and that this is "the strongest signal in the whole sibling-repo audit of real-world Hylla call-shape pain." The actual Drop 0 entry catalogs **five distinct concerns**; the deliverable surfaces three.
- **Evidence**: `tillsyn/main/HYLLA_REFINEMENTS.md:15-46` (the full Drop 0 entry):
  - Surfaced by deliverable: (1) import-name queries miss; (2) `field` vs `fields` schema asymmetry; (3) semantic-query data-carrier flood. ✓
  - **NOT surfaced by deliverable**: (4) **Net-cost finding** — line 30: *"3 Hylla calls + 1 schema error vs. 1 Grep call. For library-name lookups, Hylla was strictly worse than Grep."* This is a quantitative result, not a sub-finding; it states that Hylla's design choice (semantic-tokenization-first indexing) has a known regime where it loses to literal-string `grep`. Materially affects rebuild scoping for SPEC §5 (capability axes — does Hylla need a literal-token index path?).
  - **NOT surfaced by deliverable**: (5) **Local-overlay dirty-mode refinement** — line 39: *"Hylla is always one drop behind (ingest lags push). A local-overlay mode that reads uncommitted / untracked files and merges them into search results would cut the 'Hylla is stale for my current diff' friction."* This is a temporal-staleness friction, structurally different from the three indexing-quality frictions the deliverable surfaces. Materially affects rebuild scoping for SPEC §3 (functional invariants — does the rebuild ship a dirty-overlay path?).
- **Why it matters**: the deliverable's framing — "the strongest signal in the whole sibling-repo audit" — promises completeness on a load-bearing input to SPEC §8 + §9. Dropping two of five concerns, one of them a quantitative "strictly worse than grep" net-cost result and the other a fundamentally different class of friction (temporal-staleness vs indexing-quality), means SPEC will be authored against a partial signal.
- **Mitigation**: Builder must extend the tillsyn entry's Drop-0-finding summary to surface all five concerns explicitly. Each maps to a different SPEC section (3 vs 5 vs 9), so dropping any one drops a different rebuild axis.

### CE5 — F7: Capability classification narrower than actual (overlap with CE1)

- **Severity**: MEDIUM (overlaps CE1; logged separately because the brief asked for a distinct capability-drift attack).
- **Attack**: TUI consumer's "Capability classification needed" (deliverable lines 87-91) reports Read + Mutation + Ingest. The actual mutation surface on `Service` (per CE1) is wider than the deliverable's "Mutation = `DeleteRepo`, `DeleteRepoBranch`" — it also includes `SetUpdatePolicy` (per-lineage update-policy persistence), `UpsertEnvEntry` (env-file write), `SaveTUISettings` (config.toml write). Capability classification is structurally **wider than reported**.
- **Evidence**: see CE1 evidence — `internal/cli/tui/service.go` lines 83 (`SetUpdatePolicy`), 96 (`UpsertEnvEntry`), 98 (`SaveTUISettings`).
- **Mitigation**: same as CE1 — extend the capability taxonomy. This entry exists separately because F7 attack vector explicitly asked for capability drift; CE1 logs the full evidence. Builder fixing CE1 fixes CE5.

## Refuted attacks (no successful counterexample)

- **F1** — `ro-vim`, `laslig`, `research` skip-list: `ro-vim/main/` is README+LICENSE only (REFUTED); `laslig/main/go.mod` line 1 declares `module github.com/evanmschultz/laslig` with no Hylla import — direction is Hylla→laslig as deliverable claims (REFUTED); `research/` is not a code repo (file misidentified — see CE2 — but the "not a Hylla consumer" verdict survives independently).
- **F2** — `stil-swift/main/`, `lykta/main/`, `stil-solid/main/` each verified by `/bin/ls -la` to contain only `.git` + `LICENSE` + `README.md`. Greenfield-skeleton claim REFUTED.
- **F3** — `tillsyn/main/go.mod` has zero `evanmschultz/hylla` dependency. `tillsyn/main/SPAWN_PIPELINE.md` describes Path A (per-spawn bundle plugin) + Path B (system-installed plugin) — both produce a bundle whose `.mcp.json` registers Hylla; the spawned `claude` (NOT Tillsyn itself) calls Hylla MCP. No direct Tillsyn→Hylla call shape exists today. INDIRECT framing is correct. REFUTED.
- **F4** — `ta/main/go.mod` (60 lines): no Hylla import. Imports `charm.land/bubbletea/v2`, `github.com/mark3labs/mcp-go`, `github.com/odvcencio/gotreesitter v0.15.1`, `github.com/yuin/goldmark`, etc., as deliverable line 205 claims. REFUTED.
- **F8** — `tillsyn/main/internal/templates/builtin/default-go.toml` lines 388-649 contain `[agent_bindings.<kind>]` blocks each with `tools = []` (lines 392, 421, 434, 469, 496, 523, 557, 591, 604, 618, 632, 646). `tools = []` placeholder claim REFUTED. (Minor caveat: deliverable cites "Drop 4c.6 / 4c.7 / 4c.8" — only `drop_4c_6/` exists on disk in `tillsyn/main/workflow/`; 4c.7 / 4c.8 are forward-looking. Not material to the consumer-contract claim.)
- **F9** — Counted `server.AddTool(` calls in `internal/cli/mcp_tools.go` `registerTools` (lines 20-212): 16 distinct tools (`hylla.graph.list`, `hylla.config.refresh`, `hylla.dql.query`, `hylla.artifact.overview`, `hylla.artifact.metadata`, `hylla.artifact.list`, `hylla.run.list`, `hylla.run.get`, `hylla.search`, `hylla.search.keyword`, `hylla.search.vector`, `hylla.refs.find`, `hylla.graph.nav`, `hylla.node.full`, `hylla.ingest`, `hylla.task.get`). Deliverable does not cite a tool count itself; the brief's "16 vs 15 sketch" framing is an outside discrepancy (SKETCH.md §3.5 says "current 15 tools"; actual is 16). The deliverable does not assert 15 or 16 — it enumerates response-shape names instead, which is descriptively correct. REFUTED for the deliverable; the SKETCH may need a separate one-line correction (logged here as a side observation, not a CE against this deliverable).
- **F10** — `hylla-cloud-auth` is referenced in deliverable lines 30-31 (stil-swift hosted mode) and 132-133 (Electron hosted mode) as the auth boundary — it is correctly modeled as a dependency, not a priority-chain consumer. No priority-chain consumer's target call shape requires modeling cloud-auth as a first-class consumer. REFUTED.
- **F12** — Banned-phrase scan of deliverable + `BUILDER_WORKLOG.md`: zero own-prose violations. Third-party version refs present (Charm v2, bubbletea/v2, lipgloss/v2, Astro 5) — all allow-listed per SKETCH §7.8(b). REFUTED.
- **F13** — All three FUTURE consumers (stil-swift, bubbletea TUI/lykta, solid/astro electron+web) have target-call-shape captured: stil-swift lines 27-32, lykta lines 99-103 + TUI lines 73-77, electron+web lines 129-140. REFUTED.

## Hylla Feedback

- **Query**: `hylla_search_keyword` for `"AddTool"` and `"registerTools"`, `artifact_ref="github.com/evanmschultz/hylla@main"`, `fields=["content"]`, `limit=50` / `limit=10`.
- **Missed because**: zero hits returned for both. `AddTool` is a literal API call name from `mark3labs/mcp-go` — the wiki rule "Skip Hylla entirely for: package / import names (Grep), ... qualified-ident spot-checks where the file is already known (Read)" applies here. I tried Hylla anyway because the path ergonomics for falling back to grep were limited (Bash grep was permission-denied for my session). Result: confirms the Hylla wiki guidance — qualified-ident scans of a known file path are best served by `Read` directly.
- **Worked via**: `Read` of `internal/cli/mcp_tools.go` with `offset` + `limit` to paginate around the 25k-token file size. Counted `server.AddTool(` occurrences manually from the read range (16 calls in the `registerTools` body lines 20-212).
- **Suggestion**: Hylla could expose a "calls-of-this-symbol within this file" mode — e.g. `hylla_refs_find` with `node_id` set to the exported `mcp.Server.AddTool` symbol scoped to a single file would return the 16 call sites directly without a 25k-token Read. This is adjacent to the existing `refs.find` surface but with file-path scoping. Lower priority because Read works; logged here for the drop-end aggregation.
- Other Hylla calls returned the expected zero / non-applicable for non-Go files (deliberately not queried for tillsyn / ta / stil-swift markdown + go.mod content per wiki rule).

## Droplet 2.3 — Round 2

## Verdict

`pass-with-mitigations`

Round 1's five counterexamples are all genuinely mitigated — each has been addressed with concrete code-level evidence. However Round 2's revisions surface **two new CONFIRMED counterexamples** (B3, B4) and **one partial CE on transport-state coverage** (C4) that require small, surgical edits before the deliverable is ready for SPEC §8 ingestion. Three of Round 1's mitigations carry an arguable taxonomy edge (A1) that is defensible-as-shipped but worth flagging.

The deliverable's load-bearing claims (42-method TUI surface, 5-axis capability taxonomy, HTTP-only current MCP transport, all 5 Drop 0 concerns surfaced, `research/` corrected to `hylla_research_engineering_proposal.md`) are factually correct. The two new CEs are localized prose / framing fixes, not structural redesigns.

## Part A — Round 1 mitigation adversarial review

### A1 — CE1 (42 methods, 5 axes): mitigation REAL, with two arguable classification edges

- **Method count**: mechanically verified 42 methods on `internal/cli/tui/service.go:14-99` (mechanical re-count from full read: `Config(16) + GraphList(18) + ListDgraphContainers(20) + StartDgraph(22) + DgraphDefaults(24) + DgraphGraphOptions(26) + MCPGraphOptions(28) + StartMCP(30) + StopMCP(32) + DismissMCP(34) + MCPInstances(36) + MCPChatCompletion(38) + InspectInstances(40) + StartInspect(42) + StartInspectBatch(44) + StopInspect(46) + DismissInspect(48) + ResolveSourceVersion(50) + ResolveSourceCommits(52) + ResolveRepoVersion(54) + ResolveRepoCommits(56) + ArtifactList(58) + ArtifactOverview(60) + NodeFull(62) + RefsFind(64) + GraphNav(66) + SearchGraph(68) + RepoDeleteOptions(70) + RepoDeletePreview(72) + DeleteRepoBranch(74) + DeleteRepo(76) + UpdateArtifactOptions(78) + StartUpdateArtifacts(80) + UpdateArtifacts(82) + SetUpdatePolicy(84) + LLMConfigReport(86) + SearchContext(88) + ChatCompletion(90) + EnvPath(92) + ReadEnvFile(94) + UpsertEnvEntry(96) + SaveTUISettings(98)` = **42 ✓**). Sub-class tallies also match: 23+4+8+3+4 = 42.
- **Arguable edge 1 — `SearchContext` classification**: deliverable line 115 + 146 classify `SearchContext(ctx, req SearchRequest) ([]SearchResult, error)` as **Chat-LLM**. Mechanically the call is a search query that returns search results (not LLM output) — its docstring (`service.go:87`) says "runs a keyword search for chat context." This is a Read-axis search call repurposed as chat plumbing; classifying it as Chat-LLM conflates "called from chat flow" with "outbound LLM call." The deliverable's Chat-LLM-class definition (line 118: *"outbound LLM call that consumes graph context and emits free-form text"*) does not fit `SearchContext` — that one consumes config + query and emits search results, never calling an LLM. **Defensible-as-shipped** because the deliverable's framing is "the chat surface includes its own context-gathering search distinct from `SearchGraph`" — but the line between "Chat-LLM" and "Read used for chat" is blurred. SPEC §5 will need to disambiguate: is the capability axis classified by *what the call does* or by *what flow uses the call*? If the former, `SearchContext` is Read; if the latter, the deliverable is correct.
- **Arguable edge 2 — `LLMConfigReport` classification**: classified as Chat-LLM (line 114 + 146). Mechanically it's a *read of resolved LLM config* (`service.go:85-86`: "returns the resolved LLM config report"). Returns a string describing config, not an LLM output. By the deliverable's own Chat-LLM-class definition, it does not fit. Better placement: Read-axis (configuration discovery) or its own "LLM-config-discovery" sub-class. Surface this to SPEC §5.
- **Verdict on CE1 mitigation**: REAL. The 42-method count and 5-axis taxonomy are factually anchored. Two arguable edges noted as Unknowns rather than blockers — they are SPEC §5 boundary calls, not deliverable defects.

### A2 — CE2 (`research/` corrected): mitigation REAL

- Deliverable line 291 correctly identifies the actual file as `hylla_research_engineering_proposal.md` (42 KB, dated 2026-01-23). Verified by `Read` of the file's first 120 lines: abstract opens with *"We propose **Hylla**, a *living* multi-domain knowledge graph..."* (line 11) and §1 covers Hylla's motivation + goals.
- **Adversarial probe — could the proposal itself constitute a consumer-style relationship?** The proposal is a *design document for Hylla* — it does not import Hylla, run Hylla, or call any Hylla surface. It does not contain a `go.mod` or any executable artifact. Per the deliverable's own Surface vocabulary (line 19: CLI binary / MCP / TUI), there is no mechanism by which a markdown design document is a current-tree consumer. Verdict survives.
- **Adversarial probe — does the proposal carry rebuild-relevant content the deliverable should highlight beyond §8.6 dev judgment?** Line 291's mitigation flags it for SPEC §1 dev review and notes that "rebuild-relevance for SPEC §8 dev judgment" is the routing. The proposal's abstract names: hierarchical summarization, directed asymmetric weights, concept hubs, continuous edge-weight adaptation, LLM-as-escalation. These are the same concept families that GDD_IDEA.md and the rebuild SKETCH already track. Routing to dev judgment is the correct disposition.
- **Verdict on CE2 mitigation**: REAL.

### A3 — CE3 (HTTP-only transport): mitigation REAL — over-correction probe NEGATIVE

- Read `internal/cli/mcp.go` end-to-end (480 lines). Confirmed:
  - `mcpOptions.Transport string` field comment says *"Transport selects the MCP transport (streamablehttp)"* (line 25).
  - `parseMCPArgs` defaults `defaultTransport = "streamablehttp"` (line 88) and the `-transport` flag help-text says *"MCP transport (streamablehttp)"* (line 90).
  - `runMCP` body (line 78) ends with `return runtime.httpServer.Start(runtime.listenAddr)` — **no stdio code path exists in `runMCP`**.
  - `(s *mcpServer).serve` (line 150) builds via `s.streamableHTTPServer(options)` and starts an HTTP server.
  - `streamableHTTPServer` (line 161) explicitly rejects any non-`streamablehttp` transport: *"if transport != \"\" && transport != \"streamablehttp\" { return ... fmt.Errorf(\"unknown MCP transport %q\", options.Transport) }"* (line 166-168).
- **Over-correction probe**: the deliverable's claim "HTTP-only currently" is precise: there is literally no stdio code path in `internal/cli/mcp.go`. The deliverable does not claim "stdio is impossible to add" or otherwise over-state — line 19 + 247 explicitly note stdio is a DROP_1 Drop 2 deliverable (forward-looking) and rebuild target is stdio-only. **No over-correction.**
- **Verdict on CE3 mitigation**: REAL.

### A4 — CE4 (5/5 Drop 0 concerns): mitigation REAL

- Read `tillsyn/main/HYLLA_REFINEMENTS.md:1-46`. The Drop 0 entry catalogs five concerns (lines 27-39); deliverable line 226-231 surfaces all five with verbatim quotes for the load-bearing two (concerns 4 + 5):
  1. Import-name queries miss → deliverable 227 ✓
  2. `field` vs `fields` schema asymmetry → deliverable 228 ✓
  3. Semantic-query data-carrier flood → deliverable 229 ✓
  4. Net-cost finding (verbatim quote: *"3 Hylla calls + 1 schema error vs. 1 Grep call. For library-name lookups, Hylla was strictly worse than Grep."*) → deliverable 230 ✓
  5. Local-overlay dirty-mode refinement (verbatim quote: *"Hylla is always one drop behind (ingest lags push)..."*) → deliverable 231 ✓
- Each is mapped to a SPEC section (§5 / §3 / §5 / §5 / §3+§5.5). **Adversarial probe — is any sub-concern within the five further sub-divisible into a missed axis?** Concern 5's "shadow graph already models uncommitted work as a separate graph — but the Drop 0 ask is for *zero-config* dirty-overlay against `main`" tension is surfaced explicitly in deliverable 231 ("two patterns may converge or stay distinct; SPEC must decide"). No additional sub-concern detected.
- **Verdict on CE4 mitigation**: REAL.

### A5 — CE5 (auto-resolved by CE1): mitigation REAL

- CE1's 5-axis taxonomy genuinely fixes CE5's underlying narrowness. The deliverable does NOT just rename the same narrow surface — it adds two structurally new axes (Config-Mutation @ 3 methods + Chat-LLM @ 4 methods) that were absent from Round 1's 3-class Read/Mutation/Ingest taxonomy. Each new axis is justified with a "why this is a distinct capability axis" paragraph (lines 110, 118) anchored in different durable state, blast radius, and scope-binding semantics.
- **Adversarial probe — could the same content be expressed as two sub-axes within "Mutation" rather than two new axes?** Possible — Config-Mutation IS a kind of mutation. But the deliverable's per-axis scope-binding analysis (line 138) shows the three axes (Artifact-Mutation per-graph; Config-Mutation per-user; Chat-LLM per-provider) bind to genuinely different scopes. Treating them as one-class would lose the scope distinction SPEC §5 needs. The 5-axis cut is structurally cleaner.
- **Verdict on CE5 mitigation**: REAL.

## Part B — New failure modes

### B1 — Function-typed callback claim: REFUTED-AS-STATED, but partial alternative missed

- **Claim**: deliverable line 148 says *"`Stream func(string)`, `Progress func(MCPChatProgress)`... these are not serializable, which is itself a reason the chat axis cannot trivially port to MCP without redesign."*
- **Verified field shapes**: `service.go:177` `Stream func(string)`, `service.go:179` `Progress func(MCPChatProgress)`, `service.go:904` `ChatRequest.Stream func(string)`. Function-typed fields confirmed.
- **The "cannot trivially port to MCP" framing is fair** — Go function-typed fields are not JSON-serializable, period.
- **But missed alternative**: the deliverable presents only "redesign required" as the path forward. MCP has a built-in alternative: tool calls support a `progressToken` parameter (per MCP spec, `notifications/progress` notifications correlate with the originating tool call's `progressToken`). A streaming chat tool could take a tool-call-issued `progressToken` and emit `notifications/progress` events with text-delta payloads — replacing `Stream func(string)` without function-callback fields, without consumer redesign beyond reading progress notifications. The deliverable's framing should mention this option even if SPEC §5 ultimately rejects it.
- **B1 verdict**: PARTIAL CE. Surface progress-notifications path as an option in deliverable's chat-port discussion (one-sentence add).

### B2 — Capability-axis orthogonality claim: REFUTED

- Deliverable distinguishes its 5 capability axes (TUI consumer's Read/Artifact-Mutation/Ingest-Lifecycle/Config-Mutation/Chat-LLM) from `GDD_IDEA.md §3.1`'s dynamic-config 5-axis tuple (transport / tool list / scope binding / capability tier / shadow graph).
- Scanned deliverable for "the 5 axes" without specifying which 5. Found:
  - Line 9: "Five priority-chain consumers" — different referent (consumers, not axes).
  - Line 120: "**42 methods**, classified across 5 axes" — clearly TUI-axes (Read 23 + Artifact-Mutation 4 + ...).
  - Line 128: "5-axis capability classification" — explicitly ties to "validates the existing 5-axis dynamic-config tuple from `GDD_IDEA.md §3.1` and adds two new orthogonal capability classes". Distinction maintained.
  - Line 247: "5-axis capability tuple per `GDD_IDEA.md §3.1`" — explicitly cites the GDD axes.
- No conflation found. **REFUTED.**

### B3 — Tillsyn `.mcp.json` claim: CONFIRMED COUNTEREXAMPLE

- **Claim under attack**: deliverable line 214: *"Tillsyn's Hylla integration is the per-spawn `<bundle>/plugin/.mcp.json` + `<bundle>/plugin/settings.json` Tillsyn writes when the dev's `agents.toml` declares Hylla MCP server access."*
- **Verified by direct code read of `tillsyn/main/internal/app/dispatcher/cli_claude/render/render.go`**:
  - Lines 217-219: explicit code comment *"Hylla awareness is deliberately omitted per F.7.10: Hylla is dev-local, not part of Tillsyn's shipped cascade. Adopters who want Hylla refs in their prompt body do so via SystemPromptTemplatePath (F.7.2)."* This is a load-bearing design decision in the Tillsyn render.
  - Lines 366-407 (`mcpConfig` struct + `renderMCPConfig` func): the per-spawn `.mcp.json` writes a single fixed entry — `"tillsyn"` mapped to `command: "till"`, `args: ["serve-mcp"]`. No Hylla entry. No conditional path that adds a Hylla entry. No `agents.toml` consumer. Hardcoded Tillsyn-self-registration.
  - `tillsyn/main/.claude/` directory contains exactly one file: `settings.local.json` — verified by `ls`. No `.mcp.json` registering Hylla in tillsyn's tree at all.
  - `tillsyn/main/.tillsyn/` contains `config.toml`, `livewait.secret`, `template.toml`, `tillsyn.db*`, `logs/` — no `.mcp.json`.
  - `agents.toml` does not exist anywhere in `tillsyn/main/` (the builtin templates at `internal/templates/builtin/default-go.toml` + `default-generic.toml` carry `tools = []` placeholders for every binding — no Hylla-registration plumbing).
- **What the deliverable's claim implies vs reality**: the deliverable presents `agents.toml`-driven Hylla-`.mcp.json` registration as **current** Tillsyn behavior ("Tillsyn writes when..."). The current Tillsyn render code **deliberately excludes** Hylla per F.7.10 and **does not consume `agents.toml`**. The plumbing the deliverable describes does not exist on the current tree.
- **The deliverable IS internally inconsistent on this**: line 246 correctly states *"the user-scope `~/.claude/plugins/` Path B installation is the typical install path; `tillsyn/main/` itself contains no `.mcp.json` registering Hylla"* — i.e. the deliverable knows the truth at line 246 but contradicts it at line 214.
- **Mitigation**: rewrite line 214 to acknowledge that Tillsyn's per-spawn `.mcp.json` registers ONLY Tillsyn-MCP (`till serve-mcp`) and that Hylla MCP is registered exclusively at user-scope Path B today. The forward-looking `agents.toml`-driven Hylla-`.mcp.json` shape can be discussed as **target call shape** (the rebuild's DROP_1 §5 dynamic-config receiver + Tillsyn's Drop 4c.6/4c.7/4c.8 dispatcher work), but should not be presented as **current call shape**.
- **B3 verdict**: CONFIRMED. Severity HIGH for the tillsyn entry's accuracy on Tillsyn's CURRENT integration mechanism.

### B4 — Open SPEC question framing: CONFIRMED COUNTEREXAMPLE (third option missed)

- **Claim under attack**: deliverable lines 110 + 118 + 145 frame the SPEC §5 open question as binary — *"add a fourth capability tier (or sub-axis on `scoped-edit`)"* OR *"stays graph-only and forces consumers to wire chat outside Hylla"*.
- **Missed third option**: a **constrained MCP variant** that exposes Chat-LLM and Config-Mutation tools but strips function-callback fields from the wire schema, replacing them with MCP-native `progressToken`-correlated `notifications/progress` events. This is structurally a *third* capability tier — more constrained than `scoped-edit` (no function-callback fields, mandatory progress-token pattern, mandatory schema-rewriting per `GDD_IDEA.md §3.1` axis 5) but more permissive than "exclude entirely". It exposes the same surface to MCP-spec-compliant consumers without forcing a Hylla-specific function-callback wire shape.
- This is not an exotic invention — `GDD_IDEA.md §3.1` axis 5 is *exactly* the schema-rewriting axis (field-stripping + per-call validation). The deliverable already cites this axis in the dynamic-config 5-tuple (line 247). Its applicability to the Chat-LLM port is the missed link.
- **Why it matters**: SPEC §5 cannot make a 2-option call when a 3rd structurally-coherent option exists in the same primitives the rebuild already commits to. Forcing the choice into a binary would prematurely close out the schema-rewriting path.
- **Mitigation**: deliverable's open-question framing should list three options: (a) capability-tier extension, (b) MCP-exposure exclusion (chat stays in-process), (c) schema-rewriting variant per `GDD_IDEA.md §3.1` axis 5. Option (c) inherits the same plumbing the rebuild already commits to in the dynamic-config tuple — minimal additional design surface.
- **B4 verdict**: CONFIRMED. Severity MEDIUM — open question is correctly surfaced but the option set is incomplete.

### B5 — Successor-framing leak: REFUTED

- Visual scan of full deliverable for own-prose banned phrases (`v2`, `version 2`, `next-gen`, `Hylla 2`, `second iteration`, `successor`, `Mark II`, `revision 2`).
- Hits: line 5 (lists banned phrases as the TERMS to avoid; meta-quote, allow-listed by SKETCH §7.8(b)). Third-party version refs: `Charm v2` (line 136, 152, 156), `bubbletea/v2` (line 136), `lipgloss/v2` (line 136), `Astro 5` (line 180) — all third-party, allow-listed. `mcp-go` and `gotreesitter v0.15.1` at line 265 are package version refs, not Hylla-successor framing.
- No own-prose banned phrase. **REFUTED.**

### B6 — Round 1 stale "~30 methods" claim: REFUTED

- Visual scan of deliverable for any residual `~30 methods`, `30 methods`, or `approximately 30` referring to the TUI Service surface.
- No matches. Deliverable consistently uses **42 methods** at lines 58, 120, 124, 126, 302. Sub-class counts (23 + 4 + 8 + 3 + 4) appear at lines 85, 103, 142-146, 302. **REFUTED — no stale-claim leak.**

## Part C — Untouched attack axes

### C1 — Per-consumer scope-binding accuracy: NOT-BLOCKING (deliverable explicit on N/A)

- Stil-swift (line 40): *"Neither is implemented in committed Swift code today — both are SPEC §8 / §9 concerns for the rebuild."* Honest disclosure.
- Tillsyn (line 248): *"per-spawn. Each subagent spawn carries its own capability tuple."* Validated against `tillsyn/main/internal/templates/builtin/default-go.toml:430-441` — the `[agent_bindings.<kind>]` blocks ARE per-kind, which corresponds to per-spawn since Tillsyn dispatches one spawn per `(project, kind)`. Description is accurate.
- TUI (line 138): three-class scope analysis (per-graph for read/mutation/ingest; per-user for config-mutation; per-provider+per-instance for chat-LLM). Each citation maps to a real `Service` method's parameter shape. No mismatch found.
- **No load-bearing CE.**

### C2 — `hylla-cloud-auth` boundary depth: PARTIAL UNKNOWN (cannot fully verify endpoint shapes)

- Deliverable cites `hylla-cloud-auth.md` line 41 (*"`POST /v1/auth/validate` on every API call"*) and line 86 (*"`Rate Limiting`"*) plus three endpoints `POST /v1/auth/validate` + `POST /v1/usage/record` + `GET /v1/account/usage` (lines 187, 194).
- Did not read `hylla-planning/hylla-cloud-auth.md` directly in this round — Round 1 already noted it as auth-boundary, not priority-chain consumer (correctly). The endpoint shape claim is not in the priority-chain critical path; if `hylla-cloud-auth.md` lists different endpoints, only the Electron + stil-swift hosted-mode entries need a one-line tightening.
- **Logged as Unknown** for SPEC §8 dev review; not blocking.

### C3 — lykta as Charm v2 styling adapter, no Hylla code yet: SURVIVES

- Deliverable line 152: *"`lykta/main/` is a greenfield skeleton — README + LICENSE only, no Go code, no `go.mod`. **Lykta itself never calls Hylla**"*.
- The "what surface lykta consumes from Hylla" answer is "lykta consumes Hylla **transitively** through the future Hylla TUI; lykta itself never calls Hylla" (line 154-158). This is consistent with `lykta-project.md`'s own framing as a token+binding+component adapter.
- **Adversarial probe**: could lykta's component contracts implicitly require Hylla data shapes that themselves constitute a consumer relationship? Lykta exports `lykta/pane`, `lykta/list`, `lykta/input`, `lykta/feedback`, `lykta/behavior` — these are bubbletea/lipgloss component shapes (rendering primitives), not Hylla-data-shape contracts. The component contracts are Charm v2 component contracts; Hylla data flows through them as opaque content. **Survives scrutiny.**

### C4 — MCP transport state distinction (current / DROP_1-target / rebuild-target): PARTIAL CE

- **Three states exist**:
  - **Current** (today, no Drop 1 yet): HTTP-only. Verified by `internal/cli/mcp.go` end-to-end + DROP_1 SKETCH §1 line 79 ("Spawn Hylla as a stdio MCP **alongside** the existing HTTP MCP").
  - **DROP_1 interim target** (DROP_1 lands stdio alongside HTTP): both HTTP AND stdio coexist. DROP_1's stated goal (SKETCH §1) is to ADD stdio without removing HTTP — same binary, same handlers, different transport.
  - **Rebuild target** (per `GDD_IDEA.md §2.3` and `SKETCH.md §1.2`): stdio-only.
- **Deliverable coverage**:
  - Line 19: notes stdio is a DROP_1 deliverable + rebuild is stdio-only. Names current as HTTP-only.
  - Line 246-247: current = HTTP; target = stdio-only.
  - **Misses interim**: the deliverable does not surface that DROP_1's first wave produces an interim HTTP+stdio coexistence state. After DROP_1 lands but before the rebuild lands, Tillsyn-dispatched subagents could be calling either HTTP or stdio Hylla-MCP depending on dev configuration.
- **Why it matters**: a SPEC §8 reading of the deliverable that tries to commit to "consumer X uses stdio Hylla-MCP" needs to know whether that's true today (no), after DROP_1 (yes, alongside HTTP), or after the rebuild (yes, stdio-only). Conflating "DROP_1 interim" with "rebuild target" loses the timeline.
- **Mitigation**: one paragraph in the surface-vocabulary section (line 19 area) distinguishing all three states. Alternatively, a footnote on each "stdio-only" mention naming the rebuild as the source of the invariant.
- **C4 verdict**: PARTIAL CE. Severity LOW — load-bearing for SPEC §3 (functional invariants) timeline reasoning, not for any single consumer's call shape.

## Hylla Feedback (Round 2)

- **Query**: `hylla_search_keyword` for `"mcp.json"`, `".mcp.json"`, `"hylla"`, `"agents.toml tools_allow"` against `artifact_ref="github.com/evanmschultz/tillsyn@main"`, `fields=["content"]` / `["content","summary"]`, `limit=15-20`.
- **Missed because**: enrichment-still-running gate ("enrichment still running for github.com/evanmschultz/tillsyn@main") on hybrid + several keyword retries. The two completed keyword calls returned 0 results. `mcp.json` is a literal filename / config-key string not part of Hylla's qualified-ident token surface (this is the same Drop 0 finding axis — literal-string keyword queries miss). For tillsyn's keyword search, this is doubly hard: (a) the literal-string axis Hylla weakens on, AND (b) enrichment in-flight means index isn't query-stable.
- **Worked via**: `Read` of `tillsyn/main/internal/app/dispatcher/cli_claude/render/render.go` lines 1-407 (full-file read), `tillsyn/main/SPAWN_PIPELINE.md` lines 1-200, `tillsyn/main/.claude/` and `tillsyn/main/.tillsyn/` directory listings via `Bash ls`. The `.mcp.json` write site at render.go:391-407 was found by reading the documented file structure (line 51 of SPAWN_PIPELINE.md flagged `.mcp.json` as Tillsyn-MCP self-registration; render.go line 366 confirmed via the `mcpConfig` struct).
- **Suggestion**: when an artifact's enrichment is in-flight, Hylla currently returns a hard-error gate ("enrichment still running"). Two improvements: (a) a fall-through mode that serves the prior-snapshot keyword index while enrichment runs (if a snapshot exists at all), so Hylla degrades gracefully rather than blocking entirely on indexing; (b) explicit signalling of which snapshot is being served when one IS served (the response shape already carries `snapshot: 5` — making it the leading line of the error message would let consumers know whether the prior-snapshot fallback is even possible). Lower priority because the workaround (Read fallback) works fine for known file paths.
- For Hylla self-search (`github.com/evanmschultz/hylla@main`): two keyword searches ran cleanly (`MCPChatRequest` returned the expected struct + interface; `ChatRequest Stream Progress` returned 10 hits including the right structs at ranks 3 + 7 plus `Client.SummarizeStream` at rank 8). No miss against Hylla itself this round; the two queries on Hylla's own artifact returned the expected structural-anchor blocks.
- One ergonomic gripe: the keyword response shape duplicates each result inside both `results: [...]` (top-level) AND `response.results: [...]` (nested). Whichever one is canonical, the other should be dropped — current shape doubles token count for no information gain. Lower priority; logged for drop-end aggregation.

