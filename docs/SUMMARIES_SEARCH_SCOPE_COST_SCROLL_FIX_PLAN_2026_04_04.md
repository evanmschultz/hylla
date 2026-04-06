# Summaries, Search, Scope, Cost, And Scroll Fix Plan

Date: 2026-04-04

Purpose:

- replace weak summary prompts with prompts that describe behavior, intent, and system role
- fix scope/search discoverability issues such as missing `Printer`
- fix structural containment so methods do not pollute package-level browsing and summaries
- improve node cost visibility
- remove the worst detail/scroll lag in the explorer
- hide raw embeddings in normal node detail

## Grounded Findings

### Methods Are Already Real Methods

- Tree-sitter parses methods distinctly and emits `BlockKindMethod`.
- Structural ingest stores methods with:
  - `block_kind = method`
  - `code_unit_kind = method`
  - `parent_id = receiver type`
  - `receiver_type_id = receiver type`
- Live Dgraph confirms this for `github.com/evanmschultz/laslig/Printer.renderStatusLineString`.

Conclusion:

- the system is not failing to identify methods
- the current problem is containment and presentation, not method detection

### Methods Are Double-Contained Today

- Structural ingest still adds every declaration to the package `code.contains` set.
- Methods are then also added to the receiver type `code.contains` set.

Current result:

- methods are children of their receiver type
- methods are also direct children of the package

Consequences:

- package summaries are noisier than they should be
- scope browsing is flatter than it should be
- type summaries cannot fully own method behavior

### MCP Search Already Supports Field Selection

- Keyword search can already target `summary`, `docstring`, and `content`.
- The TUI already has toggles for those fields.
- The current default is still:
  - `summary = false`
  - `docstring = true`
  - `content = true`

Conclusion:

- backend/MCP is already capable
- the main issues are poor defaults, lack of symbol-id search, and weak scope browsing UX

### Visibility And `internal/` State Already Exist But Are Not Searchable

- Blocks already store `visibility` as `public` or `private`.
- Blocks and packages already store `internal` booleans.
- Test state is already stored with `is_test`.
- Current MCP/TUI search surfaces do not expose filters for:
  - `visibility`
  - `internal`
  - `is_test`

Conclusion:

- the graph already has enough data to support public/private/internal/test filtering
- the missing work is query/search/TUI filter plumbing and sensible defaults
- current search/browse includes private and test nodes because there are no filters yet, not because the graph lacks the needed fields

### `Printer` Missing Is A Search And Scope UX Failure, Not A DB Miss

- `Printer` exists in Dgraph as a `struct` block.
- Searching/listing often surfaces methods/tests/examples before the actual struct.
- Scope rows currently surface low-signal metadata such as `structure` and sometimes generic `block`-style descriptions.

### Package Summaries Currently Include Too Much

- Package child context currently comes from package `code.contains`.
- Because methods are still package children, their summaries contribute directly.
- Test blocks also contribute unless they are separated by package shape.

Conclusion:

- normal package summaries should not take every descendant/test helper as equal input

### Current Prompts Are Too Weak

- All block templates are nearly identical.
- They over-emphasize “mention an identifier.”
- They under-specify:
  - what the code does
  - why it exists
  - runtime behavior
  - side effects
  - invariants
  - important algorithms or strategies
  - how the code fits the wider system

### Block Prompts Currently Double-Feed Docstrings

- Block prompts currently pass both:
  - `Content`, which usually includes the original doc comment in the source span
  - `Docstring`, as a separate prompt section
- That means block prompts often give the model the same doc-comment information twice.

Conclusion:

- block prompt inputs should be cleaned up so docstring context is not redundantly duplicated
- package/project prompts are less affected because they do not pass raw source content today

### Summary Repair Fallback Still Uses Separate Prompt Surface

- Summary repair still uses a separate fallback prompt/template path.
- That path currently lives in:
  - `resources/prompts/repair_summary.tmpl`
  - `resources/prompts/repair.go`
  - `internal/adapters/enrich/fantasy/client.go`

Conclusion:

- the prompt-refresh work must update the repair-summary path too, not only the primary block/package/project prompt builders
- repair wording should follow the same grounded summary rules so fallback summaries do not regress to older identifier-centric behavior

### Go Version And Dependency Versions Exist In Storage But Are Not Yet Prompt Context

- Projects store `go_version`.
- Packages store `deps_package_versions`.
- Blocks store:
  - `deps_third_party_versions`
  - `deps_stdlib_versions`
- Repo metadata stores:
  - `module_version`
  - `latest_tag`
  - `latest_release`
  - `git_describe`
  - README and top-level markdown docs
- Current enrichment input loading does not thread most of those version fields into prompt construction.

Conclusion:

- the data model is already close enough to support version-aware prompt context
- enrichment input loading and prompt builders still need explicit plumbing and some package/project aggregation
- package/project version context needs explicit enrichment-input contract changes, not only prompt-builder reads
- version-context changes must participate in digest/copy-forward invalidation so stale summaries are not reused after prompt-input changes
- stdlib doc extraction also needs to become toolchain-version-correct for the repo being ingested, not just the local machine toolchain

### Historical Lineage And Enrichment-Reuse Semantics Need To Be Explicit

- The current wording around digest invalidation and “copy-forward” is too easy to misread as in-place mutation or row duplication policy.
- Hylla’s historical model uses:
  - one stable logical node ID
  - multiple versioned rows/records/UIDs for that same ID across lineage intervals
- Historical correctness requires:
  - old rows remain valid for old version/snapshot intervals
  - current ingest writes target the row active for the current interval
  - old historical rows are not rewritten in place
