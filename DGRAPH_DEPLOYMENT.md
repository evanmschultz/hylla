# Hylla + Dgraph Deployment Strategy (v25)

Status: September 2, 2025

This document describes how to run Hylla on Dgraph v25. It focuses on a single-tenant design (one user/operator). For OSS Hylla we run a single cluster for all languages; for the production API we will use one cluster ("bucket") per language. App-level scoping uses `repo_id` + `branch` (or the composite `repo_ref`) and versions. We are not using v25 namespaces but we are using the v2 client.

## Executive Summary

-   Use Dgraph v25 OSS and production.
-   Model “buckets” by language (Go, Python, JS, Rust). Keep each repo’s code+docs+versions in the same bucket to preserve native edges. Add more buckets later by running more clusters per language.
-   Do not use multi-tenancy (namespaces). Use app-level scoping: `repo_ref` (repo_id@branch) plus version window filters for queries.
-   Keep queries scoped and indexes tight; split dependency edges by relation (calls/uses_type/implements/imports) and add package→package key value pairs for fast traversals between buckets or packages, e.g. code block x from package a relies on code block y from package b. ask user for clarification as needed!

## Design Decisions

-   Single tenant (one operator). We do not rely on Dgraph namespaces.
-   Buckets = clusters. OSS: a single cluster across all languages with native UID→UID key value references across repos. Prod: one cluster per language; as a language grows we can add more clusters for that language. For cross‑cluster links in prod, the server uses dependency IDs already stored on nodes (third‑party dependency refs) to query the target cluster—no mirrors required.
-   In-bucket partitioning uses `repo_id`, `branch`, and the composite `repo_ref` with versions. Native UID→UID edges work across repos inside a bucket.
-   No whole‑repo duplication. We use copy‑on‑change versioning: a block’s record spans versions until it changes.

## Language Buckets and Sharding (v25)

-   OSS: run a single cluster for all languages so developers can query a handful of repos with native edges and dependency context.
-   Prod: one cluster per language (go, python, js, rust). When a language grows (thousands of repos), add more clusters for that language (e.g., py‑00 … py‑31). Placement can be simple (e.g., hash of module path) or manual—details deferred. Cross‑cluster links are resolved server‑side by reading dependency IDs and querying the target cluster.
-   Keep each repo’s code + docs + active versions in one cluster so edges remain native. Cross‑cluster links are resolved by Hylla (soft refs) or via small mirrored nodes for hot external symbols.
-   make sure version for packages is stored in repo metadata for easy connection to stdlib and third-party dependencies

## Data Model: Predicates, Indexes, DQL (v25)

-   Keys and scoping: add `repo_id` (hash), `branch` (hash), and `repo_ref` (hash, derived `repo_id@branch`) for fast scoping; keep `id` (hash/exact) for direct lookups; index `dgraph.type` (exact) and version ints.
-   Split dependency edges by relation: `code.calls`, `code.uses_type`, `code.implements`, `code.imports` (instead of one mega `depends_on`).
-   Add package→package edges for fast summaries; drill to block→block edges only when necessary.
-   Vectors/HNSW are available in v24+; use sparingly on high‑value predicates only.

### Domain labeling

-   Prefer an explicit `node_domain` enum predicate with values `code`, `docs`, `paper`, `metadata` to keep developer queries simple and consistent. While `dgraph.type` also distinguishes nodes, `node_domain` is a single, hash‑indexed label that avoids multi‑type filters and makes cross‑domain analytics straightforward. Keep both.

## Schema Management (v25)

-   One cluster has one schema. Define predicates with domain prefixes to avoid collisions and keep things modular: `code.*`, `docs.*`, `paper.*`, plus shared fields (`repo_id`, `branch`, `repo_ref`, `id`, `version_start`, `version_end`, `node_domain`, `dgraph.type`).
-   Add Dgraph types per domain: `code.Block`, `code.Package`, `docs.Section`, `paper.Chunk`, etc. A node can have multiple `dgraph.type` values if needed.
-   Apply schema incrementally with `Alter`/`SetSchema` whenever you introduce new predicates or indexes; keep it idempotent. In tests, install the full union schema up front.
-   Because we are in one bucket per language, a single union schema covers code + docs (+ papers when added). Domain prefixes keep concerns separated.

