# Hylla Architecture (Hexagonal, Go-first, Multi-language Ready)

Status: 2026-01-30 — Phase 3 complete. ARCHITECTURE.md is the SSOT for MVP requirements and design.

## Single Source of Truth

- ARCHITECTURE.md defines requirements, data model, and flows.
- AGILE_PLAN.md tracks phase status and checklists only.
- roadmap.md sequences longer-term work and must not introduce new requirements.

## Goals

- Hexagonal architecture with strict dependency inversion: domain depends on ports (interfaces), not adapters.
- Go-first implementation without future refactor tax when adding new languages.
- Deterministic, testable pipeline (TDD, table-driven tests, integration via testcontainers).
- Clear separation of language-agnostic core vs language-specific logic.
- Dependency injection everywhere; no global singletons.
- Configuration precedence is explicit: CLI flags > environment variables > hylla.toml > defaults.

## Scope and MVP Boundaries

- In scope now: Go code ingestion, summaries, docstrings, and embeddings (summary/content/docstring).
- Next: docs and papers ingestion are defined as post-MVP phases.
- Out of scope: GraphQL server, edge summaries, and advanced retrieval heuristics.
- Later phase (parallel track): provider-agnostic summaries and embeddings via OpenAI-compatible/Anthropic-compatible endpoints, with selectable embedding provider/model.

## IDs and Scoping

- ID format: <importPath>/<pkgRelPath>/<SymbolOrReceiver.Method>.
- IDs are derived from import paths, never file paths. File paths are metadata only.
- Methods use Receiver.Method (ignore pointer-ness; store separately if needed).
- Standard library IDs are plain import paths (e.g., encoding/json/Unmarshal).
- SIV major segment is retained in the import path (e.g., /v2).
- Build labels are stored on nodes (build_goos, build_goarch, build_tags) for query-time filtering.

## Data Model (Dgraph v25)

Types:
- code.Project, code.Package, code.Block
- repo.Metadata (ingest state)
- ingest.Task (ledger)
- repo.Index (activation metadata)

Shared predicates (selected):
- repo_id, branch, repo_ref, id, node_domain
- version_start, version_end (MaxInt64 sentinel for open/current)
- introduced_version/commit (first-ever appearance for an ID)
- definition_version_start/end and definition_commit_start/end (content changes only)
- latest_commit, go_version, run_id

code.Block:
- content, summary, content_embedding, summary_embedding
- docstring, docstring_embedding
- docstring_accuracy, docstring_completeness (enum values persisted as strings)
- important_comments (JSON array), important_comment_types (indexed string list)
- visibility, block_kind, file_path, receiver_type_id
- scc_id, scc_size, level
- build_goos, build_goarch, build_tags
- deps_project, deps_third_party, deps_stdlib (denormalized)
- deps_third_party_versions, deps_stdlib_versions (JSON maps)
- dependency_relations_project/third_party/stdlib (JSON maps)
- external_docs: JSON map depID -> LSP hover content
- enrichment metadata: enriched, enriched_at, enrichment_model, enrichment_run_id

code.Package:
- id = import path; parent_id = project id
- build labels, internal, is_test
- content (optional), summary, summary_embedding
- docstring (package comment), docstring_embedding
- docstring_accuracy, docstring_completeness (enum values persisted as strings)
- important_comments (JSON array), important_comment_types (indexed string list)
- code.contains edges to child declarations

code.Project:
- id = module path; no parent
- build labels (optional union), content (optional), summary, summary_embedding
- docstring + docstring_embedding (required for Go; other languages should capture doc comments before enabling enrichment)
- docstring_accuracy, docstring_completeness (enum values persisted as strings)
- important_comments (JSON array), important_comment_types (indexed string list)
- code.contains edges to packages
- go_version and dependency table (JSON)

repo.Metadata:
- last_processed_commit, target_commit, last_processed_tag
- snapshot_ledger (authoritative history of snapshots)
- current_snapshot, processed_at, schema_rev
- enrichment_models, embedding_model

ingest.Task:
- task_status, input_digest, task_attempts, task_error, task_created_at, task_updated_at

Edges:
- code.contains (Project -> Package, Package -> Block, Type -> Method, Decl -> Statement)
- code.depends_on (Block -> Block)
- code.depends_on_package (Package -> Package)
- code.defines_value_of (Const -> Type)
- Schema marks these edges with `@reverse` to support bidirectional traversal in DQL and Ratel.

Edge facets:
- async, deferred, line, col, import_alias

## Processing Pipeline (Structural -> Enrichment -> Activation)

1. Preflight
   - Resolve repo_ref, target commit, and previous snapshot (from snapshot_ledger).
   - Compute git diff with rename/copy detection.

2. Structural ingest (deterministic)
   - Tree-sitter enumerates declarations and docstrings (file/package comments and decl comments, including grouped decls); gopls resolves definitions and hover info.
   - Blocks are declaration-granularity for Go (no statement-level nodes in MVP). Other languages should match or exceed this granularity when added.
   - Build IDs and dependency edges; compute SCCs and levels on impacted subgraph.
   - Write data with run_id staging; rollback on failure.
   - Do not advance snapshots on structural failure.

3. Enrichment (LLM)
   - Runs only after structural completion for the run.
   - Dependency-ready scheduling (no level barriers); SCCs summarized as units.
   - Containment edges make parents wait on child summaries; child blocks do not wait on ancestor summaries to avoid cycles.
   - Bottom-up rollups: blocks -> packages -> projects.
   - Idempotency via input_digest; reuse summaries/embeddings when unchanged.
   - Summaries return structured JSON: summary + docstring eval + important comments; parse/validate with retries and log warnings on fallback.
   - Crash/resume via ledger (ingest.Task) without snapshot advance.

