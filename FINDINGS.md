# Hylla MCP Dogfood Findings

Start time: 2026-02-02T22:48:12Z
Repo: hylla (local)
Config: .hylla/config.toml
MCP transport: HTTP (streamablehttp)

## Goals
- Validate MCP workflows end-to-end: ingest -> wait -> query -> verify results.
- Measure search accuracy and dedupe metadata across multiple retrieval paths.
- Identify gaps or regressions without changing code (notes only).

## Ingest Plan
- Trigger ingest via MCP tool `hylla_ingest`.
- Wait for completion via `hylla_task_get` before any queries.
- Record duration, final status, and any warnings/errors.

## Metrics
- Hit@K: Did the exact target node appear in top K (K = 1, 3, 10)?
- MRR: Reciprocal rank for each retrieval path.
- Latency: Start/end timestamps per query.
- Dedupe metadata: Source counts and total_hits correctness.
- Summary quality: Does summary match source content (when present)?

## Retrieval Paths Per Target
1) Keyword search (content/docstring/summary)
2) Vector search (content embeddings)
3) Hybrid search (`hylla_search`)
4) Refs inbound (`hylla_refs_find` inbound)
5) Refs outbound (`hylla_refs_find` outbound)
6) Graph nav (`hylla_graph_nav` with depth 1-2)

## Test Categories (repeat across different target blocks)
1) Exact-block retrieval (content search)
2) Call-site discovery (refs)
3) Graph-nav pathing
4) Repo overview coverage
5) Node expansion correctness
6) DQL parity check

## Run Log (per target block)
Target ID / file / snippet:

Ground truth notes:

Queries:
- Keyword:
- Vector:
- Hybrid:
- Refs inbound:
- Refs outbound:
- Graph nav:

Results:
- Hit@1:
- Hit@3:
- Hit@10:
- MRR:
- Dedupe metadata checks:
- Summary correctness:
- Notes:

## Ingest Attempts
- 2026-02-02T22:48:24Z (task-b1f9d825e6a73627): failed at structural ingest (45%).
  - Error: resolve receiver type: lsp definition: read header: EOF
- 2026-02-02T22:50:55Z (task-02bfa98930782a00): failed at structural ingest (45%).
  - Error: resolve receiver type: lsp definition: write message: write |1: broken pipe
  - Local repro: `gopls check ./cmd/hylla/main.go` fails with permission errors writing to
    `/Users/evanschultz/Library/Caches/goimports/...` inside the sandbox. Setting `HOME=/tmp/hylla-home`
    allows `gopls check` to complete, but MCP tool invocations cannot inherit that env override.
- 2026-02-02T23:32:20Z (task-3209052287ba3b28): failed at structural ingest (45%).
  - Error: resolve receiver type: lsp definition: write message: write |1: broken pipe
- 2026-02-02T23:34:08Z (task-0fde79fdf4b1b975): failed at structural ingest (45%).
  - Error: resolve receiver type: lsp definition: read header: EOF
- 2026-02-02T23:35:56Z (task-4c4795e951d8e587): still running at structural ingest (45%) after 5+ minutes.
  - Config changes applied: `lsp.timeout = "5m"`.
- 2026-02-02T23:39:18Z (task-2af30493ca5f0da4): still running at structural ingest (45%) after 4+ minutes.
  - Config changes applied: `lsp.timeout = "5m"`.
- 2026-02-02T23:43:15Z (task-3730fa18a8724747): still running at structural ingest (45%) after 2+ minutes.
  - Config changes applied: `lsp.timeout = "5m"`.
- 2026-02-02T17:03:17-07:00 (inspect CLI, debug): failed during structural ingest.
  - Error: lsp definition: write message: write |1: broken pipe
  - Config changes applied: `lsp.timeout = "5m"`, `cli.log_level = debug` (via flag).

## Aggregate Notes
- Patterns / failure modes:
- MCP ingest fails when gopls cannot write cache files under the default HOME path; sandbox blocks writes
  to `~/Library/Caches/goimports`. This prevents structural ingest and blocks all downstream retrieval tests.
- After cache fix, structural ingest still stalls at 45% for multiple tasks; no progress updates or repo
  metadata available via `hylla_repo_overview`, so retrieval paths and DQL parity checks could not run.
- Improvement ideas (no code changes yet):
- Add per-request LSP timeouts (definition/references/doc) and surface timeouts as warnings so ingest
  can complete even if gopls stalls on a symbol.
