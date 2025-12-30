# Hylla Plan — Single Source of Truth (MVP)

Status: 2025-11-20

This plan defines the minimum viable system to ingest code (first), then docs and papers, into a single Dgraph v25 database with deterministic IDs, versioned nodes, dependency edges, bottom-up summaries, and embeddings that power graph-aware retrieval and impact analysis.

-   **Scope now**: Code (Go-first), summaries + embeddings required.
-   **Next in this plan**: Docs (coding docs); Papers (research PDFs). Implementation follows after code, but data model and flow are defined here so everything lands in one graph.
-   **Deployment**: Dgraph v25. See DGRAPH_DEPLOYMENT.md for ops details (images, indexes, CI, backups).

## 1) Purpose & Scope

This document consolidates the Content Processing plan into a minimal, deterministic MVP that complies with project paradigms (hexagonal architecture, DI, TDD). It replaces speculative sections with concrete, shippable requirements for code ingestion, enrichment, and graph storage.

**Focus of MVP (must ship)**:

-   Deterministic extraction of Go code structure and dependencies via TreeSitter (CST) + LSP (gopls)
-   ID scheme derived from import paths and symbols
-   Dgraph v25 schema for code domain types, structural edges, and dependency relation maps
-   Incremental updates via git diff with rename/copy detection
-   Versioning and time-travel using integer versions plus git SHAs
-   Branch management using repo_ref semantics
-   Cycle handling (SCC condensation) and stable level assignment for traversal
-   Hexagonal ports/adapters with injected deps; context propagation; error wrapping (ALWAYS the GO WAY!)
-   Enrichment: LLM-generated summaries and embeddings for blocks/packages/projects executed immediately after structural ingest, with crash-safe resume

**Out of scope for MVP (defer to post-MVP)**:

-   Documentation section-level parsing and stable section IDs
-   Papers entity extraction and KG2RAG implementation
-   Edge summaries; advanced ranking and retrieval heuristics

**Key distinction**: Code processing is deterministic (parser + LSP provide exact structure), while Docs and Papers are inference-heavy (LLM identifies references and entities).

### Glossary (MVP)

-   L: graph level (SCC condensation level)
-   K: number of worker goroutines
-   repo_ref: `repo_id@branch` stable handle for a repo branch
-   run_id: ULID for a single ingest run
-   version_semver_int: semantic version encoded as `major*1_000_000 + minor*1_000 + patch` (reversible); prerelease/build kept in the string twin.
-   version_semver_str: exact semantic version string (may include prerelease/build or Go pseudo-version).
-   version_timestamp: unix seconds UTC from git committer date (used when semver is pseudo/untagged for ordering).
-   version_start/version_end: closed interval using `version_semver_int` (or pseudo semantics); `version_end = MaxInt64` marks open/current.
-   previous_snapshot: the most recent ingested snapshot before the current one, resolved from `repo.Metadata.snapshot_ledger` (supports non‑contiguous version numbers). If the ledger is missing (legacy data), fall back to the latest `version_start` < current.
-   visibility: `public|private` (Go: exported→public; unexported→private)
-   internal: boolean derived from import path containing `/internal/` at a path boundary
-   parent_id: ID of the immediate container (project→package, type→method, decl→statement, etc.)

## 2) IDs & Scoping

### Goals

-   IDs are stable across file moves/renames; derived from the Go import path, not filesystem path
-   Method scope uses dot notation on the receiver type: `Type.Method`
-   No origin prefixes (`local/`, `mod/`, `std`). Stdlib/third‑party distinctions are captured via dependency slice predicates, not in the ID
-   Ignore pointer-ness in the ID; retain it as metadata (e.g., `receiver_pointer: bool`)
-   Respect build context (tags/GOOS/GOARCH) when enumerating symbols

### Format

-   `<importPath>/<pkgRelPath>/<SymbolOrReceiver.Method>`
-   If the module uses a Semantic Import Version (SIV) segment (e.g., `/v2`, `/v250`), it appears in `<importPath>` as usual
-   Do not include minor/patch versions in the ID; record module version on dependency edges as metadata
-   `<importPath>` should be full path as imported in go.mod (including `github.com/{user}/{repo}`)

### Symbols

-   Functions: `FuncName`
-   Types: `TypeName`
-   Methods: `Receiver.Method`
-   Constants/Vars/TypeAliases: `Name` under their package

### Derivation (source of truth)

-   Use Tree‑sitter to enumerate declarations and CST children.
-   Use `gopls` (LSP) as the single source of truth to load packages on‑demand, resolve import paths, and map identifiers (through aliases, type aliases, and receiver types) to their defining package/symbol; fetch docs/signatures for external deps.
-   Store filesystem paths only as metadata (`file_path`); IDs never depend on paths.

### Standard Library IDs

For the Go standard library, use import paths directly (e.g., `encoding/json`). No `<std>` prefix is added.

### Examples

-   Local function: `github.com/evanmschultz/hylla/internal/ingest/Process`
-   Local method: `github.com/evanmschultz/hylla/internal/repo/Repository.Create`
-   Stdlib: `encoding/json/Unmarshal`
-   Third-party (with SIV): `github.com/dgraph-io/dgo/v250/dgo.NewTxn`

### Build Context (labels, not selection)

We ingest all files and attach build labels to nodes for query‑time filtering.

-   `build_goos`: []string of OS labels on each `code.Block` and `code.Package` (empty means universal)
-   `build_goarch`: []string of arch labels (empty means universal)
-   `build_tags`: []string of build tags (empty means none)

### BuildID Implementation (pseudo-code, gopls‑only)

```go
func BuildID(ctx context.Context, lsp LSPPort, fileURI string, pos Position) (string, error) {
    // gopls loads the package on-demand and resolves through aliases/type aliases
    def, err := lsp.Definition(ctx, fileURI, pos)
    if err != nil { return "", err }
    pkg, err := lsp.GetPackageInfo(ctx, fileURI)
    if err != nil { return "", err }
    // Compose symbol; pointer-ness stored separately as metadata
    sym := def.Symbol
    if def.Receiver != "" { sym = def.Receiver + "." + def.Symbol }
    return path.Join(pkg.ImportPath, sym), nil
}
```

### LSP (gopls) Performance Notes

-   gopls loads packages on demand. The first query for a package may be slower (cache warm‑up); subsequent queries are fast due to persistent caching.
-   Dynamic per‑position queries (definition/hover/implementation) return canonical import paths and resolve alias→type alias→method chains correctly (e.g., `r.Engine.Run()` traced back to `github.com/gin-gonic/gin` `Engine.Run`).

> [!NOTE] Alternative Build Systems (MVP)
>
> Bazel and other non‑standard build systems are not supported in the MVP. gopls requires standard Go modules/workspaces; Hylla relies on gopls as the single source of truth for import paths and symbol resolution.
> (MVP) We rely on gopls for import paths and symbol resolution.

## 3) Data Model (Dgraph v25)

### Types (via `dgraph.type`)

-   `code.Project`
-   `code.Package`
-   `code.Block`
-   `repo.Metadata` (ingest/process state only)

### Shared predicates

