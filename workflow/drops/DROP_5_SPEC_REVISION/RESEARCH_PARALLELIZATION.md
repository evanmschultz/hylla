# DROP_5 — Parallelization research findings

**Authored:** 2026-05-12 by go-research-agent (research phase for parallelization design gap analysis).
**Triggered by:** dev question during HYLLA-NEXT GDD-DISCUSSIONS session 2026-05-12.

---

## 1. Three sub-questions

Dev statement verbatim:

> "current [structural ingestion] is slow, largely due to sequential, no go routine or improper go routines."

> "we mostly have that figured out in the current version [for LLM enrichment], but could likely be improved as it was a patch."

> "we need to make sure that a similar thing happens for documents and research papers (non-code) things. but that requires parallel 'decision maker' LLMs, so we need to make sure we properly plan and discuss that!"

Dev's mental model for the enrichment scheduler:

> "all 'level 0' (code that has no internal deps) gets ingested (summarized) then level 1 all the way to level n (project), but it doesn't do level by level sequentially... each node is qued with the deps, and as soon as all of their deps are in the db and hylla has the context from them, they get sent to the llm. meaning one branch might go through 15 levels while another node is still waiting on its level 8 stuff as an example. each node is enriched as soon as its deps/children are enriched."

Sub-question 1: Which packages handle structural ingestion (parsing, AST extraction, graph building)? Are goroutines used? Where are the bottlenecks?

Sub-question 2: How is LLM enrichment scheduled today? Per-node-as-deps-resolve or level-by-level? Where is the scheduling code?

Sub-question 3: Do any current doc-enrichment paths exist for non-code artifacts (documents, research papers)? What do the rebuild design notes say about doc enrichment? What gaps remain for parallel decision-maker LLMs?

---

## 2. Current Hylla state — what code does today

### 2.1 Structural ingestion (parsing / AST / graph building)

**Packages involved (Hylla MCP evidence, artifact `github.com/evanmschultz/hylla@main`):**

| Package | Key type / function | Role |
|---|---|---|
| `internal/adapters/parser/treesitter` | `Parser.ParseFiles` | Parses file paths into tree-sitter-based `golang.File` DTOs |
| `internal/lang/go` | `ParseAST`, `ASTFile`, `File` | Go-specific AST + DTO types; position resolution |
| `internal/ingest/structural` | `Service.BuildBatch`, `Service.IngestWithBatch`, `Service.IngestWithResult` | Builds in-memory `StructuralBatch` from parsed files |
| `internal/ingest/structural` | `Runner.IngestRange`, `Runner.IngestRangeWithBatch`, `Runner.IngestRangeWithResult` | Computes git diff, drives per-package structural ingest |
| `internal/adapters/storage/dgraph` | `Storage.WriteStructural` | Persists structural N-Quads to DGraph |
| `internal/ingest/pipeline` | `Runner.Run` | Top-level pipeline coordinator: structural first, then enrichment |

**Goroutine evidence — structural ingestion:** [SIGNIFICANT]

Hylla MCP keyword search for `goroutine`, `errgroup`, `WaitGroup`, `worker pool`, `sync.WaitGroup` against content/docstring fields returned only two loosely-related nodes (`tui/App` and `dgraph/Storage`) — neither is in the structural ingestion path. No Hylla search mode (keyword or vector over summary/content/docstring) returned any node in `internal/ingest/structural`, `internal/adapters/parser/treesitter`, or `internal/lang/go` with goroutine-related identifiers.

Evidence from Hylla summaries confirms the sequential pattern:

- `Parser.ParseFiles` summary (Hylla node `github.com/evanmschultz/hylla/internal/adapters/parser/treesitter/Parser.ParseFiles`): "Parses a list of Go source file paths into minimal File DTOs using a tree-sitter parser: it reads each file, parses it to a syntax tree..." — implies sequential file iteration (no goroutines mentioned in summary or docstring).
- `Service.BuildBatch` summary (Hylla node `github.com/evanmschultz/hylla/internal/ingest/structural/Service.BuildBatch`): "BuildBatch constructs an in-memory StructuralBatch from parsed Go files and language-server/package metadata. It expands the input file set for a target build, resolves package info and types, builds project/package/block nodes, records containment and dependency edges (block-level and package-level)..." — no goroutine, errgroup, or channel mention anywhere in summary.
- `fileCache.AST` summary: single-file cache with standard in-memory map — consistent with sequential access.

