# Drop 1 — PLAN-QA Falsification — Round 1

**Verdict:** fail
**Reviewed plan:** PLAN.md Planner section + Notes (post-L1-planner-spawn, 2026-05-09)

## Counterexamples + attacks

### A1 — Phase 1 "disjoint compile units" claim is broken by shared private helpers in `internal/cli`

- **Severity:** blocker
- **PLAN.md target:** §Planner `Phase split` paragraph (line 24); §Notes N.1 lines 122-128 (γ rationale: "disjoint compile units"); §Notes N.2 (pure-additive invariant)
- **Attack:** PLAN.md repeatedly claims Phase 1 sub-drops 1.1-1.7 are "pure-additive" and write to "disjoint compile units" so they can run "fully in parallel" with no `blocked_by`. This rests on the assumption that each `internal/service/<domain>/` package can be authored in isolation without touching anything in `internal/cli`. Hylla's actual code disproves this: the handler logic that PLAN.md is asking the sub-planners to extract calls **shared `internal/cli`-private helpers** that several sub-drops will need at the same time:
  - `stringField(node map[string]any, key string) string` — defined `internal/cli/mcp_nav.go:127-138`. Callers verified via Hylla `hylla_node_full`: `dedupeGraphNav` in `mcp_nav.go` (sub-drop 1.4 territory) AND `referenceItemFromNode` in `mcp_refs.go` (sub-drop 1.3 territory). Sub-drops 1.3 and 1.4 will both want this helper inside their new service packages.
  - `boolField` — defined `internal/cli/mcp_nav.go:141-155`. Callers: `dedupeGraphNav` (mcp_nav.go). Strictly nav-only today, but the same shape generalizes; if 1.3 (refs) extracts and writes any boolean field decode it will reach for the same helper.
  - `parseScopedRepoRef` — defined `internal/cli/mcp_tools.go`. Verified callers via Hylla `hylla_node_full`: **eleven** distinct handler methods spanning mcp_tools.go (handleSearch / handleKeywordSearch / handleVectorSearch / handleDQLQuery / handleFindReferences / handleGraphNav / handleNodeFull / handleRepoMetadata / handleRepoOverview / handleRunGet / handleRunList) PLUS `tuiService.SearchGraph` (in `tui_adapter.go`) PLUS `resolveOptionalHistoryArtifactRef` (in `history.go`). This is the canonical scope-resolution helper SKETCH §4.6 names ("enforced at three layers"). Every Phase 1 sub-drop except possibly 1.7 (ingest) needs equivalent scope handling inside its new service package.
  - `parseOptionalRepoRef` (mcp_tools.go) → `parseArtifactRef` (mcp_queries.go) — transitive dependency chain that sub-drop 1.1 (search), 1.2 (artifact), 1.3 (refs), 1.4 (nav), 1.5 (node), 1.6 (run) all touch indirectly.

  PLAN.md Notes N.7.a anticipates "sub-planner discipline drift" (a sub-planner deciding to delete moved-out functions) but does NOT identify the foundational problem: there is no shared utility package on the service side today, and Phase 1 sub-drops need one. Three options, each of which violates a different N.1 / N.2 claim:
  - **(i) Duplicate the helper into each new service package.** Six near-identical copies of `parseScopedRepoRef` is a DRY violation that Drop 1's "pure refactor" framing forbids by reasonable reading and that Phase 2 (1.8) will trip over when handler bodies call into multiple services that each carry their own private copy.
  - **(ii) Create a new `internal/service/scope/` (or `internal/core/scope/`) package as part of Phase 1.** This package then becomes a *de facto* upstream dependency of 1.1, 1.2, 1.3, 1.4, 1.5, 1.6 — i.e. an eighth Phase 1 sub-drop that all six "parallel" sub-drops `blocked_by`. Phase 1 stops being parallel-of-7 and becomes 1-then-6. PLAN.md does not name this sub-drop or its blocker shape.
  - **(iii) Leave the helper in `internal/cli` and import `internal/cli` from `internal/service/...`.** Forbidden by Hylla's hexagonal-architecture rule (`CLAUDE.md` § Hexagonal architecture, interface-first boundaries) and by SKETCH §6.3.3 ("Dependencies via `internal/ports/` interfaces") — services cannot depend on `internal/cli`.

  Whichever option a sub-planner picks at L2, it's a load-bearing decision that the L1 planner has elided. Right now sub-drop 1.1's L2 planner could pick (i), 1.3's could pick (ii), 1.4's could pick (iii) — and Phase 2's 1.8 inherits a mess.
