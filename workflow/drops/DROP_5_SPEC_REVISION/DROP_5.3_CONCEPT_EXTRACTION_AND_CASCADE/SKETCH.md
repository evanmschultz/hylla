# DROP_5.3 — Concept extraction LLM-driven + bottom-up cascade ORDER + ingest-all-minus-skip-list + dep-tracking model (SKETCH)

**Status:** draft 2, absorbed sketch-QA r1 mitigations + dev-confirmed ingest-simplification (Part XVIII revised) + dev-confirmed dep-tracking model (Part XIX new) 2026-05-12. Round: R2.
**Audience:** dev (sign-off on §14 locked decisions + §16 open questions) + planner subagent for Phase 1
**Source contracts:** `POLYGLOT_GDD_DESIGN_NOTES.md` Part IV (primary) + Part IX.2 (algorithm registry/re-review) + Part IX.4 (registry storage) + **Part XVIII (REVISED — ingest-all-minus-skip-list)** + **Part XIX (NEW — dep-tracking model)**; current `SPEC.md` §3.1.3 + §4.11 + §6.3; DROP_5.2 SKETCH (shape-deferred items for 5.3); OWNERSHIP_CONTRACT.md §1 + §6.
**Branch context:** `polyglot-foundation/` worktree; SPEC.md at worktree root is the amendment target; markdown-only drop.

**R2 absorption log:** R2 absorbs 6 dev-confirmed locks (F1 enrichment_metadata rename / F2 §4.1.1 placement / Q1 background on-write / Q3 NO tier-2 override / C3 disabled+startup-warning / C4 JSON+@index) + §6.6 substantial reshape (ingest-all-minus-binary-skip-list per Part XVIII) + NEW §6.7 dep-tracking model (per Part XIX) + 11 orch-default fixes from sketch-QA falsification + 8 NIT proof items + test-dep direction note.

---

## §1. Goal

Amend `SPEC.md` to land concept-extraction LLM-driven semantics + bottom-up topological cascade ORDER + ingest-all-minus-skip-list ingest pattern + dep-tracking model + re-review cadence shape + `doc_files` summary-policy rule. After 5.3:

- `SPEC §4.11` expresses the **LLM-driven concept extraction flow** (replacing the "auto-create" framing) with human-override semantics and periodic re-review cadence hook.
- `SPEC §4.1.1` (NEW sub-section) carries a new **`enrichment_metadata` JSON field** on every enriched node — a POINTER to the algorithm registry entry that produced the node's enrichment. The re-review version dimension is named here (when an algorithm version updates, nodes enriched by older versions become re-review candidates). The pointer field shape is defined in 5.3; the registry entry shape that the pointer addresses is 5.6's territory.
- `SPEC §6.3` expresses the **bottom-up topological cascade ORDER** as explicit invariants: enrichment walks the dep-graph from leaves to root; parents synthesize from their already-enriched children; merge-cascade walks ancestors only (children are never re-touched).
- `SPEC §6.6` declares the **ingest-all-minus-binary-skip-list pattern** — Hylla ingests every file in the corpus by default, EXCEPT files on a hardcoded Go-const skip-list of no-reading-value files. Not configurable in MVP. Per dev simplification 2026-05-12; design notes Part XVIII.
- `SPEC §6.7` (NEW section) defines the **dependency tracking model** — edge-facets + target-node-attributes schema; `dep_kind` trichotomy; test-dep direction; cross-language deps; cross-graph + cross-artifact + external-non-ingested; doc-side dep semantics; GDD validation use cases. Per design notes Part XIX.
- `SPEC §1.2.4.5` (NEW) declares the **`summary_policy.doc_files` behavioral rule** — the rule that 5.2 registered as keypath-pending-rule. Completes the §1.2.4 rule set.
- `SPEC NEW §4.X` defines the **re-review cadence** as a consumer-configurable lane with a concrete object shape — fills the shape that 5.2 registered as `capability_tier.review_cadence` (object, shape TBD).

5.3 is the third SPEC-revision sub-drop within DROP_5. It builds on 5.1's kind catalog (concept-edges reference kinds from §6.2) and 5.2's sub-axis registry (`review_cadence` keypath registered there, shape resolved here). 5.7 (concurrent-by-construction) builds on 5.3's §6.3 ORDER: 5.7's §7 Execution Model anchors to 5.3's order as the dep-constraint graph the ready-queue scheduler respects.

---

## §2. Boundary invariants — what 5.3 does NOT do

Each excluded item has a named owner. Naming fences here resolves scope-leakage attacks at sketch-QA.

- **§2.1 No concurrent execution model.** The cascade ORDER (5.3) is the dep-constraint graph: "node N's enrichment waits for N's specific dep-set to be enriched." The EXECUTION MODEL — how the scheduler dispatches ready nodes concurrently, goroutine pool sizing, back-pressure, multi-tenant dispatch — is OWNED BY 5.7 (§1.1.17 invariant + §7 Execution Model). When 5.3 SPEC text describes the ORDER, it ANCHORS to `[FUTURE §1.1.17]` / `[FUTURE §7]` for execution semantics. See §9 + §10.

- **§2.2 No decision-maker LLM pattern for non-code corpora.** For code, the AST IS the structural boundary; no decision-maker LLM is needed. For non-code corpora (markdown docs beyond simple section-heading structure, research papers, arbitrary doc formats), a decision-maker LLM detects unit boundaries before dispatching enrichment tasks. The decision-maker LLM pattern — DM-LLM input/output contract, DM-LLM concurrency semantics, cost model, falsifiability clause — is OWNED BY 5.7 (§7.3). 5.3 anchors to `[FUTURE §7.3]` when describing doc/paper enrichment dispatch. The ingest-all-minus-skip-list scope (§6.6) includes markdown files in the corpus; they use the markdown adapter's AST-derived structure and do NOT require the decision-maker LLM pattern for MVP. See §6.

- **§2.3 No concept-node identity fields.** The identity lane fields on concept nodes — `slug`, `aliases`, `external_refs` — are OWNED BY 5.6. 5.3 owns the extraction-lane fields: `enrichment_metadata` (pointer to algorithm registry entry), `confidence` (algorithm-emitted or human-curated score), and the cadence reference on nodes. See §4.

- **§2.4 No algorithm registry entry shape.** 5.3 defines the `enrichment_metadata` JSON field as a POINTER to an algorithm registry entry (the field that lives on every enriched node). The entry itself — what keys it has, how provenance lookup works, version lifecycle, replay semantics, three concrete relation_kind examples — is OWNED BY 5.6 (`internal/algoregistry/` package shape). 5.3 defines the shape of the pointer field ON THE NODE; 5.6 defines the shape of the thing the pointer addresses.

- **§2.5 No `[concepts.<id>]` config storage.** How concept-related config (e.g. custom concept taxonomy entries) is stored in the L2-L6 config cascade is 5.5's scope. 5.3 defines cadence shape and behavioral rules; 5.5 defines where the values live at each config layer.

- **§2.6 No multi-tenant dispatch quotas.** The per-tenant goroutine quotas, tenant isolation in the ready-queue, and the `scope_binding.tenant_id` sub-axis are 5.7's scope. 5.3's cascade ORDER section does not name tenants.

- **§2.7 No Go code.** SPEC.md amendments only. `mage check` from `next/` remains trivially green throughout.

- **§2.8 No skip-list binary implementation.** 5.3 declares the SPEC pattern (ingest-all-minus-skip-list); the Go-const skip-list code lives in DROP_8+.

- **§2.9 No DepManifestParser / StdlibDetector implementations.** 5.3 declares these as PORTS in the §6.7 dep-tracking model. The retroactive addition of these ports to 5.1's §6.1 adapter contract is DROP_5b territory. Per-language implementations are per-language adapter drops (DROP_16+ Go, DROP_17+ TS+JS, etc.).

---

## §3. SPEC §4.11 — reframe from "auto-create" to LLM-driven concept extraction

### §3.1 Current §4.11 framing

The current SPEC §4.11 uses "auto-create" language for concept-edge production, implying a pattern-match or rule-based approach. Design notes Part IV.1 replaces this with an explicit LLM-driven flow.

### §3.2 LLM-driven concept extraction flow

The amended §4.11 declares the following production flow:

1. During enrichment, the LLM processes each tier-1 node's summary + content + docstring.
2. The LLM identifies concept references in the block's enrichment material.
3. The LLM emits candidate concept-edges with model-reported confidence scores.
4. Hylla persists those edges with `algo_provenance=llm-concept-extraction@<model-id>@<prompt-version>` and `confidence=<model-score>`.
5. Periodic re-review (per the consumer-configurable cadence in §4.X) re-runs the LLM on a sample of edges for drift detection, on changed nodes for cascade refresh, and on user-flagged edges.
6. Human-curated overrides land as separate edges with `algo_provenance=human-curated`, `confidence=1.0`. Conflict resolution between LLM and human-curated edges follows consumer-side policy (default: human-curated wins, as `confidence=1.0` is the ceiling and `trust.algo_provenance_allowlist` can enforce preference).

The amended §4.11 text replaces any "auto-create" prose with this explicit LLM-driven enumeration.

### §3.3 Cross-language docs↔code edges

