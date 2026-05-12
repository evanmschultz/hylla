# DROP_2 — Closeout

- **Closed:** 2026-05-11
- **Final commit:** `docs(drop-2): closeout, advance plan` (this commit)
- **CI run:** N/A — no Go code changes in this drop; SPEC.md + workflow/drops/DROP_2_HYLLA_SPEC/** are markdown-only. `git status` clean of `.go` modifications confirms scope.

Hylla currently runs **lean closeout** (single orch, only two aggregations: refinements + Hylla feedback). Ledger and wiki rollups are deferred.

**Failures retention.** Every QA round, every builder round, every plan revision stays in tree. Nothing `git rm`-d.

## What the drop produced

- `SPEC.md` at project root — 904 lines, 12 sections — the foundational contracts-and-surfaces specification for the Hylla rebuild on a new branch. R3 reframe absorbed the dev's "concepts as contracts, clean-slate implementations" correction.
- Three research deliverables: `RESEARCH_HYLLA_INVENTORY.md` (+ `_CLI.md` / `_CONFIG.md` sub-files), `RESEARCH_VISION_DISTILLATION.md`, `RESEARCH_CONSUMER_CONTRACTS.md`.
- Three strict-verification follow-up files: `RESEARCH_HYLLA_VERIFICATION.md` (12/15 confirmed, 3 drifts surfaced + fixed), `RESEARCH_FE_STIL_VERIFICATION.md` (15/15 confirmed), `RESEARCH_TA_MARKDOWN.md` (strict-verified after one fabrication caught).
- Two plan-QA rounds (proof + falsification, each ×R2), three build-QA twin pairs (one per droplet, on the authored SPEC).
- One sketch + sketch-QA round (proof + falsification, ×R2) before planning.

## Hylla Feedback Aggregation

Eight distinct Hylla MCP miss / ergonomic patterns, rolled up below and appended to `HYLLA_FEEDBACK.md` at the project root. Sourced from `## Hylla Feedback` subsections across `RESEARCH_*.md` deliverables, all nine `BUILDER_*_2.{1,2,3}.md` per-droplet append files, and the SPEC-synthesis build-QA twins. Deduplicated across files.

- **Keyword phrase query misses** — multi-token phrase queries via `hylla_search_keyword` with `fields=["content"]` returned zero against blocks that contain both tokens. Worked via direct `Read`. Suggestion: rank multi-token-in-same-block matches above empty rather than dropping them entirely.
- **Import-name keyword search misses** — `gotreesitter` (in `ta`) and `laslig` (in `hylla`) invisible to keyword search because the indexer doesn't surface raw `import "..."` statements. Worked via `go.mod` direct read. Suggestion: index import paths as a queryable axis (`hylla_imports_find`).
- **Schema asymmetry — `field` vs `fields`** — `hylla_search` takes `field` (singular); `hylla_search_keyword` takes `fields` (plural). Recurring trip-hazard. Suggestion: unify on `fields` (plural) across both tools.
- **No-results confidence signal missing** — empty `results: []` is ambiguous: "exhaustively no match" vs "matched but below score threshold" indistinguishable. Suggestion: return `"no matching nodes for query <X> in artifact <Y>"` or add `searched_node_count` metadata.
- **Enrichment-still-running blocks keyword `content` queries** — keyword search over raw `content` failed against artifacts where summary/embedding enrichment was mid-flight, even though structural ingest had completed. Suggestion: let keyword `content` queries succeed while summary enrichment is in progress; surface enrichment progress % in the error text.
- **Typed-error discovery via name pattern is fuzzy** — `query="type Error struct error type returns"` ranked broad matches above actual typed-error structs like `DgraphUnavailableError`. Suggestion: structural search axis (`block_kind=struct visibility=public name_suffix=Error`).
- **Tree-sitter / cross-artifact dep visibility** — `gotreesitter` not in code-graph; `laslig` not represented as a graph node from `hylla` because external deps aren't first-class graph nodes. Suggestion: extend package-graph schema to include third-party direct deps as minimal nodes.
- **Positive control — concept queries on enriched artifacts work as documented** — `query="markdown parse" fields=["summary"]` against fully-enriched `ta` returned 15 relevant results. Keeps this as a positive query template.

## Refinements

Eight distinct out-of-scope findings, rolled up below and appended to `REFINEMENTS.md` at the project root.

- **Hylla search ranking — data-carrier flood in semantic queries.** Conceptually-correct queries get drowned by data-type symbols that mention the domain. Rebuild SPEC §5 should commit search-ranking semantics that bias behavior-defining symbols above incidental type/variable names.
- **Library-name keyword search is strictly worse than `grep`.** Token-cost-per-useful-result loses to literal-string `grep` in the library-lookup regime. Rebuild's MCP must either beat raw Grep on this axis (improved import-path indexing or dedicated `hylla_imports_find`) or explicitly accept Grep wins this regime by design.
- **Local-overlay dirty-mode for uncommitted code.** Hylla is always one ingest behind push. A local-overlay mode that reads uncommitted files would cut "Hylla is stale for my current diff" friction. May converge with the shadow-graph pattern (SPEC §5.5) or stay distinct — open SPEC decision.
- **HTTP+WS API is greenfield.** `hylla-project.md:127` describes an HTTP+WS API as architectural intent; nothing in the committed code today. Rebuild SPEC §4 should explicitly phase it (Phase 1 vs Phase 2) and bind it to `hylla-cloud-auth` for hosted-mode auth.
- **Third-party version refs trip the `v2` audit.** `GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, etc. correctly trip the `[Vv]2` grep in SKETCH §7.8. Administrative — allow-list third-party version refs in future closeout audits.
- **`ro-vim` → `hylla-vim` rename decided but not executed.** `hylla-architecture.md §6.7` decides the rename; `NEXT.md:26-27` confirms unexecuted. SPEC §8 FE consumer section should reference the pending state until rename lands.
- **Blick MCP control plane — orchestrator-tier consumer.** If Hylla's MCP gets routed through blick, blick is a transitive consumer at the orchestrator layer. Rebuild SPEC §8 should explicitly state whether MCP exposure assumes direct stdio (per `GDD_IDEA.md §2.3`) or anticipates a blick-style proxy.
- **TUI 5-axis capability classification.** Today's TUI surface uses a 3-axis capability model; the 42-method enumeration revealed Config-Mutation and Chat-LLM-Completion as additional axes. Rebuild SPEC §5 must commit to a 5-axis model OR drop the two extra surfaces from MCP exposure (TUI keeps them in-process). The choice gates the rebuild's capability-tier model.

## Hylla Self-Reingest

- **Triggered:** 2026-05-12 03:03 UTC, immediately after `99d37ce` reached `origin/main`. Markdown-only drop — no CI work to wait on.
- **Mode:** `full_enrichment`
- **Source:** `https://github.com/evanmschultz/hylla.git` ref `main`
- **Result:** Task `task-97e1e36962ad7f1b` queued (status: `queued`, async). Subsequent `hylla_node_full` / `hylla_search` calls against `github.com/evanmschultz/hylla@main` will pick up the new ingest once the task completes server-side.

Even though this drop only touches markdown, the reingest still matters — `SPEC.md`, `CLOSEOUT.md`, `HYLLA_FEEDBACK.md`, `REFINEMENTS.md`, and the workflow drop dir are inputs future agent sessions need indexed.