- Emit gopls stderr/logfile path in task logs for faster diagnosis of LSP exits or hangs.
- Environment note: Ratel container warns about amd64 image on arm64 host (Docker emulation). Not blocking MCP tests.

## 2026-02-03 Structural-Only MCP Validation (local repo)

Setup:
- MCP server: `./hylla --config .hylla/config.toml --log-level debug mcp --transport streamablehttp --listen :8090 --endpoint /mcp`
- Ingest: `hylla_ingest` with `structural_only` against repo root.
- Post-ingest checks via `hylla_repo_overview`, `hylla_graph_nav`, `hylla_node_full`, and DQL probes.

Findings:
1) `external_docs` missing on all blocks
   - DQL probe: `q(func: has(external_docs))` returned zero results.
   - Expected: external doc cache for stdlib/third-party references (e.g., fmt.Println).

2) `code.defines_value_of` edges missing
   - DQL probe: `q(func: has(defines_value_of))` returned zero results.
   - Expected: explicit type annotations on const/var should link to the type block.

3) Project docstring empty for module-root project
   - DQL probe: `q(func: type(code.Project)) { id docstring }` showed empty docstring for repo project.
   - Expected: module docstring should be populated even when the root package has no files.

4) MCP queries return duplicate nodes across versions
   - `hylla_repo_overview`, `hylla_graph_nav`, `hylla_refs_find`, and `hylla_node_full` included closed version rows.
   - Expected: MCP tools should filter to `version_end == MaxInt64` by default.

5) Keyword search recall is limited for natural-language queries
   - `hylla_search_keyword` with full-sentence query returned no hits even when exact docstrings exist.
   - Root cause: Dgraph `anyofterms` is unranked and does not match broader phrasing.
   - Expected: shorter queries or explicit field targets; consider query rewriter or term extraction.

Action items:
- Populate `external_docs` with hover-first + doc-comment fallback for stdlib/third-party.
- Persist `code.defines_value_of` edges for explicit const/var type annotations.
- Allow project docstring fallback to module packages when root package is absent.
- Filter MCP queries to open versions by default to prevent duplicates.

Resolution (2026-02-03):
- `external_docs`: implemented stdlib/doc fallback using Go stdlib parsing when hover/doc-comment are empty; type-index now returns import paths for dependency symbols so stdlib lookups resolve. Added coverage tests.
- `code.defines_value_of`: explicit const/var type annotations now emit `defines_value_of` edges (stored on blocks).
- Project docstring fallback: module-root project pulls docstrings from in-module packages when the root package is missing.
- MCP version filtering: `version_end == MaxInt64` added to repo overview, graph nav, refs, node full, keyword, and vector MCP queries.

## 2026-02-03 Structural-Only MCP Validation (repeat)

Ingest:
- 2026-02-03T19:16:53Z (task-fc8af33a4d513392): completed structural ingest (run_id: ingest-20260203T191136Z).

Metadata:
- `hylla_repo_overview` reports `enrichment_mode=structural_only`, `summary_available=false`, `enrichment_status=skipped`.
- Project docstring populated from module packages.

Targets (keyword + hybrid share results because embeddings are skipped):

1) Target: `internal/ingest/structural/Service.Ingest`
- Keyword query: "Ingest parses files builds structural nodes"
- Keyword rank: 4 (Hit@1: no, Hit@3: no, Hit@10: yes, MRR: 0.25)
- Hybrid rank: 4 (Hit@1: no, Hit@3: no, Hit@10: yes, MRR: 0.25)
- Vector: skipped (`enrichment skipped`)
- Refs inbound: multiple tests reference `Service.Ingest`
- Refs outbound: `Service.IngestWithBatch`, `Request`, `Service`
- Graph nav (depends_on): same three edges

2) Target: `internal/cli/mcpServer.runEmbeddingsOnly`
- Keyword query: "runEmbeddingsOnly"
- Keyword rank: 1 (Hit@1: yes, MRR: 1.0)
- Hybrid rank: 1 (Hit@1: yes, MRR: 1.0)
- Vector: skipped (`enrichment skipped`)
- Refs inbound: `mcpServer.runIngest`
- Refs outbound: embedding pipeline deps (provider factory, resolve helpers, `ingest/embeddings/Service.Run`, etc)