- Structural lineage is what decides whether an old row closes and a successor row opens.
- Enrichment reuse only decides whether the current lineage row needs fresh summary generation or can reuse a prior enrichment payload.

Required clarification:

- do not describe enrichment reuse as “moving metadata forward” or “copying the node forward”
- in this plan, “copy-forward” means only:
  - reuse prior enrichment payload for the current lineage row when the effective summary input digest still matches
- it does not mean:
  - creating a duplicate logical ID
  - rewriting old historical rows
  - deciding lineage open/close behavior by itself
- if a node’s effective summary context changes because:
  - its own source/docstring changed, or
  - child summaries changed, or
  - dependency summaries/context changed, or
  - version/repo-doc/dependency-version context changed,
  then stale summary reuse must stop and the current lineage row must receive a newly computed summary
- this applies transitively upward:
  - block changes can force package summary changes
  - package changes can force project summary changes
  - those ancestor changes must preserve historical correctness for the same stable ID across lineage intervals

Conclusion:

- the plan must treat digest invalidation as enrichment-payload reuse invalidation, not as permission to mutate old rows in place
- the code/documentation wording should be tightened so “copy-forward” is renamed or clearly documented as enrichment payload reuse only
- implementation notes must stay aligned with snapshot-scoped writes to the current lineage row and explicit structural row close/open behavior

### Compatibility Metadata Shape Does Not Exist Yet

- `ArtifactMetadata` does not yet store:
  - declared compatibility version
  - effective analysis version
  - minimum compatible version found
  - structured compatibility issues
- project nodes also do not yet have a compatibility-issues map or equivalent persisted surface

Conclusion:

- the compatibility-version plan requires explicit metadata/schema/storage design work
- the first implementation needs to decide what is persisted at:
  - repo metadata only
  - project nodes only
  - or both, with different responsibility at each layer

### Cost Is Only Fully Rolled Up At Repo Metadata Today

- Repo metadata stores `llm_cost_summary`.
- Node detail can derive cost from `llm_calls`.
- Project/package/block nodes do not currently have a materialized stored node-level cost rollup.

### Scroll Lag Is Mostly Content Churn

- The explorer keeps building very large synthetic markdown bodies.
- Detail bodies can reach well over 100k characters.
- Bubble Tea/Bubbles are not the main problem.
- Glow also does full markdown rendering, but it works well because it renders a stable document and does not keep regenerating giant structured markdown bodies on ordinary view changes.

### Embeddings Should Not Render As Raw Vectors In Normal Detail

- Raw embeddings can still leak into normal detail because they remain in node payloads and are rendered as metadata/JSON.
- That creates both noise and lag.

## What The Summary Model Should Be

### General Summary Principles

All node summaries should optimize for:

- what this node is
- what it does
- why it exists
- how it fits into the system
- important behavior, invariants, and side effects
- important algorithms or strategies it uses
- notable dependencies only when they matter to understanding the node
- enough context to be useful for keyword search, vector search, and human comprehension without turning into filler

They should not optimize for:

- mechanically repeating identifiers
- restating obvious syntax
- listing raw metadata the graph already shows elsewhere
- adding low-signal filler or hedging text that does not improve understanding or retrieval quality

Identifiers should still appear when they materially improve clarity, but they should not be a hard requirement.

### Containment-Driven Summary Rollup

Recommended rollup model:

- package summary uses:
  - direct top-level package children only
  - direct package dependency summaries
  - repo/package docs
- struct/interface/type summary uses:
  - its own source/docstring
  - summaries of its child methods
  - selected related internal context where useful
- method summary uses:
  - its own source/docstring
  - receiver-type summary as explicit context
  - selected dependency/child summaries where useful
- project summary uses:
  - child package summaries
  - repo metadata
  - README and top-level markdown docs

This gives the desired behavior:

- method behavior rolls into struct summaries explicitly
- struct summaries then roll into package summaries indirectly
- package summaries are less cluttered

### Tests

Recommended behavior:

- keep tests in the graph
- keep `is_test`
- do not include test blocks in normal package summaries by default
- include test-only summaries only when:
  - the package is itself a test package, or
  - the package has no meaningful non-test children, or
  - we intentionally add a separate test-context surface later

### Visibility And Access Scope

Recommended search/browse behavior:

- default explorer search excludes private blocks
- default explorer search excludes test blocks unless test mode is enabled
- default explorer search includes public blocks in both normal and internal packages
- internal-package blocks should be user-filterable separately from visibility

Important distinction:

- `public/private` is identifier visibility
- `internal` is package-path accessibility
- both should be filterable independently

Recommended request-model shape:

- `visibility_mode`:
  - `public_only`
  - `include_private`
- `test_mode`:
  - `hide_tests`
  - `include_tests`
- `internal_mode`:
  - `include_internal`
  - `only_internal`
  - `exclude_internal`
- `id_search_mode`:
  - `tail_symbol`
  - `exact_full_id`

Behavior rule:

- when `test_mode = include_tests`, treat `visibility_mode` as `include_private`

## Updated Prompt Direction

The following are proposed replacement prompt texts. They are the target prompt shape for implementation.

### Shared Rules For All Summaries

- use only information present in the provided source, docstrings, summaries, metadata, and dependency context
- do not invent purpose, behavior, usage, invariants, or rationale that is not reasonably supported by the supplied context
- do not add filler such as “unknown,” “not applicable,” or “it is unclear why this exists”
- when context is limited, write the strongest grounded explanation supported by the available evidence without speculating

