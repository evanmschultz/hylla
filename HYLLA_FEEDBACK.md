# Hylla — Self-Use Feedback

Per-drop aggregation of subagent-reported Hylla ergonomics and search-quality issues. Subagents record misses inline in `BUILDER_WORKLOG.md` / `BUILDER_QA_*.md` under `## Hylla Feedback` headings; the drop-orch rolls them up here at closeout.

Hylla is dogfooding itself — every miss recorded here is a candidate refinement for the Hylla codebase itself.

Format per entry:

- **Query:** tool name + key inputs.
- **Missed because:** hypothesis (wrong search mode, schema gap, missing summary, stale ingest, etc.).
- **Worked via:** the fallback tool + inputs that found the thing.
- **Suggestion:** one-liner for what Hylla could do better.

Ergonomic-only gripes (awkward parameters, confusing response shapes, weird IDs) also go here.

## Per-Drop Aggregations

### DROP_2 — Hylla SPEC.md (closed 2026-05-11)

Eight distinct Hylla MCP miss / ergonomic patterns surfaced during DROP_2's research arc — current-tree inventory, vision distillation, consumer-contracts mapping, plus three strict-verification follow-ups (ta, hylla self, fe/stil). Deduplicated across `RESEARCH_*.md` deliverables and the nine `BUILDER_*_2.{1,2,3}.md` per-droplet append files. DROP_2 was Hylla MCP's largest single-session workout to date.

- **Query:** `hylla_search_keyword query="registerTools server.AddTool" fields=["content"]` against `github.com/evanmschultz/hylla@main`.
  **Missed because:** multi-token phrase query did not match any block, even though 16 `server.AddTool(...)` blocks exist with both tokens adjacent.
  **Worked via:** direct `Read` of `internal/cli/mcp_tools.go` (three sequential reads).
  **Suggestion:** rank multi-token-in-same-block matches above empty rather than dropping them.

- **Query:** `hylla_search_keyword query="gotreesitter"` against `github.com/evanmschultz/ta@main`; `hylla_search_keyword query=laslig` against `github.com/evanmschultz/hylla@main`.
  **Missed because:** the indexer surfaces identifiers / docstrings / summaries but not raw `import "..."` statements. A package referenced only through imports (no exported symbol named for it) is invisible.
  **Worked via:** `Read` of `go.mod` files.
  **Suggestion:** index import paths as a queryable axis (dedicated `hylla_imports_find` tool returning files importing a given path).

- **Query (schema gripe):** `hylla_search` takes `field` (singular); `hylla_search_keyword` takes `fields` (plural).
  **Missed because:** parameter-name asymmetry — easy to swap.
  **Worked via:** consulting project `CLAUDE.md`, trial-and-error.
  **Suggestion:** unify on `fields` (plural) across both tools, or return parameter-named errors so the right path is unambiguous.

- **Query:** `hylla_search_keyword query="var ErrSentinel exported sentinel package level" fields=["docstring"]` against `github.com/evanmschultz/hylla@main`.
  **Missed because:** no exported `var Err…` sentinels exist — a correct miss. But empty `results: []` is ambiguous: "exhaustively no match" vs "matched but score below threshold."
  **Worked via:** direct `Read` of `errors.go` files + positive-control query on specific error names.
  **Suggestion:** return `"no matching nodes for query <X> in artifact <Y>"` for true zero, or add `searched_node_count` metadata to disambiguate.

- **Query:** `hylla_search_keyword(query="hylla mcp client", fields=["summary","content"], artifact_ref="github.com/evanmschultz/tillsyn@main")` and two follow-ups.
  **Missed because:** enrichment (summary + embedding) hadn't completed; keyword search blocked even though structural ingest covered the `content` axis.
  **Worked via:** direct `Read` of repo files and TOMLs.
  **Suggestion:** let keyword `content` queries succeed while summary enrichment is mid-flight (structural-ingest already populates `content`). Surface enrichment progress % in the error text so callers can calibrate wait-vs-fallback.

- **Query:** `hylla_search_keyword query="type Error struct error type returns" fields=["docstring"]` against `github.com/evanmschultz/hylla@main`.
  **Missed because:** loose phrase; ranked broad matches above actual typed-error structs (e.g. `DgraphUnavailableError`).
  **Worked via:** query refinement to specific error names + direct `Read` of `errors.go` files.
  **Suggestion:** add a structural search axis — `block_kind=struct visibility=public name_suffix=Error` would surface typed-error structs directly.