3) Target: `resources/llm/allowlist` (var)
- Keyword query: "allowlist StructuredModelAllowlist"
- Keyword rank: 3 (Hit@1: no, Hit@3: yes, MRR: 0.33)
- Hybrid rank: 3 (Hit@1: no, Hit@3: yes, MRR: 0.33)
- Vector: skipped (`enrichment skipped`)
- Refs inbound: `LoadStructuredModelAllowlist`

4) Target: `internal/core/BlockKindTypeAlias` (const)
- Keyword query: "BlockKindTypeAlias"
- Keyword rank: 1 (Hit@1: yes, MRR: 1.0)
- Hybrid rank: 1 (Hit@1: yes, MRR: 1.0)
- Vector: skipped (`enrichment skipped`)

Structural coverage checks:
- Block kinds present: func, method, struct, interface, type_alias, const, var.
- No statement-level block kinds (param/field/result) exist in the current model.
- `code.defines_value_of` edges present in DQL (e.g., `BlockKindTypeAlias -> BlockKind`).
- `external_docs` present for stdlib + third-party (stdlib includes `context.Context`; third-party includes `tree-sitter` types).

Notable quirks observed:
- Some MCP responses include duplicate nodes even when top-level results are deduped (e.g., `runEmbeddingsOnly`, `BlockKindTypeAlias`, `buildExternalRelations`).
- `hylla_graph_nav` sometimes returns duplicate `nav` entries for the same root node.
- DQL cannot filter on `version_end` because it is not indexed (guardrail prevents direct `lt` filters).
- MCP task notifications can fail with `session not found` during ingest, so the client must poll `hylla_task_get` to see progress/completion. Logs still show progress; need to fix session handling so clients receive push updates without polling.
- Resume-after-failure validation was blocked by the dirty-worktree guardrail (ingest failed with `dirty worktree; commit or stash changes before ingest: M FINDINGS.md`). Re-run on a clean tree to validate resume logic.

Follow-up plan:
- See `INGEST_GUARDRAILS.md` for the ingest guardrails + duplicate-diagnosis plan.
- Track implementation progress in `INGEST_GUARDRAILS_PROGRESS.md`.

## 2026-02-04 Structural-Only MCP Validation (local repo)

Ingest:
- 2026-02-04T00:55:29Z (task-9eb2a01eda53b6de): completed structural ingest.
  - run_id observed on nodes: `ingest-20260204T005529Z`.

Metadata:
- `hylla_repo_overview` reports `enrichment_mode=structural_only`, `summary_available=false`, `enrichment_status=skipped`.
- `last_structural_commit` updated to `64026fc7edf53402f59decaa21caee72d625499e`.

Targets:
1) Target: `internal/ingest/structural/Service.Ingest`
   - Keyword query: "Ingest parses files builds structural nodes"
   - Keyword rank: not in top 20 (Hit@1: no, Hit@3: no, Hit@10: no)
   - Hybrid rank: same as keyword (embeddings skipped)
   - Refs inbound: test + runner call sites (as expected)
   - Refs outbound: `Service`, `Service.IngestWithBatch`, `Request`
   - Graph nav (depends_on): same three edges

2) Target: `internal/cli/mcpServer.runEmbeddingsOnly`
   - Keyword query: "runEmbeddingsOnly"
   - Keyword rank: 1 (Hit@1: yes)
   - Refs inbound: `mcpServer.runIngest`
   - Refs outbound: provider + embeddings service deps
   - Graph nav (depends_on): all expected deps, no dupes

3) Target: `resources/llm/StructuredModelAllowlist`
   - Keyword query: "allowlist StructuredModelAllowlist"
   - Keyword rank: 1 (Hit@1: yes)

4) Target: `internal/core/BlockKindTypeAlias`
   - Keyword query: "BlockKindTypeAlias"
   - Keyword rank: 1 (Hit@1: yes)
   - `defines_value_of` visible via MCP `node_full`

Structural coverage checks:
- Block kinds present: func, method, struct, interface, type_alias, const, var, generic_func.
- `code.defines_value_of` edges present in DQL. Note: `defines_value_of` predicate name is `code.defines_value_of` in Dgraph.
- `external_docs` present for stdlib + third-party (e.g., `context.Context`, `charm.land/fantasy/schema.Schema`).

Notable quirks observed:
- Natural-language keyword queries still miss the intended target (expected for `anyofterms`).
- No duplicate nodes observed in `graph_nav`, `node_full`, `refs`, or keyword search for this run.

