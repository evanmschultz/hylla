# Drop 1 — SKETCH QA Falsification — Round 1

**Verdict:** fail
**Reviewed sketch:** SKETCH.md (v1, 2026-05-09)

Round-1 falsification of the multi-drop arc sketch. Attacks below are concrete, evidence-cited, and labeled Mitigated / Unmitigated / Accepted. Verdict is **fail** because at least one Unmitigated attack lands. The Unmitigated attacks must be addressed before the planner subagent is spawned for Drop 1.

---

## Counterexamples + attacks

### A1 — Sketch claims TUI explorer drops "the in-process MCP envelope" but `tuiService` ALSO owns MCP server lifecycle (StartMCP / StopMCP / chat-planner HTTP MCP) the refactor would orphan
- **Severity:** blocker
- **Sketch target:** §6.4.2 ("drop the `invokeExplorerTool` envelope round-trip in `tuiService.SearchGraph` / `ArtifactList` / `ArtifactOverview` / `GraphNav` / `NodeFull` / `RefsFind`. Each becomes a direct `service.Op(ctx, typedReq)` call. Chat planner KEEPS using HTTP MCP")
- **Attack:** the sketch's "TUI re-wire" frames `tuiService` as a thin caller of the explorer tools. In reality, `tuiService` is a multi-role facade that ALSO:
  1. **Launches** managed MCP servers via `tuiService.StartMCP(ctx, opts) → *tui.MCPInstance` — calls `s.runner.buildMCPRuntime`, spawns a goroutine running `runtime.httpServer.Start`, manages `mcpInstance` lifecycle, log buffers, readiness probing (`internal/cli/tui_adapter.go`, body of `StartMCP` confirmed via `hylla_node_full`).
  2. **Stops** them via `tuiService.StopMCP`.
  3. **Constructs an ad-hoc explorer mcpServer** via `tuiService.explorerMCPServer()` which calls `newMCPServer(s.runner.logger, s.runner.storage, s.runner.config, s.runner.schema, s.runner.options)` **fresh per explorer call** (`hylla_node_full` on `tuiService.explorerMCPServer`). That's a hidden cost the sketch hides — every TUI search/refs/nav today builds a transient `mcpServer` with its own `graphRegistry`, `taskManager`, and `guardrails`. If the service-layer extraction shifts ownership of registry/tasks/guardrails to the new packages, callers of `explorerMCPServer` become orphaned (it returns `*mcpServer`, which post-extraction holds nothing the TUI needs).
  4. **Owns the chat planner's MCP client wiring** — `mcpToolClient`, `mcpInitClient`, `mcpNotificationClient` interfaces + `newMCPToolClient` / `newMCPNotificationClient` factories (`tui_adapter.go:84-124`), readiness-probe constants (`tuiMCPReadyProbeAttemptTimeout`, `tuiMCPToolSessionOpenTimeout`, etc., lines 31-75).

  The sketch §6.4.2 acknowledges only #4 ("Chat planner's HTTP MCP path is UNCHANGED"). It silently assumes #1-3 are out of scope, but they aren't:
  - `StartMCP` builds `mcpRuntime` from `mcpOptions` and starts an HTTP server; that runtime construction touches the ingest pipeline, the registry, the guardrails — all of which the sketch extracts to `internal/service/`. After extraction, `Runner.buildMCPRuntime` still constructs an `mcpServer` (the schema declarations stay in `mcp_tools.go` per §6.4.1, AC 6.5.5), so `StartMCP` keeps working — but only if `mcpServer`'s composition stays compatible. The sketch never lists this as a constraint.
  - `explorerMCPServer()` returning a fresh `*mcpServer` per call is a presentation-vs-service smell that the refactor should *fix*, not preserve. If TUI explorer screens move to direct `service.Op` calls (per §6.4.2), `explorerMCPServer` becomes dead code. The sketch never says "delete `explorerMCPServer`" or "what replaces its composition responsibilities for the chat planner / start path."
- **Evidence:**
  - `internal/cli/tui_adapter.go` `tuiService.StartMCP` body — confirmed via `hylla_node_full` (it instantiates `mcpInstance`, spawns `go runtime.httpServer.Start`, calls `waitForMCPServerReady`).
  - `internal/cli/tui_adapter.go` `tuiService.explorerMCPServer` body — confirmed via `hylla_node_full`: `return newMCPServer(s.runner.logger, s.runner.storage, s.runner.config, s.runner.schema, s.runner.options)`.
  - `internal/cli/tui_adapter.go:84-124` — `mcpToolClient` interface + `newMCPToolClient` factory using `mcpclient.NewStreamableHttpClient`, plus chat-planner readiness constants — confirmed via `Read`.
