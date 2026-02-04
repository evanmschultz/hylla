# Ingest Guardrails + Structural Dedupe Progress

Status: complete (pending validation)
Owner: Codex
Last updated: 2026-02-03

## Goals
- Prevent duplicate structural ingests and version collisions.
- Track ingest snapshots + commit provenance per repo branch.
- Deduplicate graph navigation responses at the server layer.
- Surface commit/tag metadata for version-aware filtering.

## Guardrails (MCP + inspect)
1) Dirty worktree gate (hard fail)
   - Block ingest when `git status --porcelain` is non-empty.
   - Error message includes a compact status summary.

2) Commit monotonicity (hard fail)
   - If HEAD == last successful commit for the requested mode, reject.
   - If HEAD is behind the last successful commit, reject.
   - Use `git merge-base --is-ancestor` to validate ancestry.

3) Diff-scoped ingest
   - Use structural diff runner for incremental ingests.
   - If diff is empty, no-op the ingest (no new run_id, no version bump).

## Snapshot + Commit Tracking
- Store ingest snapshot ledger per repo branch.
- Map commit -> snapshot for commit-filtered queries.
- Persist last successful commit per ingest mode:
  - structural_only
  - embeddings_only
  - full_enrichment

## Release Version
- Record latest reachable git tag (release version) in repo metadata.
- Fallback when tags are unavailable.

## Dedupe
- Graph nav results: dedupe nodes by ID and return metadata counts.
- Preserve raw DQL response for diagnostics.

## Tasks
- [x] Add new metadata fields for ingest snapshots + commits + latest tag.
- [x] Update Dgraph schema + storage load/upsert for new metadata fields.
- [x] Add git helpers: dirty status, latest tag, merge-base ancestry.
- [x] Update MCP ingest + inspect to use guardrails + diff runner.
- [x] Update repo overview to include new metadata fields.
- [x] Dedupe graph nav responses (add metadata, preserve raw).
- [x] Ensure `code.defines_value_of` is visible in node_full output.
- [x] Tests for guardrails, metadata updates, and dedupe behavior.

## Notes
- `go.mod` stores Go toolchain/language version, not the module release version.
- Release version is best sourced from git tags (semver).
- Commit-filtered queries should map commit -> ingest snapshot via the ingest ledger.