## 2026-02-04 Embeddings-Only MCP Validation (local repo)

Config:
- Summary model: `gpt-4.1-nano` (OpenAI)
- Embedding model: `text-embedding-3-small` (OpenAI)

Ingest:
- 2026-02-04T01:25:03Z (task-420abb00ab4d9b79): failed during enrichment.
  - Error: `load block inputs: query: rpc error: code = ResourceExhausted desc = grpc: received message larger than max (6346598 vs. 4194304)`

Metadata:
- `enrichment_mode=embeddings_only`, `summary_available=false`, `enrichment_status=failed`.
- `enrichment_error` matches the grpc size failure.

Checks:
- `hylla_search_vector` returns error because enrichment failed (no embeddings usable).
- Structural nodes remain queryable (repo overview + node full still return data), but vector search is blocked.

## 2026-02-04 Full Enrichment MCP Validation (local repo)

Config:
- Summary model: `gpt-4.1-nano` (OpenAI)
- Embedding model: `text-embedding-3-small` (OpenAI)

Ingest:
- 2026-02-04T01:25:09Z (task-f3239dc14a605f61): failed during enrichment.
  - Error: `load block inputs: query: rpc error: code = ResourceExhausted desc = grpc: received message larger than max (6346598 vs. 4194304)`

Metadata:
- `enrichment_mode=full_enrichment`, `summary_available=false`, `enrichment_status=failed`.
- `enrichment_error` matches the grpc size failure.

Checks:
- Summary availability remains false; summary checks skipped due to enrichment failure.

## 2026-02-04 Full Enrichment MCP Validation (local repo, post grpc limit)

Config:
- Summary model: `gpt-4.1-nano` (OpenAI)
- Embedding model: `text-embedding-3-small` (OpenAI)

Ingest:
- 2026-02-04T01:55:39Z (task-7ba29992ba9315f6): failed during enrichment.
  - Error: `structured summary failed: object validation failed: validation failed: properties: Property {property} does not match the schema; required: Required property {property} is missing`

Notes:
- MCP provides no push updates for ingest progress; task status required polling via `hylla_task_get`.
- Remediation: removed positional comment fields from summary schema, hardened prompts with enums/examples, and added a repair prompt for structured summary validation failures.

## 2026-02-04 Full Enrichment MCP Validation (local repo, post budget increase)

Config:
- Summary model: `gpt-4.1-nano` (OpenAI)
- Embedding model: `text-embedding-3-small` (OpenAI)
- Summary budget: raised to 10000 (prior run failed with `summary budget exceeded`).

Ingest:
- 2026-02-04T06:41:54Z → 2026-02-04T07:20:53Z (task-7252b8a082c3ba61): completed full enrichment.
- `hylla_repo_overview`: `enrichment_mode=full_enrichment`, `summary_available=true`, `enrichment_status=complete`.
- `last_structural_commit` and `last_enrichment_commit`: `ba490f9aebe202dcfb0056ac885b6fc366f4aa64`.

## 2026-02-04 Embeddings + Summary MCP Validation (local repo, successful enrichment)

Targets:
1) Target: `internal/ingest/structural/Service.Ingest`
   - Summary/docstring fields:
     - Summary present; matches implementation (delegates to `IngestWithBatch` and returns errors).
     - `docstring_accuracy=accurate`, `docstring_completeness=partial`.
     - Embeddings: content=1, summary=1, docstring=1.
   - Keyword query: "Ingest parses files builds structural nodes"
     - Keyword rank: not in top 20 (Hit@1/3/10: no; MRR: 0).
     - Hybrid rank: same as keyword (Hit@1/3/10: no; MRR: 0).
   - Vector (content): rank 17 (Hit@1/3/10: no; MRR: 0.0588).
   - Vector (summary): rank 17 (Hit@1/3/10: no; MRR: 0.0588).
   - Vector (docstring): not in top 20.
   - Refs inbound: multiple structural ingest tests (e.g., `TestService_Ingest_Smoke`).
   - Refs outbound: `Request`, `Service`, `Service.IngestWithBatch`.

