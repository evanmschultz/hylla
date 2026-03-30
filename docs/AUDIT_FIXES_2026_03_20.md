# 2026-03-20 Audit Fixes

## Goal
Address the audit blockers that were preventing the next validation cycle from reaching summary quality, code-block parsing, nav, and retrieval behavior.

## Implemented fixes
1. Reverse-order and historical diff ingests now close declarations removed from still-existing files.
   - File: `internal/ingest/structural/metadata.go`
   - Change: added diff-ingest closure for blocks missing from changed definition files so historical backfills do not leave newer declarations open.

2. Cross-artifact package dependency edges can now link to already-ingested provider packages.
   - File: `internal/adapters/storage/dgraph/storage.go`
   - Change: `WriteStructural(...)` resolves unresolved package dependency targets against open package nodes already present in Dgraph.

3. Artifact metadata now clears stale optional predicates on success.
   - File: `internal/adapters/storage/dgraph/activation.go`
   - Change: `UpsertArtifactMetadata(...)` deletes stale optional string and time predicates when the new value is empty or zero.
   - Intended effect: stale `enrichment_error`, `embedding_model`, `enrichment_mode`, and `enrichment_ended_at` no longer survive successful reruns.

4. MCP search responses are hard-limited to the requested artifact scope.
   - File: `internal/cli/mcp_search.go`
   - Change: decoded keyword and vector hits are post-filtered to the requested `artifact_ref`.

## Regression coverage added
- `internal/ingest/structural/service_test.go`
  - covers removed declarations in changed files during diff ingest
- `internal/adapters/storage/dgraph/roundtrip_integration_test.go`
  - covers metadata predicate clearing
  - covers cross-artifact package dependency materialization
- `internal/cli/mcp_search_test.go`
  - covers artifact leak filtering in hybrid search

## Tests run
- package-scoped verification for `./internal/cli`
- package-scoped verification for `./internal/adapters/storage/dgraph`
- package-scoped verification for `./internal/ingest/structural`
- live LLM verification

## Expected next audit focus after DB reset
If these fixes hold, the next audit should spend less time on stale metadata and interval correctness and more time on:
- summary quality
- code block parsing quality
- nav and refs correctness
- retrieval quality
- artifact and module scoping quality
- cross-repo dependency visibility

## Local worklogs
- `worklogs/2026-03-20-audit-fix-plan.md`
- `worklogs/2026-03-20-audit-fix-summary.md`
