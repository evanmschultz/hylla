# Hylla Agile Phases (aligned to ARCHITECTURE.md)

Status: 2026-01-30 — Phase 3 complete (enrichment pipeline + structured summaries)

## Dogfood Corrections (2026-02-03)

-   [x] Require commit-hash refs when repos lack semver tags; record module_version as 0.
-   [ ] Fix private GitHub `repo_url` ingest auth: `resolveRepoSource` rewrites to HTTPS and clones via go-git without configured credentials, so private repos fail unless users ingest from a local `repo_dir`. Add credentialed clone support (PAT and/or SSH agent) plus tests.
-   [ ] Populate `external_docs` with hover-first + doc-comment fallback for external deps.
-   [ ] Persist `code.defines_value_of` edges for explicit const/var type annotations.
-   [ ] Fall back to module package docstrings when root package is absent.
-   [ ] Default MCP queries to `version_end == MaxInt64` to avoid duplicates.
-   [ ] Make `embeddings_only` ingest crash-resumable (ledger or incremental writes) and add a resume test.
-   [ ] Unify post-structural logging/progress across `embeddings_only` and `full_enrichment` so update/inspect flows share one mode-agnostic processor contract for completed/total semantics, `INFO` vs `DEBUG` policy, and process-log summaries.
-   [ ] Fix the TUI ingest/update process-log pane scrolling regression; manual dogfooding shows log scrolling no longer works reliably, so investigate the pane behavior and restore expected scrolling before the next TUI pass is considered complete.

## Phase 0 — Doc Hygiene (Immediate)

Status: Complete (2025-12-26)

-   [x] Reword config precedence note and define DTO; add Charmbracelet logger requirement.
-   [x] Resolve testing note contradiction: integration-first; unit tests only for pure funcs.
-   [x] Make server modes explicit: CLI keeps built-in query/find-refs; MCP ships with Streamable HTTP (HTTP-only default); DQL is the MCP query language; GraphQL is optional and deferred.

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
-   [x] Phase 3C — Enrichment pipeline: full structural completion gate; bottom-up summaries + embeddings (block→package→project) with provenance fields. Scheduling is dependency-ready (a node waits only on direct children + direct dependency summaries, no full-level barriers). SCCs summarized as units (shared summary). Idempotency via input_digest with copy-forward of summary/embeddings when unchanged. Crash/resume via ledger (no snapshot advance). Summaries are structured JSON (summary + docstring accuracy/completeness + important comments) with validation and retries; failures abort enrichment. Docstring embeddings are required.
-   [x] Phase 3D — Provider adapters: Fantasy-based providers with structured outputs + embeddings; composite adapter supports split summary/embedding providers. (Superseded by Phase 5B cleanup removing SDK-only paths.)
-   [x] Phase 3E — Prompt templates: **write templates now** as human-readable, dev-editable files under `resources/prompts/blocks/<block_kind>.tmpl` (one per `block_kind`); embed via `go:embed` and use string interpolation with strict validation (missing/extra fields, parse errors) and clear, actionable errors when the template format is invalid.
-   [x] Phase 3F — Integration tests (no mocks): real Dgraph + real provider when env-gated keys are present; otherwise skip. Include crash/resume tests for ledger state.
-   [x] Phase 3G — Minimal fixture repo: external GitHub fixture repos (cloned into `.test-fixtures/` by tracked verification targets) with a few commits to exercise structural failure gating and ledger resume.
-   [x] Activation metadata updates (repo snapshots/commit index) remain in Phase 4; Phase 3 must not advance repo.Metadata snapshots.

### Phase 3 Checklist (implementation order)

1) Ports + core types (EnrichmentPort, LedgerPort, IngestTask, input_digest helpers).
2) Schema + storage updates (`ingest.Task` + enrichment predicates).
3) Structural prerequisites: persist `code.Block.content`, cache `external_docs` (LSP hover content).
4) Enrichment engine: dependency-ready scheduling, SCC unit summaries, roll-ups (block→package→project).
5) Idempotency: input_digest copy-forward for unchanged summaries/embeddings.
6) Crash/resume: ledger states + resume behavior (no deletes on enrichment failure).
7) Provider adapters: Fantasy provider adapters with budgets/retries/timeouts; composite adapter supports split summary/embedding providers.
8) Structured summary output: JSON schema enforcement, validation + retry, and docstring/important-comment fields persisted; docstring embeddings required (invalid payloads fail).
9) Prompt templates: `resources/prompts/blocks/*.tmpl` + go:embed + strict validation.
10) Tests: Dgraph + ledger + crash/resume + env-gated real providers; external fixture repo(s) via `.test-fixtures/`.