2) Target: `internal/cli/mcpServer.runEmbeddingsOnly`
   - Summary/docstring fields:
     - Summary present; matches implementation (provider resolution + embeddings service + run request).
     - `docstring_accuracy=accurate`, `docstring_completeness=complete`.
     - Embeddings: content=1, summary=1, docstring=1.
   - Keyword query: "runEmbeddingsOnly"
     - Keyword rank: 1 (Hit@1: yes; MRR: 1.0).
     - Hybrid rank: same as keyword (Hit@1: yes; MRR: 1.0).
   - Vector (content): not in top 20 (Hit@1/3/10: no; MRR: 0).
   - Vector (summary): not in top 20 (Hit@1/3/10: no; MRR: 0).
   - Vector (docstring): rank 11 (Hit@1/3/10: no; MRR: 0.0909).
   - Refs inbound: `mcpServer.runIngest`.
   - Refs outbound: `graphTarget`, `inspectOptions`, `newProviderFactory`, `providerFactory.buildEmbeddingProvider`,
     `resolveEmbeddingProviderRef`, `resolveEmbeddingModel`, `embeddings.Service.Run`.

## 2026-02-04 Embeddings + Summary Investigation (LLM Enriched Graph)

Start time: 2026-02-04T08:25:13Z
Repo ref: `github.com/evanmschultz/hylla@main`

Initial MCP checks:
- DQL `has(repo_ref)` shows populated data for repo ref `github.com/evanmschultz/hylla@main`.
- `hylla_repo_overview` reports `enrichment_mode=full_enrichment`, `summary_available=true`, `embedding_model=text-embedding-3-small`.
- Enrichment metadata: provider `openai`, model `gpt-4.1-nano`, temperature `0.2`, status `complete` (start `2026-02-04T06:41:54Z`, end `2026-02-04T07:20:53Z`).

Next: sample blocks/files/packages/projects to verify summary accuracy, embedding coverage, and cumulative summary construction.

Iteration 1 findings (coverage + accuracy spot-checks):
- Enrichment coverage gaps:
  - Project `github.com/evanmschultz/hylla` has no `summary`/`enriched` fields; task remains `structural_done` (run_id `ingest-20260204T064154Z`).
  - Packages `github.com/evanmschultz/hylla/internal/cli` and `github.com/evanmschultz/hylla/cmd/hylla` are not enriched (tasks still `structural_done`), so repo-level accumulation stops at package level for key entrypoints.
  - Many block nodes in `internal/cli` (e.g., `mcpServer.runIngest`, `waitForTask`, `runDQLQuery`) lack summaries/embeddings; they appear in `code.Block` with `enriched=false`.
- Docstring accuracy/completeness fields are often wrong when docstrings exist:
  - `internal/core/DocstringAccuracyInaccurate` and `DocstringAccuracyPartiallyAccurate` are marked `docstring_accuracy=inaccurate/partially_accurate` and `docstring_completeness=not_applicable`, even though their docstrings accurately describe the constants.
  - Several stub methods with real docstrings are tagged `docstring_completeness=missing` or `docstring_accuracy=not_applicable` (e.g., `internal/cli/stubStorage.ClosePackages`, `internal/cli/stubStorage.CloseFilePathsDefinition`).
  - This suggests the prompt is letting the model infer docstring accuracy from the identifier semantics instead of evaluating the docstring vs. source.
- `important_comments` is being populated with non-comment content:
  - `internal/cli/Runner.runInspectEnrichment` has a `note` entry that repeats the docstring rather than a code comment.
  - Test nodes like `internal/ingest/structural/TestService_Ingest_ExternalDocsFallback` include long `note` lists that are effectively summaries of other blocks (likely copied from context), not actual comments in the test source.
- Accumulation sanity checks (positive):
  - Block summaries that include `summary_context_ids` (e.g., `parseGoMod`) reference dependencies whose summaries are present and enriched.
  - Package `internal/testutil` summary context IDs all resolve to enriched blocks with summaries; package summary matches those blocks well.
- Minor summary typo: `StructuredModelAllowlist` summary says "StructedModelAllowlist" (missing "u").

Prompt/Go pipeline improvement ideas (based on above):
- Update block and container prompts (and `appendSummaryFormat`) to explicitly state:
  - `docstring_accuracy`/`docstring_completeness` must evaluate the *docstring vs. source*, not the identifier semantics; only use `not_applicable` when docstring is empty.
  - `important_comments` must be extracted only from Source/Docstring comments with TODO/FIXME/DEPRECATED/WARNING/NOTE markers; do not fabricate notes from internal context or external docs.
  - Use exact identifier spellings when referencing identifiers in summaries.