- explain what the node does in system terms
- explain why it exists when that is inferable from source or context
- mention important side effects, state changes, or invariants when relevant
- mention important dependencies only when they shape behavior
- mention identifiers only when they materially improve clarity
- avoid schema talk and raw metadata restatement
- write full but information-dense summaries
- include enough context to be useful, but do not add fluff, hedging, or generic filler just to make the summary longer

Shared wording to reuse across prompts:

> Use only the supplied context to explain what this node does, why it exists, and how it fits into the system. Use child and dependency context when it clarifies behavior, responsibilities, invariants, or strategy, but do not turn the summary into a list of children or dependencies. Mention identifiers only when they materially improve clarity. Never invent missing rationale or behavior, and never pad the summary with statements about missing information.

### `func`

Prompt goals:

- describe the operation the function performs
- identify important inputs/outputs and effects
- mention error behavior if relevant
- mention important algorithms, strategies, and external calls that shape the function’s behavior or system role

Exact prompt text:

> Use only the supplied source, docstrings, metadata, and dependency context to summarize what this function does, why it exists in this package, and how it contributes to the surrounding system. Explain important runtime behavior, side effects, error handling, inputs and outputs, and any important algorithm, strategy, or external call pattern that shapes its behavior or system role. Use supporting child or dependency context when it improves the explanation, but do not turn the summary into a list of calls or identifiers. Never invent rationale or behavior that is not grounded in the supplied context.

### `generic_func`

Prompt goals:

- same as `func`
- plus the role of the type parameters

Exact prompt text:

> Use only the supplied source, docstrings, metadata, and dependency context to summarize what this generic function does, why the generic form matters, and how it contributes to the surrounding system. Explain important behavior, constraints, side effects, type-parameter role, and any important algorithm, strategy, or external call pattern that shapes its behavior or system role. Never invent rationale or behavior that is not grounded in the supplied context.

### `method`

Prompt goals:

- explicitly anchor behavior to the receiver type
- explain how it changes, exposes, or enforces the receiver’s contract
- state whether it mutates receiver state
- inherit the same behavioral expectations as a function summary, then add receiver-specific meaning

Exact prompt text:

> Use the same behavioral expectations as a function summary, then anchor them to the receiver type. Using only the supplied source, docstrings, metadata, receiver context, and dependency context, summarize what this method does for its receiver type, what part of the receiver’s contract, lifecycle, or state management it implements, whether it mutates receiver state, and how it contributes to the receiver’s overall behavior. Include side effects, error handling, important algorithms, strategies, and external call patterns where relevant. Never invent rationale or behavior that is not grounded in the supplied context.

### `struct`

Prompt goals:

- describe the role of the type in the system
- surface invariants and major fields when relevant
- always use relevant child method summaries as supporting context
- incorporate method behavior into the type’s overall story rather than copying method summaries verbatim

Exact prompt text:

> Use only the supplied source, docstrings, metadata, child method summaries, and dependency context to summarize what this struct represents, why it exists, and how it is used in the system. Always use relevant child method summaries as supporting context so the summary explains the type’s responsibilities, invariants, important runtime role, and any meaningful strategy embodied by the type, rather than just listing fields or repeating method summaries. Public methods should usually shape the main story more strongly, but private methods should still influence the summary when they reveal important internal behavior or invariants. Never invent rationale or behavior that is not grounded in the supplied context.

### `interface`

Prompt goals:

- describe the contract/capability boundary
- explain how callers or implementations are expected to use it
- use dependency and surrounding context when it clarifies why the abstraction exists
- this context is limited to supplied source-side context, not reverse-usage/caller graphs

Exact prompt text:

> Use only the supplied source, docstrings, metadata, dependency context, and surrounding summaries to summarize the capability or contract this interface defines, what role it plays in the system, and what important expectations, boundaries, or substitution points it establishes for implementers and callers. Explain why this abstraction exists when that can be reasonably inferred from the supplied context, and how other code is expected to rely on it. Never invent rationale or behavior that is not grounded in the supplied context.

### `type_alias`

Prompt goals:

- explain the semantic meaning of the alias
- explain why a named alias exists at all using only the supplied context

Exact prompt text:

> Use only the supplied source, docstrings, metadata, and dependency context to summarize what this named type or alias represents in the domain, why it exists instead of using the underlying type directly, and any important behavior, semantic meaning, or usage expectations attached to it. Explain what role the alias plays in making the surrounding code clearer, safer, or more expressive, but do not invent unsupported rationale and do not add filler about missing information.

### `generic_type`

Prompt goals:

- describe the type’s role
- explain why generic parameters matter
- include important child methods if present

Exact prompt text:

> Use only the supplied source, docstrings, metadata, child method summaries, and dependency context to summarize what this generic type represents, why the generic shape matters, and what responsibilities, invariants, or important behavior it has, including relevant child methods. Explain what the type parameters enable and why this type exists in the system without inventing unsupported rationale.

### `const`

Prompt goals:

- explain whether it is configuration, sentinel, enum member, protocol constant, etc.
- explain its semantic meaning and runtime or domain significance using only local context

Exact prompt text:

> Use only the supplied source, docstrings, metadata, and dependency context to summarize what this constant represents, why it exists, and how it influences runtime behavior, configuration, protocol handling, or domain semantics. Focus on meaning and effect, not just literal value restatement, and do not speculate about downstream usage that is not supported by the supplied context.

### `var`

Prompt goals:

- explain mutable/global role if any
- explain significance and any visible initialization or shared-state behavior using only available context