## Phase 4 — Activation & Branch Ops

-   [x] Activation gating: snapshot bump, current_snapshot set, last_processed_commit/target_commit rules, repo.Index update.
-   [x] Branch copy/delete with UID remap and fresh metadata.
-   [x] Config precedence (CLI > env > toml) enforced; Charmbracelet-styled CLI wiring.

## Phase 5 — Fixtures, Tests, CI

-   [x] Expand external fixture repos under `.test-fixtures/` (GitHub) to cover renames/build tags/std+3p deps, version tags, and multi-commit diffs.
-   [x] Integration suites (no mocks): storage, diff parity, LSP resolution, ingest E2E, enrichment sequencing; optional real LLM gated by env.
-   [x] `mage check` plus coverage enforcement; docs for running real-LLM tests.

## Phase 5B — Provider Compatibility (Parallel Track)

Status: Complete (2026-01-31)

-   [x] Add provider registry in `.hylla/config.toml`: [providers.<name>] with type (openai|anthropic|openai-compat|openrouter|azure|bedrock|google), api_key_env, base_url, headers, object_mode, provider_options, use_responses_api.
-   [x] Add provider_ref for [enrichment] and [embedding]; make embedding provider explicit (no legacy fallback).
-   [x] Remove legacy provider/interface/base_url/headers/extra_body fields and SDK adapters; Fantasy is the only LLM API.
-   [x] Add Fantasy adapter(s) using charm.land/fantasy; composite remains the split point.
-   [x] Support Fantasy structured outputs via ObjectMode (auto|json|tool|text) with provider-specific normalization (openrouter/openaicompat use tool/text).
-   [x] Temporary go.mod replace for fantasy embeddings fork until upstream merges.
-   [x] Add `.hylla/config.example.toml` and gitignore `.hylla/config.toml` for dogfooding.
-   [x] Tests: config precedence + provider_ref selection; fantasy wiring; env-gated live tests for fantasy only.
-   [x] Enforce structured summary model allowlist (resources/llm/structured_models.json) with fail-fast errors when a schema model is not approved.

## Phase 6 — Post-MVP Hooks

> [!IMPORTANT] NOTE
> This phase needs to be planned out and broken up into smaller phases
> For instance we need to plan if we should break things up into separate modules for instance one that is the "graph", one uses that for docs, papers, etc., and one for code, both the code and docs modules would rely on the "graph" one under the hood and the code one would use the docs one to create a connection between them we need to discuss the overall plan and decide what would be best for this!