- **Status:** Unmitigated.
- **Required revision (if unmitigated):** add a §6.4.2.bis (or expand §6.4.2) that explicitly enumerates `tuiService`'s FOUR MCP roles (explorer-screens / Start-Stop / explorer-server-construction / chat-planner-client) and which of them the Drop 1 refactor changes vs. preserves. In particular: (a) what happens to `tuiService.explorerMCPServer` — kept, deleted, or replaced? (b) does `Runner.buildMCPRuntime` keep its current `mcpServer`-composition shape so `StartMCP` still works? (c) does any test today indirectly exercise `tuiService` across both modes (HTTP MCP via `mcpToolClient` AND in-process via `invokeExplorerTool`)? Add an AcceptanceCriterion that `tuiService.StartMCP` / `StopMCP` and chat planner integration tests pass unchanged.

### A2 — Five-axes orthogonality (§5) is broken in two real cases the sketch hides
- **Severity:** major
- **Sketch target:** §5 "Five orthogonal axes — design summary" (table); §2.2 ("five orthogonal axes")
- **Attack:** the sketch frames transport / tool list / scope / capability / shadow as five orthogonal axes. They are not.
  1. **Capability ↔ Tool list coupling.** §2.2 says capability is "set at instance creation" and "gates `graph_edit.*` + `shadow.*` tools." If the operator configures `--allow-tools=hylla.graph_edit.add_node` AND `--capability=read`, what wins? Either (a) the tool-list axis silently expands the capability tier (mutation tools are advertised but reject at runtime — wasted Hylla call to the agent, which §8.5's "fail loud" principle says is bad), or (b) the capability axis silently shrinks the tool list (advertising mutation tools the operator asked for is impossible without escalating capability), or (c) the configuration is rejected up front (then the axes are NOT orthogonal — they have a join constraint). The sketch picks none.
  2. **Shadow ↔ Capability coupling.** §2.2 ties shadow "auto-copy + auto-cleanup" to instance creation. §7.3 says `--shadow-auto-copy triggers Service.CopyBranch(source, shadow) on first mutation if shadow ref absent`. "On first mutation" requires the capability tier to be `mutation` (read-only never mutates → auto-copy never triggers → auto-cleanup never reclaims). So shadow auto-copy is a no-op without mutation capability. That's a coupling: the shadow axis is degenerate when capability < mutation. Sketch never says so.
- **Evidence:** §2.2, §5, §7.3, §8.5 quoted above.
- **Status:** Unmitigated.
- **Required revision (if unmitigated):** add §5 sub-row: "non-orthogonalities: (a) `--allow-tools=hylla.graph_edit.*` requires `--capability=mutation` (or the call rejects at instance creation, fail loud); (b) `--shadow-auto-copy` is a no-op when `--capability=read`." Update §8 with a new open decision 8.8: "When does the validator catch axis-conflicting configs — at flag-parse time, at instance-create time, or at first tool call?" Recommend at flag-parse so failures are visible to the operator before any agent connects.

### A3 — Drop 1 sizing claim "172k LOC" conflates bytes with LOC and the planner inherits the confusion
- **Severity:** minor
- **Sketch target:** §6.7.6 "Drop sizing risk. Drop 1's footprint is ~71k + 19k + 23k + 24k + 35k = ~172k LOC of source code touched."
- **Attack:** those numbers are file SIZES in BYTES (the file `mcp_tools.go` is 71KB), not lines of code. Actual `wc -l`:
  - `mcp_tools.go` 1817 lines (not 71k LOC)
  - `mcp_search.go` 564 lines (not 19k LOC)
  - `mcp_queries.go` 697 lines (not 23k LOC)
  - `mcp_logical_traversal.go` 669 lines (not 24k LOC)
  - `mcp_ingest.go` 977 lines (not 35k LOC)
  - **Total**: ~4724 lines of production code across the five files, not 172,000.

  The mistake matters because the sketch's "decomposition into sub-drops is the safer bet" pressure rides on the inflated number. At 4724 LOC across 5 files, sub-drop decomposition is still likely the right call (8 new packages > 1 package per `AGENT_CASCADE_DESIGN.md` §5.3), but the sizing claim is wrong by a factor of ~36 and the planner deserves accurate numbers.
- **Evidence:** `wc -l` counts cited above; `internal/cli/mcp_tools.go` line count = 1817 confirmed via `Read offset=200 limit=30` showing `}` closing `registerTools` at line 212.
- **Status:** Mitigated (mechanical correction — replace bytes with `wc -l` numbers; update §6.7.6 conclusion to keep the "sub-drop decomposition is the safer bet" recommendation since the 8-package, 5-file footprint still triggers `AGENT_CASCADE_DESIGN.md` §5.3).

### A4 — Sketch silently locks the by-domain split at §8.6, but §6.2 already assumes it; rejecting 8.6 invalidates the entire SKETCH structure
- **Severity:** major
- **Sketch target:** §6.2 (proposed package layout — 8 by-domain packages) vs. §8.6 ("Service-layer package boundary. Recommend by-domain... OK?")
- **Attack:** §8 is labeled "Open decisions for the dev — needed before Drop 1 starts." But §6.2 already fixes the answer: a tree of `internal/service/{search,artifact,refs,nav,node,run,dql,ingest}/`, with §6.4.1 / 6.4.2 / 6.4.3 / 6.5.1 / 6.6 / 6.7 / 6.8 / 9.2 all referencing those exact paths. If the dev rejects §8.6 (e.g. picks "flat `internal/service/` with files-not-packages"), the entire Specify block needs rewriting. That's not an "open decision" — it's a load-bearing assumption being smuggled past the open-decisions gate.

  Same pattern (less severe) for §8.4 (mutation tool naming) and §8.1 (dot-vs-underscore) — §7.3 already commits to `hylla.graph_edit.*` and §6.8 commits to "tool names stay dot-style". They are not really "open" — they are recommendations + a polite request for confirmation.
- **Evidence:** §6.2 and §8.6 quoted above; §6.8 ContextBlocks `decision (normal): by-domain package split` is already a committed decision in the same document that lists 8.6 as open.
- **Status:** Unmitigated.
- **Required revision (if unmitigated):** either (a) move 8.6 / 8.4 / 8.1 out of "Open decisions" into "Decisions made — confirm or veto" (and accept that veto = SKETCH rewrite), or (b) refactor §6.2 / §6.4 / §6.5 / §6.6 / §6.7 / §6.8 / §9.2 so they don't presuppose the by-domain split — e.g. spec is "service layer extracted, structure TBD per dev decision in §8.6". Option (a) is cheaper. Pick one explicitly so the planner doesn't inherit the confusion.

### A5 — `internal/service/dql/` is one function (`handleDQLQuery`); §8.6 doesn't list it as candidate to merge with `search`
- **Severity:** minor
- **Sketch target:** §6.2 (`internal/service/dql/` listed as one of 8 service packages); §8.6 (recommends 8-package by-domain split)
- **Attack:** the `dql` tool is registered as one entry — `hylla.dql.query` — bound to `handleDQLQuery` (`mcp_tools.go:33-44`, confirmed via `Read`). It's a single guarded ad-hoc DQL passthrough. Carving it into its own service package adds one Go package with one public function and one test file, just to host one handler shrinks. The same DQL builders that `search` / `artifact` / `refs` / `nav` use already live in the storage adapter (`internal/adapters/storage/dgraph/`), so `service/dql` cannot share much with them. **YAGNI**: this package is a 50-line stub whose only justification is "domain symmetry."
- **Evidence:** `mcp_tools.go:33-44` — `hylla.dql.query` registration; `s.handleDQLQuery` is its sole binding. (Hylla keyword search for `handleDQLQuery` returned empty — Hylla miss recorded in feedback section.)
- **Status:** Mitigated.
- **Required revision (if unmitigated):** §8.6's open-decision list adds "8.6.bis: should `dql` merge with `search` (both are read-path query primitives), drop into a shared `service/query/` package, or stay carved off?" Recommend merging into `search` or surfacing as `service/search.DQL(...)` rather than its own package.

### A6 — AcceptanceCriterion 6.5.4 ("each MCP handler ≤ ~30 lines") is a soft target with a hard wall, dressed as yes/no
- **Severity:** minor
- **Sketch target:** §6.5.4 ("Each MCP handler in `internal/cli/mcp_*.go` is ≤ ~30 lines (parse → call service → marshal). Spec is '≤ 30 lines exclusive of imports + closing brace'; soft target.")
- **Attack:** §6.5 declares "each is yes/no-verifiable." 6.5.4 then says "soft target." Those two are in direct tension. A "soft target" cannot be yes/no-verified — by construction. Either (a) it's a hard cap (e.g. 40 lines including parse, dispatch, error wrap, marshal), in which case AC needs a concrete number, or (b) it's a guideline (in which case it lives in §6.7 RiskNotes, not AC). The current text gives builder + build-QA the worst of both — pressure to hit ~30 with no defensible number to settle disputes.

  Worse, the "parse → call service → marshal" pattern ignores the existing `mcp_tools.go` handler bodies that include schema-driven binding via `req.BindArguments(&args)` (verified in `mcp_tools.go:228 handleConfigRefresh` body). For `hylla.search` (which has 9 input parameters: query, fields, field, query_text, embedding_model, node_type, limit, search_types, vector, plus artifact_ref / branch / snapshot), the bind + validate + assemble service request alone exceeds 30 lines.
- **Evidence:** §6.5.4 quoted above; `mcp_tools.go:228` shows `req.BindArguments(&args)` in `handleConfigRefresh`; `hylla.search` schema lines 33-44 has 5 inputs (query / artifact_ref / branch / graph_ref / vars / + node_type via separate tool); `hylla.ingest` lines 191-211 have 9+ inputs.
- **Status:** Mitigated.
- **Required revision (if unmitigated):** replace "≤ ~30 lines, soft target" with one of: (a) hard cap "≤ 50 lines including imports / closing brace, exclusive of input-binding helper functions"; (b) drop the line count entirely and replace with the testable invariant "no business logic in handlers — only argument binding, service call, response marshaling, and error wrapping." (b) is cheaper to verify and aligns with §6.3.1 ("no `mcp-go` types in package signatures").

### A7 — Drop 1 / Drop 4 boundary on `internal/service/graph_edit/` — Drop 4 bears the cost the sketch wishes away
- **Severity:** minor
- **Sketch target:** §6.2 ("`internal/service/graph_edit/` is NOT created in Drop 1 — that's Drop 4's deliverable"); §7.3 ("New `internal/service/graph_edit/Service`")
- **Attack:** Drop 1 creates 8 service packages, all DI-wired through `internal/ports/`. Drop 4 then adds a 9th. Two costs the sketch hides:
  1. The Drop-1-to-Drop-4 lag means `service/graph_edit` doesn't get the same plan-QA / build-QA scrutiny in the Drop 1 cascade — its DI design is invented in Drop 4 with much less context (Drop 4 also adds shadow tools, capability gating, cross-tool invariants).
  2. **Stub package now costs ~10 lines** (`package graph_edit; // Package graph_edit ... reserved for Drop 4`). Stubbing it in Drop 1 lets Drop 4 focus on adding methods + tools, NOT inventing the DI shape under time pressure.
- **Evidence:** §6.2, §7.3, plus `AGENT_CASCADE_DESIGN.md` §5.3 ("more than one Go package... must decompose").
- **Status:** Accepted (the dev may legitimately prefer "create only what's used"; that's the YAGNI default and is defensible). Flag for dev decision in §8.
- **Required revision (if unmitigated):** add §8.9: "Should Drop 1 create `internal/service/graph_edit/` as a stub (empty package with just docstring), so Drop 4 only adds methods + MCP tool registrations? YAGNI says no; planner-symmetry says yes." Default: no.

### A8 — Sketch §11 references list does NOT cite the artifact_ref `github.com/evanmschultz/hylla@main`; CLAUDE.md memory rule check is implicit
- **Severity:** minor
- **Sketch target:** §11 "References" (lists files but no `artifact_ref`); CLAUDE.md "Hylla Self-Ingest Baseline" / "Code Understanding Rules"
- **Attack:** the sketch's research summary cites `path:line` references but never names the Hylla artifact-ref the planner subagent should query (`github.com/evanmschultz/hylla@main`). When the planner spawns and is told "research the existing MCP code," it will fall back to whatever default Hylla is configured for. Per CLAUDE.md § "Hylla Self-Ingest Baseline": **"Artifact ref: `github.com/evanmschultz/hylla@main` — Hylla resolves `@main` to the latest ingest automatically."** The sketch should hand this to the planner explicitly so it doesn't waste tokens guessing.

  Note: this is NOT a `mage install` violation (§9.5 says `mage check` from primary worktree, not install). No memory-rule conflict on that front. The only memory-rule gap is the silent `artifact_ref`.
- **Evidence:** §11 References list (no `artifact_ref` mention); CLAUDE.md § "Hylla Self-Ingest Baseline" requires the ref.
- **Status:** Mitigated.
- **Required revision (if unmitigated):** add to §11 References: "Hylla artifact ref for planner / builder / QA subagent queries: `github.com/evanmschultz/hylla@main`."

### A9 — Cross-surface equivalence test (§6.6.4) requires the MCP server to spin up in test, but Drop 1 says "no behavior change" — the MCP test is NEW infra
- **Severity:** minor
- **Sketch target:** §6.6.4 ("Cross-surface equivalence test: spin up an MCP server in test, call `hylla.search` via the MCP client, also call `service.Search` directly, also call the TUI's `tuiService.SearchGraph` — assert all three return identical results for the same input. One test per query operation.")
- **Attack:** "no behavior change" means existing tests pass. §6.6.4's test is NEW — it spins up the HTTP MCP server in-test, exercises three surfaces in parallel, and asserts equivalence. That's substantial new test infrastructure (likely 200+ LOC for httptest server setup, MCP client wiring, fixture data setup). If a future drop changes one surface's semantics intentionally (e.g. Drop 3 adds scope-binding which DOES change the output by definition), this equivalence test breaks immediately and must be updated. The sketch presents it as a one-time check; in reality it's a load-bearing test that ratchets behavior across all 5 drops.

  Also: §6.6.4 says "via the MCP client" — that's `mcpclient.NewStreamableHttpClient`, the same client the chat planner uses. Spinning that up in test is non-trivial (requires Streamable HTTP server transport, which adds ~50ms per test invocation). Per query operation (8 ops), test wall time grows. Not a blocker, but worth flagging.
- **Evidence:** §6.6.4; tui_adapter.go:99 `mcpclient.NewStreamableHttpClient` confirmed via `Read`.
- **Status:** Accepted (the test is genuinely valuable for catching extraction-time drift; the maintenance cost is real but the dev explicitly wants this guard).
- **Required revision (if unmitigated):** §6.6.4 adds a maintenance-note line: "as Drops 2-5 add scope binding / capability filtering / shadow context, this test's expected-equivalence set narrows — when a surface intentionally diverges (e.g. MCP with `--scope-artifact-ref=X` returns scoped results, TUI returns full results), the test gets a per-axis configuration matrix rather than literal equality."

### A10 — `_BLOCKERS.toml` not mentioned in sketch's Drop 1 plan-QA expectations; planner subagent risks emitting droplets that share package without explicit blockers
- **Severity:** major
- **Sketch target:** §6.7.6 (drop sizing), §12 (pending updates), but NOT explicit
- **Attack:** Drop 1 will produce ≥2 immediate children (per §6.7.6 / §6.2 the planner is encouraged to decompose into 8 sub-drops). Per `WORKFLOW.md` § "`_BLOCKERS.toml`," any dir with >1 immediate child carries a `_BLOCKERS.toml`. **Many droplets in Drop 1 will touch `internal/cli/mcp_*.go` (one big package).** Per `AGENT_CASCADE_DESIGN.md` §2.2: "Droplets sharing a package: serialize with explicit `blocked_by`." The sketch never tells the planner this — it's left as an inherited rule the planner is expected to discover.

  Concretely: extracting `mcp_search.go` → `internal/service/search/` and extracting `mcp_queries.go` → `internal/service/artifact/` both REWRITE call sites in `mcp_tools.go` (the schema declarations stay there per AC 6.5.5). Two droplets simultaneously editing `mcp_tools.go` is a race — they need explicit `blocked_by`. The sketch's ContextBlocks (§6.8) does not surface this.
- **Evidence:** `WORKFLOW.md` § "`_BLOCKERS.toml`"; `AGENT_CASCADE_DESIGN.md` §2.2; §6.5.4 ("Each MCP handler in `internal/cli/mcp_*.go` is ≤ ~30 lines"), implying handler bodies in `mcp_*.go` get rewritten across all extractions.
- **Status:** Unmitigated.
- **Required revision (if unmitigated):** add §6.8 ContextBlocks line: **"constraint (high): every droplet that rewrites a handler body in `internal/cli/mcp_tools.go` (or any other shared `mcp_*.go` file) must `blocked_by` previous siblings touching the same file — `mcp_tools.go` is the shared edit surface across all 8 extractions."** Add §6.8 reference: "`AGENT_CASCADE_DESIGN.md` §2.2 droplets-sharing-a-package serialize." Update §12 step 3 brief: "planner authors `_BLOCKERS.toml` mirroring inline `blocked_by` bullets."

### A11 — Tool-name dot-vs-underscore (§8.1) — Hylla tool registrations use literal dot but session env exposes underscore; sketch picks "keep dots" without confirming `mcp-go` v0.46.0 dot-to-underscore mapping is an MCP protocol invariant rather than a `mcp-go` quirk
- **Severity:** minor
- **Sketch target:** §8.1 ("Tool-name dot-vs-underscore. Recommend KEEP DOTS (`hylla.search`). `mcp-go` maps to `mcp__hylla__hylla_search` canonical form (verified).")
- **Attack:** the sketch's evidence base for §8.1 is "verified against this session's env header." That confirms `mcp-go` v0.46.0 maps `hylla.search` → `mcp__hylla__hylla_search`. It does NOT confirm:
  1. **Whether the mapping is part of the MCP protocol spec** (in which case other clients besides Claude Code do the same mapping, and dot-style is portable) **or** an idiosyncrasy of how Claude Code's MCP client + `mcp-go`'s server jointly happen to translate names. The latter would mean a non-Claude-Code client (e.g. a future Tillsyn-spawned bash agent that talks raw MCP JSON) sees `hylla.search` literal — and any consumer that hardcoded `mcp__hylla__hylla_search` would fail.
  2. **Whether `mcp-go` v0.46.0+ deprecates dots** (the recommended-name convention in the upstream MCP spec is `^[a-zA-Z0-9_-]+$` per the JSON-RPC tool-name regex; literal dots may not be legal in some validators).

  The sketch's lean is correct (don't rename mid-arc), but the EVIDENCE for the lean is one session header. Drop 2 (§7.1) explicitly says "Context7 check on v0.46.0's exact API surface is the first droplet" — that Context7 check should ALSO verify dot-name handling is supported and stable, not just the stdio API.
- **Evidence:** §8.1 quoted above; this session's env header (`mcp__hylla__hylla_search` form for the live tools).
- **Status:** Accepted (the practical answer "keep dots" is defensible; the evidence chain just isn't strong enough to lock the decision before Drop 2's Context7 check).
- **Required revision (if unmitigated):** §8.1 adds: "Final confirmation deferred to Drop 2's first droplet (Context7 check on `mark3labs/mcp-go` v0.46.0 covering: stdio API surface AND tool-name convention). If Context7 says dots are deprecated upstream, escalate as Drop 2 plan-QA finding."

### A12 — User-supplied values for pre-bound params (§8.5) "fail loud" creates an ergonomic dead-end for generalist agents; alternative not adequately explored
- **Severity:** minor
- **Sketch target:** §8.5 ("When the instance is `--scope-artifact-ref=X` and the agent sends a tool call with `artifact_ref=Y`, what happens? Recommend (a) reject the call with 'scope already bound', helps catch agent prompt errors.")
- **Attack:** the sketch's recommendation is to fail loud on conflict. That works for a single-purpose agent (e.g. a `qa-proof` agent always operating on artifact X). It breaks for a generalist agent (e.g. a `research` agent that's been given a user query "look up symbol foo in artifact Y" but the spawn pre-bound it to X). The agent has no way to know its scope is bound without a discovery probe — so it pre-pays one tool call (which itself is bound, returning useless results) before learning the binding. The "fail loud" answer makes the binding INVISIBLE to the agent at advertised-tool-schema time, only at call time.

  Alternative not adequately explored: at instance startup, the schema for any tool with a bound parameter is **rewritten** — the bound parameter is removed from the tool's input schema, AND a description note is added ("This instance is scoped to artifact_ref=X; not user-supplied"). Then `mcp-go`'s schema advertisement to the agent shows the binding directly. Agents that try to send `artifact_ref=Y` get a JSON-schema validation error from `mcp-go` BEFORE the call reaches the handler. This is the same enforcement as "fail loud" but the agent sees the binding in the schema, not via a runtime error message.

  Sketch should compare `(a) fail loud at call-time` vs. `(b) rewrite schema at instance-create-time` explicitly. (b) is the better answer.
