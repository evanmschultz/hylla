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
- Configuration precedence is explicit: CLI flags > OS env vars > `.hylla/.env` > nearest `.hylla/config.toml` > global config > defaults.
- Chat defaults live under `[chat]` (provider_ref + model + max_tokens) and can be overridden per chat/session.

## Scope and MVP Boundaries

- In scope now: Go code ingestion, summaries, docstrings, and embeddings (summary/content/docstring).
- Next: docs and papers ingestion are defined as post-MVP phases.
- Out of scope: GraphQL server (optional later), edge summaries, and advanced retrieval heuristics.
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
- external_docs: JSON map depID -> external docstrings (doc comments + stdlib docstrings)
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
- id = project:<module path>; no parent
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
- ingest_snapshot, ingest_snapshot_ledger (structural ingest snapshots + commit ledger)
- last_structural_commit, last_embedding_commit, last_enrichment_commit
- latest_tag (latest reachable git tag at ingest time)
- latest_release (latest GitHub release tag at ingest time)
- module_version (exact semver tag or pseudo-version; `0` when no semver tags exist; use commit hashes in that case)
- enrichment_models, embedding_model
- enrichment_mode (structural_only|embeddings_only|full_enrichment)
- summary_available, embedding_mode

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

## Planned Phase 7 Metadata (Quality + Risk Signals)

Planned additions (not yet implemented) to capture deterministic metrics and
LLM advisory signals. These should be stored as explicit predicates or as
typed JSON blobs with clear versioning and provenance.

Node-level (code.Block / code.Package / code.Project):

- Deterministic metrics: docstring coverage, complexity (cyclomatic, nesting),
  coupling (fan-in/out), churn (recent changes), test density, lint findings.
- LLM advisory signals: docstring accuracy, summary clarity, risk flags, each
  with confidence + short reasoning (never treated as ground truth).
- Sources + evidence: tool versions, rule sets, and timestamps.

Repo-level (repo.Metadata):

- `scorecard`: JSON dict of category scores (docs, complexity, testing,
  security, dependency health, freshness), with `coverage`, `confidence`, and
  `llm_contrib_pct`.
- `scorecard_sources`: OSV, deps.dev, Go vuln DB, OpenSSF Scorecard, optional
  Libraries.io, with versions + timestamps.
- `scorecard_generated_at`: time the rollup was computed.
- `vulnerability_summary`: counts by severity, affected packages, and
  confidence; do not auto-file issues.

Rollup guidance:
- Weighted aggregation: `sum(weight * value * confidence) / sum(weight * confidence)`
- Store per-category details and confidence so downstream tools can explain
  the scorecard and filter by trust level.

References:
- OSV API: https://google.github.io/osv.dev/
- deps.dev API: https://docs.deps.dev/api/v3/
- Go vulnerability database: https://go.dev/doc/security/vuln/database
- OpenSSF Scorecard: https://www.scorecard.dev/
- Libraries.io API: https://libraries.io/api

## Processing Pipeline (Structural -> Enrichment -> Activation)

1. Preflight
   - Resolve repo_ref, target commit, and previous snapshot (from snapshot_ledger).
   - Compute git diff with rename/copy detection.

2. Structural ingest (deterministic)
   - Tree-sitter enumerates declarations and docstrings (file/package comments and decl comments, including grouped decls); gopls resolves definitions and references, while stdlib docstrings are loaded from stdlib source when needed.
   - Blocks are declaration-granularity for Go (no statement-level nodes in MVP). Other languages should match or exceed this granularity when added.
   - Build IDs and dependency edges; compute SCCs and levels on impacted subgraph.
   - Write data with run_id staging; rollback on failure.
   - Do not advance snapshots on structural failure.

3. Enrichment modes (optional)
   - `structural_only`: no LLM calls.
   - `embeddings_only`: content/docstring embeddings only (no summaries).
   - `full_enrichment`: summaries + embeddings.
   - Repo metadata records `enrichment_mode`, `summary_available`, and
     `embedding_mode` so queries can fail fast when summaries/embeddings are
     unavailable.
   - `embedding_mode` values:
     - `content_docstring` (embeddings-only)
     - `summary_content_docstring` (full enrichment)

4. Enrichment (LLM)
   - Runs only after structural completion for the run.
   - Dependency-ready scheduling (no level barriers); SCCs summarized as units.
   - Containment edges make parents wait on child summaries; child blocks do not wait on ancestor summaries to avoid cycles.
   - Bottom-up rollups: blocks -> packages -> projects.
   - Idempotency via input_digest; reuse summaries/embeddings when unchanged.
   - Summaries return structured JSON: summary + docstring eval + important comments; parse/validate with retries and fail if invalid.
   - Crash/resume via ledger (ingest.Task) without snapshot advance.

