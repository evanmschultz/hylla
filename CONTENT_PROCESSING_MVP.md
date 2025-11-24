# Content Processing MVP — QA‑Driven Design Spec

Status: Draft for review before wireframe
Owner: go-qa agent (proposal)
Date: 2025-09-02

## 1) Purpose & Scope

This document tightens the Content Processing plan into a minimal, deterministic MVP that complies with project paradigms (hexagonal architecture, DI, TDD) and the go‑qa rules. It replaces speculative sections in CONTENT_PROCESSING.md with concrete, shippable requirements for code ingestion, enrichment, and graph storage.

Focus of MVP (must ship):

-   Deterministic extraction of Go code structure and dependencies.
-   Canonical ID scheme derived from import paths and symbols (no origin prefixes).
-   Dgraph v25 schema for code domain types and typed edges with relation facets.
-   Incremental updates via git diff with rename/copy detection.
-   Versioning and time‑travel using integer versions plus git SHAs.
-   Branch management using repo_ref semantics.
-   Cycle handling (SCC condensation) and stable level assignment for traversal.
-   Hexagonal ports/adapters with injected deps; context propagation; error wrapping.
-   Enrichment: LLM‑generated summaries and embeddings for blocks/packages/projects executed immediately after structural ingest, with crash‑safe resume.

Out of scope for MVP (defer to post‑MVP):

-   Documentation and papers ingestion, doc↔code linking, KG2RAG entities.
-   Edge summaries; advanced ranking and retrieval heuristics.

## 2) Canonical IDs

Goals

-   IDs are stable across file moves/renames; derived from the Go import path, not filesystem path.
-   Method scope uses dot notation on the receiver type: `Type.Method`.
-   No origin prefixes (no `std/`, `local/`, `mod/`). Origin is captured in attributes/edges, not in the ID.
-   Ignore pointer‑ness in the ID; retain it as metadata (e.g., `receiver_pointer: bool`).
-   Respect build context (tags/GOOS/GOARCH) when enumerating symbols.

Format

-   `<importPath>/<pkgRelPath>/<SymbolOrReceiver.Method>`
-   If the module uses a Semantic Import Version (SIV) segment (e.g., `/v2`, `/v250`), it appears in `<importPath>` as usual.
-   Do not include minor/patch versions in the ID; record module version on dependency edges as metadata.

Symbols

-   Functions: `FuncName`
-   Types: `TypeName`
-   Methods: `Receiver.Method`
-   Constants/Vars/TypeAliases: `Name` under their package

Derivation (source of truth)

-   Use `golang.org/x/tools/go/packages` to map files to packages and resolve import paths (module‑aware).
-   Use `gopls` definitions to resolve referenced symbols to their declaring file and package; combine with go/packages to get the canonical `<importPath>` and `<pkgRelPath>`.
-   Store filesystem paths only as metadata (`file_path`); IDs never depend on paths.

Examples

-   Local function: `github.com/evanmschultz/hylla/internal/ingest/Process`
-   Local method: `github.com/evanmschultz/hylla/internal/repo/Repository.Create`
-   Stdlib: `encoding/json/Unmarshal`
-   Third‑party (with SIV): `github.com/dgraph-io/dgo/v240/dgo.NewTxn`

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user!

## 3) Data Model (Dgraph v24)

Types (via `dgraph.type`)

-   `code.Project`
-   `code.Package`
-   `code.Block`
-   `docs.Project`
-   `repo.Metadata` (ingest/process state only)

Shared predicates

-   `repo_id` (hash), `branch` (hash), `repo_ref` (hash `repo_id@branch`)
-   `id` (hash/exact) — canonical ID from section 2
-   `node_domain` (enum: `code`|`docs`|`paper`|`metadata`)
-   `dgraph.type`
-   `version_start` (int), `version_end` (int or 0 for “open”)

code.Block predicates

-   `content` (string)
-   `content_embedding` (vector)
-   `summary` (string)
-   `summary_embedding` (vector)
-   `visibility` (enum: `exported`, `unexported`)
-   `block_kind` (enum: `func`, `method`, `struct`, `interface`, `const`, `var`, `type_alias`, `generic_func`, `generic_type`)
-   `file_path` (string)
-   `scc_id` (string)
-   `level` (int)

Edges

-   `code.contains` (Project→Package, Package→Block)
-   `code.depends_on` (Block→Block)
-   `code.defines_value_of` (Const→Type) — for Go enum patterns

Edge facets

-   `relation` (e.g., `calls`, `uses_type`, `implements`)
-   `module_version` (for third‑party deps resolved via go.mod/go.sum)

repo.Metadata

-   `repo_id`, `branch`, `repo_ref`
-   `last_processed_commit` (git SHA baseline)
-   `target_commit` (git SHA for the current run)
-   `last_processed_tag` (optional semantic version tag)
-   `processed_at` (unix time), `ingest_version`, `schema_rev`

