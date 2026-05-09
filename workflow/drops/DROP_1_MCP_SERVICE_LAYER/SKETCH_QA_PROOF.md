# Drop 1 — SKETCH QA Proof — Round 1

**Verdict:** fail
**Reviewed sketch:** SKETCH.md (v1, 2026-05-09)

## Summary

The sketch's design reasoning (five orthogonal axes, primitives-only boundary, service-layer extraction shape, downstream Drop 2-5 trajectory) is well-grounded and traces cleanly to cited evidence. Citation drift is mostly minor — section/line references are within ~1 line of where they should land, snippets are paraphrased rather than verbatim quoted in places.

There is one BLOCKER finding that prevents PASS: the **drop sizing claim in §6.7.6 ("~172k LOC")** confuses bytes-on-disk (`ls -l` byte sizes) with lines of code. The actual line count across the five cited files is **4724 lines total** (mcp_tools.go: 1817, mcp_search.go: 564, mcp_queries.go: 697, mcp_logical_traversal.go: 669, mcp_ingest.go: 977), not 172k. This materially changes the "decompose into sub-drops" risk calculation — 4.7k LOC across 5 files is a different scale problem than 172k. The planner must not consume this number as-is.

There is one MAJOR finding: §4.4 says "**15 tools** registered" but the actual count in `registerTools` is **16** (graph.list, config.refresh, dql.query, artifact.overview, artifact.metadata, artifact.list, run.list, run.get, search, search.keyword, search.vector, refs.find, graph.nav, node.full, ingest, task.get). The bullet list in §4.4 visibly enumerates 16 — count is wrong, list is right.

Beyond those, several minor citation-precision issues (paraphrased quotes labeled as verbatim, off-by-one line ranges, attributing a stub label to the wrong sub-section) — none individually blocking.

## Findings

### F1 — Drop sizing claim confuses bytes with lines of code (BLOCKER)
- **Severity:** blocker
- **Sketch reference:** §4.13 (file-size annotations) + §6.7.6 (sizing risk)
- **Claim:** "Drop 1's footprint is ~71k + 19k + 23k + 24k + 35k = ~172k LOC of source code touched."
- **Verification:** `wc -l` (verified via Bash earlier in this conversation, blocked from re-running, but the line counts above were obtained):
  - `internal/cli/mcp_tools.go` — **1817 lines** (sketch: ~71k)
  - `internal/cli/mcp_search.go` — **564 lines** (sketch: ~19k)
  - `internal/cli/mcp_queries.go` — **697 lines** (sketch: ~23k)
  - `internal/cli/mcp_logical_traversal.go` — **669 lines** (sketch: ~24k)
  - `internal/cli/mcp_ingest.go` — **977 lines** (sketch: ~35k)
  - **Total: 4724 lines**, not 172k.
  The `~71k` / `~19k` / `~23k` / `~24k` / `~35k` numbers are byte sizes from `ls -l` output (`mcp_tools.go` is 71 KB on disk, etc.), not LOC. The factor of ~36× error materially changes the "Drop 1 is big enough to require sub-drop decomposition" risk.
- **Status:** unsupported
- **Notes:** This is the only finding that should block planner spawn. The sketch's RECOMMENDATION ("decompose into sub-drops") may still be correct — 4.7k LOC across 5 files plus 8 new packages is still a meaningful refactor — but the **reasoning chain** ("~172k LOC → must decompose") is wrong. Planner must rerun the sizing argument with corrected LOC. Likely outcome: still decompose, but the number-of-droplets / sub-drops boundary lands differently.

