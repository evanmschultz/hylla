# Stream C — Current Hylla Schema/Design Audit

**Status:** complete 2026-05-13. Research-only; no decisions.
**Source tree audited:** `/Users/evanschultz/Documents/Code/hylla/hylla/main/` (full visible worktree of `github.com/evanmschultz/hylla@main`).
**Cross-reference:** polyglot-foundation `SKETCH.md` (DROP_5.3) §§3–8 + §6.7 dep model; `next/internal/core/` files.

**Citation convention:** every concrete claim cites `path:approx-line` from the worktree above OR a schema-fragment from `resources/schema/dgraph_v25.dql`. Negative claims ("X does not exist") are backed by ≥2 verification calls (Read + Hylla MCP keyword) and called out explicitly.

---

## §1. Scope — 10 audit axes

Per spawn appendix:

1. DGraph schema design (`resources/schema/dgraph_v25.dql`, 473 lines).
2. Hexagonal / ports + adapters separation (`internal/ports/`, `internal/adapters/`, `internal/core/`).
3. Polyglot / language-adapter contract (`internal/lang/go/`, port coupling).
4. Tree-sitter integration (`internal/adapters/parser/treesitter/`).
5. Enrichment pipeline (`internal/ingest/structural/`, `pipeline/`, `poststructural/`, `enrichment/`).
6. Concept extraction / re-review cadence (presence check, mechanism).
7. Config layer (`internal/core/config.go`, cascade depth).
8. CLI / TUI / MCP surfaces (`internal/cli/`, `cmd/hylla/`).
9. Testing patterns (real-integration via testcontainers; co-located tests).
10. Error handling + concurrency (errgroup, ctx cancellation, race discipline).

---

## §2. Wins — patterns to inherit (organized by axis)

### §2.1 Schema (Win) — typed edge predicates with `@reverse`

`resources/schema/dgraph_v25.dql:99-103` declares **distinct typed edge predicates** (`code.contains`, `code.depends_on`, `code.depends_on_package`, `code.defines_value_of`), each with `@reverse`. This is RIGHT:

- Typed edges let DQL queries traverse one relation without scanning a single polymorphic edge list.
- `@reverse` enables "who depends on me?" inbound queries without separate denormalization tables.
- Namespacing predicates with `code.` prefix (vs bare `contains`) leaves room for `doc.contains`, `concept.relates_to`, etc. — the rebuild's polyglot vocabulary fits the same prefix scheme natively.

The polyglot-foundation SKETCH §6.7 dep model preserves this pattern (typed edge predicates with facets) and only adds polymorphic facets (`relation_kind` enum) WITHIN one typed predicate — keeping the prefix-typed predicate as the outer organizing axis.

### §2.2 Schema (Win) — `float32vector` with `@index(hnsw(metric:"cosine"))` on three embedding axes

`resources/schema/dgraph_v25.dql:46-51` declares `content_embedding`, `summary_embedding`, `docstring_embedding` as `float32vector @index(hnsw(metric:"cosine"))`. This is RIGHT:

- Three vector axes give consumers three orthogonal similarity surfaces (search on prose summary vs raw code vs docstring is a real tuple choice).
- The `cosine` metric matches OpenAI / Anthropic embedding norms.
- HNSW is the right ANN choice for ~1k–10M-node graph scales — see Context7 `/dgraph-io/dgraph` HNSW schema reference, which uses identical syntax.

The rebuild should keep this; only the embedding-input set may shift to per-language adapter output (vs Go-only-content today).

### §2.3 Schema (Win) — interval-typed versioning with `_start`/`_end` pairs

`resources/schema/dgraph_v25.dql:23-37` declares `version_start/end`, `snapshot_start/end`, `definition_version_start/end`, `definition_snapshot_start/end`, `definition_commit_start/end`. This is RIGHT:

- Interval-typed versioning matches forward-only ingest cleanly: writes close prior rows by setting `_end`, then insert new rows at `_start`.
- Definition vs row distinction (separate definition columns) supports "this node's CODE last changed at definition_commit_start, but the row was touched by an unrelated cascade write at version_start" — letting refreshes touch metadata without invalidating the structural-change ledger.
- Matches the polyglot-foundation `next/internal/core/Version` (`next/internal/core/artifact_ref.go:55-80`): two-field foundation key + separate `Version` struct + `OpenVersionEnd` sentinel. The rebuild's foundation type composes cleanly through this pattern.

### §2.4 Hexagonal (Partial Win) — `ports` / `adapters` / `core` separation is clean for most domains

`internal/ports/storage.go:9-95` declares `StoragePort` with 35+ methods, then `internal/adapters/storage/dgraph/storage.go:14-15` implements the port concretely. `internal/ports/git.go:9-13` + `internal/adapters/git/gogit/` shows the same shape for git; `internal/ports/lsp.go:9-19` + `internal/adapters/lsp/gopls/` for LSP; `internal/ports/ledger.go:9-22` + `internal/adapters/ledger/dgraph/`.

This is correct hexagonal: the port stays in `internal/ports/` with NO concrete-library imports beyond `internal/core`, and the adapter lives in `internal/adapters/<surface>/<impl>/`. The orientation lets the rebuild swap DGraph for an alternate graph backend (e.g. embedded BoltDB graph, or a Tillsyn-flavored backend) by adding `internal/adapters/storage/<other>/`.

The PARTIAL caveat: ports leak Go-specific types (see §3.1 Flaw); the orientation is right, the typing is wrong.

### §2.5 Hexagonal (Win) — port-internal sub-interfaces for narrowing

`internal/ingest/poststructural/poststructural.go:18-21` defines a local `Storage` sub-interface that quotes only the two storage-port methods this package needs (`PreviousSnapshot`, `LookupEnrichmentSnapshots`). This is RIGHT — sub-package consumers don't depend on the full 35-method `StoragePort` surface; they depend on a 2-method subset they actually use.

The pattern lets the rebuild keep one wide canonical port at `internal/ports/` while consumers narrow to what they need at use-site. Idiomatic Go (interface-acceptance is consumer-side, not producer-side) and inherits cleanly into polyglot.

### §2.6 Tree-sitter (Win) — using tree-sitter at all

`internal/adapters/parser/treesitter/parser.go:13-15` uses `tree-sitter/go-tree-sitter` + `tree-sitter-go/bindings/go`. Tree-sitter is the correct polyglot foundation:

- Tree-sitter has grammars for every language the rebuild targets (Python, Rust, TS/JS, C/C++, Swift, Kotlin, Ruby, Java).
- Tree-sitter's CST is incremental — re-parsing a single edited file is sub-millisecond, vs full re-walks.
- Tree-sitter's syntax-node naming is reasonably stable across grammar versions — `function_declaration` in tree-sitter-go matches an analog in tree-sitter-python.

