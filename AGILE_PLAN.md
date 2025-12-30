# Hylla Agile Phases (aligned to PLAN.md & ARCHITECTURE.md)

Status: 2025-12-29 — Phase 2 complete (structural ingest + versioning correctness)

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

Status: Complete (2025-12-29)

-   [x] Core + ports first: add `internal/core` domain types and `internal/ports` (Storage, GitDiff, Parser, LSP, IDBuilder, BuildLabeler, TestDetector, Clock). Add `internal/lang/go` DTOs and Go-specific helpers (ID shaping, build tags, `is_test`, `internal`).
-   [x] Adapters: git (rename/copy), parser (Tree-sitter), LSP (gopls), ID builder, build labels, is_test detection.
-   [x] Structural ingest pipeline: diff → plan → parse → resolve → write to Dgraph with `run_id` staging; rollback on failure. (Integration-first: real Dgraph, real gopls, real tree-sitter; avoid mocks.)
-   [x] SCC + level computation on impacted subgraph; dependency slices and receiver_type edges.
-   [x] AST-based dependency relation classification for `code.depends_on` (calls/uses_type/reads/writes/converts/asserts/embeds/implements/panics).
-   [x] Expand integration coverage for build tags, test entrypoints, and dependency edges (no mocks).
-   [x] Tooling requirements & errors: `gopls` must be installed on PATH (preflight check with clear fix instructions). Tree-sitter uses Go bindings (cgo/toolchain required when building from source).
-   [x] Store dependency relation maps on blocks (`dependency_relations_project|third_party|stdlib`) and make `code.depends_on` structural-only. (PLAN.md §3 code.Block predicates, §3 Edges, §3 Three Dependency Slices)
-   [x] Store external dependency version maps (`deps_third_party_versions`, `deps_stdlib_versions` from go.mod/toolchain). (PLAN.md §3 code.Block predicates, §3 code.Project, §3 Three Dependency Slices)
-   [x] Add introduced/definition metadata fields and semantics for versioning (`introduced_*`, `definition_*`, `latest_commit`). (PLAN.md §3 Shared predicates, §3 code.Block predicates, §3 code.Package, §3 code.Project)
-   [x] Treat rename+modify as definition changes (definition_version_* and commit bounds must advance when content changes across renames). (PLAN.md §4 Two-phase ingest, diff semantics)
-   [x] Close empty packages/projects when their last blocks are deleted (close prior record without creating a new record). (PLAN.md §4 Two-phase ingest)
-   [x] Resolve previous snapshot from repo.Metadata snapshot ledger (non-contiguous version_start supported). (PLAN.md §3 repo.Metadata, §4 Two-phase ingest)
-   [x] Preserve introduced_commit from historical nodes; do not backfill with current commit when missing. (PLAN.md §3 Shared predicates)

## Phase 3 — Enrichment

-   [x] Phase 3A — Ledger + ports: add EnrichmentPort + LedgerPort + ingest task types/queries; schema + storage updates for ingest.Task (pending → structural_done → enriched) with resume rules.
-   [x] Phase 3B — Structural prerequisites: persist `block.content` during structural ingest; cache LSP hover content (`external_docs`) for external deps; create ingest tasks only after structural txn A succeeds for the full run.
-   [x] Phase 3C — Enrichment pipeline: full structural completion gate; bottom-up summaries + embeddings (block→package→project) with provenance fields. Scheduling is dependency-ready (a node waits only on direct children + direct dependency summaries, no full-level barriers). SCCs summarized as units (shared summary). Idempotency via input_digest with copy-forward of summary/embeddings when unchanged. Crash/resume via ledger (no snapshot advance).
-   [x] Phase 3D — Provider adapters: **use official Go SDKs only** (OpenAI `github.com/openai/openai-go`, Anthropic `github.com/anthropics/anthropic-sdk-go`) with input_digest, budgets, retries; embeddings via OpenAI API only (Anthropic lacks embeddings, so OpenAI API key is required even when Anthropic handles summaries), and allow split summary/embedding providers via a composite adapter.
-   [x] Phase 3E — Prompt templates: **write templates now** as human-readable, dev-editable files under `resources/prompts/blocks/<block_kind>.tmpl` (one per `block_kind`); embed via `go:embed` and use string interpolation with strict validation (missing/extra fields, parse errors) and clear, actionable errors when the template format is invalid.
-   [x] Phase 3F — Integration tests (no mocks): real Dgraph + real provider when env-gated keys are present; otherwise skip. Include crash/resume tests for ledger state.
-   [x] Phase 3G — Minimal fixture repo: create a small local `testdata/fixture-repo/.git` with a few commits to exercise structural failure gating and ledger resume (no network dependency).
-   [x] Activation metadata updates (repo snapshots/commit index) remain in Phase 4; Phase 3 must not advance repo.Metadata snapshots.

