# Polyglot + GDD Design Notes — Input to SPEC + Plan Revision

**Status**: design-decisions document, authored 2026-05-12 by orch in HYLLA-NEXT-GDD-DISCUSSIONS session.
**Audience**: dev sign-off; planner subagent for the SPEC-revision drop (proposed DROP_5).
**Purpose**: capture ALL design decisions from the T1-T8 ultrathink discussion in one self-contained doc so a SPEC-revision drop can absorb them without re-litigating.
**Companion docs**: `SPEC.md` (the contract this revises), `PLAN.md` (the drop tree this informs), `hylla-planning/hylla-project.md` (the mission-level framing this aligns to).

This document does NOT itself amend SPEC.md. It is the **input** to a SPEC-revision drop that will. Every section names the SPEC §s to amend + the SPEC text proposal.

---

## Part I — Granularity model: 3-tier with token-count summary skip

### I.1 The 3 tiers

Replaces SPEC §6.2's current 6-monolithic-kind taxonomy with a tiered model where each kind is assigned a tier that controls its ingest/storage/enrichment behavior.

- **Tier 1 — Structural (always persisted, always summarized).** Symbol-level nodes that are the addressable units a human or agent acts on. Each gets full enrichment: LLM summary, embedding, concept-tag extraction, docs↔code edges.
- **Tier 2 — Analysis-substrate (persisted, NOT LLM-summarized).** Sub-symbol nodes enabling graph-traversal heuristics (memory-leak detection, resource-flow analysis, concurrency-bug detection). Persisted with structural relationships + concept-tag inheritance from parent tier-1 node. No dedicated LLM call.
- **Tier 3 — Opaque (lives inside parent's body_range, not separately persisted).** Loop counters, single-line expressions without resource semantics, syntactic noise. Searchable via the parent symbol's content axis but not its own node.

#### I.1.4 Content-duplication invariant (applies across all tiers)

When a child node is emitted (tier-2 promoted from inside a tier-1 parent, OR tier-1 doc child like DocstringBlock inside a Function), the child's text **also remains in the parent's content field**. Same text, two places. Intentional redundancy for queryability.

- **Parent contains everything**: a Function's content field = its entire `{ … }` body INCLUDING embedded docstrings, comments, loop bodies, allocation sites, resource acquisitions, function calls — every child node's text appears in the parent's content.
- **Children are addressable separately**: a LoopStatement tier-2 child has its own content field carrying just the loop's text. A DocstringBlock child has its own content field carrying just the docstring text. Same text as in parent's content; different node identity.
- **Loop-in-function analogy generalizes universally**: this is exactly the model dev framed in the GDD-discussions session. A `for { ... }` loop's text appears in both the parent Function's content AND the LoopStatement tier-2 child's content (when emitted). Same rule applies to docstrings, comments, allocations, resource acquisitions, match arms, async blocks, etc.
- **Why this is right**:
  - Search-everywhere works at parent level: `hylla.search "memory leak"` against `kind=Function` matches functions whose body OR docstring OR embedded constructs mention the concept.
  - Targeted search works at child level: `hylla.search "memory leak" kinds=[DocstringBlock]` returns only docstring matches.
  - Graph nav works in both directions via parent-child edges.
  - Concept-tag extraction can operate at the right granularity: prose-extraction LLM runs on DocstringBlock content; code-extraction runs on Function body content; both contribute concept-edges (one direct, one via the docstring child).
  - Token cost paid once during ingest (LLM call per node, not per duplicated text instance).
- **Storage cost trade-off**: same text appears at parent + child in DGraph string storage. Cheap byte cost; gained query simplicity (every node self-contained for search, no substring-extraction logic).
- **Doc-side generalizes too**: a Markdown Section's content includes its embedded CodeBlock text, Equation text, Citation text. Children carry their own. Same rule.

### I.2 Token-count summary skip rule

Replaces / extends SPEC §1.2.4.

- Default rule: nodes below **50 tokens** of content skip the LLM summary call.
- Configurable per consumer via `summary_token_floor` in consumer config (default 50; range 0-200).
- Tier-2 nodes are ALWAYS skip-summary regardless of token count (their value is structural, not semantic).
- Tier-1 nodes with content below the floor get **structural placeholder summary** (kind + signature + brief auto-text), but no LLM call.

### I.3 Polyglot block_kind catalog — hierarchical, open-per-adapter-drop

Replaces SPEC §6.2's monolithic 6-kind list with a hierarchical catalog. Each language adapter emits its language's relevant subset. Catalog is OPEN — per-language adapter drops add kinds as needed.

#### I.3.1 Code-side, Tier 1 (structural)

| Family | Kinds | Notes |
|---|---|---|
| Module-level | `Module`, `Package`, `Namespace` | One per source file at minimum |
| Imports | `Import`, `Use`, `Include`, `Require`, `From` | Language-flavored |
| Functions | `Function`, `Method`, `StaticMethod`, `ClassMethod`, `Constructor`, `Destructor`, `Lambda`, `Closure`, `AnonymousFunction`, `Getter`, `Setter` | `Method is-a Function` |
| Types | `Class`, `AbstractClass`, `Interface`, `Trait`, `Protocol`, `Struct`, `Enum`, `Union`, `TypeAlias`, `NewType`, `Record`, `TypeClass`, `Functor`, `Mixin`, `Generic`/`TypeParameter` | Cross-family `Abstraction` family for the Interface/Trait/Protocol cluster |
| Values | `Variable`, `Constant`, `Field`, `Property`, `InstanceVariable`, `ClassVariable` | Field is-a Variable scoped to a Type |
| ADT | `Variant`, `Constructor` (ADT case), `Pattern` | For Haskell/OCaml/Rust enum-like |
| Meta | `Macro`, `Template`, `Annotation`, `Decorator`, `Attribute` | Compile-time / declaration-time meta |
| Tests | `TestFunction`, `TestCase`, `Benchmark`, `Fixture`, `Setup`, `Teardown` | Discoverable via name pattern + annotations |
| Code-doc cross | `DocstringBlock`, `CommentBlock`, `LicenseHeader` | Tier-1 because prose content has summary value |

#### I.3.2 Code-side, Tier 2 (analysis-substrate)

| Family | Kinds | MVP? |
|---|---|---|
| Memory/resource | `Allocation`, `ResourceAcquisition`, `ResourceRelease` | **MVP** |
| Memory/resource (extended) | `StackAllocation`, `Move`, `Copy`, `Clone`, `Borrow`, `Deref`, `Drop` | Post-MVP |
| Control-flow significant | `EarlyReturn`, `Panic`/`Throw`, `Defer`/`Finally` | **MVP** |
| Control-flow extended | `Recover`/`Catch`, `Yield`, `IfBranch` | Post-MVP |
| Calls (selective) | `FunctionCall` (only for registered-interesting targets) | **MVP** |
| Pattern-match | `MatchArm`, `SwitchCase` | Post-MVP |
| Async | `Spawn` (goroutine/tokio-task/JS-promise/thread.start) | **MVP** |
| Async extended | `AsyncBlock`, `AwaitExpression` | Post-MVP |

**MVP tier-2 set rationale**: covers the dev's stated use cases (memory-leak detection, concurrency-bug heuristics) with the minimum kind set. Each post-MVP addition unlocks a new heuristic-analysis use case.

#### I.3.3 Document-side (separate from code-side; see Part II)

| Tier | Family | Kinds |
|---|---|---|
| Tier 1 | Structural | `Document`, `Section`, `Heading`, `Paragraph` (when content-heavy) |
| Tier 2 | Specialized | `Citation`, `Equation`, `Figure`, `Table`, `CodeBlock` (inside markdown) |
| Tier 1 (paper-specific) | Academic | `Theorem`, `Lemma`, `Proof`, `Definition`, `Corollary`, `Example`, `Remark`, `BibEntry` |
| Tier 1 (code-doc cross) | Project docs | `README`-Section, `CHANGELOG`-Entry, `API-Doc`-Function, `Tutorial`-Step, `RFC`-Section |
| Tier 3 (in-text) | | `InlineCode`, `Hyperlink`, `EmDash`, `Image-Inline` |

#### I.3.4 Cross-family hierarchical resolution

Kind queries resolve hierarchically. `kinds_allow=[Function]` matches `Function` AND all is-a-Function kinds (`Method`, `StaticMethod`, `Constructor`, etc.). `kinds_deny=[ResourceRelease]` denies `Drop` and `Close` and `Unlock` (all sub-kinds of ResourceRelease).

### I.4 Issues honestly named

- Storage cost grows ~10-20× for tier-2 ingestion (estimate, no measurement). DGraph handles this but ingest-time grows proportionally. Mitigated by tier-2's skip-LLM-summary rule (no per-tier-2-node LLM cost).
- Cross-function flow analysis (e.g. "does this `os.Open` reach a `Close` across function boundaries?") requires LSP + a flow-analysis pass. Tree-sitter alone gives the events; matching them requires more infrastructure. Plan for a heuristic-flow-analysis lane in post-MVP drops.
- Per-language LSP availability varies. Languages without LSPs fall back to grammar-walk (lower-precision references). This is named explicitly in the LSP shipping strategy (Part III).
- Tier-2 kind catalog grows open-ended as use cases expand. Each kind ADD is its own rebuild drop.

### I.5 SPEC sections to amend (Part I)

- **§6.2** — replace 6-kind monolithic list with the 3-tier hierarchical catalog from I.3.
- **§6.1** — add tier-2 emission contract: each adapter MAY emit tier-2 nodes; tier-2 nodes have `summary_required=false` flag.
- **§1.2.4** — add token-count summary-skip rule from I.2.

---

## Part II — Document-tier nodes (passage-tier is kind-discriminated, not language-discriminated)

### II.1 The conceptual fix

Replaces the implicit code-only framing in current SPEC §6.2.

Per hylla-project.md lines 105-117, the **passage tier is kind-discriminated**: a code Function and a paper Paragraph are BOTH passage-tier nodes; they differ on `kind`, not on tier.

Document-tier nodes (Section, Paragraph, Equation, Figure, Citation, Footnote, etc.) are first-class passage-tier nodes with their own 3-tier model (see I.3.3 above).

### II.2 Dynamic MCP kind-filtering — the load-bearing decision

Replaces / extends SPEC §3.1.3 (5-axis tuple) and §1.1.7 (token-efficiency-by-construction).

Per-spawn config tuple's `scope_binding` axis MUST include the following sub-axes:

- `kinds_allow` (list of kinds) — only nodes of these kinds appear in MCP responses.
- `kinds_deny` (list of kinds) — nodes of these kinds NEVER appear.
- `language_allow` (list of language tags) — only nodes from these languages appear (`go`, `python`, `markdown`, etc.).
- `language_deny` (list of language tags) — nodes from these languages NEVER appear.

Behavioral rules:

- **Empty allow + empty deny = unrestricted.**
- **Allow + deny both populated**: allow restricts the set; deny excludes from that set.
- **Hierarchical kind resolution**: `kinds_allow=[Function]` includes all sub-kinds.
- **Tools/list contract**: disallowed kinds never appear in advertised tool schemas. A doc-only agent never sees `kind=Class` in `hylla.search` parameter docs.
- **Search-result contract**: disallowed kinds never appear in result lists. Filtered server-side, not consumer-side.
- **Graph-nav contract**: disallowed kinds are invisible from traversal — `graph_nav` skips them as if they don't exist. Edges that pass through a disallowed-kind node are "tunneled" (traversal continues past, hiding the intermediate).

### II.3 SPEC sections to amend (Part II)

- **§3.1.3** — expand the 5-axis tuple's `scope_binding` description to enumerate `kinds_allow` / `kinds_deny` / `language_allow` / `language_deny` sub-axes.
- **§1.1.7** — add explicit kind-filter rule to the token-efficient-construction invariant.
- **§6.2** — catalog separation (code-side vs doc-side) so the catalog is navigable.

---

## Part III — Languages, LSP shipping reality, polyglot scope

### III.1 Target language set

**MVP (12 languages)**: Go, TypeScript, JavaScript, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby.

**Post-MVP increment set (8 more)**: PHP, Scala, Elixir, Bash, Lua, Dart, Zig, Haskell.

**Always-supported regardless of language**: Markdown, HTML, JSON, YAML, TOML, SQL, plain text. These ride the doc-adapter framework, not the language-adapter framework.

**Rationale for MVP set**: covers ~95% of production code volume across the open-source ecosystem. JVM coverage via Java + Kotlin (Scala post-MVP). .NET via C#. Apple via Swift. Systems via C/C++/Rust. Scripting via Python/Ruby. Web via TS/JS.

### III.2 LSP shipping reality — honest framing

We **cannot** fully bundle all LSPs in a single Go binary without violating the single-static-binary tenet (hylla-project.md:122). Realistic 3-tier LSP shipping strategy:

#### III.2.1 Tier A — Bundled in Go binary

| LSP | Why bundleable |
|---|---|
| gopls | Pure Go, ~30MB stripped |

Tier A is currently 1 LSP (gopls). Other pure-Go LSPs added if/when they exist.

#### III.2.2 Tier B — Hylla-managed install via `hylla install lsp:<name>`

Hylla fetches platform-appropriate binary to `~/.hylla/lsp/`, manages updates, spawns on demand.

| LSP | Size estimate | Why fetched |
|---|---|---|
| rust-analyzer | ~80MB per arch | Separate Rust binary |
| clangd | ~100MB per arch | LLVM-based |
| pyright | ~50MB + Node bundle | Node-based; we bundle Node |
| typescript-language-server | ~30MB + Node | Same |
| sourcekit-lsp | macOS only | Ships with Xcode normally |
| dotnet-lsp / omnisharp | ~150MB + .NET | Needs .NET runtime |
| jdtls (Java) | ~500MB + JDK | Heavy; consider system-LSP-only |
| kotlin-language-server | JVM | Same |
| solargraph (Ruby) | Ruby runtime | Same |
| intelephense (PHP) | PHP runtime | Same |

#### III.2.3 Tier C — System-LSP-if-present, grammar-walk-fallback

For LSPs too heavyweight to bundle (jdtls, omnisharp, JVM-langs, Ruby, PHP at scale), Hylla uses the user's system LSP if present (`which jdtls`); falls back to tree-sitter grammar-walk-only structural extraction otherwise.

### III.3 MVP shipping discipline

**Day-one Hylla works without ANY LSP installed.** Structural extraction (tier-1 nodes) is fully covered by tree-sitter parsing alone. LSP integration adds:

- Precise reference resolution (currently grammar-walk approximates).
- Type-aware concept extraction (LSP gives types; grammar walks don't).
- Refactoring primitives (rename, extract, inline) — needed only for future mode 3.

Each `hylla install lsp:<lang>` opts-in semantic precision for one language. No flag-day requirement.

### III.4 SPEC sections to amend (Part III)

- **§6.1** — add LSP-tier-A/B/C contract; clarify grammar-walk-fallback is the day-one default.
- **§6.5** — replace "initial language set" with the III.1 list.
- **NEW §6.8** — LSP shipping strategy (Tier A bundled / Tier B fetched / Tier C system-or-fallback).

---

## Part IV — Concept-extraction is LLM-driven with periodic re-review

### IV.1 What actually happens

Replaces the "auto-create" framing in SPEC §4.11.

Concept-edge production flow:

1. **LLM processes each tier-1 node during enrichment** (per SPEC §6.3's enrichment pipeline).
2. **LLM identifies concept references** in the block's summary + content + docstring.
3. **LLM emits candidate concept-edges** with model-reported confidence scores.
4. **Hylla persists those edges** with `algo_provenance=llm-concept-extraction@<model-id>@<prompt-version>` and `confidence=<model-score>`.
5. **Periodic re-review** re-runs the LLM on a sample of edges (drift detection), on changed nodes (cascade refresh), and on user-flagged edges.
6. **Human-curated overrides** land as separate edges with `algo_provenance=human-curated`, `confidence=1.0`. Conflicts between LLM and human-curated edges follow consumer-side policy (default: human-curated wins).

### IV.2 Bottom-up summarization cascade (the topological order)

Replaces / extends SPEC §6.3.

Code is structured as a DAG; summary build order is topological from leaves to root:

- **Level 0**: blocks with NO project-internal dependencies (only stdlib / external). E.g. a leaf utility function.
- **Level 1**: blocks whose ONLY internal deps are level-0 blocks.
- **Level N**: blocks whose deps include level (N-1) blocks but no level N+ blocks.
- **Project root**: summarizes last, after every dependent has its summary.

**Each parent's summary is informed by its already-summarized children.** The LLM has full bottom-up context when summarizing any node.

### IV.3 Merge cascade walks only ancestors

When block X (at level K) merges into live:

- **Ancestors regenerate summaries** (level K+1, K+2, ..., project root) because their children-summary inputs changed.
- **Children NEVER re-touched** — X's children are at level (K-1) and below, independent of X's content.
- **Concept-edges emit from the level they're "stated"**: when X's summary mentions concept C, the C-edge originates at X. Ancestors don't re-emit X's C-edge.
- **Cost bound**: O(depth × LLM-call-cost) per changed block. Depth ≤ ~6 typically (block → file → package → module → project).

### IV.4 Code-project docs ingest via the same pipeline

README.md / docs/*.md / CHANGELOG.md / CONTRIBUTING.md ingest via the markdown adapter (Part VI). Their sections + headings + paragraphs become passage-tier nodes per Part II. Same LLM extraction + same docs↔code edge production cross-links them to code symbols across all 12 MVP languages via shared `concept_id` (Part V's join key).

### IV.5 Cross-language docs↔code edges

A `README.md` mentioning "Convex optimization" produces concept-edges to a Python `def convex_relaxation()` AND a Go `func ConvexProject()` AND a Rust `fn convex_project()`. Same `concept_id`; cross-language join via concept tier per SPEC §4.10.

### IV.6 SPEC sections to amend (Part IV)

- **§4.11** — reframe "auto-create" prose with explicit LLM-driven flow + re-review cadence.
- **§4.1** — name the re-review version dimension explicitly (`algo_provenance=...@review-pass-N`).
- **§6.3** — add bottom-up topological order from IV.2 + merge-cascade ancestor-walk from IV.3 as explicit invariants.
- **§6.6** — name code-project docs (README/CHANGELOG/docs/*.md/CONTRIBUTING) as named scopes alongside research-paper artifacts.
- **NEW §4.X** — re-review cadence as a consumer-configurable lane (continuous / on-write / scheduled / disabled).

---

## Part V — Concept canonical-ID registry recommendation

### V.1 The recommendation: HYBRID Hylla-internal slug + alias table + optional external-ontology grounding

Closes the open question SPEC §4.10 left ("Hylla's concept registry assigns canonical IDs" — mechanism unspecified).

#### V.1.1 Primary `concept_id` = deterministic slug

Generated from canonical form. `"Convex Optimization"` → `convex-optimization`. Human-readable, debuggable, stable, no UUID opacity.

#### V.1.2 Alias table

Synonyms / spelling variants / abbreviations map to the canonical slug:

- `"convex opt"` → `convex-optimization`
- `"convex programming"` → `convex-optimization`
- `"CO"` (with disambiguating context) → `convex-optimization`

Aliases themselves are graph nodes (`kind=ConceptAlias`); the registry is queryable.

#### V.1.3 Optional external-ontology grounding

Concept nodes carry an `external_refs` map:

```
external_refs: {
  wikidata: "Q1234567",
  mesh: "D123456",
  acm_ccs: "10010147.10010178",
  arxiv_taxonomy: "math.OC",
}
```

Populated when a known mapping exists; NULL otherwise. **Hylla does NOT fetch from external ontologies at ingest** (too brittle, dependency-heavy). Consumers register mappings via `graph_edit.update_metadata`.

#### V.1.4 Cross-artifact join key

The Hylla slug (`concept_id`) is THE JOIN KEY. External refs are auxiliary navigation, NOT join keys.

#### V.1.5 Consumer-curatable

The concept registry IS a graph. `graph_edit.add_node(kind=Concept, slug=...)` lets a consumer add concepts. `graph_edit.add_edge(kind=concept-alias, source=alias-slug, target=canonical-slug)` registers aliases. Per-spawn capability tier gates who can add/edit.

### V.2 SPEC sections to amend (Part V)

- **§4.10** — fill in the canonical-ID mechanism with V.1's hybrid pattern.
- **§4.2** — add `slug`, `aliases`, `external_refs` to concept-node shape.

---

## Part VI — Doc adapters (markdown, HTML, others)

### VI.1 Doc file types to support

| Tier | Format | Extension | MVP? |
|---|---|---|---|
| Primary | Markdown | .md, .markdown | **MVP** |
| Primary | HTML | .html, .htm | **MVP** |
| Primary | reStructuredText | .rst | **MVP** |
| Primary | Plain text | .txt, .log | **MVP** |
| Secondary | AsciiDoc | .adoc | Post-MVP |
| Secondary | Org-mode | .org | Post-MVP |
| Secondary | LaTeX | .tex | Post-MVP |
| Mixed | Jupyter Notebook | .ipynb | Post-MVP |
| Preprocessing | PDF (→ Markdown) | .pdf | Deferred per SPEC §11.13 |

### VI.2 Research-spike drop recommended

**Before committing to per-format implementation**, run a research-spike drop. Planner researches:

- `tree-sitter-markdown` quality + maintenance status.
- `tree-sitter-html`, `tree-sitter-rst`, `tree-sitter-latex` availability + quality.
- `langchain-go` document loaders (do they fit Hylla's tier model?).
- `goldmark` (Go Markdown parser, no tree-sitter) pros/cons vs tree-sitter.
- ta's hand-rolled byte-walker pattern as **inspiration only** (NOT integration; never use ta directly).
- Output: per-format recommendation table.

### VI.3 Hierarchical-ID generation — ta-inspired, NOT ta-using

Pattern:

```
<artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>
```

Example:

```
github.com/me/foo@main/README.md/installation/quick-start/0
```

**Slugs derived from section headings**: `## Quick Start` → slug `quick-start`. Deterministic generation per heading title.

**Stability across renames** — adopt **stable-slug-on-first-encounter**:

1. At first ingest, cache the slug-from-title.
2. On subsequent ingest, if title changed, PREFER cached slug.
3. Emit `kind=section-rename` edge from old-title-slug to new-title-slug.
4. Aliases auto-create so old IDs still resolve.

### VI.4 Token-count-aware splitting

Configurable per consumer (default: 500 tokens per paragraph max).

Splitting strategy:

1. If a paragraph exceeds N tokens, split at **sentence boundary** (`. ` / `? ` / `! `).
2. If still too large, split at **clause boundary** (`, ` / `; `).
3. If still too large, split at **word boundary** (no clean break).
4. Each split is a sibling node under the parent section, indexed (`paragraph-0`, `paragraph-0-split-1`, etc.).

Token-count via the project's chosen tokenizer (likely `tiktoken-go` or similar; rebuild-drop decision).

### VI.5 NEVER USE `ta` DIRECTLY

Recorded as discipline: `ta` is one-way design study. No import, no dependency, no call from Hylla code. Patterns adopted (hierarchical Section.Path-style IDs, small Backend interface) are RE-IMPLEMENTED in Hylla, NOT bridged.

### VI.6 SPEC sections to amend (Part VI)

- **§6.6** — expand from "markdown only" framing to the doc-format table from VI.1.
- **§6.6** — name the research-spike drop as the implementation-strategy gate.
- **NEW §6.9** — hierarchical-ID generation pattern from VI.3.
- **NEW §6.10** — token-count-aware splitting from VI.4.
- **§6.6** — record the never-use-ta-directly discipline explicitly.

---

## Part VII — GDD orchestration: programmatic, three modes (mode 3 deferred)

### VII.1 Tillsyn-style programmatic flow — fully supported by MCP primitives

The canonical Tillsyn-style flow:

1. Tillsyn orchestrator → `shadow.copy(scope=affected-region)`.
2. Tillsyn planner-agent → `graph_edit.add_node(kind=PlanItem, ...)` + `graph_edit.update_metadata(target=existing-symbol, plan-note=...)`. Plan as graph mutations, NOT code edits.
3. Tillsyn orchestrator → `shadow.diff(scope=subtree)`.
4. Plan-QA agents dispatched per-slice. Each QA reads diff + emits `graph_edit.add_edge(kind=qa-verdict, target=plan-node, ...)`.
5. On plan-QA accept: Tillsyn dispatches builder agent with `file_write_mode=read-only-graph` (MVP mode 1) or `file_write_mode=shadow-metadata` (MVP mode 2). Builder reads shadow plan-metadata + writes actual code (mode 1) OR adds further graph mutations (mode 2 → mode 3 later).
6. Build-QA same pattern.
7. On build-QA accept: Tillsyn → `shadow.merge(shadow-id)`. Hylla promotes shadow to live with new `version_start`.
8. Cascade re-enrichment fires: every ancestor of merged nodes gets summary regenerated (Part IV's bottom-up walk).

### VII.2 Per-spawn 5-axis tuple is the per-agent gating mechanism

Tillsyn's `agents.toml` declares per-agent tuples. Hylla doesn't bake "planner"/"builder"/"qa" role names — primitives-not-policy per SPEC §1.1.4.

### VII.3 Three file-write modes — MVP ships modes 1 + 2 only

#### VII.3.1 Mode 1 — Read-only-graph (DEFAULT)

Agent reads via Hylla MCP, writes files via its own tools (Claude Code Edit/Write, Cursor, etc.), Hylla reingests on commit. Hylla isn't on the write path.

**Tuple value**: `file_write_mode=read-only-graph`.

**Infrastructure required in Hylla**: nothing beyond what already exists (parser + LSP for reads).

#### VII.3.2 Mode 2 — Shadow-metadata-only

Planner role. Agent calls `graph_edit.*` on a shadow to plan edits. No file touched. The shadow is a SPEC of intended changes.

**Tuple value**: `file_write_mode=shadow-metadata`.

**Infrastructure required in Hylla**: shadow-graph engine + `graph_edit.*` MCP tools. Already committed in SPEC §1.1.3.

#### VII.3.3 Mode 3 — Hylla-applied edits

**DEFERRED TO POST-DOGFOOD REFINEMENT.** Captured in Part VIII below for future planning. SPEC names mode 3 as a planned future axis so the per-spawn tuple's API doesn't need to change when mode 3 ships.

**Tuple value (future)**: `file_write_mode=hylla-applied` / `hylla-applied-with-tests`.

### VII.4 Hybrid summary lane

Default for MVP. Configurable per consumer via tuple sub-axis `summary_lane`:

- `hybrid` (DEFAULT) — agent writes `metadata.author_note` (short, ~200 char); ingest regenerates `metadata.summary` (canonical, used for embeddings).
- `pure-ingest` — agent skips author_note; ingest is the only source.
- `pure-agent` — agent writes summary; ingest skips regen (cost savings; quality risk).
- `disabled` — no summarization at all (structural-only ingest).

### VII.5 Test execution is NEVER Hylla's responsibility

**Hard invariant**: Hylla MUST NOT run tests as part of any ingest / shadow-merge / edit cycle. Test execution is the consumer's call (Tillsyn-style orchestrator decides when). Add to SPEC §1.1.X (new hard invariant).

### VII.6 Linter + formatter responsibility

#### VII.6.1 Tests: never Hylla (see VII.5)

#### VII.6.2 Formatters: Hylla concern, where available

- **Tier A (pure-Go formatters, bundled in Go binary)**: gofumpt (Go), `pelletier/go-toml/v2` round-trip (TOML), `encoding/json` round-trip (JSON).
- **Tier B (Hylla-fetcher-installed)**: prettier (JS/TS/CSS/HTML/Markdown), ruff (Python), rustfmt (Rust), clang-format (C/C++).
- **Tier C (system-formatter-if-present)**: everything else.
- **Behavior on missing formatter**: emit "needs formatting" marker; edit succeeds (file remains valid, just not formatted).

#### VII.6.3 Linters: hybrid Hylla-owned + user-configurable

- **Hylla-owned (always runs)**: parse-error detection (tree-sitter fails). An edit producing unparseable code is auto-rolled-back.
- **Optional, user-configurable per consumer**: golangci-lint, eslint, ruff-check, clippy, etc. Each consumer's settings file declares linter command per language; Hylla shells out post-edit; on linter failure, edit rolled-back OR marked draft per consumer policy.

### VII.7 SPEC sections to amend (Part VII)

- **§1.1.3** — add `file_write_mode` as a tuple sub-axis (under `capability_tier`).
- **§1.1.3** — name mode 3 as planned future axis.
- **§3.1.3** — expand 5-axis tuple to N-axis-open with `file_write_mode`, `summary_lane`, `summary_token_floor`, `kinds_allow`, `kinds_deny`, `language_allow`, `language_deny`, `algo_provenance_allowlist`, `algo_provenance_denylist`, `review_cadence` as registered sub-axes.
- **NEW §1.1.X** — "Hylla never runs tests" hard invariant.
- **NEW §6.X** — linter + formatter responsibility model.

---

## Part VIII — Mode 3 deferred plan (post-dogfooding refinement)

**Status**: held until post-MVP. Trigger for resumption: after Hylla dogfoods itself across enough cascade drops to have real benchmarks on agent-token-cost. If projected savings from mode 3 justify the editor-adapter work, ship it. If not, mode 3 stays deferred.

### VIII.1 Mode 3 semantics (when it ships)

Agent calls a structural-edit primitive — `graph_edit.add_method(target_type=EnrichmentMode, method_name=Parse, signature=...)`. Hylla's per-language adapter knows how to add a method to a type; edits the source file; runs the formatter; (optionally) runs the linter; returns success or error. Agent never wrote raw Go/Python/Rust.

### VIII.2 Mode 3 infrastructure (scope estimate)

Per-language editor adapter requires:

- **Structural-edit primitives** (~10-15 per language):
  - `add_import` / `remove_import`
  - `add_method` / `remove_method` / `modify_method_body` / `rename_method`
  - `add_field` / `remove_field` / `modify_field_type`
  - `add_function` / `remove_function`
  - `replace_body` / `insert_statement_at_line`
  - `add_type` / `remove_type`
  - `add_annotation` / `remove_annotation`
- **Formatter integration** per language (see VII.6.2).
- **Linter integration** per language (see VII.6.3).
- **Multi-edit atomicity**: agent calls `add_method(A)` then `modify_method(B)` and B references A. Atomicity across the multi-edit needs transactional semantics on the file write.
- **LSP integration for refactoring** (rename-across-files, extract-method, inline-function): per-language LSP integration; cost as in Part III.

**Estimate**: 6-12 months of work AFTER the rest of the rebuild lands, for the 12 MVP languages. Each language's editor adapter is its own drop.

### VIII.3 Why deferred

- Editor-adapter work is bigger than the rest of the rebuild combined.
- Modes 1 + 2 cover the GDD use case (Tillsyn-style flows work fully).
- Mode 3's value (agent token cost reduction) needs measurement against actual dogfood to justify; speculating without data risks 6-12 months of misallocated effort.

### VIII.4 What SPEC names now

Mode 3 is named in SPEC §1.1.3 + §3.1.3 as a planned future axis. Tuple's `file_write_mode` enum includes `hylla-applied` / `hylla-applied-with-tests` as future values. This preserves API compatibility — when mode 3 ships, no breaking change to the tuple shape.

---

## Part IX — Algorithm registry pluggability (deep explanation)

### IX.1 What SPEC §4.3 actually says

"The rebuild does not lock specific algorithms in the SPEC. The SPEC names the contract (edges + concept nodes + `algo_provenance` field) and the registry API. Consumers pick algorithms per edge-type."

In plain terms: SPEC commits to "every cross-artifact edge has an `algo_provenance` field naming which algorithm produced it." SPEC does NOT commit to "we will use embedding-cosine with model X version Y." That's a rebuild-drop choice.

### IX.2 Three load-bearing reasons this matters

#### IX.2.1 Per-domain customization

Biomedical concept-extraction works better with BioBERT-family models; code concept-extraction works better with code-aware embedders (CodeBERT, StarCoder embeddings); legal text works better with domain-tuned embedders. If SPEC locked one embedder, Hylla would be one-size-fits-all and lose on every specialized domain. Pluggability lets each consumer (or each ingest configuration) pick the embedder appropriate to its corpus.

#### IX.2.2 Replaceable algorithms = independent evaluation surface

Each algorithm version is `<algo-name>@<semver>` in `algo_provenance`. When a new embedder version ships, old edges keep `algo_provenance=embedding-cosine@v0.3.1`; new edges land as `embedding-cosine@v0.4.0`. Queries can filter "only edges from v0.4.0+" to evaluate the new version against the old. No big-bang re-ingest required; graph carries both algorithm-versions in parallel until retirement decision.

#### IX.2.3 Trust-tier filtering by algo_provenance

A consumer that only trusts human-curated edges sets `confidence_threshold=1.0` AND `algo_provenance_allowlist=[human-curated]`. A consumer that trusts proven algorithms sets `algo_provenance_allowlist=[embedding-cosine@v0.4.0+, concept-tag-jaccard@v0.2.0+, human-curated]`. A research consumer evaluating a new extractor isolates `algo_provenance_allowlist=[experimental-extractor@v0.1.0]`.

### IX.3 Concrete examples per relation_kind

#### IX.3.1 Concept-shared between codebases

- Default candidate: `embedding-cosine@v0.x.y` with code-aware embedder (e.g. StarCoder-1.3B-embedding-tap@v1).
- Budget-conscious alternative: `concept-tag-jaccard@v0.x.y` (no embedder; keyword overlap on extracted concept tags).
- High-precision alternative: `llm-pairwise-relevance@v0.x.y` (slow + expensive; high-confidence edges with explanations).
- All three coexist via `algo_provenance`. Consumer picks per query.

#### IX.3.2 Analogous-to between concepts

- Default: `cross-domain-analogy-via-embedding-distance@v0.x.y`.
- Alternative: `human-curated-analogy-table@v0.x.y` (built from textbook analogies dataset).
- Alternative: `gpt5-analogy-prompt-v3@v0.x.y` (LLM-driven; gating + cost).

#### IX.3.3 Documents-edge auto-extraction

- Default: `docstring-mention-extraction@v0.x.y` (text-pattern match + concept-registry lookup).
- Alternative: `llm-doc-code-link@v0.x.y` (full LLM read of doc + code; emit linkage).
- Alternative: `compiler-trace-link@v0.x.y` (for languages where compiler verifies doc-claim against runtime behavior).

#### IX.3.4 Similarity-threshold per edge type

The threshold IS the algorithm parameter. `embedding-cosine@v0.4.0` might use threshold=0.78; `embedding-cosine@v0.4.0-strict` uses threshold=0.92. Same algorithm, different version, different precision/recall trade-off. Both coexist.

### IX.4 Algorithm registry storage

Each edge persists three algo fields:

- `algo_provenance` (string): `<algo-name>@<semver>` — e.g. `embedding-cosine@v0.4.0`.
- `algo_metadata` (JSON object, optional): algorithm-specific parameters — e.g. `{"embedder_model": "starcoder-1.3b", "threshold": 0.78, "context_window": 512}`.
- `algo_confidence` (float, 0.0-1.0): algorithm-emitted or human-curated.

Registry as a Hylla-internal package: `internal/algoregistry/`. Algorithms register via init() side-effect: name, semver, signature, default parameters. Lifecycle:

- Algorithm version bump = new entry.
- Old entry stays (immutable history).
- Deprecation = registry flag (`deprecated_at`, `replacement_version`). Queries can opt out of deprecated-algo edges.
- Replay semantics: persisted version + metadata mean an edge can be reproduced (run same algorithm + same parameters against same nodes) to verify or contest. This is the auditability property §1.1.6 + §4.13 require.

### IX.5 Why this is "primitives not policy" (SPEC §1.1.4)

- Hylla provides the registry + the `algo_provenance` field + the query-filter primitives.
- Consumers decide which algorithms to register + which to trust + which to expose to their agents.
- No Hylla code branches on algorithm identity ("if algo == X, do special thing") — registry is uniform; algorithms compete on `algo_provenance` + `confidence` + (consumer-side) trust policy.
- This is the architectural distinction from a closed knowledge-graph product like Wolfram Alpha (which curates one ontology + one extractor set as the product) vs Hylla (which provides the substrate; consumers compose the curation).

### IX.6 SPEC sections to amend (Part IX)

- **§4.3** — preserve current text; add IX.2 / IX.3 / IX.4 as expansion subsections clarifying the three load-bearing reasons + concrete examples + registry storage shape.

---

## Part X — Shadow-graph implementation: DGraph predicate-prefix-per-shadow

### X.1 The recommendation

DGraph predicate-prefix-per-shadow as the default shadow-graph implementation. Each shadow is a namespace prefix on DGraph predicates. Shadow.copy = allocate new prefix + duplicate predicates with new prefix. Shadow.merge = re-prefix back to canonical. Shadow.delete = drop predicates under prefix.

### X.2 Why

- Preserves DQL semantics within shadow (every query works inside shadow scope).
- Cheap shadow spawn (no DB instance creation).
- DGraph 25 designed for this multi-tenant pattern.
- Bulk-merge slowness acceptable for GDD merge use case (merges infrequent relative to reads).

### X.3 Caveat

**Validate at first shadow-impl drop.** Specifically check:

- Namespace-isolation correctness.
- Cross-namespace diff query performance.
- Merge atomicity.
- Namespace cleanup on shadow.delete.
- Concurrent-shadow-read+write perf characteristics.

### X.4 Fallback

If DGraph namespaces don't pass validation: application-layer overlay (lightweight; loses DQL inside shadow; diff/merge logic in Hylla code). NOT separate-DGraph-instance-per-shadow (heavy; doesn't scale).

### X.5 SPEC sections to amend (Part X)

- **NEW §1.1.X or §3.X** — shadow-graph implementation strategy declared as DGraph predicate-prefix; fallback to app-layer overlay if validation fails.

---

## Part XI — Updated open-questions list

Replaces my prior turn's §7 with decisions resolved + new opens surfaced.

### XI.1 Resolved by T1-T8 + this turn

- ~~Granularity floor~~ → 3-tier model + token-count summary skip (Part I).
- ~~Document-tier vs code-tier confusion~~ → kind-discriminated; doc-side catalog separate (Part II).
- ~~Concept canonical-ID mechanism~~ → hybrid slug + alias + optional external grounding (Part V).
- ~~Shadow implementation strategy~~ → DGraph predicate-prefix-per-shadow (Part X).
- ~~Re-review cadence~~ → configurable per consumer (Part IV.6).
- ~~File-write modes for MVP~~ → modes 1 + 2; mode 3 deferred (Part VII + VIII).
- ~~Summary-lane policy~~ → hybrid default; configurable (Part VII.4).
- ~~LSP shipping~~ → 3-tier strategy (Part III).
- ~~Tier-2 kinds prioritization~~ → MVP set + post-MVP incrementals (Part I.3.2).
- ~~Production-language set~~ → 12 MVP + 8 post-MVP (Part III.1).
- ~~Docstrings/comments separate from code body~~ → SEPARATE (Part I.5.2).
- ~~Bottom-up summarization cascade~~ → topological level 0 → N; merge walks ancestors only (Part IV.2-3).
- ~~"Auto" concept-extraction framing~~ → LLM-driven with re-review (Part IV).
- ~~Test execution responsibility~~ → never Hylla (Part VII.5).
- ~~Formatter responsibility~~ → 3-tier (bundled / fetched / system) (Part VII.6.2).
- ~~Linter responsibility~~ → hybrid (parse-error always; style-lint optional consumer-configurable) (Part VII.6.3).
- ~~Algorithm registry shape~~ → registry + provenance + metadata + confidence (Part IX).

### XI.2 Still open (rebuild-drop scope; not SPEC-locked)

- **Specific algorithm defaults per relation_kind** — each algorithm-shipping drop picks defaults at land time (concept-extraction model, similarity threshold, embedder model).
- **Markdown / HTML / other doc adapter implementation** — research-spike drop required (Part VI.2).
- **Hierarchical-ID stability strategy at edge cases** — what if multiple sections share a title? Disambiguate via index suffix (`quick-start-2`). Detailed handling at markdown-adapter drop.
- **Cross-domain hop ranking** — stays consumer-side per primitives-not-policy.
- **LSP-fetcher specific implementation** — which fetcher pattern (direct-binary-download vs package-manager-wrapper vs Hylla-managed Docker-like sandbox).
- **Sub-tier-2 granularity beyond memory/resource use case** — when (if ever) ship `Move`/`Copy`/`Clone`/`Borrow` etc.

### XI.3 New opens surfaced by this discussion

- **External-ontology grounding strategy** — should Hylla ship pre-populated Wikidata mappings for common concepts? Or stay strictly opt-in consumer-curated?
- **Hierarchical-kind taxonomy machinery** — how is the `Method is-a Function` relationship encoded + queried? Needs SPEC clause.
- **Re-review cadence sub-axis API** — exact shape of consumer config (`review_cadence={interval: "weekly", sample_rate: 0.1, ...}`).
- **`summary_token_floor` per-kind override** — should the floor differ by kind (DocstringBlock floor=0, Allocation floor=∞)? Probably yes; capture in SPEC.
- **Mode 3 trigger criteria** — what dogfood metrics justify shipping mode 3? Token-cost-per-feature-implementation threshold? Productivity benchmark?

---

## Part XII — Implementation sequencing recommendation

### XII.1 Proposed DROP_5 — SPEC revision (no Go code)

**Scope**: amend SPEC.md per the section list compiled below in XII.3. Single SKETCH → plan → build → QA cycle on a SPEC.md diff. No code.

**Justification**: every later structural-ingest drop (DROP_6+) will commit to a kind taxonomy + tier model + filter axes. Landing those in SPEC first means subsequent drops INHERIT them at planning time, not re-litigate.

**Estimated size**: ~500-1000 lines of SPEC.md changes. Bigger SKETCH than DROP_4; smaller than DROP_2 (which was the original SPEC author drop).

### XII.2 Proposed DROP_6+ ordering (after SPEC revision)

Each is a separate rebuild drop with its own SKETCH → plan → build → QA cycle:

1. **DROP_6 — `Logger` port** (small, foundational; needed by all subsequent subsystems).
2. **DROP_7 — `StoragePort` interface (no implementation)** (interface declaration; sets contract for DGraph adapter later).
3. **DROP_8 — Algorithm registry skeleton** (`internal/algoregistry/` package + interface + dummy registrations).
4. **DROP_9 — Markdown doc adapter research-spike** (planner-only drop; no Go code; output is recommendation table per VI.2).
5. **DROP_10 — Markdown doc adapter implementation** (per spike's recommendation).
6. **DROP_11 — Concept registry + canonical-ID mechanism** (per V.1).
7. **DROP_12 — Shadow-graph implementation (DGraph namespace prefix; validation drop)** (per X.1; validates the recommendation).
8. **DROP_13 — Go language adapter** (first language adapter; tier-1 only; grammar-walk references; no LSP integration yet).
9. **DROP_14 — `graph_edit.*` MCP tools (shadow scope)** (mode 2 GDD primitives).
10. **DROP_15 — `shadow.{copy,delete,diff,merge}` MCP tools**.
11. **DROP_16-22 — additional language adapters** (Python, TypeScript, Rust, Java, C/C++, etc.).
12. **DROP_23+ — LSP integrations per language** (Tier A: gopls in-binary; Tier B: fetcher; Tier C: system-or-fallback).
13. **DROP_24+ — tier-2 emissions per language** (Allocation / ResourceAcquisition / etc.).
14. **DROP_25+ — concept-extraction algorithm registrations** (default extractors per relation_kind).
15. **DROP_26+ — re-review cadence engine**.
16. **DROP_27+ — auth + cloud boundary (per SPEC §9)**.
17. **DROP_X — MVP RELEASE**.
18. **DROP_X+1+ — mode 3 (Hylla-applies-edits) — post-dogfood, only if metrics justify**.

This ordering is a starting point; actual sequencing depends on dep graph + dev priority.

### XII.3 Complete SPEC §s to amend in DROP_5

| SPEC § | Action | Source |
|---|---|---|
| **§1.1.X (NEW)** | Add "Hylla never runs tests" hard invariant | VII.5 |
| **§1.1.7** | Add explicit kind-filter rule to token-efficiency invariant | II.3 |
| **§1.2.4** | Add token-count summary-skip rule (`summary_token_floor`, default 50) | I.2 |
| **§3.1.3** | Expand 5-axis tuple to N-axis-open; register sub-axes: `file_write_mode`, `summary_lane`, `summary_token_floor`, `kinds_allow`, `kinds_deny`, `language_allow`, `language_deny`, `algo_provenance_allowlist`, `algo_provenance_denylist`, `review_cadence`, hierarchical kind resolution | II.2, IV.6, VII.3, VII.4, IX.2.3 |
| **§4.1** | Add `algo_metadata` JSON field; name re-review version dimension | IV.6, IX.4 |
| **§4.2** | Add `slug`, `aliases`, `external_refs` to concept-node shape | V.2 |
| **§4.3** | Add IX.2/IX.3/IX.4 as expansion subsections | IX.6 |
| **§4.10** | Fill in canonical-ID mechanism with hybrid pattern | V.2 |
| **§4.11** | Reframe "auto-create" as LLM-driven + re-review; name code-project docs (README/CHANGELOG/docs) | IV.6 |
| **§4.X (NEW)** | Re-review cadence as consumer-configurable lane | IV.6 |
| **§6.1** | Add LSP-tier-A/B/C contract; tier-2 emission contract | I.5, III.4 |
| **§6.2** | Replace 6-kind monolithic taxonomy with 3-tier hierarchical catalog (code-side + doc-side); add hierarchical-kind resolution machinery | I.3, I.5, II.3 |
| **§6.3** | Add bottom-up topological cascade order; merge-cascade walks ancestors only | IV.6 |
| **§6.5** | Replace "initial language set" with the 12 MVP + 8 post-MVP list | III.4 |
| **§6.6** | Expand to doc-format table; name research-spike drop; never-use-ta discipline | VI.6 |
| **§6.8 (NEW)** | LSP shipping strategy (Tier A/B/C) | III.4 |
| **§6.9 (NEW)** | Hierarchical-ID generation pattern | VI.6 |
| **§6.10 (NEW)** | Token-count-aware splitting | VI.6 |
| **§6.X (NEW)** | Linter + formatter responsibility model | VII.7 |
| **§1.1.3 + §3.1.3** | Add `file_write_mode` sub-axis; name mode 3 as planned future | VII.7, VIII.4 |
| **§3.X or §1.1.X (NEW)** | Shadow-graph implementation: DGraph predicate-prefix-per-shadow with app-layer fallback | X.5 |

---

## Part XIII — Summary of new SPEC tuple sub-axes

The §3.1.3 tuple grows from a fixed 5-axis to an open-registry of named sub-axes. MVP set:

| Sub-axis | Type | Default | Notes |
|---|---|---|---|
| `transport` | enum: `stdio` | `stdio` | Per §1.1.1; only stdio in rebuild |
| `tool_list` | list of tool names | (all) | Per §1.1.7 + §3.1.7 (schema rewriting strips bound params) |
| `scope_binding.kinds_allow` | list of kinds | (all) | Per Part II |
| `scope_binding.kinds_deny` | list of kinds | (none) | Per Part II |
| `scope_binding.language_allow` | list of langs | (all) | Per Part II |
| `scope_binding.language_deny` | list of langs | (none) | Per Part II |
| `scope_binding.artifact_allow` | list of artifact_refs | (all) | Existing |
| `scope_binding.branch` / `version` | str / int | (current) | Existing |
| `capability_tier.file_write_mode` | enum | `read-only-graph` | Per VII.3 |
| `capability_tier.summary_lane` | enum | `hybrid` | Per VII.4 |
| `capability_tier.summary_token_floor` | int | 50 | Per I.2 |
| `capability_tier.review_cadence` | object | (consumer-defined) | Per IV.6 |
| `trust.algo_provenance_allowlist` | list of algo refs | (all) | Per IX.2.3 |
| `trust.algo_provenance_denylist` | list of algo refs | (none) | Per IX.2.3 |
| `trust.confidence_threshold` | float | 0.0 | Per IX.2.3 |
| `shadow.access_mode` | enum: `none` / `read` / `write` | `none` | Per §1.1.3 |
| `shadow.id` | str (specific shadow) | (newly-spawned) | Per §1.1.3 |

Consumer's `agents.toml` (Tillsyn-style) declares per-agent tuples picking sub-axis values. Hylla doesn't bake role names — primitives-not-policy.

---

## Closing — what's NOT in this doc

- **SPEC.md actual diff**: produced by the DROP_5 SKETCH + plan + build cycle. This doc is the input.
- **Specific algorithm choices** (which embedder model, what threshold, etc.): rebuild-drop scope per IX.1.
- **PDF preprocessing**: deferred per SPEC §11.13.
- **HTTP+WS API**: dropped per SPEC §1.1.1 (stdio-only).
- **Authentication / cloud boundary**: scoped to SPEC §9, not revised here.

This doc IS the input to DROP_5 (SPEC revision). When DROP_5 closes, SPEC.md absorbs all the changes named in XII.3 and this doc can stay as the historical record of the design discussion that produced the revision.