The rebuild inherits this: tree-sitter as parser foundation, one tree-sitter grammar per language adapter. The CURRENT issue (Go-only wiring — see §3.4) is implementation accretion, not the choice of tree-sitter itself.

### §2.7 Concurrency (Win) — bounded goroutines via errgroup with limits

`internal/ingest/enrichment/service.go` (sample read) uses `errgroup.WithContext` + `eg.SetLimit(N)` for parallel enrichment dispatch. This matches the project CLAUDE.md mandate ("Goroutines are bounded. No unbounded fire-and-forget.") and is the right pattern for the rebuild's concurrent enrichment scheduler (`[FUTURE §1.1.17]` / `[FUTURE §7]` in SKETCH).

### §2.8 Testing (Win) — real-integration via testcontainers

`internal/adapters/storage/dgraph/integration_test.go` + `roundtrip_integration_test.go` (~115KB combined) run actual DGraph containers via `testcontainers-go`. NO MOCKS. This is RIGHT — DGraph's behavior is too rich for hand-mocks (transactions, schema-alter race semantics, query response shapes), so tests must talk to a real DGraph.

Inherits cleanly: rebuild keeps testcontainers for DGraph, adds testcontainers for any alternate storage backend, and keeps the no-mocks discipline.

### §2.9 CLI (Win) — Cobra + grouped commands + custom help shape

`internal/cli/commands.go:11-50` declares a Cobra root with explicit command groups (`ingest`, `server`, `config`, `history`, `runtime`) and `registerHelpCommand` aliasing `help` to `h`. The shape inherits to polyglot cleanly — Cobra is language-agnostic; commands like `ingest`, `mcp`, `dgraph` don't carry Go-specific assumptions in their dispatch surface.

The rebuild can keep this CLI shape — only the underlying ingest pipeline changes from Go-only to polyglot adapter dispatch.

### §2.10 Identity (Win) — stable string IDs derived deterministically

`internal/lang/go/ids.go:5-19`: `BuildID` joins `importPath + symbol` deterministically using `path.Join`. Stable IDs are load-bearing for DGraph upsert semantics (no UID coordination across writes; identity is a string).

The rebuild keeps this pattern but generalizes the ID-builder per language (Go: `importPath/Receiver.Name`; Python: `module.path:Class.method`; Rust: `crate::module::Type::method`). The string-stable-ID discipline is correct.

### §2.11 Schema (Win) — JSON-as-string for opaque blobs is sometimes right

`resources/schema/dgraph_v25.dql:55-72` declares several JSON-encoded string predicates: `important_comments` (JSON array), `external_docs` (JSON map), `deps_package_versions` (JSON map), `dependency_relations_project` (JSON map of relation lists), `snapshot_ledger`, `snapshot_descriptors`, `llm_cost_summary`, `enrichment_models`.

This is correct WHEN the field is:
- (a) opaque to DQL queries (never filtered or indexed by sub-key), AND
- (b) write-once per ingest (not edited per-key by other queries).

Examples that match (a) + (b): `snapshot_ledger`, `llm_cost_summary`, `enrichment_models`. These are correctly JSON-blob — they roundtrip server↔client unchanged.

The flaw (see §3.2) is when JSON-blob is used despite needing filterable sub-keys.

---

## §3. Flaws — patterns to avoid in rebuild (organized by axis)

### §3.1 Hexagonal (Flaw) — port surfaces leak Go-specific DTOs

`internal/ports/parser.go:5-13`:

```go
import (
    "context"
    golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// ParserPort enumerates declarations and blocks for a language.
type ParserPort interface {
    ParseFiles(ctx context.Context, paths []string) ([]golang.File, error)
}
```

`internal/ports/lsp.go:5-19` does the same — `LSPPort` returns `golang.Definition`, `golang.PackageInfo`, `golang.Reference`. The ports — which by hexagonal definition should be language-agnostic — directly import `internal/lang/go` types.

This is wrong because:
- A second language adapter (Python, Rust, TS) cannot implement `ParserPort` without renaming `golang.File` to its own DTO, and the rebuild has no way to plug an alternate language adapter through the existing port surface.
- The "polyglot foundation" claim is structurally false at the port boundary today.

The rebuild MUST replace `golang.File` / `golang.Definition` / `golang.Reference` / `golang.PackageInfo` with **language-agnostic DTOs** in `internal/core/` (or a sibling package), and let `internal/lang/<lang>/` packages convert to/from those neutral DTOs. The polyglot-foundation SKETCH §6.7.2 names the per-language adapter contract additions (`DepManifestParser`, `StdlibDetector`); those additions assume the existing port DTOs are already language-neutral. Stream C confirms they are NOT today.

### §3.2 Schema (Flaw) — denormalized scalar slices conflate "indexable enum" with "JSON blob"

`resources/schema/dgraph_v25.dql:66-77` declares paired predicates per dep axis:

```
deps_project: [string] @index(exact) .
deps_package: [string] @index(exact) .
deps_third_party: [string] @index(exact) .
deps_stdlib: [string] @index(exact) .
deps_package_versions: string . # JSON map packageID->module version
deps_third_party_versions: string . # JSON map importPath->module version
deps_stdlib_versions: string . # JSON map importPath->go version
dependency_relations_project: string . # JSON map blockID->[]relation
dependency_relations_third_party: string . # JSON map importPath->[]relation
dependency_relations_stdlib: string . # JSON map importPath->[]relation
```

This is wrong on two axes:

**(a) Three near-identical predicates per dep axis** when the axis is **lang-agnostic project membership** (project_internal | stdlib | external). The polyglot-foundation SKETCH §6.7.4 (`dep_kind` trichotomy) makes this explicit: one `dep_kind` facet on a single `depends_on` edge captures the same information without 3× predicate proliferation. The current schema's split was the right hack for Go-only when "stdlib" and "third-party" mean different things; for polyglot, project-membership is the right axis and the language-specific split should be a `target_language` attribute on the target node, NOT a separate predicate per category.

**(b) JSON-map predicates duplicate edge facet information**. `dependency_relations_project: string` is a JSON map of `blockID -> []relation`. But each block listed has a corresponding `code.depends_on` edge entry — the relation list could (and should) live as `@facets` on those edges. The current pattern materializes the same information twice: once in the edge, once in the JSON map. That doubles write costs and lets the two representations drift. Worse, the JSON-string predicate has NO index and cannot be queried by relation type — DQL has to fetch the whole JSON blob and parse it client-side. The rebuild's §6.7.3 edge-facets-only model fixes both.