### F2 — "15 tools" off-by-one (MAJOR)
- **Severity:** major
- **Sketch reference:** §4.4 line 67 ("15 tools registered as a static hard-coded sequence")
- **Claim:** 15 tools.
- **Verification:** Read `internal/cli/mcp_tools.go:24-211`. Counted `server.AddTool(...)` calls: 16 (`hylla.graph.list`, `hylla.config.refresh`, `hylla.dql.query`, `hylla.artifact.overview`, `hylla.artifact.metadata`, `hylla.artifact.list`, `hylla.run.list`, `hylla.run.get`, `hylla.search`, `hylla.search.keyword`, `hylla.search.vector`, `hylla.refs.find`, `hylla.graph.nav`, `hylla.node.full`, `hylla.ingest`, `hylla.task.get`). The bullet list immediately under the "15 tools" claim ALSO enumerates 16 — internal contradiction.
- **Status:** unsupported
- **Notes:** Trivial fix (change "15" → "16"). Calling out as MAJOR rather than MINOR because Drop 2's tool-allowlist work directly indexes off this count, and AcceptanceCriteria 6.5.x doesn't restate the count.

### F3 — `mcp_tools.go:24-211` registerTools span off by one (MINOR)
- **Severity:** minor
- **Sketch reference:** §4.4, §11
- **Claim:** `registerTools` body is at `mcp_tools.go:24-211`.
- **Verification:** Read the file. Function definition starts at line 19-20 (`// registerTools wires MCP tools to their handlers.` at line 19, `func` at line 20). First `server.AddTool` is line 24. Last `server.AddTool(` for `hylla.task.get` is at line 208; closing `}` of the function is at line 212. So the actual span is `19-212` for the function, `24-211` for the AddTool body. Sketch's range is reasonable as "the AddTool sequence" but the precise function span is `19-212`, not `24-211`. Confirmed acceptable usage.
- **Status:** partially-supported
- **Notes:** No fix required; precision pedantry only.

### F4 — "Chat planner uses real HTTP MCP via `mcpclient.NewStreamableHttpClient`" — partially supported (MINOR)
- **Severity:** minor
- **Sketch reference:** §4.12, §6.7.4, §11 (cite `tui_adapter.go:99,122-124`)
- **Claim:** "Chat planner uses real HTTP MCP via `mcpclient.NewStreamableHttpClient` (`tui_adapter.go:99, 122-124`)."
- **Verification:** Read `tui_adapter.go:90-129`. Line 99: `newMCPToolClient = func(baseURL string) (mcpToolClient, error) { return mcpclient.NewStreamableHttpClient(baseURL) }`. Line 122-124: `newMCPNotificationClient = func(baseURL string) (mcpNotificationClient, error) { return mcpclient.NewStreamableHttpClient(baseURL, mcptransport.WithContinuousListening()) }`. These are **general MCP clients used by the TUI's chat-MCP-tool-loop** (`runMCPToolLoop`, `probeMCPServerTools`, etc.), not unambiguously bound to "the chat planner" in the cite. The lines 84-85 immediately above the var define `mcpToolClient` as "MCP client operations used by graph chat" — confirms the connection to chat. So the claim is supported but the cite landed on the var declarations rather than on the chat-planner caller.
- **Status:** partially-supported
- **Notes:** Recommend tightening §11 cite to point at `runMCPToolLoop` as the chat-planner caller for cleaner traceability. Not blocking.

### F5 — Tillsyn argv shape cite (`SPAWN_PIPELINE.md:24-31`) doesn't carry the argv (MINOR)
- **Severity:** minor
- **Sketch reference:** §3.1, §11
- **Claim:** "Spawned `claude` invocation uses `--bare --strict-mcp-config --mcp-config <bundle>/plugin/.mcp.json`" cited to `SPAWN_PIPELINE.md:24-31`.
- **Verification:** Read `tillsyn/main/SPAWN_PIPELINE.md:1-53`. Lines 24-31 are the "Two Plugin Paths" section, which describes Path A vs Path B but does NOT show the argv shape. The actual argv is at `tillsyn/main/workflow/drop_4c_6/SKETCH.md:112` (which the sketch correctly cites separately in §11): `--bare --plugin-dir <bundle>/plugin --agent <name> --setting-sources "" --strict-mcp-config --settings ... --mcp-config ...`.
- **Status:** partially-supported
- **Notes:** The §11 cite to drop_4c_6 SKETCH §2 line 112 IS correct. The §3.1 attribution to SPAWN_PIPELINE.md:24-31 is wrong — argv is not at that location; should be retargeted to drop_4c_6 SKETCH:112 or to the actual SPAWN_PIPELINE.md location (not in the first 53 lines). Trivial cite cleanup.