Exact prompt text:

> Use only the supplied source, docstrings, metadata, and dependency context to summarize what this variable stores or controls, why it exists, whether it is mutable shared state, and what important runtime behavior or configuration significance is evident from the supplied context. Explain why it matters in the system rather than merely restating its name or declaration shape, and do not speculate about lifecycle details that are not supported by the context.

### `init`

Prompt goals:

- treat it as initialization behavior, not a callable API
- explain state/config registration side effects

Exact prompt text:

> Use only the supplied source, docstrings, metadata, and dependency context to summarize what initialization this block performs, what state, registration, or configuration it changes, and why that initialization matters to the package or process lifecycle. Treat it as initialization behavior, not as a callable API, unless the supplied context clearly shows a nonstandard pattern that materially changes how it should be understood. Never invent rationale or behavior that is not grounded in the supplied context.

### Package Summary

Prompt goals:

- describe the package’s responsibility and boundaries
- surface its major exported/runtime concepts
- include direct package dependencies only when they matter
- exclude test-only children by default
- use child and dependency context as support for a fuller understanding, not as a dump
- information that is already present in accurate docstrings may be reused when helpful, but the summary should expand and clarify using the broader supplied context rather than copy-paste

Exact prompt text:

> Use only the supplied package source context, docstrings, metadata, direct top-level child summaries, direct package dependency summaries, Go version context, and relevant dependency-version context to summarize this package’s responsibility, boundaries, and major runtime role in the system. Explain the most important exported or central types/functions, the key internal responsibilities they support, and the most important direct package dependencies or internal subsystems the package relies on. Use child and dependency context to build a fuller understanding of what the package is, what it does, why it exists, and how it works in general, but do not turn the summary into a dump of child items or dependencies. Ignore test-only children unless they are the primary meaningful context for the package.

### Project Summary

Prompt goals:

- describe the product/system, not a helper package
- anchor in README and top-level docs first
- use package summaries to describe subsystems
- use package summaries and repo docs to build fuller system context rather than itemizing packages
- information already present in accurate README/docstring text may be reused when helpful, but the summary should use broader repo and package context to deepen and clarify the explanation rather than copy-paste

Exact prompt text:

> Use only the supplied README, top-level project docs, project docstring, metadata, child package summaries, Go version context, and relevant dependency-version context to summarize this project as a product or system: what it is, what it does, why it exists, the major subsystems, workflows, or data flows it contains, and how the packages fit together. Prefer README and top-level project docs over project docstring text when they disagree. Use package summaries and repo docs to build a fuller understanding of what the project is, what it does, why it exists, and how it works in general, rather than itemizing packages or duplicating docstrings.

## Recommended Structural Changes

### Package Children

Recommended package `code.contains` policy:

- keep top-level functions, types, vars, consts, aliases, init blocks as package children
- do not keep methods as direct package children
- keep methods only as children of their receiver type

### Type Children

Recommended type-child policy:

- structs/interfaces/generic types can own methods
- those type summaries should incorporate method summaries explicitly

### Tests

Recommended test policy:

- keep test nodes in graph and search
- do not include them in package summary child context by default
- allow dedicated test grouping/filtering in scope view

## Search Fixes

### Backend / MCP

Already supported:

- keyword search fields can be limited to `summary`, `docstring`, and `content`

Needed improvements:

- add ID/name/tail-symbol search as a first-class search dimension
- make exact symbol name search easy for explorer users
- add end-to-end default filters for visibility/test/internal state instead of exposing every stored node by default
- add a real stored/searchable tail-symbol field and write-path support rather than treating this as query-only plumbing

Recommended ID search behavior:

- do not default keyword search to the full stable ID string
- instead index and search a derived tail-symbol field
- for Go blocks/types/packages this should prefer the segment after the last `/`
- examples:
  - `github.com/evanmschultz/laslig/Printer` -> `Printer`
  - `github.com/evanmschultz/laslig/Printer.renderStatusLineString` -> `Printer.renderStatusLineString`
  - package `github.com/evanmschultz/laslig` -> `laslig`
- keep exact full-ID search available as an explicit advanced mode, but not as the primary discovery path

Why:

- users search for `Printer`, not full repo-qualified IDs
- full IDs are noisy and harm ranking quality
- tail-symbol search complements summary/docstring/content search without replacing them

Implementation note:

- tail-symbol search is not just MCP/TUI request plumbing
- it requires:
  - a stored/searchable field in the graph
  - schema support
  - write-path population during ingest/activation
  - query-builder support

Recommended default search filters:

- `visibility = public`
- `is_test = false`
- `internal = include`

Why:

- excluding private by default matches normal discovery expectations
- excluding test by default keeps product search cleaner
- `internal` should stay included by default because it is real product code, just with narrower package accessibility

Advanced search toggles needed:

- include private
- include tests
- only internal
- exclude internal
- any visibility
- enable exact full-ID search

Test/private coupling rule:

- enabling test search should automatically widen visibility to include private results
- rationale: when someone is searching tests, they are usually investigating repository implementation details, not only public package-consumer surfaces
- once tests are included, private visibility filtering no longer adds much value and should be widened automatically

Concrete request-model direction:

- `visibility_mode`:
  - `public_only`
  - `include_private`
- `test_mode`:
  - `hide_tests`
  - `include_tests`
- `internal_mode`:
  - `include_internal`
  - `only_internal`
  - `exclude_internal`
- `id_search_mode`:
  - `tail_symbol`
  - `exact_full_id`

Behavior rule:

