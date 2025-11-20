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
-   Dgraph v25 schema for code domain types and typed edges with relation facets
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
-   snapshot: integer counter set at the end of a successful Activation; a new snapshot is created after each end‑to‑end update (commit and/or tag). Used for time‑travel via `version_start/version_end`.
-   current_snapshot: the latest snapshot for a given `repo_ref`.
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

> [!IMPORTANT] QUESTIONS
>
> 1. Please explain this to the user!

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
-   `version_start` (int), `version_end` (int)

> [!IMPORTANT] QUESTIONS
>
> 1. Explain what `dgraph.type` means here to the user!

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
-   `enriched` (bool), `enriched_at` (unix int)
-   `latest_commit` (string), `introduced_commit` (string)
-   `run_id` (string; transient tag during a run) — ULID generated at ingest start

> [!IMPORTANT] QUESTIONS
>
> 1. With the visibility field, will this work properly for all kinds of go projects and would work similar to how the go docs site works where you can filter the things that are publicly exported for use as a package verse the internal things to make the package work? Also, do we need a third type for things that are exported between packages, say, internal/package_a/code -> internal/package_b/code? Think and discuss this with the user!

**Design Notes**:

-   Dependency slices (`deps_project`, `deps_third_party`, `deps_stdlib`) store IDs directly without suffix
-   Blocks have `level` attribute for SCC traversal ordering
-   `visibility` (public/private) + `internal` (bool) enable filtering: public API excludes both private blocks and `/internal/` packages > QUESTION: Does this address the question from `### code.Block predicates` section?

### code.Package

Attributes saved on `code.Package`:

-   `id = <importPath>`; `parent_id = <project id>`
-   `summary`
-   `summary_embedding`
-   `content` (optional minimal listing)
-   `build_goos`
-   `build_goarch`
-   `build_tags` (lists)
-   `internal` (bool) derived from import path containing `/internal/`
-   `code.contains` edges to direct child declarations

> [!IMPORTANT] QUESTIONS
>
> 1. `content` is this even possible or needed at the package level considering we can't have ALL the code for the package here!
> 2. Explain the [`build_goos`, `build_goarch`, `build_tags`] to the user!

### code.Project

Attributes saved on `code.Project`:

-   `id = <module path>`
-   `summary`
-   `summary_embedding`
-   `content` (optional top README excerpt later)
-   `build_goos`, `build_goarch`, `build_tags` (union of package labels, optional later as denormalized)
-   go_version (string); full go.mod dependency table (module → version) as attributes (or nested JSON string)
-   `code.contains` edges to packages

Multi‑module repos: create one `code.Project` per `go.mod` under the same `repo_ref`. Each package attaches to the nearest module’s project (nearest `go.mod`). Project nodes have no parent.

> [!IMPORTANT] QUESTIONS
>
> 1. `content` is this even possible or needed at the package level considering we can't have ALL the code for the package here!
> 2. Explain the [`build_goos`, `build_goarch`, `build_tags`] to the user!

### Edges

-   `code.contains` (Project→Package, Package→Declaration, Type→Method, Declaration→Statement)
-   `code.depends_on` (Block→Block) — emitted from declaration blocks and call‑expression statement blocks; targets are resolved via LSP
-   `code.depends_on_package` (Package→Package) — package‑level import edges (derived from import declarations)
-   `code.defines_value_of` (Const→Type) — for Go enum patterns

### Edge facets

-   `relation`: `calls|uses_type|implements|embeds|reads|writes|converts|asserts|panics`
-   `async`: bool (true for calls in a `go` statement)
-   `deferred`: bool (true for calls in a `defer` statement)
-   `line`, `col`: integers for call‑site location
-   `module_version`: third‑party version resolved via go.mod/go.sum
-   `version_start`, `version_end`: snapshot interval for the edge (closed interval)
-   `latest_commit`, `introduced_commit`: commit SHAs for edge provenance
    -   `import_alias`: string (JSON). For call edges, JSON like {"alias":"j","importPath":"encoding/json"}. For package→package, JSON if an alias was used in import. Edge‑level `import_alias` captures the alias used at the specific call/import site; block‑level `import_aliases` lists all aliases declared in the block.

