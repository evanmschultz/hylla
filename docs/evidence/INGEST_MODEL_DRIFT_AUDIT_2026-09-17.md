# Ingest model drift audit against Code-Craft / HCGS and the original plan (2026-09-17)

> Reference model: the developer's own design (fenec / python_parser, 2023), given language by
> **Code-Craft: Hierarchical Graph-Based Code Summarization for Enhanced Context Retrieval** (HCGS),
> Sounthiraraj, Hancock, Kortam, Javvaji, Singh, Shankar (Cisco), arXiv:2504.08975, April 2025 — in the
> repo at `resources/arxiv/2504.08975.txt` from `d726cd0f` until `82e128ba`, and cited by the original
> `PLAN.md` and `CONTENT_PROCESSING_MVP.md`. Paper identity awaits the developer's confirmation.

Research subagent report (cas_research, read-only), landed verbatim from its hand-back. Paths `hcgs.txt` and
`old_PLAN.md` are `git show d726cd0f:resources/arxiv/2504.08975.txt` and `git show d726cd0f:PLAN.md`.

VERDICT: DRIFT FOUND, and it is in the governing text as well as the code. HYLLA §10, DL-337 item 5, SPEC INV-063/INV-183 and MVP_EXECUTION_PLAN Track Xf each point a planner away from the model. The code builds the level machinery correctly (SCC condensation, level = 1+max) but runs it over the wrong edge set.

## THE MODEL (derived from bytes)
- **Graph from the language server.** hcgs.txt:164-166: "We're able to accurately identify and resolve dependencies between code elements (e.g., function calls, class inheritance) by requesting information about symbols, definitions, and references from the LSP. This dependency information is crucial for constructing the hierarchical relationships". Edge kinds, :150-151: "(e.g., calls, inheritance, imports)".
- **Dependency levels.** :202-203: "organization of the code graph into dependency levels, where each level contains functions that can be processed independently once all functions in lower levels have been processed". :283-284: "each level contains functions that only depend on functions in lower levels. It handles cyclic dependencies by strategically breaking cycles".
- **Summary input.** Alg 3 :366-376: `for child_id in graph.get_edges(id)` … `LLM.generate(node.code, child_summaries)`. :195: "the summaries of any called functions".
- **Modules from their functions.** :422: "creating module-level summaries from function summaries".
- **Embeddings from summaries.** :443: "HCGS generates Dense Vector Embeddings from the structured summaries".
- **Developer plan.**
  - old_PLAN.md:605-607: "Compute SCCs on G[I] (Tarjan/Kosaraju)… Level 0: SCCs with no outgoing edges in D… Level n (n ≥ 1): SCCs whose dependencies are all at lower levels".
  - Impacted set, :602: "Add all reverse dependents reachable via `~code.depends_on` … (transitively)".
  - Scheduling, :625: "scheduling is dependency‑ready — no global level barrier".
  - `git show d726cd0f:CONTENT_PROCESSING_MVP.md`:
    - :159-160: "LSP resolves referenced definitions to canonical IDs… Build `depends_on` set of block IDs"
    - :102: "`relation` (e.g., `calls`, `uses_type`, `implements`)"
    - :309: "Generate embeddings from structured summaries (not raw code only)"

## DOCS / PLANS — ranked worst first