- **Evidence:**
  - `internal/cli/mcp_nav.go:127-138` (stringField definition)
  - `internal/cli/mcp_nav.go:141-155` (boolField definition)
  - `internal/cli/mcp_refs.go:97-108` (referenceItemFromNode calls stringField)
  - Hylla `hylla_node_full` for `internal/cli/stringField` — callers: `dedupeGraphNav` (mcp_nav.go), `referenceItemFromNode` (mcp_refs.go).
  - Hylla `hylla_node_full` for `internal/cli/parseScopedRepoRef` — eleven `mcpServer.handle*` methods + `tuiService.SearchGraph` + `resolveOptionalHistoryArtifactRef`.
  - Hylla `hylla_node_full` for `internal/cli/parseOptionalRepoRef` — calls `parseArtifactRef` in `mcp_queries.go`.
  - SKETCH §4.6 lines 137 — explicitly notes the three-layer scope enforcement (`parseScopedRepoRef` + `resolveScopedRepoRef`) and flags it as a Hylla-search miss "Phase 1 planner spot-check: the four scope-helper function names are package-private; sketch-QA-proof flagged them as Hylla-search misses; planner verifies during droplet authoring." The L1 planner did not perform this verification and did not surface the consequence.
  - SKETCH §6.3.3, `CLAUDE.md` § Go Development Rules / Structure + Style — service packages depend on `internal/ports/`, not `internal/cli`.
- **Status:** Unmitigated
- **Required revision (if unmitigated):** PLAN.md must add an explicit Phase 1 prerequisite — either a new sub-drop 1.0 (`service/scope/` shared package containing `ParseScopedRepoRef`, `ParseOptionalRepoRef`, `stringField`, `boolField`, etc.) that 1.1-1.6 are all `blocked_by`, OR an explicit decision recorded in Notes that each service package duplicates these helpers (with a Phase 2 follow-up to consolidate). Either way, the "parallel width = 7 / disjoint compile units" claim in N.1 has to be revised — it's currently false.

### A2 — Sub-drop 1.3 (refs) and 1.4 (nav) have undeclared `paths` for `mcp_refs.go` and `mcp_nav.go`