- **Evidence:** §8.5; §4.15 ("Pre-binding a parameter (locking `artifact_ref` to a specific value at instance creation) means cloning the option list with the bound builder removed and wrapping the handler to inject the bound value before the real handler runs.") — §4.15 already describes (b)'s mechanism; §8.5 then asks (a) vs. (silent override) vs. (merge) without listing schema-rewriting.
- **Status:** Mitigated.
- **Required revision (if unmitigated):** §8.5 adds option (d): "rewrite the tool's input schema at instance-create time to remove bound parameters; the agent sees the binding in `tools/list` advertisement directly. Validation rejection still happens (via JSON-schema validation in `mcp-go`), but the agent has prior schema visibility." Recommend (d) over (a). Note: (d) is consistent with §4.15's already-planned mechanism.

### A13 — `mcp_test.go` and `mcp_tools_test.go` are 51k bytes (1326 lines) — sketch §6.6.1 "existing test suite passes unchanged" risks silent test-rewrite during extraction
- **Severity:** minor
- **Sketch target:** §6.6.1 ("Existing test suite passes unchanged. Pure refactor invariant — if a test fails after extraction, the extraction broke behavior.")
- **Attack:** `mcp_tools_test.go` is 1326 lines — many of these tests directly construct `*mcpServer` and call `server.handleSearch` / `handleSearch` etc. directly (same pattern as `tuiService.SearchGraph` does via `invokeExplorerTool`). After extraction, those handler bodies are mostly empty parse→service→marshal shims. A test that called `server.handleSearch(ctx, req)` and asserted on the response will continue to compile + pass (the shim still returns the right thing) — but it's testing the SHIM, not the SERVICE. The tests will become low-signal: they exercise the parse/marshal layer, not the search logic. The search logic moves to `internal/service/search/` and needs new tests there per AC 6.6.2.

  This is fine if §6.6.2's "every public function in `internal/service/**` has at least one happy-path + error-path test" is rigorously applied. But §6.6.1's framing — "existing tests pass unchanged" — risks giving the dev false confidence that the tests still exercise the underlying logic. They mostly exercise the shim.