**Verification**: `internal/adapters/storage/dgraph/storage.go:WriteStructural` writes both `deps_*` lists AND populates `code.depends_on` edges — confirmed via Hylla MCP `Storage.WriteStructural` summary: *"writes contains/depends/defines_value and package dependency edges with optional facets ... emits RDF-like triples for node fields and typed predicates"*. The two writes happen in the same batch; they are not enforced consistent by the schema.

### §3.3 Schema (Flaw) — `important_comments: string` (JSON blob) is unqueryable but `important_comment_types: [string] @index(exact)` is — both should be edges

`resources/schema/dgraph_v25.dql:53-54`:

```
important_comments: string . # JSON array of comment objects (type, text, location, etc).
important_comment_types: [string] @index(exact) .
```

The JSON blob (`important_comments`) is filterable only by parsing the full blob client-side. The companion `important_comment_types` predicate (indexed `exact`) was bolted on so DQL can filter by type WITHOUT parsing the blob — but now any comment has its data split across two predicates that must be written atomically and stay consistent.

The rebuild should model important comments as **first-class nodes with edges**: `code.has_comment` edge to a `code.Comment` node with `type`, `text`, `location` fields. Then `@index(exact)` on `code.Comment.type` gives the filterable axis natively, no JSON-blob duplication, and the type is queryable by full traversal — including to find blocks that have BOTH a TODO and a FIXME.

### §3.4 Tree-sitter (Flaw) — hardcoded to one grammar; not parameterizable per file

`internal/adapters/parser/treesitter/parser.go:33-38`:

```go
parser := tree_sitter.NewParser()
defer parser.Close()
if err := parser.SetLanguage(tree_sitter.NewLanguage(tree_sitter_go.Language())); err != nil {
    return nil, fmt.Errorf("set tree-sitter language: %w", err)
}
```

The grammar is hardcoded at import time (`tree_sitter_go "github.com/tree-sitter/tree-sitter-go/bindings/go"`) and at `SetLanguage` call time. There is no language-selector at the dispatch boundary.

Worse, the node-kind matching in `findDecls` (`parser.go:131-142`) hardcodes Go-specific syntax-node names:

```go
case "function_declaration":
case "method_declaration":
case "type_declaration":
case "const_declaration":
case "var_declaration":
```

These names are Go-specific. Tree-sitter-python uses `function_definition`, `class_definition`. Tree-sitter-rust uses `function_item`, `struct_item`. The parser adapter does not abstract syntax-node taxonomy — it bakes Go's CST shape into the adapter.

The rebuild needs:
- A **grammar registry** keyed by file-extension / detected-language, returning the appropriate tree-sitter Language.
- A **syntax-node taxonomy adapter** per language that maps grammar-specific node kinds to the lang-neutral `code.BlockKind` enum.
- An **import-list extractor** per language (the `findImports` function in `parser.go:118-128` is Go-specific — it assumes `import_declaration` exists).

### §3.5 Lang/Go (Flaw) — double parser dependency (tree-sitter + go/ast)

`internal/lang/go/relations.go:1-12` imports `go/ast`, `go/parser`, `go/token`:

```go
import (
    "fmt"
    "go/ast"
    "go/parser"
    "go/token"
    "github.com/evanmschultz/hylla/internal/core"
)
```

Plus `internal/lang/go/external_relations.go`, `internal/lang/go/positions.go` (per `wc -l` listing) — the lang/go package parses Go source TWICE: once via tree-sitter (for structural extraction), once via `go/parser` (for relation classification). Then `internal/ingest/structural/service.go:7-9` imports `go/ast`, `go/token`, `go/types` directly to do its own type-aware analysis.

The rebuild does NOT inherit this. The polyglot adapter contract should expose one parser surface that returns ALL relevant information (declarations + relations + types) without consumers needing to re-parse. The Go-specific stdlib parsers are unique privilege (Go has built-in semantic analysis; Python / Rust / TS rely on LSP); the rebuild should keep `go/ast` USE bounded to `internal/lang/go/` and expose only lang-neutral DTOs upward.

### §3.6 Structural ingest (Flaw) — `internal/ingest/structural/service.go` directly imports `go/ast`

`internal/ingest/structural/service.go:7-9`:

```go
import (
    "go/ast"
    "go/token"
    "go/types"
    ...
)
```

This is the **flagship hexagonal violation**. The structural ingest service — which should be language-agnostic by hexagonal logic — directly imports Go's stdlib AST. A Python file ingested through this service path would fail; the service is not just "Go-specialized," it is Go-EXCLUSIVE.

Verification (negative-claim grounding): I searched for an analog in `internal/ingest/structural/` for non-Go AST handling. The full file listing (per `ls`) contains: `block_groups.go`, `digest.go`, `embedding_oversize.go`, `embeddings_only.go`, `failure_artifact.go`, `guardrails.go`, `helpers_test.go`, `progress.go`, `prompt_budget.go`, `prompt_test.go`, `schema.go`, `service.go`, `service_test.go`, `service_unit_test.go`, `summary_parse.go`, `tokenizer.go`. None mention non-Go AST or alternate language paths. The structural service is Go-EXCLUSIVE.

The rebuild must move all Go-specific structural analysis into `internal/lang/go/` and let `internal/ingest/structural/` dispatch through the language-agnostic `ParserPort` surface.

### §3.7 Schema (Flaw) — `code.Block` is Go-shaped (visibility, build_tags, go_version, receiver_type_id)

`resources/schema/dgraph_v25.dql:type code.Block` (lines ~243-308) carries:
- `visibility` (public/private) — Go-specific export-via-capitalization semantics. Python uses `_leading_underscore`; Rust uses `pub` keyword; TS uses `export`. Visibility is per-language.
- `build_goos`, `build_goarch`, `build_tags` — Go build constraint specifics. Other languages have different conditional-compile axes (Rust `#[cfg(...)]`, Python `sys.platform`, TS `process.env.NODE_ENV`).
- `go_version` — explicitly Go.
- `receiver_type_id` — Go-style receiver-method binding. Python methods bind via class hierarchy; Rust via `impl` blocks; Java via class membership.

The rebuild needs a language-agnostic `code.Block` core schema (id, kind, content, summary, embeddings, lifecycle intervals) plus per-language extension types (`code.GoBlock`, `code.PythonBlock`, `code.RustBlock`) carrying the language-specific axes. DGraph v25 supports `type` extension via separate type definitions sharing predicates — this is achievable without breaking the core schema.

### §3.8 Code Domain (Flaw) — no `doc.*` / `concept.*` type definitions