A code-project doc file in the ingested corpus mentioning a concept produces concept-edges from its passage-tier nodes to code symbols — Python functions, Go types, Rust structs — that share the same concept (via shared `concept_id`, the canonical slug per §4.10). This cross-language, cross-corpus linkage is the load-bearing value of ingesting doc files alongside code.

### §3.4 Operation paths in §4.11 — cross-ref requirement

The §4.11 amended text describes LLM dispatch for concept extraction. Per OWNERSHIP_CONTRACT.md §6, this is an operation path that MUST anchor to `[FUTURE §1.1.17]` / `[FUTURE §7]`. 5.3 is exempt from enforcement at its own build time (DROP_5b absorbs retroactively); the SKETCH records the anchor requirement here so the builder knows to write the forward-pointing prose. See §9 + §10.

---

## §4. SPEC §4.1.1 (NEW sub-section) — `enrichment_metadata` JSON field (extraction-lane pointer)

### §4.1 Placement and scope

Per LOCK F2: the node-level field lands in **NEW SPEC §4.1.1 "Enriched-node metadata"** as a sub-section under §4.1 (Edge contract). This keeps node-level fields visually distinct from the existing §4.1 edge-level fields (`source_node_id`, `target_node_id`, `relation_kind`, `algo_provenance`, `confidence`, `metadata`, `provenance.*`, `version_start/end`). The builder inserts §4.1.1 immediately after the §4.1 edge-contract field list.

### §4.2 What 5.3 defines (the enrichment_metadata field)

Every enriched node carries an `enrichment_metadata` JSON field. This field is the **extraction-lane pointer** — it is ON THE NODE (not in the registry). Note: the edge-level `algo_metadata` field from design notes Part IX.4 (algorithm-specific parameters on `depends_on` edges, such as `{"embedder_model": "starcoder-1.3b", "threshold": 0.78}`) is a DIFFERENT concept and retains its name. The node-level field defined here is `enrichment_metadata`. The field shape 5.3 defines:

```
enrichment_metadata: {
  algo_provenance: "<name>@<version>",     // which algorithm produced this enrichment
  algo_version: "<semver-string>",          // for fast version-inequality checks without parsing provenance string
  review_due: <boolean>,                    // true if algorithm has a newer version than the one that produced this node
  last_reviewed_at: <ISO-8601 timestamp>,   // last time this node's enrichment was confirmed valid
  review_pass: <integer>,                   // monotonic counter: 0 = original enrichment, N = Nth re-review pass
}
```

DGraph `@index` decoration is required for `enrichment_metadata.review_due` (the boolean sub-field on the hot re-review query path) — see LOCK C4 in §14.3. Per OWNERSHIP_CONTRACT.md §7 DQL discipline mandate: the builder MUST use Context7 for current DGraph v25+ DQL semantics when writing the §4.1.1 `@index` annotation form.

### §4.3 What 5.3 does NOT define (deferred to 5.6)

The registry ENTRY the `algo_provenance` field points to — its shape, version lifecycle, deprecation flag, replay contract, the three concrete `relation_kind` algorithm examples — is 5.6's scope. The POINTER field (what lives on the node) is opaque toward the registry; it carries only the string key needed to look up the entry. 5.3 does not constrain how the registry stores or organizes entries.

### §4.4 Re-review version dimension

`review_due = true` is set by Hylla when the algorithm registry (5.6) records a newer version of the algorithm than the one captured in `algo_version`. This gives Hylla an efficient re-review query: `WHERE enrichment_metadata.review_due = true` returns all nodes whose enrichment algorithm has been updated. The periodic re-review cadence (§4.X defined in §7 below) samples from this set.

### §4.5 `confidence` field location

The `confidence` field (float 0.0–1.0, algorithm-emitted or human-curated) already exists in SPEC §4.X (existing concept-edge structure). 5.3 does not move or rename it. The `trust.confidence_threshold` sub-axis (5.2) filters on this field.

### §4.6 Operation paths in §4.1 — cross-ref requirement

The `enrichment_metadata` field is read and written during DB writes (node enrichment) and DB reads (re-review query). Per OWNERSHIP_CONTRACT.md §6, these are operation paths requiring `[FUTURE §1.1.17]` / `[FUTURE §7]` anchor. DROP_5b absorbs retroactively. See §9 + §10.

---

## §5. SPEC §6.3 — bottom-up topological cascade ORDER + merge-cascade-walks-ancestors-only

### §5.1 What §6.3 currently says

Current SPEC §6.3 covers DTO-neutrality of the enrichment pipeline. Design notes Part IV.2-IV.3 replace and extend this with explicit topological-order invariants.

### §5.2 Bottom-up topological ORDER definition

Amended §6.3 declares:

**Level assignment** (per dep-graph topology):
- Level 0: nodes with NO project-internal dependencies (only stdlib, external imports, or no deps). These are leaves.
- Level 1: nodes whose ONLY internal deps are Level-0 nodes.
- Level N: nodes whose dep-set includes Level-(N-1) nodes but no Level-N+ nodes.
- Project root aggregates last, after all deps are enriched.

**ORDER invariant**: parent enrichment MUST NOT begin until ALL of a parent's dep-set is in status `enriched`. This is the dep-constraint graph. Each parent's LLM context includes the already-enriched summaries of its children — bottom-up context is the point.

**Multi-root handling**: a repository may contain multiple top-level packages with no shared root (e.g., a Go module with `cmd/foo/` + `cmd/bar/` and no shared library). In this case each top-level package is its own cascade root. Enrichment runs N independent cascades concurrently. No synthetic repo-root node is required in the dep-graph.

**Cyclic-dep handling**: if the dep-graph contains a cycle (common in Python and JavaScript in practice), Hylla collapses the strongly-connected component (SCC) to a single enrichment unit. All SCC-member nodes are enriched together with a combined LLM context call; an SCC marker is recorded. Ancestors of the SCC use the SCC-summary as a unit. A cyclic dep that is NOT within an SCC (i.e., a genuine cross-level cycle) is a **config-error** that Hylla surfaces fail-loud and halts enrichment for the affected subtree. Hylla does NOT silently break cross-level cycles.

**Critical 5.3/5.7 boundary**: the ORDER is the dependency constraint graph. The EXECUTION MODEL — concurrent dispatch, ready-queue scheduling, goroutine pool sizing — is defined in `[FUTURE §1.1.17]` and `[FUTURE §7]`. The ORDER section defines the CONSTRAINT that execution must respect, not how execution is performed.

### §5.3 Merge-cascade walks ancestors only

When block X (at Level K) merges into live:
- **Ancestors regenerate enrichment**: Level K+1, K+2, ..., project root regenerate summaries because their children-summary inputs changed.
- **Children are NEVER re-touched**: X's children are at Level K-1 and below, independent of X's content. Re-touching children would be a wasted LLM call.
- **Concept-edges emit from the level they are stated**: when X's enrichment produces concept C, the C-edge originates at X. Ancestors do not re-emit X's concept-edges. This prevents the same concept from proliferating up the entire ancestor chain as duplicates.
- **Sibling-edge update clarification**: concept-edges are properties of the SOURCE node (X). When X re-enriches and removes a concept-edge `X --C-> S` (S being a sibling at Level K), only X's outgoing-edge declaration is modified. DGraph's inverse-query path traverses the edge in either direction without requiring a write to S. Hylla does NOT materialize denormalized inverse-edge fields on sibling nodes; edge removal does not trigger a write to S.
- **Cost bound**: O(depth × LLM-call-cost) per changed node. Depth ≤ ~6 typically (block → file → package → module → project). Acceptable at the per-PR incremental ingest scale.

### §5.4 AST IS the decision for code corpora

For code corpora, the AST provides structural unit boundaries — no decision-maker LLM is needed to chunk the corpus before enrichment dispatch. The decision-maker LLM pattern (for non-code corpora that lack AST boundaries) is `[FUTURE §7.3]`. 5.3's cascade ORDER section applies to code corpora natively. Doc-format files in the corpus (README.md, other markdown files ingested per §6.6) use the markdown adapter's AST-derived section boundaries and participate in the same cascade ORDER.

### §5.5 Operation paths in §6.3 — cross-ref requirement

Cascade walking is an operation path enumerated in OWNERSHIP_CONTRACT.md §6. All §6.3 text describing the cascade walk MUST anchor to `[FUTURE §1.1.17]` / `[FUTURE §7]` for execution semantics. DROP_5b absorbs retroactively. See §9 + §10.

---

## §6. SPEC §6.6 — ingest-all-minus-binary-skip-list pattern

**[R2 REPLACEMENT: The prior §6.1-§6.5 content (named enrichment scopes for code-project docs) is REPLACED in full by the following. The ingest-all-minus-skip-list decision (dev simplification 2026-05-12) supersedes the named-scope approach. Cross-language doc↔code concept-edges are still possible; they emerge naturally because all doc files in the corpus are ingested and participate in concept-extraction; the join key is the concept canonical slug per §4.10. The C8 falsification attack on named-scope completeness is vacated by this replacement — there is no explicit file-list to be incomplete.]**

### §6.1 Current §6.6 state

