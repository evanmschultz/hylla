# Phase 4 Log

Start: 2026-01-30

## Scope recap (from ARCHITECTURE.md / AGILE_PLAN.md)
- Activation gating: snapshot bump, current_snapshot, last_processed_commit/target_commit, repo.Index write.
- Branch copy/delete with UID remap and fresh metadata.
- Config precedence enforcement (CLI > env > toml > defaults).

## Work log
- 2026-01-30: Initialized Phase 4 log in repo root.
- 2026-01-30: Added activation storage primitives and activation service skeleton (metadata/index/run_id/branch ops).
- 2026-01-30: Updated CLI config precedence wiring and inspect defaults (config-driven enrichment settings, LSP timeout, ingest max files).
- 2026-01-30: Fixed branch copy UID mapping and embedding handling; added summary_context_ids copy.
- 2026-01-30: Added activation integration tests (activation gating, metadata/index, branch copy/delete) and config precedence tests.
- 2026-01-30: Updated docs (README_NOTES query guidance, ARCHITECTURE docstring embedding requirement).
- 2026-01-30: Hardened test cleanup (Dgraph terminate timeout) and gopls shutdown to avoid test hangs.
- 2026-01-30: Documented that `just check` and `just check-llm` should not run concurrently.

## TODO (re-check after memory compaction)
- Re-open SSOT: `ARCHITECTURE.md`, `AGILE_PLAN.md`, `docs/README_NOTES.md`, `Justfile`.
- Audit activation code paths and storage schema for repo.Metadata/repo.Index gaps.
- Write Phase 4 tests first (activation gating, snapshot bump, repo.Index, branch ops, config precedence).
- Implement Phase 4 changes with Go docstrings and update configs.
- Run `just check` + ensure >=70% coverage.
- 2026-01-30: Reviewed SSOT docs (ARCHITECTURE.md, AGILE_PLAN.md, docs/README_NOTES.md, Justfile) for Phase 4 scope.