### Repository metadata vs project/code/docs nodes

-   Keep a single `repo.Metadata` node per `repo_ref` with ingest/process state only:
    -   `repo_id`, `branch`, `last_processed_commit`, `last_processed_tag`, `processed_at`, `ingest_version`, `schema_rev`.
-   Content belongs in domain “root” nodes:
    -   `code.Project`: repo‑level content for code (go.mod deps, toolchain, code summary/embedding later).
    -   `docs.Project`: repo‑level content for docs (docs source/version and summary later) — domain‑specific, parallel to `code.Project`.
        This separation keeps ingest mechanics distinct from user‑visible content.

## Query Discipline (v25)

-   Always root queries with `eq(repo_ref, ...) AND domain/type AND version window`.
-   Bound traversals with depth/first/offset. Prefer package‑level traversals first.
-   Use coarse→fine expansions in the API to keep median latency low.

Example (scoped blocks at a version):

```
q(func: eq(repo_ref, "github.com/org/repo@main")) @filter(type(code.Block) AND le(version_start, 1020003) AND (eq(version_end, 0) OR gt(version_end, 1020003))) {
  uid
  id
}
```
- Question: is the gt filter accurate here amd would it work considering the latest version is always 0, or should we set that to equal infinity or something like that? if so, we will need to update this throughout this md and the plan. 

## Minimal Storage Port (v25)

```go
type Storage interface {
  SetSchema(ctx context.Context, schema string) error                  // Alter
  Query(ctx context.Context, dql string, vars map[string]string) (*Result, error)
  Mutate(ctx context.Context, setNQ, delNQ string, commitNow bool) (*Result, error)
}
```

- Question: is this accurate now that we updated the interfaces in the plan.md file?

-   Implementation uses `dgo/v250` under the hood (`Alter`, `Query`, `Mutate`).
-   Ingest write flow (sequential, required): whenever a structural change is processed, enrichment immediately follows. For each changed node:
    1. Structural step (txn A): close prior record (`version_end`), create the new record with `version_start`, and update edges to point to the new UID; commit.
    2. Enrichment step (txn B): call the LLM/embedding service, then update summary/embedding predicates on the new UID; mark `enrichment_status = complete` and record `ingest_run_id`; commit.
       This keeps the graph consistent while allowing the LLM call (which cannot run inside the DB transaction) to occur between commits.

Crash recovery:

-   Maintain an ingest ledger keyed by `ingest_run_id` with per‑node status: `pending` → `structural_done` → `enriched`.
-   Recommended: model the ledger as temporary `ingest.Task` nodes linked from `repo.Metadata`. Each task records `repo_ref`, `node_domain` (code|docs|paper), `target_uid` (or stable `id`), `version_start`, `status`, `attempts`, `error`, timestamps, and an `input_digest` (SHA of content + params) to avoid re‑calling the LLM for identical inputs.
-   On startup, resume any tasks stuck at `pending` or `structural_done`. If a crash occurs after txn A but before txn B, detect `structural_done` and perform enrichment only.

-question: is this accurate with what is said in plan.md?

Open items (to finalize with the summarization pipeline):

-   Where to persist an LLM output cache keyed by `input_digest` to guarantee idempotency across restarts.
-   Exact atomization unit for code/docs summaries (block vs section); this determines task granularity and resume behavior.
-   Ordering/idempotency signals: prefer git commit SHA + semantic version; timestamps are for observability only.

Example (sketch):