- when `test_mode = include_tests`, treat `visibility_mode` as `include_private`

Implementation notes:

- the new search axes must be carried through shared request/result model surfaces, not only query builders or TUI toggle state
- update MCP request structs, TUI request structs, and any row/view-model metadata needed for grouped scope filtering and search result rendering
- project rows do not currently carry `internal` or `is_test`; in this first slice, apply `internal_mode` and `test_mode` to block/package results and keep project rows eligible unless project metadata is explicitly expanded later

### TUI Defaults

Recommended default keyword fields:

- `summary = true`
- `docstring = true`
- `content = true`

Why:

- better retrieval from enriched context
- better natural-language discovery
- better match for what dogfooding users expect

Validated post-push MCP correction:

- direct MCP keyword search must follow the same artifact-scoped default semantics when callers omit `fields`
- when `artifact_ref` is present, omitted keyword fields must default to:
  - `summary`
  - `docstring`
  - `content`
- graph-wide searches without `artifact_ref` must keep the non-summary default because summary search still requires artifact metadata/enrichment context
- explicit caller-provided `fields` still win
- the implementation must make this scope-aware in shared MCP keyword defaulting code, not just in the TUI toggle layer

### Scope Panel Filter

Recommended behavior:

- `ctrl+f` while focused in the scope panel enters inline fuzzy filter mode
- filter input appears at the top of the scope panel
- while filtering:
  - list keys operate on the filter input, not on browse commands
  - `esc` exits filter mode and clears or preserves filter based on final UX choice

Implementation direction:

- reuse the existing fuzzy-matcher utility, not the log modal flow
- keep it local to the panel, not global/modal

## Scope Panel Grouping

Recommended rendering model:

- group by node type and block kind
- show counts per group
- sort groups in a stable meaningful order
- sort entries alphabetically inside groups

Example grouping:

- structs (2)
  - Printer
  - Spinner
- interfaces (1)
  - Renderer
- methods (12)
  - Printer.renderStatusLineString
- functions (9)
  - RenderMarkdown
- tests (18)
  - TestMarkdownPlain

Recommended additional type surface:

- keep `is_test` as the truth source
- add a rendered grouping/category for tests
- do not necessarily add a new persisted block kind unless needed for traversal semantics

Recommended group order:

- repo/project lineage
- packages
- structs
- interfaces
- type aliases
- generic types
- functions
- methods
- vars and consts
- tests
- everything else

Note on “all types we hold in the DB”:

- the type-oriented split above is specifically for type-like block declarations
- other persisted node families still get their own groups too:
  - repo/project lineage
  - packages
  - functions
  - methods
  - vars and consts
  - tests
- so this is not “only these four kinds exist”; it is “split the type-like declaration family instead of collapsing it into one generic `types` bucket”

Group membership should respect visibility/test filters:

- if private results are hidden, private-only groups should not render
- if tests are hidden, test groups should not render

Implementation note:

- scope row/view-models must carry `visibility`, `internal`, and `is_test` state so grouping and local filter interactions stay truthful without reconstructing that state from rendered text
- grouped scope rendering must operate on filtered structure rows, not on the raw structure dataset
- group headers/counts must be synthesized inside the scope browser list model rather than implied only by sorting
- structure rows should render their concise label without a redundant `structure` source tag
- block row labels inside scope browsing should use the final ID segment/tail symbol instead of the repo-relative slash path
- scope secondary metadata should stay concise and truthful:
  - keep the relative file path when present
  - keep the concrete structural kind
  - keep `internal` / `test` only when true
  - do not add redundant `tail ...` text when the title already uses the tail symbol or final ID segment
  - do not treat constructor/free-function parameter mentions as if they were structural children

Validated post-push MCP correction:

- block-level dependency metadata shown in `node.full` must reflect the block's own dependency surface, not package-wide import union state
- do not let block `deps_stdlib`, `deps_third_party`, or dependency-relation maps inherit unrelated package imports or test-only imports
- package-level import aggregation can still exist for package truth, but it must not be persisted as if it were block-local dependency metadata
- project-local direct block dependencies (`code.depends_on`, `depends_on_ids`, `dependency_relations_project`) must also be declaration-local and direct:
  - do not derive persisted project-local block deps from broad declaration-reference fanout
  - do not let interface calls fan out to concrete implementations or test doubles
  - do not let non-test prod blocks pick up `_test.go` helper declarations as direct deps
  - build project-local direct deps from declaration-local typed uses and map each use back to the owning top-level declaration/block for that definition
  - when a selector targets an interface method declared inside an interface type, normalize the direct dependency to the owning interface block if there is no standalone method block
  - the current structural builder loop that fans out from the file-set reference cache is not an acceptable end-state for direct block dependency truth and must be replaced for this slice
  - the persisted direct edge set must reflect only what the declaration itself uses, not every declaration that references the same symbol elsewhere in the workspace
- specifically, non-test blocks must not surface `testing` or third-party test helper imports in normal/raw `node.full` dependency metadata unless the block itself actually depends on them
- add regression coverage for a package that imports extra helpers only from test files so a non-test block remains clean
- do not stop at file-local import approximation; the intended end-state for this slice is declaration-local block dependency metadata derived from each declaration's own semantic usage surface
- the implementation should use the existing `go/packages` + `types.Info` load already present in structural ingest rather than adding a new `gopls` RPC dependency for declaration-local import ownership
- add regression coverage for declaration-local external usage that selector-only logic would miss, such as dot-imported symbols used inside one declaration but not its same-file siblings
- add regression coverage for project-local interface/test-double over-expansion:
  - a prod method that calls through an interface field should depend on the contract it actually names
  - that prod method should not acquire direct deps on concrete implementations or `_test.go` fake methods unless it directly uses them

