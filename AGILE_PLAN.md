# Hylla Agile Phases (aligned to PLAN.md & ARCHITECTURE.md)

Status: 2025-12-26 — CLI default direct retrieval; MCP stdio; GraphQL deferred/opt-in

## Phase 0 — Doc Hygiene (Immediate)

Status: Complete (2025-12-26)

-   [x] Reword config precedence note and define DTO; add Charmbracelet logger requirement.
-   [x] Resolve testing note contradiction: integration-first; unit tests only for pure funcs.
-   [x] Make server modes explicit: CLI keeps built-in query/find-refs; MCP stdio default (optional HTTP later); GraphQL deferred and opt-in only.

## Phase 1 — Schema & Infra Baseline

Status: Complete (2025-12-26)

-   [x] Materialize Dgraph v25 schema from PLAN.md into `resources/schema/dgraph_v25.dql`; idempotence installer.
-   [x] Ports defined; DI skeleton in `cmd/hylla`; logger wired (metrics/tracing deferred).
-   [x] Storage adapter tests (testcontainers-go) for schema install + version interval behaviors.

## Phase 2 — Structural Ingest (Go-first)

-   [ ] Core + ports first: add `internal/core` domain types and `internal/ports` (Storage, GitDiff, Parser, LSP, IDBuilder, BuildLabeler, TestDetector, Clock). Add `internal/lang/go` DTOs and Go-specific helpers (ID shaping, build tags, `is_test`, `internal`).
-   [ ] Adapters: git (rename/copy), parser (Tree-sitter), LSP (gopls), ID builder, build labels, is_test detection.
-   [ ] Structural ingest pipeline: diff → plan → parse → resolve → write to Dgraph with `run_id` staging; rollback on failure. (Integration-first: real Dgraph, real gopls, real tree-sitter; avoid mocks.)
-   [ ] SCC + level computation on impacted subgraph; dependency slices and receiver_type edges.
-   [ ] Tooling requirements & errors: `gopls` must be installed on PATH (preflight check with clear fix instructions). Tree-sitter uses Go bindings (cgo/toolchain required when building from source).

## Phase 3 — Enrichment

-   [ ] EnrichmentPort adapters (OpenAI/Anthropic) with input_digest, budgets, retries.
-   [ ] Bottom-up summaries + embeddings (block→package→project) with provenance fields.
-   [ ] Crash/resume between structural txn A and enrichment txn B via ledger.
-   [ ] Integration tests (no mocks): real Dgraph + real provider when env-gated keys are present; otherwise skip.

## Phase 4 — Activation & Branch Ops

-   [ ] Activation gating: snapshot bump, current_snapshot set, last_processed_commit/target_commit rules, repo.Index update.
-   [ ] Branch copy/delete with UID remap and fresh metadata.
-   [ ] Config precedence (CLI > env > toml) enforced; Charmbracelet-styled CLI wiring.

## Phase 5 — Fixtures, Tests, CI

-   [ ] MIT-licensed fixture repo under `testdata/fixture-repo/.git` with renames/build tags/std+3p deps.
-   [ ] Integration suites (no mocks): storage, diff parity, LSP resolution, ingest E2E, enrichment sequencing; optional real LLM gated by env.
-   [ ] `just check`/`just coverage`; docs for running real-LLM tests.

## Phase 6 — Post-MVP Hooks

-   [ ] GraphQL server adapter (opt-in) over retriever/ingest for remote clients (OSS optional, enterprise hardened).
-   [ ] OSS licensing: use Apache-2.0 for the open-source release.
-   [ ] Additional backlog: docs/papers ingestion, edge summaries, impact-analysis UX.
-   [ ] Metrics/tracing observability adapters (telemetry) and wiring.

## Phase 7 -- Cleanup

-   [ ] Check code quality (good complete comments everywhere, no orphaned dead code, no instances of type Any, etc.)