**Bottleneck candidates (structural):** [SIGNIFICANT]

1. `Parser.ParseFiles` iterates over files sequentially (no goroutine evidence in Hylla summaries).
2. `Service.BuildBatch` must complete before any downstream write, so if packages are iterated sequentially the total time = sum(parse-time-per-package). For a large repo with 100+ packages this is directly on the critical path.
3. `Storage.WriteStructural` — one DGraph `MutateNQuads` call per batch; no parallelism in the write path (Hylla summary for that node: "If there are no quads, it returns early; otherwise it performs the Dgraph mutation via Client.MutateNQuads and then triggers package-dependency materialization and history reconciliation" — singular call).

The dev assessment ("largely sequential, no goroutines or improper goroutines") is consistent with what Hylla MCP found.

**Note on Hylla miss:** Direct file reads on `internal/ingest/structural/service.go` and `internal/ingest/structural/runner.go` in the `main/` checkout were denied (permission scope). Hylla MCP summaries are the primary evidence source here; they do not include raw code for these methods. The absence of goroutine mentions in Hylla summaries for these nodes is consistent with — but does not constitute final proof of — full sequential execution. The dev's own characterization is authoritative on this point.

### 2.2 LLM enrichment scheduling

**Core packages involved:**

| Package | Key type / function | Role |
|---|---|---|
| `internal/ingest/enrichment` | `Service.Run` | Runs full LLM enrichment (summaries + embeddings) |
| `internal/ingest/enrichment` | `Service.RunEmbeddingsOnly` | Embeddings-only enrichment variant |
| `internal/ingest/poststructural` | `SeedTasks` | Creates `IngestTask` ledger entries after structural ingest |
| `internal/core` | `IngestTask` | Tracks per-node enrichment state (status, attempts, retry) |
| `internal/ports` | `LedgerPort` | Crash-safe persistence + resumability of enrichment tasks |
| `internal/ingest/pipeline` | `Runner.Run` | Top-level coordinator |

**Pipeline flow (from `Runner.Run` actual code, Hylla node_full content):**

```go
func (r *Runner) Run(ctx context.Context, req Request) error {
    // [validation omitted]
    batch, err := r.structural.IngestRangeWithBatch(ctx, req.RepoRoot, req.FromRev, req.ToRev, req.Structural)
    if err != nil {
        return err
    }
    blockIDs, packageIDs, projectIDs := batchIDs(batch)
    if err := r.enrichment.CreateTasks(ctx, enrichment.CreateTasksRequest{...}); err != nil {
        return err
    }
    _, err = r.enrichment.Run(ctx, req.Enrichment)
    return err
}
```

Source: Hylla node_full `github.com/evanmschultz/hylla/internal/ingest/pipeline/Runner.Run`, file `internal/ingest/pipeline/runner.go`.

The pipeline is SEQUENTIAL at the phase level: structural ingest completes fully, then `CreateTasks` seeds the ledger, then `Service.Run` executes enrichment.

**Enrichment scheduling — `Service.Run` internals:** [SIGNIFICANT]

The outbound references of `Service.Run` (Hylla `refs_find` outbound for `github.com/evanmschultz/hylla/internal/ingest/enrichment/Service.Run`) reveal these internal constructs:
- `workItem` struct — a per-node work unit
- `budgetState` — per-run budget tracking
- `loadExternalSummaries` — loads pre-existing summaries (context for summarizing parent nodes)
- `validateSummaryDependencies` — validates dependencies are summarized before a node is processed
- `prefixWorkIDs`, `uniqueTaskIDs` — work item organization helpers

The presence of `validateSummaryDependencies` and `loadExternalSummaries` is the critical signal. This indicates `Service.Run` does check that dependencies are enriched before enriching a node — the dep-graph awareness is present. However, the `Service.RunEmbeddingsOnly` summary says: "For each task it computes an embeddings-only input digest... batches copy-forward updates for efficient writes... marks tasks enriched or failed in the run-local runTaskState" — this "for each task" phrasing is consistent with a serial task loop, not a fully concurrent one.

`RunEmbeddingsOnly` summary also says: "batches copy-forward updates for efficient writes" — batching exists for storage writes, but this is about batching DGraph mutations, not concurrent LLM calls.