After 5.1, SPEC §6.6 names the doc-format table (Markdown, HTML, RST, plain text for MVP; AsciiDoc, LaTeX etc. post-MVP) and the research-spike drop as implementation gate. 5.3 replaces the current §6.6's named-scope sub-section (which was proposed in R1 but superseded) with the **ingest-all-minus-binary-skip-list** pattern. The doc-format table sub-sections and research-spike gate sub-sections in existing §6.6 are preserved; 5.3 ADDS a new sub-section after §6.6.4 (markdown-load-bearing). No existing §6.6 prose is removed or revised.

The new sub-section structure: §6.6.5 "Ingest scope — all-minus-binary-skip-list."

### §6.2 Ingest-all-minus-skip-list definition

Hylla ingests EVERY file in the corpus by default. The graph holds everything.

EXCEPT: a hardcoded Go-const skip-list of files with no reading value for Hylla's purpose. The skip-list is **NOT configurable in MVP**; it is a compile-time constant in the Hylla Go binary. Its contents:

- **Lockfiles** (auto-generated; resolved versions surface via LSP/manifest layer): `go.sum`, `Cargo.lock`, `package-lock.json`, `yarn.lock`, `Pipfile.lock`, `Gemfile.lock`, `composer.lock`, `poetry.lock`.
- **Build outputs**: `target/`, `build/`, `dist/`, `bin/`, `out/`.
- **Vendored deps**: `node_modules/`, `vendor/`, `bower_components/`.
- **Tool caches**: `__pycache__/`, `.pytest_cache/`, `.ruff_cache/`, `.mypy_cache/`, `.next/`, `.cache/`, `.tox/`, `.nox/`, `.parcel-cache/`.
- **Binaries**: `*.exe`, `*.dll`, `*.so`, `*.dylib`, `*.a`, `*.o`, `*.class`, `*.pyc`, `*.pyo`.
- **OS junk**: `.DS_Store`, `Thumbs.db`, `desktop.ini`.
- **`.git/` internal directory** (NOT `.github/` — that IS ingested).
- **Archive files**: `*.zip`, `*.tar`, `*.gz`, `*.bz2`, `*.7z`, `*.rar`.

This skip-list is the complete MVP list. The binary implementation is DROP_8+ scope; 5.3 declares the SPEC pattern only.

### §6.3 Manifests ARE ingested (not on skip-list)

Per-language dep manifests carry declarative intent and are ingested for dep tracking and GDD validation (see §6.7). They are NOT on the skip-list. Per-language examples:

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

Manifests are effectively READ-ONLY: devs use tool calls (`go mod add` / `uv add` / `npm install` / etc.); Hylla NEVER directly edits manifest text, even in future Mode 3 GDD (Mode 3 invokes the package manager, not the manifest text).

### §6.4 Read-time filtering

Consumers narrow the ingested corpus at READ TIME via existing tuple sub-axes from 5.2:
- `path_prefix`, `kinds_allow/deny`, `language_allow/deny`, `artifact_allow`, `version_pin`, `version_range`.

There is NO new visibility-specific tuple sub-axis in MVP. The ingest layer is uniform; consumer tuple filters determine what is surfaced per query.

### §6.5 Cross-linking behavior

Concept-edges produced from any ingested doc file (README.md, CHANGELOG.md, `docs/*.md`, `.github/*.md`, CONTRIBUTING.md, etc.) MAY cross into the code corpus. Example: README.md's "Authentication flow" section produces a concept-edge to `func AuthHandler()` in the Go code via the shared concept slug `authentication-flow`. The join key is the concept's canonical slug per §4.10; 5.3 names the BEHAVIOR (doc nodes participate in concept-edge production and may cross into code via shared concept_id).

---

## §6.7 NEW SPEC §6.7 — Dependency tracking + version resolution + cross-corpus references

### §6.7 Placement

NEW top-level §6.7 sub-section immediately after §6.6 in SPEC. The builder inserts §6.7 after the end of §6.6 content.

### §6.7.1 Why manifests get ingested (declarative intent)

LSP-derived dep info gives us "used / resolved" — what the code actually loads. Manifests (`go.mod`, `requirements.txt`, etc.) give us "declared / intent" — what the project SAYS it depends on. Non-redundant:

- **LSP**: in-code imports + resolved package paths + resolved versions.
- **Manifests**: declared version constraints + replace directives + retract directives + toolchain version + optional/test/build deps grouping.

GDD validation needs BOTH: drift detection (declared vs resolved), used-but-not-declared (compile broken), declared-but-unused (`go mod tidy` candidates). Per design notes Part XIX.1.

### §6.7.2 Per-language-adapter contract expansion (retroactive into 5.1 §6.1 via DROP_5b)

The polyglot adapter contract today: Grammar + StructuralMapper + EnrichmentHooks + RefResolver.

5.3's §6.7 declares two additional ports that MUST be added to 5.1's §6.1 adapter contract. Addition is DROP_5b's retroactive scope, but the port definitions are 5.3's:

- **DepManifestParser** (per language) — parses the language's dep manifest(s); emits Module nodes + initial `depends_on` edges with declared version info.
- **StdlibDetector** (per language) — classifies an import path as stdlib vs third-party. Examples: Go (no `domain.tld/` prefix = stdlib); Python (`sys.stdlib_module_names`); Rust (`std::` / `core::` / `alloc::`); TypeScript/JS (Node.js builtin module list).

These ports are named here as 5.3-owned definitions; DROP_5b adds them to the §6.1 table retroactively; per-language implementations ship in per-language adapter drops.

### §6.7.3 Dep model: edge-facets + target-node-attributes

Source nodes carry NO `deps` slice. Deps live as outbound `depends_on` edges in DGraph with `@facets`. Target nodes carry shared attributes referenced by many incoming edges. (Option B — the current-Hylla pattern; DGraph optimizes `@facets` traversal so edge metadata surfaces in the SAME query as edge traversal, not a separate DB call. Target deduplication wins on storage + update efficiency.)

**PER-EDGE FACETS** (on the `depends_on` predicate, per-relationship info):

- `relation_kind` enum: `imports` | `calls` | `cites` | `references` | `links_to` | `extends` | `depends_on_runtime` | `uses_type` | `relates_to` | ...
- `dep_kind` enum: `project_internal` | `stdlib` | `external` (see §6.7.4)
- `declared_version_constraint` string: `"^1.2"` | `"v1.2.3"` | `""` (no manifest declaration)
- `declared_in` string: source manifest path or `""` if from in-code import only
- `location` Position: source-file location of the dep declaration
- `is_test_only` bool (see §6.7.5)
- `is_cross_language` bool (see §6.7.7)
- `is_external_non_ingested` bool (see §6.7.8)
- `metadata` map: free-form (DOI, citation key, arxiv ID, ISBN, etc.)

**PER-TARGET NODE ATTRIBUTES** (on target node, shared across incoming edges):

- `target_id` + DGraph UID
- `target_kind`: `Module` | `Package` | `Function` | `Method` | `Paper` | `Doc` | `Paragraph` | `Concept` | `Binary` | ...
- `target_language`: `go` | `python` | `en` | `""` (lang-agnostic)
- `is_stdlib` bool (target IS stdlib; meaningful for code modules only)
- `resolved_version` string
- `canonical_metadata`: registry URL, ISBN, DOI prefix, module path, etc.

### §6.7.4 dep_kind trichotomy (lang-agnostic)

Same enum across code + docs. Docs effectively use 2 of 3 values (`stdlib` only meaningful for code modules):

- `project_internal` — target within same artifact_ref / project boundary.
- `stdlib` — target is language stdlib (code only).
- `external` — anything else (third-party code, external papers, external docs, cross-language deps, cross-artifact deps, etc.).

Language does NOT determine dep_kind; **project membership** does. `target_language` is a SEPARATE attribute on target node. `dep_kind` is computed at edge-creation time and stored as facet for fast filtering without re-traversing to target.

### §6.7.5 Test-dep direction (DAG asymmetry)

Tests carry outbound `depends_on` edges to:

- (a) **Code under test** (function / method / struct being tested) — relation_kind = `calls` or `uses_type` typically.
- (b) **External deps the tests use** — testing framework, mock libraries, fixtures, snapshot baselines.

Production code does **NOT** carry inbound edges from tests (no inverse materialized). LSP + tree-sitter detect test direction natively via build tags / file naming conventions / `#[cfg(test)]` / `_test.go` suffix / etc. The `is_test_only: true` facet on the edge marks the dep as test-only.

This enables future dead-code-detection algorithms (post-MVP) that detect graph navs that only cycle to tests or don't cycle at all. Per design notes Part XIX.5 + dev clarification 2026-05-12.

### §6.7.6 Two-pass dep resolution per ingest

**Pass 1 — Manifest parsing**: `DepManifestParser` reads each manifest. Emits Module nodes + declared-version `depends_on` edges (relation_kind=`imports`, declared_in=manifest_path, declared_version_constraint=manifest declaration).

**Pass 2 — Source-code import resolution**: tree-sitter + RefResolver/LSP parses imports in source. Resolves each import to:

- **stdlib node** (target.is_stdlib=true, dep_kind=`stdlib`)
- **manifest-declared Module node** (dep_kind=`external`, declared_version_constraint inherited from Pass 1)
- **in-project node** (dep_kind=`project_internal`)
- **UNDECLARED but present** — compile-error candidate; fail-loud per standing principle.