**Decision**: No cross‑repo edges in MVP. Clients/servers resolve across repos using IDs and module metadata.

### repo.Metadata

-   `repo_id`, `branch`, `repo_ref`
-   `last_processed_commit` (git SHA baseline)
-   `target_commit` (git SHA for the current run)
-   `last_processed_tag` (optional semantic version tag)
-   `processed_at` (datetime, UTC), `ingest_version`, `schema_rev`

### Index plan

-   `repo_ref`, `id`, `block_kind`, `visibility`, `parent_id`, `internal`: @index(hash)
-   `deps_project`, `deps_third_party`, `deps_stdlib`: [string] @index(exact)
-   `build_goos`, `build_goarch`, `build_tags`: [string] @index(exact)
-   Optional `content` term/fulltext; embed vectors on selected predicates only

**Note**: Nodes with content or summary have corresponding `content_embedding` and `summary_embedding` (singular) fields indexed for vector search.

> [!IMPORTANT] QUESTIONS
>
> 1. Explain why `content` is marked as optional here to the user. If it is a code block, WE ALWAYS need the content.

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
version_start: int .
version_end: int .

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

# Denormalized dependency slices
deps_project: [string] @index(exact) .
deps_third_party: [string] @index(exact) .
deps_stdlib: [string] @index(exact) .

run_id: string @index(hash) .
summary_context_ids: [string] .
    enriched: bool .
    enriched_at: datetime .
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