-   `repo_id` (hash), `branch` (hash), `repo_ref` (hash `repo_id@branch`)
-   `id` (hash) — ID from section 2
-   `node_domain` (enum: `code`|`docs`|`paper`|`metadata`)
-   `dgraph.type`
-   `version_start` (int; semver encoded), `version_end` (int; semver encoded, open/current records use `MaxInt64`), `version_semver_str` (string), `version_timestamp` (int64 git committer UTC for pseudo/untagged)
-   `introduced_version` (int; first snapshot where this ID appears)
-   `introduced_commit` (string; first commit where this ID appears)
-   `definition_version_start` (int; when this node's own code/content last changed)
-   `definition_version_end` (int; when this node's own code/content stopped being current)
-   `definition_commit_start` (string; commit where this node's own code/content last changed)
-   `definition_commit_end` (string; commit where this node's own code/content stopped being current)

### code.Block predicates

-   `content` (string)
-   `content_embedding` (vector)
-   `summary` (string)
-   `summary_embedding` (vector)
-   `visibility` (enum: `public`, `private`)
-   `block_kind` (enum: declarations: `func`, `method`, `struct`, `interface`, `const`, `var`, `type_alias`, `generic_func`, `generic_type`, `init`; statements: `if_statement`, `expression_switch_statement`, `type_switch_statement`, `for_statement`, `range_statement`, `select_statement`, `go_statement`, `defer_statement`, `call_expression`, `return_statement`, `assignment`)
-   `file_path` (string)
-   `scc_id` (string) — deterministic identifier for the SCC (Strongly Connected Component) this block belongs to at the current snapshot. Computed as a stable hash of `repo_ref`, `current_snapshot`, and the sorted member block IDs. Snapshot‑scoped (not a long‑term stable ID)
-   `scc_size` (int) — number of members in the SCC at this snapshot (diagnostic/filters)
-   `level` (int)
-   `parent_id` (string)
-   `build_goos` (list of strings)
-   `build_goarch` (list of strings)
-   `build_tags` (list of strings)
-   `deps_project` (list of strings, denormalized for search)
-   `deps_third_party` (list of strings, denormalized for search)
-   `deps_stdlib` (list of strings, denormalized for search)
-   `deps_third_party_versions` (JSON map importPath→module version)
-   `deps_stdlib_versions` (JSON map importPath→Go stdlib version)
-   `dependency_relations_project` (JSON map blockID→[]relation)
-   `dependency_relations_third_party` (JSON map importPath→[]relation)
-   `dependency_relations_stdlib` (JSON map importPath→[]relation)
-   `enriched` (bool), `enriched_at` (unix int)
-   `enrichment_model` (JSON string; provider/interface/model used for this block's summary)
-   `enrichment_run_id` (string; run that produced the summary)
-   `is_test` (bool) — true when derived from Go test sources (see design note below)
-   `external_docs` (JSON object map depID→LSP hover content) for stdlib/third-party targets referenced by this block (see design note)
-   `latest_commit` (string)
-   `run_id` (string; transient tag during a run) — ULID generated at ingest start

**Design Notes**:

-   Dependency slices (`deps_project`, `deps_third_party`, `deps_stdlib`) store IDs/import paths directly without suffix
-   Dependency relation maps capture **all** relation types for a given dependency target; `code.depends_on` is structural only
-   `deps_third_party_versions` derives module versions from go.mod/go.sum (importPath→version)
-   `deps_stdlib_versions` derives the Go standard library version from the module/toolchain (importPath→go_version)
-   Dgraph schema does not provide a native map type; JSON maps are stored as serialized JSON strings in string predicates and validated before write.
-   `introduced_*` fields are immutable per ID and always reflect the **first-ever** appearance of that ID across history (even if the ID disappears and is later reintroduced); ingestion must look up historical nodes by `id` to carry forward the earliest values without mutating closed nodes. If the earliest record lacks `introduced_commit`, do not backfill it with the current commit; leave it empty. `definition_*` fields move only when the node’s own code/content changes.
-   Blocks have `level` attribute for SCC traversal ordering
-   `visibility` (public/private) + `internal` (bool) enable filtering: public API excludes both private blocks and `/internal/` packages > QUESTION: Does this address the question from `### code.Block predicates` section?
-   `is_test` enables fast filtering of Go test code (derived from `_test.go` + `Test*/Benchmark*/Fuzz*/Example*` entrypoints) without conflating API visibility.

### code.Package

Attributes saved on `code.Package`:

-   `id = <importPath>`; `parent_id = <project id>`
-   `version_start`, `version_end`, `introduced_version`, `introduced_commit`
-   `definition_version_start`, `definition_version_end`, `definition_commit_start`, `definition_commit_end`, `latest_commit`
-   `summary`
-   `summary_embedding`
-   `content` (optional minimal listing)
-   `build_goos`
-   `build_goarch`
-   `build_tags` (lists)
-   `internal` (bool) derived from import path containing `/internal/`
-   `is_test` (bool) — true when the package name ends with `_test` or the package consists solely of Go test files
-   `code.contains` edges to direct child declarations

### code.Project

Attributes saved on `code.Project`:

-   `id = <module path>`
-   `version_start`, `version_end`, `introduced_version`, `introduced_commit`
-   `definition_version_start`, `definition_version_end`, `definition_commit_start`, `definition_commit_end`, `latest_commit`
-   `summary`
-   `summary_embedding`
-   `content` (optional top README excerpt later)
-   `build_goos`, `build_goarch`, `build_tags` (union of package labels, optional later as denormalized)
-   go_version (string); full go.mod dependency table (module → version) as attributes (or nested JSON string)
-   `code.contains` edges to packages

Multi‑module repos: create one `code.Project` per `go.mod` under the same `repo_ref`. Each package attaches to the nearest module’s project (nearest `go.mod`). Project nodes have no parent.

### Edges

-   `code.contains` (Project→Package, Package→Declaration, Type→Method, Declaration→Statement)
-   `code.depends_on` (Block→Block) — structural dependency edge (no external edges); relation details live in `dependency_relations_*` maps
-   `code.depends_on_package` (Package→Package) — package‑level import edges (derived from import declarations)
-   `code.defines_value_of` (Const→Type) — for Go enum patterns

### Edge facets

-   `async`: bool (true for calls in a `go` statement; representative only)
-   `deferred`: bool (true for calls in a `defer` statement; representative only)
-   `line`, `col`: integers for a representative call‑site location (relation lists live in `dependency_relations_*`)
-   `import_alias`: string (JSON). For package→package edges, JSON if an alias was used in import; block‑level `import_aliases` lists all aliases declared in the block.

**Decision**: No cross‑repo edges in MVP. Clients/servers resolve across repos using IDs and module metadata.

### repo.Metadata

-   `repo_id`, `branch`, `repo_ref`
-   `last_processed_commit` (git SHA baseline)
-   `target_commit` (git SHA for the current run)
-   `last_processed_tag` (optional semantic version tag)
-   `processed_at` (datetime, UTC), `ingest_version`, `schema_rev`
-   `snapshot_ledger` (JSON array of objects `{version_int, commit, timestamp}` in ascending order; authoritative for resolving `previous_snapshot`)
-   `enrichment_models` (JSON array; provider enum: `openai|anthropic`; interface enum scoped by provider: OpenAI=`api|codex`, Anthropic=`api|claude_code`; fields: `model`, `version`, optional `temperature`)
-   `embedding_model` (JSON object; currently provider `openai` only, interface `api`, fields `model`, `version`)

### Index plan

-   `repo_ref`, `id`, `block_kind`, `visibility`, `parent_id`, `internal`, `is_test`: @index(hash)
-   `deps_project`, `deps_third_party`, `deps_stdlib`: [string] @index(exact)
-   `build_goos`, `build_goarch`, `build_tags`: [string] @index(exact)
-   Optional `content` term/fulltext; embed vectors on selected predicates only

**Note**: Nodes with content or summary have corresponding `content_embedding` and `summary_embedding` (singular) fields indexed for vector search.

**Test detection**: `is_test` is derived for Go blocks from `_test.go` files and canonical Go test entrypoints (`Test*`, `Benchmark*`, `Fuzz*`, `Example*`). Used for filtering, impact analysis, and optional exclusion from public API views.

**Clarification**: `code.Block.content` is REQUIRED (ground truth for search and summaries). `content` is optional only on `code.Package`/`code.Project`, where it may hold a short excerpt (e.g., README snippet or file listing), never full code.

### DQL Schema Definition

```
# Shared predicates
repo_id: string @index(hash) .
branch: string @index(hash) .
repo_ref: string @index(hash) .
node_domain: string @index(hash) .
id: string @index(hash) .
parent_id: string @index(hash) .
internal: bool @index(hash) .
is_test: bool @index(hash) .
version_start: int .
version_end: int .  # semver-encoded; open/current records set to MaxInt64 sentinel
version_semver_str: string .
version_timestamp: int .  # git committer unix seconds UTC (used for pseudo/untagged ordering)
introduced_version: int .
introduced_commit: string .
definition_version_start: int .
definition_version_end: int .
definition_commit_start: string .
definition_commit_end: string .

# Common build-context labels
build_goos: [string] @index(exact) .
build_goarch: [string] @index(exact) .
build_tags: [string] @index(exact) .

# code.Block predicates
content: string .
content_embedding: float32vector @index(hnsw(metric:"cosine")) .
summary: string .
summary_embedding: float32vector @index(hnsw(metric:"cosine")) .
visibility: string @index(hash) .
block_kind: string @index(hash) .
file_path: string .
scc_id: string .
scc_size: int .
level: int .
receiver_type_id: string @index(hash) .
    import_aliases: string .  # JSON object alias->importPath for all imports declared in this block; validated before write
external_docs: string .  # JSON map depID->LSP hover content for stdlib/third-party deps referenced here
is_test: bool @index(hash) .

# Denormalized dependency slices
deps_project: [string] @index(exact) .
deps_third_party: [string] @index(exact) .
deps_stdlib: [string] @index(exact) .
deps_third_party_versions: string . # JSON map importPath->module version
deps_stdlib_versions: string . # JSON map importPath->go_version
dependency_relations_project: string . # JSON map blockID->[]relation
dependency_relations_third_party: string . # JSON map importPath->[]relation
dependency_relations_stdlib: string . # JSON map importPath->[]relation

run_id: string @index(hash) .
summary_context_ids: [string] .
enriched: bool .
enriched_at: datetime .
enrichment_model: string .
enrichment_run_id: string @index(hash) .
latest_commit: string .
introduced_commit: string .

# code.Package additional predicates

# Edges
code.contains: [uid] .
code.depends_on: [uid] @facets @reverse .
code.depends_on_package: [uid] @facets @reverse .
code.defines_value_of: [uid] @reverse .

# repo.Metadata predicates
last_processed_commit: string .
target_commit: string .
last_processed_tag: string .
processed_at: datetime .
ingest_version: string .
schema_rev: string .
current_snapshot: int .
snapshot_ledger: string . # JSON array of {version_int, commit, timestamp} records
enrichment_models: string .
embedding_model: string .

# Type definitions
type code.Project {
    repo_id
    branch
    repo_ref
    id
    node_domain
    version_start
    version_end
    introduced_version
    introduced_commit
    definition_version_start
    definition_version_end
    definition_commit_start
    definition_commit_end
    latest_commit
    content
    content_embedding
    summary
    summary_embedding
    summary_context_ids
    build_goos
    build_goarch
    build_tags
    code.contains
}

type code.Package {
    repo_id
    branch
    repo_ref
    id
    node_domain
    parent_id
    internal
    is_test
    version_start
    version_end
    introduced_version
    introduced_commit
    definition_version_start
    definition_version_end
    definition_commit_start
    definition_commit_end
    latest_commit
    content
    content_embedding
    summary
    summary_embedding
    summary_context_ids
    build_goos
    build_goarch
    build_tags
    code.contains
    code.depends_on_package
}

type code.Block {
    repo_id
    branch
    repo_ref
    id
    node_domain
    parent_id
    internal
    external_docs
    is_test
    version_start
    version_end
    introduced_version
    introduced_commit
    definition_version_start
    definition_version_end
    definition_commit_start
    definition_commit_end
    content
    content_embedding
    summary
    summary_embedding
    visibility
    block_kind
    file_path
    scc_id
    scc_size
    level
    receiver_type_id
    import_aliases
    deps_project
    deps_third_party
    deps_stdlib
    deps_third_party_versions
    deps_stdlib_versions
    dependency_relations_project
    dependency_relations_third_party
    dependency_relations_stdlib
    run_id
    summary_context_ids
    enriched
    enriched_at
    enrichment_model
    enrichment_run_id
    latest_commit
    code.depends_on
    code.defines_value_of
}

type repo.Metadata {
    repo_id
    branch
    repo_ref
    last_processed_commit
    target_commit
    last_processed_tag
    processed_at
    ingest_version
    schema_rev
    current_snapshot
    snapshot_ledger
    enrichment_models
    embedding_model
}

# repo.Index predicates
index_json: string .
default_branch: string @index(hash) .
updated_at: datetime .

type repo.Index {
    repo_id
    default_branch
    index_json
    updated_at
}
```

### Three Dependency Slices (logical view)

Dependencies are stored as `code.depends_on` (Block→Block, in-repo only) and `code.depends_on_package` (Package→Package) edges, and can be logically grouped:

-   **Project**: Dependencies within the same repo_ref
-   **ThirdParty**: External module dependencies (import paths; module versions stored in `deps_third_party_versions`)
-   **Language**: Standard library dependencies (import paths; Go stdlib version stored in `deps_stdlib_versions`)

This grouping is for API convenience; storage truth is the structural edges plus the relation maps on blocks. We also materialize the three lists (`deps_project`, `deps_third_party`, `deps_stdlib`) on each block for fast equality search. Origin is implied by which list contains the dependency.

Package→package edges are included in MVP to support fast topology queries and cycle detection.

### Repository Index (repo.Index)

Purpose: discoverability/catalog for what has been processed and is queryable. Not a driver of processing. Updated as part of Activation (atomic with `repo.Metadata`), not in a separate finalize step. Always UTC timestamps.

Activation update (atomic):

-   Validate invariants (`repo_ref`, `last_processed_commit`, `current_snapshot`).
-   Update `branches[branch].head` to the current commit (committer_date, UTC) and append a new range:
    -   `order = "first-parent"` and `commits = []` as an ordered array of `{sha, at}` between `from` and `to` (UTC committer_date). The array order is authoritative; do not re‑sort by time.
    -   Ranges may be non‑contiguous; the writer does not reject gaps (git diff can span multiple commits). Default writer emits the full first‑parent span.
-   Append the new snapshot (string) to `branches[branch].snapshots`.
-   Append any new Git tag strings (as go.mod would use) to `branches[branch].versions` and to top‑level `tags`.
-   If multi‑module tags are relevant, update `modules[modulePath].versions` and `modules[modulePath].version_index[tag] = {sha, at}`.
-   Set `updated_at` to `time.Now().UTC()`.

Repository Index JSON (strongly typed):

```jsonc
{
	"default_branch": "main", // REQUIRED, whatever is the default branch for the repo, be it 'main', 'master', or whatever!
	"branches": {
		"main": {
			// this is just an example by using 'main' here!
			"head": { "sha": "<sha>", "at": "<RFC3339Z committer_date>" },
			"snapshots": ["41", "42"], // Hylla snapshots as strings
			"versions": ["v1.2.3"], // Git tags in go.mod form (incl. pseudo)
			"ranges": [
				{
					"from": "<sha>",
					"to": "<sha>",
					"order": "first-parent",
					"commits": [{ "sha": "<sha>", "at": "<RFC3339Z>" }]
				}
			]
		}
	},
	"tags": ["v1.2.3"], // optional repo-wide convenience
	"modules": {
		// multi-module (if present)
		"github.com/acme/repo": {
			"versions": ["v1.2.3"],
			"version_index": {
				"v1.2.3": { "sha": "<sha>", "at": "<RFC3339Z>" }
			}
		}
	},
	"updated_at": "<RFC3339Z>"
}
```

Time semantics (UTC):

-   Git times in the index use committer date converted to UTC.
-   Hylla times (`processed_at`, node `enriched_at`, index `updated_at`) use `time.Now().UTC()` at their respective write phases.

Snapshot definition and naming:

-   **Snapshot** is the Hylla graph version counter incremented at Activation. A new snapshot is created only after a complete, successful update run, regardless of whether that run advanced commits, tags, or both. Store as strings in JSON; keep `current_snapshot` as `int` in schema.
-   Semver intervals enable time-travel queries by filtering nodes/edges with `version_start <= version_int_query` AND `version_end >= version_int_query`, treating `version_end = MaxInt64` as “open/current” (i.e., greater than any released version). For pseudo/untagged versions (0.0.0), use `version_timestamp` as a secondary key when needed.

## 4) Architecture (Ports/Adapters)

#### Module-to-Project Mapping (Go)

**IMPORTANT**: In Go, `code.Project` nodes represent modules (go.mod files). The mapping is direct:

-   **Graph nodes**: Each `code.Project` node has `id = <module_import_path>` (e.g., `github.com/evanmschultz/hylla`)
-   **Index entries**: repo.Index `modules` map keys match exactly the `code.Project.id` values
-   **Example mapping**:
    -   repo.Index: `modules["github.com/evanmschultz/hylla"].versions = ["v1.2.3"]`
    -   Graph query: `code.Project` where `id = "github.com/evanmschultz/hylla"` and `repo_ref = "github.com/evanmschultz/hylla@main"`

**Filtering workflow**:

1. Query repo.Index to discover available modules, branches, snapshots, and versions
2. Pick a branch from `branches[<name>]` to get commit ranges and snapshots
3. Optionally use `modules[<modulePath>].version_index[tag]` to find the commit SHA for a specific version
4. Query graph nodes with filters:
    - `repo_ref = repo_id@branch` (isolates the branch)
    - `version_start <= version_int_query` AND `version_end >= version_int_query` (time‑travel to a specific semantic version). Use `version_timestamp` as secondary ordering for pseudo/untagged (0.0.0) records.
    - `id = <module_path>` (for specific module/project)

### Ports (interfaces in `internal/ports`, all methods take `context.Context`)

-   `StoragePort` (internal adapter):
    - `Query(ctx, dql string, vars map[string]string) (*QueryResult, error)`
    - `Mutate(ctx, setNQ, delNQ string, commitNow bool) (*MutationResult, error)` — `setNQ`/`delNQ` may include facets; adapter owns txn boundaries and retries.
    - `DeleteRun(ctx, repoRef, runID string) error` — structural rollback only (clear staged `run_id` data after structural failure/crash). Enrichment failures resume by selecting `enriched=false`, not by deletion.
    - Result structs may include `Latency time.Duration` for internal metrics; wrappers can ignore.

-   Retriever (read-only wrapper): exposes only query/search atop `StoragePort.Query` (and vector client) to prevent accidental writes; houses fusion/dedup/ranking (vector + graph + keyword).

-   `GitPort`: Branch, current commit, target commit, `diffNameStatus(from,to)` with rename/copy detection (go-git equivalent of `-M -C`)
-   `ParserPort`: Parse Go files into intermediate CST (name, kind, receiver, file path, positions)
-   `LSPPort`: Resolve definitions and type info per reference; method receiver details; package metadata as needed
-   `EnrichmentPort`: Summarize/Embed with idempotency (input_digest) and budgeting
-   `LedgerPort`: Create/update/query `ingest.Task` entries and resume pending work

### Adapters (in `internal/adapters/...`)

-   `storage/dgraph`: dgo v25 client, schema install, mutations/queries, facets
-   `git/gogit`: pure-Go adapter using go-git for branch/commit/diff with rename/copy detection (tunable similarity thresholds); no system `git` dependency
-   `parser/treesitter`: Go grammar to extract declarations and CST statement nodes
-   `lsp/gopls`: definitions/references/types; method receiver qualified names; package metadata
-   `enrich/<provider>`: LLM + embedding providers (OpenAI embeddings; Anthropic or OpenAI LLM selectable)
-   `ledger/dgraph`: task persistence (or `ledger/memory` in tests)
-   `observability/logging`: use `github.com/charmbracelet/log` for CLI-friendly structured logging

-   `api/mcp`: MCP server adapter (stdio by default, optional HTTP) exposing a narrow method set for editors/agents; shares retriever/ingest services

LLM/embedding provider modes (MVP):

-   OpenAI API and Codex headless (`codex exec`) for LLM; embeddings via OpenAI API only (single configured embedding model).
-   Anthropic API and Claude Code headless (`claude -p`); wrap API via official Anthropic SDK, headless via CLI adapter.
-   Enrichment config constrained enums: provider `openai|anthropic`; interface scoped by provider (OpenAI: `api|codex`; Anthropic: `api|claude_code`).

### Domain models (in `internal/code`)

Strongly typed `Block`, `Package`, `Project`; enums for `Visibility` and `BlockKind`.

### Storage Port Interface

```go
type QueryResult struct {
    JSON    []byte
    Latency time.Duration // optional; internal metrics
}

**JSON contract**: `QueryResult.JSON` MUST encode a stable envelope so downstream retrievers can explain why a node surfaced. The recommended payload:

-   `search`: exact user intent that produced this result set (query text, filters, snapshot/version, pagination cursors, knobs like vector weight vs keyword weight). This captures “what search was done”.
-   `results`: ordered array of deduplicated hits. Each hit returns the full node object fetched from Dgraph (bounded by the retriever’s allowlist) plus computed metadata: canonical `id`, fused `score`, summary, and a `sources` map. The `sources` map is a per-method ballot (`vector`, `keyword`, `graph`, `hybrid`, etc.) recording how many times the node surfaced before dedup and the method-specific score slice. That ballot captures “what results” actually landed and how strongly each retrieval path voted for them.
-   `method_counts`: global aggregate counts per method computed after dedup (e.g., `{ "vector": 32, "keyword": 18, "graph": 11 }`). This lets the client describe distribution without recomputing.
-   Optional `debug`: gated by config to expose raw candidate IDs, latency per method, or tracing spans.

GraphQL API is **deferred (post-MVP/enterprise optional)**. For now, retrieval stays DQL via the retriever (CLI direct and MCP stdio). When added later, it will be delivery-only (no business logic) and call the same retriever/ingest services.

This structure keeps provenance in band, survives logging/analytics, and enforces that every response narrates both the user query and how each retrieval path contributed after internal deduplication.

type MutationResult struct {
    UIDs    map[string]string // assigned uids for blank nodes
    Mutated int               // number of nquads applied
    Latency time.Duration     // optional; internal metrics
}

type StoragePort interface {
    // Schema management is internal to the adapter implementation - not exposed to users
    Query(ctx context.Context, dql string, vars map[string]string) (*QueryResult, error)
    Mutate(ctx context.Context, setNQ, delNQ string, commitNow bool) (*MutationResult, error) // facets allowed; adapter handles txns/retries
    DeleteRun(ctx context.Context, repoRef, runID string) error                                // structural rollback only
}

### MCP surface (delivery adapter)

- Purpose: expose a lightweight agent/editor interface without duplicating business logic. Adapter lives in `internal/adapters/api/mcp` and invokes retriever (read) and ingest orchestrator (write).
- Methods (initial set): `status(repo_ref)`, `update(repo_ref, target_commit?)`, `query(searchRequest)`, `find_references(blockID, depth, snapshot?)`.
- Transport: stdio or Unix socket by default; JSON-RPC style payloads; bearer token optional for local dev, required in daemon/remote mode. HTTP transport may be added later but is not required for MVP.
- package as a separate binary or CLI subcommand to keep core clean.
- Telemetry: reuses logger/metrics/tracing ports; no new global singletons.

### CLI retrieval vs server modes

- CLI retains built-in `query/find-references` using the retriever directly (no server required) for local/offline use.
- MCP uses retriever via stdio by default.
- GraphQL is deferred; when added later it will be an **explicit opt-in server mode only** (never auto-started). CLI may optionally target it via a flag for remote/prod deployments; default CLI stays direct.

// Internal adapter installs schema at init; callers cannot change it. Enrichment resumes on enriched=false rather than deleting.
```

## 5) Processing Pipeline (Incremental + Idempotent)

### Initialization

1. Read current branch; compute `repo_ref = <repo_id>@<branch>`
2. Ensure schema installed; ensure `repo.Metadata` exists for `repo_ref`
3. Mandatory preflight (no writes if it fails):
    - Go workspace load/build check (e.g., `gopls` workspace load or `go list -deps ./...`).
    - If the code does not load/build, abort the run with a clear error; do not start structural staging. This prevents wasted LLM calls and inconsistent structural graphs.

**Branch Management**: Auto-detect current git branch; warn only when creating a NEW graph on non-`main` branch (not when copying). Support `hylla branch copy` to duplicate graphs to feature branches and in-place updates for development, this prevents rerunning LLM calls for the whole project when only a few blocks got changed on the new version or whatever. Version tracking uses closed intervals where `version_end == MaxInt64` means “current/open”; on each Activation we stamp `latest_commit` on the touched set while unchanged records stay open with `version_end = MaxInt64`.

### Diff scope

-   Load `last_processed_commit` and set `target_commit`
-   Compute a name‑status diff with rename/copy detection (`-M -C` equivalent) via go-git between `<last_processed_commit>` and `<target_commit>`
-   Cases:
    -   Added → create new records at snapshot S
    -   Modified → close‑and‑create for changed items
    -   Deleted → close prior records at S‑1 (no new record)
    -   Renamed (filesystem path changed, import path unchanged) → update `file_path` only; IDs remain stable
    -   Import path moved (e.g., package relocated under a new path or module path changed) → IDs change; treat as close‑and‑create (close prior at S‑1; create new at S)

### Extraction and dependency resolution (Go-first)

1. Parser (Tree‑sitter) extracts candidate blocks/symbols per changed file.
2. LSP (gopls) loads packages on‑demand and is the authority for import paths and symbol resolution (Semantic Import Versioning, SIV, honored); it resolves referenced definitions to IDs; record relation types in `dependency_relations_*` maps keyed by target ID or import path.
3. Methods: record `receiver_type_id` for each method (fully-qualified type ID via LSP) and add a structural edge method → receiver type; add `uses_type` to `dependency_relations_project` for that target.
4. Build `code.depends_on` edges (one per referenced internal block only); no external edges.
5. Add `code.depends_on_package` edges from package import declarations (aliases captured in `import_alias` when present).
6. Populate denormalized lists for search: `deps_project`, `deps_third_party`, `deps_stdlib`, plus version maps `deps_third_party_versions` and `deps_stdlib_versions`.
7. Derive `is_test` for Go blocks from `_test.go` files and canonical Go test entrypoints (`Test*`, `Benchmark*`, `Fuzz*`, `Example*`).
8. For external deps (stdlib/third‑party), fetch LSP hover content (docstrings + signatures/type info) and store per block in `external_docs` map keyed by dep ID (truncate to reasonable size); reuse for enrichment to avoid re-querying LSP.
9. No cross‑repo edges; external deps are represented by IDs and denormalized lists for client/server traversal.

### SCC and levels (impacted subgraph and leveling)

-   Impacted set (I): the nodes and edges that changed or are affected by changes and need new summaries
    -   Start with blocks structurally changed by git diff (added/modified/deleted).
    -   Add all reverse dependents reachable via `~code.depends_on` within the same `repo_ref` (transitively).
-   External deps (stdlib/third‑party) are excluded from I; they are treated as pre‑existing context. We still capture their LSP hover content once per block in `external_docs` during extraction so enrichment can rely on cached text without additional LSP calls. External code content is deferred (Phase 7).
-   Induced subgraph G[I]: the subgraph formed by I, containing only edges where both ends are in I.
-   Compute SCCs on G[I] (Tarjan/Kosaraju). Condense to SCC DAG D. Assign: (NOTE: `Tarjan/Kosaraju` are references to the [code-graph-paper](resources/arxiv/2504.08975.txt))
    -   Level 0: SCCs with no outgoing edges in D (members depend only on external or no internal deps).
    -   Level n (n ≥ 1): SCCs whose dependencies are all at lower levels (ensuring bottom-up processing).
        For each SCC, assign `level` to all members. An SCC (Strongly Connected Component) is a set of nodes that mutually reach each other. We write the same SCC summary to each member to ensure deterministic roll‑up when cycles exist.

**Impact closure clarification**: I includes (a) changed blocks/statements, (b) their ancestors up to package/project, and (c) all reverse dependents within the repo_ref; this ensures summaries roll up all the way to package and project even for small changes at level 0.

### Concurrent Processing Flow

```md
1. Bounded worker pool (K goroutines) for parse/LSP operations (K = number of workers)

    - Each worker processes one file at a time
    - Extracts blocks via TreeSitter
    - Resolves dependencies via LSP
    - Sends results to writer channel

2. Writer goroutine(s) for batched structural mutations (batching is for DB write efficiency)

    - Receives blocks from workers via channel
    - Batches structural mutations (e.g., 100 blocks per batch)
    - Implements retry with exponential backoff
    - Includes repo_ref in all error contexts (adds repo_ref to error messages for debugging multi-repo scenarios)

3. Enrichment starts only after structural phase succeeds for the full run
    - No summaries or embeddings are generated until structural ingest completes without error.
    - Enrichment scheduling is dependency-ready (a node waits only on direct children + direct dependency summaries; no global level barriers).
    - Progress is tracked via ingest.Task ledger (resume pending/structural_done tasks).
```

### Two-phase ingest + Activation

**Structural (txn A)**

-   Let `S = next_snapshot` and `target_commit` be the commit we’re ingesting.
-   Compute the impacted set I:
    -   Directly changed declaration and statement nodes/edges by git diff.
    -   Parents of changed declarations (type → package → project; methods’ receiver types).
    -   Internal dependents of changed declarations whose summaries must reflect the change.
    -   Statement nodes under changed declarations.
    -   Renames with content changes count as definition changes (definition_version_* advances even when the ID is stable).
-   For every item in I:
    -   Close the prior record by setting `version_end = previous_snapshot` (or edge facet `version_end = previous_snapshot`), where `previous_snapshot` is resolved from `repo.Metadata.snapshot_ledger`. If no prior snapshot exists, do not close.
    -   Create a new record with `version_start = S` and `version_end = MaxInt64` (open/current).
    -   Set `introduced_commit = target_commit` and `latest_commit = target_commit` (edge facets for edges).
    -   Tag new nodes with `run_id = $current_run` and retarget edges to the new UIDs.
    -   If a package or project becomes empty after deletions, close the prior record and do not create a new record for this snapshot.
-   For every non-impacted node/edge currently open: do not mutate; they stay open with `version_end = MaxInt64` and retain their prior `latest_commit`.
-   After the full structural phase succeeds, create `ingest.Task` entries for each newly created declaration record with `status = structural_done` (or `pending`, then immediately promoted). No tasks are created if structural ingest fails.

**Enrichment (txn B)**

-   Enrichment begins only after structural ingest completes successfully for the full run.
-   For each newly created declaration record (statements are deferred post‑MVP): compute `input_digest` and summarize/embed. If the digest matches the prior snapshot, copy forward `enriched` state and embeddings; otherwise write new `summary`/embeddings.
-   Scheduling follows prerequisites (see Summarization Roll‑up) and is dependency-ready (no global level barriers). SCCs are summarized as units and written back to each member.
-   Mark task `enriched` on success. Failures remain in the ledger for resume; no structural deletion occurs on enrichment failure.

**Activation (txn C)** (atomic): After all tasks for this run are enriched, in a single transaction:

-   Set `repo.Metadata.current_snapshot = next_snapshot`, set `processed_at = nowUTC`, update `last_processed_commit = target_commit`, and clear `target_commit`.
-   Append `{version_int: next_snapshot, commit: target_commit, timestamp: <committer unix>}` to `repo.Metadata.snapshot_ledger` (JSON array, ordered).
-   Update `repo.Index` for this `repo_id`: set/confirm `default_branch`, update `branches[branch].head`, append the new `CommitRange`, append the new snapshot string to `branches[branch].snapshots`, update `versions` and `modules.version_index` for any new tags; set `updated_at = nowUTC`.
-   Remove `run_id` from nodes tagged with `$current_run`.

### Crash Recovery via Ledger

```go
type IngestTask struct {
    UID           string   // Dgraph UID
    RepoRef       string   // repo_id@branch
    NodeDomain    string   // code|docs|paper
    TargetID      string   // Stable block/package ID
    VersionStart  int64    // Version being created
    Status        string   // pending|structural_done|enriched
    Attempts      int      // Retry counter
    Error         string   // Last error if any
    InputDigest   string   // SHA of content+params for idempotency
    CreatedAt     int64    // Unix timestamp
    UpdatedAt     int64    // Unix timestamp
}
```

On startup, resume any tasks stuck at `pending` or `structural_done`.

Structural failure cleanup (no trash by design):

-   All structural/enrichment writes for snapshot S are staged as new nodes/edges tagged with `run_id = $current_run` and `version_start = S`.
-   If TreeSitter/LSP fail or any structural step cannot complete, automatically delete all staged nodes/edges for `repo_ref` where `run_id == $current_run` (or `version_start == S`) and abort the run. Activation did not occur, so the new snapshot is not declared queryable.
-   Provide CLI helpers for manual cleanup when needed: e.g., `hylla graph clean --run <run_id>`, `hylla graph clean --snapshot <S>`, and `hylla branch delete <name>`.

### Example mutations (RDF N-Quads)

```
# Close prior version
<0x123> <version_end> "1020003" .

# Create new version
_:b <dgraph.type> "code.Block" .
_:b <node_domain> "code" .
_:b <repo_ref> "github.com/evanmschultz/hylla@main" .
_:b <id> "github.com/evanmschultz/hylla/internal/ingest/Process" .
_:b <version_start> "1020004" .
_:b <version_end> "9223372036854775807" .
_:b <block_kind> "func" .
_:b <visibility> "public" .
_:b <content> "func Process(...) { ... }" .

# Create structural edge (relation details live on the block)
_:b <code.depends_on> <0xabc> .
_:b <dependency_relations_project> "{\"github.com/evanmschultz/hylla/internal/foo/Bar\":[\"calls\"]}" .

# Tag with run_id for this ingest run
_:b <run_id> "run-2025-09-02T12:34:56Z" .

# Bump current snapshot on repo.Metadata at activation
<0xmeta> <current_snapshot> "1020004" .
```

### Enum example (Const → Type)

```
# Create a type (Color)
_:t <dgraph.type> "code.Block" .
_:t <node_domain> "code" .
_:t <repo_ref> "github.com/evanmschultz/hylla@main" .
_:t <id> "github.com/evanmschultz/hylla/internal/domain/types/Color" .
_:t <block_kind> "type" .
_:t <visibility> "public" .
_:t <version_start> "1020004" .

# Create constants and link them to the type via code.defines_value_of
_:c1 <dgraph.type> "code.Block" .
_:c1 <node_domain> "code" .
_:c1 <repo_ref> "github.com/evanmschultz/hylla@main" .
_:c1 <id> "github.com/evanmschultz/hylla/internal/domain/types/ColorRed" .
_:c1 <block_kind> "const" .
_:c1 <visibility> "public" .
_:c1 <version_start> "1020004" .
_:c1 <code.defines_value_of> _:t .

_:c2 <dgraph.type> "code.Block" .
_:c2 <node_domain> "code" .
_:c2 <repo_ref> "github.com/evanmschultz/hylla@main" .
_:c2 <id> "github.com/evanmschultz/hylla/internal/domain/types/ColorGreen" .
_:c2 <block_kind> "const" .
_:c2 <visibility> "public" .
_:c2 <version_start> "1020004" .
_:c2 <code.defines_value_of> _:t .
```

## 6) Summarization Roll-up (HCGS Learnings Applied)

HCGS (arXiv:2504.08975) validates our core design. We adopt these concrete practices:

### Level-based summarization (dependency-ready)

-   Compute SCCs and assign `level` as described above. Scheduling is dependency‑ready rather than a global level barrier:
    -   For a block b, define its internal prerequisites as its direct internal `code.depends_on` targets that are in I.
    -   For a type T (struct/interface), also treat all methods where `receiver_type_id == T.id` as prerequisites for T.
    -   For a package P, prerequisites are all direct child blocks (via `code.contains`).
    -   For a project, prerequisites are all direct child packages.
-   A work‑queue runs with K workers (K = number of goroutines, see glossary). A node enters the ready queue when all its prerequisites have been enriched. This maximizes parallelism across independent branches without waiting for unrelated chains.

### Structured summaries and context

Use a consistent summary schema so prompts and stored summaries are predictable. For Go (blocks, packages, and projects are summarized; statement summaries are deferred due to cost/complexity vs limited MVP benefit):

-   Internal context: inject summaries of `summary_context_ids` — the sorted, deduplicated set of direct internal deps (and methods for types) actually used for this summary. (NOTE: and 'children' of the block!)
-   External context: always attempt to inject Go doc/signatures for stdlib/third‑party symbols referenced by the node. If the LSP/go tooling returns no doc, inject an empty string; summarization never waits on external docs. External code snippets are deferred post‑MVP.
-   Prompt focus: summarize what this unit does and why, using child summaries and deps summaries for context; do not restate callees’ internal details (the graph already stores edges/attributes for that).

```json
{
	"purpose": "what it does and when to use it",
	"inputs": ["param types and meanings"],
	"outputs": ["return types and meanings"],
	"invariants": ["key assumptions and error conditions"],
	"deps": {
		"project": [
			"github.com/evanmschultz/hylla/internal/repo/Repository.Create",
			"github.com/evanmschultz/hylla/internal/domain/types/Node"
		],
		"third_party": ["github.com/dgraph-io/dgo/v250/NewClient"],
		"stdlib": ["encoding/json/Marshal", "fmt/Printf"]
	}
}
```

Child summaries are injected into parent prompts (bottom-up context propagation) via `summary_context_ids`.

### Test Identification

Tests are identified via `file_path` containing `_test.go`. No extra attributes needed - child blocks inherit test status through graph traversal. Tests are automatically marked as `internal=true` (not part of public API) but remain distinguishable from `/internal/` packages via file path.

**Query Examples**:

```dql
# Find all non-test code (exclude tests)
{
  q(func: eq(repo_ref, "github.com/evanmschultz/hylla@main"))
    @filter(type(code.Block) AND NOT regexp(file_path, "_test\\.go$")) {
    id
    block_kind
    summary
  }
}

# Find only test code
{
  q(func: eq(repo_ref, "github.com/evanmschultz/hylla@main"))
    @filter(type(code.Block) AND regexp(file_path, "_test\\.go$")) {
    id
    block_kind
    file_path
  }
}

# Find public API (exclude tests AND internal packages)
{
  q(func: eq(repo_ref, "github.com/evanmschultz/hylla@main"))
    @filter(type(code.Block)
      AND eq(visibility, "public")
      AND eq(internal, false)
      AND NOT regexp(file_path, "_test\\.go$")) {
    id
    summary
  }
}
```

External test packages (`foo_test`) are naturally `internal=false` but still filterable via file path pattern.

**Deferred**: Develop multi-shot prompt examples per `block_kind` with best practices (tracked separately once templates stabilize).

### Processing order

-   Blocks: scheduled when their internal deps (and type methods for structs/interfaces) finish enrichment.
-   SCCs: summarize each SCC as a unit at its assigned level; write the same SCC summary to each member.
-   Packages: summarize after all direct child blocks enriched; set package `level = max(child.level)+1`; include direct child block summaries in `summary_context_ids` (exported API emphasized is a display concern; the summary is complete regardless of exported/private).
-   Project: summarize after all packages enriched; set project `level = max(package.level)+1`; include direct package summaries in `summary_context_ids`; highlight entry points (packages named `main` under `cmd/...`).

### Context-aware embeddings

Generate embeddings from structured summaries (not raw code only) to capture dependency context. (NOTE: BOTH content and summaries of `code.Block`'s get embeddings so we can do a vector search on both simultaneously because a summary might not capture everything and 'raw' code wouldn't work great for natural language searches!)

### Structured LLM outputs

-   OpenAI API: Structured Outputs / JSON Schema; use tool-calling or `response_format` to enforce schema.
-   Codex headless (`codex exec`): `--output-schema` enables schema-validated JSON; emits JSONL when `--json`.
-   Anthropic API: structured outputs via beta header `structured-outputs-2025-11-13` (Sonnet 4.5 / Opus 4.1) with `output_format: json_schema` or `strict: true` tool use.
-   Claude Code headless (`claude -p --output-format json`): returns JSON but not schema-validated; keep prompt constraints and post-validate against the same schema used in templates.

### Bounded parallelism and batching

-   Dependency-ready parallelism with rate/budget controls for LLM calls (no global level barriers)
-   Stream writes to the DB in small batches with retries

### One store for graph + vectors

We keep summaries, edges, and vectors in Dgraph v25 (HNSW), simplifying ops.

### Production ingest safety

Two-phase ingest (structural → enrichment) plus Activation and an ingest ledger with input_digest for crash-safe, idempotent runs. Enrichment starts only after full structural success for the run.
Prompt templates: embed typed templates (one per `block_kind`, optionally scoped by `visibility`/`internal`) via Go `embed` under `resources/prompts/blocks/*.tmpl`; resolve at runtime and include the JSON schema expected from the LLM. Validate responses (e.g., `sjsonschema`) before accepting summaries/embeddings.

## 7) Namespace & Branch Management

### Semantics (v25)

-   No Dgraph namespaces. Use `repo_id` + `branch`, and composite `repo_ref = repo_id@branch` as filter keys
-   OSS: single cluster for all languages. Prod: one cluster per language. No cross‑repo edges in MVP; cross‑repo traversal is handled client/server‑side using dependency IDs.

### Branch duplication

**Implementation Notes**:

-   Branch duplication is required functionality for `hylla`
-   `git diff` must capture `go.mod` changes to update `code.Project` nodes
-   Copy nodes/edges from source `repo_ref` to target `repo_ref`, remapping in-graph UIDs and preserving external links (we do not create cross-repo edges)
-   Create a fresh `repo.Metadata` for the target and reset commit/version pointers
-   CLI support: `hylla branch copy --from main --to feature/x`; `hylla branch delete feature/x` after a successful PR merge

## 8) Versioning & Time Travel

### Version intervals (semantic)

-   Closed intervals with open-ended current: `version_start` and `version_end` store semver-encoded ints (`major*1_000_000 + minor*1_000 + patch`); `version_end = MaxInt64` marks “still current”.
-   On each run at version V:
-   Impacted items: close the prior record at `previous_snapshot` (resolved from `repo.Metadata.snapshot_ledger`) by setting `version_end = previous_snapshot`, then create a new record with `version_start = V`, `version_end = MaxInt64`, `version_semver_str = <exact tag or pseudo>`, `version_timestamp = <commit committer unix>`, and `latest_commit = target_commit`.
    -   Unchanged items: no write; they remain open with `version_end = MaxInt64` from the last time they changed.
    -   For pseudo/untagged (0.0.0) versions, set `version_semver_int = 0`, `version_semver_str = pseudo string`, and use `version_timestamp` for ordering when comparing untagged records.

> [!IMPORTANT] NOTE:
>
> 1. See discussions above about `version_end`!

### Git SHAs

-   `repo.Metadata.last_processed_commit` is the diff baseline; `target_commit` is the in‑progress target
-   Activation sets `current_snapshot`, updates `last_processed_commit = target_commit`, and clears `target_commit` (NOTE: `target_commit` only clears after a full and complete update of the 'repo' version's graph. that can't be updated if there is an issue that stops it part of the way through. same with last_processed. those only update after the full structural and enhancement phases are FULLY complete. this is the LAST thing to be updated!)
    -- On nodes we store `latest_commit` and `introduced_commit` predicates; on `code.depends_on` edges we store `latest_commit` and `introduced_commit` facets for provenance.

### Queries

-   Current view: obtain desired version as semver-int (or pseudo) and filter `version_start <= version_int_query` AND `version_end >= version_int_query`, alongside `repo_ref` and domain/type; for pseudo/untagged compare `version_timestamp` if `version_int_query` is 0.
-   Time‑travel: `version_start <= V` AND `version_end >= V` (V = semver-int); if V == 0, also apply timestamp logic.

### Deletions

-   If a declaration or edge is removed by diff at snapshot S, close its prior record with `version_end = previous_snapshot` and do not create a new record. Historical records remain for time travel.

## 9) Testing Strategy (Table-Driven + testcontainers)

### Storage adapter tests (Dgraph v25 container)

-   Schema bootstrap idempotence
-   Index efficacy on `repo_ref`, `id`, type predicates, version ints
-   Version close-and-create transitions; edge facet reads/writes
-   go-git rename/copy detection benchmark against fixture repo history (ensure parity with `git diff -M -C` expectations)

### Ingest tests with fixture repos (`testdata/`)

-   Basic functions/types; methods with pointer/value receivers; interfaces
-   Generics; build tags; std and third-party deps
-   File renames/moves across commits; deletions; package moves
-   Assertions: stable IDs across renames (no origin prefixes); SCC grouping and levels; correct incremental update set; edges without duplicates

> [!IMPORTANT] NOTE:
>
> 1. Use a real, local fixture repo (not one-off files) so integration tests are deterministic and run offline.

Decision: keep a local MIT-licensed Go fixture repo under `testdata/fixture-repo/.git` (no network dependency). Start with a minimal history to test structural failure gating and ledger resume, then expand it to cover renames/moves, build tags, std/third-party deps, and version tags. Use `testcontainers-go` to mount it for integration tests so runs stay deterministic and license-safe.

### Enrichment + Ledger tests

-   Structural→Enrichment sequencing per node; idempotent re-runs
-   Crash injection between structural (txn A) and enrichment (txn B); resume via `ingest.Task`
-   `input_digest` (SHA of content+params) prevents duplicate LLM calls; budget limits enforced

### Real LLM integration tests

-   Use real providers (OpenAI, Anthropic) with small deterministic prompts and fixtures.
-   CI (GitHub Actions): run ALL integration tests (Dgraph + real LLMs) on every PR and on pushes to main. Secrets are provided via repository environments.
-   Local: default `just test` runs without real LLMs if API keys are not present; provide explicit targets like `just test-real-llm` and `just test-all` to run full suites when keys are available.
-   No mocks. If required env vars are missing for a selected target, tests skip with a clear message.

### Ports tests

-   `GitPort`: diff parsing including `-M -C` output
-   `LSPPort`: method receiver qualification, def locations, and import path resolution
-   `EnrichmentPort`: retry/backoff semantics; budget and timeout handling
-   `LedgerPort`: create/update/query; prune completed tasks

Coverage target: ≥90% for all code.

## 10) Queries & Time Travel (DQL Examples)

**Cheat sheet (version filters using semver-int + `MaxInt64` sentinel)**
- Current view: obtain `cs` as the current semver-int (or pseudo) — e.g., from the latest tag or stored `current_version_int`; filter `le(version_start, cs) AND ge(version_end, cs)`. If `cs == 0` (pseudo/untagged), also order by `version_timestamp`.
- Time-travel to version `V`: filter `le(version_start, V) AND ge(version_end, V)`; if `V == 0`, apply `version_timestamp` to break ties among untagged records.
- Open/current rows use `version_end = MaxInt64`; no OR clauses are needed.

### Current view

Hylla allows arbitrary queries; it does not force internal version filters. The system is designed to keep graphs complete (mandatory preflight; automatic cleanup on structural failure; resume on enhancement). For deterministic results, most queries should filter by semantic version (Git tag as used in go.mod) or by commit hash. Version filtering uses semver-int intervals; open/current rows use `version_end = MaxInt64`.

```dql
{
  snap(func: eq(repo_ref, "github.com/evanmschultz/hylla@main")) @filter(type(repo.Metadata)) {
    cs as current_version_int  # semver encoded; fallback to latest tag-derived int if not stored
  }
  q(func: eq(repo_ref, "github.com/evanmschultz/hylla@main"))
    @filter(type(code.Block)
      AND le(version_start, val(cs))
      AND ge(version_end, val(cs))) {
    uid
    id
    block_kind
    visibility
    summary
  }
}
```

### Time-travel at snapshot S

```dql
{
  q(func: eq(repo_ref, "github.com/evanmschultz/hylla@main"))
    @filter(type(code.Block)
      AND le(version_start, 2001003)    # example: v2.1.3 -> 2,001,003
      AND ge(version_end, 2001003)) {
    uid
    id
    summary
  }
}
```

### Dependency traversal

```dql
{
  start(func: eq(id, "github.com/evanmschultz/hylla/internal/ingest/Process"))
    @filter(type(code.Block)) {
    uid
    id
    dependency_relations_project
    code.depends_on {
      uid
      id
      summary
    }
  }
}
```

### FindReferences (reverse traversal)

```dql
{
  # Find all blocks that depend on this one
  refs(func: eq(id, "github.com/evanmschultz/hylla/internal/repo/Repository.Create"))
    @filter(type(code.Block)) {
    uid
    id
    ~code.depends_on {
      uid
      id
      file_path
      summary
    }
  }
}
```

### List enum values for a type (reverse traversal)

```dql
{
  t(func: eq(id, "github.com/evanmschultz/hylla/internal/domain/types/Color")) @filter(type(code.Block)) {
    uid
    id
    ~code.defines_value_of {
      uid
      id
      block_kind
    }
  }
}
```

## 11) Developer UX & Impact Analysis

### FindReferences API

The graph structure naturally supports reverse traversal to find all dependents:

```go
func FindReferences(blockID string) ([]Reference, error) {
    query := `{
        refs(func: eq(id, $id)) @filter(type(code.Block)) {
            uid
            id
            ~code.depends_on {
                uid
                id
                file_path
                block_kind
                summary
                dependency_relations_project
            }
        }
    }`

    vars := map[string]string{"$id": blockID}
    result, err := storage.Query(ctx, query, vars)
    // Parse result into []Reference
    return references, nil
}
```

## Node & Edge Examples (Go, Complete)

The following end-to-end snippets show how each node type and edge is written and queried. They are illustrative and keep vectors elided.

### 1) repo.Metadata (ingest state)

```
# Create or update repo.Metadata for a repo_ref
_:meta <dgraph.type> "repo.Metadata" .
_:meta <repo_id> "github.com/evanmschultz/hylla" .
_:meta <branch> "main" .
_:meta <repo_ref> "github.com/evanmschultz/hylla@main" .
_:meta <last_processed_commit> "abc123" .
_:meta <target_commit> "def456" .
_:meta <processed_at> "1735940000" .
_:meta <ingest_version> "1" .
_:meta <schema_rev> "1" .
_:meta <current_snapshot> "1020004" .
```

### 2) Project, Package, Blocks (struct, method, init, func)

```
# Project
_:proj <dgraph.type> "code.Project" .
_:proj <node_domain> "code" .
_:proj <repo_id> "github.com/evanmschultz/hylla" .
_:proj <branch> "main" .
_:proj <repo_ref> "github.com/evanmschultz/hylla@main" .
_:proj <id> "github.com/evanmschultz/hylla" .
_:proj <version_start> "1020004" .

# Package
_:pkg <dgraph.type> "code.Package" .
_:pkg <node_domain> "code" .
_:pkg <repo_ref> "github.com/evanmschultz/hylla@main" .
_:pkg <id> "github.com/evanmschultz/hylla/internal/repo" .
_:pkg <version_start> "1020004" .

# Contains (project -> package)
_:proj <code.contains> _:pkg .

# Struct type
_:typ <dgraph.type> "code.Block" .
_:typ <node_domain> "code" .
_:typ <repo_ref> "github.com/evanmschultz/hylla@main" .
_:typ <id> "github.com/evanmschultz/hylla/internal/repo/Repository" .
_:typ <block_kind> "struct" .
_:typ <visibility> "public" .
_:typ <file_path> "internal/repo/repository.go" .
_:typ <version_start> "1020004" .

# Method with receiver_type_id and a call dep
_:m <dgraph.type> "code.Block" .
_:m <node_domain> "code" .
_:m <repo_ref> "github.com/evanmschultz/hylla@main" .
_:m <id> "github.com/evanmschultz/hylla/internal/repo/Repository.Create" .
_:m <block_kind> "method" .
_:m <visibility> "public" .
_:m <receiver_type_id> "github.com/evanmschultz/hylla/internal/repo/Repository" .
_:m <file_path> "internal/repo/repository.go" .
_:m <version_start> "1020004" .

# Structural edge: method depends on its receiver type
_:m <code.depends_on> _:typ .

# Structural edge: method calls a local function (illustrative)
_:callee <dgraph.type> "code.Block" .
_:callee <node_domain> "code" .
_:callee <repo_ref> "github.com/evanmschultz/hylla@main" .
_:callee <id> "github.com/evanmschultz/hylla/internal/repo/validateInput" .
_:callee <block_kind> "func" .
_:callee <visibility> "private" .
_:callee <version_start> "1020004" .
_:m <code.depends_on> _:callee .
_:m <dependency_relations_project> "{\"github.com/evanmschultz/hylla/internal/repo/Repository\":[\"uses_type\"],\"github.com/evanmschultz/hylla/internal/repo/validateInput\":[\"calls\"]}" .

# Init function (treated like any block; gated on its deps)
_:init <dgraph.type> "code.Block" .
_:init <node_domain> "code" .
_:init <repo_ref> "github.com/evanmschultz/hylla@main" .
_:init <id> "github.com/evanmschultz/hylla/internal/repo/init" .
_:init <block_kind> "init" .
_:init <visibility> "private" .
_:init <version_start> "1020004" .
# Example dependency of init
_:init <code.depends_on> _:typ .
_:init <dependency_relations_project> "{\"github.com/evanmschultz/hylla/internal/repo/Repository\":[\"uses_type\"]}" .

# Third-party dependency recorded via maps (no external edges)
_:m <deps_third_party> "github.com/other/dep" .
_:m <deps_third_party_versions> "{\"github.com/other/dep\":\"v1.2.3\"}" .
_:m <dependency_relations_third_party> "{\"github.com/other/dep\":[\"calls\"]}" .

# Contains (package -> blocks)
_:pkg <code.contains> _:typ .
_:pkg <code.contains> _:m .
_:pkg <code.contains> _:callee .
_:pkg <code.contains> _:init .
```

### 3) Enum (Const → Type) and reverse traversal (see also earlier example)

```
# Type
_:color <dgraph.type> "code.Block" .
_:color <node_domain> "code" .
_:color <repo_ref> "github.com/evanmschultz/hylla@main" .
_:color <id> "github.com/evanmschultz/hylla/internal/domain/types/Color" .
_:color <block_kind> "type" .
_:color <version_start> "1020004" .

# Consts
_:red <dgraph.type> "code.Block" .
_:red <node_domain> "code" .
_:red <repo_ref> "github.com/evanmschultz/hylla@main" .
_:red <id> "github.com/evanmschultz/hylla/internal/domain/types/ColorRed" .
_:red <block_kind> "const" .
_:red <version_start> "1020004" .
_:red <code.defines_value_of> _:color .

_:green <dgraph.type> "code.Block" .
_:green <node_domain> "code" .
_:green <repo_ref> "github.com/evanmschultz/hylla@main" .
_:green <id> "github.com/evanmschultz/hylla/internal/domain/types/ColorGreen" .
_:green <block_kind> "const" .
_:green <version_start> "1020004" .
_:green <code.defines_value_of> _:color .
```

### 4) Enrichment updates (summaries + provenance)

```
# Block summaries (write in Enrichment txn B)
<0xM> <summary> "Creates a repository record if inputs are valid..." .
<0xM> <summary_context_ids> "github.com/evanmschultz/hylla/internal/repo/validateInput" .
<0xM> <summary_context_ids> "github.com/evanmschultz/hylla/internal/repo/Repository" .

# Type summary includes its methods (receiver_type_id == type.id)
<0xT> <summary> "Repository encapsulates persistence; key operations include Create..." .
<0xT> <summary_context_ids> "github.com/evanmschultz/hylla/internal/repo/Repository.Create" .

# Package roll-up after child blocks are summarized
<0xP> <summary> "internal/repo provides persistence primitives and startup wiring..." .
<0xP> <summary_context_ids> "github.com/evanmschultz/hylla/internal/repo/Repository" .
<0xP> <summary_context_ids> "github.com/evanmschultz/hylla/internal/repo/Repository.Create" .
<0xP> <summary_context_ids> "github.com/evanmschultz/hylla/internal/repo/validateInput" .

# Project roll-up after packages are summarized
<0xProj> <summary> "Hylla orchestrates graph ingest and retrieval..." .
<0xProj> <summary_context_ids> "github.com/evanmschultz/hylla/internal/repo" .
```

### 5) Queries

Receiver and method association:

```dql
{
  m(func: eq(id, "github.com/evanmschultz/hylla/internal/repo/Repository.Create")) @filter(type(code.Block)) {
    id
    receiver_type_id
    dependency_relations_project
    code.depends_on {
      id
    }
  }
}
```

Package roll-up provenance:

```dql
{
  p(func: eq(id, "github.com/evanmschultz/hylla/internal/repo")) @filter(type(code.Package)) {
    id
    summary
    summary_context_ids
  }
}
```

Current view filtered by current_snapshot:

```dql
{
  snap(func: eq(repo_ref, "github.com/evanmschultz/hylla@main")) @filter(type(repo.Metadata)) { cs as current_snapshot }
  q(func: eq(repo_ref, "github.com/evanmschultz/hylla@main"))
    @filter(type(code.Block) AND le(version_start, val(cs)) AND ge(version_end, val(cs))) {
    id
    block_kind
    level
    summary
  }
}
```

Impacted set (reverse dependents) sketch:

```dql
{
  start(func: eq(id, "github.com/evanmschultz/hylla/internal/repo/validateInput")) @filter(type(code.Block)) {
    uid
  }
  # Reverse traversal to collect callers; depth chosen per repo size
  callers(func: uid(start)) @recurse(depth: 5) {
    uid
    id
    ~code.depends_on
  }
}
```

### Pre-commit workflow

```bash
# 1. Identify what you want to change
target := "github.com/evanmschultz/hylla/internal/repo/Repository.Create"

# 2. Check what depends on it
refs := FindReferences(target)
# Returns blocks that call this method, docs that reference it, tests that use it

# 3. Developer manually updates those files

# 4. Check cascade (what depends on the dependents)
for _, ref := range refs {
    secondLevel := FindReferences(ref.ID)
    // Continue until all impacts handled
}

# 5. Commit changes
git commit -m "Refactored Repository.Create API"

# 6. Update graph
hylla update  # Runs incremental ingest
```

### Configuration (hylla.toml, env, CLI)

-   Primary config file: `hylla.toml` with sections `[enrichment]`, `[embedding]`, `[dgraph]`, `[lsp]`, `[ingest]`, `[cli]`.
-   Provider fields: `provider` (`openai|anthropic` for LLM; `openai` for embeddings), `interface` (OpenAI: `api|codex`; Anthropic: `api|claude_code`), `model`, `version`, optional `temperature`, plus budget/timeout settings.
-   Precedence: CLI flags > environment variables (`HYLLA_*`) > `hylla.toml` defaults.
-   CLI UX: choose a Charmbracelet CLI-focused library (not full TUI) to keep the interface responsive and styled; record the concrete choice when selected.

## 12) Acceptance (MVP)

Given a small Go repo with renames and interface calls, running `hylla update` builds a graph with:

-   Stable IDs across file renames; IDs change only when import paths change (no origin prefixes)
-   `code.depends_on` edges per referenced internal block (structural only)
-   Dependency relation maps per block: `dependency_relations_project`, `dependency_relations_third_party`, `dependency_relations_stdlib`
-   Dependency slices + version maps per block: `deps_project`, `deps_third_party`, `deps_stdlib`, `deps_third_party_versions`, `deps_stdlib_versions`
-   SCCs and `level` assigned for blocks in the touched subgraph
-   Two-phase ingest (Structural → Enrichment), crash-safe via ingest ledger; idempotent via `input_digest`
-   Activation sets `repo.Metadata.current_snapshot` atomically and advances `last_processed_commit` to `target_commit`

## 13) Cross-Language Import Units (Post-MVP)

-   Scope now remains Go-only; this section records the forward design so IDs stay consistent when other languages arrive.
-   Definition of “package/import unit” by language: Go → import path (module + package dir); Python → dotted module/package (including namespace packages); others follow their native import semantics.
-   IDs stay import-path based; Go keeps SIV major segment, Python has no SIV. No origin prefixes.
-   Metadata per package node (when added later): `language`, `package_kind` (package|module|namespace), `import_path`, optional list of physical paths for namespace packages.
-   Allowed contains edges: Project → Package(import unit); Package(kind=package) → Package(kind=module) for submodules; Package → Block.
-   Roll-up: Block → Package(import unit) → Project, regardless of language. Cross-repo edges remain out of scope; traversal across repos uses IDs + module metadata client-side.

## 14) Post-MVP Backlog & Ideas

-   GraphQL delivery adapter (HTTP) over retriever/ingest for remote clients, auth/RBAC, and shaped projections; not required for OSS/MVP.

-   **Docs pipeline (post-MVP)**: Parse/ID sections first (stable section IDs), chunk within sections, embed immediately; run a later LLM pass to detect code references and create edges **from code to docs**. In-repo docs share the repo_ref; external docs live in their own repo_ref but still receive code→docs edges (post-MVP when cross-repo edges are allowed).
-   **Chunking heuristics**: Code docs → section-aware chunks (~400–800 tokens, minimal overlap, respect headings). Papers → larger flat chunks (~1200–1500 tokens, 10–20% overlap). Measure and tune when implementing docs/papers.
-   **Important comments signal**: Enrichment task to extract TODO / FIXME / WARNING / DEPRECATED-style comments; store as a typed list (indexed) per block/package for fast filtering; keep full text in content. Deferred to post-MVP.
-   **Optional statement summaries**: Config-gated summaries for statement nodes if we need more granular retrieval than block-level. Deferred to post-MVP.
-   **Optional external code context**: Token-limited external source snippets (prefer LSP hover content first) for third-party/stdlib deps when summaries need more than LSP docs. Deferred to post-MVP.
-   **Edge summaries (consider)**: Only complex edges (calls, documents, cross-domain) may merit summaries/embeddings; hierarchical `contains` stays summary-free. Decide post-MVP based on value vs cost.
-   **Edge direction principle**: For non-code content, edges originate at the volatile thing (code) and point to the referent (docs/papers). This aids branch duplication and impact analysis; implement once docs/papers ingestion is added.
