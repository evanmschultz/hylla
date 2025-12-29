# Hylla Architecture (Hexagonal, Go-first, Multi-language Ready)

Status: Draft aligned with PLAN.md (2025-11-24)

> [!IMPORTANT] NOTE:
>
> 1. Read and address all notes or sections that start with `(CODEX:`

## Goals

-   Hexagonal architecture with strict dependency inversion: domain depends on ports (interfaces), not on adapters.
-   Go-first implementation without future refactor tax when adding new languages.
-   Deterministic, testable pipeline (TDD, table-driven tests, integration via testcontainers).
-   Clear separation of language-agnostic core vs language-specific logic.
-   Dependency injection everywhere; no global singletons.
-   Configuration precedence is explicit: CLI flags > environment variables > `hylla.toml` > defaults.

## Layered View

1. **Domain (core, language-agnostic)**

    - Concepts: Project, Package, Block, Snapshot, RepoRef, Dependency relation enums, Visibility, Build labels.
    - Services (pure functions where possible): ID normalization helpers, snapshot/version arithmetic, SCC/leveling, impacted-set expansion.
    - Interfaces for cross-cutting concerns: Clock, Logger, Tracer, Metrics.

    > [!IMPORTANT] NOTE:
    >
    > 1. All structs here should only have things that are universal across all languages, be language agnostic!

2. **Language Modules**

    - Per language folder under `internal/lang/<language>` implementing:
        - Parsers (Tree-sitter grammars), symbol enumerators.
        - LSP clients (ports implementations) for defs/refs/type info.
        - Build-context handlers (e.g., Go build tags).
        - ID builders (reuse core format rules; language-specific symbol shaping).
    - Expose language-specific DTOs (Data Transfer Objects) that map into core domain types.

    > [!IMPORTANT] NOTE:
    >
    > 1. Explain to user what DTO means

3. **Application / Use-cases**

    - Orchestrators: Ingest (structural → enrichment), Branch copy, Cleanup.
    - Schedulers: work graph for enrichment ordering (SCC/levels), bounded worker pools.
    - Services compose ports and domain logic; no infrastructure details leak in.

4. **Adapters (infrastructure)**
    - Storage: Dgraph v25 (`internal/adapters/storage/dgraph`).
    - Git: go-git diff/rename/copy (`internal/adapters/git/gogit`).
    - Parser: Tree-sitter bindings (`internal/adapters/parser/treesitter`).
    - LSP: gopls (`internal/adapters/lsp/gopls`); future others under `lsp/<lang>`.
    - Enrichment: LLM/embedding providers (`enrich/openai`, `enrich/anthropic`).
    - Ledger: Dgraph or in-memory for tests.
    - Config: `hylla.toml` loader + env + CLI flags precedence.
    - API delivery: CLI retains built-in `query`/`find-references` (no server required). MCP adapter (`internal/adapters/api/mcp`) uses stdio/Unix socket by default (optional HTTP later). GraphQL server is deferred/post-MVP and will only run when explicitly started (opt-in), remaining a thin adapter over application services.

## Package Layout (proposed)

-   `cmd/hylla/` – CLI wiring; DI container; no business logic.
-   `internal/core/` – domain types, enums, value objects, pure services (IDs, snapshots, SCC/leveling, impacted-set).
-   `internal/ports/` – interfaces: StoragePort, GitPort, ParserPort, LSPPort, EnrichmentPort, LedgerPort, Clock, Logger, Metrics, Retriever.
-   `internal/lang/go/` – Go-specific logic (parsing, ID shaping, build labels, test detection).
-   `internal/lang/go/resolve` – Go-specific resolver that combines parser + LSP data into definitions/IDs.
-   `internal/lang/<future>/` – placeholders for other languages.
-   `internal/ingest/` – application services: diff planning, structural writer, enrichment runner, activation, crash-recovery (ledger).
-   `internal/retrieval/` – read-path utilities (hybrid search, FindReferences).
-   `internal/adapters/...` – concrete implementations per port (storage, git, parser, lsp, enrich, ledger, config, observability).
-   `testdata/` – fixture repos, prompt fixtures, schema fixtures.

## Ports & DI Principles

-   All ports live in `internal/ports`; depend only on core types.
-   Adapters implement a single port package; avoid side-effects on import.
-   DI via constructors; pass contexts; wrap errors with `%w` and include `repo_ref`.
-   No global singletons; logging/metrics/tracing passed in.

## Language-Agnostic vs Go-Specific Boundaries

-   Shared ID rules: import-path based; no origin prefixes; SIV major segment honored.
-   Core types (`Project`, `Package`, `Block`) are neutral; language modules supply the data to populate them.
-   Go-specific: build tags/goos/goarch labeling, receiver.method naming, `_test.go` detection, external_docs from gopls; lives under `internal/lang/go`.
-   Future languages add their own parsers/LSP adapters without changing core ingest orchestration.

## Data & Schema Alignment

-   Single Dgraph schema defined in PLAN.md; adapters own install/migrate.
-   Closed-interval versioning with `version_end = MaxInt64` sentinel.
-   Edge facets: relation, async/deferred, line/col, module_version, commits, version bounds.

## Orchestration Flow (per PLAN.md)

1. Preflight (workspace load/build).
2. Diff (go-git with rename/copy).
3. Structural ingest: Tree-sitter enumerate → LSP resolve → IDs → edges/predicates → staged writes with run_id.
4. Enrichment: summaries + embeddings (content & summary), input_digest reuse.
5. Activation: snapshot bump, repo.Metadata, repo.Index update, clear run_id.
6. Cleanup on structural failure: delete staged run_id data.

## Testing Strategy Hooks

-   Integration-first: prefer real storage, git, parser, and LSP via testcontainers and fixture repos.
-   Unit tests are allowed only for pure, deterministic functions (e.g., ID normalization, snapshot math, SCC/leveling).
-   End-to-end: ingest small fixture repo with renames/build tags/std+third-party deps; verify IDs/edges/snapshots/enrichment sequencing.
-   Real provider opt-in tests: LLM/embedding with env-gated keys.

## Observability & Ops

-   Structured logging (repo_ref, run_id, snapshot); use `github.com/charmbracelet/log` for CLI-friendly output.
-   Metrics for diff size, structural/enrichment durations, LLM budgets, retries.
-   Tracing spans per port call; inject trace IDs into errors.

## Extensibility Notes

-   Adding a language: implement parser + LSP adapters + language module; register in orchestrator factory; reuse core ports/storage/enrichment.
-   Adding docs/papers (post-MVP): reuse storage/enrichment; add doc/paper adapters and chunkers; respect edge direction (code → docs/papers) per PLAN backlog.