-   [x] MCP (DQL-first) — **required for dogfooding before all other Phase 6 work**.
    - Explicit graph selection when multiple graphs exist (local + remote).
    - Graph registry in `.hylla/config.toml`; multiple local + remote graphs; remote defaults to Hylla (`backend = "hylla"`).
    - Read-only DQL queries (no raw DQL mutations); mutations via MCP tools + tasks.
    - Guardrails: hard cap 50 unique nodes, explicit limits required, recurse caps, timeouts/cost.
      `expand(_all_)` is helper-only.
    - Named DQL helper operations + ad-hoc DQL (both guardrailed).
    - Hybrid search helper (keyword + vector) with per-node dedupe metadata and source counts.
    - Streamable HTTP from day one (HTTP-only default); task IDs + progress notifications for long jobs.
    - Add MCP health endpoint (`GET /mcp/health`) for readiness checks (currently missing; 404).
    - MCP HTTP compatibility: expose standard `/mcp/*` endpoints (`/mcp/initialize`, `/mcp/tools/list`, `/mcp/tools/call`)
      so Codex can auto-discover tools without manual JSON-RPC session handling.
    - Enrichment modes: `structural_only`, `embeddings_only`, `full_enrichment` with repo metadata flags to fail fast.
    - `embedding_mode` values: `content_docstring` and `summary_content_docstring`.
    - OSS MCP returns explicit errors for remote Hylla backends until enterprise service wiring lands.
    - Repo-local graph discovery via `.hylla/graph/graph.toml`; opt-in local discovery across paths.
    - Dev UX: local run currently requires Dgraph + Hylla MCP as separate processes. Provide a **single-command** UX
      (Bubble Tea TUI) to start Dgraph + MCP (and optional Ratel) with clear logs and shutdown handling. In progress:
      the TUI now starts Dgraph containers, runs MCP servers, shows logs, and supports chat; Ratel remains manual.
    - Multi-instance: make it easy to run multiple Dgraph instances (ports + graph_dir) and point the MCP registry
      at multiple endpoints simultaneously; document “named instances” + port templates for local dev. In progress:
      the TUI supports multiple Dgraph containers and MCP servers per session.
      Runtime MCP registry entries are now pruned when instances stop (running-only state), and TUI startup
      auto-attaches reachable preexisting local MCP servers.
    - Dogfood blocker (2026-02-16): graph chat planner can loop on tool calls and fail with `planner exceeded 8 steps`
      without returning a final answer. The current `Step x/8` flow is hardcoded, so the UI always implies exactly
      8 planner steps regardless of task complexity. Replace this with dynamic planning limits/progress that reflect
      real work needed per turn (and are configurable), improve finalization/repair logic for placeholder planner
      responses, and add tests that force multi-step tool plans to complete with a user-facing final answer.
    - Dogfood blocker (2026-02-16): graph chat currently renders pseudo-streamed text from an already-complete response,
      so users do not receive true token-by-token output. Implement real provider streaming for planner and final
      responses (including tool-call progress updates) so content is rendered incrementally while work is happening.
    - Dogfood blocker (2026-02-17): planner repo discovery is using retrieval-style `hylla.search` (`query="*"`,
      `node_type=project|any`) as if it were an enumeration API, which can return empty results even when repos exist.
      Add a deterministic `hylla.repo.list` MCP tool for repo enumeration (latest version only by default), and update
      graph chat to use `hylla.repo.list` for "list repos" intent instead of wildcard search.
    - Dogfood blocker (2026-02-17): repo/project terminology is currently ambiguous in assistant responses. Align chat
      language with architecture semantics: repository inventory should come from repo-level records, while `code.Project`
      remains module-level (multiple projects can exist per repo). Add prompt and post-processing guardrails so answers
      explicitly distinguish repo, project/module, and graph scope.
    - Dogfood blocker (2026-02-17): planner progress accounting is confusing because multiple sub-events reuse the same
      step index (`Step N` repeated for planning/tool_start/tool_done), so users cannot tell whether work advanced.
      Split planner-phase progress from tool-event progress and render monotonic counters for each (e.g.,
      `Planner step 2/5`, `Tool call 3/7`) with explicit current action text.
    - Dogfood blocker (2026-02-20): graph chat planner/final-answer behavior regressed in the SPA refactor. The model
      can stop early with non-answer placeholder text, while heuristic fallback/repair paths can suppress proper final
      synthesis and increase end-to-end latency. Rework planner/finalization orchestration so the LLM reliably completes
      user requests, remove or narrow heuristic branches that short-circuit valid completions, and add regression tests
      for "answer not produced" and "early stop" scenarios.
    - Dogfood blocker (2026-02-20): planner progress rows now consume too much chat viewport space for long turns.
      Keep planner/tool execution visibility, but add an explicit hide/reveal control for planner steps so users can
      collapse progress noise while preserving status/spinner signals and full trace availability when expanded.
    - Dogfood blocker (2026-02-17): graph chat currently over-relies on planner free-form decisions for simple intents
      ("list tools", "list graphs", "list repos"). Add deterministic intent routing in the app layer for these commands,
      bypassing multi-step planner loops and reducing model variance/latency.
    - Dogfood blocker (2026-02-17): tool failures in progress UI are too generic (`tool ... returned an error`) and hide
      actionable details (validation/guardrail/message). Surface normalized error summaries from MCP tool responses in the
      progress pane so users can immediately correct inputs.
-   [ ] Distribution plan: release binaries + Homebrew/Scoop/apt/yum packaging; document install + upgrades.
-      - Release artifacts: signed `hylla` binary for macOS/Linux/Windows (checksums + release notes).
-      - Package managers: Homebrew (tap), Scoop/winget (Windows), apt/yum (Linux).
-      - Prefer a single binary (`hylla`) with an MCP subcommand; optionally ship a `hylla-mcp` shim/alias in packages for MCP-only users.
-   [ ] Global config support for installable binaries (OS-specific config path + precedence).
-      - Global config: `${XDG_CONFIG_HOME:-~/.config}/hylla/config.toml`
-      - Precedence: CLI `--config` > `HYLLA_CONFIG` > nearest repo `.hylla/config.toml` > global config > defaults.
-   [ ] Runtime home + log/state path policy (dev vs installed parity; no system-root writes).
-      - Dev/source checkout: keep runtime artifacts local to repo `.hylla/` for dogfooding/debugging.
-      - Installed binary: use user-scoped OS paths by default (XDG/AppData), with `HYLLA_HOME` override for all runtime artifacts.
-      - Unify path policy across config/env/logs/tmp so `.env`, logs, caches, and temp clones resolve from one runtime root.
-      - Keep logs user-scoped by default; stdout/stderr-first for managed/server deployments, file logging configurable via `--log-file` / `HYLLA_LOG_FILE` / `[cli].log_file`.
-   [ ] MCP tool to file **Hylla-repo** GitHub issues for Hylla-specific problems
      (including missing structured-output models) when a user/agent explicitly
      wants to report something telemetry would not catch.