**D1. HYLLA.md:1116 (§10 `hylla-enrich`). Worst: this is the operative constitution, and the code copies it.**
- Quote: "`level` MUST remain agent-facing presentation and MUST NOT re-enter the dispatch decision. The dependency set is {containment, imports}: a node waits for the summaries of what it CONTAINS and what it IMPORTS, which is what makes accumulation bottom-up."
- Contradicts: hcgs:164-166 (calls and inheritance are the dependencies) and Alg 3 (called functions' summaries). CPM:160 (`depends_on` from LSP).
- Minimal correction: "The dependency set is the language-server dependency graph (calls, references, inheritance) plus containment for container roll-up. `level` is the SCC-condensed dependency level over that graph. Dispatch may be per-unit dependency-ready rather than level-batched, which enforces the same partial order."
- Keep the clause "WHAT THE AGENT RECEIVES AS GROUNDING MUST MATCH WHAT THE FRONTIER WAITED ON". It agrees with Alg 3.

**D2. docs/MVP_DECISIONS_LOG.md:13343 (DL-337 item 5).**
- Quote: "the ingest DECLARES its language list, listed languages must be registered, unlisted resolve statically".
- Contradicts: DL-345 item 1 (:13440-13442): "FAILS LOUDLY … when one is absent. Static resolution alone never counts as a complete graph."
- DL-337 carries no supersession marker. Both are dated 2026-09-17; the higher DL number should win by the log's rule.
- **FORK for the orchestrator:** does "unlisted resolve statically" survive DL-345? Recommendation: superseded; an unlisted language that has code fails loud. A new dated DL would have to say so.
- Same problem in the cascade 52 records:
  - `docs/cascades/52-2026-09-14-lsp-ingest/LI-v2.json` objective: "non-LSP ingest stays static"
  - its acceptance[0]: "ingested in LSP mode … the static control over the same fixture"
  - `LI-SURF-MODESWITCH` builds `IngestResolution {Static, LanguageServer(...)}` as a persisted, switchable mode.
- LI-v2 also stops at edges. Grepping cascade 52 for enrich/frontier/level finds no core record that wires the calls edges into the enrichment dependency set. **INFERENCE:** cascade 52 as planned would produce calls edges that no summary ever waits on (see C1).

**D3. docs/MVP_EXECUTION_PLAN.md:208-216 and :199.**
- Quote (:208-216): "Track Xf (DL-45, cross-file edges) COMPLETE … XH1 LANDED (… static module-path resolver …) · XH2 … · XH3 … XD1 LANDED (… static-resolution fallback tier done properly …)"
- Quote (:199): "three-tier edge sourcing (§6.7.8: LSP > tree-sitter-heuristic > LLM-last-resort …)"
- Contradicts: hcgs:164-166, DL-345 item 1. Effect: a planner reads cross-file edges as COMPLETE with zero LSP.
- Correction: "Track Xf static import/reference edges landed. Cross-file calls/references from the language server are NOT built (DL-345). Static resolution is not a fallback for code with a server."

**D4. SPEC.md:604 (INV-183) and SPEC.md:178 (INV-063).**
- INV-183 quote: "A missing language server degrades EDGES, never NODES … only the SEMANTIC EDGE tier is missing, filled by `Inferred` edges whose lower confidence makes the uncertainty VISIBLE". Correction: "A missing server for a code language FAILS the ingest loudly, naming language and server (DL-345). Node granularity never depends on the server."
- INV-063 quote: "(2) tree-sitter static cross-file → `Extracted` … (3) LSP semantic → `Extracted`, trusted repos only". Ranks static above LSP; "trusted repos only" contradicts DL-250/INV-191. Correction: "LSP is the source of cross-file calls/references/inheritance. Tree-sitter supplies nodes and containment."

**D5. HYLLA.md:86-87 and DL-345 item 2 (:13443-13446): "level" as containment.**
- Quotes: "builds nodes BY LEVEL, including above the file as the language defines it"; "its container levels as the language itself defines them … Levels above the file are first-class nodes". DL-345 item 4 (:13450): "SUMMARIES ARE BUILT BOTTOM-UP BY LEVEL".
- The same word names the containment hierarchy and the model's dependency levels (hcgs:202); collides with SPEC INV-090's dependency meaning. `docs/evidence/INTENT_CONTRADICTION_SWEEP_2026-09-17.md:43` already flags "'Level' has two meanings".
- **FORK:** recommended wording — "container TIERS (function < file < package/module < project)" for item 2, "dependency LEVELS (SCC-condensed, level 0 = no dependencies)" for item 4. Keep DL-345 item 4's second sentence: "A summary accumulates from what the node contains and what it depends on."

**D6. SPEC.md:328 (INV-094).**
- Quote: "Merge cascade touches ancestors only. Re-enrichment propagates upward, bounded by O(depth); descendants are never re-enriched."
- Contradicts: old_PLAN:602 (reverse dependents via `~code.depends_on`, transitively) and :613 ("ALL code blocks that are its parent or depend on it will have their summaries updated").
- **INFERENCE:** callers of a changed function are never re-summarized. Correction: "Re-enrichment covers containment ancestors AND transitive reverse dependents (callers) over the dependency graph."

**D7. Lower-severity wording.** HYLLA.md:116 ("containment-scoped child-completeness gate"), docs/HANDOFF.md:200, HYLLA.md:104 ("bottom-up summaries grounded in ALL containment children") name containment as the only grounding — right for containers (hcgs:422), omits the dependency summaries a function needs (Alg 3). Add "and, for functions, their dependencies' summaries".

**D8. Not drift — deliberate declared deviation.** HYLLA.md:333-335 / DL-328: enrichment mode embeds code content by declaration; the default is FULL (DL-296), so raw-code embedding is not presented as the default.

## CODE — ranked
**C1. The enrichment dependency set excludes calls and references.** `crates/hylla-enrich/src/handlers/ready.rs:116-127` gates on containment AND `imports` only; `handlers/context.rs:131-134` excludes `calls`. Ingest already mints decl→decl `references` edges the frontier ignores (`crates/hylla-ingest/src/builder/code.rs:1816-1829`). **INFERENCE:** computed level = containment depth plus file imports, never call depth. Correction: the frontier's dependency predicate admits calls/references/inheritance (LSP provenance), SCC condensation unchanged.

**C2. The agent never receives dependency summaries.** `crates/hylla-enrich/src/handlers/context.rs:332-344`: `EnrichmentContext` = node + eligibility + direct containment children; no dependency summaries. Contradicts Alg 3. DL-198 already records it.

**C3. No LSP and no calls edges in ingest.** Relation kinds in `builder/code.rs`: None, "imports", "renamed-to", "references"; no "calls". `resolve/mod.rs:5-7,27-30` presents static symbol binding as the plan and cites a boundary DL-250 removed. Correction: symbol binding and calls come from the language server (DL-345); ingest assumes trusted input (DL-250).

**C4. Ingest embeds raw content before any summary exists.** `crates/hylla-ingest/src/embedding.rs:1-2`. Contradicts hcgs:443; DL-345 already names it.

**C5. Mild wording.** `crates/hylla-enrich/src/ready.rs:62-67`, `crates/hylla-mcp/src/tools/enrich.rs:467-468` call level "presentation only"; dispatch semantics are fine (A2), the wording hides the model's core concept.

## WHERE THE TREE AGREES — do not "fix"
- **A1.** SCC levels, `crates/hylla-enrich/src/scc.rs:146-149` (`0` if no deps, else `1 + max`), `plan.rs:7-9,31-33` — matches old_PLAN:605-608. Only the input edge set (C1) is wrong.
- **A2.** Per-unit dependency-ready dispatch, `ready.rs:85-89` — matches old_PLAN:625 and `GO_ERA_INGESTION_2026-09-17.md:54`; SPEC INV-090 defines level correctly. The developer's readiness choice supersedes the paper's level batching (Alg 2). Keep it.
- **A3.** SPEC INV-093, a cycle collapses into one unit — matches old_PLAN:608.
- **A4.** HYLLA.md:89 "containers embed ONLY their summary"; DL-345 item 4 second sentence; SPEC INV-111; DL-296 FULL default.
- **A5.** HYLLA.md:1116 grounding-equals-wait clause; INV-092 containment gate is right for container roll-up.
- **A6.** `.claude/agents/*`, `.claude/skills/cascade/*` carry no model-relevant text; the prototype (`proto/`) is a kanban/graph viewer, not ingest. Cascade 62 is ANN cost and neutral; **INFERENCE:** CC-M1's bytes-per-node baseline measures today's raw-content corpus and won't carry over.

## FORKS FOR THE ORCHESTRATOR (not picked)
1. Whether DL-337 item 5's "unlisted resolve statically", and cascade 52's Static resolution mode, survive DL-345 item 1. Recommendation: superseded; needs a dated DL.
2. The "level" homonym in DL-345 item 2 vs item 4 and INV-090. Recommendation: rename the containment sense to "tier".
3. Whether cascade 52 or a new unit owns widening the enrichment dependency set (C1/C2).

Tool calls reported by the agent: graphify 2, Context7 0 (no library claims). The "no calls in ingest" claim rests on the relation-kind listing and EMBEDDING_VS_INTENT_AUDIT:67, not a probe.