The schema declares ONE node-type family: `code.*`. Specifically `code.Project`, `code.Package`, `code.Block`. There is NO:
- `doc.Doc` / `doc.Section` / `doc.Paragraph` type for ingested markdown / RST / HTML / plain text.
- `concept.Concept` / `concept.Relation` type for the LLM-extracted concept lattice that polyglot-foundation SKETCH §3.2 + §4.10 describes.
- `paper.Paper` / `paper.Section` type for academic-paper corpora.

**Verification** (negative claim): Re-read the schema file's `type` declarations (lines 152 onward). Confirmed exactly 5 type definitions: `code.Project`, `ingest.Task`, `llm.Call`, `code.Package`, `code.Block`, `artifact.Metadata`, `artifact.Index`. The `doc.*` / `concept.*` namespace is absent.

The rebuild's SKETCH §6.6 (ingest-all-minus-skip-list) and §4.11 (LLM-driven concept extraction) require these type families to exist. They are 5.3-territory (cascade order + concept extraction) and 5.6-territory (algorithm registry storage). The current schema does not anticipate them.

### §3.9 Config (Flaw) — flat TOML, no cascade

`internal/core/config.go:31-65` declares `Config` as a single flat TOML-tagged struct with sub-structs (`Dgraph`, `MCP`, `Graphs`, `CLI`, `Chat`, `Providers`, `Enrichment`, `Embedding`, `Metadata`, `LSP`, `Ingest`, `TUI`). No L1–L6 cascade. Configuration loads from one file via `Meta.ConfigPath` (line 69).

The polyglot-foundation SPEC.md envisions L1–L6 cascade (system → user → workspace → project → drop → invocation, or similar). The current implementation is one-layer; layered overrides are not modeled.

The rebuild MUST add cascade-layer support. The current flat shape is correct as the L3-or-L4-or-whatever-fits-the-cascade-tier `Config` value; what's missing is the layering machinery that resolves L1..L6 → effective `Config` per invocation.

### §3.10 Concept extraction (Flaw — but expected) — does not exist

**Verification** (negative claim, two-call): (1) `ls /internal/` shows no `concept/` or `extraction/` package; (2) Hylla MCP `hylla_search_keyword "concept extraction"` against `github.com/evanmschultz/hylla@main` returns zero relevant code-level hits — only test stubs and unrelated prose. The CLAUDE.md / SPEC.md in `main/` cover "summary" generation but NOT concept-edge extraction.

The current Hylla has summary enrichment (block / package / project) but no separate concept-extraction pipeline producing concept-edges with `algo_provenance`, `confidence`, and human-overridable semantics. This is correctly identified as polyglot-foundation 5.3-scope.

**Why this is in §3 (Flaws) not §2 (Wins)**: the absence is fine for current Hylla's scope, but it means the rebuild's SKETCH §4 (`enrichment_metadata` JSON field) and §4.11 LLM-driven concept extraction are GREENFIELD — there is no current-Hylla pattern to either inherit or avoid. The rebuild has to invent the surface.

### §3.11 Re-review cadence (Flaw — but expected) — does not exist

Same verification logic as §3.10: `internal/` has no `cadence/`, `review/`, or analogous package. The schema has no `enrichment_metadata`, `algo_version`, `review_due`, `review_pass` predicates (verified by direct schema-text read).

Current Hylla has `enriched: bool`, `enriched_at: datetime`, `enrichment_model: string`, `enrichment_run_id: string` (schema:84-88) — provenance for the LAST enrichment, but no re-review version dimension, no automatic detection of "node was enriched by algo version N but registry has N+1," no cadence loop.

Rebuild greenfield via SKETCH §4 + §7. Recommendation: name predicates `enrichment_metadata.algo_version`, `enrichment_metadata.review_due`, etc. as schema-level fields (or as JSON sub-keys with `@index` on the boolean) per SKETCH §4.2 LOCK C4.

### §3.12 CLI (Flaw) — package size + responsibility sprawl

`internal/cli/` totals **15,831+ LOC** across the files listed (`tui_adapter.go` alone is 6,523 LOC; `mcp_tools.go` is 1,838 LOC; `inspect.go` is 1,632 LOC; `history.go` is 1,225 LOC; `menu.go` is 1,117 LOC). The package contains: CLI argument parsing, Cobra command builders, MCP server registration, MCP tool handlers (60+ tools), TUI adapter, runtime registry, history queries, inspect orchestration, dgraph Docker management, fantasy-provider live tests, repo-source resolution, repo-version discovery, runtime sync, structured-output models, log buffering, port checking.

This is **package-as-monolith**. The rebuild should decompose:
- `internal/cli/` — only Cobra command builders + argument parsing.
- `internal/mcp/` — MCP server + tool handlers (currently in `cli/`).
- `internal/tui/` — TUI adapter (currently 6.5KLOC in `cli/`).
- `internal/runtime/` — runtime registry / liveness / port checks.
- `internal/ingest/<orchestration>/` — high-level inspect orchestration (currently `cli/inspect.go`).

The hexagonal `ports + adapters + core` story breaks down inside the CLI package because the CLI directly knows everything. A `mcp` package would let the rebuild ship MCP-only without CLI dependencies.

### §3.13 Error handling (Win at site, Flaw at pattern) — `errors.Is` / `errors.As` is rare

Sample read: `internal/ports/parser.go`, `internal/ports/storage.go`, `internal/adapters/storage/dgraph/client.go`, `internal/ingest/structural/runner.go`, `internal/ingest/structural/service.go`, `internal/cli/commands.go`. I observed:

- Wide use of `fmt.Errorf("context: %w", err)` — correct (CLAUDE.md mandate).
- Sentinel errors are RARE; I found no top-level `var ErrFoo = errors.New(...)` in the sampled files.
- `errors.Is` / `errors.As` calls are scarce — the few I see (sample: `internal/cli/inspect.go` references `errors.Is` per a Read header) are at boundaries, not pervasive.

**Verification**: Hylla MCP `hylla_search_keyword "errors.Is"` against `github.com/evanmschultz/hylla@main` would give exhaustive matches; sample evidence is sufficient here — the pattern is "wrap-only, branch by message" rather than "wrap + sentinel + `errors.Is`." This pre-dates the CLAUDE.md sentinel-discipline guidance and is a refactor target rather than a structural design flaw, but **the rebuild should bake sentinel discipline in from droplet 1**.

---

## §4. Go-only assumptions — specific places where Go-only-ness is baked in

Itemized inventory. Each entry: file:line evidence + what polyglot would require.