### Phase 3 Checklist (implementation order)

1) Ports + core types (EnrichmentPort, LedgerPort, IngestTask, input_digest helpers).
2) Schema + storage updates (`ingest.Task` + enrichment predicates).
3) Structural prerequisites: persist `code.Block.content`, cache `external_docs` (LSP hover content).
4) Enrichment engine: dependency-ready scheduling, SCC unit summaries, roll-ups (block→package→project).
5) Idempotency: input_digest copy-forward for unchanged summaries/embeddings.
6) Crash/resume: ledger states + resume behavior (no deletes on enrichment failure).
7) Provider adapters: OpenAI + Anthropic official SDKs with budgets/retries/timeouts; OpenAI required for embeddings; composite adapter supports split summary/embedding providers.
8) Prompt templates: `resources/prompts/blocks/*.tmpl` + go:embed + strict validation.
9) Tests: Dgraph + ledger + crash/resume + env-gated real providers; minimal fixture repo.

## Phase 4 — Activation & Branch Ops

-   [ ] Activation gating: snapshot bump, current_snapshot set, last_processed_commit/target_commit rules, repo.Index update.
-   [ ] Branch copy/delete with UID remap and fresh metadata.
-   [ ] Config precedence (CLI > env > toml) enforced; Charmbracelet-styled CLI wiring.

## Phase 5 — Fixtures, Tests, CI

-   [ ] Expand local fixture repo under `testdata/fixture-repo/.git` to cover renames/build tags/std+3p deps, version tags, and multi-commit diffs (no network dependency).
-   [ ] Integration suites (no mocks): storage, diff parity, LSP resolution, ingest E2E, enrichment sequencing; optional real LLM gated by env.
-   [ ] `just check`/`just coverage`; docs for running real-LLM tests.

## Phase 6 — Post-MVP Hooks

-   [ ] GraphQL server adapter (opt-in) over retriever/ingest for remote clients (OSS optional, enterprise hardened).
-   [ ] OSS licensing: use Apache-2.0 for the open-source release.
-   [ ] Additional backlog: docs/papers ingestion, edge summaries, impact-analysis UX.
-   [ ] Metrics/tracing observability adapters (telemetry) and wiring.

## Phase 7 -- Cleanup

-   [ ] Check code quality (good complete comments everywhere, no orphaned dead code, no instances of type Any, etc.)
-   [ ] Tighten external dependency relation precision (avoid package-wide stdlib/third-party overclassification). (PLAN.md §3 dependency_relations_*)
-   [ ] Represent build constraint semantics (negation/conjunction) more precisely in build labels. (PLAN.md §2 Build Context)
-   [ ] Optional statement summaries (config-gated) if we need more granular summaries beyond blocks (deferred due to cost/complexity vs limited MVP value).
-   [ ] Optional external code context (token-limited) for external deps when LSP hover content is insufficient.
-   [ ] Optional guard in WriteEnrichment to validate or group mixed repo_ref/version_start updates (avoid silent skips if future callers mix batches).
-   [ ] Rationale note: block-only summaries are preferred in MVP for cost/latency/complexity; statement summaries can be added later if retrieval quality demands finer granularity.