- **Severity:** major
- **PLAN.md target:** §Planner sub-drop 1.3 line 53; sub-drop 1.4 line 61; sub-drop 1.8 line 97
- **Attack:** Sub-drop 1.3 says it extracts `refs.find` from `internal/cli/mcp_queries.go` and 1.4 says it extracts `graph.nav` from `internal/cli/mcp_logical_traversal.go`. But the actual current code has dedicated helper files:
  - `internal/cli/mcp_refs.go` (121 lines) — contains `referenceItem` struct, `referencesDedupe`, `findReferencesPayload`, `decodeFindReferencesPayload`, `flattenFindReferences`, `referenceItemFromNode`, `referenceItemKey`, `defaultReferenceTraversalScope`. ALL of this is part of the refs.find handler chain.
  - `internal/cli/mcp_nav.go` (155 lines) — contains `graphNavItem`, `graphNavDedupe`, `dedupeGraphNav`, `graphNavKey`, `graphNavPayload`, `decodeGraphNavPayload`, `stringField`, `boolField`. ALL of this is part of the graph.nav handler chain.

  Neither file appears in any sub-drop's `Paths (expected)` line. Sub-drop 1.8's paths list (`mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go`) also omits `mcp_refs.go` and `mcp_nav.go`. So either:
  - (a) These files don't get rewired in Phase 2 — sub-drop 1.8 leaves dead/duplicate code in the package, contradicting SKETCH §6.5.4 ("No MCP handler in `internal/cli/mcp_*.go` contains DQL string literals, post-query filter logic, or DQL response normalization"). `mcp_refs.go`'s `flattenFindReferences` IS post-query response normalization — it would have to either move into `internal/service/refs/` (1.3's territory) or be deleted by 1.8.
  - (b) The sub-planners at L2 for 1.3, 1.4, and/or 1.8 have to discover this themselves and silently expand their paths beyond what PLAN.md declares. PLAN.md is supposed to be the upstream contract for `paths`/`packages` per `AGENT_CASCADE_DESIGN.md §2.2`; if the sub-planner has to fix the path list itself then PLAN.md is failing its job at L1.
- **Evidence:**
  - `internal/cli/mcp_refs.go` — full file 121 lines; contains 8 type/function blocks all in the refs.find handler chain.
  - `internal/cli/mcp_nav.go` — full file 155 lines; contains 8 type/function blocks all in the graph.nav handler chain plus the shared `stringField`/`boolField` (see A1).
  - PLAN.md line 53 (1.3 paths) — only `internal/service/refs/**`.
  - PLAN.md line 61 (1.4 paths) — only `internal/service/nav/**`.
  - PLAN.md line 97 (1.8 paths) — `mcp_tools.go`, `mcp_search.go`, `mcp_queries.go`, `mcp_logical_traversal.go`, `mcp_ingest.go` only.
  - SKETCH §4.13 line 144 — line totals enumerated only `mcp_tools.go` (1817), `mcp_search.go` (564), `mcp_queries.go` (697), `mcp_logical_traversal.go` (669), `mcp_ingest.go` (977) totalling ~4724 lines. Adding `mcp_refs.go` (121) + `mcp_nav.go` (155) bumps total surface to ~4969 lines. SKETCH §6.7.6 also propagates the 4724 number when motivating cut γ.
- **Status:** Unmitigated
- **Required revision (if unmitigated):** Add `internal/cli/mcp_refs.go` to sub-drop 1.3's paths (Phase 1: read-only reference for the extraction; Phase 2: deletion). Add `internal/cli/mcp_nav.go` to sub-drop 1.4's paths likewise. Add both files explicitly to sub-drop 1.8's paths so the handler-rewire pass owns the deletion. Update SKETCH §4.13 / §6.7.6 line counts (~4724 → ~4969) — or leave the SKETCH (already converged) but note the discrepancy in PLAN.md Notes. Surface `mcp_nav.go`'s `stringField`/`boolField` as the canonical example of A1's shared-helper problem.

### A3 — Sub-drop 1.10's optional path bullet violates the "explicit `paths`" contract

- **Severity:** major
- **PLAN.md target:** §Planner sub-drop 1.10 line 115; SKETCH §6.4.3 line 219
- **Attack:** Sub-drop 1.10's `Paths (expected)` line says: "`internal/cli/inspect.go`, `internal/cli/update.go`, and their `_test.go` companions. **Possibly also `internal/cli/update_tui_adapter.go` and `internal/cli/inspect_runtime_sync.go` if the sub-planner finds parallel arg-handling there (sub-planner's call after reading the actual code)**." This makes PLAN.md `paths` advisory rather than authoritative. `AGENT_CASCADE_DESIGN.md §2.2` requires explicit `paths` so siblings sharing files can be detected — leaving the sub-planner to expand paths means a same-package contention check at L1 cannot run. `inspect_runtime_sync.go` and `update_tui_adapter.go` are real files (20k and 16k respectively) that exist today; if they contain parallel arg-handling per SKETCH §4.11's duplication concern, they MUST be in 1.10's path list at L1, not deferred to L2 sub-planner discretion. (Same problem applies in milder form to 1.9's `internal/cli/tui/` line.)
- **Evidence:**
  - PLAN.md line 115 (sub-drop 1.10 paths) — explicit "Possibly also..." escape hatch.
  - PLAN.md line 106 (sub-drop 1.9 paths) — same shape: "Possibly small helper files under `internal/cli/tui/` if the sub-planner judges...".
  - `internal/cli/inspect_runtime_sync.go` (20k) and `internal/cli/update_tui_adapter.go` (16k) exist on disk per `ls`. SKETCH §4.11 line 142 says CLI inspect ↔ MCP `hylla.ingest` "both drive `internal/ingest/pipeline/Runner` but maintain SEPARATE arg-parsing / orchestration layers."
  - `AGENT_CASCADE_DESIGN.md §2.2` (per SKETCH §6.7.9) — droplets sharing a package MUST have explicit `blocked_by`; sibling-overlap detection requires explicit `paths`.
- **Status:** Unmitigated
- **Required revision (if unmitigated):** Resolve the "possibly" hedge before the planner exits. Either the L1 planner reads `inspect_runtime_sync.go` and `update_tui_adapter.go` itself and includes them in 1.10's path list (with appropriate `Blocked by:` adjustment if any sibling shares them), OR PLAN.md states explicitly that 1.10 owns the entire `internal/cli` ingest-call-site surface and lists every file under that surface. Same fix for 1.9.