Index plan

-   `repo_ref` (hash), `id` (hash/exact), `block_kind` (hash), `visibility` (hash)
-   Optional `content` term/fulltext; embed vectors on selected predicates only

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user! The user notes that there are facets that are missing here. Instead of updating this section, we should have it point to the relevant sections in the @PLAN.md file, and if there is anything here that is missing in the plan md, discuss those with the user!

## 4) Architecture (Ports/Adapters)

Ports (interfaces in `internal/ports`, all methods take `context.Context`):

-   `StoragePort` (v24): `SetSchema(Alter)`, `Query`, `Mutate`; explicit version‑safe writes (close‑and‑create on change); facet support; helpers for batch mutations.
-   `GitPort`: Branch, current commit, target commit, `diffNameStatus(from,to)` with `-M -C` (rename/copy detection).
-   `ParserPort`: Parse Go files into intermediate `CodeBlock` structs (name, kind, receiver, file path, positions).
-   `LSPPort`: Resolve definitions and type info per reference; method receiver details.
-   `PackageInfoPort`: Module path, import path mapping, build context via `go/packages`.
-   `EnrichmentPort`: Summarize/Embed with idempotency (input_digest) and budgeting.
-   `LedgerPort`: Create/update/query `ingest.Task` entries and resume pending work.

Adapters (in `internal/adapters/...`):

-   `storage/dgraph`: dgo v240 client, schema install, mutations/queries, facets.
-   `git/cli`: thin wrapper over `git` for branch/commit/diff.
-   `parser/treesitter`: Go grammar to extract decls/defs quickly.
-   `lsp/gopls`: defs/refs/types; method receiver qualified names.
-   `pkgs/golist`: module and import path resolution.
-   `enrich/<provider>`: LLM + embedding providers.
-   `ledger/dgraph`: task persistence (or `ledger/memory` in tests).

Domain models (in `internal/code`): strongly typed `Block`, `Package`, `Project`; enums for `Visibility` and `BlockKind`.

> [!IMPORTANT] NOTES
>
> 1. This is likely out of date and incorrect. Let's compare it to the @PLAN.md content, if anything is here that isn't there, discuss with the user, otherwise we should have this section point to the relevant sections in the plan.md file.

## 5) Processing Pipeline (Incremental + Idempotent)

Initialization

1. Read current branch; compute `repo_ref = <repo_id>@<branch>`.
2. Ensure schema installed; ensure `repo.Metadata` exists for `repo_ref`.

Diff scope

-   Load `last_processed_commit` and set `target_commit`.
-   Compute `git diff --name-status -M -C <last_processed_commit> <target_commit>`.
-   Cases: Added → create; Modified → version bump; Deleted → end‑version; Renamed → update `file_path` only (ID stable via import path).

Extraction and dependency resolution

1. Parser extracts candidate blocks/symbols per changed file.
2. PackageInfo resolves import paths and module mapping.
3. LSP resolves referenced definitions to canonical IDs; set `relation` facet.
4. Build `depends_on` set of block IDs; attach `module_version` for third‑party deps.

SCC and levels

-   Build the subgraph for touched blocks; run Tarjan/Kosaraju to compute SCCs.
-   Assign `scc_id` (stable hash of sorted member IDs) and `level` by topological order on the SCC DAG.

Summarization roll‑up

-   Order: summarize by increasing `level` (bottom‑up). Summarize each SCC as a unit if needed.
-   Block summaries: based on content and direct dependencies.
-   Package summaries: aggregate salient points from contained blocks (exported API emphasized) and package dependencies.
-   Project summaries: aggregate salient points from contained packages; highlight entry points (packages named `main` under `cmd/...`) and public API packages.

Writes (two‑phase ingest + activation)

-   Structural (txn A): for each changed node, set `version_end` on the prior record; create a new record with `version_start`; retarget edges to the new UID. Mark an `ingest.Task` as `structural_done`.
-   Enrichment (txn B): for the new UID, call LLM/embedding; write `summary` and embeddings; mark task `enriched`.
-   Activation (txn C): after all tasks for this run are enriched, mark new records as `active` (or flip an `..._snapshot`), update `last_processed_commit = target_commit`, clear `target_commit`.

Concurrency & transactions

-   Bounded worker pool for parse/LSP; writer goroutine(s) perform batched mutations with retry/backoff ("stream writes").
-   All operations accept `ctx`; wrap errors with `%w` and include `repo_ref` for traceability.

Modes

-   Dev: Iterate on the current branch; use activation gating to keep reads consistent.
-   Release: On go.mod tag change, create new versions and close prior ones; tag repo.Metadata with `last_processed_tag`.

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user!

## 6) Namespace & Branch Management