```
upsert {
  query {
    prev as var(func: uid(0x123))
  }
  mutation @if(len(prev) > 0) {
    set { <0x123> <version_end> "1020003" . }
  }
}
- question: will upsert exist look at plan.md and discuss with user.

set {
  _:nb <dgraph.type> "code.Block" .
  _:nb <id> "local/.../Foo.Bar" .
  _:nb <graph_id> "repo@main" .
  _:nb <version_start> "1020004" .
}
```

## Ops Playbook (v25

-   Pin to Dgraph v25 images; track changelog before upgrades.
-   Run quarterly backup/restore drills. For prod, use built‑in backups; otherwise use export/import to object storage.
-   Follow the production checklist: HA topology, OS tuning, resource monitoring, predictable storage (no burst IOPS).
-   Put auth in your API gateway (JWT/OIDC); use Dgraph ACLs only if you license Enterprise and want DB‑level auth.

Question: is this accurate for dgraph v25?

## Links (for reference)

-   v25 release notes and docs: https://dgraph.io/blog/post/v25/ and https://dgraph.io/docs/
-   dgo v2 client (v250): https://pkg.go.dev/github.com/dgraph-io/dgo/v250
-   Enterprise features (v25): https://dgraph.io/docs/enterprise-features/
-   Production checklist: https://dgraph.io/docs/deploy/production-checklist/

Docker images (pin exact):

-   Standalone (dev/local): `dgraph/standalone:v25...`
-   Alphas/Zeros (prod): `dgraph/dgraph:v25...`

## CI/CD Blueprint (v25)

This section details concrete pipelines and tests to ship Hylla on Dgraph v25 using pinned Docker tags and the `dgo/v250` client.

### Pipeline Stages

1. Code Quality

-   go vet, golangci-lint, gofumpt (wired to `just check`).
-   forbid accidental use of preview-only APIs outside the storage adapter (static check).

2. Unit & Fast Integration

-   table driven tests for domain logic (no DB).
-   Contract tests for `Storage` port using an in-memory fake.
-   Always connect to real things, no unit tests or mocks

3. Dgraph Job (Testcontainers)

-   v25 job: `dgraph/standalone:v25...` + `dgo/v250` client.
-   Run the suite:
    -   Schema bootstrap idempotence.
    -   Ingest flow: verify structural→enrichment sequencing and idempotence (re‑runs do not duplicate records).
    -   Crash recovery tests: inject a failure between structural (txn A) and enrichment (txn B); resume run and assert final state is correct.
    -   Ledger lifecycle: create/resume/prune `ingest.Task` entries; verify `input_digest` prevents duplicate LLM calls.
    -   `repo_ref` scoping enforced; cross‑repo edges stay native.
    -   Transactions: concurrent writes to same ID resolve deterministically (retry/backoff).
    -   Facets on `code.depends_on` read/write.
    -   Exports: RDF + schema round-trip for a small fixture.

4. Backup/Restore Drills

-   v25 OSS: export to object storage and restore into a fresh cluster.
-   v25 Enterprise: binary backups to S3/MinIO and restore.

5. Auth Tests (skip for OSS)

-   If using v25 Enterprise + ACLs in prod: login/logout, role scoping, token rotation.

6. Performance & Soak (Nightly)

-   1–5M triples synthetic dataset; ingest/dep-edge fanout; percentile latencies on key queries.
-   Run 60–120 min soak with mixed read/write; assert no memory growth, stable p99.
-question: explain this to the user in simple language

7. Upgrade Gate (v25.x → v25.y)

-   Freeze; spin old and new clusters from pinned tags.
-   Export from old; import into new; run full suite; diff snapshot queries.
-   Canary a slice of production traffic (10–20%) behind a feature flag; roll back on SLO breach.

### Test Matrix (Examples)

-   Schema: create/drop predicates, HNSW vector index presence, background reindex.
-   Versioned writes: structural close-and-create; enrichment updates; idempotency on re-run.
-   Facets: write/read `relation` facet on `code.depends_on`.
-   Consistency: SCC/level fields recompute deterministically after updates.
-   Backup/restore: data parity + schema parity; verify `dgraph.type`, indexes, and counts.