# Type definitions
type code.Project {
    repo_id
    branch
    repo_ref
    id
    node_domain
    version_start
    version_end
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
    version_start
    version_end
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
    version_start
    version_end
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
    run_id
    summary_context_ids
    enriched
    enriched_at
    latest_commit
    introduced_commit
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

Dependencies are stored as `code.depends_on` (Block→Block) and `code.depends_on_package` (Package→Package) edges, and can be logically grouped:

-   **Project**: Dependencies within the same repo_ref
-   **ThirdParty**: External module dependencies (with module_version facet on edges; full go.mod table stored on Project node)
-   **Language**: Standard library dependencies (simple import paths like `encoding/json`)

This grouping is for API convenience; storage truth is the edges with facets. We also materialize the three lists (`deps_project`, `deps_third_party`, `deps_stdlib`) on each block for fast equality search. Origin is implied by which list contains the dependency.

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
-   Snapshots enable time-travel queries by filtering nodes/edges with `version_start <= snapshot <= version_end`.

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
    - `version_start <= snapshot <= version_end` (time‑travel to specific snapshot). Hylla does not enforce this; clients should apply it.
    - `id = <module_path>` (for specific module/project)

### Ports (interfaces in `internal/ports`, all methods take `context.Context`)

-   `StoragePort` (v25): `Query`, `Mutate`; explicit version-safe writes; facet support; helpers for batch mutations (schema setup is internal to adapter)
-   `GitPort`: Branch, current commit, target commit, `diffNameStatus(from,to)` with `-M -C` (rename/copy detection)
-   `ParserPort`: Parse Go files into intermediate CST (name, kind, receiver, file path, positions)
-   `LSPPort`: Resolve definitions and type info per reference; method receiver details; package metadata as needed
-   `EnrichmentPort`: Summarize/Embed with idempotency (input_digest) and budgeting
-   `LedgerPort`: Create/update/query `ingest.Task` entries and resume pending work

> [!IMPORTANT] QUESTIONS
>
> 1. Is this the most sensible way of doing this? Is this the GO Way? Will it be easy to reuse this all of this for other languages, for instance when we start adding the ability to ingest python. We want a separation of concerns that will easily demark things that are universal and things that are language specific so we don't have a major refactor when we add other languages. Think and discuss this with the user!

### Adapters (in `internal/adapters/...`)

-   `storage/dgraph`: dgo v25 client, schema install, mutations/queries, facets
-   `git/cli`: thin wrapper over `git` for branch/commit/diff using `-M -C` and configurable similarity thresholds (runtime dependency on system `git`) > QUESTION: Let the user know if this should use go-git or what package should we use to make this easiest to build and most robust!
-   `parser/treesitter`: Go grammar to extract declarations and CST statement nodes
-   `lsp/gopls`: definitions/references/types; method receiver qualified names; package metadata
-   `enrich/<provider>`: LLM + embedding providers (OpenAI embeddings; Anthropic or OpenAI LLM selectable)
-   `ledger/dgraph`: task persistence (or `ledger/memory` in tests)

> [!IMPORTANT] QUESTIONS
>
> 1. Is this the most sensible way of doing this? Is this the GO Way? Will it be easy to reuse this all of this for other languages, for instance when we start adding the ability to ingest javascript or whatever. We want a separation of concerns that will easily demark things that are universal and things that are language specific so we don't have a major refactor when we add other languages. Think and discuss this with the user!

### Domain models (in `internal/code`)

Strongly typed `Block`, `Package`, `Project`; enums for `Visibility` and `BlockKind`.

### Storage Port Interface

```go
type StoragePort interface {
    // Schema management is internal to the adapter implementation - not exposed to users
    Query(ctx context.Context, dql string, vars map[string]string) (*Result, error)
    Mutate(ctx context.Context, setNQ, delNQ string, commitNow bool) (*Result, error)
}

// Internal adapter implementation handles schema setup during initialization
// Users cannot modify the schema - it's defined by Hylla's domain model
```

> [!IMPORTANT] QUESTIONS
>
> 1. Is this complete enough pseudo-code for this stage? Let the user know what you think after you consider it!

## 5) Processing Pipeline (Incremental + Idempotent)

### Initialization

1. Read current branch; compute `repo_ref = <repo_id>@<branch>`
2. Ensure schema installed; ensure `repo.Metadata` exists for `repo_ref`
3. Mandatory preflight (no writes if it fails):
    - Go workspace load/build check (e.g., `gopls` workspace load or `go list -deps ./...`).
    - If the code does not load/build, abort the run with a clear error; do not start structural staging. This prevents wasted LLM calls and inconsistent structural graphs.

**Branch Management**: Auto-detect current git branch; warn only when creating a NEW graph on non-`main` branch (not when copying). Support `hylla branch copy` to duplicate graphs to feature branches and in-place updates for development, this prevents rerunning LLM calls for the whole project when only a few blocks got changed on the new version or whatever. Version tracking uses closed intervals where `version_end` marks the last valid snapshot (not 0 for current).

### Diff scope

-   Load `last_processed_commit` and set `target_commit`
-   Compute `git diff --name-status -M -C <last_processed_commit> <target_commit>`
-   Cases:
-   -   Added → create new records at snapshot S
-   -   Modified → close‑and‑create for changed items
-   -   Deleted → close prior records at S‑1 (no new record)
-   -   Renamed (filesystem path changed, import path unchanged) → update `file_path` only; IDs remain stable
-   -   Import path moved (e.g., package relocated under a new path or module path changed) → IDs change; treat as close‑and‑create (close prior at S‑1; create new at S)

### Extraction and dependency resolution (Go-first)

1. Parser (Tree‑sitter) extracts candidate blocks/symbols per changed file.
2. LSP (gopls) loads packages on‑demand and is the authority for import paths and symbol resolution (Semantic Import Versioning, SIV, honored); it resolves referenced definitions to IDs; set `relation` facet on edges.
3. Methods: record `receiver_type_id` for each method (fully-qualified type ID via LSP) and add an edge method → receiver type with `relation="uses_type"`.
4. Build `code.depends_on` edges (one per referenced internal block); attach `module_version` for third‑party deps.
5. Add `code.depends_on_package` edges from package import declarations (relation="imports").
6. Populate denormalized lists for search: `deps_project`, `deps_third_party`, `deps_stdlib`.
7. No cross‑repo edges; external deps are represented by IDs and denormalized lists for client/server traversal.

### SCC and levels (impacted subgraph and leveling)

-   Impacted set (I): the nodes and edges that changed or are affected by changes and need new summaries
    -   Start with blocks structurally changed by git diff (added/modified/deleted).
    -   Add all reverse dependents reachable via `~code.depends_on` within the same `repo_ref` (transitively).
    -   External deps (stdlib/third‑party) are excluded from I; they are treated as pre‑existing context (gopls provides their godoc for LLM context).
-   Induced subgraph G[I]: the subgraph formed by I, containing only edges where both ends are in I.
-   Compute SCCs on G[I] (Tarjan/Kosaraju). Condense to SCC DAG D. Assign: (NOTE: `Tarjan/Kosaraju` are references to the [code-graph-paper](resources/arxiv/2504.08975.txt))
    -   Level 0: SCCs with no outgoing edges in D (members depend only on external or no internal deps).
    -   Level n (n ≥ 1): SCCs whose dependencies are all at lower levels (ensuring bottom-up processing).
        For each SCC, assign `level` to all members. An SCC (Strongly Connected Component) is a set of nodes that mutually reach each other. We write the same SCC summary to each member to ensure deterministic roll‑up when cycles exist.

> [!IMPORTANT] NOTE
>
> 1. `-   External deps (stdlib/third‑party) are excluded from I; they are treated as pre‑existing context (gopls provides their godoc for LLM context).` We should actually have each code block store the go docs for the external deps in the attributes of the code blocks. So we need to update ALL sections of the plan above. This will save LSP runs and prevent any issues from LSP during enrichment phase. Discuss how this should look to the user and if there is anything else that we need to consider for this!
> 2. `Induced subgraph G[I]: the subgraph formed by I, containing only edges where both ends are in I.` This seems incorrect. Shouldn't this subgraph be ALL the code blocks affected by the changed code. Meaning, if level 0 code is changed, even in a small way, ALL code blocks that are its parent or depend on it will have their summaries updated during enrichment, including the stuff at the project level. Or is the user misunderstanding the purpose of this sub graph? We need to make sure that ALL summaries are properly updated, remember, summaries for parent and blocks that depend on other blocks need the complete and accurate summaries from all their children and dependents blocks to make sure their summary is accurate. This goes all the way to the top, the project level!

### Concurrent Processing Flow

```md
1. Bounded worker pool (K goroutines) for parse/LSP operations (K = number of workers)

    - Each worker processes one file at a time
    - Extracts blocks via TreeSitter
    - Resolves dependencies via LSP
    - Sends results to writer channel

2. Writer goroutine(s) for batched mutations (batching is for DB write efficiency; scheduling is dependency‑ready — no global level barrier)

    - Receives blocks from workers via channel
    - Batches mutations (e.g., 100 blocks per batch)
    - Executes two-phase ingest per batch (batching is for DB write efficiency; scheduling is dependency-ready - nodes enrich as soon as their deps are ready):
      a. Structural mutations
      b. Enrichment calls
    - Implements retry with exponential backoff
    - Includes repo_ref in all error contexts (adds repo_ref to error messages for debugging multi-repo scenarios)

3. Streaming writes prevent memory accumulation
    - Blocks are written as soon as batch is ready
    - No need to hold entire codebase in memory
    - Progress tracked via ingest.Task ledger
```

> [!IMPORTANT] NOTE
>
> 1. We also need to not here that our fail catching stuff is only updated after a successful block write, so we don't think we don't have to redo a batch that didn't properly save after a crash.
> 2. Remember, idiomatic go error handling and propagation with clear messages so we know exactly what is going wrong at any stage, e.g. redoing a batch because of a crash. Please discuss this with the user and make sure it is clear throughout the PLAN.md file!

### Two-phase ingest + Activation

**Structural (txn A)**

-   Let `S = next_snapshot` and `target_commit` be the commit we’re ingesting.
-   Compute the impacted set I:
    -   Directly changed declaration and statement nodes/edges by git diff.
    -   Parents of changed declarations (type → package → project; methods’ receiver types).
    -   Internal dependents of changed declarations whose summaries must reflect the change.
    -   Statement nodes under changed declarations.
-   For every item in I:
    -   Close the prior record by setting `version_end = S-1` (or edge facet `version_end = S-1`).
    -   Create a new record with `version_start = S` and `version_end = S`.
    -   Set `introduced_commit = target_commit` and `latest_commit = target_commit` (edge facets for edges). > QUESTION: Should this be only for "new" blocks, or updated ones too? Discuss with the user!
    -   Tag new nodes with `run_id = $current_run` and retarget edges to the new UIDs.
-   For every non-impacted node/edge currently open:
    -   Do not mutate these records during structural staging. Record their identifiers for extension at Activation (set `version_end = S` then).
    -   Their `latest_commit` may be updated at Activation as part of the commit boundary write.
-   Mark an `ingest.Task` as `structural_done` for each newly created declaration record.

**Enrichment (txn B)**

-   For each newly created declaration (and, if configured, statement) record: compute `input_digest` and summarize/embed. If the digest matches the prior snapshot, copy forward `enriched` state and embeddings; otherwise write new `summary`/embeddings.
-   Mark task `enriched` on success. Scheduling follows prerequisites (see Summarization Roll‑up).

**Activation (txn C)** (atomic): After all tasks for this run are enriched, in a single transaction:

-   Set `repo.Metadata.current_snapshot = next_snapshot`, set `processed_at = nowUTC`, update `last_processed_commit = target_commit`, and clear `target_commit`.
-   Update `repo.Index` for this `repo_id`: set/confirm `default_branch`, update `branches[branch].head`, append the new `CommitRange`, append the new snapshot string to `branches[branch].snapshots`, update `versions` and `modules.version_index` for any new tags; set `updated_at = nowUTC`.
-   Remove `run_id` from nodes tagged with `$current_run`.

> [!IMPORtANT] QUESTIONS
>
> 1. `Remove `run_id`from nodes tagged with`$current_run`.` explain this to the user!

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
_:b <block_kind> "func" .
_:b <visibility> "public" .
_:b <content> "func Process(...) { ... }" .

# Create edge with facets
_:b <code.depends_on> <0xabc> (relation="calls", module_version="v0.9.1") .

# Tag with run_id for this ingest run
_:b <run_id> "run-2025-09-02T12:34:56Z" .

# Bump current snapshot on repo.Metadata at activation
<0xmeta> <current_snapshot> "1020004" .
```

> [!IMPORtANT] QUESTIONS
>
> 1. Is this accurate and complete?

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

> [!IMPORtANT] QUESTIONS
>
> 1. Is this accurate and complete?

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

Use a consistent summary schema so prompts and stored summaries are predictable. For Go (all nodes are summarized; statement nodes use short, block‑kind specific prompts):

-   Internal context: inject summaries of `summary_context_ids` — the sorted, deduplicated set of direct internal deps (and methods for types) actually used for this summary. (NOTE: and 'children' of the block!)
-   External context: always attempt to inject Go doc/signatures for stdlib/third‑party symbols referenced by the node. If the LSP/go tooling returns no doc, inject an empty string; summarization never waits on external docs.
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

> [!IMPORtANT] QUESTIONS
>
> 1. Is this accurate and complete?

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

> [!IMPORtANT] QUESTIONS
>
> 1. Is this accurate and complete?

**TODO**: Develop comprehensive multi-shot prompts for each `block_kind` with examples and best practices for summary generation.

### Processing order

-   Blocks: scheduled when their internal deps (and type methods for structs/interfaces) finish enrichment.
-   SCCs: summarize each SCC as a unit at its assigned level; write the same SCC summary to each member.
-   Packages: summarize after all direct child blocks enriched; set package `level = max(child.level)+1`; include direct child block summaries in `summary_context_ids` (exported API emphasized is a display concern; the summary is complete regardless of exported/private).
-   Project: summarize after all packages enriched; set project `level = max(package.level)+1`; include direct package summaries in `summary_context_ids`; highlight entry points (packages named `main` under `cmd/...`).

> [!IMPORtANT] NOTE
>
> 1. Remember, we start with level 0 code blocks and then go up!

### Context-aware embeddings

Generate embeddings from structured summaries (not raw code only) to capture dependency context. (NOTE: BOTH content and summaries of `code.Block`'s get embeddings so we can do a vector search on both simultaneously because a summary might not capture everything and 'raw' code wouldn't work great for natural language searches!)

### Bounded parallelism and batching

-   Explicit per-level parallelism with rate/budget controls for LLM calls
-   Stream writes to the DB in small batches with retries

### One store for graph + vectors

We keep summaries, edges, and vectors in Dgraph v25 (HNSW), simplifying ops.

### Production ingest safety

Two-phase ingest (structural → enrichment) plus Activation and an ingest ledger with input_digest for crash-safe, idempotent runs.

**TODO**: Create prompt system with `embed` package for template strings with interpolation. Block-kind-specific prompts for optimal summaries.

## 7) Namespace & Branch Management

### Semantics (v25)

-   No Dgraph namespaces. Use `repo_id` + `branch`, and composite `repo_ref = repo_id@branch` as filter keys
-   OSS: single cluster for all languages. Prod: one cluster per language. No cross‑repo edges in MVP; cross‑repo traversal is handled client/server‑side using dependency IDs.

> Decision: No cross‑repo edges in MVP; server/client handle traversal.

### Branch duplication

**Implementation Notes**:

-   Branch duplication is required functionality for `hylla`
-   `git diff` must capture `go.mod` changes to update `code.Project` nodes
-   Copy nodes/edges from source `repo_ref` to target `repo_ref`, remapping in-graph UIDs and preserving external links (we do not create cross-repo edges)
-   Create a fresh `repo.Metadata` for the target and reset commit/version pointers
-   CLI support: `hylla branch copy --from main --to feature/x`; `hylla branch delete feature/x` after a successful PR merge

## 8) Versioning & Time Travel

### Ingest snapshots

-   Closed intervals. `version_start` is the snapshot when a record becomes valid (inclusive);
    `version_end` is the latest snapshot where the record is current (inclusive). On each run at snapshot S:
    -   Impacted items get a new record with `version_start = S` and `version_end = S`, while their prior record is closed at `S-1`.
    -   Unchanged items extend their existing record by setting `version_end = S` (no new record).

> [!IMPORTANT] NOTE:
>
> 1. See discussions above about `version_end`!

### Git SHAs

-   `repo.Metadata.last_processed_commit` is the diff baseline; `target_commit` is the in‑progress target
-   Activation sets `current_snapshot`, updates `last_processed_commit = target_commit`, and clears `target_commit` (NOTE: `target_commit` only clears after a full and complete update of the 'repo' version's graph. that can't be updated if there is an issue that stops it part of the way through. same with last_processed. those only update after the full structural and enhancement phases are FULLY complete. this is the LAST thing to be updated!)
    -- On nodes we store `latest_commit` and `introduced_commit` predicates; on `code.depends_on` edges we store `latest_commit` and `introduced_commit` facets for provenance.

### Queries

-   Current view: obtain `current_snapshot` from `repo.Metadata` and filter `version_start <= current_snapshot <= version_end`, alongside `repo_ref` and domain/type
-   Time‑travel: `version_start <= V <= version_end`

### Deletions

-   If a declaration or edge is removed by diff at snapshot S, close its prior record with `version_end = S-1` and do not create a new record. Historical records remain for time travel

## 9) Testing Strategy (Table-Driven + testcontainers)

### Storage adapter tests (Dgraph v25 container)

-   Schema bootstrap idempotence
-   Index efficacy on `repo_ref`, `id`, type predicates, version ints
-   Version close-and-create transitions; edge facet reads/writes

### Ingest tests with fixture repos (`testdata/`)

-   Basic functions/types; methods with pointer/value receivers; interfaces
-   Generics; build tags; std and third-party deps
-   File renames/moves across commits; deletions; package moves
-   Assertions: stable IDs across renames (no origin prefixes); SCC grouping and levels; correct incremental update set; edges without duplicates

> [!IMPORTANT] NOTE:
>
> 1. We NEED REAL data to test against and NOT just simple single files. We NEED a small, but real project to test this on. Test the go way, with real shit, integrations and table driven!
>
> -   This test project should have its own git that can be saved in the Hylla project repo so any dev of the OSS hylla project can use that, with real git stuff to make sure things are working right. Is that possible? how do we do that? discuss with the user!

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

### Current view

Hylla allows arbitrary queries; it does not force internal snapshot filters. The system is designed to keep graphs complete (mandatory preflight; automatic cleanup on structural failure; resume on enhancement). For deterministic results, most queries should filter by version (Git tag as used in go.mod) or by commit hash. Snapshot filtering is an internal time‑travel mechanism; use it only when you intentionally need a historical view of the graph.

```dql
{
  snap(func: eq(repo_ref, "github.com/evanmschultz/hylla@main")) @filter(type(repo.Metadata)) {
    cs as current_snapshot
  }
  q(func: eq(repo_ref, "github.com/evanmschultz/hylla@main"))
    @filter(type(code.Block)
      AND le(version_start, val(cs))
      AND (eq(version_end, 0) OR gt(version_end, val(cs)))) {
    uid
    id
    block_kind
    visibility
    summary
  }
}
```

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

### Time-travel at snapshot S

```dql
{
  q(func: eq(repo_ref, "github.com/evanmschultz/hylla@main"))
    @filter(type(code.Block)
      AND le(version_start, 1020003)
      AND (eq(version_end, 0) OR gt(version_end, 1020003))) {
    uid
    id
    summary
  }
}
```

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

### Dependency traversal

```dql
{
  start(func: eq(id, "github.com/evanmschultz/hylla/internal/ingest/Process"))
    @filter(type(code.Block)) {
    uid
    id
    code.depends_on @facets(relation, module_version) {
      uid
      id
      summary
    }
  }
}
```

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

### FindReferences (reverse traversal)

```dql
{
  # Find all blocks that depend on this one
  refs(func: eq(id, "github.com/evanmschultz/hylla/internal/repo/Repository.Create"))
    @filter(type(code.Block)) {
    uid
    id
    ~code.depends_on @facets(relation) {
      uid
      id
      file_path
      summary
    }
  }
}
```

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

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

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

## 11) Developer UX & Impact Analysis

### FindReferences API

The graph structure naturally supports reverse traversal to find all dependents:

```go
func FindReferences(blockID string) ([]Reference, error) {
    query := `{
        refs(func: eq(id, $id)) @filter(type(code.Block)) {
            uid
            id
            ~code.depends_on @facets(relation) {
                uid
                id
                file_path
                block_kind
                summary
            }
        }
    }`

    vars := map[string]string{"$id": blockID}
    result, err := storage.Query(ctx, query, vars)
    // Parse result into []Reference
    return references, nil
}
```

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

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

# Edge: method uses its receiver type
_:m <code.depends_on> _:typ (relation="uses_type") .

# Edge: method calls a local function (illustrative)
_:callee <dgraph.type> "code.Block" .
_:callee <node_domain> "code" .
_:callee <repo_ref> "github.com/evanmschultz/hylla@main" .
_:callee <id> "github.com/evanmschultz/hylla/internal/repo/validateInput" .
_:callee <block_kind> "func" .
_:callee <visibility> "private" .
_:callee <version_start> "1020004" .
_:m <code.depends_on> _:callee (relation="calls") .

# Init function (treated like any block; gated on its deps)
_:init <dgraph.type> "code.Block" .
_:init <node_domain> "code" .
_:init <repo_ref> "github.com/evanmschultz/hylla@main" .
_:init <id> "github.com/evanmschultz/hylla/internal/repo/init" .
_:init <block_kind> "init" .
_:init <visibility> "private" .
_:init <version_start> "1020004" .
# Example dependency of init
_:init <code.depends_on> _:typ (relation="uses_type") .

# Third-party dependency with module version facet
_:m <code.depends_on> <0x3party> (relation="calls", module_version="v1.2.3") .

# Contains (package -> blocks)
_:pkg <code.contains> _:typ .
_:pkg <code.contains> _:m .
_:pkg <code.contains> _:callee .
_:pkg <code.contains> _:init .
```

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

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

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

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

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

### 5) Queries

Receiver and method association:

```dql
{
  m(func: eq(id, "github.com/evanmschultz/hylla/internal/repo/Repository.Create")) @filter(type(code.Block)) {
    id
    receiver_type_id
    code.depends_on @facets(relation) {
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
    @filter(type(code.Block) AND le(version_start, val(cs)) AND (eq(version_end, 0) OR gt(version_end, val(cs)))) {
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

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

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

> [!IMPORTANT] QUESTIONS
>
> 1. Is this accurate? Discuss with user!

## 12) Acceptance (MVP)

Given a small Go repo with renames and interface calls, running `hylla update` builds a graph with:

-   Stable IDs across file renames; IDs change only when import paths change (no origin prefixes)
-   `code.depends_on` edges per referenced block with facets `relation` and `module_version` where determinable
-   Three dependency slices materialized on each block: `deps_project`, `deps_third_party`, `deps_stdlib`
-   SCCs and `level` assigned for blocks in the touched subgraph
-   Two-phase ingest (Structural → Enrichment), crash-safe via ingest ledger; idempotent via `input_digest`
-   Activation sets `repo.Metadata.current_snapshot` atomically and advances `last_processed_commit` to `target_commit`

## 13) USER ADDED NOTES FOR THE WHOLE PLAN

1.  We need a field in the metadata node that include information like the model used for enrichment, e.g.

        - ```json
          {
          	"enrichment_model": {
              "org": "OpenAI",
              "format": "Codex", // or api or whatever
              "model": "5.1"
            }
          ```

    > [!IMPORTANT] NOTE
    >
    > 1. Please discuss all of this in detail with the user and come up with a better way to do this than currently proposed.

2.  For enrichment we need to add multiple model, orgs or however we should work it. We need to be able to use `codex exec`, `claude -p` (codex and claude code headless modes), and openai and anthropic api calls for the MVP.
    -   We need to research if langchain-go has this ability to use those headless so it is easier and faster to make. Although, it wouldn't be hard to do ourselves. We will use langchaingo for the api calls though!
3.  We need to use bubbletea, or another charmbracelet library to make the cli nice and interactive, clean, and clear. Research online and suggest the best, simplest library from them for our purposes and then discuss with the user!
4.  We need prompts based on block type and so on. So, we need a prompt template library of sorts that would be embedded using go embeddings for fast retrieval and use during enrichment based on block type!
5.  We need to make sure we have a good a consistent way to get the summary back. Make sure the LLM sends response in JSON so we never have "summary": "Here is the summary the user asked for...". We want clean summaries so we need tool calling or whatever it is we will need to get structured responses! Research online if codex and claude code headless can give structured json responses!
6.  We need simple toml processing and configs for things like model and so on. Discuss this with the user!
7.  We should have a `is_test` bool field in the code blocks. That way we can more easily filter for them. Or with dgraph indexing, could we filter by if the id has `test` in it? How would this work in go, what should we do? Discuss with the user!