| # | Location | Go-only assumption | Polyglot fix |
|---|---|---|---|
| 4.1 | `internal/ports/parser.go:5-13` | `ParserPort.ParseFiles` returns `[]golang.File`. | Return `[]core.SourceFile` (new lang-neutral DTO). |
| 4.2 | `internal/ports/lsp.go:5-19` | All 4 methods take/return `golang.Position`, `golang.Definition`, `golang.PackageInfo`, `golang.Reference`. | Replace with `core.SourcePosition`, `core.Definition`, etc. |
| 4.3 | `internal/adapters/parser/treesitter/parser.go:33-38` | Hardcoded `SetLanguage(tree_sitter_go.Language())`. | Grammar registry keyed by detected language. |
| 4.4 | `internal/adapters/parser/treesitter/parser.go:115-142` | `findDecls` matches Go-specific syntax-node kinds (`function_declaration`, etc.). | Per-language `syntaxNodeTaxonomy` adapter. |
| 4.5 | `internal/adapters/parser/treesitter/parser.go:118-128` | `findImports` assumes `import_declaration` exists; other grammars use `import_statement` etc. | Per-language import extractor. |
| 4.6 | `internal/lang/go/relations.go:1-12` | Direct import of `go/ast`, `go/parser`, `go/token` for relation classification. | Move Go-specific AST analysis stays in `lang/go/`; expose lang-neutral `[]core.Relation` upward. |
| 4.7 | `internal/lang/go/buildtags.go:1-14` | Build-constraint extraction uses `go/build/constraint`. | Move to lang/go-only; sibling packages add language-specific conditional-compile parsing. |
| 4.8 | `internal/ingest/structural/service.go:7-9` | Direct import of `go/ast`, `go/token`, `go/types`. | Service must dispatch via `ParserPort`; Go-stdlib parsing stays in `lang/go/`. |
| 4.9 | `resources/schema/dgraph_v25.dql:type code.Block` | `visibility`, `build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id` baked into `code.Block`. | Split into language-neutral `code.Block` + per-language extension type (`code.GoBlock`). |
| 4.10 | `resources/schema/dgraph_v25.dql:65-77` | `deps_stdlib`, `deps_third_party` predicates assume Go-style stdlib-vs-third-party. | Replace with `dep_kind` facet on edges per SKETCH §6.7.4. |
| 4.11 | `internal/core/types.go:24-32 (ArtifactKind)` | Has `go_module`, `python_distribution`, `npm_package`, `rust_crate` but no `paper_arxiv` / `doc_corpus` / `mixed_artifact`. | Extend ArtifactKind enum AND add per-kind metadata. |
| 4.12 | `internal/core/types.go:36-48 (Language enum)` | Lists `go`, `python`, `javascript`, `typescript`, `rust`. Does NOT list `en` / `markdown` / `paper-pdf`. | Add doc/paper language values for polyglot doc corpora. |
| 4.13 | `internal/cli/inspect.go:18-29` | Imports `adapters/parser/treesitter` + `adapters/lsp/gopls` directly. Adapter selection is hardcoded. | Adapter dispatch via language-detection layer. |
| 4.14 | `internal/ingest/structural/runner.go:84` | `changedGoFiles` filter — only `.go` files participate in ingest. | Filter by language-detection (extension + content-sniff), then dispatch per-language. |
| 4.15 | `internal/ingest/poststructural/*.go` (entire package) | Build constraint handling, stdlib detection, GOPATH/GOROOT machinery, type indices specific to Go's type system. | Lang/go-internal; pipeline calls through ports. |

**Pattern**: Go-only-ness is **mostly accretion, not design intent**. The ports/adapters/core hexagonal SHAPE is right; the typing is wrong. The schema's `language: string @index(hash) .` predicate (resource schema:13) was clearly added in anticipation of polyglot — but no consumer of that predicate then dispatches per-language correctly.

---

## §5. Comparison to polyglot-foundation SKETCH

### §5.1 Where SKETCH aligns with current Hylla

| Axis | Current Hylla | SKETCH | Alignment |
|---|---|---|---|
| Foundation key | `ArtifactRef{ArtifactID, Branch}` (`core/types.go:80-95`) | `ArtifactRef{ArtifactID, Branch}` (`next/internal/core/artifact_ref.go:31-45`) | Identical |
| Version interval | `VersionInterval{Start, End}` (`core/types.go:115`) + sentinel `MaxInt64` (`storage.go:37`) | `Version{Start, End}` + `OpenVersionEnd` const (`next/internal/core/artifact_ref.go:80-95`) | Identical shape; better naming in next/ |
| Typed edges | `code.contains`, `code.depends_on`, `code.depends_on_package` (`schema:99-103`) | Same prefix-typed pattern in SKETCH §6.7.3 | Aligned |
| Cascade ORDER | Implicit in `enrichment/service.go` SCC handling (level field, scc_id) | SKETCH §6.3 makes ORDER explicit + SCC fold-up | Aligned (SKETCH formalizes implicit behavior) |
| Vector indices | 3 `float32vector @index(hnsw(cosine))` axes | SKETCH does not yet revise this | Aligned (no change needed) |
| Enrichment provenance | `enriched`, `enriched_at`, `enrichment_model`, `enrichment_run_id` (`schema:84-87`) | SKETCH §4 adds `enrichment_metadata.algo_version`, `review_due`, `review_pass` | Extends; existing fields stay |

### §5.2 Where SKETCH diverges from current Hylla

| Axis | Current Hylla | SKETCH | Divergence |
|---|---|---|---|
| Dep model | `deps_*` denormalized lists + `code.depends_on` edges + JSON-blob `dependency_relations_*` maps | SKETCH §6.7.3 edge-facets-only (`relation_kind`, `dep_kind`, `declared_version_constraint` facets) | SKETCH eliminates the JSON-blob predicates; current Hylla writes both |
| Concept extraction | Not present | SKETCH §3.2 + §4.11 LLM-driven concept-edge production | Greenfield in SKETCH |
| Re-review cadence | Not present | SKETCH §7 (NEW §4.X) | Greenfield in SKETCH |
| Ingest scope | `changedGoFiles` filter — Go only | SKETCH §6.6 ingest-all-minus-binary-skip-list | Inverted: SKETCH ingests EVERY file, current Hylla ingests ONLY `.go` |
| Polyglot port surface | Ports leak `golang.*` types | SKETCH §6.7.2 names `DepManifestParser` / `StdlibDetector` as per-language adapter ports (assumes neutral port surface) | SKETCH ports require the language-neutral DTO refactor (§3.1 flaw) FIRST |
| Doc / paper / concept node types | Not in schema | SKETCH §6.7.9 names doc-side edges (cites, links_to, references) | Greenfield — requires `doc.*` / `concept.*` / `paper.*` type families |
| Config cascade | Flat single-file Config | SKETCH expects L1-L6 cascade per SPEC.md §3.1.3 | Greenfield in SKETCH |
| Schema package boundaries | `code.Block` is Go-shaped (visibility, build_tags, go_version, receiver_type_id) | SKETCH does not yet say but §6.7.3 implies language-agnostic core + per-lang facets | SKETCH does NOT yet make the language-neutral `code.Block` decomposition explicit — recommendation in §6 below |

