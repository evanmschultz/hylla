# Polyglot + GDD Design Notes — Input to SPEC + Plan Revision

**Status**: design-decisions document, authored 2026-05-12 by orch in HYLLA-NEXT-GDD-DISCUSSIONS session.
**Audience**: dev sign-off; planner subagent for the SPEC-revision drop (proposed DROP_5).
**Purpose**: capture ALL design decisions from the T1-T8 ultrathink discussion in one self-contained doc so a SPEC-revision drop can absorb them without re-litigating.
**Companion docs**: `SPEC.md` (the contract this revises), `PLAN.md` (absorbed into Part XII.2; file no longer exists in repo), `hylla-planning/hylla-project.md` (the mission-level framing this aligns to).

---

## Post-authoring decisions

Decisions recorded after this doc was authored; supersede or extend content below where noted.

**sec 1.1.20 — Hylla = deterministic provider; primitive = `debrief`; staged rename (DECIDED)**
Hylla is a deterministic knowledge-graph PROVIDER, not an agent harness. The MCP graph-pull primitive is called a **`debrief`** (plural `debriefs`); the term `skill` is reserved for the agent-harness layer (Tillsyn, Claude Code, etc.) and must NOT appear in Hylla MCP tool names. Staged rename in progress: internal package names → MCP wire names `hylla_skill_*` → `hylla_debrief_*` → config path keys → SPEC/doc references. Internal Go type names (`Recipe`, `RecipeClass`, etc.) are UNCHANGED by this rename — only MCP wire-layer identifiers and public doc references update.

**Q1 — Cross-domain concept groups: LLM-judged analogy, not slug-match (DECIDED)**
The killer feature — linking DISPARATE sources (code, papers, docs) via shared concept — uses LLM-judged analogy (Q1; ships in the first enrichment drop). Slug-match alone is insufficient for cross-domain links. Embeddings arrive later. Concept grouping is enforced via bottom-up hierarchical summaries grounded in ALL containment children (child-completeness gate; see Q2 and Part IV.2).

**Q2 — ONE global physical concept node per slug at corpus scope (DECIDED; supersedes sec 4.10 + sec 1.1.18)**
Concept identity = a single global physical graph store node per slug at corpus scope. There are no per-artifact concept rows. The slug is the identity key; alias and external-ref mechanisms remain as described in Part V. SPEC §4.10 and §1.1.18 to be updated in the next SPEC-revision drop to reflect this.

**No-mocks rule — real in-process embedded storage + real `bage` + real-data fixtures only (TIGHTENED)**
Hylla tests use real in-process embedded turso/libsql storage, real `bage` integration, and real-data fixtures. No in-memory mock or fake test doubles. A "fake" is allowed ONLY as a real-data provider (e.g. a stub that serves fixture data read from disk, not synthetic values). The `FakeAlgorithmRegistry` pattern in DROP_10 is subject to this rule (see Part XII.2). LLM seam: Ollama + Haiku opt-in for tests that require a live model; never a fake model.

**Bage reality — 20 grammars + text fallback, not 21 languages; PHP/Swift/Kotlin absent (TIGHTENED)**
`bage` ships 20 tree-sitter grammar bindings plus a plain-text fallback, NOT 21 language grammars. PHP, Swift, and Kotlin have NO `bage` grammar and fall through to `LangText` (unstructured). Config and vulnerability surfaces yield ZERO `Outline`-decl nodes (they require per-surface CST walkers not yet implemented). CSS carries a known false-positive bug in `Outline`-decl extraction; exclude CSS from `Outline`-decl ingest until upstream fix. Grammar-binding drops for PHP, Swift, and Kotlin must be completed before claiming MVP coverage for those languages.

---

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
- **Storage cost trade-off**: same text appears at parent + child in graph store string storage. Cheap byte cost; gained query simplicity (every node self-contained for search, no substring-extraction logic).
- **Doc-side generalizes too**: a Markdown Section's content includes its embedded CodeBlock text, Equation text, Citation text. Children carry their own. Same rule.

### I.2 Summary-policy rules — token-count floor + in-code-prose skip + per-kind override

Replaces / extends SPEC §1.2.4. Three composable rules govern when the LLM summary call runs.

#### I.2.1 Token-count floor

- Default: nodes below **50 tokens** of content skip the LLM summary call.
- Configurable per consumer via `summary_policy.token_floor` (default 50; range 0-200).
- Tier-1 nodes with content below the floor get a structural placeholder summary (kind + signature + brief auto-text), no LLM call.

#### I.2.2 Skip-for-in-code-prose (DEFAULT)

In-code prose blocks (`DocstringBlock`, `CommentBlock`, `LicenseHeader`, `GoDoc-file-node`, equivalent Pydoc / Rustdoc / Javadoc blocks) **skip the LLM summary call by default**. Rationale: the prose IS already human-authored documentation; summarizing a summary is wasted cost. The content itself is the retrieval-and-embedding substrate.

- **Concept-tag extraction STILL runs** on these blocks (docs↔code edge auto-creation depends on it).
- **Embedding STILL runs** on these blocks (search-by-similarity depends on it; derives from existing prose content).
- **Configurable per consumer** via `summary_policy.in_code_prose ∈ {skip (default), generate, generate_if_token_count > N}`.

#### I.2.3 Tier-2 always skip-summary

Tier-2 nodes (Allocation / ResourceAcquisition / etc.) are ALWAYS skip-summary regardless of token count. Their value is structural, not semantic. Concept-tag inheritance from parent tier-1 node.

#### I.2.4 Per-kind override (consumer-configurable)

Consumer config can override any default per kind: `summary_policy.per_kind: { Section: yes, Paragraph: no, Citation: no, Theorem: yes, DocstringBlock: yes }`. Lets a research-paper consumer get Theorem-level summaries without bloating storage with Paragraph summaries; lets a Java-doc-heavy consumer opt-in to Javadoc summaries.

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

- Storage cost grows ~10-20× for tier-2 ingestion (estimate, no measurement). graph store handles this but ingest-time grows proportionally. Mitigated by tier-2's skip-LLM-summary rule (no per-tier-2-node LLM cost).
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

> **Bage reality constraint (post-authoring decision):** `bage` ships 20 tree-sitter grammar bindings plus a plain-text fallback — NOT 21 language grammars. PHP, Swift, and Kotlin are absent from `bage`'s grammar set and fall through to `LangText` (unstructured text treatment). Config and vulnerability surfaces (e.g. `Dockerfile`, `.env`, SARIF) yield ZERO `Outline`-decl nodes; they require per-surface CST walkers not present in `bage`. CSS carries a known false-positive bug in `Outline`-decl extraction — exclude CSS from `Outline`-decl ingest until the upstream fix lands. Grammar-binding drops for PHP, Swift, and Kotlin must be completed before claiming MVP coverage for those three languages; the MVP language-set claim above is aspirational pending those drops.

### III.2 LSP-required-from-day-one for graph creation

LSP integration is REQUIRED from the first language adapter, not deferred. Tree-sitter alone gives structural extraction within a file — names of functions, types, etc. — but cannot resolve:

- Cross-file reference resolution (does call `Foo()` resolve to `pkg/x.Foo` or `pkg/y.Foo`?).
- Cross-package dep edges (which symbols in package A reference symbols in package B?).
- Import-target resolution (TypeScript path aliases, Go vendoring, Python namespace packages).

These ARE the dep-graph edges. Without LSP-equivalent resolution, the dep graph is wrong. The current tree's dep-graph code does this inefficiently/uncleanly but the CONCEPT (LSP-resolved references drive the dep graph) is correct and must be in the rebuild from day one.

### III.3 LSP shipping — Hylla-distribution-bundled by default

The **Hylla DISTRIBUTION package** bundles LSPs alongside the Hylla binary. The Hylla GO BINARY itself stays single + static per hylla-project.md:122. LSP binaries are sibling files in the install package, fetched + bundled at distribution build time.

Distribution mechanism: brew / apt / pacman / scoop / Windows installer each pull "Hylla + bundled LSPs" as a single install. User runs `brew install hylla`; gets the Hylla binary AND gopls AND sourcekit-lsp AND typescript-language-server etc. in `~/.hylla/lsp/` (or platform equivalent). Hylla manages LSP lifecycle: spawn-on-demand per language, version updates via `hylla update lsp:*`, version-compatibility checking, sandbox-per-LSP for isolation.

#### III.3.1 Tier A — Hylla-distribution-bundled (by default)

Shipped in the brew/apt/etc. install package; user does nothing.

| LSP | Language | Note |
|---|---|---|
| gopls | Go | Pure Go; small (~30MB) |
| sourcekit-lsp | Swift | macOS-bundled with Xcode; Hylla bundle covers Linux/Windows |
| typescript-language-server | TS/JS | Node-bundled inside Hylla install package |
| html-language-server | HTML | Same Node bundle |
| css-language-server | CSS | Same Node bundle |
| ruff (LSP mode) | Python | Rust binary; small |
| rust-analyzer | Rust | ~80MB per arch; bundled if distribution size tolerates |
| clangd | C / C++ | ~100MB per arch; bundled if distribution size tolerates |

Plus formatters (gofumpt, prettier, ruff, rustfmt, clang-format) shipped same pattern.

#### III.3.2 Tier B — Hylla-fetcher-installed on-demand

`hylla install lsp:<name>` fetches platform-appropriate binary. For LSPs too heavy for default-bundle (JDK / .NET / Ruby / PHP runtime needs).

| LSP | Language | Why on-demand |
|---|---|---|
| jdtls | Java | JDK bundle (~500MB) |
| omnisharp / dotnet-lsp | C# | .NET runtime (~150MB+) |
| kotlin-language-server | Kotlin | JVM |
| solargraph | Ruby | Ruby runtime |
| intelephense | PHP | PHP runtime |

#### III.3.3 Tier C — System-LSP-if-present, grammar-walk fallback

For niche / outdated LSPs Hylla doesn't manage. Hylla uses what's on $PATH; falls back to grammar-walk (lower-precision cross-file resolution) if absent. Tree-sitter still provides structural extraction.

### III.4 MVP shipping discipline

Day-one Hylla install delivers Tier-A LSPs ready to use. Cross-file dep-graph correctness is available out-of-box for the bundled languages (Go, Swift, TS/JS, HTML, CSS, Python, Rust, C/C++). Tier-B LSPs (JVM languages, .NET, Ruby, PHP) require user opt-in via `hylla install lsp:<lang>`. Tier-C language coverage relies on user-managed system LSPs.

Distribution-size note: the Hylla install package will be 200MB-1GB depending on which Tier-A LSPs ship by default. Acceptable given the alternative (user manually installs 10+ LSPs to use Hylla).

### III.5 SPEC sections to amend (Part III)

- **§6.1** — add LSP-required-from-day-one invariant; add LSP-tier-A/B/C contract for shipping.
- **§6.5** — replace "initial language set" with the III.1 list.
- **NEW §6.8** — LSP shipping strategy (Tier A Hylla-distribution-bundled by default / Tier B Hylla-fetcher-installed on-demand / Tier C system-LSP-or-grammar-walk-fallback). Hylla DISTRIBUTION bundles LSPs; Hylla GO BINARY stays single-static.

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

### IV.4b Doc-file summary lane — configurable summary vs concept-extraction-only

Open design question dev surfaced: when ingesting a Markdown / HTML / RST doc file, do we run LLM summary on its passage nodes (Section, Paragraph), or do we only run LLM-as-concept-extractor (emit concept-edges, no separate summary string)?

- **Default for MVP**: hybrid — summary on `kind=Section` (chapter-level, long-form), skip on `kind=Paragraph` and below (terse units). Concept-extraction runs everywhere regardless.
- **Per-consumer configurable** via `summary_policy.doc_files ∈ {summary_long_only (default), summary_all, concept_extraction_only, disabled}`.
- **Per-kind override** in consumer config (composable with I.2.4): `summary_policy.per_kind: { Section: yes, Paragraph: no, Citation: no, Theorem: yes }`. Lets a research-paper consumer get Theorem-level summaries without Paragraph noise.
- **Relationship to EnrichmentMode (SPEC §3.1.5)**: EnrichmentMode is artifact-level coarse; `summary_policy.*` is finer-grain per-kind. They compose. `enrichment_mode=full_enrichment` + `summary_policy.in_code_prose=skip` + `summary_policy.doc_files=summary_long_only` = structural + embeddings + concept-extraction + summaries on the configured kinds only.

### IV.5 Cross-language docs↔code edges

A `README.md` mentioning "Convex optimization" produces concept-edges to a Python `def convex_relaxation()` AND a Go `func ConvexProject()` AND a Rust `fn convex_project()`. Same `concept_id`; shared via a single global concept node (per Q2 — ONE physical graph store node per slug, corpus scope; SPEC sec 4.10 to be updated).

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

> **Q2 DECIDED (post-authoring):** Concept identity = ONE global physical graph store node per slug at corpus scope. There are no per-artifact concept rows; the "per-artifact-rows" framing in earlier drafts is superseded. The slug remains the identity key; the alias/external-ref mechanism described in V.1.2–V.1.3 stays. SPEC §4.10 and §1.1.18 to be updated in the next SPEC-revision drop to reflect this.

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