### A4 — Sub-drop 1.10 is missing its self-blocker on shared-package contention with 1.9

- **Severity:** minor (behavior already handled by chain semantics; declarative fidelity issue)
- **PLAN.md target:** §Planner sub-drop 1.10 line 117 `Blocked by: 1.7, 1.8, 1.9`; `_BLOCKERS.toml` lines 23-26
- **Attack:** Both 1.9 and 1.10 modify `internal/cli/tui_adapter.go` *(1.9)* and `internal/cli/inspect.go`/`update.go` *(1.10)*. They share the `internal/cli` package, not the same files. The current chain (1.10 `blocked_by` 1.9) does serialize them, so the §2.2 rule is satisfied **transitively**. But PLAN.md sub-drop 1.10's blocker reason should explicitly cite "shares `internal/cli` package with 1.9 per §2.2" — and `_BLOCKERS.toml` line 26 does say exactly that. So this is a documentation-fidelity nit, not a runtime hazard. Calling it out so a later QA round doesn't rediscover it.
- **Evidence:** PLAN.md line 117; `_BLOCKERS.toml` line 26 ("shares internal/cli package with 1.8 + 1.9 so serializes after both per §2.2") — TOML phrasing already correct.
- **Status:** Mitigated (TOML reason is correct; PLAN.md row 1.10's prose doesn't restate it but the chain is intact).

### A5 — Phase 2 ordering 1.8 → 1.9 → 1.10 is brittle to extraction-gap discoveries (N.7.d acknowledged but unblocked)

- **Severity:** minor
- **PLAN.md target:** §Notes N.7.d line 163; §Planner sub-drop 1.8 row
- **Attack:** N.7.d already acknowledges the risk: "If 1.8 finds an extraction gap (a service is missing a method that a handler needs), it bounces back to the relevant Phase 1 sub-drop." The mitigation is "1.8's L2 planner must attack the service surface completeness against the actual handler call sites BEFORE its builder phase starts." That mitigation is purely procedural and depends on the L2 planner doing the right thing. A more defensible plan would add a sentinel sub-drop or a sentinel acceptance criterion at 1.8's row directly: "Before 1.8 enters builder, list every public method on each `internal/service/<domain>/Service` and confirm each handler in `mcp_*.go` has a corresponding service method." Without this, 1.8's L2 planner could simply not run that check and the bounce-back consumes wall-time that γ's parallelism was supposed to save.
- **Evidence:** PLAN.md N.7.d line 163; PLAN.md sub-drop 1.8 line 92 — no sentinel AC about service-surface-completeness on the row itself.
- **Status:** Accepted (recorded as planning hygiene; not a blocker — the procedural mitigation in N.7.d does cover the case if the L2 planner brief in N.6 carries it forward; just less defensive than it could be).

### A6 — Cut-choice rationale is sound; α / β counterexamples don't land

- **Severity:** —
- **PLAN.md target:** §Planner cut explanation line 20; §Notes N.1 lines 122-128
- **Attack:** Required-attack 4 (cut choice). Steel-man both alternatives:
  - **α (7 sub-drops, one per service package, fully serialized via _BLOCKERS.toml):** lower bookkeeping but EVERY sub-drop edits `internal/cli/mcp_tools.go` to register a new service. Effective parallel width = 1, total wall-time = sum of all sub-drops. Only beats γ if Phase 1's per-package extraction is so cheap that the serialized rewire cost dominates — but SKETCH §4.13 shows handler files of 564-977 lines per service domain. Extraction is not cheap. γ wins.
  - **β (5 sub-drops by source file):** even worse — each sub-drop does the full extract+rewire on one source file, and all 5 share `internal/cli`. Effective parallel width = 1, AND each sub-drop's footprint includes BOTH the new service package AND the old handler file rewire. γ's clean phase split avoids this bundling.

  γ's two-phase claim is actually valid IF A1 is fixed (the shared-helper foundation). γ's parallelism advantage is exactly conditional on that fix.
- **Evidence:** PLAN.md §Planner explanation; SKETCH §6.7.6 lines 257-261; SKETCH §4.13 line counts.
- **Status:** Mitigated (cut choice survives steel-manning; but its parallelism claim is contingent on A1 being addressed).

