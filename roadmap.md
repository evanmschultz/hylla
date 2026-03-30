# Hylla Roadmap (from MVP to Docs and Papers)

Status: September 2, 2025 (historical). This file is a non-SSOT roadmap; see ARCHITECTURE.md and AGILE_PLAN.md for current requirements and status.

This roadmap sequences work from a production-viable Code MVP to Docs and Papers, with clear deliverables, tests, and acceptance criteria. It complements ARCHITECTURE.md (SSOT for the MVP) and DGRAPH_DEPLOYMENT.md (ops).

## Active Refactor Notes (2026-02-05)

- TUI/chat work will live in `internal/cli/tui` as a separate package to avoid further growth of `internal/cli`.
- Future hex-aligned refactor: move `internal/cli/tui` → `internal/adapters/tui` and shift the TUI interface into `internal/ports` (or an app layer), leaving `internal/cli` as a thin Cobra/Fang adapter.
- Keep the TUI `Service` interface stable and narrow so the eventual move to `internal/ports` is mechanical.
- Future post-structural cleanup: unify `embeddings_only` and `full_enrichment` process logging/progress under one shared, mode-agnostic execution contract so completed/total semantics, `INFO` vs `DEBUG` behavior, and process-log summaries stay consistent across update/inspect flows.
- Future TUI follow-up: restore reliable scrolling in the ingest/update process-log pane; recent dogfooding shows scrolling regressed even though the backend process flow is correct.

**Guiding principles**:

- Ship small, testable increments (hexagonal architecture, injected deps, TDD)
- Keep vectors + graph in Dgraph v24; pin images; validate with testcontainers
- Two-phase ingest (Structural → Enrichment) + Activation, with crash-safe resume

---

## Phase 0 — Foundations

### Deliverables

- Repo wiring: `cmd/hylla` entry; `internal/ports` interfaces; `internal/adapters` skeletons
- Storage (v24): `SetSchema(Alter)`, `Query`, `Mutate`; batched mutations with retry
- Test harness: testcontainers-go for `dgraph/standalone:v24.1.4`
- CI targets: `mage check`, package-scoped `mage checkPkg`, coverage report

### Tests

- Schema bootstrap idempotence
- Basic Alter/Query/Mutate round-trip

### Acceptance

- Local `mage check` spins up the required deterministic verification state and runs CRUD tests green

---

## Phase 1 — Code (Go) MVP: GraphRAG end-to-end

### Deliverables

1. **IDs & mapping**
    - Import-style IDs (keep SIV; no minor/patch). Stdlib mapping to `github.com/golang/go/src/...`
    - Builder: LSP (gopls) → definition → go/packages → import path → ID

2. **Ports/adapters**
    - GitPort: branch, current and target commit, `diffNameStatus(-M -C)`
    - ParserPort: Tree-sitter (Go) decl extraction
    - LSPPort: definitions/refs; method receivers
    - PackageInfoPort: module/import paths (go/packages)

3. **Data model & edges**
    - Types: `repo.Metadata`, `code.Project`, `code.Package`, `code.Block`
    - Edges: `code.contains` (Project→Package, Package→Block); `code.depends_on` (Block→Block) with facets `relation` and `module_version`
    - Enum: `code.defines_value_of` (Const→Type)

4. **Ingestion pipeline**
    - Diff from `last_processed_commit` → `target_commit`
    - Parse/LSP/PackageInfo; build edges with facets
    - SCC + level assignment on touched subgraph
    - Future: optional commit-range metadata per snapshot (from/to commits) for commit-filtered queries
    - Two-phase ingest + Activation:
        - Txn A Structural: close old, create new, retarget edges; mark ingest.Task `structural_done`
        - Txn B Enrichment: structured summary + embeddings; mark `enriched` with `input_digest`
        - Activation: set `active=true`, set `last_processed_commit = target_commit`

5. **Summaries & embeddings**
    - Structured summary schema (purpose, inputs, outputs, invariants, deps)
    - Level-by-level summarization; parallel inside each level; budget/rate controls
    - Embeddings from summaries (not raw code only)

6. **CLI minimal**
    - `hylla init` (schema bootstrap; ensure repo.Metadata)
    - `hylla update` (runs Phase 1 ingest for the current repo/branch)
    - `hylla query` (DQL helpers; show depends_on with facets)

### Tests

- Versioned writes: structural close-and-create, enrichment update, Activation
- Crash injection: fail between A and B; resume; verify no duplicate LLM calls (via `input_digest`)
- SCC/level determinism on fixture repos (renames, interfaces, generics)
- ID stability across file renames; ID change on import-path move
- Vector + graph retrieval: top-k on summaries + confirm subgraph rehydration via depends_on

