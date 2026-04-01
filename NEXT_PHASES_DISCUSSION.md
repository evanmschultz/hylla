# Next Phases Discussion (MCP-First Plan)

Purpose: capture the discussion order, locked decisions, and open questions for planning the next phases.

## Locked decisions (from MCP-first discussion)

1) MCP is the dogfooding path and must be complete before other Phase 6 work.
2) Single query language is DQL (native Dgraph); GraphQL is deferred/optional.
3) MCP query surface supports:
   - ad-hoc DQL queries (guardrailed)
   - named DQL helper operations (guardrailed, preferred for common workflows)
4) MCP query surface is read-only (DQL queries only).
   - No raw DQL mutations via MCP.
   - Mutations run through explicit MCP tools (ingest/rebuild/activate) and tasks.
5) Multi-graph support is explicit:
   - OSS does not use Dgraph multitenancy/namespaces.
   - MCP requires explicit graph selection when multiple graphs exist.
   - Cross-graph queries are done by MCP (query + merge), not Dgraph.
   - Remote graphs default to Hylla (`backend = "hylla"`); multiple local/remote supported.
   - Repo-local graph discovery uses `.hylla/graph/graph.toml`; local discovery
     across paths is opt-in via `discover_local_graphs`.
6) Guardrails are mandatory:
   - Hard cap: 50 unique nodes per response.
   - Explicit limits required in queries; missing limits fail fast.
   - Additional caps: recursion depth, timeouts, and total cost.
   - `expand(_all_)` allowed only in helper operations.
7) Auth model:
   - Local HTTP: no auth; environment variables only.
   - Remote HTTP (enterprise): OAuth 2.1 (client-credentials), API key may mint token.
8) Progress for long-running operations:
   - MCP task IDs + progress notifications for ingest/rebuild.
9) Single binary:
   - `hylla mcp` subcommand is the primary entrypoint.
   - Optional `hylla-mcp` shim/alias is acceptable for packaging.

Status: MCP implementation in OSS now covers DQL queries, helper operations,
ingest modes, graph registry, guardrails, and task progress notifications.

## Proposed discussion order (remaining)

1) Dogfooding workflows (now that MCP scope is fixed)
   - Enumerate all required workflows (advanced LSP analogies + repo understanding).
   - Define success criteria for “usable in daily flow.”

2) MCP completion scope (implementation details)
   - Tool list (current): `hylla.graph.list`, `hylla.dql.query`, `hylla.repo.overview`,
     `hylla.search` (hybrid), `hylla.search.keyword`, `hylla.search.vector`, `hylla.refs.find`,
     `hylla.graph.nav`, `hylla.node.full`, `hylla.ingest`, `hylla.task.get`.
   - Tools to add later: rebuild/activate/status/health (if needed for enterprise ops).
   - Hylla-repo issue reporting via MCP (fixed footer, explicit user/agent action).
   - Hylla-repo issue template (planned): issue_type, summary, expected_vs_actual,
     repo_ref, commit_sha, hylla_version, os/arch, provider_ref + model,
     error_snippet (redacted), evidence link for allowlist requests, fixed footer.
   - DQL helper catalog and parameters.
   - Guardrail enforcement rules and error contracts.
   - Transport: Streamable HTTP only; stdio not supported.
   - Packaging: prefer a single `hylla` binary with an MCP subcommand; optional `hylla-mcp` shim/alias in packages if needed.
   - Global config for installable binaries (OS-specific path + precedence over defaults, after repo configs).

3) Read-path foundation (enables MCP)
   - Storage port additions for DQL reads and find-references.
   - DQL templates and response shape contracts.
   - Pagination + filtering patterns for LLM usage.

4) Advanced LSP analogies (planned test/fixture validation)
   - Goroutine leaks, resource leaks, context misuse, lock ordering, data races.
   - Error-handling gaps, panic paths, logging gaps.
   - Evaluate statement-level nodes for fine-grained resource lifecycle tracking
     (defer/Close/Unlock/Cancel/Stop) once block-level graph is stable.
   - Update fixtures + tests to prove these claims before documenting them as guarantees.

5) Server vs MCP balance (after MCP ships)
   - Decide if a long-running Hylla server adds unique value beyond MCP.

6) Module split strategy (after MCP is stable)
   - Document go.work strategy and migration plan for module separation.

7) Telemetry + observability (Phase 7; research/discussion required)
   - Event schema, opt-in/privacy redaction, buffering + batching, rate limiting.
   - Transport + storage + dashboards; no auto-issue creation (issues are explicit).
   - Proposed event fields: event_id, occurred_at, hylla_version, command,
     repo_ref_hash, graph_ref, provider_ref + model, error_kind, error_stage,
     error_snippet (redacted), duration_ms, retry_count; opt-in default off,
     send all fatal errors, sample warnings, dedupe via event_id window.

8) Quality + risk metadata (Phase 7; research/discussion required)
   - Deterministic node metrics (doc coverage, complexity, churn, coupling,
     test density, lint findings) + LLM advisory signals with confidence.
   - Repo-level scorecard rollup with coverage + confidence + LLM contribution.
   - Data sources: OSV, deps.dev, Go vuln DB, OpenSSF Scorecard, optional
     Libraries.io; no auto-issue creation before release.
   - Post-release: allow MCP to file OSV `data quality` issues only after
     extensive validation and only when upstream sources fail to act.
   - Prompt caching for supported providers; prompt templates must include
     examples for score calibration.

9) Allowlist automation + micro releases (Phase 7B; post Phase 7)
   - Daily CI job to refresh structured-output allowlist using Codex + provider
     model lists; update JSON with evidence links.
   - Auto-commit to main when verification passes; open PR/issue when unclear.
   - Auto-release patch versions and update package managers (Brew, etc).

10) LLM endpoint CI verification (Phase 8)
   - GitHub Actions run conditional `mage integration` lanes against the
     selected provider set (embeddings + summaries) and a provider matrix we
     select.
   - Secrets via GitHub Actions repo/org secrets; no secrets in repo.
   - Fork PRs cannot access secrets; LLM checks run only on trusted branches or
     after maintainer approval.

11) Docs ingestion (post-MVP)
   - MVP path vs section graph; linking rules and versioning alignment.

12) Papers ingestion (post-MVP)
   - Chunking policy, metadata fields, and storage schema updates.

13) GraphQL server adapter (opt-in)
   - Confirm it remains deferred; define criteria if pulled forward.

14) OSS licensing + release hygiene
   - Confirm Apache-2.0 and add LICENSE.
   - Any additional repo hygiene for public release?

## References (for discussion context)

- `AGILE_PLAN.md` (Phase 6 checklist + MCP emphasis)
- `ARCHITECTURE.md` (MVP boundaries, post-MVP items)
- `roadmap.md` (MCP surface + docs/papers ingestion detail)