## Cost Fix

Recommended near-term fix:

- keep repo metadata `llm_cost_summary` as stored aggregate truth
- add MCP-computed node cost summary from `llm.Call.target_ids`
- show node cost in project/package/block detail from that computed summary
- show run-level total cost clearly in ingest logs and history surfaces

Version/context additions needed for prompt quality:

- add Go version context to block, package, and project summary inputs
- treat Go version as the stdlib-version context shown to summaries, rather than dumping per-import stdlib version maps
- add direct third-party dependency version context for the relevant block/package/project scope
- keep dependency-version context scoped to direct dependencies that are actually relevant to the node being summarized
- do not widen dependency-version context to transitive dependencies by default
- do not dump every project dependency into every block prompt
- make stdlib doc lookup respect the effective Go toolchain/version for the repo instead of reading stdlib docs from the local machine toolchain unconditionally

Recommended long-term fix:

- materialize node-level cost rollups if read-time aggregation is too slow

Important accuracy caveat:

- the current `llm_calls` query path is capped, so read-time node-cost aggregation is lossy as written
- near-term computed node cost is acceptable only if we:
  - remove the lossy cap,
  - add paginated/complete aggregation,
  - or explicitly label the result as partial until persisted rollups land

Also needed:

- improve ingest log final output so each run clearly shows total estimated cost, broken down by summary vs embedding where possible
- show node cost detail as computed-at-read-time when stored per-node rollups do not exist yet

## Scroll And Lag Fix

Grounded conclusion from Glow/Bubbles:

- Glow is not magically incremental
- it renders markdown once into a stable document and scrolls that
- Hylla is slower because it keeps regenerating huge synthetic markdown bodies

Recommended fix:

- shrink normal detail bodies
- keep raw heavy sections out of normal mode
- only rebuild detail markdown when payload materially changes
- use a compact cache key such as a content hash rather than the full body string
- preserve viewport offset across harmless refreshes

## Embeddings Display

Recommended normal-mode behavior:

- do not render raw embedding arrays
- instead show:
  - `summary_embedding_present: true/false`
  - `content_embedding_present: true/false`
  - `docstring_embedding_present: true/false`
  - embedding dimensions when available

Recommended raw-mode behavior:

- raw vectors may remain available only in explicit raw/detail-debug mode
- embedding dimensions should remain visible there too

Implementation note:

- this requires an explicit caller-intent mode in the `node.full` request/response path
- central shaping should decide whether vectors are omitted or included
- normal-vs-raw detail intent must flow through request structs and cache keys, not only renderer branches
- cached `node.full` payloads must distinguish detail mode so raw payloads are not reused in normal detail or vice versa
- renderer-only hiding is not sufficient because other consumers would still receive noisy payloads

## Low-Value Summary Targets

For the first implementation pass:

- do not skip dedicated summaries for `const`, `var`, or `type_alias`
- optimize later only if dogfooding proves they are mostly wasteful

Future optimization path, if needed:

- trivial `const`/`var`/`type_alias` nodes could be passed upward as raw supporting context instead of receiving their own summary call
- that raw supporting context would need to include:
  - declaration content
  - docstring
  - external docs context
  - stdlib/third-party docs context
  - any existing child/dependency summaries when present

## Proposed Execution Order

1. Fix containment:
   - remove methods from direct package children
   - keep them under receiver types
   - exclude test-only blocks from package summary context by default
2. Replace summary prompts:
   - all block kinds
   - package
   - project
3. Fix search defaults and symbol discovery:
   - enable summary field by default
   - add id/tail-symbol search
4. Fix scope panel:
   - group by type/kind
   - add counts
   - add inline `ctrl+f` fuzzy filter
5. Fix normal detail rendering:
   - hide raw embeddings
   - reduce heavy metadata in normal mode
6. Fix cost visibility:
   - computed node-level cost summary
   - clearer run total in logs/history
7. Fix scroll/lag:
   - stop rebuilding giant detail bodies unnecessarily
   - hash-key cache
   - preserve offsets across harmless refreshes

## Expected Code Surfaces

Summary and enrichment prompt work:

- `internal/ingest/enrichment/service.go`
  - `buildContainerPrompt`
  - `buildPackagePrompt`
  - `buildProjectPrompt`
  - `appendSummaryFormat`
- `internal/core/enrichment.go`
- `internal/adapters/storage/dgraph/enrichment.go`
- `resources/prompts/blocks/*.tmpl`
- `resources/prompts/repair_summary.tmpl`
- `resources/prompts/repair.go`
- `internal/adapters/enrich/fantasy/client.go`
- `internal/ingest/poststructural/poststructural.go`
- `internal/ingest/enrichment/digest.go`
- `internal/ingest/enrichment/prompt_test.go`
- `internal/ingest/enrichment/digest_test.go`

Structural containment and test-context work:

- `internal/ingest/structural/service.go`
- `internal/ingest/structural/materialize.go`
- `internal/adapters/storage/dgraph/storage.go`
- `internal/adapters/storage/dgraph/activation.go`
- structural and roundtrip tests under:
  - `internal/ingest/structural/*test.go`
  - `internal/adapters/storage/dgraph/*roundtrip*test.go`

Visibility, internal, test, and search-filter plumbing:

- `internal/core/types.go`
- `internal/lang/go/files.go`
- `internal/cli/mcp_types.go`
- `internal/cli/mcp_tools.go`
- `internal/cli/mcp_search.go`
- `internal/cli/mcp_queries.go`
- `resources/schema/dgraph_v25.dql`
- ingest/storage write paths that persist the derived tail-symbol search field
- `internal/cli/tui/service.go`
- `internal/cli/tui_adapter.go`
- `internal/cli/tui/graph_explorer.go`
- `internal/cli/tui/chat.go`
- MCP public tool argument/schema declarations in `internal/cli/mcp_tools.go`
- search request/result structs in `internal/cli/mcp_types.go` and `internal/cli/tui/service.go`
- search adapters in `internal/cli/mcp_search.go` and `internal/cli/tui_adapter.go`
- row/view-model state needed for scope grouping/filtering in `internal/cli/tui/graph_explorer.go`
- search and TUI tests under:
  - `internal/cli/*search*test.go`
  - `internal/cli/tui/*test.go`

Node detail, cost, and embedding-shaping work:

- `internal/cli/mcp_tools.go`
  - `redactNodeFullResponse`
- `internal/cli/mcp_queries.go`
  - `buildNodeFullQuery`
- `internal/cli/tui/service.go`
  - `NodeFullRequest`
- `internal/cli/tui_adapter.go`
- `internal/cli/tui/graph_explorer.go`
  - `renderExplorerNodeFullSummary`
  - `explorerNodeMetadataTableMarkdown`
  - `explorerNodeAdditionalMetadataMarkdown`
  - `explorerNodeLLMCostMarkdown`
  - node detail cache-key / raw-vs-normal mode plumbing
- `internal/ingest/enrichment/service.go`
- `internal/ingest/embeddings/service.go`
- `internal/cli/ingest_metadata.go`

Scope grouping, inline filtering, and scroll-churn work:

- `internal/cli/tui/graph_explorer.go`
- `internal/cli/tui/chat.go`
- `internal/cli/tui/search_matcher.go`
- `internal/cli/tui/graph_explorer_test.go`
- `internal/cli/tui/app_test.go`

Go compatibility-version and toolchain-recovery work:

- `internal/ingest/structural/moduleinfo.go`
- `internal/ingest/structural/service.go`
- `internal/ingest/structural/stdlib_docs.go`
- `internal/adapters/lsp/gopls/cache.go`
- `internal/adapters/lsp/gopls/client.go`
- `internal/cli/inspect.go`
- `internal/cli/mcp_ingest.go`
- `internal/core/metadata.go`
- `internal/cli/ingest_metadata.go`
- `internal/adapters/storage/dgraph/storage.go`
- `internal/adapters/storage/dgraph/activation.go`
- `resources/schema/dgraph_v25.dql`
- compatibility and roundtrip tests under:
  - `internal/ingest/structural/*test.go`
  - `internal/adapters/lsp/gopls/*test.go`
  - `internal/adapters/storage/dgraph/*test.go`

Historical-lineage and enrichment-reuse wording/workflow work:

- `internal/ingest/poststructural/poststructural.go`
- `internal/ingest/enrichment/service.go`
- `internal/ingest/enrichment/digest.go`
- `internal/adapters/storage/dgraph/enrichment.go`
- `internal/adapters/storage/dgraph/storage.go`
- `internal/ingest/structural/metadata.go`
- tests covering snapshot-scoped writes, reuse invalidation, and historical row preservation under:
  - `internal/ingest/enrichment/*test.go`
  - `internal/adapters/storage/dgraph/*roundtrip*test.go`

Compatibility metadata/storage design work:

- define the persisted shape for:
  - declared compatibility version
  - effective analysis version
  - minimum compatible version found
  - structured compatibility issues/evidence/recommendations
- decide whether those fields live in:
  - repo metadata only
  - project nodes only
  - or both
- thread those surfaces through:
  - metadata load/save
  - MCP normalization
  - CLI/TUI detail rendering

## Refactor / Removal Targets

- remove package-level double-containment for methods in structural ingest instead of compensating around it in summary code
- avoid adding new one-off TUI-side filtering hacks when MCP/query-level filters should own the real behavior
- avoid leaving raw embedding vectors in normal `node.full` responses and then hiding them only in one renderer
- keep shared prompt instructions centralized rather than duplicating slightly different rule blocks across every prompt builder
- remove the old shared “mention an identifier” requirement and examples from `appendSummaryFormat`
- stop double-feeding docstrings into block prompts by passing the same comment text through both source content and a separate docstring section
- do not treat gopls env recovery alone as sufficient for stdlib doc correctness; `stdlib_docs.go` must change too
- stop using or at least sharply clarify misleading “copy-forward” wording where it sounds like row duplication or in-place historical mutation rather than enrichment payload reuse

## Remaining Small Implementation Choices

- whether the inline scope filter clears on `esc` or preserves the typed query until manually cleared
- exact visual placement and wording of visibility/test/internal/full-ID toggles in TUI, CLI, and MCP help text
- whether normal detail shows embedding dimensions inline in the metadata table or in a dedicated embedding-status section
- whether test grouping needs a dedicated visual header treatment beyond `is_test`-driven grouping

## Resolved Decisions