Registry shape (hexagonal): the `AlgorithmRegistry` port interface lives at `internal/ports/algorithm.go` (flat-structure convention; matches the `StoragePort` precedent at `internal/ports/storage.go`). The first concrete in-memory adapter lands at `internal/adapters/algoregistry/` in a future drop (post-DROP_10). Algorithms register via the concrete adapter's `Register(ctx, algo)` call — the adapter MAY internally use Go `init()` side-effect for ergonomic self-registration once concrete algorithms ship (DROP_29+); the port interface itself is init-free per hexagonal boundary discipline. Each registered algorithm self-describes via name, semver, output mode, model keypath (LLM modes only), and default parameters. Lifecycle:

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

## Part X — Shadow-graph implementation: graph store predicate-prefix-per-shadow

### X.1 The recommendation

graph store predicate-prefix-per-shadow as the default shadow-graph implementation. Each shadow is a namespace prefix on graph store predicates. Shadow.copy = allocate new prefix + duplicate predicates with new prefix. Shadow.merge = re-prefix back to canonical. Shadow.delete = drop predicates under prefix.

### X.2 Why

- Preserves DQL semantics within shadow (every query works inside shadow scope).
- Cheap shadow spawn (no DB instance creation).
- graph store 25 designed for this predicate-namespace pattern.
- Bulk-merge slowness acceptable for GDD merge use case (merges infrequent relative to reads).

### X.3 Caveat

**Validate at first shadow-impl drop.** Specifically check:

- Namespace-isolation correctness.
- Cross-namespace diff query performance.
- Merge atomicity.
- Namespace cleanup on shadow.delete.
- Concurrent-shadow-read+write perf characteristics.

### X.4 Fallback

If graph store namespaces don't pass validation: application-layer overlay (lightweight; loses DQL inside shadow; diff/merge logic in Hylla code). NOT separate-graph store-instance-per-shadow (heavy; doesn't scale).

### X.5 SPEC sections to amend (Part X)

- **NEW §1.1.X or §3.X** — shadow-graph implementation strategy declared as graph store predicate-prefix; fallback to app-layer overlay if validation fails.

---

## Part XI — Open-questions list

### XI.1 Still open (rebuild-drop scope; not SPEC-locked)