### A7 — Sub-drop count: 10 sub-drops is well-shaped, not over-decomposed

- **Severity:** —
- **PLAN.md target:** §Planner line 27
- **Attack:** Required-attack 13 (sub-drop count). 10 is right at the edge of `AGENT_CASCADE_DESIGN.md §5.3`'s "more than ~10 droplets" threshold (note: sub-drops, not droplets — each sub-drop emits its own droplets at L2). 1.5 (service/node) and 1.6 (service/run) are individually small but distinct domains — node is "node.full"; run is "run.list" + "run.get". Merging would force one sub-drop to define two unrelated typed surfaces (NodeFullResponse vs RunListResponse). Per SKETCH §6.3.4 ("One responsibility per package"), the merge would create a 2-responsibility package. Reject the merge.
- **Evidence:** PLAN.md line 27; SKETCH §6.3.4 line 208.
- **Status:** Mitigated (sub-drop count survives attack).

### A8 — Sub-drop 1.7 (ingest) has hidden upstream coupling that makes it only weakly parallel with 1.1-1.6

- **Severity:** minor (advisory)
- **PLAN.md target:** §Planner sub-drop 1.7 line 83
- **Attack:** 1.7 is described as parallel with 1.1-1.6 because its `paths` are `internal/service/ingest/**`. But 1.7's scope explicitly says: "Extract shared ingest-orchestration logic that today lives in `internal/cli/mcp_ingest.go` (977 lines) AND in the parallel arg-handling path in `internal/cli/inspect.go` / `internal/cli/update.go` (the SKETCH §4.11 duplication). Define one typed service surface that both call sites can adopt in Phase 2." The duplication-merge is a substantively harder design problem than the read-side service extractions in 1.1-1.6, because it has to land on a typed surface that satisfies BOTH the MCP `hylla.ingest` argv shape AND the CLI `inspect` / `update` flag shape. If 1.7 chooses a typed surface that 1.10 later finds doesn't fit `runInspect`/`runUpdate`, 1.10 bounces back to 1.7. This adds risk to the strict 1.7 → 1.10 chain (1.10's `blocked_by` includes 1.7). Not a planning bug — a real risk worth surfacing in N.7.
- **Evidence:** PLAN.md sub-drop 1.7 line 87; PLAN.md sub-drop 1.10 line 117; SKETCH §4.11 line 142, §6.7.2 line 253.
- **Status:** Accepted (the risk is real; SKETCH §6.7.2 already flags it; N.7 could explicitly carry it forward as N.7.e but the mitigation already exists at SKETCH level).

### A9 — TUI four-role (§6.4.2) coverage by 1.9 is complete — no counterexample

- **Severity:** —
- **PLAN.md target:** §Planner sub-drop 1.9 line 105
- **Attack:** Required-attack 10. Per-role check:
  - (a) Explorer screens REWIRE — covered ("Replace `invokeExplorerTool` envelope round-trips...").
  - (b) StartMCP/StopMCP UNCHANGED — covered ("Leave `StartMCP` / `StopMCP` / `App.startDefaultMCPWithAutoPort` UNCHANGED per §6.4.2b").
  - (c) `explorerMCPServer()` DELETE — covered ("Delete `tuiService.explorerMCPServer()` per §6.4.2c").
  - (d) Chat-planner HTTP client UNCHANGED — covered ("Leave `mcpclient.NewStreamableHttpClient` / `runMCPToolLoop` (chat-planner HTTP path) UNCHANGED per §6.4.2d").
  All four are explicit. ACs 6.5.5a-d closed by 1.9.
- **Evidence:** PLAN.md sub-drop 1.9 lines 105-108; SKETCH §6.4.2 lines 214-218.
- **Status:** Mitigated (no counterexample).

### A10 — §8 LOCKED leak check: clean

- **Severity:** —
- **PLAN.md target:** PLAN.md whole file
- **Attack:** Required-attack 12. Searched PLAN.md for §8 terms (tier names `scoped-read`/`scoped-edit`/`full`, transport flags `--transport=stdio`/`streamablehttp`, scope flags `--scope-*`, mutation tools `graph_edit.*`, env vars `HYLLA_*`). Zero matches. PLAN.md correctly stays Drop-1-scoped (pure refactor, no axis introduction).
- **Evidence:** Read of PLAN.md (16k); no §8 terms appear.
- **Status:** Mitigated.

### A11 — §6.7.5 schema-frozen invariant is preserved by sub-drop 1.8

- **Severity:** —
- **PLAN.md target:** §Planner sub-drop 1.8 line 96
- **Attack:** Required-attack 9. PLAN.md 1.8 says: "Schema declarations (option-builders) at `mcp_tools.go:19-212` stay unchanged (per SKETCH §6.4.1, §6.5.4, §6.7.5)." Explicit, cite-backed. Notes N.4 reinforces. ✓
- **Evidence:** PLAN.md sub-drop 1.8 line 96; PLAN.md N.4 lines 139-141; SKETCH §6.7.5 line 256.
- **Status:** Mitigated.

### A12 — Behavior-change invariant (N.3) carried forward

- **Severity:** —
- **PLAN.md target:** §Notes N.3 lines 135-137
- **Attack:** N.3 explicitly forbids behavior change in Drop 1 and names the highest-risk drift points (DQL builder extraction, `mcp_ingest.go` arg-handling merge). Each sub-drop's plan-QA inherits this attack obligation. Acceptable.
- **Evidence:** PLAN.md N.3 lines 135-137; SKETCH §6.1, §6.5, §6.8.
- **Status:** Mitigated.

### A13 — Notes N.7 risks completeness

- **Severity:** minor
- **PLAN.md target:** §Notes N.7 lines 158-163
- **Attack:** Required-attack 14. N.7 enumerates four risks (a-d). The shared-helper problem (A1 above) is not listed — N.7.a covers "sub-planner discipline drift" but discipline drift means "while I'm here let me delete the function" which is a Phase 1→Phase 1 leak, not the foundational A1 issue (a Phase 1 sub-drop NEEDS a helper that has no canonical home yet). N.7 should add an explicit risk row covering shared scope helpers.
- **Evidence:** PLAN.md N.7 lines 158-163; A1 above.
- **Status:** Unmitigated (subsumed by A1's required revision — adding the new sub-drop or the duplicate-and-consolidate decision automatically updates N.7).

### A14 — `mage check` includes `mage ui:golden` / `mage ui:vhs` — N.7 should size TUI golden churn

- **Severity:** minor
- **PLAN.md target:** §Planner sub-drop 1.9; §Notes N.7
- **Attack:** SKETCH §6.7.7 line 262 says `mage check` runs `mage ui:golden` and `mage ui:vhs` (with a planner spot-check obligation: "Phase 1 planner spot-check: confirm via `mage -l` and the magefile's `Check` target"). PLAN.md does NOT show this spot-check was performed. If `mage check` does NOT include the UI targets, sub-drop 1.9's TUI rewire might silently break a golden flow that only `mage ui:golden` would catch. Either: (a) the L1 planner verifies that `mage check` covers UI goldens and records that fact, or (b) PLAN.md adds explicit `mage ui:golden` to sub-drop 1.9's verification list.
- **Evidence:** SKETCH §6.7.7 line 262 — explicit planner spot-check obligation. PLAN.md does not show evidence the check was performed.
- **Status:** Unmitigated
- **Required revision (if unmitigated):** Either add a one-liner in PLAN.md Notes confirming `mage check` includes `ui:golden` (with `mage -l` evidence), or add an explicit `mage ui:golden` step to sub-drop 1.9's row.

### A15 — Cycles in `blocked_by`: none

- **Severity:** —
- **PLAN.md target:** all sub-drop `Blocked by:` lines
- **Attack:** Required-attack 2 (cycles). Walked the graph:
  - 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7 — no blockers.
  - 1.8 — `blocked_by 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7`.
  - 1.9 — `blocked_by 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.8`. (Note: missing 1.7, but that's correct — 1.9 is read-only TUI explorer rewire, doesn't need ingest service. SKETCH §6.4.2a enumerates only the six explorer tools.)
  - 1.10 — `blocked_by 1.7, 1.8, 1.9`.
  No cycles. DAG.
- **Evidence:** PLAN.md sub-drop rows; `_BLOCKERS.toml` rows 13-26.
- **Status:** Mitigated.

### A16 — `_BLOCKERS.toml` ↔ PLAN.md drift: clean

- **Severity:** —
- **PLAN.md target:** all sub-drop rows; `_BLOCKERS.toml`
- **Attack:** Required-attack 3 (drift). Walked each `[[blockers]]` against its PLAN.md row:
  - 1.8: TOML `["1.1","1.2","1.3","1.4","1.5","1.6","1.7"]` ↔ PLAN.md `1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7`. ✓
  - 1.9: TOML `["1.1","1.2","1.3","1.4","1.5","1.6","1.8"]` ↔ PLAN.md `1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.8`. ✓
  - 1.10: TOML `["1.7","1.8","1.9"]` ↔ PLAN.md `1.7, 1.8, 1.9`. ✓
  Phase 1 sub-drops have no `[[blockers]]` entry, matching their `Blocked by: —` PLAN.md rows. TOML comments correctly explain. No drift.
- **Evidence:** PLAN.md sub-drop rows; `_BLOCKERS.toml` rows 13-26.
- **Status:** Mitigated.

## Required-attack-family results

| Required attack | Result | Notes |
|---|---|---|
| Missing `blocked_by` between shared-file/package siblings | A1, A2, A4 | A1 is the dominant counterexample: Phase 1 sub-drops 1.1-1.6 share private `internal/cli` helpers (`stringField`, `boolField`, `parseScopedRepoRef`, `parseOptionalRepoRef`) that have no upstream home. A2 surfaces specifically that `mcp_refs.go` and `mcp_nav.go` are absent from sub-drop paths. A4 is a doc-fidelity nit on 1.10's blocker reason (TOML is correct). |
| Cycles in `blocked_by` | A15 mitigated | DAG, no cycles. |
| `_BLOCKERS.toml` / PLAN.md drift | A16 mitigated | All three Phase 2 entries match. |
| Cut choice (γ over α/β) | A6 mitigated | Cut choice survives steel-man; parallelism claim is contingent on A1 being fixed. |
| Sub-drop scope creep / under-scoping | A7 mitigated | 10 sub-drops survives sizing attack; 1.5 / 1.6 are distinct responsibilities. |
| Hidden cross-sub-drop dependencies | A1 unmitigated | The shared-helper problem is exactly this attack family landing. |
| AC coverage gaps | A9, A14 | A9 (six.5.5a-d) mitigated; A14 (UI goldens / mage check transitivity) unmitigated. |
| Phase 2 ordering attack | A5 accepted | Strict chain documented; mitigation procedural. |
| §6.7.5 schema-frozen invariant | A11 mitigated | Explicit in sub-drop 1.8. |
| §6.4.2 four TUI roles | A9 mitigated | All four covered by sub-drop 1.9. |
| `pure-additive` Phase 1 attack | A1 unmitigated | Parallelism claim conditional on shared-helper resolution. |
| §8 LOCKED inputs leak | A10 mitigated | Clean. |
| Sub-drop count attack | A7 mitigated | 10 is right-sized given the cut. |
| Notes section completeness | A13 unmitigated | N.7 missing the shared-helper risk; subsumed by A1. |

## Hylla Feedback

Hylla's `hylla_node_full` was the load-bearing tool for A1 and A2 — caller-set lookup for `stringField`, `boolField`, `parseScopedRepoRef`, `parseOptionalRepoRef` immediately surfaced the cross-file / cross-sub-drop coupling that PLAN.md elided. Two minor frictions:

- **Query**: `hylla_search_keyword query="handleRefsFind handleNavQuery handleArtifactOverview" fields=["content"]`. **Missed because**: keyword search returned zero results despite these symbol names appearing literally in `mcp_tools.go`. Suspect: keyword index isn't tokenizing on internal-camelCase symbols when the query packs three together. **Worked via**: `hylla_node_full` on `internal/cli/parseScopedRepoRef` then walking the `callers` array — gave eleven handler methods directly. **Suggestion**: handle compound camelCase queries by AND-of-tokens or fall back to per-token. Today users have to query a related node and walk callers.
- **Query**: `hylla_search_keyword query="stringField" fields=["content"]`. **Missed because**: zero hits despite `stringField` being a private function defined in `mcp_nav.go` and called twice. Possibly the visibility filter (`visibility_mode: public_only` default) drops private functions from keyword content searches. **Worked via**: `hylla_node_full` directly with the fully-qualified ID. **Suggestion**: even with `public_only`, content keyword matches against private-function call sites ought to surface (the call site is in a public function, the matched string is in that function's body).

Otherwise Hylla's `hylla_node_full` carried this review — cleanly returned `callers`, `code.depends_on`, `content`, and `file_path` for every helper queried.