4. Activation (Phase 4)
   - Snapshot bump, repo.Metadata updates, repo.Index write, clear run_id.

## Summaries and Embeddings

- external_docs captures LSP hover content for external deps during structural ingest.
- MVP: summaries via OpenAI or Anthropic; embeddings via OpenAI.
- Docstring embeddings are generated for docstrings captured during structural ingest.
- LLM output is structured JSON and includes summary + docstring accuracy/completeness + important comments.
- Later phase: summary and embedding providers are independently selectable; OpenAI-compatible and Anthropic-compatible endpoints supported via base_url + headers while keeping the composite adapter.
- Prompt templates live in resources/prompts/blocks/*.tmpl, embedded via go:embed with strict validation.

## Versioning and Time Travel

- Closed intervals using version_start/version_end; MaxInt64 marks open/current.
- introduced_* fields are immutable and reflect first-ever appearance of an ID.
- definition_* fields only move when the node's content changes.
- previous_snapshot resolved from snapshot_ledger; fallback to latest version_start < current when missing.

## Branch and Repo Management

- repo_ref = repo_id@branch; ledger scoped by repo_ref.
- Multi-module repos: one code.Project per go.mod; packages attach to nearest module.

## Package Layout

- cmd/hylla/ — CLI wiring; DI container; no business logic.
- internal/core/ — domain types, enums, pure services.
- internal/ports/ — interfaces for adapters and cross-cutting concerns.
- internal/lang/go/ — Go-specific parsing, build labels, test detection, external_docs.
- internal/lang/go/resolve — Go resolver bridging parser and LSP.
- internal/ingest/ — orchestration services (structural, enrichment, activation).
- internal/retrieval/ — read-path utilities (query, find-references).
- internal/adapters/ — concrete implementations (storage, git, parser, lsp, enrich, ledger, config, observability).
- resources/prompts/ — LLM prompt templates (go:embed).
- testdata/ — small fixtures (non-git), prompt fixtures, schema fixtures.

## Testing Strategy

- Integration-first: real Dgraph, gopls, tree-sitter, and git via testcontainers.
- Fixture repos live in external GitHub repos and are cloned into .test-fixtures/ via Justfile.
- Use just inspect-graph to build a clean Dgraph graph for UI inspection; clean with just dgraph-test-clean.
- Live LLM tests are opt-in (check-llm) and require exported API keys.

## Developer UX and Queries

- CLI retains query and find-references commands (no server required).
- DQL examples and Ratel workflow live in docs/README_NOTES.md.

## Configuration Summary

- Primary config file: hylla.toml with sections [enrichment], [embedding], [dgraph], [lsp], [ingest], [cli].
- Provider fields (MVP):
  - [enrichment]: provider (openai|anthropic), interface (OpenAI: api|codex; Anthropic: api|claude_code), model, version, max_tokens, temperature, timeout, retry_max, budget_calls.
  - [embedding]: provider = openai, interface = api, model, dimensions, timeout, retry_max, budget_calls, budget_inputs.
- Provider fields (Phase 4B):
  - [enrichment]: base_url, headers, extra_body for OpenAI-compatible or Anthropic-compatible endpoints.
  - [embedding]: provider/interface/model/dimensions plus base_url, headers, extra_body for provider selection independent of summaries.
- Precedence: CLI flags > environment variables (HYLLA_*) > hylla.toml > defaults.

## MVP Acceptance Criteria

- Stable IDs across file renames; IDs change only when import paths change (no origin prefixes).
- code.depends_on edges per referenced internal block (structural only).
- Dependency relation maps per block: dependency_relations_project, dependency_relations_third_party, dependency_relations_stdlib.
- Dependency slices + version maps per block: deps_project, deps_third_party, deps_stdlib, deps_third_party_versions, deps_stdlib_versions.
- Docstrings are persisted when available; docstring embeddings and docstring quality enums are stored per node.
- Important comments are extracted into structured JSON with indexed type tags for search.
- SCCs and level assigned for blocks in the touched subgraph.
- Two-phase ingest (Structural -> Enrichment), crash-safe via ingest ledger; idempotent via input_digest.
- Activation sets repo.Metadata.current_snapshot atomically and advances last_processed_commit to target_commit (Phase 4).

## Observability and Ops

- Structured logging (repo_ref, run_id, snapshot); Charmbracelet log for CLI.
- Metrics for diff size, ingest durations, and LLM budgets.
- Tracing spans per port call; inject trace IDs into errors.

## Post-MVP Backlog (Summary)

- Docs/papers ingestion with code->docs/papers edges.
- Optional statement summaries (config-gated).
- Optional external code context (token-limited) for external deps.
- Edge summaries for complex edges if retrieval quality requires it.

## Extensibility Notes

- Adding a language: implement parser + LSP adapters + language module; register in orchestrator; reuse core ports and storage.
- Cross-language import units: define per-language import semantics (import path or module name) while keeping IDs import-path based and origin-prefix free; add package_kind metadata when needed.
- Docs/papers ingestion and external code context are post-MVP.
- Statement summaries are deferred and config-gated if added later.
- Docstrings and comment signals are language-specific, but stored in shared predicates for cross-language querying.