Semantics (v25):

-   No Dgraph namespaces. Use `repo_id` + `branch`, and composite `repo_ref = repo_id@branch` as filter keys.
-   OSS: single cluster for all languages (native edges across repos). Prod: one cluster per language; cross‑cluster links resolved server‑side using dependency IDs.

Branch duplication (optional):

-   Copy nodes/edges from source `repo_ref` to target `repo_ref`, remapping in‑graph UIDs and preserving external links.
-   Create a fresh `repo.Metadata` for the target and reset commit/version pointers.

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user! This is likely duplicate information and as such, should point to the relevant sections in the plan.md file. discuss this with the user after doing an in depth analysis!

## 7) Versioning & Time Travel

Encoding

-   `GoVersionToInt(vX.Y.Z) = X*1_000_000 + Y*1_000 + Z`.
-   `version_start` is inclusive; `version_end` is null/0 while active and set when closed.

Git SHAs

-   `repo.Metadata.last_processed_commit` is the diff baseline; `target_commit` is the in‑progress target. Only after activation do we set `last_processed_commit = target_commit` and clear `target_commit`.

Queries

-   Current view: filter `active` (or current `..._snapshot`), `repo_ref`, and `node_domain/type`.
-   Time‑travel: `version_start <= V && (version_end == 0 || version_end > V)`.

Deletions

-   Close by setting `version_end = currentVersionInt`; keep historical records for time travel.

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user! This is likely missing from the @PLAN.md file and as such should be moved there. discuss with the user.

## 8) Testing Strategy (Table‑Driven + testcontainers)

Storage adapter tests (Dgraph v24 container):

-   Schema bootstrap idempotence.
-   Index efficacy on `repo_ref`, `id`, type predicates, version ints.
-   Version close‑and‑create transitions; edge facet reads/writes.

Ingest tests with fixture repos (`testdata/`):

-   Basic functions/types; methods with pointer/value receivers; interfaces.
-   Generics; build tags; std and third‑party deps.
-   File renames/moves across commits; deletions; package moves.
-   Assertions: stable IDs across renames (no origin prefixes); SCC grouping and levels; correct incremental update set; edges without duplicates.

Enrichment + Ledger tests:

-   Structural→Enrichment sequencing per node; idempotent re‑runs.
-   Crash injection between structural (txn A) and enrichment (txn B); resume via `ingest.Task`.
-   `input_digest` prevents duplicate LLM calls; budget limits enforced.

Ports tests:

-   `GitPort`: diff parsing including `-M -C` output.
-   `PackageInfoPort`: accurate module/import path resolution.
-   `LSPPort`: method receiver qualification and def locations.
-   `EnrichmentPort`: retry/backoff semantics; budget and timeout handling.
-   `LedgerPort`: create/update/query; prune completed tasks.

Coverage target: ≥90% for `internal/code`, `internal/ingest`, `internal/adapters/storage/dgraph`.

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user! This is likely missing from the @PLAN.md file and as such should be moved there. discuss with the user.

## 9) Open Decisions (to resolve before wireframe)

1. Canonical ID: drop origin prefixes (`std/`, `local/`, `mod/`); keep the SIV segment when present (e.g., `/v2`).
2. Method pointer receivers: ignore in ID; store `receiver_pointer` boolean metadata.
3. Build context: expose flags (`--tags`, `--goos`, `--goarch`) to control extraction set; persist context on nodes.
4. Edge metadata: use facets now for `relation`; consider `module_version` facet for third‑party dependencies.
5. Enrichment: summaries + embeddings are in MVP; define providers, budgets, and `input_digest` idempotency.

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user! This is likely duplicate information and as such, should point to the relevant sections in the plan.md file. discuss this with the user after doing an in depth analysis!

## 10) Roadmap & Acceptance Criteria

Phase 0 — Schema & Ports

-   Deliver Dgraph schema bootstrap and StoragePort (Alter/Query/Mutate, facets).
-   Implement GitPort and PackageInfoPort minimal surface.

Phase 1 — Extract & ID

-   Implement ParserPort (Tree‑sitter) and LSPPort (gopls) to extract blocks and resolve deps.
-   Implement canonical ID generator per section 2 (no origin prefixes; keep SIV when present).

Phase 2 — Ingest Orchestrator

-   Incremental processing from `last_processed_commit` to `target_commit` with `-M -C`.
-   SCC/level computation and persistence.
-   Two‑phase ingest (structural txn A → enrichment txn B) with ingest.Task ledger and activation.
-   Idempotent writes with retries and metrics/logging.

Phase 3 — Branch Ops & Versioning

-   Dev/Release flows; repo.Metadata updates; optional duplication with UID remap.

Acceptance Criteria (MVP)

