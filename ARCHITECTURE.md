# Hylla Architecture (MVP)

Status: 2025-09-07

Scope: concrete package layout and responsibilities (hexagonal + DI). PLAN.md remains the normative data/flow spec; this file tells contributors where things live and why.

## Directory Layout (proposed)

internal/
- ports/                Interfaces only; consumer‑driven; stable seams
  - storage.go
    - Purpose: define storage operations (Dgraph) without coupling domain/use‑cases to dgo.
    - Intent: abstract `Query`/`Mutate` so adapters can change without touching business logic.
    - Responsibilities: execute DQL queries; apply RDF mutations; commit/rollback semantics.
    - Why (hexagonal): domain talks to a port; storage is pluggable; testable via in‑memory/fakes.
    - Not responsible: schema definition knobs (adapter owns), pagination policies, business rules.
  - git.go
    - Purpose: access branch/HEAD, compute first‑parent ranges, resolve tags→commits, and fetch committer_date (UTC).
    - Intent: isolate system git specifics from ingest logic.
    - Why: enables swapping to another git provider later; test with fixtures.
  - parser.go
    - Purpose: extract CST from files (TreeSitter) into intermediate block/kind/position info.
    - Why: keep syntax extraction separate from semantic resolution (LSP).
  - lsp.go
    - Purpose: provide semantic info (definitions, types, receiver qualification, canonical import paths).
    - Why: single source of truth for IDs; keeps domain independent of gopls details.
  - enrichment.go
    - Purpose: summarize and embed with `input_digest` idempotency; enforce budgets/timeouts.
    - Why: isolates provider‑specific clients (OpenAI/Anthropic) behind one interface.
  - ledger.go
    - Purpose: track ingest tasks (pending/structural_done/enriched), resume after crashes, and coordinate a single writer.
    - Why: orchestrates progress without owning business rules; keeps concurrency policy outside domain.

- adapters/            Concrete implementations of ports
  - storage/dgraph/
    - Purpose: talk to Dgraph v24; install schema; run queries/mutations; write facets.
    - Responsibilities: batch mutations; upserts; fast filtered deletes for cleanup.
    - Why: keeps Dgraph surface area localized; swapable/testing.
  - git/cli/
    - Purpose: shell out to system git for diff `-M -C`, first‑parent traversal, `%cI` committer timestamps.
    - Why MVP: battle‑tested rename/copy detection; reliable time data; great performance on large repos.
  - parser/treesitter/
    - Purpose: configure Go grammar and enumerate CST nodes to the ParserPort types.
  - lsp/gopls/
    - Purpose: RPC to gopls; load packages; return definitions/types and canonical import paths.
  - enrich/openai/, enrich/anthropic/
    - Purpose: provider bindings; deterministic fixtures for CI; budgets/timeouts.
  - ledger/dgraph/, ledger/memory/
    - Purpose: prod persistence vs fast unit/integration tests.

- code/                Domain model (pure Go, no external deps)
  - block.go           `code.Block` with ID helpers; version window semantics documented (why).
  - package.go         `code.Package`; container relations; package‑level dependencies.
  - project.go         `code.Project`; in Go maps to module import path; explains module→project mapping.
  - enums.go           `Visibility`, `BlockKind`, small enums.
  - Note (repo.Metadata): handled in ingest (init/activation) via StoragePort; it’s an ingest control record, not a domain type.

- ingest/              Use‑case orchestrators (thin, testable, DI)
  - preflight.go       Purpose: mandatory workspace load/build; abort early; no writes; logs actionable diagnostics.
  - structural.go      Purpose: diff→impacted set; write staged snapshot S nodes/edges with `run_id`; DO NOT extend unchanged.
  - enrichment.go      Purpose: SCC/levels; bottom‑up; `input_digest` idempotency; set `enriched`, `enriched_at`; resume logic.
  - activation.go      Purpose: atomic commit—set `current_snapshot`, `processed_at`, `last_processed_commit`; extend unchanged; update repo.Index; clear `run_id`.
  - cleanup.go         Purpose: delete staged nodes/edges by `run_id` or `version_start == S`; branch delete helpers; `--dry-run/--force/--yes`.

- index/
  - types.go           `RepoIndex`, `BranchIndex`, `CommitRange`, `CommitRef`, `ModuleIndex`; strict JSON validation

cmd/hylla/             CLI entrypoint and subcommands
testdata/              Small but real repos for integration

## Design Notes (focused)

- Hexagonal + DI: ports define needs; adapters supply implementations; ingest orchestrates via ports; domain stays pure/testable.
- Why staging in Dgraph (not memory): enrichment requires dependency traversals (SCCs; bottom‑up). Persisting staged S nodes/edges enables DB‑backed traversal without holding the repo in RAM.
- Why extend‑unchanged at Activation: simplifies cleanup (delete staged S), reduces revert bookkeeping, and defines a single, atomic boundary for declaring the new snapshot queryable.
- Why git/cli over go-git (MVP): robust rename/copy detection (`-M -C`), `%cI` timestamps, proven perf on large repos. `gogit/` can be added later if a concrete need arises.
- Cleanup: structural failure auto‑deletes staged nodes/edges; CLI exposes `graph clean --run|--snapshot` and branch deletion.
- Queries: no enforced filters; docs/CLI recommend version/tag or commit for determinism; snapshot is an internal time‑travel dial.

## Error Handling & Context

- Wrap at boundaries: `fmt.Errorf("ports.git firstParentRange(%s): %w", repoRef, err)`; include `repo_ref` and `run_id` in logs/metrics context.
- Distinguish retryable vs fatal errors; respect context cancellation; avoid swallowing errors.
- Ledger: `ledger/dgraph` for prod persistence, `ledger/memory` for fast tests. Both implement the same port for portability.