### Acceptance

- Ingests a sample Go repo; `hylla query` returns relevant blocks via vector search; follows depends_on edges coherently
- Reruns are idempotent; crash-resume passes; Activation gating holds consistent reads

> [!IMPORTANT] Provider registry + Fantasy integration are the sole LLM path; SDK adapters are removed in Phase 5B.

---

## Phase 5B — Provider Compatibility (Parallel Track)

### Deliverables

- Provider registry in `.hylla/config.toml`: [providers.<name>] with type (openai|anthropic|openai-compat|openrouter|azure|bedrock|google).
- provider_ref selection for summaries and embeddings; embeddings require explicit provider_ref (no legacy fallback).
- Fantasy adapters are the only LLM API; composite adapter remains for split summary vs embedding providers.
- Structured outputs via Fantasy ObjectMode (auto|json|tool|text) with openrouter/openai-compat normalized to tool/text.
- Config surface: registry + provider_ref fields only.

### Tests

- Integration tests with a local HTTP server to verify base_url routing, headers, and provider_options are honored.
- End-to-end smoke with Fantasy providers (openai-compat/openrouter) only (env-gated).

### Acceptance

- Users can point summaries and embeddings at Fantasy providers via provider_ref, including openrouter and openai-compat.
- Users can select a non-OpenAI embedding provider + model when the provider supports embeddings (OpenAI-compatible).
- Legacy config is removed; provider_ref is required.
- SDKs removed; Fantasy is the only LLM API.

---

## Phase 2 — Docs (Code Documentation)

### Deliverables

- `docs.Project` root per `repo_ref`
- Sectioning: stable doc section IDs per file (e.g., README.md/installation/prerequisites) with a consistent splitter
- Linking: LLM identifies referenced code IDs; create edges from code.Block/Package to docs sections

### Flow

- Parse docs → section graph
- For each section, extract references; resolve to code IDs (require code already ingested)

### Details (aligned with ARCHITECTURE.md)

- Docs ingestion runs after code is ingested for the same `repo_ref`
- Minimal MVP path: aggregate all docs into a repo-level docs.Project summary and embedding
- Future: hierarchical sections with stable section IDs and doc→code linking
- Processing steps:
    1. Parse markdown/HTML files
    2. Create/merge a `docs.Project` node for the repo_ref
    3. Generate summary and embedding
    4. Store with same versioning scheme as code (snapshot windows)

### Tests

- Section ID stability across edits (rename within doc should preserve section anchor where possible)
- Linking accuracy on fixtures (docs that name functions/types and packages)

### Acceptance

- For a sample repo with docs, Hylla ingests docs, creates doc nodes, and links them from code; queries show "which docs describe this block"

> [!IMPORTANT] Define doc section chunking granularity and summary fields (to match retrieval needs).

---

## Phase 3 — Papers (Research PDFs)

### Deliverables

- Paper chunks with embeddings (flat); optional entity extraction (post-phase)
- Store under `node_domain=paper`; connect to code only when explicitly referenced (later)

### Tests

- Chunking determinism; embedding write/read

### Acceptance

- Papers stored and retrievable by vector search; coherent metadata present

### Details (aligned with ARCHITECTURE.md)

- Ingestion runs after docs; minimal MVP: flat chunking (e.g., 1200–1500 tokens) with overlap
- Generate embeddings immediately; store under `node_domain="paper"`
- No versioning for papers (immutable once processed)
- Future: KG2RAG entity extraction, linking to code/docs via extracted entities

> [!IMPORTANT] Entity model (KG2RAG) and code linking rules to be finalized after basic chunking works.

---

## Phase 4 — Developer UX & MCP Integration

### Deliverables

- Impact analysis API: `FindReferences(id)` (reverse edges into a node; includes code/docs/tests)
- CLI workflow: show dependents before refactors
- CLI help: document advanced inspect overrides and precedence (README_NOTES is the detailed reference)
- Focus-aware shortcuts modal in TUI: `?` opens a context-specific key/command help modal
  based on the currently focused pane/view, keeping footer hints intentionally minimal