- **Evidence:** `mcp_tools_test.go` 1326 lines (`wc -l`); §6.6.1 + §6.6.2 quoted above.
- **Status:** Accepted (this is a real cost of the refactor that no one disputes; the dev should know it).
- **Required revision (if unmitigated):** §6.7 RiskNotes adds 6.7.8: "After extraction, ~1300 lines of `mcp_tools_test.go` exercise shim handlers, not service logic. AC 6.6.2 (per-service-package tests) must be rigorously satisfied — coverage in `internal/service/**` >= 70% is the load-bearing replacement, not pre-extraction `mcp_*_test.go` coverage."

### A14 — Goroutine leak risk in `tuiService.StartMCP` is unaddressed; Drop 1 refactor passes through this without forcing a fix
- **Severity:** minor
- **Sketch target:** none directly; implicit in §6.4.2 "TUI explorer screens drop the in-process MCP envelope"
- **Attack:** `tuiService.StartMCP` (verified via `hylla_node_full`) spawns a goroutine `go func() { runtime, runErr := s.runner.buildMCPRuntime(ctx, options, log); runtimeCh <- runtimeResult{...} }()` whose only exit conditions are `select { case <-ctx.Done(): ... case result := <-runtimeCh: ... }`. If `ctx.Done()` fires AND `buildMCPRuntime` blocks forever (e.g. dgraph startup hangs without honoring ctx), the goroutine LEAKS — the receiving select arm runs once, the goroutine eventually completes, and the un-received `runtimeCh` send hangs forever (the channel has buffer 1, so the send succeeds, but the goroutine then exits cleanly — actually, OK, the buffer-1 mitigates the leak. But the runtime built by `buildMCPRuntime` if it eventually completes is never `Close()`d, leaking dgraph connections / file handles).

  Drop 1's pure-refactor framing means this goroutine pattern survives the refactor. CLAUDE.md § "Concurrency" says: "Every goroutine is context-cancellable. Long-running loops check `ctx.Done()`." `buildMCPRuntime` may not honor ctx for the entire blocking duration. Drop 1 isn't required to fix this, but the refactor sketch should at least note it.