- Consider filtering test-only blocks from package/project child-summary context (or at least de-prioritize tests) to avoid summaries overemphasizing tests.

Iteration 2 findings (context coverage + additional accuracy samples):
- `resources/llm` package context IDs all resolve to enriched blocks with summaries, so package-level accumulation is working where enrichment ran.
- Additional summary accuracy issues spotted:
  - `resources/llm/allowlistErr` summary claims "error type" and points at a non-existent package path; it is a package-level error variable, not a type.
  - `internal/core/DocstringAccuracyInaccurate` summary incorrectly calls the const a "type alias".
- More docstring metadata mismatches:
  - Several real docstrings are tagged `docstring_accuracy=not_applicable` even though docstring text is present (e.g., `stubStorage.CloseFilePathsDefinition`, `contentForDecl`, `idsForBlocks`).
  - Constants that *describe* docstring completeness are marked `docstring_completeness=missing/not_applicable`, conflating identifier meaning with docstring evaluation.

Implication: docstring accuracy/completeness signals are currently unreliable for downstream UX; prompt-level tightening (and possibly post-validation in Go) is needed.

Iteration 3 findings (enrichment gap diagnosis):
- Large set of tasks remain `structural_done` with `task_attempts=0` and no `task_error`, while other tasks in the same run (`ingest-20260204T064154Z`) are `enriched`.
- `task_updated_at` for these entries is the initial ingest timestamp (06:41:54Z), suggesting they were never scheduled/processed by enrichment.
- `runScheduler` stops when the ready queue is empty and does **not** validate that all work items were processed. If the dependency graph has a cycle or references only to still-pending items, enrichment exits “successfully” leaving tasks unprocessed.
- Recommendation: detect leftover work items after the scheduler loop and mark remaining tasks as failed (or at minimum return an error) so repo metadata can reflect the incomplete run.

Iteration 4 changes (in progress):
- Updated block prompt templates to enforce exact identifier spelling, docstring evaluation against Source, and verbatim comment extraction.
- Tightened container prompt rules (ID spelling, docstring evaluation against child summaries, important_comments only from docstring).
- Added guardrails in enrichment pipeline:
  - Force docstring enums to align with docstring presence.
  - Drop line/col from important_comments and filter comments to those appearing in Source/Docstring.
  - Detect scheduler stalls (unprocessed work items) and mark remaining tasks with error.

Iteration 5 notes (verification pending):
- `just check-llm` failed during fixture clone (no network access to GitHub). Re-run required to validate changes end-to-end.
- After code changes, re-run `inspect-graph-llm` (or full ingest) is needed to confirm docstring metrics and important_comments quality improvements, plus scheduler stall detection behavior.

Iteration 6 findings (summary-empty failure dig: parseHoverContents):
- MCP `node_full` for `internal/adapters/lsp/gopls/parseHoverContents` confirms `content` and docstring are present; the block is not enriched (no summary fields attached).
- Ledger task for target ID shows `task_status=structural_done`, `task_attempts=1`, `task_error="structured summary failed: summary is empty"`, run_id `inspect-20260204T185019Z` (updated `2026-02-04T19:07:29Z`).
- No raw LLM response is persisted in Dgraph/ledger for this failure; only the error string is stored, so we cannot inspect the actual payload without adding explicit response logging/persistence.
- The func prompt template includes Source/Docstring/Identifiers and a required identifier mention, so the prompt is not empty for this block (identifier list should include `parseHoverContents`).
- External docs attached to this block are very large (full stdlib doc blobs for `json.RawMessage`, `json.Unmarshal`, `fmt.Errorf`, `strings.TrimSpace`), which could be inflating prompts and increasing structured-output failure risk.

Iteration 7 findings (summary-empty failure artifact for decodeSnapshots):
- Failure artifact shows the model returned JSON with empty `summary`, empty docstring enum fields, and a placeholder important_comment. Example payload: `{ "summary": "", "docstring_accuracy": "", "docstring_completeness": "", "important_comments": [{"text": "// Raw comment text.", "type": "other"}] }`.
- The prompt is non-empty (~20k chars) and includes full Source, Docstring, and large external docs; output failure is model noncompliance, not a prompt omission.
- This indicates the provider did not enforce the schema (empty enum strings), so downstream validation rejected it. Consider tightening schema (minLength / enforced object mode) or trimming external docs to reduce failure rate.