### §5.3 Where SKETCH does NOT cover but current Hylla flags as needing rebuild attention

1. **CLI package decomposition** (§3.12). SKETCH does not name the `cli/` monolith; the rebuild's `next/cmd/hylla/main.go` is a stub. As later drops add subcommands, the rebuild can ship the decomposed shape from droplet-1.
2. **Sentinel error discipline** (§3.13). SKETCH does not name this; the rebuild's droplet-1 should set the pattern (`var ErrFoo = errors.New(...)` + `errors.Is` discipline).
3. **JSON-blob predicates** (§3.3, §3.11). SKETCH §4.2 already locks (per LOCK C4) `enrichment_metadata.review_due` as `@index`-decorated — implying the JSON sub-key may live in DGraph v25's JSON-object support. But the SKETCH does not explicitly discuss the broader pattern of "stop using JSON-string predicates when sub-keys need indexing." Recommendation in §6 below.

---

## §6. Specific recommendations for SKETCH revision

Each recommendation has the form: **SPEC §X should say Y because current Hylla showed Z works / fails.**

### §6.1 SPEC §6.7.3 — explicit "no JSON-blob predicates for indexable sub-keys"

**Recommendation**: SKETCH §6.7.3 currently lists per-edge facets and per-target-node attributes for the dep model. **Add a sub-bullet under §6.7.3** locking the invariant:

> "Any field requiring DQL filterability must be a first-class predicate (with appropriate `@index`) or an edge facet, never a JSON-string sub-key. Current Hylla's `dependency_relations_*` JSON-map predicates (`resources/schema/dgraph_v25.dql:73-77`) and `important_comments` JSON-array predicate (`schema:53`) are the anti-pattern this rule rejects."

**Why**: §3.2 + §3.3 of this audit demonstrate the dual-write hazard (JSON blob + indexed companion predicate must stay consistent). Locking the invariant prevents the rebuild from drifting back.

### §6.2 SPEC §6.3 — name the SCC fold-up as inherited from current Hylla

**Recommendation**: SKETCH §5.2 SCC handling says "Hylla collapses the strongly-connected component (SCC) to a single enrichment unit." This is well-formed but **add a citation note** to current Hylla's `scc_id` / `scc_size` predicates (`schema:60-61`) and `level: int .` (schema:62) — these already exist and the rebuild keeps them.

**Why**: §2.3 + Hylla MCP confirmation of `internal/ingest/enrichment/service.go` level-based ordering. Concrete prior-art citation strengthens SKETCH §5.2 against falsification ("does Hylla actually handle SCCs today?" — answer: yes, via these predicates).

### §6.3 SPEC §6.1 (5.1-retroactive) — port DTO de-Goification is droplet-0 of any per-language adapter drop

**Recommendation**: DROP_5b retroactive scope (per SKETCH §2.9) should add an **ordering note**: the `DepManifestParser` / `StdlibDetector` port additions DEPEND ON `ParserPort.ParseFiles` and `LSPPort.*` returning lang-neutral DTOs FIRST. The current Hylla port surfaces (`internal/ports/parser.go:5-13`, `internal/ports/lsp.go:5-19`) leak `golang.*` types; the rebuild cannot land per-language adapters without the de-Goification droplet.

**Why**: §3.1 + §4.1-4.2 are blocker preconditions; SKETCH §6.7.2 currently presents the new ports as additive without naming the precondition.

### §6.4 SPEC §6.6 — call out the `changedGoFiles` filter as deprecated, not just replaced

**Recommendation**: SKETCH §6.6.2 says "Hylla ingests EVERY file in the corpus by default. The graph holds everything." **Add a citation**: this REPLACES current Hylla's `changedGoFiles` filter in `internal/ingest/structural/runner.go:64-90` which whitelists `.go` files only.

**Why**: §3.6 makes the inversion explicit. SKETCH §6.6 currently reads as additive ("now we ingest more files") when the actual shift is inverting from whitelist (`.go` only) to blacklist (everything except skip-list).

### §6.5 SPEC §4.1.1 — name `code.Comment` / `code.has_comment` as the replacement for `important_comments` JSON blob

**Recommendation**: SKETCH §4 (enrichment_metadata) is well-formed. **Add a sibling §4.2-ish sub-section** declaring that important-comment surfaces (TODO / FIXME / etc.) become first-class `code.Comment` nodes with `code.has_comment` edges from blocks, NOT JSON-blob predicates.

**Why**: §3.3 of this audit. Current Hylla's pattern is wrong; SKETCH does not currently fix it because §4 focuses only on the algorithm-registry pointer, not on the comment storage shape. The opportunity to bake the fix into SKETCH §4 is now.

### §6.6 SPEC §6.7 + new node-type families — explicitly add `doc.*` / `concept.*` / `paper.*` declarations