- MCP integration (DQL-first):
    - Read-only DQL query tool (no raw DQL mutations)
    - Named DQL helper operations + ad-hoc DQL (both guardrailed)
    - Guardrails: explicit limits required, hard cap 50 unique nodes, recurse caps, timeouts
    - `expand(_all_)` allowed only via helper operations
    - Explicit graph selection when multiple graphs exist (local + remote)
    - Graph registry in `.hylla/config.toml`; remote defaults to Hylla (`backend = "hylla"`)
    - Streamable HTTP only (stdio not supported)
    - Long-running tasks return task IDs + MCP progress notifications
    - Enrichment modes: `structural_only`, `embeddings_only`, `full_enrichment`
    - Single `hylla` binary with `mcp` subcommand; optional `hylla-mcp` shim
    - Product surfaces: two MCP surfaces in docs and UX:
      - `remote MCP` (Hylla-managed, auth-protected)
      - `local-dev MCP` (user-managed)
    - Optional local remote-proxy/bridge is implementation detail, not a third product surface.
    - Context-load baseline:
      - stateless endpoints with startup tool-profile selection (preset/custom),
      - recommendation to run multiple narrow-scope endpoints.
    - MCP-native dynamic catalog baseline (implement now):
      - `tools/list` pagination for large tool catalogs,
      - `notifications/tools/list_changed` on effective tool-catalog changes.
    - Compatibility baseline:
      - clients with live refresh update in-session,
      - clients without live refresh re-sync on reconnect/startup.
    - Security baseline:
      - tool filtering/list visibility is not authorization,
      - enforce auth/capability checks on `tools/call`.
    - Future checkpoint (advanced adaptive/deferred flows only):
      - before adding client-specific intent-adaptive/deferred loading layers, re-check MCP standards and real client adoption (including Codex/OpenAI and Anthropic) and only implement approaches that are common/stable at that time.

### Notes

- Enterprise: retain full LLM failure artifacts for all Hylla-made graphs, excluding user-owned graphs by default (expect few user graphs).
- Future: optionally surface full structured-summary failure artifacts to clients (CLI/MCP) when retries are exhausted, to speed debugging.

### Tests

- End-to-end CLI flows and editor integration smoke tests
- MCP DQL guardrail enforcement + limit failures
- Graph selection routing (local + remote) with explicit graph refs

### Acceptance

- Editing flow uses Hylla to surface affected entities; returns meaningful, fast results
- MCP accepts DQL + helper operations and fails hard on unbounded queries

> [!IMPORTANT] Define the MCP protocol surface (methods, auth, transport) and ship it via the single `hylla` binary (`hylla mcp`).

---

## CI/CD Blueprint (v24 Only)

This section details concrete pipelines and tests to ship Hylla on Dgraph v24 using pinned Docker tags and the `dgo/v240` client.

### Pipeline Stages

1. **Code Quality**
    - go vet, golangci-lint, gofumpt (wired to `mage check`)
    - forbid accidental use of preview-only APIs outside the storage adapter (static check)

2. **Unit & Fast Integration**
    - Unit tests for domain logic (no DB)
    - Contract tests for `Storage` port using an in-memory fake

3. **Dgraph Job (Testcontainers)**
    - v24 job: `dgraph/standalone:v24.1.4` + `dgo/v240` client
    - Run the suite:
        - Schema bootstrap idempotence
        - Ingest flow: verify structural→enrichment sequencing and idempotence (re-runs do not duplicate records)
        - Crash recovery tests: inject a failure between structural (txn A) and enrichment (txn B); resume run and assert final state is correct
        - Ledger lifecycle: create/resume/prune `ingest.Task` entries; verify `input_digest` prevents duplicate LLM calls
        - `repo_ref` scoping enforced; cross-repo edges stay native
        - Transactions: concurrent writes to same ID resolve deterministically (retry/backoff)
        - Facets on `code.depends_on` read/write
        - Exports: RDF + schema round-trip for a small fixture

4. **Backup/Restore Drills**
    - v24 OSS: export to object storage and restore into a fresh cluster
    - v24 Enterprise: binary backups to S3/MinIO and restore

5. **Auth Tests (skip for OSS)**
    - If using v24 Enterprise + ACLs in prod: login/logout, role scoping, token rotation

6. **Performance & Soak (Nightly)**
    - 1–5M triples synthetic dataset; ingest/dep-edge fanout; percentile latencies on key queries
    - Run 60–120 min soak with mixed read/write; assert no memory growth, stable p99

7. **Upgrade Gate (v24.x → v24.y)**
    - Freeze; spin old and new clusters from pinned tags
    - Export from old; import into new; run full suite; diff snapshot queries
    - Canary a slice of production traffic (10–20%) behind a feature flag; roll back on SLO breach

### Test Matrix (Examples)

- Schema: create/drop predicates, HNSW vector index presence, background reindex
- Versioned writes: structural close-and-create; enrichment updates; idempotency on re-run
- Facets: write/read `relation` facet on `code.depends_on`
- Consistency: SCC/level fields recompute deterministically after updates
- Backup/restore: data parity + schema parity; verify `dgraph.type`, indexes, and counts

---

## Cross-Language Support (Post-MVP)

### Python Support