The dev description of the enrichment scheduler as "mostly figured out but a patch" is consistent with: dep-graph awareness (correct ordering) + single-threaded or limited-concurrency execution (the "patch" aspect). The full topological per-node-as-deps-resolve scheduling the dev described as the TARGET MODEL is partially implemented (ordering is correct) but likely not fully concurrent (goroutine pool per ready-node is not evidenced in Hylla summaries).

**Scheduling model assessment:** [SIGNIFICANT]

- **Is it level-by-level?** Evidence does NOT suggest a naive "all-level-0, then all-level-1" batch. The `validateSummaryDependencies` + `loadExternalSummaries` + ledger-task-status model (tasks keyed by `TargetID + VersionStart`) suggest per-node dependency checking.
- **Is it per-node-as-deps-resolve with full goroutine parallelism?** No Hylla search found `errgroup`, `sync.WaitGroup`, or goroutine channel dispatch in the enrichment package. The "for each task" loop in `RunEmbeddingsOnly` suggests sequential task processing.
- **Bottom line:** The current implementation has the RIGHT ORDERING SEMANTICS (dep-graph-aware, not level-batched) but likely lacks full concurrency within a resolved dependency set. This matches the dev description of "a patch" — correct but suboptimal.

### 2.3 Non-code (doc / research paper) enrichment paths

**Current state:** [CRITICAL gap — no implementation exists]

Hylla MCP searches (keyword + vector) against the current `github.com/evanmschultz/hylla@main` artifact found NO packages named `internal/ingest/doc`, `internal/ingest/document`, `internal/ingest/paper`, `internal/adapters/doc`, `internal/adapters/markdown` or similar. The `internal/lang/go` package is the only language adapter registered in the current tree (per SPEC §1.1.10 clean-slate framing + §1.1.2 confirming tree-sitter parser already exists for Go only). The structural ingestion pipeline (`internal/ingest/structural/Service`) in the current tree is Go-only.

Hylla MCP keyword search for "document research paper markdown html enrichment" at package level returned no results. The current tree has NO doc-enrichment path whatsoever. Doc ingestion would need to be built from scratch in the rebuild.

---

## 3. Rebuild SPEC + design notes — what's already committed

### 3.1 Rebuild SPEC.md parallelization coverage

Evidence: `SPEC.md` (polyglot-foundation worktree root), read at §§1.1, 3.1, 6.3.

**§3.1.10** — "Goroutine boundedness + ctx cancellation discipline" — named as a surviving concept (SPEC §3.1 "what concepts survive"), file `SPEC.md:215`. This is a GENERAL discipline, not a scheduler specification.

**§6.3** (SPEC §6.3, "Enrichment hooks language-agnostic"): "The current-tree enrichment loop (`internal/ingest/enrichment/Service`) carries forward, with the structural-node DTOs becoming language-neutral. The summary-generation prompts under `resources/prompts/blocks/*.tmpl` (10 block-kind templates per `core.BlockKind`) extend with per-language sub-templates as needed; default generic templates work for any language."

This is **DESCRIPTIVE of the DTO-neutrality concern only**. It commits to making the enrichment loop work with language-neutral DTOs. It does NOT commit to:
- Per-node-as-deps-resolve scheduling model.
- Concurrent goroutine execution within a resolved-dep set.
- A worker pool with bounded concurrency.
- Any specific topological traversal algorithm.

**§3.1 surviving concepts** include goroutine boundedness (§3.1.10) but no dedicated enrichment-scheduler invariant.

**SPEC parallelization coverage verdict:** [CRITICAL gap] SPEC §6.3 commits to DTO neutrality only. Zero scheduler or concurrency semantics in SPEC today.

### 3.2 POLYGLOT_GDD_DESIGN_NOTES.md coverage

Evidence: `POLYGLOT_GDD_DESIGN_NOTES.md` at worktree root, Parts IV, VI, IX.

**Part IV — "Concept-extraction is LLM-driven with periodic re-review"** — this is the most relevant Part.

**Part IV.2 — "Bottom-up summarization cascade (the topological order)"** commits the CASCADE ORDER:

```
- Level 0: blocks with NO project-internal dependencies (only stdlib / external).
- Level 1: blocks whose ONLY internal deps are level-0 blocks.
- Level N: blocks whose deps include level (N-1) blocks but no level N+ blocks.
- Project root: summarizes last, after every dependent has its summary.
```