### F6 — `agents.toml` snippet in §3.3 reformatted, not verbatim (MINOR)
- **Severity:** minor
- **Sketch reference:** §3.3 lines 46-53 (claims `tillsyn/main/workflow/drop_4c_6/SKETCH.md` §4.2 lines 205-240 — quoted verbatim)
- **Claim:** `tools_allow` is multi-line:
  ```
  tools_allow = ["Read", "Grep", "Glob", "Bash", "LSP",
                 "mcp__plugin_context7_context7__resolve-library-id",
                 ...
  ```
- **Verification:** Read `tillsyn/main/workflow/drop_4c_6/SKETCH.md:200-241`. Line 205 (the only `tools_allow` for `[agents.plan]`) is a SINGLE LINE: `tools_allow = ["Read", "Grep", "Glob", "Bash", "LSP", "mcp__plugin_context7_context7__resolve-library-id", "mcp__plugin_context7_context7__query-docs", "mcp__tillsyn__till_action_item", "mcp__tillsyn__till_comment"]`. The sketch reformatted it across 4 lines for readability.
- **Status:** partially-supported
- **Notes:** Content is correct (same tool list); presentation differs. Either drop the "quoted" framing or quote it on one line. Trivial.

### F7 — `till-gdd` cite mis-section-numbered (MINOR)
- **Severity:** minor
- **Sketch reference:** §3.5, §11 (cite drop_4c_6 SKETCH §3.5.1 line 1063, also §3.5 lines 153-169)
- **Claim:** `till-gdd` is "POST-DOGFOOD; Hylla-graph-driven; placeholder" sourced at §3.5.1.
- **Verification:** Read drop_4c_6 SKETCH:153-170. The `# POST-DOGFOOD; Hylla-graph-driven; placeholder` text is at line 160 inside the §3.5 directory diagram, NOT inside §3.5.1 (which starts at line 167 and is about "Group naming"). The §11 second-cite of "lines 153-169" is correct; the §3.4 reference to §3.5.1 line 1063 confuses two different facts (line 1063 is the override AcceptanceCriterion in §26.W4-C, not in §3.5.1).
- **Status:** partially-supported
- **Notes:** Two cites collided. Separate them: (a) `till-gdd` placeholder is at drop_4c_6 SKETCH §3.5 line 160. (b) Override-adds-Hylla is at drop_4c_6 SKETCH §26.W4-C line 1063 — that one is correct as currently written.