Reconciliation surfaces drift candidates (declared-but-unused, used-but-not-declared, version mismatch). All queryable via DGraph `@facets`. Both passes run concurrently per `[FUTURE §1.1.17]` / `[FUTURE §7]`.

### §6.7.7 Cross-language deps (MVP schema; phased detection)

Schema supports cross-language deps day-one via `is_cross_language: true` facet + `target_language` attribute split.

**MVP detection** (high-confidence cases only):
- **FFI declarations**: `cgo` blocks in Go; `extern "C"` in C++; `ctypes` calls in Python; `extern "C"` FFI in Rust.
- **Subprocess literals**: `subprocess.run(['/usr/bin/foo', ...])` or `os/exec.Command("foo")` with literal binary names.
- **WASM imports**: `import("./module.wasm")` in TS/JS pointing at a WASM bundle.
- **Build-tool invocations**: Makefile `gcc foo.c`, `cargo build`, build-script content.

**Post-MVP detection** (lower-confidence cases): dynamic invocation / runtime FFI / generated code / reflection-driven calls / plugin systems.

### §6.7.8 Cross-graph + cross-artifact + external-non-ingested

**Cross-graph edges** (e.g., concept-mapping across a biology graph and a math graph): `target_id` namespaced (e.g. `graph:biology/concept:dna-replication`). Concept-edges traverse graph boundaries naturally via DGraph predicate-prefix-per-shadow (5.6 territory).

**Cross-artifact**: `target_id` namespaced with artifact version (e.g. `github.com/foo/bar@v1.2.3:internal/baz/Func`). A node in `hylla@main` can `depends_on` a node in `tillsyn@v2.1`.

**External non-ingested**: `target_id` is a URI/identifier scheme (e.g. `arxiv:1234.5678`, `doi:10.1234/...`, `pypi:cobra`, `https://...`). Edge facet `is_external_non_ingested: true`. Target may be a stub node OR just an identifier; future ingest of the target source promotes stub to full node and the edge retains validity.

### §6.7.9 Doc-side dep semantics (same edge model)

Doc/paper corpora use the SAME `depends_on` edge type with facets distinguishing semantics:

- **Paper paragraph cites another paper via arxiv**: edge `{relation_kind: cites, dep_kind: external, is_external_non_ingested: true, metadata: {arxiv_id: "1234.5678", citation_key: "Smith2023"}}`. Target Paper node (if ingested) or arxiv URI stub.
- **README links to external URL**: edge `{relation_kind: links_to, dep_kind: external, is_external_non_ingested: true, metadata: {url: "https://..."}}`.
- **README references in-repo doc**: edge `{relation_kind: references, dep_kind: project_internal}`. Target is in-graph Doc node.
- **Concept-edge biology→math**: edge `{relation_kind: relates_to, dep_kind: external, metadata: {confidence: 0.7, algo_id: "concept-extract@v0.3"}}`. Target Concept(math) in math graph.

### §6.7.10 GDD validation use cases

The dep model enables these GDD validation patterns (queried via DGraph `@facets`):

- **Drift detection**: `declared_version_constraint` (edge facet from Pass 1) vs `resolved_version` (target node) — compare.
- **Used-but-not-declared**: in-code imports (Pass 2) with no matching manifest declaration (Pass 1) — fail-loud config-error.
- **Declared-but-unused**: manifest declarations (Pass 1) with no in-code import (Pass 2) — `go mod tidy` candidate; warning.
- **Cross-language dep audit**: filter edges where `is_cross_language: true` — surface for review.
- **External-non-ingested surface**: filter edges where `is_external_non_ingested: true` — list targets that could be ingested (papers, docs).

---

## §7. NEW §4.X — re-review cadence as consumer-configurable lane

### §7.1 What 5.2 deferred

5.2 registered `capability_tier.review_cadence` with type `object` and default `consumer-defined`, with shape explicitly deferred to 5.3. 5.3 now fills the shape.

### §7.2 Design evidence

Design notes Part IX.2 gives three load-bearing reasons the re-review cadence matters:
- Per-domain customization (different embedder versions suit different domains; cadence enables per-domain comparison).
- Replaceable algorithms: old edges keep their `algo_provenance`; new edges carry the new version. Querying "only edges from algorithm v0.4.0+" evaluates new versus old without big-bang re-ingest.
- Trust-tier filtering by `algo_provenance`: consumers can restrict to human-curated edges only.

Design notes Part XI.2 explicitly flags "Re-review cadence sub-axis API — exact shape of consumer config" as an open question. 5.3 is the owner; this SKETCH resolves it.

### §7.3 Concrete cadence shape recommendation

The `capability_tier.review_cadence` object has the following schema:

```
review_cadence: {
  mode: enum {
    continuous,            // re-review any node with review_due=true as soon as it surfaces
    on-write,              // re-review when the node's source content changes (merge-cascade trigger); BACKGROUND — non-blocking
    scheduled,             // periodic sampling pass at configured interval
    disabled,              // no re-review; new algorithm versions only mark review_due=true, don't trigger
  },
  // mode=scheduled only:
  interval: string,         // ISO 8601 duration; e.g. "P7D" (weekly), "P1D" (daily)
  sample_rate: float,       // 0.0–1.0; fraction of review_due=true nodes sampled per scheduled pass
  // applies to all modes:
  min_confidence_delta: float,  // 0.0–1.0; skip re-review if algo_confidence delta vs old value < threshold
                                //   (avoids expensive re-review when new algorithm version produces similar confidence)
  algo_scope: list of string,   // empty=all algorithms; non-empty=only re-review nodes produced by listed algos
                                //   format: "<algo-name>" (matches any version) or "<algo-name>@<semver>" (exact version range)
                                //   entry format per §4.3 (5.6 algo-registry; see §14.6)
}
```

**Default value** (the built-in when `review_cadence={}` is unset or empty):
- `mode: disabled` — no automatic re-review. Consumer opt-in only.
- All other keys absent (not applicable when mode=disabled).

**Rationale for `disabled` as default**: automatic re-review triggers LLM calls. An opt-out default prevents surprise cost for consumers who have not considered their cadence policy. HOWEVER: when any node has `review_due=true` and the spawn's cadence is `disabled`, Hylla emits a **startup warning**: e.g. `WARNING: algo 'concept-extractor@v0.3' has N unreviewed nodes; consider setting review_cadence.mode to a non-disabled value`. This ensures no silent staleness: operators who upgrade their algorithm version see a visible signal even under the default-disabled policy. Opt-out of the warning is possible via config; the warning class is suppressable. Per LOCK C3 (see §14.2).

### §7.4 Mode semantics

- **`continuous`**: the enrichment pipeline checks `review_due=true` as a filter on any node it processes. Effectively: re-review is a background pass that runs whenever capacity exists and `review_due=true` nodes are in the queue. Anchors to `[FUTURE §1.1.17]` / `[FUTURE §7]` for scheduling.
- **`on-write`**: the merge-cascade (§6.3) triggers re-review on nodes whose source content changed. Re-review dispatch is **BACKGROUND** — non-blocking. The merge walk marks affected nodes as re-review candidates; a background job picks them up after the merge completes. This is the safer architecture: merge-cascade returns fast; re-review LLM cost is deferred. Per LOCK Q1. NOTE: a consumer who sets `on-write` and queries search results immediately after a merge may receive results reflecting stale enrichment until the background re-review job completes. This is expected behavior and MUST be noted in the SPEC prose.
- **`scheduled`**: a periodic sweep samples `sample_rate` fraction of `review_due=true` nodes at `interval` cadence. Designed for large corpora where full continuous re-review is too expensive but drift detection matters on a weekly/monthly basis.
- **`disabled`**: `review_due=true` is set on nodes by the registry version check, but no automatic enrichment re-run occurs. A consumer can query `WHERE enrichment_metadata.review_due = true` and trigger manual re-review via their own tooling. Startup warning fires per §7.3.

### §7.5 New §4.X section placement

The new §4.X section lands immediately after the current last §4.N slot in SPEC (at build time the builder runs `grep -nE '^### §4\.[0-9]+' SPEC.md` to confirm the next available slot — see §16 Q5). Its content: the cadence shape schema from §7.3, mode semantics from §7.4, and the cross-ref to §3.1.3's `capability_tier.review_cadence` keypath (which is how consumers configure this per-spawn).

---

## §8. NEW §1.2.4.5 — `summary_policy.doc_files` rule

### §8.1 What 5.2 deferred

5.2 registered `capability_tier.summary_policy.doc_files` in the §3.1.3 table with note "Rule definition pending §1.2.4.5 (forthcoming in a subsequent SPEC-revision drop)." 5.3 is that subsequent drop. This rule becomes §1.2.4.5, joining §1.2.4.1-§1.2.4.4 (all landed in 5.1).

### §8.2 Rule definition

**§1.2.4.5 `doc_files` summary lane** — For passage-tier nodes produced from doc-format enrichment scopes (doc files in the ingested corpus per §6.6, research papers, doc corpora):

The default behavior is **`summary_long_only`**: LLM summary call runs on `kind=Section` nodes; skips on ALL other doc-side tier-1 kinds. Concept-tag extraction runs everywhere regardless of this rule. Embedding runs everywhere regardless of this rule.