-   [ ] Hylla-repo MCP issues must always append a fixed Hylla footer so we can
      identify programmatic origin (non-configurable; no special attribution
      beyond the footer).
-   [ ] Hylla-repo MCP issue template (required fields + footer):
      - Required fields: issue_type, summary, expected_vs_actual, repo_ref,
        commit_sha, hylla_version, os/arch, provider_ref + model, graph_ref,
        error_snippet (redacted), and evidence link for allowlist requests.
      - Fixed footer (always appended):
        `Created via Hylla MCP | hylla_version=<v> | request_id=<id>`
-   [ ] Advanced LSP benchmark suite (post-MCP): fixtures + tests to validate
      goroutine/resource leaks, context misuse, lock hazards, data races,
      error-handling gaps, panic paths, and logging gaps.
-   [ ] GraphQL server adapter (opt-in, deferred). Only revisit if DQL proves insufficient.
-   [ ] OSS licensing: use Apache-2.0 for the open-source release.
-   [ ] Additional backlog: docs/papers ingestion, edge summaries, impact-analysis UX.

## Phase 7 -- Telemetry + Cleanup

-   [ ] Telemetry + observability (Hylla-only; **research/discussion required
      before implementation**):
      - Event schema: MCP errors, ingest/enrichment failures, structured-output
        schema failures, allowlist misses, provider/Dgraph errors.
      - Proposed event fields: event_id, occurred_at, hylla_version, command,
        repo_ref_hash, graph_ref, provider_ref + model, error_kind, error_stage,
        error_snippet (redacted), duration_ms, retry_count.
      - Privacy/opt-in: redact secrets, avoid source/code content by default,
        hash repo refs, configurable sampling.
      - Sampling: opt-in, default off; send all fatal errors, sample warnings,
        throttle repeats via event_id + dedupe window.
      - Pipeline: local buffer + batch, retries/backoff, rate limiting + dedupe,
        HTTPS transport to telemetry endpoint, storage + dashboards + alerting.
      - Telemetry does **not** auto-file GitHub issues; Hylla-repo issues are
      filed via MCP only when a user/agent explicitly reports.
-   [ ] Quality + risk metadata (deterministic-first; **research/discussion required**):
      - Node-level deterministic metrics (doc coverage, complexity, churn,
        coupling, test density, lint findings).
      - LLM advisory signals with confidence + reasoning; never treated as
        ground truth.
      - Repo-level scorecard rollup (category scores + coverage + confidence
        + LLM contribution percentage) stored on repo.Metadata.
      - Data sources: OSV (vulns), deps.dev (deps + metadata), Go vuln DB,
        OpenSSF Scorecard, optional Libraries.io (rate-limited).
      - Fail-safe: OSV is an aggregator; corrections go to upstream sources.
        If upstream is unresponsive, file OSV `data quality` issues.
      - Post-release final addition: automated OSV issue submission after
        extensive validation (no auto-issue before release).
      - Prompt caching enabled for supported providers; templates must include
        examples for score calibration (high/medium/low).
      - Add provider-level prompt caching configuration (provider-specific
        options, allow per-request overrides). Avoid model-specific caching
        knobs unless a provider’s API explicitly requires it.
-   [ ] Defer cross-repo issue/PR creation (with configurable credit footer) to a
      later phase (likely Phase 8); requires planning and discussion.

## Phase 7B -- Allowlist Automation + Micro Releases (Post Phase 7)

-   [ ] Daily CI job to refresh structured-output allowlist:
      - Call provider "list models" APIs.
      - Codex verifies **explicit** structured-output guarantees from docs.
      - Update `resources/llm/structured_models.json` with evidence links.
      - If evidence is ambiguous, open a PR/issue instead of merging.
