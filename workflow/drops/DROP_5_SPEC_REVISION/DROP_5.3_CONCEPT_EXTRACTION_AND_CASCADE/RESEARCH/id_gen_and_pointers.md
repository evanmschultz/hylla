# Stream E — Current Hylla ID-gen, `parent_id`, and `tail_symbol` deep-research

**Status:** complete 2026-05-13. Research-only; no decisions.
**Source tree audited:** `/Users/evanschultz/Documents/Code/hylla/hylla/main/` (`github.com/evanmschultz/hylla@main`).
**Cross-reference:** Stream C `hylla_audit.md` §§2.10, 3.1, 3.4, 4.1-4.15; polyglot-foundation `SKETCH.md` (DROP_5.3); `next/internal/core/`.

**Citation convention:** every concrete claim cites a `path:line-range` from current Hylla's source OR a Hylla MCP node-ID with the observed field. Two independent verification calls back any negative claim. Tail-symbol / parent-id semantic claims grounded in BOTH the writing side (storage adapter or ingest service) AND the read side (Hylla MCP returning the materialized field on real nodes).

---

## §1. Scope — the three questions

1. **ID-generation algorithm.** Is current Hylla's ID creation truly deterministic regardless of language? Walk the algorithm step-by-step. Identify Go-specific assumptions.
2. **`parent_id` predicate.** Where does it come from? Containment-pointer or inbound-deps pointer? Is it redundant with `code.contains @reverse`? Keep / drop / refine for the rebuild?
3. **`tail_symbol` predicate.** Is it derivable from the full ID? Why a separate `@index(term)` field? Keep / drop / refine?

---

## §2. ID-generation algorithm — step-by-step

### §2.1 The single ID-construction function

`internal/lang/go/ids.go:5-19` is the **sole** ID-construction site for code blocks. The file is 711 bytes; the relevant content reproduced verbatim:

```go
// BuildSymbol returns the Go symbol name used in Hylla IDs.
func BuildSymbol(def Definition) string {
    if def.Receiver == "" {
        return def.Name
    }
    return def.Receiver + "." + def.Name
}

// BuildID joins the import path and symbol into a stable Hylla ID.
func BuildID(importPath string, def Definition) string {
    symbol := BuildSymbol(def)
    if symbol == "" {
        return importPath
    }
    return path.Join(importPath, symbol)
}

// PackageIDFromBlockID derives the package import path from a block ID.
func PackageIDFromBlockID(blockID string) string {
    if blockID == "" {
        return ""
    }
    return path.Dir(blockID)
}
```

Cite: `internal/lang/go/ids.go:5-29` (full file).

### §2.2 The full block-ID derivation pipeline

Walking from source file → stored block ID:

1. **Tree-sitter parse.** `internal/adapters/parser/treesitter/parser.go:28-67` calls `parser.SetLanguage(tree_sitter.NewLanguage(tree_sitter_go.Language()))` then walks the CST to extract `Decl{Name, Receiver, Kind, Doc, NameRange, SpanRange, ReceiverRange}` and `Import{Path, Alias}`. The grammar is HARDCODED to Go.
2. **Package-info resolution.** Same parser pass + `gopls` LSP fill in `golang.PackageInfo{ImportPath, Name, ModulePath, ModuleVersion, GoVersion}` (`internal/lang/go/dto.go:54-61`).
3. **Project-key derivation.** `internal/ingest/structural/service.go:606-616` (`projectKeyForPackage`): prefers `pkgInfo.ModulePath`; falls back to `repoRef.ArtifactID`; finally to `pkgInfo.ImportPath`.
4. **Project-ID stamp.** `service.go:618-626` (`projectIDForPackage`): returns `"project:" + projectKey`. This is the ONE place the `project:` prefix is added.
5. **Package-ID stamp.** `service.go:351` (inside `BuildBatch`): `core.Package{ID: pkgInfo.ImportPath, ParentID: projectID, ...}`. The package ID is the **raw Go import path** with NO prefix.
6. **Block-ID stamp.** For each declaration in each file: `service.go:455-456`: `def := golang.Definition{Name: decl.Name, Receiver: decl.Receiver}; id := golang.BuildID(pkgInfo.ImportPath, def)`. This calls into `internal/lang/go/ids.go:15-21` quoted above.
7. **ParentID assignment.** `service.go:458-468`: for methods (receiver != ""), `parentID = receiverID` (the struct's own block-ID, resolved via `resolveReceiverTypeID` against the local-type-index + LSP); for top-level decls, `parentID = pkg.ID`.
8. **Tail-symbol stamp.** `service.go:484`: `TailSymbol: core.TailSymbolForID(id)` — see §4.1 below for the derivation.
9. **Write.** `internal/adapters/storage/dgraph/storage.go:283-489` (`WriteStructural`): emits NQuads with `<blank> <id> "..."` predicates. The stored `id` predicate (`@index(hash)`) IS the stable ID.

### §2.3 Observed ID shapes (concrete examples from real ingest)

Sampled from Hylla MCP against `github.com/evanmschultz/hylla@main`, snapshot 4:

| Node kind | Observed `id` | Observed `tail_symbol` | Observed `parent_id` |
|---|---|---|---|
| Project | `project:github.com/evanmschultz/hylla` | `hylla` | (absent — root) |
| Package (root mod) | `github.com/evanmschultz/hylla/internal/lang/go` | `go` | `project:github.com/evanmschultz/hylla` |
| Package (sub) | `github.com/evanmschultz/hylla/internal/lang/go/resolve` | `resolve` | `project:github.com/evanmschultz/hylla` |
| Struct (block) | `github.com/evanmschultz/hylla/internal/lang/go/Definition` | `Definition` | `github.com/evanmschultz/hylla/internal/lang/go` |
| Function (block) | `github.com/evanmschultz/hylla/internal/lang/go/BuildID` | `BuildID` | `github.com/evanmschultz/hylla/internal/lang/go` |
| Method (block) | `github.com/evanmschultz/hylla/internal/adapters/storage/dgraph/Storage.WriteStructural` | `Storage.WriteStructural` | `github.com/evanmschultz/hylla/internal/adapters/storage/dgraph/Storage` |
| Method (sub-pkg) | `github.com/evanmschultz/hylla/internal/lang/go/resolve/Resolver.ResolveDefinition` | `Resolver.ResolveDefinition` | `github.com/evanmschultz/hylla/internal/lang/go/resolve/Resolver` |

Cites: `hylla_node_full(project:github.com/evanmschultz/hylla)`, `hylla_node_full(github.com/evanmschultz/hylla/internal/lang/go)`, `hylla_search_keyword("parent_id")`, `hylla_search_keyword("tail_symbol")`. All returned the verbatim fields above.

### §2.4 The structural ID grammar (inferred from §2.1 + §2.3)

```
ProjectID  ::= "project:" <project-key>
PackageID  ::= <project-key> "/" <sub-path>?            (sub-path may be empty for root module)
BlockID    ::= <package-id> "/" <symbol>
Symbol     ::= <name>                                   (functions, types, consts, vars at package scope)
             | <receiver-type-name> "." <method-name>    (methods)
```

Where `<project-key>` is typically a Go module path like `github.com/evanmschultz/hylla` (the project ID then has the `"project:"` prefix tacked on; the package and block IDs do NOT carry the prefix). Note the deliberate asymmetry: ProjectIDs are the only IDs with a namespace prefix.

### §2.5 Determinism evaluation

**The dev's claim**: *"current Hylla's ID creation is TRULY deterministic NO MATTER language. That is the ONE thing I KNOW is right with old hylla!"*

**Verification (point-by-point)**:

- **Deterministic?** YES, given the same `(importPath, Definition.Name, Definition.Receiver)` triple, `BuildID` returns the same string. `path.Join` is pure (stdlib `path` is over slash-separated paths, not platform-specific). The function has no map iteration, no random source, no time, no env reads. Determinism holds.

- **Stable across ingests?** YES — `id` is the upsert key in DGraph (schema:15 `id: string @index(hash) .`). The schema enforces nothing about uniqueness, but the storage adapter does upsert-by-`id` via `lookupTouchNodeUIDs` and similar query helpers (`storage.go:807-1015`).

- **"NO MATTER language"** — **NO.** This is where the claim fails. The ID-construction function lives in package `golang` (`internal/lang/go/ids.go:1-3` — `// Package golang provides Go-specific DTOs for language adapters.`) and takes a `Definition` whose semantics are baked into Go:
  - **Receiver-qualified naming**: `def.Receiver + "." + def.Name` (`ids.go:9`) encodes Go's method-receiver convention. Python uses `Class.method` (attribute access on class); Rust uses `Type::method` (path syntax with `::` not `.`); TypeScript uses `Class.method` (could overlap with Go) but with multiple inheritance + structural typing the receiver may not be unique. C++ uses `Class::method`. Java uses `Class.method` but may differ on static-vs-instance qualification.
  - **`path.Join` for symbol concatenation**: the symbol gets joined to importPath via `path.Join`, which means `<importPath>/<symbol>`. For Go this works because import paths are slash-separated. **For Python**, `mypackage.subpkg.Class.method` is dot-separated — and using `path.Join` to glue `mypackage.subpkg` + `Class.method` would yield `mypackage.subpkg/Class.method` (mixed separator). For Rust crates, `crate::module::Type::method` uses `::`. For TS/JS, the natural separator is `.` for module-relative names AND for symbol names. Different languages have NO consistent path/symbol separator convention.
  - **No file-path component in the ID**: Go's import-path-as-package-identity model means file paths within a package are irrelevant for ID-construction (one package = one import path, regardless of how many files it spans). This is correct for Go but WRONG for Python (a module file `foo/bar.py` defines a `foo.bar` namespace where the filename IS the module identity) and TypeScript (which has both file-system imports and module-resolution names).
  - **No tree-sitter grammar selector**: `parser.go:34-37` hardcodes `tree_sitter_go.Language()`. Decl extraction uses Go-specific node kinds (`function_declaration`, `method_declaration`, `type_declaration`, `const_declaration`, `var_declaration` — `hylla_audit.md:§3.4` cites lines 131-142). No second language can plug in.
  - **Project-key derivation requires `ModulePath`** (`service.go:608-614`): only Go has `go.mod`; Python has `pyproject.toml` / `setup.py`, Rust has `Cargo.toml`, TS has `package.json`. The project-key concept is sound; the `ModulePath` field name and the `pkgInfo` shape are Go-specific. A polyglot version would need a `core.ArtifactKey` abstraction with per-language extractors.

**Verdict**: the **algorithm itself** (string-concat over deterministic inputs) is deterministic, but the **input ontology** (`importPath`, `Receiver`, `Name`) is Go-shaped. The function generalizes IF the rebuild adds an analog per-language ID-builder; it does NOT polymorphically dispatch on the language today. Multiple verification calls confirm: (a) `internal/lang/go/ids.go` is the only `BuildID` site (`hylla_search_keyword("BuildID")` returned only `golang.BuildID` and one caller); (b) `service.go:455-457` directly imports `golang "internal/lang/go"` and calls `golang.BuildID(pkgInfo.ImportPath, def)` — no language-dispatch wrapper.

### §2.6 What polyglot ID-gen would need

The minimum surface:

- A `core.NodeIDBuilder` interface or value type (no behavior — just structured fields) carrying `{ProjectKey, PackagePath, SymbolPath, Receiver, Kind}` plus a `Build()` method.
- Per-language implementations: `internal/lang/go/ids.go`, `internal/lang/python/ids.go`, etc. Each owns its concept of "what counts as a package," "how do receivers work," "what's the symbol separator."
- A `core.ProjectIDPrefix` constant (`"project:"`) shared across languages — the project-prefix convention is language-agnostic.
- The package-ID format should be **lang-prefixed** to disambiguate cross-language collisions: e.g. `python:foo.bar.baz` vs `go:github.com/example/foo/bar`. Today Go IDs lack a language prefix; the schema's `language: string @index(hash) .` predicate (schema:13) was supposed to disambiguate but at the ID-string level it doesn't. Two languages with overlapping path namespaces (rare but possible — e.g. a Python package `github_com_example_foo` collides with a Go import path under transformation) would have identical IDs.

This is greenfield in the rebuild. SKETCH §6.7.2 names per-language `DepManifestParser` / `StdlibDetector`; it does NOT name a per-language `IDBuilder`. Recommend adding that to the SKETCH per §6.3 below.

---

## §3. `parent_id` deep-dive

### §3.1 Direction — containment, not inbound-deps

**The dev's concern**: *"Children or 'deps' of a 'higher' code block SHOULD NOT track what 'uses' them. The graph solves that."*

**Resolution**: `parent_id` is a **CONTAINMENT pointer** (child knows its container), not an inbound-deps pointer (child knows what calls/uses it). The dev's concern is about an inbound-deps pattern that **does not exist** under this name in current Hylla. Inbound-deps queries go through `code.depends_on @reverse` (schema:101) and `code.contains @reverse` (schema:100), which are first-class graph reverse-edge predicates — exactly what the dev wants.

**Evidence**:

- Schema declaration: `resources/schema/dgraph_v25.dql:19` — `parent_id: string @index(hash) .`. Plain hash-indexed string. No `@reverse`, no inbound-edge semantics.
- Storage write (block path): `storage.go:435` — `writeString(builder, subject, "parent_id", block.ParentID)`. The block's own `parent_id` value is set; nothing else.
- Ingest-side assignment (block path): `service.go:458-468`:
  ```go
  parentID := pkg.ID
  receiverID := ""
  if decl.Receiver != "" {
      receiverID, err = resolveReceiverTypeID(ctx, resolver, file.URI, decl, pkgInfo, localTypeIndex[pkgInfo.ImportPath])
      // ... fallback ...
      parentID = receiverID
  }
  ```
  For functions/types/consts/vars: `parentID = pkg.ID` (the package). For methods: `parentID = receiverID` (the receiver struct/type's block ID). This is **containment**: "I live inside X."
- Ingest-side assignment (package path): `service.go:351` — `core.Package{ID: pkgInfo.ImportPath, ParentID: projectID, ...}`. The package's parent is the project. Containment.
- Project nodes have no `parent_id` (project is the root; schema type `code.Project` does NOT list `parent_id` in its predicate set, lines 152-202 of `dgraph_v25.dql`).

**The dev's stated claim** that `parent_id` is not in old Hylla — **contradicted** by direct schema evidence (`dgraph_v25.dql:19`) and by every block / package row returned from Hylla MCP queries (every search result above carries a populated `parent_id` field for blocks and packages). Project nodes lack `parent_id` because they're the root; this may have been the source of confusion.

### §3.2 Where parent_id is queried (access patterns)

Storage adapter reads `parent_id` on every package round-trip and every block round-trip. Sample:

- `storage.go:807-833` (`q` query in `loadOpenPackages` or similar — line 805 sets up `queryFilter`, line 809 lists `parent_id` as a returned field).
- `storage.go:838-839`:
  ```go
  var result struct {
      Q []struct {
          ID                      string               `json:"id"`
          ParentID                string               `json:"parent_id"`
  ```
  Suggests `parent_id` is part of the standard package-row decode shape.

The block-row decode shape is symmetric — search via Hylla MCP returns `parent_id` on every block.

### §3.3 Redundancy with `code.contains @reverse`

Schema declares BOTH:
- `parent_id: string @index(hash) .` (line 19) — scalar string predicate, child-side
- `code.contains: [uid] @reverse .` (line 100) — directed UID edge, parent-side, reversed

**Are they redundant?** Functionally near-redundant; ergonomically distinct:

- `code.contains @reverse` requires a UID-walk from the child node: `~code.contains { id }` — DQL syntax for "follow the reverse contains edge from me to my parent." This works but every walk is a UID hop.
- `parent_id` is a scalar hash-indexed string. A query like `func: eq(parent_id, "github.com/evanmschultz/hylla/internal/lang/go")` returns ALL children of that package in one indexed lookup, no UID traversal. Same query via reverse-edge requires resolving the parent UID first.

**Real query example** (inferred from `storage.go:807-833`): when loading open packages for a structural ingest, the adapter includes `parent_id` in the projection because it needs the parent's logical ID string (not just its UID) for batch-comparison logic ("does this package row's parent still match the current artifact's project ID?"). A reverse-edge walk would return the parent UID — but the adapter needs the STRING parent_id to compare against the freshly-computed `projectIDForPackage`.

**Verdict**: not pure redundancy. `parent_id` is the **denormalized string-form parent ID** optimized for filter-by-parent queries and string-equality batch comparisons; `code.contains @reverse` is the **structural-graph reverse traversal** for upward walks during recursive expansions. They serve different access patterns.

### §3.4 Should hylla-next keep parent_id?

Three options:

**(a) Keep as-is.** Pros: fast scalar-indexed lookups for "find children of node X by ID-string"; consistent with the existing storage adapter's query shape; cheap (one extra hash-indexed string per node row). Cons: ingest-side write complexity (every block-write must compute parent_id correctly).

**(b) Drop entirely, use `code.contains @reverse` only.** Pros: reduces duplication; one fewer predicate to keep consistent across writes. Cons: forces every "filter by parent" query to do a UID lookup first; storage-adapter's existing batch-comparison patterns break.

**(c) Drop only for `code.Package` (its parent is always the singleton project node, trivially knowable); keep for `code.Block`.** Pros: removes a redundant pointer for the one node type where the parent is constant per artifact. Cons: asymmetry across node types; existing query patterns may still expect package-side `parent_id`.

**Neutral observation, no recommendation**: option (a) is the minimum-change path; option (b) is the cleanest schema; option (c) splits the difference. The rebuild's call depends on whether the storage-adapter's existing "scalar filter by parent string" query pattern is something hylla-next wants to preserve, and whether the `parent_id` cost (one indexed predicate per node) is worth its benefit for fast typed lookups.

### §3.5 Cross-type semantic note — methods nest under their receiver type

The most interesting structural observation: **methods do NOT live directly under their package in the containment graph**. They live under their **receiver type block**, which itself lives under the package. Concretely:

- `internal/adapters/storage/dgraph/Storage.WriteStructural` (method) → `parent_id = .../dgraph/Storage` (struct block)
- `.../dgraph/Storage` (struct block) → `parent_id = .../internal/adapters/storage/dgraph` (package)
- `.../internal/adapters/storage/dgraph` (package) → `parent_id = project:github.com/evanmschultz/hylla` (project)

This creates a four-deep containment tree: project → package → type-block → method-block. The `code.contains` edge mirrors this tree on the UID side.

For polyglot:
- Python (class methods): `module.path.Class.method` — the class IS a containment node, parallel to Go's struct. Python ports correctly here.
- Rust (impl blocks): `crate::module::Type::method` lives inside an `impl Type` block, which is a syntactic container the user typed; but the *semantic* parent is the type. Hylla's pattern (parent = type, not file or impl block) generalizes cleanly.
- TS (class methods): `class.method` — direct parallel.
- TS (object methods): looser — methods may be on object literals not declared as classes. Containment falls back to "the file" or "the module"; the rebuild needs a per-language story for non-class objects.
- Go (interface methods declared on an interface): `interface Type { Method() }` — the method-decl block's parent_id IS the interface type, mirroring struct-method pattern. Today Hylla represents these (per Stream C); the polyglot generalization stands.

The **receiver-as-parent** pattern is robust across class-based languages. For prototype-based / structural-typed languages (TS, Lua, Ruby for some forms), the rebuild needs an explicit fallback.

---

## §4. `tail_symbol` deep-dive

### §4.1 The derivation function

`internal/core/types.go:117-132` (in the language-agnostic `core` package — NOTE: this is NOT in `lang/go/`, which matters for polyglot):

```go
// TailSymbolForID derives the searchable tail symbol for one stable node ID.
func TailSymbolForID(id string) string {
    id = strings.TrimSpace(id)
    if id == "" {
        return ""
    }
    id = strings.TrimPrefix(id, "project:")
    id = strings.TrimSpace(strings.Trim(id, "/"))
    if id == "" {
        return ""
    }
    tail := strings.TrimSpace(path.Base(id))
    if tail == "" || tail == "." || tail == "/" {
        return id
    }
    return tail
}
```

Algorithm: strip `"project:"` prefix; trim leading/trailing slashes; take `path.Base(id)`; fall back to the full ID if Base returns nothing useful.

### §4.2 The dev's mental model — partially correct

**The dev's assumption**: *"tail_symbol is just the last part of its dot-notated id. Doesn't need another field. It's in the id."*

**Verification across the table in §2.3**:

| Node | id | tail_symbol | last `/`-segment of id (after stripping `"project:"`) | matches? |
|---|---|---|---|---|
| project | `project:github.com/evanmschultz/hylla` | `hylla` | `hylla` | YES |
| package | `github.com/evanmschultz/hylla/internal/lang/go` | `go` | `go` | YES |
| struct | `.../internal/lang/go/Definition` | `Definition` | `Definition` | YES |
| function | `.../internal/lang/go/BuildID` | `BuildID` | `BuildID` | YES |
| method | `.../dgraph/Storage.WriteStructural` | `Storage.WriteStructural` | `Storage.WriteStructural` | YES |

**Critical nuance**: `path.Base` splits on `/` (forward slash), NOT on `.` (dot). So for a method like `Storage.WriteStructural`, `path.Base` returns the entire `Storage.WriteStructural` string (not just `WriteStructural`). The dev's "last part of its dot-notated id" framing is **wrong about the separator** — it's not dot-notated, it's slash-notated, with `.` appearing only inside the leaf for methods.

**Practical result**: `tail_symbol` IS derivable from the ID via the deterministic function in §4.1. It is NOT semantically distinct information. The dev's substantive claim ("doesn't need another field, it's in the id") **is correct** — `TailSymbolForID(id)` is a pure function of `id`. The denormalization is purely for query-side ergonomics, not for storing information that the ID doesn't already carry.

### §4.3 Why a separate field exists — query-performance, not semantics

The schema declares `tail_symbol: string @index(term) .` (line 17). The `@index(term)` is critical and explains the duplication:

- `@index(hash)` (what `id` has): supports `eq()` exact-string equality, fast.
- `@index(term)`: enables `anyofterms()` / `allofterms()` for full-text token search.

Storage adapter writes `tail_symbol` directly into the predicate (`storage.go:387` for packages, `storage.go:443` for blocks), with `firstNonEmpty(node.TailSymbol, core.TailSymbolForID(node.ID))` — the field defaults to the derivation if not explicitly set.

A user query like `"find any block whose tail is the term 'Service'"` becomes (in DQL):

```dql
{ q(func: anyofterms(tail_symbol, "Service")) { id ... } }
```

This is fast because `@index(term)` builds a term-token inverted index, returning all matching blocks in O(matches), not O(all-blocks). **Doing the same query against `id`** would require either:
- (a) Full-text scanning all `id` values client-side (`O(N)` cost), OR
- (b) Synthesizing an equivalent term index on `id` (which would need `@index(term)` on `id` — but `id` already has `@index(hash)` for upsert correctness; adding a second index axis works but doubles index storage), OR
- (c) Re-deriving `tail_symbol` at query-time per row (full table scan + per-row function eval — slow).

**Verdict**: the separate field is a **read-optimization**, not a data-model addition. It's a materialized view of `path.Base(strings.TrimPrefix(id, "project:"))` indexed for term-search. The information is already in `id`; the redundancy buys term-search speed.

### §4.4 Is the cost worth the benefit?

**Cost**:
- One extra string per node (small — 5-50 bytes typical).
- One extra term-index (term-indexes are larger than hash-indexes because they invert every term, but still small relative to embedding/vector storage).
- Write-path complexity: every ingest writes `tail_symbol` alongside `id`. The fallback `firstNonEmpty(...TailSymbol, ...TailSymbolForID(id))` means the ingest can't skip this; it's mandatory.

**Benefit**:
- Hylla MCP's `tail_symbol`-keyed search (`hylla_search` with `id_search_mode: "tail_symbol"` — observed in EVERY MCP response above) is the **primary user-facing query mode**: "search by symbol name." This is THE high-frequency hot path for developer queries ("find `Storage.WriteStructural`," "find `BuildID`," etc.).

The benefit dominates the cost — the term-search hot path needs sub-linear lookup, which requires the index, which requires the predicate.

### §4.5 Polyglot considerations

Per-language tail-symbol questions:

- **Go**: `tail_symbol` for a method is `<Receiver>.<Method>` (e.g. `Storage.WriteStructural`). For a function/type, it's the bare name. Today's pattern works.
- **Python**: a method `module.path.Class.method` — `path.Base("module.path.Class.method")` returns the whole string (no `/` separators inside a Python module path because Python uses `.` everywhere). The current `TailSymbolForID` algorithm would return the entire dotted string as `tail_symbol`. Either (a) the polyglot tail-symbol derivation must split on `.` as well as `/` for Python, OR (b) Python IDs must use `/` as the separator (transcoding `module.path.Class.method` to `module/path/Class.method`) — which makes the on-disk ID format weird but preserves the `path.Base` semantics.
- **Rust**: similar — `crate::module::Type::method`. The `::` separator never matches `path.Base`'s `/`. Either special-case the function, or normalize Rust IDs to `crate/module/Type::method` (keeping the leaf `::` so the receiver-qualifier shape is recoverable).
- **TypeScript**: `module/path/file.ts` is path-like; symbol names within a file use `.`. The current algorithm partially works: `path.Base("foo/bar/Component")` returns `"Component"` cleanly. But for methods on classes: `path.Base("foo/bar/MyClass.myMethod")` returns `"MyClass.myMethod"` — matches Go's pattern.
- **Markdown / doc-side nodes** (per Stream B's introduction of `doc.*` type families): a section heading like `"Introduction > Setup > Prerequisites"` has no natural single tail symbol. The tail symbol concept may not apply, OR it's just the leaf heading text.

**Recommendation**: the rebuild should generalize `TailSymbolForID` to accept a per-language separator hint, OR (cleaner) make `tail_symbol` derivable via a per-language `LanguageAdapter.TailSymbolFor(id)` method. The current implementation lives in `core` but encodes a `/`-separator assumption that's Go-friendly and TS-friendly but breaks for Python and Rust.

### §4.6 Should hylla-next keep tail_symbol?

Three options:

**(a) Keep as a denormalized field with `@index(term)`** — current model. Pros: query-fast for symbol-name search. Cons: write-path complexity; per-language tail-derivation variance.

**(b) Drop the field; derive on-query.** Pros: simpler schema; one less predicate to maintain. Cons: term-search becomes much slower (no index); for >10K nodes the cost is real.

**(c) Hybrid: keep the field but require explicit per-language derivation** at ingest. Pros: per-language correctness (Python's dotted form handled correctly); preserves index speed. Cons: more ingest-side machinery; less convenient.

**Neutral observation, no recommendation**: option (a) preserves the hot-path speed; option (b) is structurally cleaner if the term-search hot path isn't load-bearing for the rebuild; option (c) is the polyglot-correct evolution of (a).

---

## §5. Cross-cutting polyglot risk inventory

Specific places where ID-gen / parent-pointer / tail-pointer machinery encodes Go assumptions:

| # | Location | Go-only assumption | Polyglot fix |
|---|---|---|---|
| 5.1 | `internal/lang/go/ids.go:5-19` | `BuildID` lives in `lang/go` package; uses `path.Join` (slash separator); takes `Definition{Name, Receiver}` (Go-style receiver). | Move ID-construction interface into `internal/core/`; per-language implementations in `internal/lang/<lang>/`. |
| 5.2 | `internal/core/types.go:117-132` (`TailSymbolForID`) | Uses `path.Base` (splits on `/` only). Strips `"project:"` prefix (single hardcoded prefix). | Per-language tail-derivation; OR normalize all IDs to slash-separated before storage (lossy for Python/Rust). |
| 5.3 | `internal/ingest/structural/service.go:606-616` (`projectKeyForPackage`) | Prefers `pkgInfo.ModulePath` (Go-only — only Go has `go.mod`). | Per-language project-key extraction; `core.ProjectKeyExtractor` interface. |
| 5.4 | `internal/ingest/structural/service.go:351` | Package ID is the raw Go import path. | Per-language: Python uses dotted module path; Rust uses `crate::module::`; TS uses module-resolution name. Need a per-language package-ID stamp. |
| 5.5 | `internal/ingest/structural/service.go:458-468` (block ParentID for methods) | `resolveReceiverTypeID` is Go-receiver-specific (queries the LSP and local-type-index for Go's `func (r *T) M()` syntax). | Per-language receiver-resolver; Python uses class-scope lookup; Rust uses `impl` block. |
| 5.6 | `internal/lang/go/dto.go:38-46` (`Definition` struct shape) | Carries `Receiver string` as a Go-specific receiver-binding axis. | `core.Symbol{Name, Container, ContainerKind, ...}` — language-neutral. |
| 5.7 | Implicit: no `language:` prefix in IDs. | Two languages with overlapping path namespaces would collide. | Add `<lang>:` prefix OR rely on `language` predicate filter at query time. |

This catalogue extends Stream C's `hylla_audit.md` §4 Go-only inventory; the items above are specifically the ID-gen + parent-pointer + tail-pointer sub-axis.

---

## §6. Recommendations for hylla-next

Each recommendation has form: **<Decision-point> → <Option-set> with <neutral observation>.**

### §6.1 ID-generation — keep determinism, generalize the input ontology

The dev's intuition is right that ID-gen is the load-bearing primitive. Two paths the rebuild could take:

- **(a) Move `BuildID` analog into `internal/core/` as a method-set on per-language adapters.** Each lang adapter (`internal/lang/<lang>/`) implements `core.NodeIDBuilder` returning `core.NodeID` (a typed string). Storage stores the string; ingest dispatches on language to the right builder. Preserves determinism; generalizes the input ontology.
- **(b) Add a `language:` prefix to every ID** (e.g. `go:github.com/evanmschultz/hylla/internal/lang/go/BuildID`). Disambiguates cross-language collisions in the ID string itself. Storage / search treats prefix as opaque. Forward-compat with mixed-language artifacts.
- **(c) Both.** The cleanest polyglot path.

Reference for SKETCH revision: SKETCH §6.7.2 names per-language `DepManifestParser` and `StdlibDetector` — adding `IDBuilder` to the same per-language adapter contract is the natural extension. Not currently in SKETCH.

### §6.2 `parent_id` — keep, but possibly drop for `code.Package`

Two viable paths:

- **(a) Keep parent_id on all node types (current behavior).** Minimum-change path; preserves the storage adapter's existing batch-comparison query shape.
- **(b) Drop parent_id on `code.Package` only; keep on `code.Block`.** Package's parent is always the singleton project per artifact — trivially knowable without storage. Block's parent varies (package OR receiver type) and the scalar lookup is genuinely useful.
- **(c) Drop entirely; use `code.contains @reverse` exclusively.** Cleanest schema; requires UID-walk for every "find children of X" query.

The dev's concern about inbound-deps pollution is **not applicable** to parent_id — it's containment, not deps. The graph DOES solve deps (`code.depends_on @reverse`). parent_id solves the orthogonal "what's my containment parent's ID-string" question.

### §6.3 `tail_symbol` — keep as denormalized read-optimization; generalize derivation per-language

The field is a materialized view of `path.Base(id)`. The dev's claim "it's in the id" is correct — but materializing it as `@index(term)` is what makes symbol-name search fast.

Options:

- **(a) Keep field + index; move derivation into per-language adapter** so Python/Rust IDs get correct tail-symbols.
- **(b) Keep field + index; keep core-shared derivation** with a known limitation that Python/Rust tails will be wrong until per-language derivation lands. Lower work; defers polyglot correctness.
- **(c) Drop field; derive on-query.** Loses index speed; may hurt the search hot-path.

The polyglot-foundation rebuild's first non-Go language adapter forces this decision; it can be deferred until then. For pure-Go ingest the current behavior is correct.

---

## §7. UNKNOWNS routed back to orch

Open items needing dev / orch call:

1. **Language-prefix in IDs**: should hylla-next stamp `go:` / `py:` / `rs:` prefixes on IDs to disambiguate cross-language collisions in mixed-language artifacts? Or rely on the `language` predicate filter at query time? Affects ID-string format permanently — better decided before first ingest.

2. **parent_id retention policy**: keep universally (option a), drop for packages only (option b), or drop entirely (option c)? Stream C did not surface this; this stream raises it.

3. **tail_symbol derivation locality**: move per-language (correct polyglot) vs keep in `core` (simple, Go-correct, Python-wrong)? Deferrable until first non-Go adapter; surface for SKETCH.

4. **Receiver-as-parent generalization**: the four-deep containment tree (project → package → type-block → method-block) works cleanly for class-based languages (Python, Java, Kotlin, C#, TS classes, Rust impl). For prototype-based / object-literal-method patterns (TS object-literal methods, Lua tables, Ruby modules-via-mixin) what's the parent? Three options: (a) fall back to "the file" or "the module" as a synthesized container block; (b) flatten to "the package" with no intermediate container; (c) introduce a per-language `containerKind` axis that lets adapters define their own container types. Affects schema flexibility; affects the polyglot story.

5. **Doc-side ID model**: per Stream B's `doc.*` type families (`doc.Doc`, `doc.Section`, `doc.Paragraph`), what ID format do they use? Naturally hierarchical: `doc:<artifact>/<file>/<section-path>/<paragraph-index>`? Or use heading text + hash for stability? Need decision before doc-side ingest lands.

6. **`Project` node has no parent_id, but has artifact-level scoping**: should a future "workspace" or "multi-project" containment (e.g. an org with N projects, or a corpus with M artifacts) introduce a level above project? If so, `project.parent_id` becomes the workspace/org/corpus ID. Affects schema future-flex.

---

## §8. File-update impact (cross-reference `FILE_UPDATE_TRACKER.md`)

### §8.1 Worktree-root authoring files

| File | Section(s) likely affected | Source recommendation |
|---|---|---|
| `SPEC.md` | NEW §6.X "ID-generation contract" locking per-language NodeIDBuilder pattern + language-prefix decision; possibly revise §6.7 to cite parent_id keep/drop choice | §§6.1, 6.2 |
| `POLYGLOT_GDD_DESIGN_NOTES.md` | Possibly new Part XXI on cross-language ID disambiguation; or absorbed into existing Part XIX (dep tracking) | §6.1 |
| `REFINEMENTS.md` | New entries for: (a) per-language IDBuilder migration; (b) tail-symbol derivation move per-language; (c) prototype-language container model | §§6.1, 6.3, §7.4 |
| `HYLLA_FEEDBACK.md` | No entries from this stream — see §9 below | — |

### §8.2 DROP_5.3 sub-drop files

| File | Likely change | Source |
|---|---|---|
| `SKETCH.md` | R3: NEW §X "ID-generation invariants" — (a) deterministic; (b) per-language IDBuilder; (c) language-prefix decision deferred OR locked; (d) parent_id keep/drop locked; (e) tail_symbol keep/move-per-language locked | §§6.1, 6.2, 6.3 |
| `PLAN.md` | R2: acceptance items A3X+ for "ID-generation contract LOCK," "parent_id retention LOCK," "tail_symbol derivation LOCK" | derived from §§6.1-6.3 |
| `OWNERSHIP_CONTRACT.md` (DROP_5 container) | Possibly: per-language IDBuilder retro-scope goes to DROP_5b (if surfaced as a polyglot precondition) | §6.1 |

### §8.3 Possibly affected sibling sub-drops

| File | Likely change | Source |
|---|---|---|
| `DROP_5.1_.../SKETCH.md` + `PLAN.md` | If §6.1(a) lands: `IDBuilder` added to per-language adapter port contract alongside `DepManifestParser` and `StdlibDetector` | §6.1 |
| `DROP_5.4` / `5.5` / `5.6` / `5.7` (not yet scaffolded) | Doc-side ID format (§7.5) likely lands in a later sub-drop (probably 5.6 or 5.7 territory); track for scaffold | §7.5 |

### §8.4 Cross-org files (not under polyglot-foundation control)

| File | Affected? |
|---|---|
| Current Hylla `main/` worktree | NOT touched by this stream. Read-only audit. |
| `ta` repo | NOT touched by this stream. |

---

## §9. Hylla Feedback

**Misses recorded** during this research:

1. **Direct grep-style search blocked by environment.** `grep -rn "parent_id"` and similar `grep -c` / `awk '...'` patterns returned "Permission denied" from the bash sandbox. Workaround: `cat -n <file> | tail -n +N | head -M` to inspect line ranges. Hylla MCP search (keyword + node_full) covered the search-by-content axis adequately, but for cross-file "where is identifier X referenced" the MCP currently returns blocks matching the term, not raw grep-style line hits. Suggestion: add a `hylla_find_references_to_symbol(symbol_text, ...)` mode that returns line-level snippets, not just enclosing-block summaries, for cases where the caller wants greppable hits rather than semantic blocks.

2. **`hylla_node_full` on large struct nodes hits the 80K-char output limit.** Specifically `Storage` (the dgraph storage struct with ~60 method callers) blew past the cap and was redirected to a temp file. The MCP correctly handled it by saving to disk, but the consumer (me) had to know to check the persisted output. Suggestion: a `compact_mode` or `callers_limit` parameter on `hylla_node_full` to cap the callers list to the top-N (by score) for nodes with very wide caller fan-in. The default 80K cap is fine for typical nodes; struct types with many method-callers are the outlier.

3. **`hylla_search_keyword` returns `tail_symbol`-suffixed nodes when the keyword is itself a `tail_symbol`-style identifier.** Searching `"parent_id"` returned method nodes whose method names happen to contain `parent_id` as a substring (none did directly here), but more usefully, the `parent_id` field on those nodes WAS populated and visible in the result rows. So I could read `parent_id` values without a follow-up `node_full` call. This is actually a **win**, not a miss — flagging it as a discoverability note: subagents should know that `hylla_search_keyword` results carry enough field-projection to answer "what's the parent_id of nodes matching X" without a node_full follow-up.

Net: one real friction (1), one ergonomic edge-case (2), one positive observation (3).

---

## §10. Closing certificate

**Premises**:
- Current Hylla worktree `main/` at `github.com/evanmschultz/hylla@main` snapshot 4 is canonical.
- Hylla MCP is reading from the same artifact and returns ground-truth field values for ingested nodes.
- The three questions (ID-gen determinism, parent_id semantics, tail_symbol justification) are answerable from a combination of source-code reading and Hylla MCP grounding.

**Evidence**: every concrete claim cites file:line (verified via `cat` + `tail`+`head` slicing) OR a Hylla MCP node-ID with the observed field-value (verified via `hylla_node_full` and `hylla_search_keyword`). Negative claims (e.g. "tree-sitter is hardcoded to Go") back-checked by reading the actual `parser.SetLanguage` call site.

**Trace or cases**:
- ID-gen: read `ids.go` full file; traced through `service.go` `BuildBatch` to find every call site of `BuildID`; cross-checked against Hylla MCP returning real IDs for project / package / struct / function / method nodes.
- parent_id: read schema lines 19 + 100; read `service.go` containment-assignment logic at lines 351 (package) + 458-468 (block); read `storage.go` write-side at lines 435 + read-side at 807-849; cross-checked against MCP returning populated `parent_id` on every block / package row.
- tail_symbol: read `core/types.go` lines 117-132 for the derivation function; verified the derivation against 7 real (id, tail_symbol) pairs from MCP; confirmed `@index(term)` enables term-search via Context7-known DGraph semantics + the observable MCP `id_search_mode: "tail_symbol"` query mode.

**Conclusion**:
- ID-gen is deterministic but Go-shaped (the function is pure, but `Definition` and the `path.Join` separator are Go conventions). Verdict on dev claim: **partially right** — determinism YES, polyglot NO.
- parent_id is **containment**, not inbound-deps. The dev's concern is misdirected (or addresses an axis Hylla doesn't have). parent_id is partially redundant with `code.contains @reverse` but serves a distinct fast-lookup access pattern.
- tail_symbol is **derivable from id** via a pure function — the dev's "it's in the id" claim is correct — but the redundancy buys term-search index speed. Drop vs keep is a perf/storage tradeoff, not a correctness call.
- 7 polyglot-risk locations catalogued (§5).
- 3 recommendations (§6) with neutral option-sets; no decisions.
- 6 unknowns routed back to orch (§7).

**Unknowns** routed to §7 above. Orch decides assignment to SKETCH R3 vs deferred drops / sibling sub-drops.