5. Activation (Phase 4)
   - Snapshot bump, repo.Metadata updates, repo.Index write, clear run_id.

## Summaries and Embeddings

- external_docs captures docstrings for external deps during structural ingest (stdlib + third-party).
- Prompt assembly enforces a 70% context window budget using tiktoken token counts and structured model context windows; stdlib docstrings are dropped first, then third-party docstrings, and failures are logged as `summary_failure_run_...` artifacts.
- Fantasy providers (openai, anthropic, openrouter, openai-compat, azure, bedrock, google) power summaries/embeddings; embeddings supported for OpenAI + OpenAI-compatible providers (openrouter/openai-compat/azure), Anthropic remains summary-only.
- Docstring embeddings are generated for docstrings captured during structural ingest.
- LLM output is structured JSON and includes summary + docstring accuracy/completeness + important comments.
- Structured outputs use JSON schema; Fantasy providers use ObjectMode (auto|json|tool|text), with openrouter/openaicompat normalized to tool/text.
- Structured summary models must be allowlisted in resources/llm/structured_models.json; Hylla fails fast if a structured model is not approved.
- Providers are independently selectable (provider_ref); composite adapter remains for split summary vs embedding providers.
- Prompt templates live in resources/prompts/blocks/*.tmpl, embedded via go:embed with strict validation.
- Prompt caching should be enabled when providers support it; templates must keep
  static content first to maximize cache hits, and each template must include
  examples for score calibration (high/medium/low). Prompt caching must be
  configurable per provider (provider-specific options + per-request overrides
  where supported); avoid model-specific caching knobs unless a provider API
  requires it.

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
- internal/cli/ — CLI commands, interactive flows, and runtime wiring.
- internal/cli/tui/ — Bubble Tea + Huh TUI screens and chat UI.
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

## MCP Query Surface (DQL-first)

- MCP uses DQL as the single query language (native Dgraph).
- MCP query tool is read-only DQL; **no raw DQL mutations** via MCP.
- Mutations run through explicit MCP tools (ingest/rebuild/activate) and are
  surfaced as long-running tasks with task IDs + progress notifications.
- MCP control tools include `hylla.graph.list` and `hylla.config.refresh` for
  refreshing the graph registry when config/manifest files change (optional
  config path override supported).
- Guardrails are mandatory: explicit limits required, hard cap of 50 unique
  nodes per response, capped recurse depth, timeouts, and cost budgets.
- MCP transport uses Streamable HTTP; stdio is not supported.
- Search tools (`hylla.search`, `hylla.search.keyword`, `hylla.search.vector`)
  default `node_type` to `block` when omitted to keep code retrieval block-first.
- Keyword search, graph navigation, and vector similarity are composed as
  separate MCP tool calls (not a single combined query primitive).
- `expand(_all_)` is allowed only through helper operations; ad-hoc DQL must
  request explicit fields.
- Multi-graph selection is explicit when multiple graphs are configured.
  Cross-graph queries are executed and merged by MCP, not Dgraph.
- Graph registry lives in `.hylla/config.toml` and supports multiple local + remote
  graphs; remote defaults to Hylla (`backend = "hylla"`).
- Repo-local graphs are auto-discovered from `.hylla/graph/graph.toml` and
  treated as the default graph for the current working directory.

## Configuration Summary

- Primary config file: `.hylla/config.toml` with sections [providers], [enrichment], [embedding], [chat], [dgraph], [lsp], [ingest], [cli], [mcp], [graphs].
- API keys live in environment variables (or `.hylla/.env`), not TOML.
- Provider registry fields:
  - [providers.<name>]: type (openai|anthropic|openai-compat|openrouter|azure|bedrock|google), api_key_env, base_url, headers, object_mode, provider_options, use_responses_api.
- Provider selection:
  - [enrichment]: provider_ref, model, version, max_tokens, temperature, timeout, retry_max, budget_calls.
  - [embedding]: provider_ref, model, dimensions, timeout, retry_max, budget_calls, budget_inputs.
- MCP + graph registry:
  - [mcp]: default_graph, strict_graph_ref, discover_repo_graph,
    discover_local_graphs, local_graph_paths.
  - [graphs.<name>]: backend (dgraph|hylla), addr/base_url, auth_env, graph_dir.
- Precedence: CLI flags > environment variables (HYLLA_*) > nearest `.hylla/config.toml` > global config > defaults.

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