`summary_long_only` explicitly names which kinds DO and DO NOT get LLM summary under this mode:

- **Gets LLM summary under `summary_long_only`**: `kind=Section` only.
- **Skips LLM summary under `summary_long_only`**: `Heading`, `Paragraph`, `Theorem`, `Lemma`, `Proof`, `Definition`, `Corollary`, `Example`, `Remark`, `BibEntry`, and all other doc-side tier-1 kinds not explicitly named above.

Rationale for Theorem-family exclusion from `summary_long_only`: Theorem, Lemma, Proof, etc. are not "long form" in the way Section is; they are short-form assertions. Research-paper consumers who need Theorem-level summaries must use `summary_all` or `per_kind: { Theorem: true, ... }`. This is the intentional design; the asymmetry is load-bearing.

Configurable per consumer via the `summary_policy.doc_files` tuple keypath (§3.1.3):
- **`summary_long_only` (DEFAULT)**: summary on `kind=Section`; skip on all other doc-side tier-1 kinds. For most code-project doc consumers, section-level summaries provide enough signal without bloating storage with paragraph summaries.
- **`summary_all`**: LLM summary on every doc-side tier-1 node regardless of kind. Research-paper consumers that want Theorem-level AND Paragraph-level summaries use this. NOTE: `summary_all` applies ONLY to tier-1 doc-side nodes. Tier-2 nodes always skip per §1.2.4.4.
- **`concept_extraction_only`**: skip ALL LLM summary calls on doc-format nodes; run only concept-extraction pass. Reduces cost significantly; loses the semantic summary on Section nodes. Suitable when the doc corpus is large and concept-edge production is the only goal.
- **`disabled`**: no LLM activity on doc-format nodes at all. Not even concept-extraction. The doc-corpus nodes are structural-only in the graph.

### §8.3 Composition with other summary-policy rules

`summary_policy.doc_files` composes with the existing §1.2.4 rules:
- `summary_policy.per_kind` (§1.2.4.3) OVERRIDES the `doc_files` rule per kind. A consumer using `doc_files=summary_long_only` but setting `per_kind: { Theorem: true }` gets Theorem-level summaries on academic-paper nodes. Composition rule: `per_kind` is a VETO-and-GRANT over the `doc_files` default.
- The token-count floor (§1.2.4.1) applies ON TOP of the `doc_files` rule: even if `doc_files=summary_all`, a `Paragraph` node below 50 tokens still skips the LLM call.
- **Tier-2 always skip-summary (§1.2.4.4) is UNCONDITIONAL and overrides `doc_files=summary_all`**: doc-side tier-2 nodes (Citation, Equation, Figure, Table, CodeBlock) skip LLM summary regardless of the `doc_files` value. Per LOCK Q3 (§14.7). This is a hard rule with no override path.

### §8.4 SPEC text placement

The §1.2.4.5 rule joins the existing §1.2.4 block in SPEC §1.2.4. It follows §1.2.4.4 (Tier-2 always skip-summary). The "Scope fence" note at the end of §1.2.4 is updated to note that `summary_policy.doc_files` keypath is now live in §3.1.3 with the rule definition here in §1.2.4.5.

---

## §9. Cross-sub-drop fences — explicit §-anchor cross-references

This section catalogues every concept 5.3 SPEC text touches that is owned by another sub-drop, with the required cross-ref anchor form.

### §9.1 Concept-node identity fields → 5.6

5.3 SPEC text does not define `slug`, `aliases`, or `external_refs` on concept nodes. When 5.3 SPEC text says "the concept's canonical slug is the join key," it cross-references §4.10 for the identity mechanism. Acceptable anchor form: *"Cross-artifact concept linkage uses the canonical slug per §4.10."*

### §9.2 Algorithm registry entry shape → 5.6

5.3's `enrichment_metadata` field (§4) carries the pointer string `algo_provenance`. The entry shape — what `internal/algoregistry/` stores at that key — is §4.3's territory (forthcoming 5.6 §4.3 amendment). Acceptable anchor form: *"The `algo_provenance` string references an algorithm registry entry per §4.3."*

### §9.3 Concurrent enrichment execution → 5.7 (`[FUTURE §1.1.17]` + `[FUTURE §7]`)

Every 5.3 SPEC section that describes an operation path requiring concurrent execution MUST include an anchor. The operation paths in 5.3 scope:

| 5.3 operation path | Required anchor |
|---|---|
| LLM dispatch for concept extraction (§4.11) | *"LLM concept-extraction dispatch is concurrent per `[FUTURE §1.1.17]` and `[FUTURE §7]`."* |
| Cascade walking (§6.3 ORDER) | *"The cascade ORDER is the dep-constraint graph; concurrent execution of ready nodes is per `[FUTURE §1.1.17]` and `[FUTURE §7]`."* |
| Doc-corpus enrichment dispatch (§6.6 + §4.X) | *"Doc-corpus enrichment dispatch is concurrent per `[FUTURE §1.1.17]` and `[FUTURE §7]`."* |
| Re-review cadence dispatch (§4.X + new §4.X) | *"Re-review enrichment dispatch follows the execution model per `[FUTURE §1.1.17]` and `[FUTURE §7]`."* |
| DB reads / writes in re-review pass (§4.1 `enrichment_metadata`) | *"DB reads and writes for re-review are concurrent-safe per `[FUTURE §1.1.17]` and `[FUTURE §7]`."* |
| Dep resolution passes (§6.7 two-pass) | *"Dep resolution passes run concurrently per `[FUTURE §1.1.17]` and `[FUTURE §7]`."* |

**Timing of anchors**: 5.3 is exempt from enforcement at its own build time (5.7 has not landed; §1.1.17 and §7 are forthcoming). DROP_5b absorbs these anchors retroactively with mechanical orch-direct edits per OWNERSHIP_CONTRACT.md §5. The bracket-marker `[FUTURE §1.1.17]` form is mechanically replaceable by DROP_5b: `sed -i 's/\[FUTURE §1\.1\.17\]/§1.1.17/g' SPEC.md` (and equivalent for `[FUTURE §7]`). The builder writes the bracket-marker form; DROP_5b replaces it.

### §9.4 Multi-tenant dispatch → 5.7

The `scope_binding.tenant_id` sub-axis and per-tenant goroutine quotas are 5.7's scope. 5.3 SPEC text does not reference tenant isolation; the cascade ORDER is tenant-agnostic (the ORDER is a property of the dep graph, not of tenant identity).

### §9.5 Config storage for `review_cadence` values → 5.5

The TOML-layer storage location for `review_cadence` object values (L2 project config, L3 per-graph config, etc.) is 5.5's config cascade. 5.3 declares the shape; 5.5 declares where it lives. Acceptable anchor form: *"Storage and config-layer resolution for `review_cadence` follows the config cascade per §3.1.X."*

### §9.6 Decision-maker LLM for non-code doc boundaries → 5.7