- **Parser**: Tree-sitter Python grammar
- **LSP**: pylsp or pyright
- **Package resolution**: importlib or ast module inspection
- **ID format**: Python uses dotted paths (e.g., `mypackage.module.function`)
- **No SIV**: Python doesn't use semantic import versioning

### JavaScript/TypeScript Support

- **Parser**: Tree-sitter JS/TS grammars
- **LSP**: typescript-language-server
- **Package resolution**: node_modules traversal, package.json parsing
- **ID format**: npm package names + file paths

### Rust Support

- **Parser**: Tree-sitter Rust grammar
- **LSP**: rust-analyzer
- **Package resolution**: Cargo.toml parsing
- **ID format**: crate names + module paths

### Language-Agnostic Abstractions

```go
type LanguageAdapter interface {
    ParseFile(ctx context.Context, path string) ([]Block, error)
    ResolveImport(ctx context.Context, importPath string) (string, error)
    BuildID(ctx context.Context, file string, pos Position) (string, error)
}
```

### Import Units & Contains (future)

- "Package" = import unit for the language
    - Go: package (directory) identified by module import path
    - Python: module (file) or package (directory with import semantics, including namespace packages)
- IDs remain import-path based (Go keeps SIV /vN when present; Python uses dotted paths)
- Allowed contains edges:
    - Project → Package (import unit)
    - Package(kind=package) → Package(kind=module) for submodules (e.g., `mypkg` → `mypkg.utils`)
    - Package → Block
- Namespace packages (PEP 420): represent as a single logical Package keyed by `import_path`; store physical parts as metadata (list of directories)

---

## Cross-Cutting Milestones & Ops

- **Performance**: measure ingestion throughput on a mid-size repo; bound parallelism by level
- **Storage cost**: validate vector index footprint; keep vectors only where needed
- **Backups/restore**: quarterly drills (OSS export/import; Enterprise backups if licensed)
- **Upgrade gate**: v24.x → v24.y export/import test before upgrade

---

## Dogfooding Strategy

### Phase 1: Hylla on Hylla

- Use Hylla on this repo first
- Track issues with summaries, retrieval, and linking
- Iterate on prompts and schemas based on results

### Phase 2: Popular Go Repos

- Test on well-known Go projects:
    - kubernetes/kubernetes (large scale)
    - gin-gonic/gin (web framework)
    - dgraph-io/dgraph (our DB)
- Measure performance, accuracy, and usefulness

### Phase 3: Cross-Language Testing

- Once Python/JS support lands, test on:
    - django/django
    - facebook/react
    - tensorflow/tensorflow

### Metrics to Track

- Ingestion speed (blocks/second)
- Summary quality (manual evaluation)
- Retrieval precision/recall
- Graph traversal latency (p50, p95, p99)
- Storage growth rate

---

## Open Items (tracked until resolved)

- **important_comments signal**: fields vs tags and indexing strategy
- **package→package coarse edge**: include or omit? (current leaning: omit)
- **Stdlib mapping coverage**: confirm mapping table completeness beyond core packages
- **Summarization prompt schema**: lock fields and examples; add per-domain variations as needed
- **Docs section ID generation**: finalize stable anchor format and renaming rules
- **Papers entity model**: define or defer until after initial chunking
- **MCP protocol surface and packaging**: DQL-only queries, helper ops catalog,
  guardrails, explicit graph selection, HTTP transport default.

---

## Timeline Estimates

### Q4 2025

- Phase 0: Foundations (2 weeks)
- Phase 1: Code MVP (6 weeks)
- Dogfooding on Hylla repo (2 weeks)

### Q1 2026

- Phase 2: Docs (3 weeks)
- Phase 3: Papers (2 weeks)
- Phase 4: Developer UX & MCP (3 weeks)
- Cross-language prototypes (4 weeks)

### Q2 2026

- Production deployment
- Performance optimization
- Enterprise features integration

---

## Success Metrics

### MVP Success (End of Phase 1)

- ✅ Ingest 10K Go files in < 10 minutes
- ✅ 90% test coverage on core packages
- ✅ Crash recovery works 100% of the time
- ✅ FindReferences returns results in < 100ms
- ✅ Summaries capture key functionality accurately

### Production Success (End of Phase 4)

- ✅ Support Go, Python, JavaScript
- ✅ Handle repos with 100K+ files
- ✅ Sub-second graph traversals at scale
- ✅ MCP integration works with major editors
- ✅ Used daily by development teams

## User additions that need organization and discussion

1. need statement level blocks. the idea is for languages like c we would be able to track down memory opening and closing so we could use a graph nav to ensure there are no memory leaks. for go we want this for go routines and the like.
2. simplify query tool to be hybrid by default with choices of mixture instead of having helper methods for each type. they should be args and encourage hybrid!