> "Each parent's summary is informed by its already-summarized children. The LLM has full bottom-up context when summarizing any node."

Source: `POLYGLOT_GDD_DESIGN_NOTES.md` Part IV.2, lines ~262-266.

**Part IV.3 — "Merge cascade walks only ancestors"** commits the merge-path behavior: O(depth × LLM-call-cost) per changed block.

**Part IV.2-3 coverage assessment:** [SIGNIFICANT gap in SPEC — design notes have it, SPEC does not]

Part IV commits: topological ORDER (what runs first). Part IV does NOT explicitly commit: whether within a given level's ready-set, nodes are dispatched concurrently vs sequentially. The dev's mental model ("each node is queued with the deps, and as soon as all of their deps are in the db... they get sent to the LLM") describes a ready-queue-driven model, NOT a level-batch model. Part IV.2's level-description is consistent with BOTH interpretations — it describes ordering, not execution strategy.

**Part IV.4 + IV.4b — "Code-project docs ingest via the same pipeline"** commits that README/docs/*.md/CHANGELOG/CONTRIBUTING go through the markdown adapter (Part VI) and enter the SAME bottom-up cascade enrichment pipeline. This is the code-adjacent doc case — it uses the CASCADE ORDER from IV.2 for docs↔code edges.

**Part VI — "Doc adapters (markdown, HTML, others)"** commits: doc file formats supported (markdown MVP; HTML, RST, plain text MVP; others post-MVP). Does NOT address parallelism for doc-enrichment. Notably calls out a research-spike drop (DROP_12) before implementation.

**Part IX — "Algorithm registry pluggability"** addresses algo-provenance and version tracking. No parallelism content.

**Design notes coverage verdict for parallelization:** Design notes commit to CASCADE ORDER (topological bottom-up) but NOT concurrent execution within a resolved-dep set. The ready-queue model the dev describes is implied but not stated explicitly anywhere in design notes or SPEC.

### 3.3 DROP_5 container PLAN scope check

Evidence: `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md`, sub-drop 5.3 row.

Sub-drop 5.3 scope (from PLAN.md lines 39-45):

> "**Scope:** SPEC §4.11 reframe from 'auto-create' to LLM-driven + periodic re-review. §4.1 `algo_metadata` JSON field + re-review version dimension. **§6.3 explicit bottom-up topological cascade order + merge-cascade-walks-ancestors-only invariant.** §6.6 code-project docs (README/CHANGELOG/docs/*.md/CONTRIBUTING) as named scopes. New §4.X re-review cadence as consumer-configurable lane."

Sub-drop 5.3 is explicitly scoped to add `§6.3 explicit bottom-up topological cascade order`. This DOES cover cascade ORDER. What is NOT in the 5.3 scope statement:
- Concurrent execution within a level / ready-set.
- Worker pool model.
- Goroutine scheduling semantics.
- Non-code (research paper) enrichment + parallel decision-maker LLMs.

**5.3 scope verdict:** 5.3 covers CASCADE ORDER as prescribed by Part IV. It does NOT cover CONCURRENT EXECUTION within that order, nor the non-code parallel-decision-maker-LLM design.

---

## 4. Gap analysis

### 4.1 Sub-question 1 — Structural ingestion parallelization

**What SPEC/design-notes commit:** SPEC §3.1.10 (goroutine boundedness discipline); SPEC §6.1 (per-language adapter contract). Nothing commits a concurrent structural ingestion model.

**Gap:** No rebuild SPEC clause commits to concurrent file parsing within a package, concurrent per-package batches, or a parallel-build approach for the structural phase. The current tree is fully sequential; the rebuild SPEC neither fixes this nor defers it deliberately.

**Dev's target model:** Structural ingestion should use goroutines. The current implementation is slow because it is sequential.

**Gap for SPEC:** A SPEC invariant or guidance clause is needed: "Structural ingestion must be bounded-concurrent within a diff batch (e.g. `errgroup`-bounded per-package parallel parsing)." Without this, a rebuild builder will reproduce the sequential pattern.

### 4.2 Sub-question 2 — LLM enrichment scheduling

**What SPEC/design-notes commit:** Design notes Part IV.2-3 commit TOPOLOGICAL CASCADE ORDER (level-0 first, project-root last). SPEC §6.3 says enrichment loop "carries forward" for DTO-neutrality. Neither commits concurrent execution.

**Gap for dev's target model:** Dev explicitly described per-node-as-deps-resolve with CONCURRENT execution: "each node is queued with the deps, and as soon as all of their deps are in the db and hylla has the context from them, they get sent to the llm." This is a READY-QUEUE-DRIVEN CONCURRENT model, not just topological ordering. The design notes describe the ORDER correctly but do not describe the EXECUTION MODEL: a worker pool consuming a ready-queue where nodes become runnable as their deps complete.

**Concrete design gap:** No SPEC clause commits to:
- A ready-queue data structure (e.g. `chan workItem` or similar).
- A bounded goroutine pool (e.g. `errgroup` with concurrency limit `N`).
- The dep-completion-trigger mechanism (how a finishing node signals its parents that they are now unblocked).
- Concurrency cap (configurable? hardcoded? rate-limited by LLM provider?).

**Current code assessment:** The `validateSummaryDependencies` + `loadExternalSummaries` methods on `Service.Run` confirm that DEP-ORDERING is tracked. The sequential "for each task" pattern in `RunEmbeddingsOnly` confirms concurrent execution is NOT in the current code. Dev called this "a patch" — the ordering logic exists; the concurrent dispatch does not (or is minimal).

### 4.3 Sub-question 3 — Non-code (doc / research paper) parallel decision-maker LLMs

**What SPEC/design-notes commit:**

- Part IV.4 commits code-project docs (README/CHANGELOG/docs/*.md/CONTRIBUTING) go through the SAME markdown adapter and bottom-up cascade.
- Part VI commits doc adapter formats (markdown MVP, HTML/RST/plain text MVP).
- SPEC §6.6 names code-project docs as a named scope (per 5.3 planned amendment).

**What is NOT committed:**

1. **Research papers / standalone doc artifacts** as a SEPARATE enrichment domain (vs code-project docs). The design notes clearly distinguish "code-project docs" (Part IV.4) from research papers (mentioned in §1.3 mission framing). Part VI names doc adapter formats but does NOT address the enrichment SCHEDULING for standalone research-paper artifacts.

2. **"Parallel decision-maker LLMs" design pattern** — COMPLETELY ABSENT from both SPEC and design notes. The dev explicitly flagged this as something requiring "parallel decision-maker LLMs" and careful planning. No design notes Part, no SPEC clause, no sub-drop scope addresses this concept.

3. **What "parallel decision-maker LLMs" means for documents:** Code enrichment has a clear dep-graph (imports, calls) driving topological order. Documents do NOT have the same dep structure. A research paper's sections don't "import" each other the way functions call functions. The enrichment cascade for documents likely needs a different model:
   - Parallel extraction of section-level summaries (concurrent, no deps between Section nodes).
   - One or more decision-maker LLMs that aggregate section summaries into a document-level summary AND extract cross-document concept edges.
   - The "parallel decision-maker" framing suggests that for each document, one LLM could serve as a document-level synthesizer while multiple section-level LLMs run in parallel.

4. **Rate-limiting + cost model for parallel LLM calls** — not addressed anywhere in design notes for the concurrent case.

**Gap severity:** [CRITICAL] The dev explicitly named this as something requiring "proper planning and discussion" before landing in a rebuild drop. No design artifacts exist for this pattern. If DROP_5.3 absorbs Part IV (cascade order) into SPEC §6.3 without addressing the parallel-decision-maker-LLM pattern for non-code artifacts, later drops that build doc adapters (DROP_13 markdown, DROP_14 HTML) will hit this unaddressed design question mid-build.

---

## 5. Recommendation — where the missing design lands

### Option (a) — Expand 5.3 scope

Expand sub-drop 5.3 to cover BOTH cascade order AND concurrent execution execution within cascade order. Add to 5.3's SKETCH brief: (1) per-node-as-deps-resolve scheduling invariant as an explicit SPEC clause, (2) bounded goroutine worker pool as a SPEC contract for enrichment execution, (3) parallel decision-maker LLM pattern for non-code corpora.

**Pro:** Single SPEC section (§6.3) owns the full enrichment model — cascade order + execution model + non-code variant. No SPEC fragmentation.

**Con:** 5.3 is already scoping 5 things (§4.11 reframe, §4.1 algo_metadata, §6.3 cascade order, §6.6 code-project docs, §4.X re-review cadence). Adding concurrent-execution design + parallel-decision-maker-LLM design to 5.3 substantially grows its scope. The non-code parallel-decision-maker-LLM is explicitly a DESIGN QUESTION requiring dev discussion — landing it in 5.3 may block 5.3 or force a premature decision.

### Option (b) — New sub-drop 5.7 within DROP_5

Add `DROP_5.7_CONCURRENT_ENRICHMENT_EXECUTION_MODEL` as a 7th sub-drop within the DROP_5 container. Scope: SPEC §6.3 expansion for concurrent execution (worker pool invariant + dep-completion trigger + concurrency cap) + new SPEC §6.X for non-code parallel-decision-maker-LLM enrichment model. Blocked by 5.3 (inherits cascade ORDER from 5.3 before designing concurrent execution on top of it).

**Pro:** Clean separation — 5.3 handles cascade ORDER, 5.7 handles concurrent EXECUTION. 5.7 can be planned after 5.3 lands, so the dev discussion on parallel-decision-maker-LLMs happens with full cascade-order context in SPEC already. Sub-drop granularity matches the actual design concern size.

**Con:** Adds a 7th sequential sub-drop to DROP_5, extending the container's timeline. The dev discussion on parallel-decision-maker-LLMs still needs to happen before 5.7 can be planned.

### Option (c) — Defer to DROP_5b (post-DROP_5 absorb pass)

Plan a follow-on SPEC revision (DROP_5b) after DROP_5 closes. The enrichment execution model + non-code parallel-decision-maker-LLMs land in DROP_5b with more implementation context (DROP_16 Go adapter work may surface the scheduler's concrete requirements).

**Pro:** Avoids holding the current DROP_5 sub-drop chain; all 6 current 5.x sub-drops can land without waiting for the concurrent-execution design.

**Con:** Leaves the SPEC without enrichment concurrency semantics through DROP_16 (the first language adapter drop). A builder implementing the Go adapter (DROP_16) will need to implement the enrichment integration; without a SPEC clause they will re-invent (or miss) the concurrent scheduler. This risks the "patch" quality the dev described persisting into the rebuild.

### Option (d) — Defer to post-DROP_5 (DROP_6.5 or DROP_7)

Defer entirely past the SPEC revision period; address in the foundation-layer drop sequence.

**Con:** Same risk as (c) but worse timing — by the time DROP_6.5 lands, DROP_16 (language adapter) may already be planned against the gap, requiring retro-SPEC-amendment and possible re-planning of DROP_16.

---

**Recommendation** (options A-D, neutral, no decision):

Option **(b)** — sub-drop 5.7 — has the best scope separation and avoids holding 5.3 for a design discussion that requires dev input. It defers the parallel-decision-maker-LLM discussion to after 5.3's cascade-order text is locked in SPEC, giving the dev a concrete SPEC baseline to discuss the execution model against. 5.7 must be explicitly pre-planned (add to DROP_5 PLAN.md + §1.1.X slot reservation) so it does not get orphaned.

The structural ingestion concurrency question (sub-question 1) is less urgent for SPEC since no language adapter drop exists yet — it can be captured as a SPEC note in the structural-ingestion section of §6.3 expansion ("structural ingestion SHOULD be bounded-concurrent within a diff batch; implementation shape deferred to first language-adapter drop").

---

## 6. Unknowns + open questions for dev discussion

**U1 — Concurrent enrichment execution design (for dev discussion before 5.7 can be planned):**
- What concurrency primitive? `errgroup` with fixed pool size? Dynamic pool sized by LLM provider rate limit?
- Is the dep-completion trigger a channel-based ready-queue, a polling loop checking ledger status, or something else?
- How does the concurrency cap interact with LLM provider rate limits? Is the cap configurable at the per-consumer tuple level?

**U2 — Parallel decision-maker LLM pattern for non-code corpora (for dev discussion):**
- Dev described needing "parallel decision-maker LLMs" for documents/papers. What does this mean precisely?
  - Hypothesis A: Each doc section runs an LLM in parallel (bounded goroutine pool); a second LLM aggregates at doc level.
  - Hypothesis B: Multiple LLM calls run simultaneously at the document level (e.g. concept extraction + summarization in parallel).
- Does the dep-graph cascade model (topological bottom-up) even apply to research papers? Papers have sections but sections don't "import" sections the way functions call functions. A different scheduling primitive may be needed.
- What is the cost model? A multi-thousand-page research corpus with parallel LLM calls could run into significant API cost. Is a concurrency cap required at the corpus level (not just per-node)?

**U3 — Structural ingestion concurrency:**
- What is the desired unit of concurrent structural parsing? Per-file (parallelize within a package)? Per-package (parallelize across packages in a diff)?
- The current tree's `Runner.IngestRangeWithBatch` computes the git diff then iterates. Does concurrent parsing need to happen within the per-package parse cycle, or at the multi-package level (multiple packages in parallel)?
- Any known race conditions in tree-sitter Go bindings that would constrain goroutine use?

**U4 — Non-code corpora triggering the rebuild enrichment pipeline (design question):**
- The design notes explicitly name research papers as a first-class artifact (SPEC §1.3 mission framing: "codebases ↔ research papers"). But none of the current enrichment pipeline's `Service.Run` outbound refs or structural packages are doc-aware.
- Does the rebuild's doc enrichment go through the SAME `internal/ingest/enrichment/Service` (extended for doc node types), or does it get a separate enrichment service? This architectural question affects where the parallel-decision-maker-LLM pattern lands in the package tree.

**U5 — Ingest SPEED as a first-class SPEC invariant:**
- Dev flagged current structural ingestion as "slow." Should the rebuild SPEC carry a measurable performance invariant (e.g. "structural ingest for a 10K-node codebase completes in under X minutes on standard hardware") — or is this a quality-goal left to implementation drops?

---

## Hylla Feedback

**Miss 1 — Package-level keyword search returned no results:**
- **Query:** `hylla_search_keyword` with `node_type=package`, `fields=["summary","docstring"]`, `query="ingest parse structural"` and `query="enrichment LLM schedule worker"` — both returned `"blocks": null, "packages": null`.
- **Missed because:** Hylla's package nodes appear to have no `summary` or `docstring` content indexed (the enrichment ran on block-level nodes; package-level summary text may not be stored or not keyword-indexed). The search returned 0 results for both queries.
- **Worked via:** Block-level vector search + keyword search over `fields=["content","docstring"]` + `hylla_node_full` for specific method nodes.
- **Suggestion:** Package-level summaries should be ingested or surfaced so concept-queries at package scope work. "Find me all packages related to enrichment scheduling" should not require knowing specific function names.

**Miss 2 — Keyword search for goroutine-pattern terms against content fields:**
- **Query:** `hylla_search_keyword` with `node_type=block`, `fields=["content","docstring"]`, `query="goroutine errgroup WaitGroup worker pool"` — returned only 2 loosely-related results (`tui/App` struct and `dgraph/Storage` struct), both with very low relevance scores.
- **Missed because:** Hylla content-field keyword search does not appear to index the full source code body of methods (or the index is selective). The structural ingestion + enrichment method bodies are the critical ones to check for goroutine patterns, and they were not surfaced.
- **Worked via:** Falling back to Hylla `hylla_node_full` on specific known nodes (e.g. `Runner.Run`) where the `content` field DID contain the full method body. The Hylla node_full approach works when you know the specific node ID but not for discovery ("which methods use goroutines?").
- **Suggestion:** Keyword indexing over `content` fields should match against Go-specific concurrency identifiers (`go func`, `errgroup`, `WaitGroup`, `chan `, `goroutine`) so that "find all functions using goroutines" works as a search query. This is exactly the kind of question that would benefit research agents.

**Miss 3 — Direct file reads from `main/` checkout denied:**
- The research task needed to read `internal/ingest/enrichment/service.go` in the `main/` checkout to see the `Service.Run` method body directly. The `Read` tool was denied for paths under `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/`.
- This is a permission scope constraint, not a Hylla MCP miss. The workaround (Hylla `hylla_node_full` for specific node IDs) works for methods already indexed, but is slower than direct file reads when doing exploratory code review.
- **Suggestion for process:** Research agents should be granted read access to both the current checkout and the reference checkout when cross-referencing current-tree code against rebuild design. Alternatively, the spawn prompt should clarify which checkout paths are accessible.