- **Specific algorithm defaults per relation_kind** — each algorithm-shipping drop picks defaults at land time (concept-extraction model, similarity threshold, embedder model).
- **Markdown / HTML / other doc adapter implementation** — research-spike drop required (Part VI.2).
- **Hierarchical-ID stability strategy at edge cases** — what if multiple sections share a title? Disambiguate via index suffix (`quick-start-2`). Detailed handling at markdown-adapter drop.
- **Cross-domain hop ranking** — stays consumer-side per primitives-not-policy.
- **LSP-fetcher specific implementation** — which fetcher pattern (direct-binary-download vs package-manager-wrapper vs Hylla-managed Docker-like sandbox).
- **Sub-tier-2 granularity beyond memory/resource use case** — when (if ever) ship `Move`/`Copy`/`Clone`/`Borrow` etc.
- **SPEC §10 drop sequence ≠ design notes XII.2 drop sequence.** SPEC §10 was authored at DROP_2 close (before this session's cascade-sequencing discussion). Design notes XII.2 supersedes for the rebuild drop tree (per the root PLAN.md session-start-reading pointer). Concrete divergence example surfaced in DROP_5.1.1 build-QA R1 falsification C1: SPEC §10.10 says DROP_13 = "TUI rebuild on hex boundary + lykta-styling (§8.1)" but design notes XII.2 says DROP_13 = "Markdown doc adapter (first kind-emitting drop)." A future SPEC-revision drop (or DROP_5.7 expansion if dev wants to expand DROP_5 container scope) should update SPEC §10 to match design notes XII.2 drop sequencing. Out of DROP_5.1 scope.
- **Electron → Wails sweep across docs (per dev direction 2026-05-12).** SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md updated this session for Hylla-specific Electron references → Wails. hylla-planning/ repo files (hylla-architecture.md, hylla-brand-surfaces.md, hylla-project.md, lykta-project.md, README.md, stil-mobile-chrome.md, stil-project.md) need same sweep for Hylla-specific Electron references. Tillsyn Electron references stay alone (Tillsyn's own architecture). stil-solid/main/README.md (separate repo) "Hylla Electron" → "Hylla Wails desktop". Cleanup scope: out-of-DROP_5; tracked here so the SPEC-revision-after-DROP_5 drop (DROP_5b) or a dedicated doc-cleanup drop sweeps everything in one pass.
- **ro-vim → hylla-vim rename** (decided in hylla-architecture.md §6.7, never executed). Lands in DROP_7F per Part XVI.5. Includes: GitHub repo rename, README update, sibling reference cleanup across stil + hylla-planning + stil-solid + Hylla docs.
- **Hylla repo `.claude/settings.local.json` additionalDirectories** for FE agents working across stil + stil-solid + hylla-vim (post-rename). Setting:
  ```json
  {
    "additionalDirectories": [
      "/Users/evanschultz/Documents/Code/hylla/stil/main/",
      "/Users/evanschultz/Documents/Code/hylla/stil-solid/main/",
      "/Users/evanschultz/Documents/Code/hylla/ro-vim/main/"
    ]
  }
  ```
  Add at DROP_6F start (or earlier if FE agents need parallel-repo access for hylla-vim rename / engine extraction).

### XI.2 New opens surfaced by this discussion

- **External-ontology grounding strategy** — should Hylla ship pre-populated Wikidata mappings for common concepts? Or stay strictly opt-in consumer-curated?
- **Hierarchical-kind taxonomy machinery** — how is the `Method is-a Function` relationship encoded + queried? Needs SPEC clause.
- **Re-review cadence sub-axis API** — exact shape of consumer config (`review_cadence={interval: "weekly", sample_rate: 0.1, ...}`).
- **`summary_token_floor` per-kind override** — should the floor differ by kind (DocstringBlock floor=0, Allocation floor=∞)? Probably yes; capture in SPEC.
- **Mode 3 trigger criteria** — what dogfood metrics justify shipping mode 3? Token-cost-per-feature-implementation threshold? Productivity benchmark?
- **Config-validation rule language** (post-MVP per XIV.7) — when validation lands, what rule language? Simple allowlist/denylist? Regex? CEL expressions? JSON-schema?
- **Config-validation per-layer semantics** (post-MVP per XIV.7) — can L6 per-spawn config violate L2 project-TOML constraints? Project-tier supersedes spawn-tier or vice-versa for safety-critical config keys?
- **L4.5 runtime-overrides activation** (post-MVP per XIV.5) — what dogfood signal triggers shipping the writable runtime-override layer? Hylla Wails desktop GUI driving config? Tillsyn-orchestrator-managed config?

---

## Part XII — Implementation sequencing recommendation

### XII.1 Proposed DROP_5 — SPEC revision (no Go code)

**Scope**: amend SPEC.md per the section list compiled below in XII.3. Single SKETCH → plan → build → QA cycle on a SPEC.md diff. No code.

**Justification**: every later structural-ingest drop (DROP_6+) will commit to a kind taxonomy + tier model + filter axes. Landing those in SPEC first means subsequent drops INHERIT them at planning time, not re-litigate.

**Estimated size**: ~500-1000 lines of SPEC.md changes. Bigger SKETCH than DROP_4; smaller than DROP_2 (which was the original SPEC author drop).

### XII.2 Proposed DROP_6+ ordering (after SPEC revision)

Each is a separate rebuild drop with its own SKETCH → plan → build → QA cycle. **Hard rule**: every language-adapter drop ships ALL TIERS (1+2+3) + LSP integration from day one. No "tier-1 only" / "no LSP yet" partial-shipping. LSP is required for cross-file dep-graph correctness.

#### Foundation layer (sequential, blocking)

1. **DROP_6 — `Logger` port (slog-backed)** (small, foundational; needed by all subsequent subsystems). Port shape: 4 log methods (Debug / Info / Warn / Error) + `With(keyvals ...any) Logger` for structured context propagation; setters moved to a `LoggerConfig` struct consumed at adapter construction (down from current tree's 10-method port at `main/internal/ports/logger.go`). Default adapter: `log/slog`-backed (stdlib; no Charm-log dependency). `NoOp` adapter for tests + quiet mode. **2-droplet split** per cohesion + ≤3-files/droplet soft rule: 6.1 port interface + NoOp adapter + tests; 6.2 slog adapter + tests (~270 LOC total across 5 files; 6.2 blocked by 6.1). TUIHandler / file-rotating handler / MCP-capture handler DEFERRED to their respective surface drops (TUI / ops / MCP service). Full port-shape detail in Part XV.
2. **DROP_7 — `StoragePort` interface (no implementation)** (interface declaration; sets contract for graph store adapter later).
3. **DROP_10 — Algorithm registry skeleton** (`AlgorithmRegistry` port interface at `internal/ports/algorithm.go` + DTOs + sentinel errors + table-driven unit tests (registry interface contract only; no in-memory fake doubles per no-mocks rule); first concrete in-memory adapter lands at `internal/adapters/algoregistry/` in a future drop; no algorithms registered yet).
4. **DROP_9 — Concept registry + canonical-ID mechanism** (per V.1).
5. **DROP_10 — Shadow-graph implementation (graph store predicate-prefix; validation drop)** (per X.1; validates the recommendation against graph store 25 namespaces).
6. **DROP_11 — graph store adapter (StoragePort concrete implementation)** (the actual persistence layer; required before any ingest drop).
7. **DROP_11.5 — Configuration cascade engine** (TOML parser for L0-L3; graph store mirror writer for L4; effective-config merger for L6; `hylla.config.show` + `hylla.config.reload` MCP tools per Part XIV).

#### Doc adapter layer (parallel after foundation)

7. **DROP_12 — Doc adapter research-spike** (planner-only drop; no Go code; output is per-format recommendation table per VI.2).
8. **DROP_13 — Markdown doc adapter** (per spike's recommendation; tier-1 doc nodes + tier-2 specialized kinds; hierarchical-ID generation; token-count-aware splitting).
9. **DROP_14 — HTML doc adapter** (parallel with DROP_13; same patterns).
10. **DROP_15 — CSS doc adapter** (parallel with DROP_13; tier-1 only — CSS doesn't have meaningful tier-2 analysis-substrate).

#### First-wave language adapters (PARALLEL after DROP_11; LSP-required + all-tiers from day one)

Each adapter is a single drop emitting tier-1 + tier-2 (MVP set) + tier-3 nodes WITH LSP-driven cross-file reference resolution. LSP shipping per Part III.3 (Tier-A bundled in distribution).

11. **DROP_16 — Go language adapter** (gopls Tier-A bundled; tier-1 + tier-2 MVP set + tier-3 opaque body; LSP cross-file references).
12. **DROP_17 — TypeScript+JavaScript adapter** (typescript-language-server Tier-A bundled; same tier coverage; JSX + TSX handled).
13. **DROP_18 — Swift adapter** (sourcekit-lsp Tier-A bundled / macOS-system on macOS; same tier coverage).

  Drops 16-18 are parallelizable — no shared packages. Plan-QA must verify package-share serialization per `workflow/drops/WORKFLOW.md`.

  Together with DROP_13-15 (Markdown + HTML + CSS), this gives Hylla enough adapters to dogfood its own development (Go binary + Wails desktop TS/HTML/CSS + Swift Apple-native).

#### GDD primitives layer (after first-wave language adapters)

14. **DROP_19 — `graph_edit.*` MCP tools (shadow scope)** (mode 2 GDD primitives).
15. **DROP_20 — `shadow.{copy,delete,diff,merge}` MCP tools**.
16. **DROP_21 — Per-spawn dynamic-schema MCP service-layer** (the 5+ axis tuple per §3.1.3; tool-filtering by tuple).

#### Second-wave language adapters (parallel; same shape as first wave)

17. **DROP_22 — Python adapter** (pyright Tier-A bundled).
18. **DROP_23 — Rust adapter** (rust-analyzer Tier-A or Tier-B bundled depending on distribution-size budget).
19. **DROP_24 — C / C++ adapter** (clangd Tier-A or Tier-B bundled).
20. **DROP_25 — Java adapter** (jdtls Tier-B fetcher).
21. **DROP_26 — Kotlin adapter** (kotlin-language-server Tier-B fetcher).
22. **DROP_27 — C# adapter** (omnisharp Tier-B fetcher).
23. **DROP_28 — Ruby adapter** (solargraph Tier-B fetcher).

#### Algorithm registrations + re-review engine

24. **DROP_29+ — concept-extraction algorithm registrations** (default extractors per relation_kind per IX.3; one drop per algorithm family).
25. **DROP_30+ — re-review cadence engine** (consumer-configurable per IV.6).

#### Auth + cloud + release

26. **DROP_31+ — auth + cloud boundary** (per SPEC §9).
27. **DROP_X — MVP RELEASE**.

#### Post-MVP increment

28. **DROP_X+1+ — Tier-2 kind expansions** (Move/Copy/Clone/Borrow/Deref/Drop for Rust-style flow analysis; async-detail kinds; pattern-match kinds; etc.).
29. **DROP_X+2+ — additional language adapters** (PHP, Scala, Elixir, Bash, Lua, Dart, Zig, Haskell).
30. **DROP_X+3+ — mode 3 (Hylla-applies-edits)** — post-dogfood, only if metrics justify per Part VIII.

This ordering is a starting point; actual sequencing depends on dep graph + dev priority. The first-wave parallel multi-language adapter set (DROP_16-18 + DROP_13-15) is the key correction from earlier drafts: Hylla must support its own development languages (Go + Swift + TS/JS + HTML + CSS + Markdown) from MVP day one, not incrementally.

#### Parallel FE track — Hylla desktop app (Wails + Astro/Solid via stil-solid)

Per dev direction 2026-05-12 (see Part XVI for full design): Hylla FE work starts ASAP parallel to Hylla core. NOT gated on foundation drops. Components-first architecture means components are built in stil-solid (shared substrate); only strict wiring lives in Hylla `next/desktop/`. FE agents work across stil + stil-solid + hylla-vim simultaneously via project-level `additionalDirectories` setting.

Suggested ordering on Track 2 (parallel with Track 1's foundation drops above):

- **DROP_6F — stil-solid scaffold + component baseline.** Use stil/main's Astro 5 + Solid setup as template; produce the stil-solid package skeleton consuming stil's tokens + bindings. Starts as soon as DROP_5 closes — no wait on Hylla foundation.
- **DROP_7F — ro-vim → hylla-vim rename + cross-OS bridge port.** Rename repo; abstract bridge layer; extract engine prototype from stil/main playground.
- **DROP_8F — Hylla Wails desktop app skeleton.** Wails Go backend + Astro/Solid frontend skeleton wiring stil-solid components + hylla-vim engine. Static fixture data for the MCP layer during early development (swapped for real Hylla MCP calls when DROP_21 lands; a dev scaffold, not a test mock double).
- **DROP_9F — Hylla desktop app graph view (`<GraphView/>` in stil-solid, wired in `next/desktop/`).** Similar style to `codebase-memory-mcp` reference.
- **DROP_10F+ — Feature drops** (settings pane, search results, ingest-progress view, capability-tier picker, etc.). Component in stil-solid; wiring in Hylla.

**First wiring milestone**: as soon as DROP_21 (per-spawn dynamic-schema MCP service-layer) closes on Track 1, swap mock MCP responses for real Hylla calls. Graph behavior becomes verifiable live.

### XII.3 Complete SPEC §s to amend in DROP_5

| SPEC § | Action | Source |
|---|---|---|
| **§1.1.X (NEW)** | Add "Hylla never runs tests" hard invariant | VII.5 |
| **§1.1.7** | Add explicit kind-filter rule to token-efficiency invariant | II.3 |
| **§1.2.4** | Add token-count summary-floor + skip-for-in-code-prose default + per-kind override; doc-file summary lane configurable | I.2, IV.4b |
| **§1.1.X (NEW)** | Add "LSP required from day one for graph creation; cross-file dep edges depend on it" as hard invariant | III.2 |
| **§1.1.X (NEW)** | Add "Hylla distribution package bundles LSPs; Hylla Go binary stays single-static" — preserves the single-static-binary tenet while still managing LSPs for the user | III.3 |
| **§3.1.3** | Expand 5-axis tuple to N-axis-open; register sub-axes: `file_write_mode`, `summary_lane`, `summary_token_floor`, `kinds_allow`, `kinds_deny`, `language_allow`, `language_deny`, `algo_provenance_allowlist`, `algo_provenance_denylist`, `review_cadence`, hierarchical kind resolution | II.2, IV.6, VII.3, VII.4, IX.2.3 |
| **§4.1 (edge-level)** | Add edge-level `algo_metadata` JSON field on `depends_on` and other edges — algorithm-specific parameters like `{"embedder_model": "starcoder-1.3b", "threshold": 0.78}` per Part IX.4 (UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*) | IV.6, IX.4 |
| **§4.1.1 (node-level NEW per DROP_5.3 R3)** | Add node-level `enrichment_*` as 5 sibling top-level scalar predicates per SKETCH R3 §4 + LOCK §14.3 (`enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)`, `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int`). 3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed (client-side comparison). REPLACES prior `algo_metadata` JSON-wrapper proposal for the node-level re-review-version-dimension role. | IV.6, IX.4 + SKETCH R3 §4 / §14.3 |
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
| **§6.8 (NEW)** | LSP shipping strategy (Tier A distribution-bundled / Tier B fetcher / Tier C system-or-fallback); Hylla manages LSP lifecycle | III.3, III.5 |
| **§6.9 (NEW)** | Hierarchical-ID generation pattern | VI.6 |
| **§6.10 (NEW)** | Token-count-aware splitting | VI.6 |
| **§6.X (NEW)** | Linter + formatter responsibility model | VII.7 |
| **§1.1.3 + §3.1.3** | Add `file_write_mode` sub-axis; name mode 3 as planned future | VII.7, VIII.4 |
| **§3.X or §1.1.X (NEW)** | Shadow-graph implementation: graph store predicate-prefix-per-shadow with app-layer fallback | X.5 |
| **NEW §3.1.X "Configuration cascade"** | 7-layer cascade (L0 compile-time → L6 per-spawn-ephemeral); most-specific wins; TOML-canonical + graph store-mirror | XIV.9 |
| **NEW §1.1.X invariant** | Config is git-trackable; canonical source is TOML; graph store mirror is read-only-queryable; SQLite explicitly NOT used for config | XIV.9 |
| **NEW §5.X MCP config surface** | `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`; NO `hylla.config.set` in MVP; future: L4.5 runtime-overrides + validation | XIV.9 |
| **§3.1.6 graph-registry** | Confirm `[graphs.<key>]` sections are the L3 home | XIV.9 |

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
| `capability_tier.summary_policy.token_floor` | int | 50 | Per I.2.1 |
| `capability_tier.summary_policy.in_code_prose` | enum: `skip` / `generate` / `generate_if_token_count > N` | `skip` | Per I.2.2 |
| `capability_tier.summary_policy.doc_files` | enum: `summary_long_only` / `summary_all` / `concept_extraction_only` / `disabled` | `summary_long_only` | Per IV.4b |
| `capability_tier.summary_policy.per_kind` | map of kind → boolean | (defaults per kind) | Per I.2.4 + IV.4b |
| `capability_tier.review_cadence` | object | (consumer-defined) | Per IV.6 |
| `trust.algo_provenance_allowlist` | list of algo refs | (all) | Per IX.2.3 |
| `trust.algo_provenance_denylist` | list of algo refs | (none) | Per IX.2.3 |
| `trust.confidence_threshold` | float | 0.0 | Per IX.2.3 |
| `shadow.access_mode` | enum: `none` / `read` / `write` | `none` | Per §1.1.3 |
| `shadow.id` | str (specific shadow) | (newly-spawned) | Per §1.1.3 |

Consumer's `agents.toml` (Tillsyn-style) declares per-agent tuples picking sub-axis values. Hylla doesn't bake role names — primitives-not-policy.

---

## Part XIV — Configuration cascade + storage

Where config values (the §3.1.3 tuple sub-axes from Part XIII, including `summary_policy.*` from Part I.2, plus everything else in the tuple) physically live, and how they merge into an effective value at MCP-tool-call time.

### XIV.1 7-layer cascade

| Layer | Scope | Lifetime | Store | Examples |
|---|---|---|---|---|
| **L0 Compile-time defaults** | All Hylla installs | Hylla binary version | Go source | `token_floor=50`, default model IDs |
| **L1 System TOML** | All projects for this user | Until user edits | `~/.hylla/config.toml` | graph store endpoint, LSP paths, default model endpoints |
| **L2 Project TOML** | One project | Project repo lifetime | `<repo>/.hylla/config.toml` (git-tracked) | Project-default ingest exclusions, project-default `summary_policy` |
| **L3 Per-graph TOML section** | One graph-registry key | Same as L2 | `[graphs.<key>]` and `[graphs.<key>.<axis>]` tables in L2 file | Per-graph `summary_policy`, per-graph LSP set, per-graph `enrichment_mode` |
| **L4 graph store mirror** | One graph | Until next config reload | graph store node `kind=ProjectConfig` per graph, with `version_start/version_end` | Read-only queryable mirror of L0-L3; supports time-travel + audit |
| **L5 Shadow config (optional)** | One shadow | Shadow lifetime | graph store node `kind=ShadowConfig` in shadow's namespace prefix (Part X) | Stricter linting for this planning session, different `summary_policy` for a one-off shadow |
| **L6 Per-spawn tuple** | One MCP session | Spawn lifetime (ephemeral) | Process memory | Consumer-passed args at MCP-server init |

**Precedence**: most-specific wins. L6 > L5 > L4 > L3 > L2 > L1 > L0. Effective config object built at MCP-server-init time + cached for the spawn lifetime.

### XIV.2 Bootstrap discipline

L0 + L1 are **mandatorily file-based**. Hylla must read graph store endpoint, default storage path, and LSP paths BEFORE graph store is running. graph store-only or SQLite-only would create a chicken-egg bootstrap. TOML at the base layer is non-negotiable.

### XIV.3 Storage choice rationale

| Property | TOML-only (rejected) | graph store-only (rejected) | Hybrid (CHOSEN) |
|---|---|---|---|
| Git-trackable | ✓ | ✗ | ✓ (TOML canonical) |
| Queryable via MCP | ✗ | ✓ | ✓ (graph store mirror) |
| Time-travel | ✗ | ✓ | ✓ (graph store mirror has `version_start/end`) |
| Bootstrap-friendly | ✓ | ✗ | ✓ |
| Per-graph isolated | ✓ | ✓ | ✓ |

SQLite explicitly rejected — adds a dependency without solving anything TOML + graph store doesn't already solve.

### XIV.4 Time-travel on config is REAL

Hylla is a time-travel-first product (every node + edge has `version_start/version_end`). Config alone is not the exception.

Use cases:

- "Why does this edge have no summary?" → check `summary_policy.token_floor` at the edge's `version_start`.
- "When did this graph switch from `embeddings_only` to `full_enrichment`?" → query config history.
- Tillsyn-style programmatic config edits need forensic history.

graph store mirror's `version_start/version_end` carries the history; TOML reloads bump the mirror's version.

### XIV.5 Write surface — MVP is minimal

**MVP MCP surface**: `hylla.config.show` (read-only effective merged config; returns per-key source layer) + `hylla.config.reload` (re-reads TOML files + refreshes graph store mirror). **NO** `hylla.config.set` MCP tool.

Why no write tool in MVP:

- TOML round-trip preservation (comments, formatting) is non-trivial; risk of clobbering hand-edits.
- File-edit is git-trackable; PR review catches bad config changes.
- Concurrent-write concurrency isn't a problem yet (single-writer pattern via file edit).
- Wails desktop app + Tillsyn + CLI already have file-write capability; they don't need Hylla to be their TOML writer.

**Post-MVP**: if usage shows real friction (Wails desktop GUI-driven config changes without file edits), add a writable runtime-override layer (L4.5 in the cascade) that lives in graph store and overrides TOML-mirror at read time. TOML stays canonical for repo-shipped settings; runtime-overrides are ephemeral-or-persistent-per-consumer-choice. Captured as a planned future axis; not in MVP.

### XIV.6 Shadow config — inherit by default, opt-in isolate

Per Part X (graph store predicate-prefix-per-shadow), shadows have their own namespace. Shadow config:

- **Default behavior**: inherit from parent graph. Shadow has empty config; queries fall through to parent graph's effective config. Override-on-specific-key in shadow namespace (`kind=ShadowConfig` node with just the keys the shadow overrides). Matches the per-spawn cascade pattern; no special case.
- **Opt-in `shadow.config.isolate(shadow_id)` MCP tool**: copies the parent graph's full effective config into the shadow's namespace at the call moment, freezing the shadow's config against later parent changes. Useful for shadows that need multi-day stability (long-running planning sessions across config-tightening events).

### XIV.7 Validation — named as planned future axis, deferred to post-MVP

Per-graph config-validation rules (e.g. forbid `enrichment_mode=structural_only` on `[graphs.production]`) are a real surface but DON'T ship in MVP. Reasons:

- Rule language design is open (allowlist/denylist? regex? CEL expressions?).
- Violation handling design is open (reject + log? warn? auto-correct?).
- Per-layer validation rules are open (can L6 violate L2 if L2 forbids it?).
- Don't gold-plate before dogfooding reveals which validation rules matter.

**SPEC names validation as a planned future axis**, so the cascade's API doesn't have to change when validation lands. Specifically `validation` is a named-but-empty axis in MVP.

### XIV.8 Concrete: `summary_policy.token_floor` through the cascade

- **L0** Hylla Go code: `const DefaultSummaryTokenFloor = 50`.
- **L1** `~/.hylla/config.toml`:

  ```toml
  [summary_policy]
  token_floor = 75
  ```

- **L2** `<repo>/.hylla/config.toml`:

  ```toml
  [summary_policy]
  token_floor = 100
  ```

- **L3** `[graphs.api.summary_policy]` section in the same TOML:

  ```toml
  [graphs.api.summary_policy]
  token_floor = 50
  in_code_prose = "skip"
  per_kind = { Section = true, Paragraph = false }
  ```

- **L4** graph store node:

  ```
  kind=ProjectConfig
  graph_ref="api"
  summary_policy.token_floor=50
  config_source_hash="<sha256 of merged TOML>"
  version_start=<timestamp>
  ```

- **L5** Shadow override (optional): `kind=ShadowConfig` in shadow namespace with `summary_policy.token_floor=200`.
- **L6** Per-spawn tuple: `summary_policy.token_floor=20` passed at MCP-init.

Effective value at runtime for that spawn: 20 (L6 wins).

### XIV.9 SPEC sections to amend (Part XIV)

- **NEW §3.1.X "Configuration cascade"** — names the 7-layer cascade + precedence + the TOML-canonical / graph store-mirror split.
- **§3.1.6 graph-registry pattern** — confirm `[graphs.<key>]` sections are the L3 home (already the current-tree pattern; just make it explicit).
- **NEW §1.1.X invariant** — "config is git-trackable; canonical source is TOML; graph store mirror is read-only-queryable; SQLite is explicitly NOT used for config." Prevents the temptation to store config-only-in-graph store and lose project-portability.
- **NEW §5.X MCP config surface** — `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`. NO `hylla.config.set` in MVP. Future axes: L4.5 runtime-overrides + validation surface.

---

## Part XV — Logger port shape (DROP_6)

Where the rebuild's `Logger` port surface, its slog-backed default adapter, and its NoOp adapter live. Locks DROP_6 design before its SKETCH lands.

### XV.1 Decision: slog over Charm-log

The rebuild's default Logger adapter is `log/slog`-backed (Go stdlib, no CGO, no third-party dep). Rationale:

- **Multi-destination handler composition.** `slog.Handler` is a 4-method interface (`Enabled`, `Handle`, `WithAttrs`, `WithGroup`). Multiple handlers can fan-out via a thin multi-handler wrapper — file + stderr + TUI pane + MCP-side capture all compose naturally. Charm-log assumes terminal-stream rendering; routing structured records into a TUI fights its API grain.
- **Structural-record → tea.Msg → lipgloss-rendering**. A `TUIHandler` implements `Handle(ctx, slog.Record)` by sending a typed `tea.Msg` to the Bubble Tea program; the TUI's update function renders with lipgloss styling. Clean separation: log call sites stay structural; rendering lives in the handler.
- **Stdlib zero-dep.** Removes `github.com/charmbracelet/log` transitive dep tree. Aligns with SPEC §1.1.10 clean-slate-from-contracts framing.
- **Port stays portable.** The port interface (`Debug(msg, keyvals...)` etc.) is a thin shim over both `slog.Logger.Debug(msg, args...)` and Charm-log's `Debug(msg, keyvals...)`. Adapter choice doesn't constrain the port; we pick slog for the adapter-side advantages.

### XV.2 Port interface signature

Lives at `next/internal/ports/logger.go`. ~20 LOC. Down from current tree's 10-method port.

```go
package ports

type LogLevel int

const (
    LogLevelDebug LogLevel = iota
    LogLevelInfo
    LogLevelWarn
    LogLevelError
)

// Logger is the service-layer logging contract. Implementations adapt to a
// backing logger (slog, etc.) via internal/adapters/log/<name>/.
type Logger interface {
    Debug(msg string, keyvals ...any)
    Info(msg string, keyvals ...any)
    Warn(msg string, keyvals ...any)
    Error(msg string, keyvals ...any)
    With(keyvals ...any) Logger
}
```

Notes:

- 4 log methods + `With`. Setters from current-tree port (`SetLevel`, `SetReportTimestamp`, `SetReportCaller`, `SetTimeFormat`, `SetPrefix`) moved to `LoggerConfig` (see XV.3) — they were adapter-concern leakage in the current tree's port.
- `Fatal()` method NOT in port (current tree has `LogLevelFatal` enum value but no `Fatal()` method — the rebuild drops the asymmetry).
- `keyvals ...any` for structured key-value pairs. Matches slog's `args ...any` convention.
- `With` returns a new Logger with context attrs; never mutates the receiver (immutability invariant).

### XV.3 LoggerConfig struct

Lives in the same `next/internal/ports/logger.go` file OR alongside adapter at `next/internal/adapters/log/slog/adapter.go`. Builder-drop call.

```go
type LoggerConfig struct {
    Level             LogLevel
    ReportTimestamp   bool
    ReportCaller      bool
    TimeFormat        string  // empty = use slog default
    Prefix            string  // empty = no prefix
}
```

Consumed at adapter construction. Once an adapter is built with a config, the resulting Logger is immutable (no `SetLevel` etc. on the port).

### XV.4 Default adapter — slog-backed

Lives at `next/internal/adapters/log/slog/adapter.go`. ~80 LOC.

```go
package slog

import "log/slog"

// New constructs a Logger backed by *slog.Logger with the given config and
// handler. Pass slog.NewTextHandler(stderr, opts) for default terminal output;
// pass a custom slog.Handler for TUI / file-rotating / MCP-capture.
func New(cfg ports.LoggerConfig, handler slog.Handler) ports.Logger { ... }
```

Test file `adapter_test.go` (~80 LOC) uses a capturing `slog.Handler` to assert call sites produce the right structured records.

### XV.5 NoOp adapter

Lives at `next/internal/adapters/log/noop/noop.go`. ~30 LOC. Logger that discards everything; for tests + quiet mode.

Test file `noop_test.go` (~30 LOC) confirms invariants: no panic on any method; `With` returns identity-style; all methods are nil-safe.

### XV.6 Deferred — TUIHandler / file-rotating handler / MCP-capture handler

Out of DROP_6 scope. Each lands when its consuming surface lands:

- **TUIHandler** — lands with the TUI rebuild drop. Implements `slog.Handler` by sending typed `tea.Msg` events to a Bubble Tea program; TUI's update function renders with lipgloss. SPEC text at TUI-drop SKETCH time.
- **File-rotating handler** — lands with the ops/observability rebuild drop. Wraps an underlying writer with size + age + count rotation. Likely uses `log/slog`-compatible third-party like `lumberjack` OR a pure-Go implementation.
- **MCP-capture handler** — lands with the MCP service rebuild drop. Captures structured records for MCP-side audit / replay; emits them through the MCP transport.

### XV.7 DROP_6 droplet split

Two droplets per ≤3-files/droplet cohesion guidance:

- **DROP_6.1** — port interface + NoOp adapter + tests. Files: `next/internal/ports/logger.go`, `next/internal/adapters/log/noop/noop.go`, `next/internal/adapters/log/noop/noop_test.go`. ~150 LOC. Validates port contract in isolation; NoOp is trivially correct.
- **DROP_6.2** — slog adapter + tests. Files: `next/internal/adapters/log/slog/adapter.go`, `next/internal/adapters/log/slog/adapter_test.go`. ~150 LOC. Materializes the default. Blocked by 6.1.

### XV.8 SPEC sections to amend (Part XV)

DROP_6 SKETCH commits these — NOT 5.1, NOT 5.X. Listed here so DROP_6's SKETCH author has the queue:

- **§2.4 amendment** — current text describes the 10-method Charm-log port as part of current-tree inventory; reword to clarify "current tree" framing AND name the rebuild's 4-method + LoggerConfig replacement.
- **§2.5 or NEW §2.X** — add the rebuild's Logger port specification (interface + LoggerConfig + adapter pattern + slog default + NoOp).
- **§1.1.X NEW (if landed in DROP_6 not 5.X)** — "Logger backed by stdlib `log/slog`; no Charm-log or other third-party logger dependency in Hylla source." *Falsifiable: a `github.com/charmbracelet/log` import OR any non-stdlib logger import.*

### XV.9 Open question — Logger SPEC text in 5.X vs DROP_6

DROP_6 currently lives AFTER DROP_5's SPEC revision in sequencing. The Logger SPEC text could land in:

- **Option (a) DROP_6 SKETCH** (recommended) — Logger SPEC commits when the implementation lands, not before. Avoids the gap-between-SPEC-and-impl problem.
- **Option (b) New 5.7 SPEC-amendment sub-drop** — add Logger SPEC text to the DROP_5 container after 5.6, before container-level QA. Pre-commits SPEC text + leaves implementation for DROP_6.

My recommendation: **Option (a)**. SPEC-amendment drops are cheap but adding a 5.7 just for Logger fragments the DROP_5 scope. Logger SPEC text in DROP_6 is more cohesive with its implementation.

---

## Part XVI — Hylla desktop app (Wails + Astro/Solid via stil-solid)

The Hylla rebuild's primary UI per `hylla-planning/hylla-project.md`'s primary-UI framing. SUPERSEDES the Electron designation in `hylla-project.md` (lines 129/146/164/178/232/359/398) + `hylla-architecture.md` (lines 23/57/151) + `stil-project.md` (lines 154/167) + related stil-solid README. SPEC absorption deferred to DROP_5b SPEC-revision drop (after DROP_5 closes); hylla-planning doc cleanup deferred to followup.

### XVI.1 Decision: Wails over Electron

The Hylla desktop app is a **Wails app** (NOT Electron). Decision rationale:

- **Single binary distribution.** Wails apps ship as a single static Go binary; ~10-20MB on each OS. Electron ships ~100MB+ (Chromium bundle + Node runtime). Aligns with `hylla-project.md:122` single-static-binary tenet.
- **Cross-OS via native webviews.** Wails uses each OS's native webview: WKWebView (macOS), WebView2 (Windows), WebKit2GTK (Linux). No bundled Chromium per app.
- **Go backend native.** Wails' Go backend integrates with Hylla core directly — no IPC boundary, no spawning a subprocess. The Wails Go backend IS the Hylla MCP client (via `stdio` or in-process).
- **Same frontend stack as Electron would use.** Astro + Solid + TypeScript + HTML + CSS, served via the OS webview. So stil-solid (Astro-first + Solid islands) carries forward as-is — only the shell-binding layer changes.
- **No Node runtime.** Removes ~30MB Node bundle from the install. Simplifies distribution (brew/apt/pacman/scoop/Windows-installer don't need to bundle Node).

### XVI.2 Components-first architecture (dev direction 2026-05-12)

**Pretty much everything goes in shared repos (stil / stil-solid / hylla-vim).** Only "strict wiring" stays in Hylla. The architectural pattern:

- **stil** (the design system): tokens + bindings + pure-CSS primitives + Astro playground.
- **stil-solid** (the component library): all reusable Astro components + Solid islands (cards, modals, command palette, graph view widgets, settings panes, etc.).
- **hylla-vim** (formerly ro-vim, rename pending — see XVI.5): the vim engine.
- **Hylla repo's `next/desktop/`** (or similar): the strict wiring layer — which API endpoints to hit, which graph data to pass to which component, which keymap presets to load, app entry point, Wails Go backend.

**Why this matters:** every component built in stil-solid is reusable by other Hylla-org products (Tillsyn, ro-email, hylla-website, future stil-rust consumers, etc.). Building in Hylla first then refactoring out is wasted work. Building in stil-solid from the start with parallel FE agents working in multiple repos simultaneously is the cleaner path.

**FE agents working across multiple repos**: each repo's `.claude/settings.json` grants access to the others (or Hylla project's settings.json's `additionalDirectories` lists the siblings) so a single FE agent session can read + write across the entire stil ecosystem.

### XVI.3 stil-solid scaffolding starts ASAP, parallel with Hylla core

Per dev direction 2026-05-12, the FE track starts IMMEDIATELY parallel to Hylla core foundation drops. NOT gated on DROP_5 close / DROP_6-11 foundation / DROP_19-21 GDD primitives. Reasons:

- The Wails Go backend can be built against mocked MCP responses early; wires up to real Hylla MCP once service-layer drops land.
- Dev wants graph behavior viewable as soon as anything is wirable — early FE means early validation that Hylla's graph data actually flows correctly through to the rendered view.
- stil-solid scaffolding doesn't depend on Hylla; it depends on stil-main's design tokens + bindings (which already exist).
- Wails shell + Astro/Solid skeleton can stand alone with mock data on day one.

### XVI.4 Parallel-track ordering (proposed addition to Part XII.2)

Two parallel tracks after DROP_5 closes:

- **Track 1 (Hylla core, mostly sequential)**: DROP_6 Logger → DROP_7-11 foundation → DROP_12-15 doc adapters → DROP_16-18 first-wave languages → DROP_19-21 GDD primitives → DROP_22-28 second-wave languages → DROP_29+ algorithms → DROP_30+ rereview → DROP_31+ auth → MVP RELEASE.
- **Track 2 (Hylla FE, parallel with Track 1)**:
  - **DROP_6F — stil-solid scaffold + component baseline.** Use stil/main's Astro 5 + Solid setup as template; produce the stil-solid npm-package skeleton with placeholder primitives that consume stil's tokens/bindings.
  - **DROP_7F — ro-vim → hylla-vim rename + cross-OS bridge port.** Rename repo (git mv + README update + sibling reference cleanup). Port the WKScriptMessageHandler bridge to a Wails-compatible adapter (using `runtime.EventsEmit`/`EventsOn`) while keeping the WKWebView path for stil-swift/iOS native chrome. Extract the engine prototype from `stil/main/src/scripts/vim-engine.ts` to hylla-vim repo.
  - **DROP_8F — Hylla Wails desktop app skeleton.** Wails Go backend scaffold + Astro/Solid frontend skeleton wiring stil-solid components + hylla-vim engine. Static fixture data for the MCP layer during early development (swapped for real Hylla MCP calls when DROP_21 lands; a dev scaffold, not a test mock double).
  - **DROP_9F — Hylla desktop app graph view.** Renders graph data similar to the `codebase-memory-mcp` reference (https://github.com/DeusData/codebase-memory-mcp). Powered by a stil-solid `<GraphView/>` component (built in stil-solid, wired in `next/desktop/`).
  - **DROP_10F+ — Hylla desktop app feature drops.** Settings pane, search results, ingest-progress view, capability-tier picker, etc. Each component goes in stil-solid; wiring goes in Hylla.
- **First wiring milestone**: as soon as DROP_21 (Per-spawn dynamic-schema MCP service-layer) closes on Track 1, the Wails app's mocked MCP responses get swapped for real Hylla MCP calls. Graph behavior becomes verifiable live.

### XVI.5 ro-vim → hylla-vim rename + Wails bridge port

- Currently `ro-vim/main/README.md` says: skeleton; engine implementation lives in `stil/main/src/scripts/vim-engine.ts`; bridge via `WKScriptMessageHandler` (WKWebView/Apple specific). The rename to `hylla-vim` was decided in `hylla-planning/hylla-architecture.md §6.7` but never executed.
- **DROP_7F scope**:
  1. Repo rename: `git mv` ro-vim → hylla-vim; update GitHub repo name + remote URLs in sibling references (stil README, stil-project.md, hylla-project.md, etc.).
  2. Bridge layer abstraction: extract a small `Bridge` interface inside the vim engine (post(name, payload), on(name, handler), etc.). Implementations: WKWebView (existing), Wails runtime (NEW), web-native (future, for hosted-web consumers using postMessage).
  3. Engine extraction: move `stil/main/src/scripts/vim-engine.ts` into hylla-vim repo as the canonical engine source; stil/main consumes hylla-vim as a peer dep (or git submodule, or local npm link during dev).
  4. Cross-OS testing: verify modes (nav/insert/visual/visual-block/command/hint) work across WKWebView + Wails runtime + web-native.

### XVI.6 Where each piece lives

| Component | Repo |
|---|---|
| Design tokens, bindings JSON, CSS primitives, playground | stil |
| Astro components, Solid islands, all reusable UI | stil-solid |
| Vim engine, mode switching, key dispatch | hylla-vim (post rename) |
| Wails Go backend, MCP client, app entry point | Hylla repo `next/desktop/` |
| Hylla-specific wiring (which component renders which graph view, etc.) | Hylla repo `next/desktop/` |
| Hylla-specific assets (logo, app icon, brand colors if non-stil) | Hylla repo `next/desktop/assets/` |

The line between stil-solid and Hylla-`next/desktop/`: a `<GraphView/>` component lives in stil-solid; **how** Hylla queries graph data + passes it to `<GraphView/>` is wiring in Hylla.

### XVI.7 Frontend-tech-stack invariants

- Astro (static-first; minimal JS).
- Solid (interactive islands; fine-grained reactivity matches SwiftUI mental model).
- TypeScript.
- HTML / CSS via stil's pure-CSS primitives (NOT Tailwind; stil emits `tokens.css`).
- No React. No Vue. No CSS-framework-of-the-month.
- Build tool: pnpm + Astro's build (no separate webpack/vite config beyond Astro's defaults).

### XVI.8 SPEC sections to amend (Part XVI)

DROP_5b (a later SPEC-revision drop after DROP_5 closes) amends SPEC.md to:

- **§1.3** — "Electron desktop app" → "Wails desktop app" (per `hylla-project.md` after that doc updates).
- **§1.4** — Build-order framing: "solid/astro electron + web" → "solid/astro Wails desktop + hosted web".
- **§4.4** — Cross-repo dep DAG: "Stil → stil-go / stil-swift / stil-solid → lykta / Hylla TUI / Electron / Apple-native" → replace "Electron" with "Hylla Wails desktop".
- **§4.5** — Three-tier model: "future Hylla Electron + Apple-native" → "future Hylla Wails + Apple-native".
- **§8.3** — Section title "Solid/astro Electron + web (FE consumer 3)" → "Solid/astro Wails + web (FE consumer 3)". Body Electron→Wails (3 mentions); revisit "Electron preload spawns hylla mcp as stdio child" → Wails Go backend integrates Hylla in-process or via stdio.
- **§9** — Hosted mode Electron mention → Wails.
- **§10** — Phase 2 product roadmap "Electron + web rebuild target" → "Wails + web rebuild target".

### XVI.9 hylla-planning doc-update followup (out-of-DROP_5 scope)

After this design-notes-Part-XVI lands + DROP_5b SPEC-revision absorbs the Wails decision into SPEC, a hylla-planning doc-update drop sweeps:

- `hylla-project.md`: lines 129, 146, 164, 178, 232, 359, 398 → Electron → Wails. Repo-structure line 178 `electron/` directory → `desktop/` or `wails/`.
- `hylla-architecture.md`: lines 23, 57, 151 → "Hylla Electron" → "Hylla Wails". Line 141 bridge-protocol list could mention Wails runtime alongside WKScriptMessageHandler.
- `README.md`: line 13 "Hylla Electron" → "Hylla Wails".
- `stil-project.md` (in stil repo, separate): lines 154, 167 → web/Electron adapter list expand to include Wails; "Hylla Electron" → "Hylla Wails".
- `stil-solid/main/README.md` (in stil-solid repo, separate): "Hylla Electron" mention → "Hylla Wails desktop".
- `hylla-brand-surfaces.md`: line 5 add Wails to rendering targets.
- `stil-mobile-chrome.md`: line 201 add Wails to desktop runtime list.

**UPDATE 2026-05-12**: per dev correction, Tillsyn also moves from Electron to Wails — same single-static-binary cross-OS rationale applies. Tillsyn Wails desktop + Capacitor mobile remains the architecture; the SHELL technology updated from Electron to Wails. Sweep across hylla-planning/tillsyn-project.md + all cross-references completed this session.

---

## Part XVII — Concurrent-by-construction invariant + execution model + multi-graph/multi-artifact dispatch (DROP_5.7; multi-tenant primitives REMOVED per dev decision 2026-05-14)

**Authored:** 2026-05-12 by orchestrator after dev-confirmed hybrid pattern (new 5.7 sub-drop + cross-ref discipline + DROP_5b retroactive absorption). Section is canonical SPEC-revision input for 5.7's SKETCH author.

**Triggered by:** dev's HYLLA-NEXT GDD-DISCUSSIONS session quote:

> ingestion when not parallelized can take 20 hours, parallelized even in the bad way it works now takes 15 minutes max. if we do it right, a large project, first ingestion should take 8 minutes, and with proper usage, with constant incremental, every version or pr, it should only take a minute or two. so.... go routines is ABSOLUTELY needed for usability and adoption, to the point that if it isn't there, hylla has NO chance of being used and adopted. ... we NEED the parallelization in pretty much EVERYTHING we do, including db calls and writes.... effing EVERYTHING!!!!! remember, this will also be used as a service from remote (a hylla org product) and our db there will be effing massive, so reads need to be fast, and we will be CONSTANTLY ingesting new projects, versions of existing projects, new papers, and updates to papers! we can't have a bottleneck! it needs to be as fast as possible while making sure we get structure and hierarchy RIGHT!

**Plus parallelization research findings** (`workflow/drops/DROP_5_SPEC_REVISION/RESEARCH_PARALLELIZATION.md`): current Hylla structural ingestion is fully sequential; current enrichment has correct dep-ordering but serial execution ("a patch"); no doc-enrichment path in current tree; SPEC §6.3 only covers DTO-neutrality; design notes Part IV covers cascade ORDER only.

### XVII.1 — Foundational §1.1.17 invariant (Concurrent-by-construction)

Authored as a new §1.1.X hard invariant in SPEC.md. Slot reserved as **§1.1.17** per OWNERSHIP_CONTRACT.md §2 (build-time slot recheck per C4 rule still applies). The invariant text:

> **§1.1.17 — Concurrent-by-construction.** Hylla is concurrent by construction. Structural ingestion (parsing, AST extraction, graph building), LLM enrichment (concept extraction, summarization, embedding), DB reads, DB writes, doc/paper enrichment, multi-graph/multi-artifact concurrent dispatch, and consumer-tuple-spawned operations all run concurrently subject to explicit dependency constraints. Sequential execution is permitted ONLY where the dep-graph REQUIRES it (e.g., a node's enrichment waits for its specific deps to be enriched first), and NEVER as the implementation default. Falsifiable: (a) first-ingest of a 100k-LOC mid-sized project exceeds 10 minutes on commodity 16-core hardware; (b) incremental ingest of a 100-file PR exceeds 3 minutes on the same hardware; (c) level-N enrichment cannot dispatch a ready node because level-N-minus-1 hasn't fully completed (level-by-level serial behavior is forbidden — the scheduler MUST be a ready-queue that dispatches as soon as a node's specific deps are satisfied, regardless of level); (d) any DB write path that serializes writes when batching is safe; (e) parallel ingest is not at least 50× faster than serial baseline on the same hardware (relative invariant for future-proofing against hardware changes); (f) a Hylla goroutine that holds a lock across an LLM call, a DB call, or a network call (locks must be SHORT and FINE-GRAINED).

### XVII.2 — Execution Model section (§7 new in SPEC)

A new top-level SPEC section. Sub-sections:

#### XVII.2.1 — Ready-queue scheduler

The cascade-walking enrichment dispatcher implements a **ready-queue**, not a level-by-level serial loop. When a node's all-deps are enriched (status `done` in the DB), the scheduler MUST dispatch that node to an available enrichment worker IMMEDIATELY. The cascade ORDER (5.3's §6.3 — bottom-up topological) is the DEPENDENCY GRAPH; the EXECUTION MODEL is concurrent ready-queue dispatch over that graph.

Behavior:

- A node `N` is dispatchable when ALL of `N`'s dep-set are in status `enriched`.
- A worker pool of size `K` (configurable; default = `min(NumCPU * 2, 16)`; tuple-overridable via `capability_tier.concurrency_max`) pulls ready nodes from the queue.
- When a worker completes a node, downstream nodes whose dep-set is newly-satisfied are added to the ready queue.
- One branch of the dep-graph can be 15 levels deep through the cascade while another branch is still at level 8 — concurrency does not respect tree-symmetry, only dep-satisfaction.

Falsifiable per §1.1.17 (c).

#### XVII.2.2 — Goroutine pool sizing + back-pressure

- **Pool size**: tunable per process; default `min(NumCPU * 2, 16)`; minimum 1; per-spawn override via `capability_tier.concurrency_max`.
- **Per-algo cap**: some algorithms are CPU-bound (embeddings, tree-walks); others are LLM-call-bound (summarization, concept-extraction). Per-algo concurrency cap prevents LLM-call flood from saturating outbound rate limits. Default values + override via algo registry config (5.6 + 5.5).
- **Back-pressure**: when ready queue size exceeds `pool_size * 4`, new node additions block until queue drains below threshold. Falsifiable: ready queue without back-pressure (unbounded memory growth on large cascade).

#### XVII.2.3 — Decision-maker LLM pattern for non-code corpora

Non-code corpora (markdown docs, research papers, doc-format extensions per 5.1's §6.6) lack the AST-derived structural unit-boundaries that code corpora have. Decision-maker LLMs (DM-LLMs) fill that gap:

- **DM-LLM input**: raw doc text + corpus-level hints (document type, section-heading regex if any, target unit-size).
- **DM-LLM output**: a decision sequence — `{unit_kind: <kind>, span: <byte-range>, enrichment_lane: <lane>}` per detected unit. Possible outputs: per-section enrichment (a paper §3 becomes a unit), per-paragraph enrichment (a doc paragraph becomes a unit), per-figure-caption enrichment (a paper figure caption becomes a unit), or "skip" (a unit is non-enrichment-worthy).
- **Concurrency**: DM-LLMs run IN PARALLEL across documents (one DM-LLM per top-level doc; fanout per top-level section if the doc structure permits). DM-LLM output feeds the ready-queue scheduler with unit-tagged enrichment tasks.
- **Cost model**: DM-LLM dispatch counts against the global LLM-call rate limit (process-level; configurable per per-algo cap in §XVII.2.2). DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.15 resolves the model identifier. No provider-coupled tier names in SPEC — model binding lives in the cascade.
- **Falsifiable**: a non-code corpus that ingests without invoking a DM-LLM (i.e. falls back to whole-document-as-one-unit or regex-only chunking).
- **For code corpora**: AST IS the decision; no DM-LLM needed. The DM-LLM machinery is dormant for code paths.

#### XVII.2.4 — Concurrent multi-graph + multi-artifact dispatch (multi-tenant primitives REMOVED; former model retired per dev decision 2026-05-14)

Single-DB model. Hylla uses one graph store instance. "Graphs" partition data via predicate-field discriminator (`graph_key` on nodes; `[graphs.<key>]` config sections per §XIV.1 L3). graph store namespace separation NOT used; `scope_binding.tenant_id` REMOVED; per-tenant goroutine quota REMOVED.

- **Graph identity**: predicate-field discriminator on nodes (existing 5.2 `core.GraphConfig` pattern + `graph_key` node-level field).
- **Artifact identity**: per-artifact via `artifact_ref` + `scope_binding.artifact_allow`.
- **Concurrent ingestion across graphs/artifacts**: each graph or artifact runs its own ready queue; shared worker pool from XVII.2.2. Dispatch fairness: process-level round-robin without per-tenant weighting (`dispatch_priority` removed — YAGNI).
- **Concurrent reads across graphs/artifacts**: per-query goroutines pull from a shared DB connection pool. graph store adapter (DROP_11) MUST support concurrent read AND write per §1.1.17 (d).
- **Falsifiable**: a Hylla rebuild that ships `tenant_id` per-spawn axis, OR uses graph store Enterprise namespace isolation for routine multi-graph operation.

OSS-first: open data shared via single Hylla instance, OR consumers self-host. Closed-source teams self-host their own Hylla instance — isolation is at the instance level, not within an instance.

#### XVII.2.5 — DB concurrency contract

Authored as a falsification clause in §1.1.17, restated here for execution-model coherence:

- StoragePort implementations MUST support concurrent reads AND concurrent writes. Implementation may use batching for write optimization but MUST NOT block reads during write batches.
- Write batching strategy is implementation choice (e.g. per-cascade-level batched mutation, or per-second time-windowed batches) — falsifiable case is write batching that BLOCKS reads.
- graph store adapter (DROP_11) is the canonical StoragePort impl; its connection pool is sized configurable per environment (CLI: small pool, ~10; remote service: large pool for concurrent multi-graph multi-user access).
- Read replicas: future capability, not MVP. graph store cluster setup with leader/follower is post-MVP.
- Falsifiable per §1.1.17 (d).

### XVII.3 — Tuple sub-axis additions (§3.1.3 expansion via open-registry semantics from 5.2's §3.3)

One new sub-axis added to the §3.1.3 tuple registry (5.2 graduated the registry to open; 5.7 ADDS rows per §3.3's open-additionality; `dispatch_priority` and `tenant_id` removed per dev decision 2026-05-14 — no multi-tenant in Hylla MVP):

| Sub-axis | Type | Default | Notes |
|---|---|---|---|
| `capability_tier.concurrency_max` | int (1-256) | `min(NumCPU * 2, 16)` | Per-spawn worker pool size cap. Overrides default for this spawn only; never raised above process-wide ceiling. |

Empty / unset defaults preserve backward-compat per 5.2's open-world default doctrine.

### XVII.4 — Multi-form version pinning compatibility note (from 5.2's §8.1 absorption)

5.2 landed `scope_binding.artifact_allow` (list) + `version_pin` (map artifact_ref → opaque version-string) + `version_range` (optional map). XVII.2.4's concurrent multi-graph/multi-artifact model interacts with these: a single spawn's query can span multiple artifacts (`artifact_allow=[hylla@HEAD, tillsyn@v2.1, paper-corpus@2026-01]`); the concurrent-ingestion model means each artifact's version-pin is resolved independently and concurrently against the storage backend. Cross-artifact concept-edge resolution (5.6's concept canonical-ID) traverses concurrently across listed artifacts.

### XVII.5 — Back-ingest hook (forward-pointer; NOT MVP)

When a tuple's `version_pin` references a version NOT currently in the graph, Hylla CAN trigger back-ingest of that version on demand. The decision was: NOT BUILT in MVP, but the tuple shape supports it (version-string opaque means no schema change when back-ingest ships). Mentioned here so the execution model section commits to back-ingest as a future concurrency path (back-ingest is yet another ready-queue producer; the scheduler model from XVII.2.1 covers it without rework).

### XVII.6 — Cross-ref discipline mandate

Per `OWNERSHIP_CONTRACT.md §6`: every subsequent SPEC.md text (in 5.4 / 5.5 / 5.6 / DROP_5b retroactive / all post-DROP_5 drops) that describes any of the operation paths enumerated in OWNERSHIP_CONTRACT.md §6 MUST include a `§-anchor` cross-reference to `§1.1.17` (Concurrent-by-construction invariant) OR `§7` (Execution Model). Plan-QA falsification on sub-drops 5.4+ MUST attack the "missing cross-ref" case as a SUBSTANTIVE finding.

### XVII.7 — Why hybrid and not pure-pepper / pure-silo

(Recorded so future readers know what was rejected and why; not actionable design.)

- **Pure-pepper** (concurrency in every sub-drop without canonical invariant) — rejected because no canonical source means drift-prone definitions, no single falsifiability clause, awkward distribution of cross-cutting concepts (decision-maker LLM, multi-graph dispatch, DB concurrency don't naturally distribute).
- **Pure-silo** (5.7 owns everything, no cross-refs in other sub-drops) — rejected because retrofit pain (every later SPEC section touching operation paths needs anchor added retroactively) and builder confusion (DROP_8 reading AlgoRegistry SPEC §3.X without concurrency anchor defaults to serial dispatch).
- **Hybrid** (5.7 canonical source + cross-ref discipline mandate + DROP_5b retroactive absorption into 5.1/5.2/5.3) — single source of truth + universal anchor + zero retrofit in build drops + falsification gate on every later sub-drop verifies cross-refs present.

### XVII.8 — 5.7 SKETCH author scope check

The 5.7 SKETCH author's prompt MUST verify the SPEC text they produce covers:

- §1.1.17 invariant text with all 6 falsifiability sub-clauses (a-f from XVII.1).
- §7 Execution Model section with 5 sub-sections (XVII.2.1-XVII.2.5).
- §3.1.3 tuple sub-axis additions (XVII.3 — 3 sub-axes).
- Multi-form version pinning compatibility note (XVII.4).
- Back-ingest forward-pointer (XVII.5).
- Cross-ref discipline mandate confirmation (XVII.6).

If the SKETCH skips any of these, the SKETCH-QA twin pair attacks the gap as a SUBSTANTIVE finding.

---

## Part XVIII — Ingest-all-minus-skip-list + multilingual nodes (DROP_5.3 + DROP_5b retroactive)

**Authored:** 2026-05-12 by orchestrator. **Revised 2026-05-12** — dropped prior classifier-pipeline + visibility-node-field + visibility-tuple-sub-axis content per dev simplification ("let's just do (ingest ALL) and ONLY filter on read; we ingest everything minus a small list that we code into the binary"). Kept multilingual node-field design.

### XVIII.1 — Ingest layer: ingest-all minus a hardcoded skip-list

For MVP:

- Hylla ingests EVERY file in the corpus by default — `.github/`, docker files, all `*.md`, config files, EVERYTHING. The graph holds everything (per dev's "to find issues, the graph holds EVERYTHING").
- EXCEPT a hardcoded skip-list compiled into the Hylla Go binary. Files with NO reading value for Hylla's purpose — they'd waste tokens without semantic content.
- Skip-list is **NOT configurable in MVP**. Go const slice in the binary.
- **NO** public/internal classifier in MVP. **NO** visibility node-level field. **NO** visibility tuple sub-axis. **NO** ingest-mode CLI args. **NO** LLM-driven anything at ingest time.
- **Read-time filter** via existing MCP/CLI/server mechanisms — tuple's existing sub-axes (`path_prefix`, `kinds_allow/deny`, `language_allow/deny`, `artifact_allow`, `version_pin`, etc.) authored in 5.2.

### XVIII.2 — Skip-list contents (binary Go const, MVP)

Files with no reading value for Hylla:

- **Lockfiles** (auto-generated; resolved versions surface via LSP/manifest layer): `go.sum`, `Cargo.lock`, `package-lock.json`, `yarn.lock`, `Pipfile.lock`, `Gemfile.lock`, `composer.lock`, `poetry.lock`.
- **Build outputs**: `target/`, `build/`, `dist/`, `bin/`, `out/`.
- **Vendored deps**: `node_modules/`, `vendor/`, `bower_components/`.
- **Tool caches**: `__pycache__/`, `.pytest_cache/`, `.ruff_cache/`, `.mypy_cache/`, `.next/`, `.cache/`, `.tox/`, `.nox/`, `.parcel-cache/`.
- **Binaries**: `*.exe`, `*.dll`, `*.so`, `*.dylib`, `*.a`, `*.o`, `*.class`, `*.pyc`, `*.pyo`. (WASM modules handled separately — they may have ingestable source-language origin.)
- **OS junk** (basename_literal match): `.DS_Store`, `Thumbs.db`, `desktop.ini`.
- **OS junk** (basename_prefix match): `._*` — Mac resource forks created automatically by macOS on non-HFS filesystems (FAT external drives, SMB shares, NFS mounts). Per plan-QA R1 F7 finding + SKETCH §14.5.1 5-predicate grammar (Updated 2026-05-13).
- **`.git/` internal directory** (NOT `.github/` — that IS ingested).
- **Archive files**: `*.zip`, `*.tar`, `*.gz`, `*.bz2`, `*.7z`, `*.rar`.

**Skip-list predicate grammar** (per SKETCH R3 §14.5.1, plan-QA R1 F7 absorption 2026-05-13): the binary Go const uses 5 literal-only predicates — `basename_literal` (exact filename match), `basename_suffix` (exact extension match), `basename_prefix` (exact filename prefix match — catches Mac `._*`), `dir_component` (any path component equals one of a literal set), `exact_relative_path` (exact relative-path match). NO regex; NO globs. Fail-loud at `mage test` time on cross-predicate duplicates.

### XVIII.3 — Manifests ARE ingested (not in skip-list)

Per-language dep manifests carry declarative intent and ARE ingested for dep tracking + GDD validation. See Part XIX for the full dep-tracking model. Examples:

- Go: `go.mod`, `go.work`
- Python: `requirements.txt`, `pyproject.toml`, `Pipfile`, `setup.py`, `setup.cfg`
- JS/TS: `package.json`
- Rust: `Cargo.toml`
- Java: `pom.xml`, `build.gradle`, `build.gradle.kts`, `settings.gradle`
- Swift: `Package.swift`
- Ruby: `Gemfile`
- C#: `*.csproj`, `packages.config`
- Kotlin: `build.gradle.kts`
- C/C++: `CMakeLists.txt`, `Makefile`, `meson.build`, Conan/vcpkg manifests

Effectively READ-ONLY: devs don't hand-edit (use `go mod add` / `uv add` / `npm install` / etc.); Hylla NEVER directly edits even in future Mode 3 GDD (Mode 3 invokes the tool, not the manifest text). Consumers can build their own hooks.

### XVIII.4 — Multilingual nodes (programming + human language at node level)

`language` is a node-level field, NOT just a parser-output enum:

- **Programming language** (e.g. `go`, `python`, `typescript`, `rust`) for code-corpus nodes. Enables polyglot repos (a monorepo with both Go services and Python tooling — per-node language tags so per-language adapters claim their nodes correctly).
- **Human language** (e.g. `en`, `es`, `zh`, `de`) for doc-corpus nodes. Enables multilingual docs (a project's `docs/en/`, `docs/es/`, `docs/zh/` get tagged at structural-ingestion time; cross-language concept-edges resolved by 5.6's canonical-ID mechanism).
- **Field placement**: SPEC §4.2 (node shape) gets explicit `language` field. SPEC §6.5 (language set) cross-references for valid values per corpus type.
- **Owner**: DROP_5b retroactive into 5.1's prior §6.5 + node shape (5.1 left this implicit via parser-output; DROP_5b makes it explicit).

### XVIII.5 — Multilingual single-doc handling (OPEN dev call)

When a single document contains multiple language sections (e.g. a README with English + Spanish + Chinese), two options:

- **(a) Per-language sub-nodes**: structural ingestion emits separate tier-1 nodes per language section. Cleaner; matches tier-1 split per language section. `language` field is single-value per node.
- **(b) `language` as list field**: single node tagged with multiple language values.

Recommendation: per-language sub-nodes (cleaner querying; concept-edges cross language via canonical-ID). Pending dev confirm.

### XVIII.6 — Roadmap (post-MVP; tracked in REFINEMENTS.md)

- **Configurable skip-list**: consumer `config.toml` overrides of binary-default skip-list. Post-MVP refinement.
- (Possibly post-MVP if desired) **Visibility classifier**: cheap-LLM-driven classifier returning public/private confidence — was MVP-scoped in pre-2026-05-12 design; simplified away. Post-MVP add-on if Hylla-org "context7-like info" surface demands it.
- (Possibly post-MVP) **Project/repo configs for ingest-time filter modes**.
- (If classifier is later added post-MVP) **Self-improving classifier**: accumulate classifier-LLM outputs and train a programmatic heuristic that progressively reduces LLM cost.

### XVIII.7 — Cross-sub-drop ownership boundaries

Per OWNERSHIP_CONTRACT.md §1:

- **5.3** — §6.6 ingest-all-minus-skip-list SPEC text; binary-skip-list-pattern declaration in SPEC.
- **DROP_5b retroactive** — `language` field at node level into 5.1's prior §6.5 + SPEC §4.2 node shape.
- **DROP_8+** — Go const skip-list code implementation (binary; post-DROP_5 work).
- **Read-time filter** — existing tuple sub-axes from 5.2 (no new visibility-specific sub-axis).

---

## Part XIX — Dependency tracking + version resolution + cross-corpus references (DROP_5.3 §6.7)

**Authored:** 2026-05-12 by orchestrator after dev clarification on dep-tracking model. Canonical content for NEW SPEC §6.7.

**Triggered by:** dev's HYLLA-NEXT GDD-DISCUSSIONS direction 2026-05-12 — manifests-for-GDD-validation, LSP + manifests both have value (non-redundant), unified dep model across code/docs/concepts, edge-facets + target-node-attributes pattern, cross-language deps IN MVP, cross-graph edges first-class.

### XIX.0 — REVISED 2026-05-13 — refined-hybrid (c') per Stream A research + dev decision

**The Part XIX content below is the journey; the load-bearing current position is the refined-hybrid (c') summary in this XIX.0 block + DROP_5.3 SKETCH R3 §7.** Stream A research (`workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/graphstore_v25_dep_shape.md`) discovered current Hylla DOES use `@facets` at the storage-adapter layer (schema-file-only analysis missed this). The "Option B" framing in XIX.3 below is partially-correct but Go-influenced. Three polyglot corrections lock the final shape:

- **CORRECTION 1 — 3-way universal trichotomy** (REPLACES XIX.4's `project_internal/stdlib/external` if read alongside current Hylla's 4-way `deps_project/deps_package/deps_third_party/deps_stdlib`). hylla-next adopts `deps_internal / deps_stdlib / deps_external` — language-agnostic, polyglot across code AND doc corpora.
- **CORRECTION 2 — `code.depends_on_package` collapses to facet `dep_target_kind`** on `code.depends_on`. Current Hylla's separate `code.depends_on_package` predicate is Go-influenced; hylla-next removes it; facet carries the package/module/function/type distinction.
- **CORRECTION 3 — NO stringified-JSON relation maps**. Current Hylla's `dependency_relations_project / dependency_relations_third_party / dependency_relations_stdlib: string` (JSON maps) are the dual-write anti-pattern Stream C §3 flagged. hylla-next stores per-edge metadata in `@facets` only. Stringified-JSON for OPAQUE blobs (e.g. `important_comments`) remains valid; for queryable relation metadata it's prohibited.

Additional clarifications from research:

- **`@facets(eq(...))` FILTER syntax remains UNKNOWN** (Stream A §6.1). Current Hylla uses facet RETRIEVAL (`code.depends_on @facets(async, deferred, line, col) { id }` at `storage.go:951`). FILTER syntax for "find all edges where facet=value in one DQL query" is not confirmed in v25. Builder verifies via Context7 at SPEC-author time; fallback is retrieve-and-filter-client-side.
- **`target_id` is `string @index(hash)` — NO scheme registry** (dev decision 2026-05-13). Type-prefix discriminators (`project:`, `concept:`, `paper:`, `doc:`) as convention; external-source identifiers (arxiv:, doi:, https://, etc.) as open value. Unknown "scheme" does NOT fail. Fail-loud only on structural malformation.
- **`enrichment_metadata` JSON-blob shape is REJECTED** — see SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4. Instead: 5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — `enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)` (indexed); `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int` (non-indexed — date arithmetic + counter comparisons client-side). Matches current Hylla's queryable-scalar pattern.

The historical Part XIX content below (XIX.1-XIX.12) records the journey to the refined-hybrid landing. DROP_5.3 SKETCH R3 §7 is the canonical SPEC-amendment recipe.

### XIX.1 — Why manifests get ingested (declarative intent)

LSP-derived dep info gives us "used / resolved" — what the code actually loads. Manifests (go.mod, requirements.txt, etc.) give us "declared / intent" — what the project SAYS it depends on. **Non-redundant**:

- **LSP**: in-code imports + resolved package paths + resolved versions
- **Manifests**: declared version constraints + replace directives + retract directives + toolchain version + optional/test/build deps grouping

GDD validation needs BOTH: drift detection (declared vs resolved), used-but-not-declared (compile broken), declared-but-unused (`go mod tidy` candidates).

### XIX.2 — Per-language-adapter contract expansion (DROP_5b retroactive into 5.1 §6.1)

Adapter contract today: Grammar + StructuralMapper + EnrichmentHooks + RefResolver.

Polyglot rebuild adds TWO ports:

- **DepManifestParser** (per language) — parses the language's dep manifest(s); emits Module nodes + initial dep edges with declared version info.
- **StdlibDetector** (per language) — classifies an import path as stdlib vs third-party.
  - Go: import path matches stdlib package list (no `domain.tld/` prefix).
  - Python: import name in `sys.stdlib_module_names` (Python 3.10+).
  - Rust: path starts with `std::` / `core::` / `alloc::`.
  - TypeScript/JS: Node.js builtin module list (`fs`, `path`, etc.).

### XIX.3 — Dep model: edge facets + target node attributes (Option B, current-Hylla pattern)

Source nodes carry NO `deps` slice. Deps live as outbound `depends_on` edges in graph store with `@facets`. Target nodes carry shared attributes referenced by many incoming edges.

**PER-EDGE FACETS** (on the `depends_on` predicate, per-relationship info):

- `relation_kind` enum: `imports` | `calls` | `cites` | `references` | `links_to` | `extends` | `depends_on_runtime` | `uses_type` | `relates_to` | ...
- `dep_kind` enum: `project_internal` | `stdlib` | `external` (see XIX.4 below)
- `declared_version_constraint` string: `"^1.2"` | `"v1.2.3"` | `""` (no manifest declaration)
- `declared_in` string: source manifest path or `""` if from in-code import only
- `location` Position: source-file location of the dep declaration
- `is_test_only` bool
- `is_cross_language` bool (source.language != target.language)
- `is_external_non_ingested` bool (target is URI/identifier; not a graph node yet)
- `metadata` map: free-form (DOI, citation key, arxiv ID, ISBN, etc.)

**PER-TARGET NODE ATTRIBUTES** (on target node, shared across incoming edges):

- `target_id` + graph store UID
- `target_kind`: `Module` | `Package` | `Function` | `Method` | `Paper` | `Doc` | `Paragraph` | `Concept` | `Binary` | etc.
- `target_language`: `go` | `python` | `en` | `""` (lang-agnostic)
- `is_stdlib` bool (target IS stdlib; meaningful for code modules only)
- `resolved_version` string
- `canonical_metadata`: registry URL, ISBN, DOI prefix, module path, etc.

**Cost rationale**: graph store optimizes graph traversal; `@facets` directive surfaces edge metadata in the SAME query as edge traversal — not a separate db call. Target deduplication (Module(cobra) stored once, referenced by many edges) wins on storage + update efficiency. Pay the cost in TRAVERSAL, not in storage.

### XIX.4 — dep_kind trichotomy (lang-agnostic)

Same enum across code + docs. Docs effectively use 2 of 3 values (`stdlib` only meaningful for code Modules):

- `project_internal` — target within same artifact_ref / project boundary.
- `stdlib` — target is language stdlib (code only).
- `external` — anything else (third-party code, external papers, external docs, cross-language deps, etc.).

Lang doesn't determine dep_kind; **project membership** does. `target_language` is a SEPARATE attribute on target node. `dep_kind` computed at edge-creation time and stored as facet for fast filtering without re-traversing to target.

### XIX.5 — Test-dep direction (DAG direction note)

Tests carry outbound `depends_on` edges to:

- (a) **Code under test** (function / method / struct being tested) — relation_kind = `calls` or `uses_type` typically.
- (b) **External deps the tests use** — testing framework, mock libraries, fixtures, snapshot baselines.

Production code does **NOT** carry inbound edges from tests (no inverse). LSP + tree-sitter detect this direction natively via build tags / file naming conventions / `#[cfg(test)]` / `_test.go` suffix / etc. The `is_test_only: true` facet on the edge marks the dep as test-only.

Per dev clarification 2026-05-12: this enables future dead-code-detection algorithms (post-MVP) that detect "graph navs that only cycle to tests or don't cycle at all" — see REFINEMENTS.md post-MVP entry.

### XIX.6 — Two-pass dep resolution per ingest

**Pass 1 — Manifest parsing**: `DepManifestParser` reads each manifest. Emits Module nodes + declared-version `depends_on` edges (relation_kind=`imports`, declared_in=manifest_path, declared_version_constraint=manifest declaration).

**Pass 2 — Source-code import resolution**: tree-sitter + RefResolver/LSP parses imports in source. Resolves each import to:

- **stdlib node** (target.is_stdlib=true, dep_kind=`stdlib`)
- **manifest-declared Module node** (dep_kind=`external`, declared_version_constraint inherited from Pass 1)
- **in-project node** (dep_kind=`project_internal`)
- **UNDECLARED but present** — compile-error candidate; fail-loud per standing principle.

**Reconciliation** surfaces drift candidates (declared-but-unused, used-but-not-declared, version mismatch). All queryable via graph store `@facets`.

### XIX.7 — Cross-language deps (MVP schema; phased detection)

Schema supports day-one via `is_cross_language: true` + `target_language` facet/attribute split.

**MVP detection** (high-confidence cases):

- **FFI declarations**: `cgo` blocks in Go; `extern "C"` in C++; `ctypes` calls in Python; FFI in Rust.
- **Subprocess literals**: `subprocess.run(['/usr/bin/foo', ...])` or `os.exec.Command("foo")` with literal binary names.
- **WASM imports**: `import("./module.wasm")` in TS/JS pointing at a WASM bundle.
- **Build-tool invocations**: Makefile's `gcc foo.c`, `cargo build`, build-script content.

**Post-MVP detection** (lower-confidence cases):

- Dynamic invocation / runtime FFI
- Generated code
- Reflection-driven calls
- Plugin systems

### XIX.8 — Cross-graph + cross-artifact + external-non-ingested

**Cross-graph edges** (per dev's "biology and math" concept-mapping example): `target_id` namespaced (e.g. `graph:biology/concept:dna-replication`). Concept-edges traverse graph boundaries naturally via graph store predicate-prefix-per-shadow (5.6 territory).

**Cross-artifact**: `target_id` namespaced with artifact version (e.g. `github.com/foo/bar@v1.2.3:internal/baz/Func`). A node in `hylla@main` can `depends_on` a node in `tillsyn@v2.1`.

**External non-ingested**: `target_id` is a URI/identifier scheme (e.g. `arxiv:1234.5678`, `doi:10.1234/...`, `pypi:cobra`, `https://...`). Edge facet `is_external_non_ingested: true`. Target may be a stub node OR just an identifier; future ingest of the target source promotes stub to full node + the edge retains validity.

### XIX.9 — Doc-side dep semantics (same edge model)

Doc/paper corpora use the SAME `depends_on` edge type with facets distinguishing semantics:

- **Paper paragraph cites another paper via arxiv**: edge `{relation_kind: cites, dep_kind: external, is_external_non_ingested: true, metadata: {arxiv_id: "1234.5678", citation_key: "Smith2023"}}`. Target Paper node (if ingested) or arxiv URI stub.
- **README links to external URL**: edge `{relation_kind: links_to, dep_kind: external, is_external_non_ingested: true, metadata: {url: "https://..."}}`.
- **README references in-repo doc**: edge `{relation_kind: references, dep_kind: project_internal}`. Target is in-graph Doc node.
- **Concept-edge biology→math**: edge `{relation_kind: relates_to, dep_kind: external, metadata: {confidence: 0.7, algo_id: "concept-extract@v0.3"}}`. Target Concept(math) in math graph.

### XIX.10 — LSP-driven where strong; grammar-walk fallback elsewhere

Tier-1 MVP languages (Go, Python, TypeScript, Rust) have strong LSPs; use LSP-driven resolution for in-code imports.

Tier-2 / post-MVP languages without strong LSPs (PHP, Scala, Elixir, Bash, Lua, Dart, Zig, Haskell) fall back to grammar-walk-only (tree-sitter import detection + manifest cross-ref; no LSP). Per 5.1's "grammar-walk-fallback noted as reduced-precision alternative."

### XIX.11 — GDD validation use cases built on this model

- **Drift detection**: `declared_version_constraint` (edge facet from Pass 1) vs `resolved_version` (target node) — compare.
- **Used-but-not-declared**: in-code imports (Pass 2) with no matching manifest declaration (Pass 1) — fail-loud config-error.
- **Declared-but-unused**: manifest declarations (Pass 1) with no in-code import (Pass 2) — `go mod tidy` candidate; warning.
- **Cross-language dep audit**: filter edges where `is_cross_language: true` — surface for review.
- **External-non-ingested surface**: filter edges where `is_external_non_ingested: true` — list targets that could be ingested (papers, docs).

### XIX.12 — Cross-sub-drop ownership boundaries

- **5.3** — §6.7 SPEC text (edge-facets schema + target-node-attributes schema + dep_kind trichotomy + test-dep direction + cross-language + cross-graph + external-non-ingested + GDD validation use cases).
- **DROP_5b retroactive** — DepManifestParser + StdlibDetector ports added to 5.1 §6.1 adapter contract.
- **5.6** — Per-language DepManifestParser implementations registered in algo registry. Post-MVP cheap-LLM classifier algorithms (if added later) also live in algo registry.
- **5.5** — Config cascade for any consumer-configurable patterns (post-MVP; e.g. configurable skip-list, configurable manifest parser preferences).

---

## Part XX — Doc-side parsing strategy: 3-layer hybrid (ta-as-library + LLM-shape-classification + line-count fallback)

**Authored:** 2026-05-13 by orchestrator after Stream B (doc parsing library matrix) + Stream D (ta polyglot requirements) + dev correction on ta-as-library path.

**Triggered by:** dev rejection of goldmark + ta-as-MCP-composition (Stream B's pre-dev-pivot recommendation) in favor of ta-as-library — versioned + `go mod` consumable. Dev quote 2026-05-13: *"ta we control as an org. So i prefer making ta a dep. … we can make versioned ta and hylla can go mod use it!"*

**Authoritative reference**: `POLYGLOT_REQUIREMENTS_FOR_TA.md` (at polyglot-foundation root; dev moves to `ta/main/POLYGLOT_REQUIREMENTS.md` manually per cross-repo write block). DROP_5.3 SKETCH R3 §14.21-§14.23 + §5 declare the doc-side architecture; this Part XX captures the design substrate.

### XX.1 — 3-layer doc-side architecture

For every unstructured-doc file type hylla-next ingests (`.md`, `.pdf`, `.docx`, `.txt`, plus academic-paper PDFs), three layers of structural extraction try in order:

- **Layer 1 — ta with extended shapes (deterministic, structured-content path)**: ta exposes a canonical 22-entry shape-enum (paragraph, table, figure, equation, citation, heading-N, list, code-block, blockquote, image, link, figure-caption, abstract, footnote, reference-entry, definition-list, frontmatter, raw-html, etc. — full enumeration in `POLYGLOT_REQUIREMENTS_FOR_TA.md` §4). Per-format ta backend (md / pdf / docx / txt) emits shapes deterministically when content is well-formed. Each shape has a stable hierarchical ID via ta's `<type>.<chain>` address scheme. **Preferred path; works when content is structured.**

- **Layer 2 — LLM-shape-classification fallback (deterministic-within-model-version, structured-content-ambiguous path)**: when Layer 1's extraction is ambiguous (academic PDFs without explicit structure, mixed-content blocks, unfamiliar formats), ta exposes a `ChunkClassifier` interface that lets a consumer-supplied LLM classify chunks against the shape-enum. ta provides: prompt template, closed-enum schema, JSON-response parser. ta does NOT ship an LLM client (consumer chooses provider). Determinism contract: temperature-zero + JSON-mode + stable shape-enum → identical output within a single model version. **Drift across LLM-version updates is documented limitation.**

- **Layer 3 — line-count chunking ultimate fallback (deterministic-per-file-version, no-structure path)**: when both Layer 1 and Layer 2 fail (truly unstructured content, scanned PDFs, formats with no parser), ta supports `ChunkByLines(buf, opts)` returning chunks with IDs `<file-path>:L<line-start>-L<line-end>` or `<file-path>:B<byte-start>-B<byte-end>`. Deterministic per-file-version; not stable across rewrites; **accepted limitation for papers/static content**.

### XX.2 — Cultural shift: incentivize structured authoring

Per dev observation 2026-05-13: *"we hope that with [hylla] as a mental model in the world, people will do md and coding docs in a highly structured way!"* Layer 1 is the preferred path; consumers writing well-structured content get deterministic cross-version-stable IDs. Layers 2-3 are graceful degradation for legacy / unstructured content.

### XX.3 — ta as the unified parsing + editing library

hylla-next consumes ta as a Go module dependency (`go mod` require). ta provides BOTH parsing (Layer 1) AND structured editing (Mode 3 GDD — `record.Backend` interface with `Splice` byte-accurate replacement). The MCP-composition path (ta-as-MCP-client) is REJECTED in favor of ta-as-library.

This requires:

- **ta `internal/` → `pkg/` restructure** — current ta has all packages under `internal/` (Apache-2.0 license, Go 1.26.2 module). The restructure is a prerequisite for hylla-next library consumption. Full plan in `POLYGLOT_REQUIREMENTS_FOR_TA.md` §8 (15-package inventory with restructure verdicts).
- **Polyglot extension of ta's backends** — current ta has ATX-Markdown + TOML backends only. Per-format backends for `.pdf` (pdfcpu wrap), `.docx` (nguyenthenguyen/docx wrap pending license verify), `.txt` (stdlib), plus shape-enum extension on `.md` (goldmark wrap internally for richer AST). Full milestone roadmap in `POLYGLOT_REQUIREMENTS_FOR_TA.md` §11 (~10-15 sprints for M1-M9).
- **Dep-license alignment** — ta is Apache-2.0; hylla-next is open. Library licenses verified by adapter-drop owners (DROP_16+) before adoption: pdfcpu (likely Apache 2.0), nguyenthenguyen/docx (pending), goldmark (likely MIT). unioffice REJECTED per Stream B (commercial metered-key).

### XX.4 — Per-format adapter mapping in hylla-next

hylla-next SPEC §6.1 declares the polyglot adapter contract. Doc-side adapters live at `internal/lang/<format>/` and implement ports the ingest layer talks to. Each adapter is a thin wrapper over ta's per-format backend:

| hylla-next adapter | ta package consumed |
|---|---|
| `internal/lang/md/adapter.go` | `ta/pkg/backend/md` + `ta/pkg/record` |
| `internal/lang/pdf/adapter.go` | `ta/pkg/backend/pdf` (new per ta polyglot M5) |
| `internal/lang/pdf-academic/adapter.go` | `ta/pkg/backend/pdf` + `ta/pkg/classify` (Layer 2 LLM-shape-classification) |
| `internal/lang/docx/adapter.go` | `ta/pkg/backend/docx` (new per ta polyglot M6) |
| `internal/lang/txt/adapter.go` | `ta/pkg/backend/txt` (new per ta polyglot M4) |
| `internal/lang/<other>/adapter.go` | `ta/pkg/chunk` (Layer 3 line-count fallback) |

Doc-side per-format adapter implementations ship in DROP_16+ per-format adapter drops AFTER ta's `internal/` → `pkg/` restructure lands.

### XX.5 — Cross-sub-drop ownership boundaries (Part XX)

- **DROP_5.3** — SPEC §4.2.X doc.* / concept.* / paper.* type-family stubs (universal predicates only; no per-type concrete predicates).
- **DROP_5b retroactive** — DepManifestParser + StdlibDetector + per-language `IDBuilder` ports added to 5.1 §6.1 adapter contract. PLUS doc-side adapter port additions to the same contract.
- **DROP_16+** — per-format adapter implementations consuming ta `pkg/` packages.
- **ta-side roadmap** — `internal/` → `pkg/` restructure + polyglot extension milestones M1-M9 per `POLYGLOT_REQUIREMENTS_FOR_TA.md`. ta's owner (dev) decides timing.

### XX.6 — Format defer set for hylla-next MVP

Per Stream B + dev decision: hylla-next MVP doc-side covers `.md` (ta with goldmark internal) + `.pdf` general (ta with pdfcpu) + `.txt` (ta with stdlib) + `.docx` (ta with nguyenthenguyen/docx pending license). **DEFERRED**:

- `.doc` legacy Word binary — subprocess `libreoffice --headless --convert-to docx` OR scope-out entirely.
- `.rst`, `.adoc`, `.org` — no pure-Go libraries surfaced; defer to post-MVP.
- Academic-paper PDFs — no Go-native academic parser; Layer 2 LLM-shape-classification fallback covers MVP need.

Defer set tracked in `REFINEMENTS.md` post-MVP entries.

### XX.7 — Determinism guarantees per layer

| Layer | Determinism | Cross-version stability |
|---|---|---|
| Layer 1 (ta structured) | Bit-for-bit deterministic given identical bytes. | Stable when content structurally identical; section IDs follow heading slugs. |
| Layer 2 (LLM-shape-classification) | Deterministic within single LLM model version (temp=0 + JSON-mode + closed-enum). | May drift across LLM-version updates; ta records model ID for audit. |
| Layer 3 (line-count) | Bit-for-bit deterministic given identical bytes. | NOT stable across edits; line numbers shift. Accepted limitation. |

Cultural framing per dev 2026-05-13: papers don't get updated that often; structured content is encouraged; Layer 3 is the safety net.

### XX.8 — Tier-1 locator contract: byte-range + drift hashes (supersedes Layer-3 "line numbers shift" limitation for code/text formats)

Per dev decision 2026-05-27 (Båge round-trip-editor coupling): the XX.7 Layer-3 "line numbers shift — accepted limitation" framing is the right call for **lossy/paper-PDF formats**, but it is NOT acceptable for **code + Tier-1 text formats** (md/toml/yaml/json/latex/etc.) that a round-trip editor (**Båge**, `bage/main/`) must locate and edit precisely. For those formats, every tree-sitter Tier-1 node carries a **locator bundle** instead of relying on volatile line numbers:

- **Per-node:** `file_path`, `start_byte`/`end_byte` (the authoritative locator), `start_line`/`end_line`/`start_col`/`end_col` (derived display + LSP range), `region_hash` (normalized per-node content fingerprint — NOT a byte-offset gate).
- **Per-file (TWO hashes — dev decision 2026-06-01, replaces the single normalized `file_content_hash`):** `file_raw_hash` (xxHash64 of RAW bytes — the AUTHORITATIVE byte-offset-validity gate; byte offsets cannot survive normalization) + `file_norm_hash` (xxHash64 of normalized bytes — drift CLASSIFIER: raw-mismatch + norm-match ⇒ whitespace-only ⇒ cheap re-resolve; norm-mismatch ⇒ real content drift).

**Key principle (from `can1357/oh-my-pi` hash-anchored-edit research, 2026-05-27):** stable identity = node ID, never the byte range; the byte range is valid only while the file still hashes (raw) to `file_raw_hash`; on drift, reject-or-rebase (exact-alignment replay against a cached snapshot, `fuzzFactor=0`), never silently slide an edit onto the wrong region. Both Hylla and the consumer hash with the SAME normalization (LF + strip-BOM + strip-trailing-horizontal-ws + xxHash) or every drift check is a false positive.

This makes line numbers a *display convenience*, not the locator — so the XX.7 "line numbers shift" instability no longer blocks round-trip editing for code/text. Updated determinism row:

| Layer | Determinism | Cross-version stability |
|---|---|---|
| Layer 4 (byte-range + xxHash drift gate) | Bit-for-bit deterministic given identical bytes. | **Stable across edits** — node ID is the stable handle; byte range refreshed on incremental re-ingest; `file_raw_hash` gates byte-offset validity, `file_norm_hash` classifies drift. Round-trip-safe. |

Authoritative contract: SPEC §6.7.5 + §6.7.6 (coordinator) + §6.7.7 (rename) (Hylla side) + `bage/main/HYLLA_NODE_CONTRACT.md` (Båge-consumer side). markitdown (researched 2026-05-27) is confirmed one-way docx→md with zero locators — usable for read-only ingest, NOT for write-back; docx/OOXML round-trip stays out of scope and carries `Position == nil`. **Read path RESOLVED (dev decision 2026-06-01):** integrated Båge reads via an in-process `StoragePort` call (NOT raw graph store, NOT MCP), so graph store predicate names stay internal and need not be frozen as a cross-repo API — SPEC §6.7.6.

**Owner:** a parser-independent **node-locator-contract drop** (DTO + schema.dql + adapter project/decode + round-trip test + SPEC §6.7.5 amendment), sequenced BEFORE the per-language parser-adapter drops that populate the bundle via Båge's `ParserPort`. (Read-path question RESOLVED 2026-06-01 — in-process `StoragePort`; predicate names stay internal; see HYLLA_NODE_CONTRACT.md §5 + SPEC §6.7.6.)

---

## Closing — what's NOT in this doc

- **SPEC.md actual diff**: produced by the DROP_5 SKETCH + plan + build cycle. This doc is the input.
- **Specific algorithm choices** (which embedder model, what threshold, etc.): rebuild-drop scope per IX.1.
- **PDF preprocessing**: deferred per SPEC §11.13.
- **HTTP+WS API**: dropped per SPEC §1.1.1 (stdio-only).
- **Authentication / cloud boundary**: scoped to SPEC §9, not revised here.

This doc IS the input to DROP_5 (SPEC revision). When DROP_5 closes, SPEC.md absorbs all the changes named in XII.3 and this doc can stay as the historical record of the design discussion that produced the revision.