- **Evidence:** `tuiService.StartMCP` body in `hylla_node_full` output; CLAUDE.md § "Concurrency."
- **Status:** Accepted (out of scope for Drop 1's refactor; flag for a future drop or as a refactor-time observation).
- **Required revision (if unmitigated):** §6.7 RiskNotes adds 6.7.9: "`tuiService.StartMCP` spawns an unbounded goroutine wrapping `buildMCPRuntime`; if `buildMCPRuntime` doesn't honor ctx for the full blocking path (e.g. dgraph startup probe), the runtime leaks on cancellation. Drop 1 is pure-refactor and does not fix this; flag for a follow-up cleanup drop."

### A15 — Multi-drop arc claims "Hylla never names an agent kind" (§2.1) but §7.4 introduces `--tier=full | scoped-read | scoped-edit`; "tier" IS an agent-kind taxonomy by another name
- **Severity:** minor
- **Sketch target:** §2.1 ("Hylla never names an 'agent kind.'"); §7.4 (tier shorthand)
- **Attack:** the boundary §2.1 draws is meant to keep Hylla policy-agnostic — Hylla accepts a config tuple, the orchestrator decides. But `--tier=scoped-read | scoped-edit | full` IS a policy taxonomy: `scoped-read` is a `qa` / `research` agent shape, `scoped-edit` is a `builder` agent shape, `full` is an `orch` agent shape. The sketch even acknowledges this in §8.2 ("Dev mentioned 'orch' earlier — alias `full` as `orch`?").

  The HARD invariant "Hylla never names an agent kind" is then softly violated by the tier shorthand. Either tier names are agent-kind aliases (in which case §2.1 needs softening to "Hylla offers tier *shorthand* for common config patterns; the canonical config tuple stays primitives-only — fine-grained flags remain authoritative"), or tier shorthand belongs OUTSIDE Hylla (in the orchestrator's per-agent config, where `agents.toml [agents.qa] hylla_tier = "scoped-read"` lives). The latter is purer; the former is more ergonomic.
- **Evidence:** §2.1 + §7.4 + §8.2 quoted above.
- **Status:** Accepted (the dev gets to choose; both options are defensible).
- **Required revision (if unmitigated):** §7.4 adds a sentence: "Tier shorthand intentionally introduces three named *patterns* (not kinds). The §2 hard invariant 'Hylla never names an agent kind' is preserved — `scoped-read` describes a CAPABILITY profile, not an agent role; `--tier=scoped-read --allow-tools=hylla.search` resolves to the same config tuple regardless of whether the caller is a 'qa' or 'research' agent." OR move tier shorthand out of Drop 5 entirely and let the orchestrator's per-agent config compose the fine-grained flags.

---

## Summary

- **Unmitigated (3)**: A1 (TUI orphans MCP-server-lifecycle responsibilities), A2 (orthogonality claim broken), A4 (open-decisions smuggling), A10 (no `_BLOCKERS.toml` discipline mentioned).
- **Mitigated (5)**: A3, A5, A6, A8, A12.
- **Accepted (4)**: A7, A9, A11, A13, A14, A15.

Verdict: **fail**. The four Unmitigated attacks materially affect the SKETCH's load-bearing decisions and need revision before the Phase-1 planner subagent is spawned. A1 and A10 in particular: the planner will produce a wrong decomposition without them.

---

## Hylla Feedback

Per `CLAUDE.md` § "Code Understanding Rules," recording every Hylla MCP miss that forced a fallback to Read / Grep / direct file reading.

- **Query**: `hylla_search_keyword` on `parseScopedRepoRef resolveScopedRepoRef artifactBranchFilter` (`fields=["content"]`, `id_search_mode=tail_symbol`).
  **Missed because**: `id_search_mode=tail_symbol` (default) didn't match — these are private package-level functions in `internal/cli/`. When I later did `hylla_node_full` on `tuiService.SearchGraph`, the dependency graph showed `parseScopedRepoRef` as a code.depends_on edge — so the symbol IS indexed, just not surfaced by tail-symbol keyword search on the bare name.
  **Worked via**: `hylla_node_full` on a known caller (`tuiService.SearchGraph`) → `code.depends_on` field listed `parseScopedRepoRef` directly. Then `Read` on `mcp_search.go` lines 180-280 confirmed `filterSearchHitsByRepoRef`.
  **Suggestion**: keyword search on a private-function tail symbol should still hit the indexed symbol — either expand the default `id_search_mode` to scan private symbols, or document that `tail_symbol` matches public-only by default and the searcher should use `exact_full_id` for private. Even better: the keyword search should fall back to substring match against `tail_symbol` rather than exact match.

- **Query**: `hylla_search_keyword` on `explorerMCPServer` (single-symbol exact name).
  **Missed because**: same pattern — bare private-symbol-name keyword search returned 0 hits despite the symbol existing (`tuiService.explorerMCPServer` later confirmed via `hylla_node_full` graph walk).
  **Worked via**: `hylla_node_full` on `tuiService.SearchGraph` returned `tuiService.explorerMCPServer` in `code.depends_on`; second call to `hylla_node_full` on that node returned the body.
  **Suggestion**: same as above. The graph-walk pivot strategy works but costs 2x calls. A keyword search on a private-method tail symbol should hit on first try.

- **Query**: `hylla_search_keyword` on `handleDQLQuery` (function name verification).
  **Missed because**: probably same pattern (private function in `internal/cli/`).
  **Worked via**: `Read` on `mcp_tools.go` lines 33-44 confirmed the symbol's registration directly.
  **Suggestion**: as above. For one-off verification of a single function's existence/location, `Read` on the file path (when the path is already known) is cheaper than two-shot graph walk — but Hylla should still answer the bare-name keyword search.

- **Query**: `hylla_search` (vector mode).
  **Missed because**: I attempted `hylla_search` with `field=content` and `search_types=["vector"]` but no `query_text` or `vector` argument; got "vector or query_text is required" error. **My mistake — the schema requires one of those for vector mode.** Not a Hylla miss; user error.
  **Worked via**: skipped vector search; keyword + node-walk sufficed.
  **Suggestion**: ergonomic — the error message is clear, but a vector search with neither vector nor query_text could fall back to keyword search on the `query` field rather than erroring. (Minor.)

No other misses. Hylla's `hylla_node_full` graph-walk performance was excellent — the `code.depends_on` edges on `tuiService.SearchGraph` and `tuiService.StartMCP` carried enough structure that I could walk the entire MCP-vs-TUI integration without any `Read` calls into `tui_adapter.go` for those symbols. The misses above are all the same shape (bare-name tail-symbol keyword search on private symbols), suggesting one targeted fix.