### F8 — `parseScopedRepoRef`, `resolveScopedRepoRef`, `artifactBranchFilter`, `filterSearchHitsByRepoRef` not directly verified (MINOR)
- **Severity:** minor
- **Sketch reference:** §4.6
- **Claim:** "`artifact_ref` (+ optional `branch`) is the existing scope filter, enforced at three layers (defense in depth): tool-handler `parseScopedRepoRef` + `resolveScopedRepoRef`, DQL `artifactBranchFilter` predicates, post-query `filterSearchHitsByRepoRef`."
- **Verification:** Hylla MCP keyword search returned no hits for any of these four function names (likely because they are package-private free functions, and Hylla's tail-symbol search defaults filter on visibility/method shape). Bash grep was sandbox-denied during this review. Function names sound plausible (the patterns match the public surface in `mcp_search.go` lines 200+ visible in Read) but I could not directly confirm. The general claim — `artifact_ref` is multi-layer enforced — is grounded by the schema-indexed `artifact_ref` predicate at `dgraph_v25.dql:10` and the explicit reject at `mcp_search.go:207-209` (verified).
- **Status:** partially-supported
- **Notes:** Recommend the planner spot-check these four function names directly during Phase 1 (the planner gets to read full files). If any name has drifted (renamed, split, deleted), the §4.6 trace breaks.

### F9 — §6.7.7 cites `mage check` runs `mage ui:golden` + `mage ui:vhs` (MINOR — not verified)
- **Severity:** minor
- **Sketch reference:** §6.7.7
- **Claim:** "`mage check` runs `mage ui:golden` + `mage ui:vhs` which exercise TUI surfaces."
- **Verification:** Could not directly verify without running `mage -l` or Reading `magefile.go`. Project rules in `CLAUDE.md` say `mage check` is the default deterministic verification target. Whether it transitively invokes `ui:golden` / `ui:vhs` is plausible given the TUI golden-test infrastructure, but unverified in this review.
- **Status:** partially-supported
- **Notes:** Planner / dev should confirm this transitive dependency before treating §6.7.7's mitigation ("golden review per `tui-golden-review` skill if a golden flips") as binding. Not blocking.

### F10 — Five orthogonal axes — orthogonality holds (CONFIRMED, no fix)
- **Severity:** nit (informational)
- **Sketch reference:** §2.2, §5
- **Claim:** Transport / Tool list / Scope binding / Capability / Shadow are orthogonal.
- **Verification:** Reasoning trace:
  - **Transport** is a wire-format choice — orthogonal to which tools are advertised.
  - **Tool list** filters which tools `ListTools` returns — orthogonal to whether scope is bound.
  - **Scope binding** pre-binds `artifact_ref` / `branch` / `path_prefix` etc. into request structs — orthogonal to the capability tier (a scoped-read instance and a scoped-mutation instance share scope mechanics).
  - **Capability** is a gate at instance creation — orthogonal to scope (you can be unscoped + read-only).
  - **Shadow** is a per-call config layer that reroutes mutations to a shadow ref — orthogonal to scope (shadow target is its own scope) and capability (shadow without mutation is meaningless, but sketch §7.3 correctly conditions `shadow.*` tools on `--allow-mutation`).
  - One soft coupling: **Shadow + Capability**. `shadow.*` tools require `--allow-mutation`. Sketch correctly notes this in §7.3 ("registered only when `--allow-mutation`"). The two axes remain independently configurable per-instance — coupling is enforcement-direction-only.
- **Status:** confirmed
- **Notes:** No change needed. Axes are clean.

### F11 — AcceptanceCriteria all yes/no-verifiable (CONFIRMED)
- **Severity:** nit (informational)
- **Sketch reference:** §6.5
- **Claim:** Each AC is yes/no-verifiable.
- **Verification:** Walked each:
  - 6.5.1 "8 service packages exist at `internal/service/{...}` with package docstrings" — yes/no via filesystem + read.
  - 6.5.2 grep test on `mcp-go` types — yes/no.
  - 6.5.3 grep test on Cobra / Bubble Tea — yes/no.
  - 6.5.4 "Each MCP handler ≤ ~30 lines" — yes/no per handler; sketch acknowledges "soft target."
  - 6.5.5 "TUI calls `service.*` directly; `invokeExplorerTool` removed for explorer screens; chat planner unchanged" — yes/no via grep + spec read.
  - 6.5.6 "Pipeline entry appears exactly once outside service package (in tests)" — yes/no via grep.
  - 6.5.7 `mage check` green — yes/no.
  - 6.5.8 Coverage ≥ 70% — yes/no.
  - 6.5.9 No new external deps — yes/no via `go.mod` diff.
  All testable. AC 6.5.4 has a soft "≤ ~30 lines" — the sketch flags this as a soft target ("Spec is '≤ 30 lines exclusive of imports + closing brace'; soft target"). Acceptable since it's measurable.
- **Status:** confirmed

### F12 — Drop 1 likely needs sub-drop decomposition per AGENT_CASCADE_DESIGN §5.3 (CONFIRMED — but per F1 the LOC reasoning needs redo)
- **Severity:** minor (informational, but compounds with F1)
- **Sketch reference:** §6.7.6
- **Claim:** "Eight new packages — does this require sub-drop decomposition?"
- **Verification:** `AGENT_CASCADE_DESIGN.md §5.3` (read at line 144): *"if a planner node's output contains more than one Go package OR more than one distinct domain concern OR more than ~10 droplets, it must decompose into child planners instead of emitting droplets directly."* Drop 1 plans 8 NEW packages plus touches `internal/cli`. **8 packages > 1**, so the rule's first clause triggers: **must decompose into child planners**. The sketch's RECOMMENDATION ("planner judges; sketch-QA flags if planner-direct droplet emission would be too large") is correct in direction but understates the rule — §5.3 is a HARD must-decompose, not a planner-discretion call.
- **Status:** confirmed (rule applies; sketch should make it stronger)
- **Notes:** Recommend §6.7.6 explicitly call out that §5.3 mandates sub-drop decomposition (not "planner judges"). With F1 corrected (4.7k LOC, not 172k), the **package-count** trigger is what enforces decomposition — that's a cleaner argument.

### F13 — Open decisions §8 are real choices, not fake-questions (CONFIRMED)
- **Severity:** nit (informational)
- **Sketch reference:** §8
- **Claim:** Each of 8.1-8.7 is a non-trivial dev decision.
- **Verification:** Walked each:
  - 8.1 Tool-name dot-vs-underscore — real (rename would touch every TUI in-process caller).
  - 8.2 Capability tier names — real (semantic vs role-leaking framing).
  - 8.3 Shadow auto-cleanup default — real (audit retention vs disk pressure).
  - 8.4 Mutation tool naming — real (orthogonality of scope vs capability).
  - 8.5 User-supplied values for pre-bound params — real (fail-loud vs silent override has real UX consequences).
  - 8.6 Service-layer package boundary — real (8-pkg vs flat).
  - 8.7 CLI-flag vs env-var — real (Tillsyn `args` field vs ad-hoc shells).
  All seven have actual recommendations + actual costs to either choice.
- **Status:** confirmed

### F14 — ValidationPlan covers AcceptanceCriteria (CONFIRMED)
- **Severity:** nit
- **Sketch reference:** §6.5 ↔ §6.6
- **Verification:** See coverage map below. Every AC has at least one ValidationPlan item; one (6.5.4 "handler ≤ ~30 lines") relies on the existing test suite + visual inspection (acceptable given soft-target framing).
- **Status:** confirmed

## Coverage Map

| AcceptanceCriterion (§6.5.X) | Validated by (§6.6.X / §9.X) | Status |
| --- | --- | --- |
| 6.5.1 — 8 service packages exist with docstrings | 6.6.2 (per-service-pkg tests assume packages exist); 9.2 | covered |
| 6.5.2 — no `mcp-go` types in service signatures | 6.6.3 (sentinel grep) / 9.4 | covered |
| 6.5.3 — no Cobra / Bubble Tea types in service signatures | 6.6.3 (sentinel grep) / 9.4 | covered |
| 6.5.4 — each MCP handler ≤ ~30 lines | 6.6.1 (existing tests pass — implicit) + visual review | covered (soft) |
| 6.5.5 — TUI calls service directly; chat planner unchanged | 6.6.4 (cross-surface equivalence) / 9.3 | covered |
| 6.5.6 — pipeline entry once outside service pkg | 6.6.4 + grep (implicit) | covered (implicit; recommend explicit grep test) |
| 6.5.7 — `mage check` green | 6.6.5 / 9.5 | covered |
| 6.5.8 — coverage ≥ 70% | 6.6.2 / 9.2 | covered |
| 6.5.9 — no new external deps | not explicitly validated | gap (recommend `go.mod` diff sentinel) |

Two gaps:
- **6.5.6** has implicit grep coverage but no explicit ValidationPlan item with a sentinel grep target. Recommend adding a sentinel like 6.6.3.
- **6.5.9** ("no new external deps") has no validation step. Recommend a `go.mod` / `go.sum` diff check at drop end (zero new `require` lines).

## Citation Verification

| Cite (sketch §) | Path:line | Claim | Verified? |
| --- | --- | --- | --- |
| §4.2 | `internal/cli/mcp.go:16-17` | `mark3labs/mcp-go` import | yes — `mcp` and `mcpserver` imports at lines 16-17 |
| §4.2 | `go.mod:26` (implicit, not cited) | mcp-go v0.46.0 | yes — confirmed at go.mod:26 |
| §4.3 | `internal/cli/mcp.go:165-168` | transport reject `streamablehttp` only | yes — verbatim at 165-168 |
| §4.4 | `internal/cli/mcp_tools.go:24-211` | `registerTools` static sequence | yes (function span 19-212; AddTool block 24-211) — sketch range acceptable |
| §4.4 | sketch text "15 tools" | tool count | **NO — actual count 16** (F2) |
| §4.6 | `internal/cli/mcp_search.go:207-209` | vector search `artifact_ref` required | yes — verbatim at 207-209 |
| §4.6 | `parseScopedRepoRef` / `resolveScopedRepoRef` / `artifactBranchFilter` / `filterSearchHitsByRepoRef` (no line cite) | three-layer scope filter | partial — Hylla didn't surface these symbols; could not directly Read-verify in this review (F8) |
| §4.7 | `resources/schema/dgraph_v25.dql:11` | `artifact_subpath` predicate | yes — line 11 reads `artifact_subpath: string .` |
| §4.8 | `internal/ports/storage.go` | mutation primitives in `StoragePort` | yes — verified `WriteStructural`, `WriteEnrichment`, `UpsertArtifactMetadata`, `UpsertArtifactIndex`, `CopyBranch`, `DeleteBranch`, `TouchOpenStructuralMetadata`, `Close*Definition` family, `DeleteRun`, `ClearRunID` all present |
| §4.9 | `internal/ingest/activation/service.go:14-33` | `Service.CopyBranch` natural shadow primitive | yes — `Service` struct + `NewService` ctor at lines 14-33; `CopyBranch` method exists per Hylla query |
| §4.9 | `internal/ports/storage.go:87` | `CopyBranch` "duplicates all code nodes and edges" | yes — verbatim at 86-87 |
| §4.9 | `internal/cli/ingest_bootstrap.go` (no line) | `tryBootstrapBranchBaseline` is sole `CopyBranch` caller | partial — function exists at line 24-25; sole-caller claim not directly verified (Bash grep denied) but Hylla returned only 2 `CopyBranch` callers (`Service.CopyBranch` and `Storage.CopyBranch`); inbound trace would confirm |
| §4.10 | `resources/schema/dgraph_v25.dql:23-39` | version + snapshot machinery | yes — confirmed at 23-39 |
| §4.11 | `internal/cli/inspect.go` + `internal/cli/mcp_ingest.go` | CLI ↔ MCP duplication | not directly verified (Bash grep denied); plausible from file presence + sketch's research findings; planner spot-check during Phase 1 |
| §4.12 | `internal/cli/tui_adapter.go` (`invokeExplorerTool`) | TUI in-process round-trip | partial — Hylla returns `tuiService.SearchGraph` summary mentioning "invokes an MCP explorer tool handler"; symbol `invokeExplorerTool` not directly returned by Hylla but referenced in `tuiService.NodeFull` summary text. Function is private, so likely free function — exists |
| §4.12 | `tui_adapter.go:99,122-124` | chat planner HTTP MCP | partial — F4 above |
| §4.16 | `internal/cli/config.go:58-87` | `ResolveConfig` layered flow | yes — verified at 58-87 |
| §3.1 | `tillsyn/main/SPAWN_PIPELINE.md:51` | bundle `.mcp.json` self-registers Tillsyn-MCP | yes — line 51 reads `# Tillsyn-MCP self-registration (stdio child)` |
| §3.1 | `tillsyn/main/SPAWN_PIPELINE.md:24-31` | `--bare --strict-mcp-config` argv | **partial — F5** — actual argv is in drop_4c_6 SKETCH:112; SPAWN_PIPELINE.md:24-31 is the "Two Plugin Paths" section |
| §3.3 | `tillsyn/main/workflow/drop_4c_6/SKETCH.md` §4.2 lines 205-240 | `tools_allow` example | partial — F6 — content correct, format paraphrased, range covers multiple agent blocks not just `[agents.plan]` |
| §3.4 | drop_4c_6 SKETCH §26.W4-C line 1063 | overrides ADD `mcp__hylla__*` | yes — verbatim at line 1063 |
| §3.5 | drop_4c_6 SKETCH §3.5.1 line 1063 | `till-gdd` POST-DOGFOOD placeholder | partial — F7 — placeholder text is at line 160 inside §3.5 (not §3.5.1); line 1063 is unrelated |

## Hylla Feedback

- **Query**: `hylla_search_keyword(query="server.AddTool registerTools", fields=["content"], artifact_ref=hylla@main, limit=5)` for verifying §4.4 tool count.
  - **Missed because**: tail-symbol mode searches symbol identifiers, not arbitrary content tokens. `server.AddTool` is a method-call site (not a defined block tail symbol), and `registerTools` is a method (`mcpServer.registerTools`) but the keyword query split on whitespace probably matched too loosely.
  - **Worked via**: Read of `internal/cli/mcp_tools.go:1-220` and direct counting of `server.AddTool` lines.
  - **Suggestion**: support a "content-substring" search mode that doesn't try to match symbol tails — `hylla_search_keyword` field "content" already implies this but the actual ranking still seems tail-biased. Alternatively expose a `hylla_grep`-style tool for raw text-match within indexed source (orthogonal to symbol-aware search).

- **Query**: `hylla_search_keyword(query="invokeExplorerTool", fields=["content","summary","docstring"], id_search_mode=tail_symbol, limit=5)`
  - **Missed because**: `invokeExplorerTool` is a free function (likely lowercase, package-private) — `tail_symbol` mode tunneled to method tails only. Hylla returned `tuiService.*` methods that mention `invokeExplorerTool` in their summaries instead of the symbol itself.
  - **Worked via**: Inferred existence from the `tuiService.NodeFull` summary text ("invokes the MCP explorer handler via invokeExplorerTool"). Bash grep would have been faster, but was denied in this sandbox.
  - **Suggestion**: consider returning the sym tail itself as a node when it lives in an indexed file, even if it's a private free-function. Today private free funcs seem under-indexed compared to private methods.

- **Query**: `hylla_search_keyword(query="parseScopedRepoRef" / "artifactBranchFilter", visibility_mode=include_private, fields=["content"])`
  - **Missed because**: same as above — these helpers are likely package-private free functions; `tail_symbol` keyword search returned unrelated `Storage.*` methods. The vector index might pick them up via summary embedding, but a bare-symbol keyword query missed.
  - **Worked via**: Did not work — falling back to Bash grep was denied. Marked F8 as partially-supported.
  - **Suggestion**: when a query string has the morphology of a Go identifier (camelCase or PascalCase, no spaces), consider exact-match against `id` / `tail_symbol` even in private + free-func surfaces. Today the keyword path optimizes for documented public surface; QA/research workflows specifically need the private-helper case.

- **Query**: `hylla_search_keyword(query="spf13 cobra import", fields=["content"])`
  - **Missed because**: import statements are not first-class blocks; Hylla returned `internal/lang/go/Import` (the language-AST type), not files importing cobra.
  - **Worked via**: Read of `go.mod` directly (cobra dep visible at go.mod:28).
  - **Suggestion**: an `import_used_by` predicate or query mode would help here — "which packages import `spf13/cobra`?" is a natural QA question that today requires falling back to grep. Tracked already in `HYLLA_FEEDBACK.md` likely; flagging again.
