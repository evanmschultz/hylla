# Drop 1 — SKETCH QA Falsification — Round 2

**Verdict:** fail
**Reviewed sketch:** SKETCH.md (post-QA-round-1 revisions, 2026-05-09)
**Round-1 reference:** SKETCH_QA_FALSIFICATION.md (verdict: fail; 4 unmitigated A1/A2/A4/A10)

Round-1 unmitigated attacks (A1, A2, A4, A10) are GENUINELY closed in the most load-bearing sense (see §"Re-attack of round-1 unmitigated attacks" below) — but the revisions exposed new attack surfaces. Round-2 verdict is **fail** because at least one new Unmitigated attack lands at blocker/major severity.

---

## New attacks (round 2)

### B1 — `core.MCPInstanceConfig` type-shape under-specified; Drop 1 either smuggles Drop-2/3/4 fields or ships an inert empty struct
- **Severity:** major
- **Sketch target:** §5.1 line 121 ("Drop 1 introduces NO new axis but DOES introduce the validation entry point in the new `core.MCPInstanceConfig` type so the foundation is ready. Drops 2–4 wire up the actual rules."); §6.8 ContextBlocks line 217 (constraint (high): "Drop 1 introduces only the `core.MCPInstanceConfig` type so the validation entry point exists.")
- **Attack:** what shape does `core.MCPInstanceConfig` have in Drop 1?
  - Option (a): empty struct `type MCPInstanceConfig struct{}` plus a `Validate() error` method that returns nil. **Useless** — a type with no fields and a nil-returning Validate provides no foundation. The Validate method is itself foundational only if it has fields to validate. Drop 1 then ships type + method that do nothing.
  - Option (b): full struct with all 5-axis fields reserved (transport / tool list / scope / capability / shadow). Drop 2-4 only need to wire flag-parsing into the existing fields. **But this IS Drop-2/3/4 creep into Drop 1** — the sketch claims Drop 1 is "pure refactor, no behavior change" (§6.1), and adding new domain types with prospective fields IS a behavior addition (the type didn't exist before; tests will exercise it; godoc commits to its shape).
  - Option (c): partial struct (e.g. transport-only, deferring the rest). Same problem — partial domain modeling is itself a design call that belongs in the drop introducing the axis.
  - The sketch picks none. Drop 1's planner inherits the ambiguity and will pick whichever shape lets droplets close fastest, which is likely (a) — a useless stub. Then Drop 2-4 each introduce the fields they need, making `core.MCPInstanceConfig` an iteratively-grown pile rather than a coherent type designed at decision-point.
- **Evidence:** §5.1 line 121 quoted above; §6.8 ContextBlocks line 217 quoted above; §6.1 line 129 "Pure refactor. No behavior change." Read of `internal/cli/mcp.go:1-50` confirmed no current `MCPInstanceConfig` exists; Hylla `hylla_search_keyword(query="MCPInstanceConfig")` returned 0 results — the type is genuinely new.
- **Status:** Unmitigated.
- **Required revision:** §5.1 / §6.8 specify the Drop 1 shape concretely. Recommended: **Drop 1 ships an empty interface** `type MCPInstanceConfigValidator interface { Validate() error }` plus `var _ MCPInstanceConfigValidator = (*mcpInstanceConfigStub)(nil)` test sentinel — no concrete struct. Drop 2 ships the first real `MCPInstanceConfig` struct with transport + tool-list fields. The interface contract sets the validation contract without smuggling future fields. Alternative: just delete the §5.1 / §6.8 claim that Drop 1 introduces the type at all — the validation entry point is fine to introduce in Drop 2 alongside the first real field.

### B2 — §5.1 join-validation rule list is incomplete: missing Shadow × Tool list rule
- **Severity:** major
- **Sketch target:** §5.1 lines 113-120 (four join rules listed)
- **Attack:** §5.1 lists four join rules: (Capability×Tool list mutation), (Capability×Tool list ingest), (Shadow×Capability auto-copy), (Scope×Tool list bound-param-not-accepted). Missing rule: **Shadow × Tool list**. Concrete counterexample:
  - Operator runs `hylla mcp --transport=stdio --shadow-auto-copy=true --allow-tools=hylla.search,hylla.refs.find --allow-mutation`.
  - Capability gate: passes (`--allow-mutation` present).
  - Shadow×Capability gate: passes (auto-copy + mutation).
  - But `--allow-tools` only includes read tools — no `hylla.graph_edit.*` or `hylla.shadow.*` is advertised. The shadow context is dead config: nothing the agent CAN call would ever trigger auto-copy. The instance starts cleanly and runs forever as a read-only server with a never-fired auto-copy hook.
  - This is the same "fail-loud" failure mode §5.1 invokes for the other rules. The sketch's listed rules don't cover it.
- **Evidence:** §5.1 lines 113-120; §7.3 ("`--shadow-auto-copy` triggers `Service.CopyBranch(source, shadow)` on first mutation if shadow ref absent").
- **Status:** Unmitigated.
- **Required revision:** §5.1 add fifth bullet: "**Shadow × Tool list**: `--shadow-auto-copy=true` requires at least one mutation-class tool in `--allow-tools` (any of `hylla.graph_edit.*` or `hylla.shadow.*`). Without one → fail-loud at startup so the operator notices the dead config."

### B3 — `hylla.shadow.merge` double-gate (`--allow-mutation` + `--allow-shadow-merge`) absent from §5.1 join-validation list
- **Severity:** minor
- **Sketch target:** §5.1 lines 113-120; §7.3 line 260 ("`hylla.shadow.merge` — apply shadow → source (gated additionally by `--allow-shadow-merge`; default off)")
- **Attack:** §5.1 says "`--allow-tools=hylla.graph_edit.*` requires `--allow-mutation`." That covers `graph_edit.*` and (per §7.3 by extension) `shadow.*` too. But `hylla.shadow.merge` has a SECOND gate `--allow-shadow-merge` per §7.3. The §5.1 rule list never names this second gate. A planner reading §5.1 won't know to encode "tool=hylla.shadow.merge requires both --allow-mutation AND --allow-shadow-merge" into Drop 4's plan.
- **Evidence:** §5.1 lines 113-120; §7.3 line 260.
- **Status:** Mitigated (Drop 4's planner re-reads §7.3 and picks up the second gate; the §5.1 list is a Drop 1-introduces-the-entry-point layer, not the comprehensive rule set).
- **Required revision:** §5.1 adds parenthetical note "Drop 4 adds the additional `hylla.shadow.merge` requires `--allow-shadow-merge` gate to this list."

### B4 — §6.7.6 sub-drop-by-package cut may be wrong cut: 7 sub-drops all touch `internal/cli/mcp_*.go`, so they serialize via `_BLOCKERS.toml` and effectively run flat
- **Severity:** major
- **Sketch target:** §6.7.6 line 205 ("the planner SHOULD emit 7 sub-drops at Phase 1.2 (one per service package); each sub-drop gets its own sub-planner who decomposes into droplets. Sub-drops can run in parallel where they don't share `paths` / `packages`."); §6.7.9 line 208 (acknowledges shared `mcp_*.go` files); §6.8 line 216
- **Attack:** §6.7.6 says "sub-drops can run in parallel where they don't share `paths` / `packages`." But every one of the 7 sub-drops MUST rewrite handler call-paths in `internal/cli/mcp_*.go` (because each handler currently lives in a `mcp_*.go` file and must shrink to a parse→service→marshal shim per AC 6.5.4). Concretely:
  - search sub-drop edits handler bodies in `mcp_search.go` + `mcp_tools.go` (registration line + handler shim).
  - artifact sub-drop edits handler bodies in `mcp_queries.go` + `mcp_tools.go`.
  - refs sub-drop edits `mcp_queries.go` (or wherever refs.find lives) + `mcp_tools.go`.
  - nav sub-drop edits `mcp_logical_traversal.go` + `mcp_tools.go`.
  - node sub-drop edits the node.full handler (currently in `mcp_logical_traversal.go` per inferred from §4.1 file list) + `mcp_tools.go`.
  - run sub-drop edits the run.list / run.get handlers (currently in `mcp_runtime.go` or similar — sketch doesn't enumerate) + `mcp_tools.go`.
  - ingest sub-drop edits `mcp_ingest.go` + `mcp_tools.go`.

  All 7 sub-drops touch `mcp_tools.go` (the registration file) — they CANNOT run in parallel. Per `AGENT_CASCADE_DESIGN.md` §2.2, the package `internal/cli` is one compile unit; per `WORKFLOW.md` § "_BLOCKERS.toml," every sub-drop touching `mcp_tools.go` blocks every later one. This is **flat serialization with sub-drop bookkeeping overhead** — 7 `PLAN.md`s, 7 sets of plan-QA twins, 7 sets of build-QA twins, 7 closeouts — instead of one drop with 7+ droplets that internally chain via `blocked_by`.

  Better cut: NOT one sub-drop per service package. Instead — one Drop-1-direct decomposition into ~8-12 droplets where droplets that touch only NEW files (`internal/service/<pkg>/service.go` + tests) run in parallel, and droplets that touch `mcp_tools.go` / `mcp_*.go` serialize via inline `blocked_by`. The sub-drop-per-package framing optimizes for "one new package = one sub-drop" symmetry, NOT for parallelism. The sketch §6.7.6 mandate inverts the wrong axis.
- **Evidence:** §6.7.6 line 205 (sub-drops can run in parallel where they don't share `paths` / `packages`); §6.7.9 line 208 (acknowledges all touch `mcp_*.go`); `AGENT_CASCADE_DESIGN.md` §2.2 lines 40-50; `WORKFLOW.md` §"_BLOCKERS.toml" (immediate-children-only scope means sub-drops blocking each other is structural).
- **Status:** Unmitigated.
- **Required revision:** §6.7.6 reconsider the cut. Either (a) drop sub-drop decomposition entirely and emit ~8-12 droplets directly, with explicit `blocked_by` for `mcp_tools.go` edits — passes `AGENT_CASCADE_DESIGN.md §5.3` "more than one Go package" test only if the new packages are NEW packages (not edited packages); the rule's intent is "don't let one planner own 7 different domain decisions," but the new-package count is a proxy that fits poorly for this drop because the new packages have minimal cross-package design choices (each just has `service.go` + tests + DI shape). (b) Keep sub-drop decomposition but cut differently: one sub-drop per **shared-file-batch** (e.g. sub-drop A = "all handler-body edits in `mcp_tools.go`," sub-drop B = "all `internal/service/**/service.go` extractions in parallel," sub-drop C = "ingest CLI/MCP merge"). The shared-file cut maximizes parallelism. Sketch should pick (a) or (b) explicitly OR justify why per-package serialization is acceptable given the parallelism cost.

### B5 — AC count claim "9 ACs" is misleading: §6.5.5 sub-letters (a/b/c/d) inflate actual yes/no checks to 12
- **Severity:** minor
- **Sketch target:** §6.5 lines 169-183 (numbered 6.5.1 through 6.5.9)
- **Attack:** §6.5 lists 9 ACs (6.5.1 - 6.5.9). But §6.5.5 has four sub-letters (a, b, c, d) each of which is an independent yes/no verification:
  - 6.5.5a — `tuiService.SearchGraph` etc. call `service.*` directly + grep on `invokeExplorerTool`.
  - 6.5.5b — TUI `StartMCP` / `StopMCP` lifecycle unchanged + integration test.
  - 6.5.5c — `tuiService.explorerMCPServer()` deleted + grep.
  - 6.5.5d — Chat-planner HTTP client intact.

  Actual count: 8 + 4 = 12 yes/no verifications. The §6.5 framing "each is yes/no-verifiable" is preserved — but the *weight* of 6.5.5 is 4× the weight of 6.5.1. A typical plan-QA expectation is that ACs are roughly equal-weight so build-QA can index them as "AC-N is closed; AC-N+1 is closed; ..." with predictable cost. Sub-letters allow weight imbalance to hide: the planner can add fifteen sub-letters under one AC and pretend it's one AC.

  This isn't a counterexample that breaks Drop 1 — but it is a planner-incentive attack: future sketches will use sub-letters to artificially keep AC counts "reasonable." Set the precedent now.
- **Evidence:** §6.5 line 169 ("each is yes/no-verifiable"); §6.5.5 lines 175-179 (four sub-letters).
- **Status:** Mitigated.
- **Required revision:** Either (a) renumber §6.5.5a-d as §6.5.5, §6.5.6, §6.5.7, §6.5.8 (and bump the existing 6.5.6-6.5.9 to 6.5.9-6.5.12 — total 12 ACs), making the count honest. Or (b) explicitly note in the §6.5 lead-in: "9 numbered AC entries; §6.5.5 expands to 4 sub-letters reflecting the four independent TUI MCP-role verifications per §6.4.2 — total 12 yes/no checks."

### B6 — §6.6.8 grep specification is descriptive prose, not an executable filter — "excluding option-builder schema lines" is not a grep flag
- **Severity:** minor
- **Sketch target:** §6.6.8 line 194 ("`grep -rn 'uid(\|eq(\|func:\|@filter' internal/cli/mcp_*.go` excluding option-builder schema lines returns zero matches in handler bodies.")
- **Attack:** the grep as written matches every line in `internal/cli/mcp_*.go` containing any of the four DQL keywords. "Excluding option-builder schema lines" is a NATURAL-LANGUAGE qualifier — it doesn't translate to a grep flag. The CI/sentinel implementer must pick an exclusion regex (`grep -v 'mcp.With'`? `grep -v '^\s*mcp\.With'`? `grep -v 'mcp.NewTool'`? `grep -v -E '\bmcp\.[A-Z]'`?) and that choice IS a design decision the sketch hasn't made.
  - Verified that current `mcp_tools.go` schema descriptions do NOT contain any of `uid(`, `eq(`, `func:`, `@filter` (Read of mcp_tools.go:60-200 confirmed). So the natural exclusion regex `grep -v 'mcp.With\|mcp.NewTool\|mcp.Description\|mcp.Enum\|mcp.Required'` would work, but it's not in the spec.
  - More problematically: a future tool description COULD contain a DQL keyword in prose (e.g. `mcp.Description("Equals (eq()) filter for ...")`). The grep would false-positive. The exclusion regex needs to be carefully scoped or the spec needs to forbid DQL-keyword usage in descriptions entirely.
- **Evidence:** §6.6.8 line 194; Read of `internal/cli/mcp_tools.go:1-212` confirmed no DQL keywords currently appear in schema descriptions (only mode-enum descriptions like `"public_only|include_private"` use pipe characters; none match the four DQL patterns).
- **Status:** Mitigated.
- **Required revision:** §6.6.8 specify the exclusion mechanism concretely: "`grep -rnE '\\buid\\(|\\beq\\(|\\bfunc:|@filter' internal/cli/mcp_*.go | grep -vE '^\\S+:\\s*mcp\\.(With|NewTool|Required|Description|Enum)\\b'` returns zero matches." (Or: specify that the grep runs against handler-body files separated from `mcp_tools.go` — i.e. handlers move out of `mcp_tools.go` entirely so the grep target excludes the schema file by name.) The choice locks the assumption.

### B7 — DROP_2 row in project PLAN.md says "rebuild on a new branch" but Drop 1 cites artifact_ref `github.com/evanmschultz/hylla@main`; branching ambiguity for the refactor's destination
- **Severity:** major
- **Sketch target:** §11 line 353 ("Hylla self-ingest source: `github.com/evanmschultz/hylla@main`"); project root `PLAN.md` line 22 ("DROP_2 | Hylla SPEC.md (foundational specification for the rebuild on a new branch) | planning")
- **Attack:** project root `PLAN.md` row for DROP_2 (added to PLAN.md after Drop 1's sketch was authored) describes its scope as "foundational specification for the rebuild on a new branch." If the rebuild happens on a separate Git branch (not `main`), then Drop 1's refactor that lands on `main` is potentially **wasted work** — the rebuild branch may not inherit `internal/service/` and may follow a different decomposition. Two scenarios:
  - **(i) Rebuild on a new branch, eventually merged into `main`**: Drop 1's refactor on `main` will conflict with the rebuild branch's structure. Either the rebuild rebases onto `main` (taking `internal/service/` along) or the rebuild's design supersedes Drop 1 entirely (Drop 1 throwaway).
  - **(ii) Rebuild on a new branch, ultimately replacing `main` (force-push)**: Drop 1 is throwaway by design.
  - **(iii) Rebuild = redesign of `main`, no separate branch**: PLAN.md's "on a new branch" wording is loose phrasing for "redesigned architecture," and Drop 1's refactor on `main` IS part of the rebuild trajectory.

  The sketch (Drop 1) doesn't disclose which scenario is intended. The dev-author of `PLAN.md` row 22 introduced the ambiguity AFTER the sketch was authored. Sketch must declare which scenario applies, or the planner subagent will spawn 7 sub-drops on `main` that may be invalidated when the rebuild branch arrives.

  This also intersects `project_hylla_pre_mvp.md` ("rebuild is the design, not a successor; functionality parity is for internal continuity only"): if the rebuild is the design, Drop 1's refactor IS part of the rebuild, NOT a successor to a shipped product — but the "new branch" framing in PLAN.md row 22 invites the reading that Drop 1 (on `main`) and DROP_2 (rebuild on a new branch) are parallel-track, which contradicts the pre-MVP framing.
- **Evidence:** project root `PLAN.md` line 22 quoted above; SKETCH.md §11 line 353 cites `@main`; memory rule `project_hylla_pre_mvp.md`.
- **Status:** Unmitigated.
- **Required revision:** SKETCH.md §1 (Goal) or §11 (References) declare explicitly which branch Drop 1's refactor lives on AND its relationship to DROP_2's rebuild. Recommended phrasing: "Drop 1's refactor lands on `main`. DROP_2 (Hylla SPEC.md) authors a foundational specification document, NOT a separate rebuild branch — the SPEC governs subsequent drops on `main`." OR if the dev DOES intend a separate rebuild branch, document that intent and reconsider whether Drop 1 should ship at all (it may be wasted work). Resolve before the planner subagent is spawned.

### B8 — "was seven" historical reference in §8 lead-in invites reopening §8.6
- **Severity:** nit
- **Sketch target:** §8 line 282 ("Six gating decisions (was seven; §8.6 by-domain split was locked in §2.5 per A4)."); §2.5 line 50
- **Attack:** the §8 lead-in reads "Six gating decisions (was seven; §8.6 by-domain split was locked in §2.5 per A4)." The "was seven" historical note is well-intentioned (audit trail for sketch-QA round 1) but invites the reading that 8.6 is *contingently* locked — i.e. if a stronger argument arrives, it could be unlocked. A purer lock would simply say "Six gating decisions" with no historical reference; the changelog at the top of the sketch already records the §A4 → §2.5 lock event.
- **Evidence:** §8 line 282; sketch changelog line 11 already captures the §A4 lock event.
- **Status:** Accepted (the dev gets to decide whether the historical note helps or hurts; not load-bearing).
- **Required revision:** if the dev wants stronger lock framing, drop the parenthetical: §8 reads "Six gating decisions. (Round-1 §A4 unlocked decision-7 per §2.5 — see changelog.)"

### B9 — `core.MCPInstanceConfig` placement in `internal/core/` is implicit; §6.2 package layout diagram doesn't show it
- **Severity:** minor
- **Sketch target:** §5.1 references `core.MCPInstanceConfig`; §6.2 lines 132-145 layout diagram lists 7 service packages but not `internal/core/`.
- **Attack:** the §5.1 type name `core.MCPInstanceConfig` implies the type lives at `internal/core/mcp_instance_config.go` (or similar). But §6.2's package-layout diagram doesn't include `internal/core/` — only `internal/service/{search,artifact,refs,nav,node,run,ingest}/`. The planner subagent will see "Drop 1 creates 7 new packages" (per §6.7.6) and may not realize Drop 1 ALSO touches `internal/core/`. That's an 8th package touched, which crosses the §5.3 mandate's "more than one package" threshold even more emphatically — but more importantly, it's an unspoken `paths` / `packages` entry that should be in the drop's PLAN.md header.
  - Read of `internal/core/` confirmed it exists at `internal/core/` (Hylla index has many `core.*` symbols). Adding `MCPInstanceConfig` is editing an existing package, not creating a new one — but `internal/core/` is the canonical "domain types" package and adding a placeholder type to it is a touch-point Drop 1 must declare.
- **Evidence:** §5.1 line 121; §6.2 lines 132-145; sketch §6.7.6 says "7 new packages" but §5.1's `core.MCPInstanceConfig` makes it 7 new + 1 touched.
- **Status:** Unmitigated.
- **Required revision:** §6.2 add: "Plus one new file `internal/core/mcp_instance_config.go` defining `MCPInstanceConfig` (per §5.1). The `internal/core` package itself is not new — only this file." §6.7.6 sizing reasoning re-counts: 7 new packages + 1 file added to `internal/core`. The Drop 1 PLAN.md `Paths (expected)` header (already drafted) does not currently list `internal/core/**`; that header must be updated to include it. Per A4, this counts as another "open decision smuggled past the gate" — the existence and shape of `core.MCPInstanceConfig` is locked at sketch time without the dev signing off.

### B10 — Re-attack A1: §6.4.2(b) and (d) say "UNCHANGED" but §6.5.5b/d verify via NEW integration tests; the "unchanged" framing dilutes attention to the test infrastructure cost
- **Severity:** minor
- **Sketch target:** §6.4.2(b) line 164 ("MCP server lifecycle (`StartMCP` / `StopMCP`) — UNCHANGED"); §6.4.2(d) line 166 ("Chat-planner HTTP client — UNCHANGED"); §6.5.5b ("Verified by integration test (6.6.9) that the chat planner connects after refactor"); §6.6.9 line 195 (the integration test)
- **Attack:** §6.4.2 frames (b) and (d) as "UNCHANGED" — production code path doesn't move. But §6.5.5b's verification mechanism is "integration test (6.6.9)," and §6.6.9 explicitly describes that test as new test infrastructure: "spin up TUI in test mode, send a chat-planner-routed query that uses MCP tools (e.g. ask the planner to search the graph), assert response is non-empty + no errors. Confirms HTTP MCP path + chat-planner remain intact."
  - The test is NEW. Existing tests do not exercise this path end-to-end (per round-1 A1 evidence + sketch's own framing). So the "UNCHANGED" claim about the production code is true, but the verification surface is NEW — Drop 1 ships ~100-300 LOC of new integration test infrastructure (TUI test-mode harness + chat-planner mock + assertion plumbing) for one validation.
  - This dilutes attention: a builder reading "UNCHANGED" may de-prioritize 6.5.5b/d when planning their droplet, then discover the test infrastructure cost late. The test-infra cost belongs in §6.7 RiskNotes, not hidden in §6.6 ValidationPlan.
- **Evidence:** §6.4.2(b)(d), §6.5.5b/d, §6.6.9.
- **Status:** Mitigated.
- **Required revision:** §6.7 add RiskNote 6.7.10: "Although §6.4.2(b)+(d) are UNCHANGED in production code, §6.5.5b's verification depends on §6.6.9's NEW integration test (TUI test-mode + chat-planner mock + MCP HTTP probe). Estimate ~150-300 LOC of new test infrastructure. The test-infra droplet must be sequenced (probably first in the cascade, since later droplets need it as a regression catch)."

### B11 — Re-attack A4: §2.5 lock cites "wins on testability + DI" but the alternative-cut analysis is shallow
- **Severity:** nit
- **Sketch target:** §2.5 line 50 ("by-domain wins on testability (each package owns its table-driven test suite + DI), package-level documentation (one role per package), and isolation (a search-package change can't accidentally touch the ingest package). The flat alternative shortens the grep but worsens maintainability.")
- **Attack:** §2.5's case for by-domain rests on three claims: testability, package-level docs, isolation. Each claim is plausible but the alternative-cut analysis isn't exhaustive:
  - "Testability": flat could also use table-driven tests with one big test file. By-domain helps when test fixtures DIFFER across domains; if fixtures are SHARED (one DGraph testcontainer, one schema, one set of seed nodes), by-domain forces fixture duplication or a shared `testutil/` package. The sketch doesn't analyze fixture-sharing cost.
  - "Package-level docs": flat can have one big package docstring listing all roles. By-domain wins if package-level documentation is consumed by external readers; for an internal `internal/service/` package, godoc readers are mostly Hylla devs who already know the structure.
  - "Isolation": a search-package change touching only `internal/service/search/` can't compile-break ingest, true. But if search and ingest both depend on a third package's interface (e.g. `internal/ports/StoragePort`), a port-interface change still touches both. The isolation argument is partial.
  - The flat-package alternative was rejected based on these three pros, but: cost of new package boundaries (7 new `package` declarations, 7 new godoc files, 7 new init paths if any) was not quantified.

  This is not a counterexample that breaks the lock — by-domain is still defensible. But §2.5's argument is one-sided. The lock invites future-builder pressure to reconsider when fixture-sharing cost surfaces in droplet authoring.
- **Evidence:** §2.5 line 50.
- **Status:** Accepted (the lock is OK; the analysis underneath could be richer, but enriching it now risks reopening A4 which already burned a round).
- **Required revision:** none required for the lock itself. Document for future reference.

---

## Re-attack of round-1 unmitigated attacks (A1, A2, A4, A10)

| Round-1 attack | Genuinely closed? | Notes |
|---|---|---|
| **A1 (TUI 4 roles)** | **Yes** — load-bearing concerns addressed. §6.4.2 expanded from one role ("explorer envelope") to four roles (a/b/c/d). §6.5.5 verifies each independently. §6.7.8 acknowledges the four-role attack surface. `tuiService.explorerMCPServer()` deletion is now explicit per §6.4.2(c). New attack B10 on the verification cost is a residual concern, not a re-emergence of A1. |
| **A2 (orthogonality)** | **Mostly** — §5.1 introduces the join-validation framing and lists 4 rules. Round-2 attack B2 finds a 5th rule the list missed (Shadow × Tool list) and B3 notes shadow.merge double-gate isn't enumerated. The framing change ("five orthogonal axes" → "five independent axes with join validation") is correct; the rule list's completeness is the residual gap. A2's load-bearing concern (axes claimed orthogonal aren't) is addressed; the rule list must be completed in subsequent revisions. |
| **A4 (decision smuggling)** | **Yes** — §8.6 moved out of "open decisions" and locked in §2.5. Sketch text in §8 is now "Six gating decisions" with historical note. §6 / §9 already presupposed by-domain split, so the lock removes the smuggling. New attack B9 (`core.MCPInstanceConfig` placement smuggled) is a NEW instance of the same pattern — sketch added a new lock at §5.1/§6.8 without explicit dev sign-off via §8. The pattern recurred; new attack catches it. |
| **A10 (`_BLOCKERS.toml`)** | **Yes** — §6.8 ContextBlocks line 216 added the `_BLOCKERS.toml` constraint per `AGENT_CASCADE_DESIGN.md §2.2`. §6.7.9 added a corresponding RiskNote. Sub-drops touching shared `mcp_*.go` files now have the discipline cue. New attack B4 (sub-drop cut may be wrong axis) doesn't undo A10's closure; it questions whether the sub-drop framework is the right organizing structure given the shared files A10 acknowledges. |

**Summary**: All four round-1 unmitigated attacks are GENUINELY closed in their load-bearing senses. Three round-2 attacks (B2, B4, B9) extend or re-instance the round-1 attack patterns — the patterns are still active, but the specific A1/A2/A4/A10 instances are addressed.

---

## Memory-rule + adjacent-work conflicts

### `feedback_no_v2_naming.md` — clean
- **Grep result**: SKETCH.md contains `v0.46.0` (mark3labs/mcp-go library version — legitimate dependency-version reference, not Hylla concept-versioning), `dgraph_v25.dql` (DGraph v25 schema file path — DGraph project's own version naming, file path), `_R2` (round-suffix per WORKFLOW.md naming convention — round numbering, not version naming), and round-1 falsification verdict footnotes that reference itself as "v1, 2026-05-09" but that's in `SKETCH_QA_FALSIFICATION.md` (round-1 file, not under review).
- **No "v2" Hylla concept-version naming detected**: no "Drop 1 v2," no "service-layer v2," no "MCP v2," no "graph_edit v2." The orchestrator's mid-revision grep + edit caught all instances. **Clean.**

### `project_hylla_pre_mvp.md` — clean
- **Sketch framing**: §6.1 says "Pure refactor. No behavior change." "Behavior change" here is about LOCAL test invariants (existing tests pass post-extraction) per §6.6.1, not shipped-product behavior. The 5-drop arc explicitly builds toward stdio MCP for orchestrator (Tillsyn-first) adoption — that IS the rebuild trajectory, not a successor pattern. **No shipped-product framing detected.** Clean.

### DROP_2 branching ambiguity — UNCLEAN (Attack B7 above)
- **Project PLAN.md row 22**: "Hylla SPEC.md (foundational specification for the rebuild on a new branch)". The "on a new branch" wording introduces ambiguity about whether Drop 1 (on `main`) and DROP_2 (on a "new branch") are sequential or parallel-track work. Sketch §1 / §11 don't disclose Drop 1's branch. **Attack B7 above flags this as Unmitigated.**

### `feedback_tillsyn_enforces_templates.md` — N/A
- Sketch is on the Hylla side; Tillsyn-template adoption is Tillsyn's responsibility per §3.2 / §3.4. Not a Hylla-side concern for this drop.

---

## Summary

- **Unmitigated (5)**: B1 (`MCPInstanceConfig` type-shape under-specified), B2 (Shadow × Tool list missing join rule), B4 (sub-drop cut may be wrong axis), B7 (DROP_2 branching ambiguity), B9 (`core.MCPInstanceConfig` placement smuggled).
- **Mitigated (4)**: B3, B5, B6, B10.
- **Accepted (2)**: B8, B11.

**Verdict: fail.** Five Unmitigated attacks land at minor-to-major severity. B1, B4, B7, B9 are major-severity load-bearing decisions that affect the planner subagent's decomposition. B2 is a minor-but-completes-the-rule-list gap. **All five must be addressed before the planner subagent is spawned for Phase 1.2.**

Round-1 unmitigated attacks A1/A2/A4/A10 are genuinely closed, so the round-1 → round-2 transition is real progress. Round 3 should be tractable: 5 Unmitigated round-2 attacks are each surgically scoped — most are 1-3 line edits to §5.1 / §6.2 / §6.7.6 / §6.8 / §11. B4 (sub-drop cut) is the architecturally heaviest revision; B7 (branching ambiguity) needs a dev decision before the sketch can resolve it.

---

## Hylla Feedback

Per `CLAUDE.md` § "Code Understanding Rules," recording every Hylla MCP miss that forced a fallback.

- **Query**: `hylla_search_keyword(query="explorerMCPServer", artifact_ref=hylla@main, fields=["content"], visibility_mode=include_private)`.
  - **Result**: HIT on first try. `tuiService.explorerMCPServer` returned with file_path + parent_id + docstring. **Round-1 miss is now fixed** — round-1 Hylla Feedback noted that bare-name keyword search on private symbols missed; round-2 confirms the issue is resolved (snapshot 3 indexes private free-funcs and private methods consistently).
  - **Worked via**: first-try hit. No fallback needed.
  - **Suggestion**: none — fix landed.

- **Query**: `hylla_search_keyword(query="invokeExplorerTool", artifact_ref=hylla@main, fields=["content"], visibility_mode=include_private)`.
  - **Result**: HIT on first try. Returned 7 results — `tuiService.SearchGraph`, `ArtifactList`, `NodeFull`, `ArtifactOverview`, `RefsFind`, `GraphNav` (all method-callers), and `invokeExplorerTool` itself (private free function). **Round-1 miss fixed.**
  - **Worked via**: first-try hit.
  - **Suggestion**: none.

- **Query**: `hylla_refs_find(node_id=tuiService.explorerMCPServer, direction=inbound, traversal_scope=global)`.
  - **Result**: HIT — returned 6 inbound callers (the 6 `tuiService` explorer methods). Confirmed no test-fixture or branch-only-feature callers. Used to verify §6.5.5c's deletion grep AC scope.
  - **Worked via**: first-try hit. Excellent for caller blast-radius checks.
  - **Suggestion**: none — graph-walk after foothold remains the strongest Hylla pattern.

- **Query**: `hylla_search_keyword(query="MCPInstanceConfig", artifact_ref=hylla@main, fields=["content"], visibility_mode=include_private)`.
  - **Result**: 0 results — confirmed type doesn't exist yet. **Negative-confirmation worked correctly.**
  - **Worked via**: first-try (negative).
  - **Suggestion**: none.

- **Query**: `hylla_search_keyword(query="mcpOptions", artifact_ref=hylla@main, fields=["content"], visibility_mode=include_private)`.
  - **Result**: 5 hits but none were `mcpOptions` itself — returned `mcpServer.streamableHTTPServer`, `resolveMCPConfigSelection`, `planFromSelections`, `tuiService.StartMCP`, `buildMCPArgs`. Hylla's keyword-matching across MCP-namespace symbols was loose — query intent was "the type `mcpOptions`," result was "anything in the MCP namespace."
  - **Worked via**: not directly needed for this round; flagged.
  - **Suggestion**: when `id_search_mode=tail_symbol` and the query is exactly a likely tail-symbol (`mcpOptions`), prefer exact-tail-symbol match before fuzzy keyword scoring. Current behavior treats `mcpOptions` as a substring across the MCP namespace; a `id_search_mode=tail_symbol` mode would benefit from exact-tail-first scoring.

- **Bash sandbox denials**: Bash `grep` invocations were denied this round (3 attempts: v2-pattern grep, explorerMCPServer-callers grep, recursive grep). Worked around via Hylla `hylla_search_keyword` + `hylla_refs_find` + Read on specific files. The fallback path (Hylla → Read) suffices for sketch-QA-falsification tasks but would be slower for raw-text searches across many files. **Hylla's coverage of this round's needs was complete; no actual Hylla miss occurred.** The denial was an environment artifact, not a Hylla gap.

No other misses. Round-1's three Hylla misses (private-symbol bare-name keyword search) are all resolved at snapshot 3.
