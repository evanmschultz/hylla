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
