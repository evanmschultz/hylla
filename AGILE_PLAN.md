# Hylla Agile Phases (aligned to ARCHITECTURE.md)

Status: 2026-01-30 — Phase 3 complete (enrichment pipeline + structured summaries)

## Phase 0 — Doc Hygiene (Immediate)

Status: Complete (2025-12-26)

-   [x] Reword config precedence note and define DTO; add Charmbracelet logger requirement.
-   [x] Resolve testing note contradiction: integration-first; unit tests only for pure funcs.
-   [x] Make server modes explicit: CLI keeps built-in query/find-refs; MCP stdio default (optional HTTP later); GraphQL deferred and opt-in only.

## Phase 1 — Schema & Infra Baseline

Status: Complete (2025-12-26)

-   [x] Materialize Dgraph v25 schema from ARCHITECTURE.md into `resources/schema/dgraph_v25.dql`; idempotence installer.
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
-   [x] Store dependency relation maps on blocks (`dependency_relations_project|third_party|stdlib`) and make `code.depends_on` structural-only. (ARCHITECTURE.md: Data Model + Edges)
-   [x] Store external dependency version maps (`deps_third_party_versions`, `deps_stdlib_versions` from go.mod/toolchain). (ARCHITECTURE.md: Data Model)
-   [x] Add introduced/definition metadata fields and semantics for versioning (`introduced_*`, `definition_*`, `latest_commit`). (ARCHITECTURE.md: Versioning & Time Travel)
-   [x] Treat rename+modify as definition changes (definition_version_* and commit bounds must advance when content changes across renames). (ARCHITECTURE.md: Processing Pipeline)
-   [x] Close empty packages/projects when their last blocks are deleted (close prior record without creating a new record). (ARCHITECTURE.md: Processing Pipeline)
-   [x] Resolve previous snapshot from repo.Metadata snapshot ledger (non-contiguous version_start supported). (ARCHITECTURE.md: Versioning & Time Travel)
-   [x] Preserve introduced_commit from historical nodes; do not backfill with current commit when missing. (ARCHITECTURE.md: Versioning & Time Travel)

## Phase 3 — Enrichment

-   [x] Phase 3A — Ledger + ports: add EnrichmentPort + LedgerPort + ingest task types/queries; schema + storage updates for ingest.Task (pending → structural_done → enriched) with resume rules.
-   [x] Phase 3B — Structural prerequisites: persist `block.content` during structural ingest; cache LSP hover content (`external_docs`) for external deps; create ingest tasks only after structural txn A succeeds for the full run.
-   [x] Phase 3C — Enrichment pipeline: full structural completion gate; bottom-up summaries + embeddings (block→package→project) with provenance fields. Scheduling is dependency-ready (a node waits only on direct children + direct dependency summaries, no full-level barriers). SCCs summarized as units (shared summary). Idempotency via input_digest with copy-forward of summary/embeddings when unchanged. Crash/resume via ledger (no snapshot advance). Summaries are structured JSON (summary + docstring accuracy/completeness + important comments) with validation, retries, and fallback warnings. Docstring embeddings are required.
-   [x] Phase 3D — Provider adapters: **use official Go SDKs only** (OpenAI `github.com/openai/openai-go`, Anthropic `github.com/anthropics/anthropic-sdk-go`) with input_digest, budgets, retries; MVP embeddings via OpenAI API only (Anthropic lacks embeddings, so OpenAI API key is required even when Anthropic handles summaries), and allow split summary/embedding providers via a composite adapter. Provider-compatibility + embedding provider selection is deferred to Phase 4B.
-   [x] Phase 3E — Prompt templates: **write templates now** as human-readable, dev-editable files under `resources/prompts/blocks/<block_kind>.tmpl` (one per `block_kind`); embed via `go:embed` and use string interpolation with strict validation (missing/extra fields, parse errors) and clear, actionable errors when the template format is invalid.
-   [x] Phase 3F — Integration tests (no mocks): real Dgraph + real provider when env-gated keys are present; otherwise skip. Include crash/resume tests for ledger state.
-   [x] Phase 3G — Minimal fixture repo: external GitHub fixture repos (cloned into `.test-fixtures/` via Justfile) with a few commits to exercise structural failure gating and ledger resume.
-   [x] Activation metadata updates (repo snapshots/commit index) remain in Phase 4; Phase 3 must not advance repo.Metadata snapshots.

