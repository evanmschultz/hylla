# DROP_5.3 — Concept extraction + cascade ORDER + ingest-all-minus-skip-list + dep-tracking refined-hybrid + doc-side type families (SKETCH R3)

**Status**: R3 clean rewrite — supersedes R2 in full per dev directive 2026-05-13 ("clean and clear, NO old or misleading context"). R2 lives in git history at commit `0d468a4` and earlier.
**Audience**: dev (sign-off on §14 LOCKS) + planner subagent for PLAN R2 + plan-QA R2 twins.
**Source contracts**: design notes Parts IV / IX.2 / IX.4 / XVIII / XIX (revised) / XX (NEW — doc-side parsing); current SPEC.md §3.1.3 + §4.11 + §6.3; `RESEARCH/` deliverables A-E; ta polyglot requirements at `POLYGLOT_REQUIREMENTS_FOR_TA.md`; OWNERSHIP_CONTRACT.md §1 + §6.
**R3 absorbs**: all 5 research streams (A DGraph dep-shape; B doc parsing libraries; C Hylla audit; D ta polyglot reqs; E ID-gen + parent_id + tail_symbol) + 8 dev-confirmed design decisions + plan-QA R1 findings (P1.1-P1.8 + F1-F15 + F19).

This SKETCH is the DECISION + AMENDMENT-RECIPE document. Rationale lives in `RESEARCH/`. PLAN R2's A-bullets are the build-time verification gates.

---

## §1 Goal

5.3 amends `SPEC.md` to land:

- **§4.11 reframe** — LLM-driven concept extraction flow replacing "auto-create" framing.
- **§4.1.1 NEW** — `enrichment_*` family as 5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — NOT a JSON sub-field wrapper. The `enrichment_metadata` JSON-blob framing is REJECTED per LOCK §14.3.
- **§4.2.X NEW** — `doc.*` / `concept.*` / `paper.*` type families (stubs only; concrete predicates in DROP_16+).
- **§4.X NEW** — re-review cadence shape (consumer-configurable lane).
- **§1.2.4.5 NEW** — `summary_policy.doc_files` rule (the rule 5.2 registered as keypath-pending).
- **§1.1.17 NEW (stub)** — bottom-up cascade ORDER invariant; full clauses 5.7-owned.
- **§6.3 amend** — bottom-up topological cascade ORDER + SCC + multi-root + ancestor-only merge.
- **§6.6 amend** — ingest-all-minus-binary-skip-list with 5-predicate skip-list grammar (literal-only; no regex; no globs).
- **§6.7 REPLACE** — dep-tracking refined-hybrid (c'); existing ta-patterns prose archived to `RESEARCH/ta_inspiration_history.md`.

After 5.3, hylla-next has a polyglot-coherent SPEC for concept extraction + cascade order + ingest scope + dep tracking + doc-side type families. Per-format adapter implementations land in DROP_16+ via ta (per `POLYGLOT_REQUIREMENTS_FOR_TA.md`).

---

## §2 Boundary invariants — what 5.3 does NOT do

- **§2.1 No concurrent execution model.** ORDER is the dep-constraint graph. EXECUTION (ready-queue scheduler, goroutine pool sizing, multi-tenant dispatch) is 5.7's §1.1.17 full clauses + §7. 5.3 lands §1.1.17 SLOT + invariant paragraph stub only; 5.7 expands.
- **§2.2 No decision-maker LLM pattern for non-code corpora.** DM-LLM pattern is 5.7's §7.3.
- **§2.3 No concept-node identity fields.** `slug`, `aliases`, `external_refs` are 5.6's lane.
- **§2.4 No algorithm registry entry shape.** Entry shape is 5.6's §4.3.
- **§2.5 No `[concepts.<id>]` config storage.** Config cascade storage is 5.5.
- **§2.6 No multi-tenant dispatch quotas.** 5.7's scope.
- **§2.7 No Go code.** SPEC.md amendments only; `mage check` trivially green.
- **§2.8 No skip-list binary const implementation.** 5.3 declares the SPEC pattern + predicate grammar; Go-const lives in DROP_8+.
- **§2.9 No per-format adapter implementations.** 5.3 declares the doc-side TYPE FAMILIES (`doc.Doc`, `doc.Section`, etc.); per-format adapter implementations (md via ta, pdf via pdfcpu wrap, etc.) ship in DROP_16+ adapter drops.
- **§2.10 No DepManifestParser / StdlibDetector implementations.** 5.3 names the ports in §6.7; 5.1 retroactive (DROP_5b) adds them to the §6.1 adapter contract.
- **§2.11 No code.Block decomposition into language-neutral core + per-language extension.** Per Stream C §3 + dev decision: decomp lands in DROP_5b retroactive into 5.1 §4.2; 5.3 does NOT author the decomposition.

---

## §3 SPEC §4.11 — LLM-driven concept extraction

### §3.1 Flow

The amended §4.11 declares the 6-step LLM-driven production flow:

1. LLM processes tier-1 node summary + content + docstring.
2. LLM identifies concept references.
3. LLM emits candidate concept-edges with model-reported confidence scores.
4. Hylla persists edges with `algo_provenance=llm-concept-extraction@<model-id>@<prompt-version>` and `confidence=<model-score>`.
5. Periodic re-review hooks on the consumer-configurable cadence (§4.X).
6. Human-curated overrides land as separate edges with `algo_provenance=human-curated`, `confidence=1.0`.

No "auto-create" vocabulary remains in §4.11.

### §3.2 Human-curated override semantics

Default: human-curated wins (confidence=1.0 is ceiling). `trust.algo_provenance_allowlist` enforces preference where consumers want stricter filtering.

### §3.3 Cross-language docs↔code framing

The cross-language docs↔code framing in §4.11 names the concept's canonical slug per §4.10 as the join key. NOT a workflow-drop-ID reference.

### §3.4 Operation-path forward-refs

§4.11 operation paths anchor to `[FUTURE §1.1.17]` and `[FUTURE §7]` using bracket-marker form. DROP_5b absorbs retroactively.

**Evidence cite**: design notes Part IV.1.

---

## §4 SPEC §4.1.1 — `enrichment_metadata` as 5 sibling top-level predicates

**REPLACEMENT from R2's JSON-wrapper proposal. Per Stream A §3 + Stream C §6.7 + dev decision 2026-05-13.**

### §4.1 Schema declaration

The amended SPEC declares 5 sibling top-level scalar predicates on every enriched graph node (DROP the JSON-wrapper framing entirely):

```
enrichment_algo_provenance: string @index(hash) .
enrichment_algo_version: string @index(hash) .
enrichment_review_due: bool @index(bool) .
enrichment_last_reviewed_at: datetime .
enrichment_review_pass: int .
```

NO `enrichment_metadata: string` (JSON blob) predicate. NO `@index` on JSON sub-field (DGraph v25 does not support; current Hylla never does it).

### §4.2 Field semantics

- `enrichment_algo_provenance` — string pointer to algorithm registry entry (5.6's §4.3). Queryable via `eq(enrichment_algo_provenance, "<provenance-string>")`.
- `enrichment_algo_version` — string version dimension. Queryable for re-review candidacy ("which nodes were enriched by a stale version?").
- `enrichment_review_due` — boolean flag set when a node needs re-enrichment. Primary hot-path query: `@filter(eq(enrichment_review_due, true))`.
- `enrichment_last_reviewed_at` — datetime. Non-indexed; date arithmetic happens client-side.
- `enrichment_review_pass` — int monotonic counter. Non-indexed.

### §4.3 Pattern fidelity

Matches current Hylla's pattern for queryable scalar metadata (`task_status: string @index(hash)`, `enrichment_status: string @index(hash)`, `summary_available: bool @index(bool)` — schema lines 94, 131, 133).

### §4.4 Distinction from edge-level `algo_metadata`

The edge-level `algo_metadata` field (design notes Part IX.4 — algorithm-specific parameters like `{"embedder_model": "starcoder-1.3b", "threshold": 0.78}` on `depends_on` and other edges) is a DISTINCT field. The `enrichment_*` namespace prevents name collision.

**Evidence cite**: `RESEARCH/dgraph_v25_dep_shape.md` §3 + §5.2; `RESEARCH/hylla_audit.md` §3 + §6.7.

---

## §5 SPEC §4.2.X — `doc.*` / `concept.*` / `paper.*` type families (NEW)

Per Stream C §3 (no doc/concept/paper types in current Hylla) + dev decision 2026-05-13 (author type-family stubs only in 5.3).

### §5.1 Type-family declarations

5.3 declares the following type-family stubs in SPEC §4.2.X. Concrete predicate enumeration per type is DEFERRED to per-format adapter drops (DROP_16+). The stubs commit hylla-next's polyglot type-family namespace.

- **`doc.Doc`** — root container for a document (markdown file, PDF, docx, txt, etc.).
- **`doc.Section`** — heading-anchored container (per ta's address scheme; see §10).
- **`doc.Paragraph`** — leaf prose block.
- **`doc.CodeBlock`** — fenced or indented code with optional `language` attribute.
- **`doc.List`** + **`doc.ListItem`** — ordered/unordered list container + item.
- **`doc.Table`** + **`doc.TableRow`** + **`doc.TableCell`** — tabular data.
- **`doc.Blockquote`** — quote container.
- **`doc.Image`** — embedded image reference.
- **`doc.Link`** — hyperlink leaf.
- **`doc.Figure`** + **`doc.FigureCaption`** — image+caption pair (academic papers).
- **`doc.Equation`** — math (LaTeX/MathML inline; academic).
- **`doc.Citation`** — inline citation reference (academic).
- **`doc.ReferenceEntry`** — bibliography list entry.
- **`doc.Abstract`** — paper abstract container.
- **`doc.Footnote`** — numbered footnote body.
- **`doc.DefinitionList`** — term/definition pairs.
- **`doc.Frontmatter`** — YAML/TOML metadata block at file head.
- **`concept.Concept`** — extracted concept node.
- **`paper.Paper`** — academic paper container.
- **`paper.Reference`** — cited external paper.

(The full 22-entry shape-enum is in `POLYGLOT_REQUIREMENTS_FOR_TA.md` §4.1. ta produces these shapes from per-format parsing per Stream D.)

### §5.2 Common predicates per type-family (universal layer only)

All `doc.*` / `concept.*` / `paper.*` types share the universal predicate set authored in §4.1 + §4.1.1 + §4.2 (current SPEC § 4.2 universal predicates plus the new `enrichment_*` family).

Plus type-family-specific universals authored in 5.3:

- `node_language: string @index(hash) .` — language identifier (e.g. `en`, `es`, `zh`, `go`, `python`, `<empty>`). Per-language nuance lives here, NOT as ID-prefix (per dev decision 3.5).

### §5.3 Per-type predicates deferred

5.3 declares the TYPE FAMILY EXISTS. The full predicate set per type (e.g. `doc.Section.heading_level: int`, `doc.Table.column_count: int`, `paper.Paper.doi: string @index(hash)`, etc.) lands in per-format adapter drops (DROP_16+) as ta's polyglot extension matures.

**Evidence cite**: `RESEARCH/hylla_audit.md` §3 (current Hylla lacks doc.* / concept.* / paper.* types); `RESEARCH/ta_polyglot_summary.md` §A §4 (canonical shape-enum from ta polyglot requirements); `POLYGLOT_REQUIREMENTS_FOR_TA.md` §4.

---

## §6 SPEC §6.3 — bottom-up cascade ORDER

### §6.1 Level assignment

- **Level 0** = nodes with NO project-internal deps (leaves).
- **Level N** = nodes whose dep-set includes Level-(N-1) nodes.

### §6.2 ORDER invariant

Parent enrichment MUST NOT begin until ALL of its dep-set is in status `enriched`. The dep-set is defined per the refined-hybrid pattern (§7): denormalized scalar lists (`deps_internal`, `deps_stdlib`, `deps_external`) plus typed `[uid] @reverse` edges.

### §6.3 Multi-root

Repos with multiple top-level packages (no shared root) run N independent cascade enrichments concurrently — one per root. No synthetic repo-root node injected.

### §6.4 Cyclic deps — SCC-collapse

When the dep-graph contains a cycle, Hylla collapses the strongly-connected component (SCC) to a single enrichment unit. All SCC-member nodes enriched together in one combined LLM context call. SCC marker recorded.

A cross-level cycle (not within an SCC) is a config-error fail-loud — Hylla halts enrichment for the affected subtree.

### §6.5 Merge-cascade ancestors-only

When node X merges into live, X's children are NEVER re-enriched as part of the merge cascade. Cost-bound invariant: O(depth × cost).

Sibling-edge update clarification: concept-edges are properties of the source node (X). Removing/updating an edge during X's re-enrichment does NOT write to the target node (S). DGraph's inverse-query path traverses the edge in either direction without S-side denormalization. Hylla does NOT materialize denormalized inverse-edge fields on sibling nodes.

### §6.6 Forward cross-refs

§6.3 boundary sentence: *"The ORDER is the dependency constraint graph. The EXECUTION MODEL — concurrent dispatch, scheduling, pool sizing — is per §1.1.17 and `[FUTURE §7]`."*

§1.1.17 is now a real anchor (per §11 below); `[FUTURE §7]` remains a bracket-marker absorbed by DROP_5b.

**Evidence cite**: design notes Part IV.2 + Part XI.

---

## §7 SPEC §6.7 — dep-tracking refined-hybrid (c') [REPLACES existing §6.7 ta-patterns prose]

**REPLACEMENT — existing SPEC §6.7 ta-patterns content is archived to `RESEARCH/ta_inspiration_history.md` per dev decision 2026-05-13 (§3.8 prior turn).**

Per Stream A: current Hylla DOES use `@facets` at storage layer (`storage.go` lines 515-526, 546-561, 829, 951). The pure-"no facets" framing in prior R2 was wrong. Refined-hybrid (c') with three polyglot corrections is the chosen shape.

### §7.1 Three layers

1. **Denormalized scalar-list predicates** — filter-by-membership (fast `@index(exact)` queries).
2. **Typed `[uid] @reverse` edges** — graph traversal.
3. **@facets on edges** — queryable per-edge attributes (retrieval confirmed in current Hylla; FILTER syntax `@facets(eq(...))` UNKNOWN — see §7.5).

NO stringified-JSON relation maps. Anti-pattern per Stream C §3.

### §7.2 3-way dep_kind trichotomy (POLYGLOT correction from current Hylla)

Current Hylla uses 4-way Go-influenced split (`deps_project / deps_package / deps_third_party / deps_stdlib`). 5.3 collapses to 3-way universal trichotomy:

```
deps_internal: [string] @index(exact) .
deps_stdlib: [string] @index(exact) .
deps_external: [string] @index(exact) .
```

- `deps_internal` — target within same artifact_ref / project boundary (universal across all languages + doc corpora).
- `deps_stdlib` — language stdlib (empty list for languages without a clear stdlib boundary).
- `deps_external` — everything else: third-party libraries, external papers, cross-language deps, cross-artifact deps, cross-corpus refs.

Language does NOT determine `dep_kind`; PROJECT MEMBERSHIP does.

### §7.3 Typed edges (polyglot corrections from current Hylla)

5.3 declares the universal typed-edge layer for code AND doc-side:

**Code-domain** (universal naming):
```
code.contains: [uid] @reverse .
code.depends_on: [uid] @reverse .
code.defines_value_of: [uid] @reverse .
```

`code.depends_on_package` (current Hylla schema:103) COLLAPSES to facet `dep_target_kind` (package/module/function/type) on `code.depends_on`. Polyglot correction.

**Doc-domain** (NEW):
```
doc.contains: [uid] @reverse .
doc.cites: [uid] @reverse .
doc.references: [uid] @reverse .
doc.links_to: [uid] @reverse .
```

**Concept-domain** (NEW):
```
concept.relates_to: [uid] @reverse .
concept.is_a: [uid] @reverse .
concept.part_of: [uid] @reverse .
```

**Cross-domain** (NEW, sparse use):
```
cross.mentions: [uid] @reverse .
cross.implements: [uid] @reverse .
```

### §7.4 Edge facets (per-edge queryable attributes)

Facets on `code.depends_on`, `doc.cites`, `concept.relates_to`, etc. carry language-agnostic per-edge metadata:

- `relation_kind` — string (calls / imports / cites / extends / references)
- `dep_kind` — string (internal / stdlib / external — matches §7.2 trichotomy)
- `dep_target_kind` — string (package / module / function / type) — replaces `code.depends_on_package` separate predicate
- `target_language` — string (`go`, `python`, `en`, etc. — meaningful for cross-language; empty for same-language)
- `is_test_only` — bool
- `is_cross_language` — bool
- `is_external_non_ingested` — bool
- `module_version` — string
- `line` — int (source-file position)
- `col` — int (source-file position)
- `declared_in` — string (source manifest path)

Per Stream A §2.1: facets are NOT declared in DGraph schema — they're mutation-time edge attributes. Current Hylla writes facets via `formatFacets` / `formatPackageFacets` (`storage.go:515-526, 546-561`) and reads them via `code.depends_on @facets(...)` queries.

### §7.5 `@facets(eq(...))` filter syntax — UNKNOWN, builder must verify

Per Stream A §6.1 + plan-QA F19: DGraph v25 `@facets(eq(...))` filter syntax for "find all edges where facet=value in one DQL query" remains UNVERIFIED in Context7 budget. Two paths:

- **Path A**: builder verifies via Context7 + DGraph release notes at SPEC-author time. If supported, SPEC text commits the syntax. If not, SPEC text declares retrieve-then-filter-in-Go pattern (matches current Hylla).
- **Path B** (fallback): SPEC text uses retrieve-and-filter-client-side pattern regardless. Future drop revisits if v25+ adds the filter syntax.

5.3 PLAN A-bullet directs builder to attempt Path A; escalate to orch if Context7 still inconclusive.

### §7.6 Two-pass dep resolution

- **Pass 1 — Manifest parsing**: `DepManifestParser` reads each manifest. Emits Module nodes + declared-version `depends_on` edges (relation_kind=`imports`, declared_in=manifest_path, declared_version_constraint=manifest declaration).
- **Pass 2 — Source-code import resolution**: tree-sitter + RefResolver/LSP parses imports in source. Resolves each import to stdlib / manifest-declared / in-project / undeclared-fail-loud targets.

Reconciliation surfaces drift candidates. Both passes run concurrently per `[FUTURE §1.1.17]` / `[FUTURE §7]`.

### §7.7 Test-dep direction (DAG asymmetry)

Tests carry OUTBOUND `depends_on` edges to (a) code under test and (b) external test deps. Production code does NOT carry inbound edges from tests. LSP + tree-sitter detect test direction natively. The `is_test_only: true` facet on edges marks test-only deps.

### §7.8 Cross-language deps

Schema supports day-one via `is_cross_language: true` facet + `target_language` attribute on target nodes. MVP detection: FFI declarations, subprocess literals, WASM imports, build-tool invocations. Post-MVP: lower-confidence cases.

### §7.9 Cross-graph + cross-artifact + external-non-ingested

`target_id: string @index(hash) .` is a single string predicate (matches current Hylla pattern). NO scheme-registry. Common namespace-prefix conventions documented as INFORMATIONAL examples:

- Type-prefix discriminators (Hylla-internal): `project:<artifact-ref>`, `concept:<slug>`, `paper:<doi-or-arxiv-id>`, `doc:<path>`.
- External-source identifiers (open value): `arxiv:1234.5678`, `doi:10.1234/...`, `pypi:cobra`, `npm:react`, `nature.com/...`, `nytimes.com/...`, `https://...`, etc.

Fail-loud rules: empty string fails; control chars fail; same `target_id` resolving to different target-node UIDs across two adapters fails (consistency check at edge-write time).

Unknown "scheme" does NOT fail. Hylla doesn't gate sources; it tracks them.

### §7.10 Per-language adapter contract additions (DROP_5b retroactive into 5.1 §6.1)

5.3 names two ports added retroactively to 5.1's §6.1 adapter contract:

- **DepManifestParser** (per language) — parses dep manifest(s); emits Module nodes + initial `depends_on` edges with declared version info.
- **StdlibDetector** (per language) — classifies an import path as stdlib vs third-party.

5.3 names the ports here; DROP_5b adds them to the §6.1 table; per-language implementations ship in per-language adapter drops.

### §7.11 No `parent_id` change in §6.7

Per Stream E + dev clarification: `parent_id` is a CONTAINMENT pointer (child→container), NOT inbound-deps direction. The dev's concern about "children tracking what uses them" is about a DIFFERENT axis — handled by `code.depends_on @reverse` (the typed edge), not by `parent_id`.

KEEP `parent_id` (current Hylla schema line 19) on code.Package + code.Block + doc.Section + doc.Paragraph + concept.Concept. Absent on root types (code.Project, doc.Doc).

**Evidence cite**: `RESEARCH/dgraph_v25_dep_shape.md` §3 (current Hylla facet usage) + §5 (refined-hybrid recommendation); `RESEARCH/id_gen_and_pointers.md` §3 (parent_id direction).

---

## §8 SPEC §4.X — re-review cadence (shape definition)

### §8.1 Object schema

```
review_cadence: {
  mode: enum {
    continuous,            // re-review any node with enrichment_review_due=true as soon as it surfaces
    on-write,              // re-review when source content changes (merge-cascade trigger); BACKGROUND
    scheduled,             // periodic sampling pass at configured interval
    disabled,              // no automatic re-review; new algo versions only mark review_due=true
  },
  // mode=scheduled only:
  interval: string,         // ISO 8601 duration; e.g. "P7D"
  sample_rate: float,       // 0.0–1.0
  // applies to all modes:
  min_confidence_delta: float,  // skip re-review if algo_confidence delta < threshold
  algo_scope: list of string,   // empty=all; non-empty=filter by algo-ref per §4.3
}
```

### §8.2 Default — `mode: disabled` + startup warning

Default is `disabled`. When any node has `enrichment_review_due=true` and the spawn's cadence is `disabled`, Hylla emits a startup warning. Warning suppressable via config.

### §8.3 Mode semantics

- `continuous` — pipeline checks `enrichment_review_due=true` as filter; background pass when capacity exists. Anchors to `[FUTURE §1.1.17]` / `[FUTURE §7]`.
- `on-write` — merge-cascade (§6.3) triggers re-review BACKGROUND (non-blocking). Consumer who queries search results immediately after a merge may see stale enrichment until background job completes. Expected behavior; documented in SPEC prose.
- `scheduled` — periodic sweep samples `sample_rate` fraction of `enrichment_review_due=true` nodes at `interval` cadence.
- `disabled` — `enrichment_review_due=true` set on nodes by registry version check; no automatic enrichment re-run. Consumer queries `WHERE eq(enrichment_review_due, true)` to find candidates.

### §8.4 §4.X slot

Builder determines exact §4.X slot at build time via `grep -nE '^### §4\.[0-9]+' SPEC.md`. Expected §4.14 per 5.2 SKETCH §16.5; verify.

**Evidence cite**: design notes Part IX.2; SKETCH R2 §7 (unchanged).

---

## §9 SPEC §1.2.4.5 — `summary_policy.doc_files` rule

### §9.1 4-value enum

- `summary_long_only` (DEFAULT) — LLM summary on `kind=Section` ONLY. All other doc-side tier-1 kinds skip (including Theorem, Lemma, Proof, Definition, Corollary, Example, Remark, BibEntry, Heading, Paragraph).
- `summary_all` — LLM summary on every doc-side tier-1 node regardless of kind; tier-2 skip still unconditional.
- `concept_extraction_only` — skip ALL LLM summary on doc-format nodes; run only concept-extraction pass.
- `disabled` — no LLM activity on doc-format nodes.

### §9.2 Composition rules

- Tier-2 always-skip-summary (§1.2.4.4) is UNCONDITIONAL; overrides `doc_files=summary_all`. Hard rule, no override path.
- `per_kind` (§1.2.4.3) is a VETO-and-GRANT over `doc_files` — can both grant summary for skipped kinds AND deny summary for included kinds.
- Token-count floor (§1.2.4.1) applies ON TOP of `doc_files` rule.

### §9.3 §3.1.3 cross-ref

§3.1.3 table entry for `capability_tier.summary_policy.doc_files` had "Rule definition pending §1.2.4.5" note from 5.2. 5.3 builder removes the "pending" qualifier.

**Evidence cite**: design notes Part IV.4; SKETCH R2 §8 (unchanged).

---

## §10 Cross-sub-drop boundary discipline

Per OWNERSHIP_CONTRACT.md §1 + §6:

- **Concept canonical-ID** — 5.6's §4.10. 5.3 SPEC text says "per §4.10" for canonical-slug cross-ref. NOT "per 5.6".
- **Algorithm registry entry shape** — 5.6's §4.3. 5.3 defines `enrichment_algo_provenance` as a STRING POINTER to registry entries; 5.6 defines entries.
- **Concurrent execution model** — 5.7's §1.1.17 full clauses + §7. 5.3 lands §1.1.17 SLOT + invariant paragraph stub only.
- **Decision-maker LLM for non-code** — 5.7's §7.3.
- **Config storage** — 5.5.
- **Skip-list binary const** — DROP_8+.
- **Per-language adapter ports** — 5.1 retroactive via DROP_5b.
- **Per-language implementations** — per-language adapter drops (DROP_16+).
- **Hexagonal violation fix** (Stream C §3 flagship — `internal/ports/parser.go:5-13` imports `golang.*`) — DROP_6+ precondition. Either DROP_5c new dedicated sub-drop OR DROP_5b retroactive scope.
- **code.Block decomp** — DROP_5b retroactive into 5.1 §4.2 (language-neutral core + per-language extension types: `code.GoBlock`, `code.PythonBlock`, etc.).
- **`code.Comment` first-class** — Stream C §6.5 recommendation; defer to post-MVP REFINEMENTS.md per dev decision 2026-05-13.
- **CLI 15.8KLOC monolith decomp** — Stream C §3 flaw; defer to post-MVP REFINEMENTS.md per dev decision.

5.3 SPEC text anchors forward-pointers using bracket-marker form (`[FUTURE §X]`) per §14.15 LOCK. DROP_5b absorbs mechanically with `sed` replacements.

---

## §11 §1.1.17 — invariant statement stub

Per §14.10 REFINED LOCK 2026-05-12: 5.3 lands `§1.1.17` SLOT + single-paragraph invariant statement only. 5.7 owns full falsification clauses + execution-model integration.

### §11.1 Required §1.1.17 entry text

The §1.1.17 entry is a single bullet in SPEC's §1.1 invariant list. Builder MUST use this text verbatim:

> **§1.1.17 — Bottom-up cascade ORDER is structurally observed by the execution model.** A node N is eligible for enrichment dispatch IFF every member of N's dep-set (defined per §6.3) has reached status `enriched`. Level-by-level-serial dispatch (waiting for every Level-K node before any Level-(K+1) node) is FORBIDDEN — once N's specific dep-set is satisfied, N is dispatch-eligible regardless of other Level-K peers' state. Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7.

### §11.2 Forward-pointer text discipline

Per A24 sentinel + plan-QA F3 finding: the §1.1.17 stub MUST NOT contain literal `DROP_5.7` (would trigger A24 no-drop-ID grep). It also MUST NOT contain bare `5.7` token (per plan-QA R2 F-R2-2 — the bare token still trips standing principle against workflow-drop-IDs in SPEC text even if the A24 regex doesn't catch it). Final text uses `owned by §7.` only — no DROP-ID, no bare workflow-version number. §11.1's block-quote above is verbatim-correct.

### §11.3 Replaces some §6.3 forward-refs

`[FUTURE §1.1.17]` markers in §6.3 specifically get REPLACED with concrete `§1.1.17` anchors. `[FUTURE §7]` and `[FUTURE §1.1.17]` markers elsewhere (e.g. §4.X cadence, §6.7 dep tracking) remain as bracket-markers — only §6.3's anchor to §1.1.17 resolves in 5.3; rest stays for DROP_5b.

### §11.4 5.3 does NOT author execution model

Strict: 5.3 SPEC text does NOT contain scheduler, pool, back-pressure, dispatch-quota content. Sentinel §13.44 verifies (≤2 lines total in `git diff` containing those substrings — the §6.3 boundary line + the §1.1.17 stub forward-pointer line).

**Evidence cite**: SKETCH R3 §14.10 REFINED; plan-QA F3 + F4 + F15 findings.

---

## §12 Single-droplet rationale

DROP_5.3 is a markdown-only SPEC-amendment sub-drop. Same single-droplet rationale as DROP_5.1 + DROP_5.2: one SPEC.md diff in one builder pass.

Exception trigger: if build-QA finds the single-droplet is producing ambiguous QA verdicts, split into two droplets (5.3.1a, 5.3.1b). QA agents' call.

---

## §13 Sentinels (build-QA verification grep list)

The build-QA proof + falsification agents run these sentinels against SPEC.md at build time. PLAN R2's A-bullets cross-reference them.

### §13.1-§13.10 — §4.11 + enrichment_metadata + §6.3 ORDER

- **§13.1** `grep -E 'algo_provenance=llm-concept-extraction' SPEC.md` returns ≥1 match in §4.11.
- **§13.2** `grep -E 'human-curated' SPEC.md` returns ≥2 matches.
- **§13.3** `grep -E 'enrichment_review_due' SPEC.md` returns ≥3 matches (§4.1.1 definition + §4.X cadence connection + §4.4 query example).
- **§13.4** `grep -cE 'enrichment_algo_provenance|enrichment_algo_version|enrichment_review_due|enrichment_last_reviewed_at|enrichment_review_pass' SPEC.md` returns ≥5 (5 sibling predicates each named at least once).
- **§13.5** `grep -E '@index\(bool\)' SPEC.md` returns ≥1 match in §4.1.1 (the `enrichment_review_due` index decoration).
- **§13.6** Per plan-QA R2 F-R2-1: SPEC.md currently has ZERO `@index` annotations (schema decorations live in `resources/schema/dgraph_v25.dql`, NOT in SPEC.md narrative). The 5.3 diff ADDS `@index(hash)` annotations in §4.1.1 + §4.2.X + §6.7 inline schema fragments. Sentinel rewrites as: `git diff HEAD SPEC.md | grep -cE '^\+.*@index\(hash\)'` returns ≥3 (covers `enrichment_algo_provenance`, `enrichment_algo_version`, `node_language` minimum; refined-hybrid §6.7 schema fragments may add more — `target_id`, `parent_id`, etc. if listed).
- **§13.7** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '(bottom-?up|leaves.{0,20}root).{0,80}(dep|enrich|level)'` returns ≥1.
- **§13.8** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '(SCC|strongly[- ]connected)'` returns ≥1.
- **§13.9** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '(multi.?root|multiple roots|independent cascade)'` returns ≥1.
- **§13.10** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -iE 'children.{0,40}never.{0,40}re-touch'` returns ≥1.

### §13.11-§13.20 — §6.6 ingest + §6.7 dep-tracking refined-hybrid

- **§13.11** `awk '/^### §6\.6/,/^### §6\.7/' SPEC.md | grep -cE 'ingest.{0,40}all'` returns ≥1.
- **§13.12** `awk '/^### §6\.6/,/^### §6\.7/' SPEC.md | grep -cE 'skip-list|skip.list'` returns ≥1.
- **§13.13** `grep -E 'go\.sum|Cargo\.lock|node_modules' SPEC.md` returns ≥2 (representative skip-list items).
- **§13.14** `grep -E 'go\.mod|requirements\.txt|package\.json' SPEC.md` returns ≥2 (representative manifests NOT on skip-list).
- **§13.15** §6.6.5 skip-list predicate grammar: `awk '/^### §6\.6\.5/,/^### §[0-9]/' SPEC.md | grep -c basename_literal` returns ≥1; same for `basename_suffix`, `dir_component`, `exact_relative_path`, `basename_prefix` (5 predicate types — per A27 + Mac resource fork fix from plan-QA F7).
- **§13.16** `grep -E '^### §6\.7' SPEC.md` returns ≥1 match (NEW §6.7 dep-tracking section header landed).
- **§13.17** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'refined-hybrid'` returns ≥1.
- **§13.18** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'deps_internal'` returns ≥1 (3-way trichotomy).
- **§13.19** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'deps_stdlib'` returns ≥1.
- **§13.20** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'deps_external'` returns ≥1.

### §13.21-§13.30 — §6.7 typed edges + facets + target_id + ta-patterns archival

- **§13.21** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE '(code\.contains|code\.depends_on|code\.defines_value_of)'` returns ≥3 (universal-layer code-domain edges).
- **§13.22** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE '(doc\.contains|doc\.cites|doc\.references|doc\.links_to)'` returns ≥4 (doc-domain edges).
- **§13.23** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'concept\.(relates_to|is_a|part_of)'` returns ≥3 (concept-domain edges).
- **§13.24** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'dep_target_kind'` returns ≥1 (collapse of `code.depends_on_package` to facet).
- **§13.25** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'is_test_only'` returns ≥1.
- **§13.26** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'is_cross_language'` returns ≥1.
- **§13.27** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'DepManifestParser'` returns ≥1.
- **§13.28** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'StdlibDetector'` returns ≥1.
- **§13.29** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'target_id: string @index\(hash\)'` returns ≥1 (NO scheme registry; single string predicate).
- **§13.30** ta-patterns archival check: `grep -cE 'Patterns from ta worth evaluating' SPEC.md` returns 0 (existing §6.7 ta-patterns prose REMOVED).

### §13.31-§13.40 — doc.* type families + §4.X cadence + §1.2.4.5 + §1.1.17

- **§13.31** `grep -cE '^- \*\*`doc\.(Doc|Section|Paragraph|CodeBlock|List|Table|Blockquote|Image|Link|Figure|Equation|Citation|Abstract|Footnote|Frontmatter)`' SPEC.md` returns ≥10 (doc.* type families declared).
- **§13.32** `grep -cE 'concept\.Concept' SPEC.md` returns ≥1.
- **§13.33** `grep -cE 'paper\.(Paper|Reference)' SPEC.md` returns ≥2.
- **§13.34** `grep -E 'node_language: string @index\(hash\)' SPEC.md` returns ≥1.
- **§13.35** `awk '/^### §4\.(1[4-9]|[2-9][0-9])/,/^### §[0-9]/' SPEC.md | grep -cE 'continuous|on-write|scheduled|disabled'` returns ≥4 (cadence mode enum values).
- **§13.36** `grep -E 'sample_rate' SPEC.md` returns ≥1.
- **§13.37** `grep -E 'min_confidence_delta' SPEC.md` returns ≥1.
- **§13.38** `grep -E '§1\.2\.4\.5' SPEC.md` returns ≥1.
- **§13.39** `grep -E 'summary_long_only' SPEC.md` returns ≥2 (§3.1.3 keypath + §1.2.4.5 definition).
- **§13.40** `grep -E 'concept_extraction_only' SPEC.md` returns ≥2.

### §13.41-§13.50 — §1.1.17 stub + cross-ref discipline + preservation

- **§13.41** `grep -E '^- \*\*§1\.1\.17\b' SPEC.md` returns ≥1 match (§1.1.17 slot landed).
- **§13.42** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '(dep-set|dep set|dependency set)'` returns ≥1.
- **§13.43** `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '(level-by-level-serial|level by level serial)'` returns ≥1.
- **§13.44** §1.1.17 stub forbidden-content: `git diff HEAD SPEC.md | grep -cE '^\+.*(ready-queue scheduler|goroutine pool size|back-pressure semantics|dispatch quota)'` returns ≤2 (§6.3 boundary line + §1.1.17 stub forward-pointer line only).
- **§13.45** §6.3 bracket-marker resolution: `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '\[FUTURE §1\.1\.17\]'` returns 0; `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '§1\.1\.17'` returns ≥1.
- **§13.46** `grep -cE '^- \*\*§1\.1\.(1[0-7]|[1-9])\b' SPEC.md` returns ≥15 (existing §1.1.1-§1.1.13 + §1.1.16 + new §1.1.17 = 15; §1.1.14/§1.1.15 reserved-not-landed for 5.4/5.5).
- **§13.47** No workflow drop-IDs: `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/)'` returns 0. (Note: A24 regex `\b5\.[1-9]\b` previously caught §-anchor refs; refined to exclude `§5\.[1-9]` pattern.)
- **§13.47.b** No bare workflow-version tokens (per plan-QA R2 F-R2-6 absorption): `git diff HEAD SPEC.md | grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'` returns 0 (catches bare `5.7`-style tokens NOT preceded by `§` or digit; allows legitimate §5.X anchor references and semver strings like `v5.2.1`). PLAN A33 cites both §13.47 + §13.47.b.
- **§13.48** No `v2` Hylla-framing: `git diff HEAD SPEC.md | grep -cE '^\+.*(\bHylla v2\b|\bHylla 2\b|next-gen Hylla|Hylla successor)'` returns 0.
- **§13.49** No bare "forthcoming": `git diff HEAD SPEC.md | grep -cE '^\+.*forthcoming'` returns 0.
- **§13.50** `mage check` from `next/` exits 0 (SPEC.md edits don't touch Go code; trivially green).

---

## §14 LOCKS

### §14.1 Single droplet

5.3 = one SPEC.md diff in one builder pass.

### §14.2 `review_cadence` default `mode: disabled` + startup warning

(R2 carried forward; LOCK C3.)

### §14.3 enrichment_metadata flattened to 5 sibling top-level predicates

**NEW R3 LOCK (supersedes R2's JSON-wrapper-with-@index proposal).** Per Stream A + Stream C + dev decision 2026-05-13. `enrichment_algo_provenance / enrichment_algo_version / enrichment_review_due / enrichment_last_reviewed_at / enrichment_review_pass` as top-level scalar predicates; NO JSON wrapper. Anti-pattern of dual-write (JSON blob + companion indexed fields) avoided per Stream C §3.

### §14.4 Merge-cascade children-never-re-touched is HARD

(R2 carried forward.)

### §14.5 Ingest-all-minus-binary-skip-list

(R2 carried forward; expanded with §14.5.1 grammar below.)

#### §14.5.1 Skip-list 5-predicate grammar (Mac-resource-fork fix)

Per A27 + plan-QA F7 (Mac resource forks `._*` not caught by 4-predicate grammar):

- `basename_literal` — exact filename match.
- `basename_suffix` — exact extension match.
- `basename_prefix` — exact filename prefix match (catches Mac `._*` resource forks).
- `dir_component` — any path component equals one of a literal set.
- `exact_relative_path` — exact relative-path match.

Literal-only; no regex; no globs. Fail-loud at `mage test` time on cross-predicate duplicates.

### §14.6 `algo_scope` entry format defers to 5.6

(R2 carried forward.)

### §14.7 Tier-2 always-skip-summary unconditional

(R2 carried forward.)

### §14.8 `summary_policy.doc_files` composes with `summary_policy.per_kind`

(R2 carried forward.)

### §14.9 Concept-edges use same canonical-ID

(R2 carried forward.)

### §14.10 §1.1.17 — 5.3 lands STUB; 5.7 owns full clauses

(R2-refined 2026-05-12 carried forward.)

### §14.11 No Go code in 5.3

(R2 carried forward.)

### §14.12 Multi-root: N independent cascades

(R2 carried forward.)

### §14.13 Cyclic deps: SCC-collapse

(R2 carried forward.)

### §14.14 on-write cadence is BACKGROUND

(R2 carried forward; LOCK Q1.)

### §14.15 Forward-pointer form is bracket-marker `[FUTURE §X]`

(R2 carried forward.)

### §14.16 Dep-tracking refined-hybrid (c') with 3 polyglot corrections

**NEW R3 LOCK.** Per Stream A + dev decision 2026-05-13.

Three polyglot corrections from current Hylla:

1. 3-way universal trichotomy `deps_internal / deps_stdlib / deps_external` (REPLACES current Hylla's 4-way Go-influenced split).
2. `code.depends_on_package` separate predicate COLLAPSES to facet `dep_target_kind` on `code.depends_on`.
3. NO stringified-JSON relation maps (anti-pattern per Stream C §3).

Edge facets retained for queryable per-edge attributes. `@facets(eq(...))` FILTER syntax remains UNKNOWN; builder verifies via Context7 at build time. Fallback: retrieve-and-filter-client-side.

### §14.17 target_id is `string @index(hash)` (no scheme registry)

**NEW R3 LOCK.** Per dev decision 2026-05-13 (correcting prior closed-scheme-set proposal). Match current Hylla schema line 18. Type-prefix discriminators (`project:`, `concept:`, `paper:`, `doc:`) as convention; external-source identifiers (arxiv:, doi:, https://, etc.) as open value. NO registered-scheme list. Fail-loud only on structural malformation.

### §14.18 No language-prefix in IDs

**NEW R3 LOCK.** Per Stream E §6.1 + dev decision 2026-05-13. Language is a node attribute (`node_language: string @index(hash) .`), NOT an ID prefix. Type-prefix discriminator pattern (`project:`, `concept:`, etc.) continues.

### §14.19 KEEP parent_id (containment direction)

**NEW R3 LOCK.** Per Stream E §3 + dev clarification 2026-05-13. `parent_id` is CONTAINMENT pointer (child→container), NOT inbound-deps direction. Dev's concern about "children tracking what uses them" is about the DIFFERENT axis handled by `code.depends_on @reverse`. KEEP `parent_id: string @index(hash)` on code.Package + code.Block + doc.Section + doc.Paragraph + concept.Concept. Absent on root types.

### §14.20 KEEP tail_symbol + per-language derivation

**NEW R3 LOCK.** Per Stream E §4 + dev clarification 2026-05-13. `tail_symbol IS` derivable from id (dev correct on substance) BUT exists as separate field for `@index(term)` fast token-search hot path (Hylla MCP `id_search_mode: "tail_symbol"`). KEEP field. Move derivation to per-language adapter contract — each language adapter defines its own `TailSymbolFor(id)` function. Core ID-gen package contains only language-agnostic primitives.

### §14.21 ta-as-library path (not MCP composition)

**NEW R3 LOCK.** Per dev decision 2026-05-13 (correcting prior MCP-composition proposal). Versioned ta + `go mod` consume. ta's internal→pkg restructure documented in `POLYGLOT_REQUIREMENTS_FOR_TA.md` §8. Per-format adapters in hylla-next consume `ta/pkg/record`, `ta/pkg/backend/md`, etc.

### §14.22 doc.* / concept.* / paper.* type families authored as stubs in 5.3

**NEW R3 LOCK.** Per dev decision 2026-05-13. 5.3 declares type-family namespace in §4.2.X; per-type concrete predicate enumeration deferred to per-format adapter drops (DROP_16+).

### §14.23 Shape-enum LLM-classification hybrid (Layer 2 of doc-side architecture)

**NEW R3 LOCK.** Per dev decision 2026-05-13 (the architectural insight from "what we kind of have the plan for that"). Doc-side has three layers:

- **Layer 1** — ta with extended shapes (paragraph, table, figure, equation, citation, etc. — full 22-entry shape-enum per `POLYGLOT_REQUIREMENTS_FOR_TA.md` §4). Deterministic structural extraction when content is well-formed.
- **Layer 2** — LLM-shape-classification fallback. ta exposes shape-enum-as-map (`shape_name → shape_description`) to consumer-supplied LLM. Temperature-zero + JSON-mode for determinism within a model version. ta provides prompt template + parser; consumer provides LLM client.
- **Layer 3** — line-count chunking ultimate fallback. IDs as `<file>:L<line-start>-L<line-end>` or `<file>:B<byte-start>-B<byte-end>`. Deterministic per-file-version; not stable across rewrites; accepted limitation for papers/static content.

Cultural shift: encourage authors to write structured md/docs; Layer 1 is the preferred path; Layers 2-3 are graceful degradation.

### §14.24 Hexagonal violation fix is DROP_6+ precondition

**NEW R3 LOCK.** Per Stream C §3 flagship + dev decision 2026-05-13. Current Hylla's `next/internal/ports/parser.go:5-13` imports `golang.*` — structural polyglot violation. Fix is a precondition for any DROP_6+ Go code that consumes the port. Lands as DROP_5c new dedicated sub-drop OR DROP_5b retroactive scope (dev to decide).

### §14.25 Code ID-gen is deterministic but Go-shaped — per-language refactor in DROP_5b

**NEW R3 LOCK.** Per Stream E §2 + dev clarification 2026-05-13. The `BuildID` function at `internal/lang/go/ids.go:14-21` IS pure-deterministic (dev correct on substance — "the ONE thing old hylla got right"). BUT input ontology is Go-shaped (Go-specific `Definition`, `path.Join` separator). Per-language `IDBuilder` lands in per-language adapter contract via DROP_5b retroactive into 5.1 §6.1.

---

## §15 Deferred items

- **§15.1 `algo_scope` entry format** — 5.6 (algo registry).
- **§15.2 Concept canonical-ID mechanism** — 5.6 (§4.10).
- **§15.3 Algorithm registry entry shape** — 5.6 (§4.3).
- **§15.4 Config storage for `review_cadence`** — 5.5.
- **§15.5 Decision-maker LLM for non-structured docs** — 5.7 (§7.3).
- **§15.6 Per-tenant cadence isolation** — 5.7.
- **§15.7 Re-review engine implementation** — DROP_30+ per design notes Part XII.2.
- **§15.8 DROP_5b retroactive cross-ref absorption** — `[FUTURE §X]` markers resolved.
- **§15.9 Go-const skip-list binary implementation** — DROP_8+.
- **§15.10 DepManifestParser + StdlibDetector port additions to §6.1** — DROP_5b retroactive.
- **§15.11 Per-language DepManifestParser implementations** — per-language adapter drops.
- **§15.12 Configurable skip-list** — post-MVP REFINEMENTS.md.
- **§15.13 Visibility classifier** — DROPPED from MVP per dev simplification 2026-05-12.
- **§15.14 code.Block decomp + per-language extension types** — DROP_5b retroactive.
- **§15.15 Hexagonal violation fix** — DROP_5c (new) OR DROP_5b retroactive.
- **§15.16 Per-language IDBuilder** — DROP_5b retroactive into 5.1 §6.1.
- **§15.17 code.Comment first-class node** — post-MVP REFINEMENTS.md.
- **§15.18 CLI 15.8KLOC monolith decomp** — post-MVP REFINEMENTS.md.
- **§15.19 Academic-PDF parser gap** — defer per `POLYGLOT_REQUIREMENTS_FOR_TA.md` §3.3.
- **§15.20 Format defer set** — `.doc`, `.rst`, `.adoc`, `.org` scope-out per MVP per `POLYGLOT_REQUIREMENTS_FOR_TA.md` §3.5/§3.7.
- **§15.21 Per-type predicate enumeration for doc.*/concept.*/paper.*** — per-format adapter drops (DROP_16+).
- **§15.22 Library license verifications** — adapter-drop owners verify before adoption (pdfcpu / nguyenthenguyen-docx / laslig / gotreesitter).
- **§15.23 ta-as-library §8 internal→pkg restructure** — ta-side roadmap per `POLYGLOT_REQUIREMENTS_FOR_TA.md` §8.

---

## §16 Resolved questions (research-cited)

All from prior turns + research deliverables; load-bearing context for plan-QA R2.

- **§16.1 `review_cadence` `on-write` mode** — RESOLVED: BACKGROUND non-blocking (LOCK Q1).
- **§16.2 `enrichment_metadata` JSON-vs-flat** — RESOLVED 2026-05-13: 5 sibling top-level predicates (LOCK §14.3); cite Stream A + Stream C.
- **§16.3 Tier-2 skip unconditional** — RESOLVED: §1.2.4.4 wins (LOCK Q3).
- **§16.4 §4.X placement** — Build-time-only via grep; no dev call needed.
- **§16.5 §4.X slot number** — Build-time-only.
- **§16.6 Multilingual single-doc** — RESOLVED 2026-05-12: per-language sub-nodes via `node_language` predicate; cite design notes Part XVIII revised.
- **§16.7 Dep-tracking storage shape** — RESOLVED 2026-05-13: refined-hybrid (c') with 3 polyglot corrections (LOCK §14.16); cite Stream A.
- **§16.8 target_id grammar** — RESOLVED 2026-05-13: drop scheme registry; `string @index(hash)` matches current Hylla (LOCK §14.17); cite Stream A.
- **§16.9 Language-prefix in IDs** — RESOLVED 2026-05-13: NO prefix; language as `node_language` attribute (LOCK §14.18); cite Stream E.
- **§16.10 parent_id retention** — RESOLVED 2026-05-13: KEEP — containment direction (LOCK §14.19); cite Stream E.
- **§16.11 tail_symbol locality** — RESOLVED 2026-05-13: KEEP field + per-language derivation (LOCK §14.20); cite Stream E.
- **§16.12 ta integration path** — RESOLVED 2026-05-13: ta-as-library via `go mod` (LOCK §14.21); cite Stream D + dev correction.
- **§16.13 doc.* type-family depth in 5.3** — RESOLVED 2026-05-13: stubs only (LOCK §14.22); per-type predicates in DROP_16+.
- **§16.14 Doc-side architecture** — RESOLVED 2026-05-13: 3-layer (ta-shapes / LLM-shape-classification / line-count fallback) (LOCK §14.23); cite Stream D + dev.
- **§16.15 §6.7 placement post-ta-pivot** — RESOLVED 2026-05-13: supersede existing ta-patterns; archive to `RESEARCH/ta_inspiration_history.md`; cite dev decision.
- **§16.16 Hexagonal violation fix scope** — RESOLVED 2026-05-13: DROP_6+ precondition (LOCK §14.24); cite Stream C.
- **§16.17 code ID-gen polyglot status** — RESOLVED 2026-05-13: deterministic but Go-shaped; per-language IDBuilder in DROP_5b (LOCK §14.25); cite Stream E.
- **§16.18 Skip-list predicate grammar** — RESOLVED 2026-05-13: 5-predicate literal-only (basename_literal + basename_suffix + basename_prefix + dir_component + exact_relative_path); Mac-resource-fork fix from plan-QA F7 (LOCK §14.5.1).
- **§16.19 §1.1.17 stub text** — RESOLVED 2026-05-13: drop `DROP_5.7` literal; use `§7` only; cite plan-QA F3.
- **§16.20 Cross-repo ta authoring** — DEFERRED via fallback: `POLYGLOT_REQUIREMENTS_FOR_TA.md` lives in polyglot-foundation root; dev moves to `ta/main/POLYGLOT_REQUIREMENTS.md` manually.

---

## Hylla Feedback

N/A — planning touched non-Go files only. Stream A/B/C/D/E HYLLA_FEEDBACK sections aggregated in their respective deliverables; orchestrator surfaces via project-root `HYLLA_FEEDBACK.md` at drop closeout.