-   [ ] Auto-commit to `main` when verification passes (bot identity + audit
      trail).
-   [ ] Auto-release micro patch versions on allowlist changes.
-   [ ] Update Brew tap + other package-manager manifests on each micro release.
-   [ ] MCP issue templates should require installed version + latest release
      and prompt users to update before filing allowlist issues.

## Phase 7C -- Dogfood Cleanup + Release Readiness (Post Phase 7)

-   [ ] Dogfood/cleanup checklist before release:
      - Replace remaining anonymous/`any` payload decode structs with named
        types for stronger typing in MCP + tests (fail-fast on schema drift).
      - Ensure all MCP error paths are explicit, actionable, and deterministic.
      - Verify **every** package has >= 70% test coverage (no exceptions).
      - Audit public + internal docstrings for completeness and accuracy
        (update stale comments, add missing ones).
      - Re-run dogfood flows end-to-end:
        - local ingest (structural-only, embeddings-only, full)
        - MCP queries (keyword/vector/graph nav/node full)
        - cross-graph lookups
      - Confirm LLM live tests cover embeddings + summaries deterministically
        and do not depend on cached/previous data.
      - Validate prompt caching configuration for supported providers.
      - Audit for any remaining `any` usage outside narrow decode boundaries.
      - Confirm repo metadata fast-fails for missing summaries/embeddings.
      - Ensure logging is complete, consistent, and user-actionable.

## Phase 8 -- LLM Endpoint CI Verification

-   [ ] Add GitHub Actions workflows that validate real LLM calls across a
      provider matrix (providers selected by us).
-   [ ] Run `mage integration` against:
      - Together.ai for embeddings + summaries (baseline path).
      - Additional providers as we choose (OpenAI, OpenRouter, Anthropic, etc.).
-   [ ] Add a committed CI config (e.g., `hylla.ci.toml`) that uses **cheap**
      models and short timeouts for CI runs; set `HYLLA_CONFIG` to this file in
      workflows. Keep API keys in GitHub Secrets only.
-   [ ] Credentials setup (no secrets in repo):
      - Use GitHub Actions **repository/org secrets** for API keys.
      - Store provider keys as `OPENAI_API_KEY`, `TOGETHERAI_API_KEY`, etc.
      - Use protected environments or required approvals if needed.
      - PRs from forks **do not** get secrets; run LLM checks only on trusted
        branches, or gate via maintainers/labels.
-   [ ] LLM CI results should be **required checks** before merge for trusted
      branches; for fork PRs, run a reduced non-secret check and require
      maintainers to re-run LLM checks before merge.
-   [ ] CI optimization: avoid full `mage check` on doc-only changes.
      - Keep the workflow itself always on; use an in-workflow change detector and job-level `if:` conditions for heavier lanes.
      - Add an in-job change detector to run:
        - full `mage check` if Go/code/config/schema changed
        - docs-only lint/link checks if only markdown/docs changed
        - CI/YAML lint if only workflow/config files changed
      - Allow manual override (label or workflow_dispatch) to force full checks.

-   [ ] Add charmbracelet bubbles or another one of their good cli rendering things that will graphically display a table with progress information, time etc etc that is adaptable to terminal size changes, as well as adding a nice cli menu so users can dynamically pick flags from a graphic ui, as well as a beautiful charmbracelet help display
-   [ ] Check code quality (error handling and idiomatic propagation, complete full logging with log file output chose, confirm full config setup and right and what we need, good complete comments everywhere, no orphaned dead code, no instances of type Any, etc.)
-   [ ] get every package to at least 70% test coverage
-   [ ] enhance and improve, complete logging (using charmbracelet's logging package)
-   [ ] Tighten external dependency relation precision (avoid package-wide stdlib/third-party overclassification). (ARCHITECTURE.md: Data Model)
-   [ ] Represent build constraint semantics (negation/conjunction) more precisely in build labels. (ARCHITECTURE.md: IDs & Scoping)
-   [ ] Optional statement summaries (config-gated) if we need more granular summaries beyond blocks (deferred due to cost/complexity vs limited MVP value).
-   [ ] Optional external code context (token-limited) for external deps when LSP hover content is insufficient.
-   [ ] Optional guard in WriteEnrichment to validate or group mixed repo_ref/version_start updates (avoid silent skips if future callers mix batches).
-   [ ] Rationale note: block-only summaries are preferred in MVP for cost/latency/complexity; statement summaries can be added later if retrieval quality demands finer granularity.