Doc files ingested per §6.6 (README.md, CHANGELOG.md, docs/*.md, `.github/*.md`, etc.) use the markdown adapter's section-heading AST as structural boundaries — they do NOT require a decision-maker LLM. For non-code corpora that lack reliable section boundaries (raw-text doc dumps, PDFs, heterogeneous archives), the DM-LLM pattern is `[FUTURE §7.3]`. 5.3 SPEC text for §6.6 does NOT describe the DM-LLM pattern; it names the scope and notes that ad-hoc non-structured-doc corpora anchor to `[FUTURE §7.3]` for unit-boundary detection.

### §9.7 DepManifestParser + StdlibDetector ports → DROP_5b retroactive into 5.1 §6.1

5.3 NAMES these ports as part of the §6.7 dep-tracking model. The retroactive addition to 5.1's §6.1 adapter contract table is DROP_5b scope. Acceptable anchor form: *"DepManifestParser and StdlibDetector ports per §6.1 (retroactively added by DROP_5b)."*

---

## §10. Cross-ref discipline application — operation-path enumeration

Per OWNERSHIP_CONTRACT.md §6, every 5.3 SPEC text section touching an operation path below must anchor to `[FUTURE §1.1.17]` / `[FUTURE §7]`.

| Operation path (OWNERSHIP_CONTRACT.md §6) | Appears in 5.3 SPEC? | Required anchor | Status |
|---|---|---|---|
| LLM dispatch (concept extraction, summarization) | YES — §4.11 concept extraction | `[FUTURE §1.1.17]` + `[FUTURE §7]` | DROP_5b absorbs |
| Cascade walking (bottom-up topological walk) | YES — §6.3 | `[FUTURE §1.1.17]` + `[FUTURE §7]` | DROP_5b absorbs |
| Doc / paper enrichment dispatch | YES — §6.6 + §4.X | `[FUTURE §1.1.17]` + `[FUTURE §7]` | DROP_5b absorbs |
| Writes to DGraph (enrichment_metadata, re-review results) | YES — §4.1.1 | `[FUTURE §1.1.17]` + `[FUTURE §7]` | DROP_5b absorbs |
| Reads from DGraph (re-review query by review_due) | YES — §4.4 | `[FUTURE §1.1.17]` + `[FUTURE §7]` | DROP_5b absorbs |
| Structural parsing (tree-sitter invocation) | INDIRECT — §6.6 uses markdown adapter; §6.7 dep resolution uses tree-sitter | `[FUTURE §1.1.17]` + `[FUTURE §7]` | DROP_5b absorbs |
| Algorithm registry invocation | YES — §4.1.1 enrichment_metadata pointer | `[FUTURE §1.1.17]` + `[FUTURE §7]` | DROP_5b absorbs |
| Ingestion pipeline dispatch (dep resolution two-pass) | YES — §6.7.6 | `[FUTURE §1.1.17]` + `[FUTURE §7]` | DROP_5b absorbs |

**None of the above require 5.3 to block on 5.7**: the cross-refs are FORWARD POINTERS using the bracket-marker form `[FUTURE §1.1.17]` that DROP_5b adds mechanically.

**5.4-onward enforcement note**: per OWNERSHIP_CONTRACT.md §6, plan-QA falsification on 5.4 / 5.5 / 5.6 / 5.7 and all post-DROP_5 SPEC-amending drops MUST attack missing cross-refs as substantive findings. 5.3 is the last sub-drop in the exempt window.

---

## §11. §1.1.X invariant slot check

5.3 does NOT claim a new §1.1.X invariant slot.

**Rationale**: The cascade ORDER (bottom-up topological traversal) is a §6.3 architectural property, not a falsifiable performance-or-safety invariant at the §1.1.X level. The falsifiable invariant for concurrent ORDER enforcement is §1.1.17 (owned by 5.7): "level-by-level serial dispatch is forbidden." 5.3's contribution is the ORDER itself (the dep-constraint graph); 5.7's §1.1.17 makes it falsifiable from a concurrency-enforcement standpoint.

Concept-extraction being LLM-driven is a behavioral design choice, not a falsifiable SPEC invariant at the §1.1.X level.

**Slot table check (per C4 build-time rule)**: builder MUST verify the §1.1.X slot list at build time. As of this SKETCH (2026-05-12):
- §1.1.11-§1.1.13: LANDED (5.1).
- §1.1.14: reserved (5.4).
- §1.1.15: reserved (5.5).
- §1.1.16: LANDED (5.2 build active 2026-05-12).
- §1.1.17: reserved (5.7).
- §1.1.18+: reserved (5.6).

5.3 adds NO new slot. Builder runs `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md` at build time to verify no collision.

---

## §12. Droplet sizing recommendation

**Single droplet 5.3.1.** The entire 5.3 scope is one SPEC.md diff in one builder pass.

**Rationale** (per DROP_5.1 §14.1 + DROP_5.2 §12 precedent):

- SPEC-amendment drops are markdown-only. The single file under change is `SPEC.md`.
- The change touches multiple §s (§4.11, §4.1.1, §6.3, §6.6, §6.7 NEW, new §4.X, §1.2.4.5 addition) but they are all part of one coherent narrative: concept-extraction → cascade ORDER → ingest scope → dep tracking → cadence shape → doc_files rule. Splitting these across droplets would require same-file `blocked_by` coordination with no quality gain.
- Build-QA falsification's section-by-section attack covers all §s regardless of droplet count.
- The scope is bounded: no new §1.1.X slots; no Go code; no new top-level SPEC sections beyond §4.X and §6.7.

**Exception trigger**: if build-QA finds the single-droplet is producing ambiguous QA verdicts (QA fails §6.7 but passes §4.11, making the fix unclear), split into two droplets: 5.3.1a (§4.11 + §4.1.1 + §1.2.4.5 + new §4.X) and 5.3.1b (§6.3 + §6.6 + §6.7), with 5.3.1b blocked by 5.3.1a. Planner decides at Phase 1.

### §12.1 Droplet 5.3.1 — SPEC.md amendments

- **Paths:** `SPEC.md` (worktree root).
- **Packages:** — (markdown only).
- **Acceptance:** each of §3-§8 above lands in SPEC.md per its specification; sentinels in §13 below pass mechanically.
- **Blocked by:** — (5.2 must be done per sequential ordering; single droplet, no sibling blocker).

---

## §13. Acceptance sentinels

Mechanical verification of the SPEC.md diff. All sentinels use SPEC §-anchors only — no workflow drop-IDs (C1 rule).

### §4.11 reframe checks

- **§13.1** `grep -E 'algo_provenance=llm-concept-extraction' SPEC.md` returns ≥1 match in §4.11 prose. Builder commits the exact literal phrase `algo_provenance=llm-concept-extraction` as the provenance string value format for LLM-extracted concept-edges.

- **§13.2** `grep -E 'human-curated' SPEC.md` returns ≥2 matches (one in §4.11 for override semantics, one in §4.1.1 or §4.3 area where algo_provenance allowlist examples appear). Confirms human-curated override framing landed.

- **§13.3** `grep -E 'review_due' SPEC.md` returns ≥1 match in §4.1.1 prose. Confirms the review-due dimension on the enrichment_metadata field.

### §4.1.1 enrichment_metadata field checks

- **§13.4** `grep -E 'enrichment_metadata' SPEC.md` returns ≥3 matches (one in §4.1.1 field definition, one in §4.11 flow prose, one in §3.1.3 or §4.3 cross-ref area). Confirms the field is named consistently. NOTE: the edge-level `algo_metadata` (design notes Part IX.4 edge parameter bag) is a DISTINCT field; §13.4 targets `enrichment_metadata` (node-level provenance pointer) only.

- **§13.5** `grep -E 'algo_version' SPEC.md` returns ≥1 match in §4.1.1. Confirms the pointer field shape includes the version dimension.

- **§13.6** `grep -E 'review_pass' SPEC.md` returns ≥1 match. Confirms the monotonic review counter field.

### §6.3 cascade ORDER checks

- **§13.7** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '(bottom-?up|leaves.{0,20}root).{0,80}(dep|enrich|level)'` returns ≥1 match. Confirms the bottom-up direction + level-based semantics are stated inside the §6.3 section specifically.

- **§13.8** `grep -E 'merge.{0,20}(ancestor|ancestors).{0,30}(only|walk)' SPEC.md` OR `grep -E '(walks|walk).{0,20}(ancestor|ancestors).{0,30}(only|exclusively)' SPEC.md` returns ≥1 match. Confirms the ancestor-walk-only invariant of the merge cascade.

- **§13.9** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -iE 'children.{0,40}never.{0,40}re-touch'` returns ≥1 match. Uses `-i` for case-insensitivity and extracts the §6.3 section to verify the invariant is stated in the right structural position.

- **§13.10** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '\[FUTURE §1\.1\.17\]|\[FUTURE §7\]'` returns ≥2 matches. Confirms the forward cross-ref anchors to §1.1.17 / §7 are present inside §6.3 specifically. Bracket-marker form is mechanically verifiable; DROP_5b replaces markers with landed §-anchors.

### §6.6 ingest-all-minus-skip-list checks

- **§13.11** `awk '/^### §6\.6/,/^### §6\.7/' SPEC.md | grep -cE 'ingest.{0,40}all'` returns ≥1 match. Confirms default-ingest behavior is stated inside §6.6.

- **§13.12** `awk '/^### §6\.6/,/^### §6\.7/' SPEC.md | grep -cE 'skip-list|skip.list'` returns ≥1 match in §6.6. Confirms the skip-list pattern is named.

- **§13.13** `grep -E 'go\.sum|Cargo\.lock|node_modules' SPEC.md` returns ≥2 matches in §6.6 (representative skip-list items named). Confirms skip-list contents are enumerated.

- **§13.14** `grep -E 'go\.mod|requirements\.txt|package\.json' SPEC.md` returns ≥2 matches in §6.6/§6.7 (representative manifests named as NOT on skip-list). Confirms manifests are distinguished from skip-list items.

### §6.7 dep-tracking model checks

- **§13.15** `grep -E '^### §6\.7' SPEC.md` returns ≥1 match. Confirms the new §6.7 section heading landed.

- **§13.16** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'depends_on'` returns ≥1 match in §6.7. Confirms the `depends_on` edge predicate is named.

- **§13.17** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'dep_kind'` returns ≥1 match in §6.7. Confirms the dep_kind facet is named.

- **§13.18** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'project_internal'` returns ≥1 match in §6.7. Confirms the trichotomy is named.

- **§13.19** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'is_test_only'` returns ≥1 match in §6.7. Confirms test-dep direction is named.

- **§13.20** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'is_cross_language'` returns ≥1 match in §6.7. Confirms cross-language facet is named.

- **§13.21** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'is_external_non_ingested'` returns ≥1 match in §6.7. Confirms external-non-ingested facet is named.

- **§13.22** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'DepManifestParser'` returns ≥1 match. Confirms the DepManifestParser port is named (cross-ref to §6.1 adapter contract via DROP_5b).

- **§13.23** `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'StdlibDetector'` returns ≥1 match. Confirms the StdlibDetector port is named.

### §4.1.1 enrichment_metadata placement + §1.2.4.5 doc_files rule checks

- **§13.24** `grep -E '§4\.1\.1' SPEC.md` returns ≥1 match. Confirms the new sub-section is numbered.

- **§13.25** `grep -E '§1\.2\.4\.5' SPEC.md` returns ≥1 match. Confirms the new sub-rule is numbered.

- **§13.26** `grep -E 'summary_long_only' SPEC.md` returns ≥2 matches (one in §3.1.3 table as keypath default — from 5.2 build — and one in §1.2.4.5 rule definition). Confirms rule text landed.

- **§13.27** `grep -E 'concept_extraction_only' SPEC.md` returns ≥2 matches (one in §3.1.3 from 5.2 + one in §1.2.4.5). Confirms enum variant is in rule text.

- **§13.28** `grep -E 'summary_policy\.doc_files' SPEC.md` returns ≥2 matches (§3.1.3 keypath entry from 5.2 + §1.2.4.5 rule definition cross-ref). Confirms the keypath and rule are linked.

### §4.X re-review cadence shape checks

- **§13.29** `grep -E 'review_cadence' SPEC.md` returns ≥3 matches (§3.1.3 keypath entry from 5.2 + new §4.X shape definition + §4.1.1 enrichment_metadata connection prose).

- **§13.30** `awk '/^### §4\.(1[4-9]|[2-9][0-9])/','/^### §[0-9]/' SPEC.md | grep -cE 'continuous|on-write|scheduled|disabled'` returns ≥4 matches within the §4.X cadence section (one per mode enum value). Uses section-extraction to verify all four mode values appear inside the cadence-shape block specifically, not in unrelated SPEC text.

- **§13.31** `grep -E 'sample_rate' SPEC.md` returns ≥1 match in §4.X. Confirms the cadence object has the sampling field.

- **§13.32** `grep -E 'min_confidence_delta' SPEC.md` returns ≥1 match in §4.X. Confirms the skip-on-negligible-delta field.

### Cross-ref discipline checks (C2 / C1 / C10)

- **§13.33** No workflow drop-IDs in 5.3's SPEC additions: `git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` returns zero matches.

- **§13.34** No `v2` framing: `git diff HEAD SPEC.md | grep -E '^\+.*(\bHylla v2\b|\bHylla 2\b|next-gen Hylla|Hylla successor)'` returns zero matches. (Tightened per OWNERSHIP_CONTRACT.md §8 — targets Hylla-specific v2 framing, not third-party version refs.)

- **§13.35** Bracket-marker forward-pointer form: `git diff HEAD SPEC.md | grep -E '^\+.*forthcoming'` returns zero matches. All forward-pointers use `[FUTURE §1.1.17]` / `[FUTURE §7]` bracket-marker form; no bare "forthcoming" in SPEC additions.

### Preservation checks

- **§13.36** Existing §1.1.1 through §1.1.16 still present: `grep -E '^- \*\*§1\.1\.(1[0-6]|[1-9])\b' SPEC.md` returns ≥16 matches.

- **§13.37** `mage check` from `next/` exits 0. SPEC.md edits don't touch Go code; trivially green.

- **§13.38** `git diff HEAD SPEC.md | grep -E '^\+.*§[0-9]+\.[0-9]+'` returns ≥4 matches. Confirms the 5.3 diff contains internal §-anchor cross-references (non-trivial, coherent additions).

### SCC + multi-root checks (C5)

- **§13.39** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '(SCC|strongly[- ]connected|cyclic dep|cyclic.{0,20}dep)'` returns ≥1 match. Confirms SCC-collapse handling is stated inside §6.3.

- **§13.40** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '(multi.?root|multiple roots|independent cascade)'` returns ≥1 match. Confirms multi-root handling is stated inside §6.3.

---

## §14. Locked decisions

### §14.1 Single droplet

**LOCKED:** One SPEC.md diff in one builder pass. SPEC-amendment drops are markdown-only; same rationale as 5.1 §14.1 + 5.2 §12. Exception trigger described in §12.

### §14.2 `review_cadence` default is `mode: disabled` + startup warning

**LOCKED (LOCK C3):** The default re-review cadence mode is `disabled`. Automatic re-review triggers LLM calls; an opt-out default prevents surprise cost. This is the "primitives-not-policy" default (§1.1.4): Hylla provides the mechanism; consumers opt in to the cost.

HOWEVER: when any node has `review_due=true` and the spawn's cadence is `disabled`, Hylla emits a **startup warning** (e.g. `WARNING: algo 'concept-extractor@v0.3' has N unreviewed nodes; consider setting review_cadence.mode to a non-disabled value`). Rationale: the footgun of silently stale nodes after an algorithm version upgrade is addressed without imposing surprise LLM cost. Best of both: no surprise cost + no silent staleness. The warning is suppressable via config (for operators who have consciously chosen `disabled` indefinitely).

### §14.3 `enrichment_metadata` field is on the node (renamed from `algo_metadata`)

**LOCKED (LOCK F1 + LOCK C4):** `enrichment_metadata` lives as a JSON field on enriched graph nodes (alongside `summary`, `embedding`, etc.), not as a separate edge type. The field is a pointer to an algorithm registry entry. This placement enables efficient `WHERE enrichment_metadata.review_due = true` queries over nodes.

The edge-level `algo_metadata` field (design notes Part IX.4 — algorithm-specific parameters like `{"embedder_model": "starcoder-1.3b", "threshold": 0.78}` on `depends_on` and other edges) is a DISTINCT concept and retains its name. The two uses are different graph elements with different schemas; the rename `algo_metadata` → `enrichment_metadata` for the node-level field eliminates the naming collision.

**DGraph `@index` requirement (LOCK C4):** `enrichment_metadata.review_due` MUST have an `@index` declaration in the DGraph schema for hot query paths (e.g. re-review-candidate lookup). Per OWNERSHIP_CONTRACT.md §7 DQL discipline mandate: the builder uses Context7 for current DGraph v25+ `@index` + JSON sub-field syntax. The "efficient query" claim in §4.4 is only true with a proper index; the SPEC text MUST include the `@index` requirement for `review_due`.

### §14.4 Merge-cascade children-never-re-touched is HARD

**LOCKED:** When node X merges into live, X's children (dep-set at Level K-1 and below) are NEVER re-enriched as part of the merge cascade. This is a cost-bound invariant: O(depth × cost). The only exception is if a child's OWN source content changed in the same commit (it would be its own changed node, triggering its own cascade walk). Two orthogonal triggers: content-changed → re-enrich from that node up; parent-changed → re-enrich ancestors (the existing path) but NOT the unchanged children.

### §14.5 Ingest-all-minus-binary-skip-list; NOT configurable in MVP

**LOCKED:** Hylla ingests every file in the corpus EXCEPT the hardcoded Go-const skip-list (§6.2). The skip-list is not configurable in MVP. No classifier pipeline, no visibility node-field, no visibility tuple sub-axis, no ingest-mode CLI args, no LLM at ingest time. Read-time filter via existing tuple sub-axes from 5.2. Post-MVP: configurable skip-list (REFINEMENTS.md tracking).

### §14.6 `algo_scope` entry format in cadence object defers to 5.6

**LOCKED:** The `algo_scope` list inside the `review_cadence` object takes algo-reference strings in the same format as `trust.algo_provenance_allowlist`. That entry format is being defined by 5.6 (algo registry sub-drop). 5.3 names the field and its semantic (filter by algorithm) but commits the format as "per §4.3" — the same format-defers-to-5.6 pattern as 5.2's §14.15.

### §14.7 Tier-2 always-skip-summary is unconditional; `doc_files=summary_all` does NOT override it

**LOCKED (LOCK Q3):** `doc_files=summary_all` applies ONLY to tier-1 doc-side nodes. Tier-2 doc-side nodes (Citation, Equation, Figure, Table, CodeBlock) skip LLM summary per §1.2.4.4 unconditionally. `doc_files=summary_all` cannot override this. The §1.2.4.4 tier-2-always-skip-summary rule is a HARD unconditional rule that takes precedence over all `doc_files` values. No override path exists.

### §14.8 `summary_policy.doc_files` composes with `summary_policy.per_kind`

**LOCKED:** `per_kind` overrides `doc_files` at the kind level. A consumer using `doc_files=summary_long_only` but setting `per_kind: { Theorem: true }` gets Theorem-level summaries on academic-paper nodes. Composition rule: `per_kind` is a VETO-and-GRANT over the `doc_files` default — it can both grant summary for kinds the `doc_files` rule would skip AND deny summary for kinds the `doc_files` rule would include.

### §14.9 Concept-edges from doc nodes participate in the same concept canonical-ID

**LOCKED:** When a doc file produces a concept-edge, it uses the same concept canonical-ID mechanism (5.6's §4.10 hybrid slug + alias table) as code-corpus concept-edges. There is no separate doc-corpus concept namespace. The join key is universal: code functions and doc sections that mention "Convex Optimization" BOTH link to `concept_id=convex-optimization`.

### §14.10 §1.1.17 slot — 5.3 lands a STUB; 5.7 owns full clauses

**LOCKED (REFINED 2026-05-12 post-TME-audit):** 5.3 lands the `§1.1.17` SLOT itself plus a single-paragraph invariant statement (the dep-set-satisfied dispatch rule + the level-by-level-serial-forbidden negative). 5.3 does NOT author falsification clauses, the ready-queue scheduler shape, goroutine pool, back-pressure semantics, or any execution-model content — those remain 5.7's scope. 5.7 expands the stub with full falsification language + execution-model integration.

Rationale for the refinement: 5.3 is already authoring §6.3 cascade ORDER; co-locating the invariant statement avoids a `[FUTURE §1.1.17]` anchor in 5.3 SPEC text that only DROP_5b can resolve. Locking the invariant paragraph EARLY lets 5.4 / 5.5 / 5.6 SKETCH authors cross-ref `§1.1.17` as a real anchor instead of a `[FUTURE]` marker. Cross-sub-drop ownership stays clean: 5.3 owns the slot + invariant statement; 5.7 owns the falsifiable clauses + execution model.

(The prior version of this lock — "5.3 does NOT claim §1.1.17 at all" — is superseded by this refinement. A29 in PLAN.md encodes the build-time acceptance criteria.)

### §14.11 No Go code in 5.3

**LOCKED:** SPEC.md amendments only.

### §14.12 Multi-root: N independent cascades (not synthetic repo-root)

**LOCKED (absorbs C5):** Repositories with multiple top-level packages (no shared root) run N independent cascade enrichments concurrently — one per root. No synthetic repo-root node is injected. This matches the "primitives provider" framing; per-package enrichment is naturally parallelizable.

### §14.13 Cyclic deps: SCC-collapse is the canonical handling

**LOCKED (absorbs C5):** When the dep-graph contains a cycle, Hylla collapses the strongly-connected component (SCC) to a single enrichment unit. All SCC-member nodes are enriched together in a combined LLM context call; an SCC marker is recorded; ancestors of the SCC treat it as a unit. A cross-level cycle (not within an SCC) is a config-error fail-loud case: Hylla halts enrichment for the affected subtree and surfaces the error.

### §14.14 on-write cadence is BACKGROUND (non-blocking merge)

**LOCKED (LOCK Q1):** `review_cadence.mode = on-write` triggers BACKGROUND (non-blocking) re-review dispatch. The merge-cascade walk marks affected nodes as re-review candidates; a background job picks them up after the merge completes. The merge-cascade itself is NOT blocked. Per forthcoming §1.1.17 ready-queue scheduler semantics.

### §14.15 Forward-pointer form is bracket-marker `[FUTURE §X]`

**LOCKED (absorbs C10):** All forward-pointers to not-yet-landed SPEC sections use the bracket-marker form `[FUTURE §X]` (e.g. `[FUTURE §1.1.17]`, `[FUTURE §7]`, `[FUTURE §7.3]`). DROP_5b absorbs these mechanically: `sed -i 's/\[FUTURE §1\.1\.17\]/§1.1.17/g' SPEC.md` (and equivalents). The bare word "forthcoming" must NOT appear in any SPEC additions (§13.35 sentinel enforces).

---

## §15. Deferred items

- **§15.1 `algo_scope` entry format in `review_cadence`** — deferred to 5.6 (algo registry). 5.3 registers the field name + semantic; format is per §4.3.

- **§15.2 Concept canonical-ID mechanism** — deferred to 5.6 (§4.10 hybrid slug + alias table). 5.3 names the join-key concept but does not define the canonical-ID mechanism.

- **§15.3 Algorithm registry entry shape** — deferred to 5.6 (§4.3). 5.3 defines the `enrichment_metadata` pointer field on the node; 5.6 defines the registry entry the pointer addresses.

- **§15.4 Config storage for `review_cadence` values** — deferred to 5.5. How `capability_tier.review_cadence` values live at L2-L6 config layers, and the DGraph mirror representation of cadence config, is 5.5's scope.

- **§15.5 Decision-maker LLM for non-structured docs** — deferred to 5.7 (§7.3). Doc files with markdown AST use the markdown adapter; the DM-LLM pattern for raw non-structured doc corpora (PDFs, raw-text dumps) is 5.7's scope.

- **§15.6 Per-tenant cadence isolation** — deferred to 5.7. The `review_cadence` shape is tenant-agnostic in 5.3. Per-tenant cadence configuration interacts with 5.7's multi-tenant dispatch model; 5.5 carries the config-layer storage.

- **§15.7 Re-review engine implementation** — deferred to DROP_30+ per design notes Part XII.2. 5.3 defines the SPEC contract (cadence shape + trigger semantics); DROP_30+ implements the Go code for the re-review engine.

- **§15.8 DROP_5b retroactive cross-ref absorption** — the `[FUTURE §1.1.17]` / `[FUTURE §7]` bracket-marker anchors in 5.3's SPEC text are finalized by DROP_5b with mechanical orch-direct edits. The builder writes bracket-marker form; DROP_5b replaces markers with landed §-anchors.

- **§15.9 Go-const skip-list binary implementation** — deferred to DROP_8+. 5.3 declares the SPEC pattern only.

- **§15.10 DepManifestParser + StdlibDetector port additions to §6.1 adapter contract** — deferred to DROP_5b retroactive. 5.3 names the ports; DROP_5b adds them to the §6.1 table.

- **§15.11 Per-language DepManifestParser implementations** — deferred to per-language adapter drops (DROP_16+ Go, DROP_17+ TS+JS, etc.).

- **§15.12 Configurable skip-list** — post-MVP refinement (REFINEMENTS.md). Consumer `config.toml` override of binary-default skip-list. Not in MVP scope.

- **§15.13 Visibility classifier (post-MVP)** — dropped from MVP per dev simplification 2026-05-12; post-MVP add-on if needed. REFINEMENTS.md tracking.

---

## §16. Open questions for dev discussion

### §16.1 Q1 — RESOLVED — `review_cadence` mode `on-write` is BACKGROUND

**RESOLVED (LOCK Q1):** `on-write` triggers BACKGROUND non-blocking re-review dispatch. The merge-cascade marks candidates; a background job picks them up. Consumers who query search results immediately after a merge may see stale enrichment until the background job completes — this is expected behavior and is noted in SPEC §4.X prose. Cross-ref §14.14.

### §16.2 Q2 — RESOLVED — `enrichment_metadata` as JSON-on-node + DGraph `@index`

**RESOLVED (LOCK F1 + LOCK C4):** `enrichment_metadata` is a JSON field on the node (renamed from `algo_metadata` to avoid collision with design notes Part IX.4 edge-level `algo_metadata`). `enrichment_metadata.review_due` MUST have a DGraph `@index` declaration for hot query path efficiency. Builder uses Context7 for current DGraph v25+ `@index` + JSON sub-field syntax. Cross-ref §14.3.

### §16.3 Q3 — RESOLVED — Tier-2 skip is unconditional; `doc_files=summary_all` does NOT override

**RESOLVED (LOCK Q3):** §1.2.4.4 tier-2-always-skip-summary is unconditional and takes precedence over all `doc_files` values. `doc_files=summary_all` applies ONLY to tier-1 doc-side nodes. Cross-ref §14.7.

### §16.4 Q4 — Build-time only — `review_cadence` top-level §4.X placement

The new cadence shape lands as a new top-level §4.X section (not §4.3.5 sub-clause) because §3.1.3 keypath cross-refs read cleaner against a top-level section, and because 5.6 owns §4.3 deep detail — inserting a §4.3.5 would require 5.6 to absorb 5.3's pre-existing sub-clause. Builder confirms this placement at build time by running `grep -nE '^### §4\.[0-9]+' SPEC.md`; no additional dev call needed. If a new §4.X-level section was inserted by another sub-drop between SKETCH authoring and 5.3 build time, the builder stops and returns to the orchestrator before claiming a slot.

### §16.5 Q5 — Build-time only — exact §4.X slot number

Builder determines the exact §4.X slot at build time: `grep -nE '^### §4\.[0-9]+' SPEC.md` and claim the next available slot. As of SKETCH authoring (2026-05-12), §4 ends at §4.13 per current SPEC; 5.2 build adds no new §4.N sections; §4.14 is expected to be available. If §4.14 is taken (unlikely given OWNERSHIP_CONTRACT §2 slot table has no §4.X reservations), the builder stops and returns to the orchestrator. No dev call needed unless slot collision is found.

### §16.6 Q6 — Multilingual single-doc handling — RESOLVED 2026-05-12: per-language sub-nodes

When a single document contains sections in multiple human languages (e.g. a README with English + Spanish + Chinese sections), structural ingestion emits separate tier-1 nodes per language section. Each node has a SINGLE `language` value (`en` / `es` / `zh`). Cross-language coherence via 5.6 canonical-ID at the concept-edge layer.

**Rationale**: query simplicity in DQL (equality filter vs array-membership); aligns with existing structural-tier split pattern; per-language concept-extraction natural fit; cleaner concept-edge source-language semantics; simpler search ranking; mixed-content edge case degrades gracefully.

**MVP implementation phasing**: schema locked now (per-language sub-nodes). Detection sophistication phases — MVP uses directory-structure heuristic (`docs/en/`, `docs/es/`); post-MVP cheap-LLM language-detect per section for in-doc mixed-language case. Schema forward-compatible; detection grows without schema change.

Lands in DROP_5b retroactive (language field at node-level absorption into 5.1 §6.5 + SPEC §4.2 node shape).

---

## Hylla Feedback

N/A — planning touched non-Go files only (SKETCH.md, design-notes markdown, SPEC.md, OWNERSHIP_CONTRACT.md, container + sub-drop PLAN.md). Hylla is Go-only today.
