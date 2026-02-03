# Phase 5B Log

Start: 2026-01-30

## Scope recap (from ARCHITECTURE.md / AGILE_PLAN.md)
- Provider registry with provider_ref selection for summaries/embeddings.
- Fantasy + SDK dual stack with structured output modes and provider options.
- Deprecate legacy provider fields with warnings; keep backward compatibility.

## Work log
- 2026-01-30: Updated docs for provider registry, Fantasy support, deprecations, and config examples.
- 2026-01-30: Added provider registry config types, deprecation warnings, and Fantasy adapter scaffolding.
- 2026-01-30: Implemented Fantasy adapter, provider registry factory, inspect wiring, config deprecation warnings, and sample config; added tests for provider factory and Fantasy adapter; verified package coverage (internal/cli 70.7%, internal/adapters/enrich/fantasy 71.0%).
- 2026-01-30: Added staticcheck suppressions for deprecated legacy config fields to keep golangci-lint clean while maintaining backward compatibility.
- 2026-01-31: Removed legacy provider fields and SDK adapters; switched to Fantasy-only provider registry and provider_ref selection; added Together-based hylla.toml.local for dev and updated Justfile/live tests accordingly.
- 2026-01-31: Added parent-directory config path resolution for HYLLA_CONFIG and defaults; updated Together local config to use Llama 3.2 3B Instruct Turbo + BGE base embeddings; expanded config tests for relative config discovery.
- 2026-01-31: Updated dev/test docs to reflect Fantasy-only provider refs, config-driven API keys, and new env override names.
- 2026-01-31: Simplified inspect model resolution to rely on config/CLI only; removed OpenAI/Anthropic default fallbacks and updated inspect tests.
- 2026-01-31: Updated hylla.toml.local to Together m2-bert embeddings and clarified local config customization guidance in README_NOTES.md.
- 2026-02-02: Migrated config naming to `.hylla/config.toml` + XDG global config; updated Justfile/tests/docs accordingly.
- 2026-01-31: Set default embedding dimensions to unset to avoid sending unsupported `dimensions` in embedding calls; documented opt-in dimensions in README_NOTES.md.
- 2026-01-31: Added structured model allowlist (resources/llm/structured_models.json), enforced fail-fast structured summary checks, and documented the allowlist in README_NOTES.md.
- 2026-01-31: Trimmed structured model allowlist to schema-guaranteed providers only and updated local config/docs to use OpenRouter summaries + Together embeddings.
- 2026-01-31: Switched local config and docs to OpenAI summaries + Together embeddings (no OpenRouter dependency).
- 2026-01-31: Added llm-config CLI output and check-llm printing of resolved provider/model configuration.
- 2026-01-31: Documented config precedence + planned global config, structured model issue submission via MCP, and distribution packaging plan.
- 2026-01-31: Expanded Phase 6 planning details for packaging, global config precedence, and MCP-only shim in AGILE_PLAN.md + NEXT_PHASES_DISCUSSION.md.
- 2026-02-01: Implemented MCP server scaffolding (graph registry, guardrails, task manager, DQL helper tools) with single-binary `hylla mcp` entrypoint and progress notifications.
- 2026-02-01: Added embedding-only ingest pipeline, enrichment modes wiring, repo metadata flags, and schema indexes for keyword search; updated config examples + MCP docs.
- 2026-02-01: Added MCP/embedding unit tests to keep coverage above thresholds; updated Phase 6 planning notes and roadmap docs.
- 2026-02-01: Updated planning/docs for Phase 7 quality + risk metadata, prompt caching requirements, template examples, and vulnerability data sources (OSV, deps.dev, Go vuln DB, Scorecard, Libraries.io).
- 2026-02-01: Added docs for allowlist automation + micro releases (Phase 7B) and created docs/CI_ALLOWLIST_AUTOMATION.md with Codex CI guidance.
- 2026-02-02: Updated CI workflow to use Go 1.25.x so golangci-lint builds with the repo target Go version.
- 2026-02-02: Added OSS release checklist doc and linked it from README_NOTES.md.
- 2026-02-02: Expanded OSS release checklist with org ownership/email guidance and fixture PR workflow + CI gating plan.
- 2026-02-02: Updated CI to install golangci-lint v2 via the official install script to match v2 config format.
- 2026-02-02: Documented local golangci-lint v2 requirement and install command to keep local checks aligned with CI.
- 2026-02-02: Added Phase 8 notes for a committed CI LLM config (cheap models + HYLLA_CONFIG) and documented it in README_NOTES.md.
- 2026-02-01: Added repo-local graph discovery via `.hylla/graph/graph.toml`, local graph discovery paths, graph_dir metadata, and CLI/config overrides; updated MCP docs and tests.
- 2026-02-01: Added MCP config refresh tool, config path metadata, and private cost/distribution notes; updated docs and tests.
- 2026-02-01: Documented OSS export/restore sharing workflow and added config refresh path override support.
- 2026-02-01: Fixed task manager race in MCP tasks and clarified dev graph-sharing notes.
- 2026-02-02: Added second Go fixture repo and MCP multi-graph integration test to validate cross-graph ID lookups via third-party deps.
- 2026-02-02: Added deterministic live MCP enrichment tests (embeddings + summary) and fixture sentinel token for LLM validation.
- 2026-02-02: Added Phase 7C dogfood cleanup checklist to AGILE_PLAN.md.
