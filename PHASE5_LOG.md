# Phase 5 Log

Start: 2026-01-30

## Scope recap (from ARCHITECTURE.md / AGILE_PLAN.md)
- Expand external fixture repos under `.test-fixtures/` (GitHub) to cover renames/build tags/std+3p deps, version tags, and multi-commit diffs.
- Add integration suites (no mocks): storage, diff parity, LSP resolution, ingest E2E, enrichment sequencing; optional real LLM gated by env.
- Ensure `just check`/`just coverage` paths remain documented for real-LLM tests.

## Work log
- 2026-01-30: Initialized Phase 5 log and confirmed plan scope (fixtures, tests, CI).
- 2026-01-30: Expanded Go fixture repo with alpha/beta/nested packages, UUID dep, build-tagged source, rename + delete history, and version tags (v0.1.0–v0.4.0).
- 2026-01-30: Added fixture test helpers, diff parity + gopls fixture + ingest range tests, and CI workflow; documented live LLM test usage.
- 2026-01-30: Marked Phase 5 items complete in AGILE_PLAN.md.
- 2026-01-30: Updated Phase 5B docs for provider registry, Fantasy/SDK dual stack, deprecations, and config examples.
- 2026-01-30: Implemented Phase 5B provider registry + Fantasy integration and added tests with coverage validation.
- 2026-01-31: Removed legacy SDK path in favor of Fantasy-only providers; added Together local config and live Fantasy test; updated Justfile for local config selection.
- 2026-01-31: Added parent-directory config lookup for HYLLA_CONFIG/defaults and new Together Llama 3.2 3B local config; expanded config path tests.
- 2026-01-31: Updated docs to reflect Fantasy-only provider refs, config-driven API keys, and new env override names.
- 2026-01-31: Simplified inspect model resolution to rely on config/CLI only; removed OpenAI/Anthropic default fallbacks and updated inspect tests.
- 2026-01-31: Updated hylla.toml.local to Together m2-bert embeddings and clarified local config customization guidance in README_NOTES.md.
- 2026-02-02: Migrated config naming to `.hylla/config.toml` + XDG global config; updated Justfile/tests/docs accordingly.
- 2026-01-31: Set default embedding dimensions to unset to avoid unsupported `dimensions` requests; documented opt-in dimensions in README_NOTES.md.
- 2026-01-31: Added structured model allowlist (resources/llm/structured_models.json), enforced fail-fast structured summary checks, and documented the allowlist in README_NOTES.md.
- 2026-01-31: Trimmed structured model allowlist to schema-guaranteed providers only and updated local config/docs to use OpenRouter summaries + Together embeddings.
- 2026-01-31: Switched local config and docs to OpenAI summaries + Together embeddings (no OpenRouter dependency).
- 2026-01-31: Added llm-config CLI output and check-llm printing of resolved provider/model configuration.
- 2026-01-31: Documented config precedence + planned global config, structured model issue submission via MCP, and distribution packaging plan.
- 2026-01-31: Expanded Phase 6 planning details for packaging, global config precedence, and MCP-only shim in AGILE_PLAN.md + NEXT_PHASES_DISCUSSION.md.