- methods should remain real `method` nodes
- methods should only be children of their receiver type, not also direct package children
- package summaries should exclude test children by default
- type summaries should explicitly absorb child method behavior
- package summaries should absorb type behavior indirectly through type summaries
- keyword search should search `summary`, `docstring`, and `content` by default once an artifact is selected
- tail-symbol ID search should be added as a separate discovery surface
- explorer search should exclude private results by default
- explorer search should exclude test results by default
- visibility, test, and internal should each get explicit filter controls
- enabling test visibility should automatically include private results
- exact full-ID search should also exist as an explicit search option
- scope panel should group rows by type/kind with counts and alphabetical ordering
- type groups should be split, not collapsed into one generic `types` group
- scope panel should support inline `ctrl+f` fuzzy filtering
- scope browsing must apply the same default visibility/test/internal semantics as explorer search instead of surfacing raw unfiltered structure rows
- scope row labels should show only the final slash segment because the enclosing scope header already carries the broader package/repo context
- scope rows should not show a redundant `structure` source tag in their secondary metadata line
- type-like rows with real owned children should still be descendable in scope browsing:
  - receiver-owned methods under structs / interfaces / named types / generic types should open with `]`
  - when node detail is already loaded and shows an empty `contains` set, `]` should remain a no-op for that selected type row instead of forcing an empty browse hop
  - package-level constructors like `NewService(cfg Config)` do not make `Config` descendable, because that is a parameter use, not a structural child
- normal detail should hide raw embeddings and show boolean presence/state plus dimensions
- repo metadata keeps stored aggregate cost truth
- node-level cost should be computed from `llm.Call.target_ids`
- ingest logs/history should show clear total run cost
- const, var, and type_alias should still get summaries in the first implementation pass
- summaries must use only supplied context and must not invent missing rationale or behavior
- test visibility should automatically widen visibility to include private results
- package/project summaries may reuse accurate README/docstring information, but should use broader context to deepen and clarify rather than copy-paste
- block prompts should not receive docstring content twice
- summary repair fallback must use the same grounded summary rules as the primary prompt refresh
- version-context additions must invalidate summary digests/copy-forward reuse when prompt inputs materially change
- “copy-forward” in this slice means enrichment payload reuse only; it does not by itself imply row duplication, metadata carry-forward, or historical row mutation
- structural lineage, not enrichment reuse, owns old-row close/new-row open behavior for the same stable ID
- stale summary reuse must stop whenever self/child/dependency/version-context inputs materially change
- ancestor recomputation must preserve historical correctness for the same stable ID across lineage intervals
- search request/result structs must carry `visibility_mode`, `test_mode`, `internal_mode`, and `id_search_mode` explicitly
- in this first slice, `internal_mode` and `test_mode` apply to block/package results; project rows remain eligible unless project metadata shape is explicitly expanded later
- normal vs raw node detail must be an explicit request/cache mode, not only renderer behavior or one-off response post-processing
- block dependency metadata must be declaration-local, not file-local or package-local:
  - package import aggregation remains package metadata only
  - block `deps_stdlib`, `deps_third_party`, and dependency-relation maps must come from the declaration's own semantic usage surface
  - sibling declarations in the same file must not inherit each other's imports
  - blank imports remain package-only, not block dependencies
  - the declaration-local import ownership pass should be derived from the existing structural-ingest `go/packages` / `types.Info` data, not a secondary `gopls` walk

## Roadmap Items For Later Planning

These are intentionally deferred from the first implementation slice and should move into a later roadmap/plan file when this slice is done.

- after the functional slice is stable, update the Docker-backed Dgraph test/runtime version from the current older v25.1.x path to the newest stable upstream Dgraph release, then run full-repo Mage verification as the final dependency/toolchain sweep for this slice
- revisit whether trivial `const` / `var` / `type_alias` nodes should eventually skip dedicated summaries
- revisit whether `type_alias` remains worth summarizing after extended dogfooding
- revisit prompt-template factoring for future prompt caching so shared stable prompt prefixes maximize cacheability without changing the model behavior now
- revisit later whether design-pattern language would ever add enough value to justify inclusion in summary prompts
- define a shared cross-language framework plus language-specific hardening for dependency-doc and version-accuracy checks so Hylla can:
  - resolve external docs against the correct runtime/toolchain/package versions
  - detect version/toolchain incompatibilities during ingest
  - log warnings and persist structured compatibility findings in metadata
  - surface minimum-version bump recommendations when the declared version is too old for what the code actually uses
  - continue toward the earliest compatible version that allows structural analysis to complete when that is safe and well-defined for the ecosystem

## Validation Checklist For This Slice

- `Printer` struct is discoverable by search and easy to find in scope browsing
- package rows do not show methods as direct top-level children
- struct detail/summaries reflect method behavior
- package summaries exclude same-package tests by default
- project summaries read like projects, not packages
- keyword search can search all three fields and can be constrained per field
- visibility/internal/test filters behave sensibly for project rows as well as block/package rows
- stale summaries are never reused when self/child/dependency/version-context inputs changed
- historical rows keep the old summaries for old intervals while current-lineage rows carry newly recomputed summaries
- scope groups show counts and stable ordering
- scope groups split the type family into concrete kind buckets instead of one generic `types` group
- scope browsing hides private results by default
- scope browsing hides test results by default
- scope browsing keeps internal results included by default unless the internal filter changes
- scope rows do not show the redundant `structure` tag
- scope row labels show the final segment instead of the repo-relative slash tail
- inline scope filter works without modal interference
- normal node detail does not dump raw embedding vectors
- raw vs normal node detail does not cross-contaminate cached payloads
- project/package/block detail shows node cost summary
- ingest logs show clear total run cost
- block dependency metadata does not inherit unrelated sibling/file/test imports
- summary repair fallback follows the refreshed summary rules
- version-context changes invalidate stale summary reuse when prompt inputs materially change
- scrolling large detail panes is materially smoother