-   Given a small Go repo with renames and interface calls, running `hylla update` builds a graph with:
    -   Stable canonical IDs across file renames; IDs change only when import paths change (no origin prefixes).
    -   `code.depends_on` edges with `relation` and `module_version` facets where determinable.
    -   SCCs and `level` assigned for blocks in the touched subgraph.
    -   Structural + Enrichment sequencing is crash‑safe; re‑runs are idempotent via input_digest.
    -   Activation flips current data atomically; `repo.Metadata.last_processed_commit` advances to `target_commit`.
    -   Optional branch duplication creates a logically identical graph under the new `repo_ref` and preserves external links.

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user! This is likely missing from the @PLAN.md file and as such should be moved there. discuss with the user.

## 11) Future Work (Post‑MVP)

-   LLM summaries and embeddings for blocks/packages/projects and edge summaries (facets).
-   Documentation processing (hierarchical sections, stable IDs) and doc→code linking.
-   Research papers domain and KG2RAG entity extraction; cross‑graph references.
-   Dgraph v25 true namespaces migration path.
-   Performance tuning (batch sizes, predicate selection, facets compression) based on measurement.

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user! I think there are issues here because the summaries and embeddings need to be there for everything but edges!

## 12) Learnings from HCGS (Code‑Craft) and How We Apply Them

HCGS (arXiv:2504.08975) validates our core design. We adopt these concrete practices:

-   Level‑based summarization: Compute SCCs, assign topological levels, process one level at a time (parallel within a level), then move upward. Deterministic, scalable, and cycle‑safe.
    -   NOTE: WE DO NOT wait until all of each level is done before processing higher levels. For each block its summary is run as soon as ALL dependents and children are processed. so if there is a path that is 2 levels long, that will likely complete before one that is 6 levels long because it will wait less for dependents. however, ALL dependents must be done, so packages and projects will have to wait until all its children and dependents are completed!
-   Structured summaries: Use a consistent summary schema so prompts and stored summaries are predictable; child summaries are injected into parent prompts (bottom‑up context propagation).
    -   NOTE: ALL dependent/child summaries are added as context in the prompt for the summary, but also all code from the lsp for third-party or stdlib blocks must be added as context too!
-   LSP‑centric resolution: Use LSP for definitions/references across languages; combine with language‑native package tooling (e.g., go/packages) to get canonical import paths.
-   Context‑aware embeddings: Generate embeddings from structured summaries (not raw code only) to capture dependency context.
    -   NOTE: We make and store embeddings for raw code (content) as well as for the summaries.
-   Bounded parallelism and batching: Explicit per‑level parallelism with rate/budget controls for LLM calls; stream writes to the DB in small batches with retries.
-   One store for graph + vectors: Unlike HCGS’s separate vector DB, we keep summaries, edges, and vectors in Dgraph v24 (HNSW), simplifying ops.
-   Production ingest safety: Two‑phase ingest (structural → enrichment) plus Activation and an ingest ledger with input_digest for crash‑safe, idempotent runs.

Deviations that suit Hylla:

-   Aggregation unit: We summarize at the Go package level (import path) instead of file level. This maps to Go’s import semantics and our canonical IDs.
-   Facets on edges: We record relation (calls/uses_type/implements) and module_version for third‑party deps, aiding analysis and time‑travel.
-   Enum modeling: Add `code.defines_value_of` edges (Const→Type) to make “list enum values” queries and summaries straightforward.

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user! This is likely missing from the @PLAN.md file and as such should be moved there. discuss with the user.

## 13) Note — Cross‑Language Import Units (Python, etc.)

-   Definition: “Package” means import unit for the language.
    -   Go: package (directory) identified by module import path.
    -   Python: module (file) or package (directory with import semantics, including namespace packages).
-   Metadata per Package:
    -   `language`: go|python|...
    -   `package_kind`: package|module|namespace
    -   `import_path`: canonical (dotted for Python, module path for Go)
-   IDs: remain import‑path based; keep SIV only for Go modules (majors ≥ 2). Python has no SIV.
-   Contains edges allowed:
    -   Project → Package (import unit)
    -   Package(kind=package) → Package(kind=module) for submodules (e.g., `mypkg` → `mypkg.utils`)
    -   Package → Block
-   Namespace packages (PEP 420): represent as a single logical Package keyed by `import_path` and store physical parts as metadata (list of directories). Alternate “per‑part” modeling is possible later if needed.
-   Summarization roll‑up: Block → Package(import unit) → Project, regardless of language.
-   Cross‑repo edges: same import‑path ID rules; Python uses dotted import paths; Go uses module import paths (with SIV segment when present).

> [!IMPORTANT] QUESTIONS
>
> 1. Comparing this to the @PLAN.md file, is this section accurate? Find any errors and discuss with the user! This is likely missing from the @PLAN.md file and as such should be moved there. discuss with the user.