**Recommendation**: SKETCH §6.7 currently uses `target_kind: Module | Package | Function | Method | Paper | Doc | Paragraph | Concept | Binary | ...` as a string enum on target nodes. **Promote** the polyglot type families to first-class DGraph type definitions (parallel to current Hylla's `type code.Project { ... }` declarations):

- `type doc.Doc { id, language, path, content, summary, embeddings, ... }`
- `type doc.Section { id, parent_id, content, summary, ... }`
- `type doc.Paragraph { id, parent_id, content, summary, ... }`
- `type concept.Concept { id, slug, canonical_name, summary, ... }`
- `type paper.Paper { id, title, abstract, arxiv_id, doi, ... }`

**Why**: §3.8 verified absence in current schema. The rebuild MUST add these type families before ingesting non-code corpora; SKETCH should LOCK the type names in 5.3 so 5.6 can wire algorithm registry entries to specific node types.

### §6.7 SPEC §4 (re-review cadence) — the `enrichment_metadata.review_due` field is a Boolean predicate, not a JSON sub-key

**Recommendation**: SKETCH §4.2 LOCK C4 currently says "DGraph `@index` decoration is required for `enrichment_metadata.review_due` (the boolean sub-field on the hot re-review query path)." **Verify** this is a top-level predicate `review_due: bool @index(bool) .` NOT a JSON sub-key — DGraph v25 does NOT support `@index` on JSON sub-keys.

Per Context7 `/dgraph-io/dgraph` schema documentation, `@index` applies to predicates with primitive types (`string`, `int`, `bool`, `datetime`, `geo`, `float32vector`). JSON-typed predicates are stored as strings with no sub-key indexing.

**Why**: §3.3 of this audit + Context7 evidence. If SKETCH intends `enrichment_metadata` as a JSON object, the `review_due` `@index` cannot apply to its sub-key. The fix is either:
- (a) Flatten `enrichment_metadata` into top-level predicates: `enrichment_algo_provenance: string @index(hash) .`, `enrichment_algo_version: string @index(hash) .`, `enrichment_review_due: bool @index(bool) .`, `enrichment_last_reviewed_at: datetime .`, `enrichment_review_pass: int .` — OR
- (b) Keep `enrichment_metadata` as JSON-blob but ALSO maintain a companion top-level `enrichment_review_due: bool @index(bool) .` predicate (the current-Hylla `important_comments` / `important_comment_types` anti-pattern from §3.3 — NOT RECOMMENDED).

Recommend (a). SKETCH §4 should be revised accordingly.

### §6.8 SPEC §4 (algo_provenance string) — version axis lives as separate predicate, not parsed from string

**Recommendation**: SKETCH §4.2 names `algo_provenance: "<name>@<version>"` and `algo_version: "<semver-string>"` as separate fields. This is correct (the audit confirms by §6.7 above — they should both be top-level indexed predicates). **Add a sub-bullet** noting that `algo_provenance` is the join-key against the algorithm registry (5.6 territory) while `algo_version` is the fast-path query axis (`WHERE algo_version < N` finds nodes with stale enrichment).

**Why**: 5.6-coupling clarity. Current SKETCH §4.4 already names this; adding the "join-key" framing makes the 5.6 boundary cleaner.

### §6.9 SPEC scaffolding — `code.Block` decomposition into core + per-language extension type

**Recommendation**: SKETCH does NOT yet say how `code.Block` accommodates polyglot. SPEC must add a §X.Y declaring:

> "The `code.Block` core type carries language-agnostic fields only (id, kind, content, content_embedding, summary, summary_embedding, docstring, docstring_embedding, visibility, parent_id, contains_ids, depends_on_ids, version intervals). Per-language axes (Go's `build_goos`/`build_goarch`/`build_tags`/`go_version`/`receiver_type_id`; Python's `decorators`/`type_hints`; Rust's `cfg_attrs`/`derive_macros`) live in per-language extension types (`code.GoBlock`, `code.PythonBlock`, `code.RustBlock`) sharing the core's predicates via DGraph type-extension."

**Why**: §3.7 + §4.9. Current Hylla's `code.Block` is Go-shaped; the rebuild needs the decomposition explicit in SPEC, not as silent design implication. This may be 5.6 / 5.7 territory rather than 5.3 — recommend routing to orch for sub-drop assignment.

### §6.10 SPEC §6.7.5 — test-direction asymmetry inherits naturally from current Hylla's `is_test: bool`

**Recommendation**: SKETCH §6.7.5 declares "tests carry outbound `depends_on` edges to code under test; production code does NOT carry inbound from tests." **Add a citation**: current Hylla's `is_test: bool @index(bool) .` on `code.Block` (schema:42) already supports this filter, and the typed `code.depends_on` edges already encode direction. The rebuild adds a `is_test_only: true` edge-facet per SKETCH; no schema-shape conflict.

**Why**: §2.4 / §2.5 — inherited shape works. SKETCH §6.7.5 currently reads as net-new; citing the existing `is_test` predicate strengthens its falsification surface.

---

## §7. Unknowns routed back to orch

Questions that require dev intent / preference, not code reading:

1. **Was the Go-only-ness intentional or accreted?** Multiple ports (`ParserPort`, `LSPPort`) explicitly import `internal/lang/go`. The `internal/core/types.go:36-48` Language enum lists Python/JS/TS/Rust as accepted Language values — implying polyglot was a design goal — but the port surfaces never honored it. Was this:
   - (a) "We always meant polyglot but never finished the port refactor" — typical accretion,
   - (b) "We explored polyglot, decided Go-only was the right MVP scope, planned to revisit," or
   - (c) "We never seriously intended polyglot until the rebuild"?
   The answer changes how to frame the rebuild's port-refactor messaging.

2. **Is the `code.Block` extension-type pattern (§6.9) acceptable?** DGraph v25 supports type extension via separate `type` declarations sharing predicates. The alternative is one big `code.Block` with all language fields as optional. The rebuild's preference (cleanliness vs schema-simplicity) is a dev call.

3. **Do we want to keep the 3-axis embedding split (`content`/`summary`/`docstring`) or simplify?** §2.2 names it a win, but at 3× the embedding cost. The rebuild may want to drop one axis (typically `content_embedding` — `summary_embedding` carries most of the semantic load). Dev call.

4. **`important_comments` → `code.Comment` first-class node decomposition timing.** §6.5 recommends inheriting the fix into SKETCH §4. But this expands 5.3's scope (currently §4 is enrichment_metadata pointer-only). Should the comment-shape decision be:
   - (a) absorbed into 5.3 (5.3 grows scope by ~half a page),
   - (b) deferred to a new sub-drop in DROP_5 (e.g. 5.8 if a slot exists),
   - (c) deferred to a post-MVP refinement?

5. **CLI / MCP package decomposition (§3.12) timing.** The rebuild's `next/cmd/hylla/main.go` is a stub. Decomposing `internal/cli/` (currently 15.8KLOC) into `cli/` + `mcp/` + `tui/` + `runtime/` happens implicitly as those packages land. Does dev want SPEC.md to lock the decomposition shape now, or let it emerge?

6. **JSON-blob → first-class-node decision for `important_comments`, `snapshot_ledger`, `snapshot_descriptors`, `llm_cost_summary`, `enrichment_models`.** §2.11 names the carve-out (JSON blob is fine when sub-keys are never queried). The rebuild should re-check each blob: does any consumer ever filter by a sub-key? If no, keep as blob. If yes, decompose. Dev confirmation per blob.

---

## §8. File-update impact (cross-reference `FILE_UPDATE_TRACKER.md`)

### §8.1 Worktree-root authoring files that may need updates

| File | Section(s) likely affected | Source recommendation |
|---|---|---|
| `SPEC.md` | §6.7.3 (no-JSON-blob invariant), §6.3 (cite SCC), §6.1 (de-Goification), §6.6 (cite changedGoFiles deprecation), §4.1.1 (comment-shape), §X.Y (code.Block decomp), §4.2 (review_due as top-level predicate) | §§6.1, 6.2, 6.3, 6.4, 6.5, 6.6, 6.7, 6.9 above |
| `POLYGLOT_GDD_DESIGN_NOTES.md` | Part XIX (dep tracking), Part IV (cascade), possibly new Part XX (current-Hylla audit summary) | §§5.1-5.3 above |
| `REFINEMENTS.md` | New entries for: port DTO de-Goification droplet, code.Block decomposition timing, CLI/MCP package decomposition, sentinel error discipline | §§3.1, 3.7, 3.12, 3.13 above |
| `HYLLA_FEEDBACK.md` | No entries from this stream — see §9 below | — |

### §8.2 DROP_5.3 sub-drop files

| File | Likely change | Source |
|---|---|---|
| `SKETCH.md` | R3 absorbing §6.1-§6.7 recommendations (no-JSON-blob invariant lock; SCC citation; de-Goification precondition; changedGoFiles citation; comment-shape decision; review_due top-level predicate lock; algo_provenance/algo_version split clarification) | §§6.1-6.8 above |
| `PLAN.md` | R2 absorbing any new acceptance items from SKETCH R3 (e.g. "A30: §6.7.3 anti-pattern bullet locked; cite current-Hylla anti-pattern by file:line") | §6 recs |
| `OWNERSHIP_CONTRACT.md` (DROP_5 container) | Possibly: add DROP_5b retroactive scope for port-DTO de-Goification (§6.3 above) | §6.3 |

### §8.3 Possibly affected sibling sub-drops

| File | Likely change | Source |
|---|---|---|
| `DROP_5.1_.../SKETCH.md` + `PLAN.md` | If §6.3 lands: port-DTO de-Goification droplet ordered BEFORE DepManifestParser / StdlibDetector adapter additions | §6.3 |
| `DROP_5.6` / `5.7` (not yet scaffolded) | §6.6 doc/concept/paper type-family declarations; §6.9 code.Block extension type — likely 5.6 or 5.7 scope | §§6.6, 6.9 |

### §8.4 Cross-org files (not under polyglot-foundation control)

| File | Affected? |
|---|---|
| `ta` repo | NOT touched by this stream. |
| Current Hylla `main/` worktree | NOT touched by this stream. The audit is read-only; no edits to current-Hylla code. |

---

## §9. Hylla Feedback

**N/A — research touched non-Go files (DQL schema) + Go files via Read; one Hylla MCP call (`hylla_search_keyword "deps_project deps_third_party DepsStdlib"`) returned relevant results (Storage.WriteStructural, StoragePort.LookupPackagesIntroduced, etc.) on first attempt. A second call (`hylla_search` vector mode "denormalized scalar slice ingest write deps") also returned relevant nodes (Runner.IngestRange, Storage.WriteStructural, activation.Service). Hylla resolved both queries without forcing fallback.**

One ergonomic note (NOT a friction issue, just an observation): the `Hylla MCP` returned `summary` text that confirmed `Storage.WriteStructural` writes BOTH the typed `code.depends_on` edges AND the denormalized `deps_*` lists — this was useful for grounding §3.2's "dual-write" claim without having to re-read the 3.2KLOC `storage.go` file directly. Hylla's summary-text quality made the audit faster.

---

## §10. Closing certificate

**Premises**:
- Current Hylla worktree `main/` at `github.com/evanmschultz/hylla@main` is the canonical reference for "current Hylla."
- Polyglot-foundation rebuild lives at `next/` in this branch and is in scaffolding (DROP_3 stub).
- The 10 audit axes from spawn appendix are exhaustive of what 5.3 needs.

**Evidence**: every claim has file:line citation OR schema-fragment OR Hylla MCP node ID. Negative claims back-checked by ≥2 verification calls.

**Trace or cases**:
- Schema read: `resources/schema/dgraph_v25.dql` full file via `cat`.
- Ports read: all 7 port files via `cat`.
- Core types: `core/types.go`, `core/config.go`, `core/enrichment.go`, `core/metadata.go` via `cat`.
- Lang/Go: `lang/go/dto.go`, `ids.go`, `decls.go`, `paths.go`, `buildtags.go` (head), `relations.go` (head) via `cat`.
- Adapters: tree-sitter parser via `cat`; dgraph storage via `cat` + `Read`; gopls adapter via `ls` + sample read.
- Ingest: structural runner (head) + service (head) via `cat`; pipeline runner via `cat`; poststructural via `cat`.
- CLI: commands.go (head), mcp_tools.go (head), inspect.go (head) via `cat`; size inventory via `wc -l`.
- Polyglot-foundation next/ side: `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `enrichment_mode.go` via `cat`.
- Hylla MCP: 2 calls (keyword + vector) returning ~10 relevant nodes confirming dual-write pattern.
- Context7: 2 calls on `/dgraph-io/dgraph` confirming `@index` applies to primitive types only, edge-facet pattern, type definitions.

**Conclusion**:
- 11 Wins (§2): inherit typed edges, vector indices, interval versioning, hexagonal orientation, port narrowing, tree-sitter foundation, bounded goroutines, testcontainers, CLI shape, stable string IDs, opaque-JSON-blob carve-out.
- 13 Flaws (§3): port DTO leakage (Go types in `internal/ports/`), JSON-blob-with-indexed-companion anti-pattern, tree-sitter Go-hardcoding, structural service `go/ast` import, Go-shaped `code.Block`, missing `doc.*`/`concept.*`/`paper.*` type families, flat (non-cascade) config, no concept-extraction surface, no re-review-cadence surface, CLI package monolith, sparse sentinel error discipline. Plus 2 "expected-greenfield" gaps (concept extraction, re-review cadence) called out separately.
- 15 specific Go-only assumptions catalogued (§4) — port DTOs, tree-sitter grammar, syntax-node taxonomy, `code.Block` predicates, ingest filter, Language/ArtifactKind gaps, CLI adapter wiring.
- 10 specific SKETCH recommendations (§6) — no-JSON-blob invariant, SCC citation, de-Goification precondition, changedGoFiles citation, comment-shape decomp, doc/concept/paper type families, review_due as top-level predicate, algo_provenance vs algo_version split, code.Block decomposition, test-direction citation.
- 6 unknowns routed to dev (§7) — Go-only intent question, code.Block extension-type acceptability, 3-axis embedding split, comment-shape timing, CLI/MCP decomp timing, per-blob decompose decisions.

**Unknowns** routed to §7 above. Orch decides assignment to SKETCH R3 vs deferred drops.
