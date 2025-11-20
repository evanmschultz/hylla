# PLAN Update TODO — Snapshots, Repo Index, Enrichment

Status: 2025-11-20

Ephemeral: This checklist exists only during planning. Before coding starts, convert items into GitHub issues and delete this file.

Purpose: Track the work to complete the PLAN.md. This is an implementation-facing checklist, not end-user docs.

## Goals

-   Consistent “snapshot” terminology across docs, schema, and queries.
-   Repo-level `repo.Index` for discoverability; written last after Activation.
-   UTC time semantics: Git committer_date for commits; `time.Now().UTC()` for Hylla writes.
-   Strongly typed index JSON with strict decoding and validation.
-   Clear module→`code.Project` mapping (Go) and multi-module support.

## Decisions (locked)

-   Edge enrichment flags: none. Only nodes have `enriched bool` and `enriched_at datetime (UTC)`.
-   Commit time: committer_date (UTC) only; no author_date.
-   Index visibility: queryable by users/LLMs.
-   `default_branch`: required on `repo.Index`.

## Work Items

1. Snapshot Terminology

-   [ ] Audit DQL queries in code to ensure they follow the PLAN.md snapshot contract (`version_start <= snapshot <= version_end`) and use the updated variable names.

2. Dgraph Schema

-   [x] PLAN.md schema: `repo.Index` predicates (`default_branch`, `index_json`, `updated_at`).
-   [x] PLAN.md schema: `enriched_at` and `processed_at` as `datetime`.
        (Brand new project; no backwards migration required.)

3. Repo Index JSON (Go types + validation)

-   [ ] Define structs in `internal/index/types.go`:
    -   `RepoIndex`, `BranchIndex`, `CommitRef`, `CommitRange`, `ModuleIndex`.
-   [ ] Strict decode helper: `json.Decoder.DisallowUnknownFields()` and type-safe validators.
-   [ ] Validation rules:
    -   `default_branch` present and exists in `branches`.
    -   All timestamps are non-zero UTC; SHAs non-empty.
    -   `order == "first-parent"` for ranges; `commits` array preserves order.
    -   `modules` keys match `code.Project.id` (module import paths) for Go.
    -   Snapshots as strings; versions are go.mod-style tags (incl. pseudos).

4. Activation + Index (single transaction)

-   [ ] Ledger gating: finalize only when all tasks complete.
-   [ ] Activation transaction must simultaneously: validate invariants, set `current_snapshot`, set `processed_at (UTC)`, advance `last_processed_commit`, clear `target_commit`, update repo.Index JSON (head, ranges, snapshots, versions/modules), and stamp `updated_at = time.Now().UTC()`.
-   [ ] Idempotency: if `snapshots` already contains the new snapshot or range exists, no-op.
-   [ ] Concurrency: single-writer via ledger; optional upsert precondition on `current_snapshot`.

5. Git Integration

-   [ ] GitPort/impl: fetch committer_date UTC for a commit (CLI `%cI` or go-git `Committer.When.UTC()`).
-   [ ] First-parent walk: compute ordered `commits[]` for ranges.

6. Multi-Module Support

-   [ ] Module→`code.Project` mapping doc: module import path == `code.Project.id` under same `repo_ref`.
-   [ ] Writer: populate `modules[<modulePath>].versions[]` and `version_index[tag] = {sha, at}` on finalize.

7. API/CLI

-   [ ] Expose `repo.Index` query in CLI/API for user/LLM discovery.
-   [ ] Add filters: by branch, snapshot, module, version.

8. Tests

-   [ ] Unit: JSON decode/encode, validation (good/bad cases), UTC checks.
-   [ ] Integration: happy-path run that creates a new snapshot and updates index; force-push/retry idempotency.

9. Documentation

-   [ ] New doc (proposal): `docs/index-options.md` capturing optional fields with pros/cons.
-   [ ] GoDoc: snapshot definition; index usage; module mapping.