- **Query:** `hylla_graph_nav node_id=github.com/evanmschultz/laslig edge=depends_on_package direction=inbound`.
  **Missed because:** external deps (`laslig` from outside the artifact's module path; `gotreesitter` from outside `ta`) are not represented as graph nodes. Inbound dep traversal can't reach them.
  **Worked via:** `Read` of `go.mod` files.
  **Suggestion:** extend the package-graph schema to include third-party direct deps as minimal nodes (ID + import path), enabling `depends_on_package inbound` lookups.

- **Positive control:** `hylla_search_keyword(query="markdown parse", fields=["summary"], artifact_ref="github.com/evanmschultz/ta@main")` returned 15 relevant results (`record.Backend` interface, `backend/md/Backend`, `FileRecordBackend`, sentinels, helpers).
  **Worked because:** concept-shaped query on a fully-enriched artifact with narrow `fields`.
  **Keep as positive template:** this is the documented good path — when it works, this is exactly how it should work.

### DROP_3 — Rebuild scaffolding (closed 2026-05-12)

Minimal this drop. The rebuild's `next/` code is uncommitted to Hylla as a separate artifact (parallel module, not the ingested old-tree artifact), so QA work was source-level `Read` against committed files. Hylla MCP was used sparingly but worked cleanly when queried.

- **Positive control — `OpenVersionEnd` keyword lookup worked first-try.** `hylla_search_keyword(query="OpenVersionEnd", artifact_ref="github.com/evanmschultz/hylla@main", fields=["content"])` returned the old-tree const + its docstring on rank 1.
  **Why this is notable:** by-exact-symbol-name keyword lookups have been a documented weak axis in DROP_2 HYLLA_FEEDBACK.md entries 1 / 4 / 6 (multi-token phrase queries returning empty, etc.). This round it worked cleanly.
  **Open question for next drop:** is this improved Hylla behavior, or improved query discipline (concept-shaped queries + narrow `fields` per CLAUDE.md § Hylla Query Hygiene)? Worth tracking the trend across DROP_4+ to attribute.
- **No new misses.** Zero `## Hylla Feedback` fallback notes in any builder/QA worklog this drop.

### DROP_4 — EnrichmentMode enum (closed 2026-05-12)

Minimal this drop. The rebuild's `next/` is still not separately ingested as a Hylla artifact (deferred per SESSION_HANDOFF §2.6 — too little surface). Subagent Go-symbol-discovery work this drop bypassed Hylla almost entirely; the only Hylla call was an orchestrator keyword query during sketch-phase research.

- **Positive control #2 — `EnrichmentMode structural_only embeddings_only full_enrichment` multi-keyword query worked first-try.** `hylla_search_keyword(query="EnrichmentMode structural_only embeddings_only full_enrichment", artifact_ref="github.com/evanmschultz/hylla@main", fields=["content", "docstring"])` returned the three constants (`EnrichmentModeEmbeddingsOnly` rank 1, `EnrichmentModeFull` rank 2, `EnrichmentModeStructuralOnly` rank 9) with full `parent_id` / `file_path` / `docstring` payloads.
  **Why this is notable:** this is a multi-term concept query combining the symbol name + all three wire-string values — a query shape that has historically been a weak axis per DROP_2 entries 1 + 4 + 6 + 7 (multi-token / bare-library-name / multi-token-phrase failures). The query is also broader than DROP_3's single-symbol `OpenVersionEnd` lookup, so it's a more demanding positive control.
  **Trend across DROP_3 + DROP_4 (two consecutive positive controls):** when the query is a concept-shaped multi-term combination of symbol + content tokens, keyword lookup converges fast. The DROP_3 open question — "improved Hylla behavior, or improved query discipline?" — remains worth tracking, but the discipline angle is gaining evidence: both positive controls followed CLAUDE.md § "Hylla Query Hygiene" (concept-shaped queries + narrow `fields` per intent).
- **Cross-worktree `Read` permission boundary (session sandbox issue, NOT Hylla MCP).** Builder subagent attempted `Read` on `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/core/ingest_modes.go` from inside the `polyglot-foundation/` session and was permission-denied. The session sandbox is scoped to the polyglot-foundation worktree. Builder fell back to SKETCH + PLAN + SPEC verbatim string-value citations, which were authoritative. **This is not a Hylla index gap** — `hylla_node_full(node_id="github.com/evanmschultz/hylla/internal/core/EnrichmentModeStructuralOnly")` against `github.com/evanmschultz/hylla@main` would have worked but was not attempted (SPEC docs provided the needed strings). Recorded for ergonomic note: future subagent spawn briefs that need cross-worktree current-tree access should prefer Hylla MCP queries over direct `Read` of paths outside the active checkout.
- **No new MCP fallback misses to record.** All other QA-side `## Hylla Feedback` subsections reported N/A (Hylla is Go-only; non-Go cascade-markdown review work bypasses Hylla by design per CLAUDE.md § Code Understanding Rules item 3).