### Phase 3 Checklist (implementation order)

1) Ports + core types (EnrichmentPort, LedgerPort, IngestTask, input_digest helpers).
2) Schema + storage updates (`ingest.Task` + enrichment predicates).
3) Structural prerequisites: persist `code.Block.content`, cache `external_docs` (LSP hover content).
4) Enrichment engine: dependency-ready scheduling, SCC unit summaries, roll-ups (block→package→project).
5) Idempotency: input_digest copy-forward for unchanged summaries/embeddings.
6) Crash/resume: ledger states + resume behavior (no deletes on enrichment failure).
7) Provider adapters: OpenAI + Anthropic official SDKs with budgets/retries/timeouts; OpenAI required for embeddings; composite adapter supports split summary/embedding providers.
8) Structured summary output: JSON schema enforcement, validation + retry, fallback warnings, and docstring/important-comment fields persisted; docstring embeddings required.
9) Prompt templates: `resources/prompts/blocks/*.tmpl` + go:embed + strict validation.
10) Tests: Dgraph + ledger + crash/resume + env-gated real providers; external fixture repo(s) via `.test-fixtures/`.

## Phase 4 — Activation & Branch Ops

-   [ ] Activation gating: snapshot bump, current_snapshot set, last_processed_commit/target_commit rules, repo.Index update.
-   [ ] Branch copy/delete with UID remap and fresh metadata.
-   [ ] Config precedence (CLI > env > toml) enforced; Charmbracelet-styled CLI wiring.

## Phase 4B — Provider Compatibility (Parallel Track)

Status: Planned (parallelizable with Phase 4/5; not a blocker for Activation)

-   [ ] Add OpenAI-compatible routing for summaries and embeddings (base_url + headers) using the OpenAI Go SDK request options.
-   [ ] Add Anthropic-compatible routing for summaries (base_url + headers) using the Anthropic Go SDK request options.
-   [ ] Make embedding provider + model configurable (provider/interface/model/base_url/headers), keeping the composite adapter for split summary/embedding providers.
-   [ ] Extend config surface (hylla.toml + env + CLI) to support summary + embedding provider selection and compatibility fields.
-   [ ] Add integration tests with a local HTTP server to assert base_url + headers are honored (no mocks).

## Phase 5 — Fixtures, Tests, CI

-   [ ] Expand external fixture repos under `.test-fixtures/` (GitHub) to cover renames/build tags/std+3p deps, version tags, and multi-commit diffs.
-   [ ] Integration suites (no mocks): storage, diff parity, LSP resolution, ingest E2E, enrichment sequencing; optional real LLM gated by env.
-   [ ] `just check`/`just coverage`; docs for running real-LLM tests.

## Phase 6 — Post-MVP Hooks

-   [ ] GraphQL server adapter (opt-in) over retriever/ingest for remote clients (OSS optional, enterprise hardened).
-   [ ] OSS licensing: use Apache-2.0 for the open-source release.
-   [ ] Additional backlog: docs/papers ingestion, edge summaries, impact-analysis UX.
-   [ ] Metrics/tracing observability adapters (telemetry) and wiring.

## Phase 7 -- Cleanup

-   [ ] Check code quality (good complete comments everywhere, no orphaned dead code, no instances of type Any, etc.)
-   [ ] Tighten external dependency relation precision (avoid package-wide stdlib/third-party overclassification). (ARCHITECTURE.md: Data Model)
-   [ ] Represent build constraint semantics (negation/conjunction) more precisely in build labels. (ARCHITECTURE.md: IDs & Scoping)
-   [ ] Optional statement summaries (config-gated) if we need more granular summaries beyond blocks (deferred due to cost/complexity vs limited MVP value).
-   [ ] Optional external code context (token-limited) for external deps when LSP hover content is insufficient.
-   [ ] Optional guard in WriteEnrichment to validate or group mixed repo_ref/version_start updates (avoid silent skips if future callers mix batches).
-   [ ] Rationale note: block-only summaries are preferred in MVP for cost/latency/complexity; statement summaries can be added later if retrieval quality demands finer granularity.
