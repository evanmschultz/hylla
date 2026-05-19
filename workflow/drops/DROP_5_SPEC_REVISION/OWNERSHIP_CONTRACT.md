# DROP_5 — Cross-sub-drop ownership contract

**Authored:** 2026-05-12 (after DROP_5.2 SKETCH-QA round 1 surfaced C8 — file_write_mode cross-sub-drop fence missing).
**Owner:** orchestrator. **Read by:** every DROP_5 sub-drop SKETCH author, planner, builder.
**Purpose:** when DROP_5.2–5.6 SKETCH+plan phases run in parallel (2-at-a-time per dev direction 2026-05-12), the cross-cutting concepts need explicit canonical-owner-and-cross-ref assignment to prevent dual-definition drift.

Every SKETCH author + planner subagent prompt for 5.2–5.6 carries the directive *"Read this contract before authoring. Any SPEC-affecting decision involving a cross-cutting concept must respect the ownership column. If you believe the contract is wrong, return to orchestrator BEFORE authoring — do NOT silently override."*

The contract is a **forward-looking living document**: rows can be added, refined, or split. Resolution-history lines (per memory `feedback_plan_docs_living_only`) do NOT belong here.

---

## §1. Cross-cutting concept ownership table

| Concept (SPEC section anchor) | Canonical owner sub-drop | Cross-referenced from |
|---|---|---|
| Kind taxonomy + 3-tier catalog (§6.2) | **5.1** (LANDED) | 5.2, 5.3, 5.4, 5.5, 5.6 |
| 12 MVP + 8 post-MVP languages (§6.5) | **5.1** (LANDED) | 5.2 (`language_allow/deny`), all |
| LSP shipping 3-tier (§6.8) | **5.1** (LANDED) | 5.4 (linter/formatter Tier A/B/C mirrors pattern) |
| hierarchical-ID generation (§6.9) | **5.1** (LANDED) | 5.3 (concept-extraction may reference) |
| token-count-aware splitting (§6.10) | **5.1** (LANDED) | None direct |
| Summary-policy rules §1.2.4.1-3 (`token_floor`, `in_code_prose`, `per_kind`) | **5.1** (LANDED) | 5.2 (keypath cross-ref in §3.1.3) |
| Summary-policy rule §1.2.4.4 (`doc_files`) | **5.3** (TBD) | 5.2 (keypath registered with pending-rule note) |
| Tuple sub-axis registry (§3.1.3 N-axis open registry) | **5.2** | 5.3 (`review_cadence` shape), 5.4 (`file_write_mode` semantics), 5.5 (`[tuples.<id>]` storage), 5.6 (algo_provenance format) |
| `§1.1.7` amendment — tools/list kind-filter sub-clause | **5.2** | None |
| New §1.1.X (slot TBD) — search-result + graph-nav consumer-gate invariant | **5.2** | None |
| `scope_binding.artifact_allow` (list) + `version_pin` (map) + `version_range` (map) | **5.2** | 5.6 (concept canonical-ID cross-artifact resolution) |
| `kinds_allow ∩ kinds_deny ≠ ∅ → config-error` (fail-loud) | **5.2** | All (standing principle per memory `feedback_fail_loud_always`) |
| Concept extraction LLM-driven (§4.11 reframe) | **5.3** | 5.6 (concept-node shape interop) |
| Bottom-up topological cascade ORDER (§6.3) | **5.3** | None direct |
| Concurrent-by-construction invariant (§1.1.17 NEW) | **5.7** (dev-confirmed 2026-05-12) | All (mandatory cross-ref where operation paths described — see §6 cross-ref discipline addendum) |
| Execution Model — ready-queue scheduler + goroutine pools + back-pressure + concurrency limits (§7 NEW) | **5.7** | 5.3 (cascade ORDER stays in 5.3; execution MODEL stays in 5.7), all downstream drops |
| Decision-maker LLM pattern for non-code corpora (§7 sub-section NEW) | **5.7** | 5.3 (concept extraction for docs), 5.4 (linter responsibility model for doc lanes) |
| Concurrent multi-graph + multi-artifact dispatch model (§7.4 sub-section NEW) | **5.7** | 5.5 (config cascade multi-graph separation; graph identity via predicate-field discriminator), 5.6 (algo registry per-artifact scoping) |
| DB concurrency contract — StoragePort impls MUST support concurrent read + write (§1.1.17 falsification clause) | **5.7** | DROP_7+ StoragePort, DROP_11 DGraph adapter, all post-DROP_5 drops touching DB |
| Tuple sub-axis additions: `capability_tier.concurrency_max` (per-spawn worker pool cap) | **5.7** | 5.5 (config layer storage for this knob), 5.6 (algo dispatch consults per-spawn limits) |
| Falsifiable throughput targets: first-ingest 100k-LOC ≤ 10min on 16-core hardware; incremental 100-file PR ≤ 3min; parallel ≥ 50× serial baseline (§1.1.17 falsification) | **5.7** | None direct; this is the FALSIFICATION SURFACE for §1.1.17 |
| `enrichment_*` as 5 sibling top-level scalar predicates (§4.1.1 NEW; REPLACES R2's JSON-wrapper proposal) — `enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)`, `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int`. **3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed** — date arithmetic + counter comparisons happen client-side. NO JSON wrapper (DGraph v25 doesn't support `@index` on JSON sub-fields; current Hylla doesn't do it). Per Stream A + Stream C + dev decision 2026-05-13. The edge-level `algo_metadata` (design notes Part IX.4) is DISTINCT — different graph element, different schema. | **5.3** | 5.6 (`enrichment_algo_provenance` is STRING POINTER to algo registry entry — 5.3 defines pointer field; 5.6 defines what it points to) |
| Code-project docs as named scopes (§6.6 doc-format extension) | **5.3** | 5.4 (linter/formatter responsibility for docs) |
| Re-review cadence (§4.X new) | **5.3** | 5.2 (keypath registered with shape-deferred note in §3.1.3 `review_cadence`) |
| GDD primitives expansion + `file_write_mode` semantics (§1.1.3) | **5.4** | 5.2 (`file_write_mode` sub-axis name in tuple cross-refs §1.1.3 for semantics; 5.2 does NOT inline mode definitions) |
| Hylla never runs tests (§1.1.14) | **5.4** | None |
| Linter + formatter responsibility model (§6.X new) | **5.4** | None |
| Config cascade L0-L6 (§3.1.X new) + TOML-canonical + DGraph-mirror | **5.5** | 5.2 (`[tuples.<id>]` storage location ref), all (cascade is canonical layer-knob home) |
| MCP config surface (`hylla.config.show`, `hylla.config.reload`, `shadow.config.isolate` — §5.X new) | **5.5** | None |
| Config canonical TOML + git-trackable invariant (§1.1.15) | **5.5** | None |
| Algorithm registry deep detail (§4.3 — `internal/algoregistry/` shape + provenance lookup + version semantics + replay) | **5.6** | 5.2 (`algo_provenance_allowlist/denylist` format defined here, NOT in 5.2), 5.3 (`enrichment_algo_provenance` node-level scalar predicate per LOCK §14.3 references registry entries — distinct from edge-level `algo_metadata` per design notes Part IX.4) |
| Concept canonical-ID hybrid (§4.10 — slug + alias table + optional external grounding) + concept-node shape (§4.2 — `slug`, `aliases`, `external_refs`) | **5.6** | 5.3 (concept-extraction populates identity-lane fields from 5.6 contract) |
| Shadow-graph predicate-prefix-per-shadow (§3.X or §1.1.16) | **5.6** | 5.5 (MCP `shadow.config.isolate` tool defined in 5.5 references 5.6's shadow-graph implementation) |
| Asymmetric kind-filter semantics — allow is HIERARCHICAL (per Rule 3); deny is LITERAL (does NOT propagate down is-a) — dev-confirmed 2026-05-12 reversal of prior §14.5 LOCK | **5.2** (R2 absorbs reversal into SPEC §3.1.3 Rule 3 + §14.5) | All (standing semantic from R2 forward) |
| Language field at node level — programming language (`go`, `python`, etc.) for code-corpus nodes + human language (`en`, `es`, `zh`, etc.) for doc-corpus nodes | **DROP_5b retroactive** (5.1 LANDED implicitly via parser-output; explicit node-level field added in DROP_5b SPEC §4.2 + §6.5 amendment) *(§4.2 obligation LANDED VIA 5.3 at SPEC.md:513 in §4.2.1; §6.5 catalog amendment STILL OWED — absorbs in 5b.3)* | All language-sensitive query paths |
| Multilingual single-doc handling — per-language sub-nodes (RESOLVED 2026-05-12: structural ingestion emits separate tier-1 nodes per language section; each node has single `language` value; cross-language coherence via 5.6 canonical-ID) | **DROP_5b retroactive** (schema locked; language field on node shape) + future doc-adapter drops (detection sophistication phases — directory heuristic MVP → cheap-LLM post-MVP) *(LANDED VIA §4.2.1 SPEC.md:513 — schema-lock obligation satisfied; behavioral per-language-sub-node semantics belong to future doc-adapter drops per this row's own text; 5b scope closed for this row)* | Future doc-adapter drops |
| Ingest-all-minus-binary-skip-list pattern (MVP simplification 2026-05-12) — Hylla ingests every file by default minus a hardcoded Go-const skip-list of no-reading-value files; nothing configurable in MVP | **5.3** (SPEC text declaring the pattern) | **DROP_8+** (Go const implementation in binary) |
| Skip-list contents — lockfiles (go.sum, *.lock), caches (`__pycache__/`, etc.), build outputs (`target/`, `build/`, `dist/`, `bin/`), binaries (`*.exe`, `*.so`, `*.pyc`), vendored deps (`node_modules/`, `vendor/`), OS junk (`.DS_Store`), `.git/` internals, archive files | **5.3** SPEC text + **DROP_8+** binary const | None; binary-shipped + not configurable in MVP |
| Manifest set ingested (NOT in skip-list) — go.mod / go.work / requirements.txt / pyproject.toml / Pipfile / setup.py / package.json / Cargo.toml / pom.xml / build.gradle / Package.swift / Gemfile / *.csproj / etc.; effectively read-only (devs use tool calls; Hylla never edits manifest text even in Mode 3) | **5.3** SPEC text + **per-language adapter drops** (each ships its own DepManifestParser) | GDD validation use cases (drift detection, used-but-not-declared, declared-but-unused) |
| Read-time filtering via existing tuple sub-axes — `path_prefix`, `kinds_allow/deny`, `language_allow/deny`, `artifact_allow`, `version_pin`, etc. (all authored in 5.2) | **5.2** (LANDED) | NO new visibility-specific tuple sub-axis in MVP |
| DepManifestParser port (per-language) — parses dep manifests; emits Module nodes + declared-version `depends_on` edges | LANDED VIA 5b.1 2026-05-16 — §6.1 adapter contract addition (grouped with StdlibDetector, IDBuilder, TailSymbolFor in droplet 5b.1) | Per-language adapter drops register implementations in 5.6 algo registry |
| StdlibDetector port (per-language) — classifies an import path as stdlib vs third-party | LANDED VIA 5b.1 2026-05-16 — §6.1 adapter contract addition (grouped with DepManifestParser, IDBuilder, TailSymbolFor in droplet 5b.1) | Per-language adapter drops register implementations |
| Dep model — refined-hybrid (c') with 3 polyglot corrections — denormalized scalar lists (`@index(exact)`) for filter-by-membership + typed `[uid] @reverse` edges (code/doc/concept domains; `code.depends_on_package` COLLAPSED to facet `dep_target_kind`) + `@facets` on edges for queryable per-edge attributes + NO stringified-JSON relation maps (dual-write anti-pattern per Stream C §3). Current Hylla DOES use `@facets` at storage layer (Stream A finding — `storage.go:515-526, 546-561, 829, 951` — corrects prior misreading that current Hylla had zero facets). `@facets(eq(...))` FILTER syntax UNKNOWN (Stream A §6.1); builder verifies at SPEC-author time. | **5.3** SPEC §6.7 | All operation paths describing dep traversal |
| dep_kind trichotomy 3-way universal — `deps_internal` / `deps_stdlib` / `deps_external` (REPLACES current Hylla's 4-way Go-influenced `deps_project / deps_package / deps_third_party / deps_stdlib`). Polyglot across code AND doc corpora. Language does NOT determine dep_kind; PROJECT MEMBERSHIP does. | **5.3** SPEC §6.7 | All edge filtering by dep_kind |
| Test-dep direction (DAG asymmetry) — tests carry outbound `depends_on` edges to code-under-test + external test deps; code does NOT have inbound test edges; `is_test_only: true` facet marks the edge; LSP+tree-sitter detect direction natively | **5.3** SPEC §6.7 | Post-MVP dead-code-detection algos (graph-nav-cycle-only-to-tests heuristic) |
| Cross-language deps (MVP schema day-one; detection phased) — `is_cross_language: true` facet + `target_language` attribute; MVP detection covers FFI declarations, subprocess literals, WASM imports, build-tool invocations; lower-confidence cases post-MVP | **5.3** SPEC §6.7 | Per-language adapter detection passes |
| Cross-graph + cross-artifact + external-non-ingested target IDs — `target_id: string @index(hash) .` single predicate (matches current Hylla schema line 18); NO scheme registry; namespace-prefix conventions (`project:`, `concept:`, `paper:`, `doc:`) + external-source identifiers (arxiv:, doi:, https://, pypi:, npm:, nature.com/, nytimes.com/, etc.) as INFORMATIONAL examples — Hylla doesn't gate sources, tracks them. Unknown "scheme" does NOT fail. Fail-loud only on structural malformation (empty / control chars / same target_id resolving to different UIDs). Per dev decision 2026-05-13 (correcting prior closed-scheme proposal). | **5.3** SPEC §6.7 | 5.6 (shadow-prefix predicates), all cross-corpus query paths |
| doc.* / concept.* / paper.* type families (§4.2.X NEW) — type-family STUBS only in 5.3 (declarations of `doc.Doc`, `doc.Section`, `doc.Paragraph`, `doc.CodeBlock`, `doc.List`, `doc.Table`, `doc.Blockquote`, `doc.Image`, `doc.Link`, `doc.Figure`, `doc.FigureCaption`, `doc.Equation`, `doc.Citation`, `doc.ReferenceEntry`, `doc.Abstract`, `doc.Footnote`, `doc.DefinitionList`, `doc.Frontmatter`, `concept.Concept`, `paper.Paper`, `paper.Reference` etc.). Per-type concrete predicate enumeration DEFERRED to per-format adapter drops. | **5.3** (SPEC §4.2.X type-family stubs) | **DROP_16+** per-format adapter drops (concrete predicates per type) |
| `node_language: string @index(hash) .` — universal predicate. Programming language (`go`, `python`, etc.) for code-corpus nodes; human language (`en`, `es`, `zh`, etc.) for doc-corpus nodes; empty for lang-agnostic. NO language-prefix in IDs per dev decision 2026-05-13 (correcting prior `<lang>:` prefix consideration). | **5.3** SPEC §4.2 + §4.2.X | All language-sensitive query paths |
| `parent_id: string @index(hash)` retention — CONTAINMENT pointer (child→container), NOT inbound-deps direction. Per Stream E + dev clarification 2026-05-13: KEEP on code.Package + code.Block + doc.Section + doc.Paragraph + concept.Concept. Absent on root types (code.Project, doc.Doc). Different from `code.contains @reverse` access pattern (scalar hash vs UID-edge walk); complementary, not redundant. | **Carry-forward from current Hylla** (schema:19) | All container-aware query paths |
| `tail_symbol: string @index(term)` retention + per-language derivation — IS derivable from id (`core.TailSymbolForID` pure function) BUT exists as separate field for `@index(term)` fast token-search hot path (Hylla MCP `id_search_mode: "tail_symbol"`). KEEP field; move derivation to per-language adapter contract (each language adapter defines its own `TailSymbolFor(id)`). Per Stream E + dev clarification 2026-05-13. | **Carry-forward from current Hylla** (schema:17) + LANDED VIA 5b.1 2026-05-16 — per-language derivation §6.1 adapter contract addition (grouped with DepManifestParser, StdlibDetector, IDBuilder in droplet 5b.1) | All tail-search query paths |
| ta-as-library path (versioned + `go mod` consume) — REPLACES prior MCP-composition proposal. ta gets `internal/` → `pkg/` restructure (Stream D §8 plan; 14 packages). hylla-next per-format adapters consume `ta/pkg/record`, `ta/pkg/backend/md`, etc. directly. Per dev decision 2026-05-13. `POLYGLOT_REQUIREMENTS_FOR_TA.md` at polyglot-foundation root (dev moves to ta/main/ manually). | **ta-side roadmap** (ta-owner decides timing; M1-M9 milestones in `POLYGLOT_REQUIREMENTS_FOR_TA.md` §11) | **DROP_16+** per-format adapter drops consume ta pkg/ packages |
| Doc-side parsing 3-layer architecture (Layer 1 ta-shapes + Layer 2 LLM-shape-classification + Layer 3 line-count fallback) — design notes Part XX. Layer 1: ta extended-shape parsing (deterministic; preferred). Layer 2: ta exposes shape-enum-as-map to consumer-supplied LLM; deterministic within model version. Layer 3: line-count chunking with `<file>:L<a>-L<b>` IDs; deterministic per-file-version, not stable across rewrites. | **5.3** design notes Part XX + SKETCH R3 §14.23; ta-side implementation in **DROP_16+** | All doc-side ingest paths |
| **LANDED VIA DROP_5c 2026-05-16** — Hexagonal violation fix (DROP_6+ precondition). Row originally cited `next/internal/ports/parser.go:5-13`, `next/internal/ports/lsp.go:5-19`, `next/internal/ingest/structural/service.go:7-9`, `next/internal/adapters/parser/treesitter/parser.go:33-38` as violation sites — but those paths were ABSENT in `next/` pre-drop (citations were pre-emptive). DROP_5c CREATED clean language-neutral ports at `next/internal/ports/{types,parser,lsp,parser_fake,lsp_fake,ports_test}.go` from scratch; violations remain only in old-tree reference tree (read-only per CLAUDE.md). The `go/ast`/`go/token`/`go/types` coupling is pre-fixed by design (rebuild structural service uses tree-sitter per §6.1; DROP_9+). Tree-sitter Go-grammar hardcoding moves to DROP_16 Go language adapter from scratch. Polyglot foundation now structurally correct at port boundary. Per Stream C §3 + DROP_5c CE-1 closeout. | **DROP_5c LANDED** (4 droplets: 5c.1 types, 5c.1.5 magefile fix, 5c.2 interfaces, 5c.3 fakes+tests at 100% coverage) | **DROP_6+** precondition met |
| `code.Block` decomposition into language-neutral core + per-language extension types — current `code.Block` baked with Go-specific `visibility`, `build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id`. Decomp: `code.Block` core (universal) + `code.GoBlock` / `code.PythonBlock` / `code.TSBlock` etc. (per-language extensions). Per Stream C §3 + §6.9. | LANDED VIA 5b.2 2026-05-16 — §4.2 code.Block decomposition prose added (grouped with enrichment_status predicate in droplet 5b.2) | All language-sensitive code-block query paths |
| Per-language `IDBuilder` port — current Hylla's `BuildID` algorithm at `internal/lang/go/ids.go:14-21` IS deterministic but takes Go-specific `Definition`, uses `path.Join` (Python uses `.`; Rust uses `::`). Per-language `IDBuilder` defines `BuildID(...)` per language. Per Stream E §6.1. | LANDED VIA 5b.1 2026-05-16 — §6.1 adapter contract addition (grouped with DepManifestParser, StdlibDetector, TailSymbolFor in droplet 5b.1) | Per-language adapter drops register implementations |
| §6.2 tier-1 doc-catalog ↔ §4.2.1 `doc.*` type-family namespace reconciliation — §6.2 `Structural` row was unprefixed `Document, Section, Heading, Paragraph` (5.1-owned); §4.2.1 5.3-NEW declares `doc.Doc, doc.Section, doc.Paragraph` etc. prefixed namespace; §1.2.4.5 uses `kind=doc.Section`. **LANDED VIA 5b.3 R1+R2 (2026-05-16):** §6.2 Structural row now reads `doc.Doc, doc.Section, doc.Paragraph` (3 prefixed entries; `Heading` absorbed into `doc.Section` per §4.2.1's "heading-anchored container" model — no separate `doc.Heading` type). Prior prescription `doc.Document, doc.Section, doc.Heading, doc.Paragraph` was R1-naive and corrected by R2 absorption per `[[always-lean-clean-consistent]]`. `Academic` + `Code-doc cross` rows kinds NOT in 5.3's namespace yet — deferred to per-format-adapter drops (DROP_16+). Per build-QA R2 CE 2.2-R2 (2026-05-14). | **DROP_5b retroactive** into 5.1 §6.2 (LANDED 5b.3 R1+R2 2026-05-16) | None direct |
| §6.3 dep-set ORDER + stub-node enrichment-state semantics — §6.3 invariant requires all dep-set members be `enriched` before X enriches, but external/stdlib dep-set members may be stub nodes never ingested. Spec doesn't say stubs auto-treat as enriched (deadlock risk). Per build-QA R2 SUSPECTED finding (2026-05-14). | **5.7** (execution model owns dep-set semantics + stub-node enrichment behavior) | 5.3 §6.3 (anchor-only; full clauses 5.7-owned) |
| `enrichment_status` DGraph predicate — per-node predicate storing enrichment state (`enriched`, `enrichment_ineligible`). 5.7 authors the LOGICAL STATE in §7.1 (scheduler semantics); the per-node DGraph predicate home in §4.1.1 is NOT authored by 5.7. A `[FUTURE §4.1.1-status]` bracket-marker in §7.1 marks the dependency. | LANDED VIA 5b.2 2026-05-16 — §4.1.1 predicate registered as 6th sibling predicate (grouped with code.Block decomposition in droplet 5b.2) | 5.7 §7.1 (references state; depends on DROP_5b schema-slot) |
| `output_mode` field in algo-entry records — declares structured-output mechanism (`object` / `tool` / `auto`) for each algorithm. The DISPATCHER behavior that reads `output_mode` and switches modes (including fail-loud startup validation) is 5.7-owned (§7.6). The algo-entry field shape is 5.6 territory (§4.3 algo-entry shape extension). | **5.7** (SPEC §7.6 dispatcher behavior) + **5.6** (algorithm registry deep detail — algo-entry `output_mode` field shape) | 5.7 §7.6 cross-refs 5.6; 5.6 cross-refs 5.7 §7.6 for dispatch semantics |
| `models.<algo_id>` cascade keypath family — each algorithm `<algo_id>` MAY have a `models.<algo_id>` key in the config cascade resolving to the model identifier string. `model_keypath: string` algo-entry field references the cascade location. Resolution follows L_0-L_6; fail-loud if unset at all layers. 5.7 owns the resolution + fail-loud semantics (§7.7). | **5.5** (cascade keypath family declaration + storage) + **5.6** (algorithm registry deep detail — `model_keypath` algo-entry field shape) + **5.7** (§7.7 resolution semantics + fail-loud rule) | 5.7 §7.7 + §7.3 (DM-LLM uses `models.dm_llm`); 5.5 + 5.6 cross-ref 5.7 §7.7 |
| `hylla-applied-with-tests` value in §3.1.3 `file_write_mode` enum — 5.4 names both `hylla-applied` and `hylla-applied-with-tests` in §1.1.3 prose as post-MVP future modes; 5.2's §3.1.3 enum currently has only `hylla-applied`. §3.1.3 is 5.2-owned text — 5.4 cannot reach in per ownership boundary. Per dev decision 2026-05-14. | LANDED VIA 5b.4 R1+R2+R3 2026-05-16 — §3.1.3 enum extended + "two variants" terminology applied consistently across §1.1.3 + §3.1.3 (grouped with stale-note cleanup in droplet 5b.4) | 5.4 §1.1.3 prose names both modes |
| §3.1.3 `file_write_mode` row stale-note cleanup — 5.2's §3.1.3 row currently notes "mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop." Post-5.4 close, §1.1.3 HAS the semantics; "forthcoming" wording is stale. Mechanical cleanup. Per dev decision 2026-05-14. | LANDED VIA 5b.4 R1+R2+R3 2026-05-16 — "forthcoming" wording replaced; consistent "two variants" terminology absorbed across rounds (grouped with hylla-applied-with-tests enum addition in droplet 5b.4) | None direct (note becomes stale once 5.4 lands) |
| §1.1.16 missing direct §1.1.17 / §7 cross-ref anchors — §1.1.16 (search-result + graph-nav consumer-gate invariant; 5.2-owned, landed pre-5.4) describes operation paths (MCP read responses, graph_nav traversal, graph_edit writes) without direct `§1.1.17` / `§7` anchors. OWNERSHIP_CONTRACT §6 mandate scopes "FROM 5.4 ONWARD" — pre-5.4 surface explicitly grandfathered. Per DROP_5.4 build-QA R2 falsification A6 advisory. Matches DROP_5.3 §6.2/§4.2.1 reconciliation precedent (also pre-existing 5.X-owned text deferred to 5b retroactive). | LANDED VIA 5b.5 R1+R2 2026-05-16 — §1.1.7, §1.1.16, §3.1.3 Rules 4-6, trust sub-axis all anchored; R2 absorbed trust-filtering anchor CE (droplet 5b.5) | None direct (mandate grandfathered pre-5.4 text) |

---

## §2. §1.1.X invariant slot reservation table

Extends container `PLAN.md` slot reservations. Build-time slot recheck per C4 rule applies always.

| Slot | Concept | Owner sub-drop | Status |
|---|---|---|---|
| §1.1.7 | Token efficiency by construction (EXISTING; 5.2 amends with tools/list kind-filter sub-clause) | 5.2 (amend) | Pre-existing; sub-clause added by 5.2 |
| §1.1.11 | LSP-required-from-day-one | 5.1 | LANDED |
| §1.1.12 | Distribution-bundles-LSPs / Go-binary-single-static | 5.1 | LANDED |
| §1.1.13 | No SQLite anywhere in Hylla | 5.1 | LANDED |
| §1.1.14 | Hylla never runs tests | 5.4 | Reserved |
| §1.1.15 | Config canonical TOML + git-trackable | 5.5 | Reserved |
| §1.1.16 | Search-result + graph-nav consumer-gate (5.2 NEW per dev-call 1.1 option-c split) | 5.2 | Pinned at 5.2 build time; 5.2 build phase active |
| §1.1.17 | Concurrent-by-construction invariant — 5.3 lands SLOT + single-paragraph invariant statement stub (per §14.10 REFINED LOCK 2026-05-12); 5.7 owns full falsification clauses + ready-queue scheduler + goroutine pool + back-pressure semantics + execution-model integration | 5.3 (stub) + 5.7 (full clauses) | 5.3 stub status: pending build (PLAN R2 A30); 5.7 expansion: reserved at 5.7 build time |
| §1.1.18+ | Reserved for 5.6 (concept canonical-ID + shadow impl + algo registry) | 5.6 | Reserved; pinned at 5.6 SKETCH time — §1.1.18 landed in SPEC (concept canonical-ID slug stability); §1.1.19 claimed by 5b.6 below |
| §1.1.19 | Logger backed by stdlib log/slog (rebuild) | 5b.6 | Pinned at 5b.6 plan time per dev decision 2026-05-15 |

**Slot ordering note:** slots are claimed in build-phase order, NOT plan-phase order. Sequence is 5.2 (build active) → 5.3 → 5.7 → 5.4 → 5.5 → 5.6 per dev-confirmed 2026-05-12 sequencing. If a parallel SKETCH-phase concurrent slot-claim conflict surfaces (unlikely given single-orchestrator), the contract is the tie-breaker.

---

## §3. Open coordination questions (route to orchestrator + dev)

These are pending dev decisions surfaced during DROP_5 plan-phase work. The contract carries them forward so subsequent SKETCH authors don't independently re-decide.

- (none currently open — multilingual single-doc handling resolved 2026-05-12 to per-language sub-nodes; visibility 3-vs-2 + ingest-mode arg taxonomy resolved by dev simplification simultaneously. All prior open questions closed.)

(Resolution history: prior open questions about visibility tuple sub-axis 3-vs-2 + ingest-mode CLI arg taxonomy RESOLVED 2026-05-12 by dev simplification — both classifier-pipeline + ingest-mode-arg dropped from MVP scope; ingest is "all-minus-binary-skip-list, NOTHING configurable in MVP." Multilingual single-doc handling RESOLVED 2026-05-12 to per-language sub-nodes — see SKETCH §16.6 + OWNERSHIP_CONTRACT §1 "Multilingual single-doc handling" row updated.)

---

## §4. Update protocol

- Any SKETCH author or planner subagent that needs to update this contract MUST return to orchestrator first. Orchestrator updates the contract + commits + re-disseminates.
- Mechanical row additions (e.g. landing a new sub-drop scope row) can happen orch-direct.
- Substantive ownership reassignment (e.g. moving `file_write_mode` semantics from 5.4 to 5.2) requires dev call.
- Slot reservation conflicts → orch resolves via build-phase ordering; if not resolvable mechanically, dev call.

## §5. Forward-pointer to future drops

- DROP_5b (SPEC-revision absorbing Wails + Logger + SPEC §10 mismatch + **retroactive concurrency cross-refs into 5.1 / 5.2 / 5.3 prior SPEC text** + **language field at node level absorption** + **DepManifestParser + StdlibDetector port additions** + **7 5.2-build-QA absorption candidates**) — adds §1.1.17 cross-refs to 5.1's §6.1 per-language-adapter contract (goroutine-safe + DepManifestParser + StdlibDetector ports), 5.1's §6.5 12-MVP-language set (per-language parser concurrency + explicit `language` node-level field), 5.2's §3.1.3 tuple table (cross-ref to 5.7's concurrency sub-axes; NO visibility sub-axes — simplified away), 5.3's §6.3 cascade ORDER (cross-ref to 5.7's §7 execution model). Specific 5.2-build-QA absorption candidates needing §1.1.17 / §7 anchors: §1.1.7 amendment body (structural pipeline), §1.1.16 search-result contract, §1.1.16 graph-nav tunneling contract, §3.1.3 Rule 4 server-side filtering, §3.1.3 Rule 5 graph-nav tunneling, §3.1.3 Rule 6 tools/list forward-contract, §3.1.3 trust sub-axis behavioral rules. Plus add `language` as a structural node-level field in SPEC §4.2 (node shape) + cross-ref from §6.5 (language set). Plus extend 5.1 §6.1 adapter contract with DepManifestParser + StdlibDetector ports. All mechanical orch-direct edits per the cross-ref discipline addendum in §6 below.
- DROP_6+ (real Go code drops) — contract retires; the post-DROP_5 + DROP_5b SPEC has a single coherent surface with §1.1.17 invariant + §7 execution model + cross-refs everywhere needed; cross-drop ownership concerns shift to package boundaries (CLAUDE.md / WORKFLOW.md), not concept boundaries.

---

## §6. Cross-ref discipline addendum — mandatory anchors for concurrency-relevant SPEC text

**Authored 2026-05-12 after dev confirmation of hybrid 5.7 pattern.**

Every SPEC.md text authored after 5.7 lands (and retroactively absorbed into 5.1/5.2/5.3 by DROP_5b) that describes ANY of the following operation paths MUST include a `§-anchor` cross-reference to **§1.1.17 (Concurrent-by-construction invariant)** OR **§7 (Execution Model)**:

- Reads from DGraph or any storage backend.
- Writes to DGraph or any storage backend.
- LLM dispatch (concept extraction, summarization, embedding, decision-maker invocation).
- Structural parsing (tree-sitter invocation, AST walking, per-file or per-package parser invocation).
- LSP query (cross-file dep resolution, definition lookup, references).
- Cascade walking (bottom-up or top-down traversal of the dependency graph).
- Ingestion pipeline dispatch (any path from source-corpus to graph state).
- Doc / paper / non-code enrichment dispatch.
- Algorithm registry invocation.
- Shadow create / merge / delete operations.
- Multi-graph / multi-artifact concurrent dispatch (graph identity via predicate-field discriminator; concurrent ingestion and reads across graphs and artifacts per §7.4).

**Cross-refs do NOT duplicate the invariant text. They ANCHOR to it.** Example acceptable form: *"All graph_nav queries are concurrent-safe per §1.1.17 and dispatched per §7 execution model."* Example unacceptable form: re-stating the falsifiable throughput targets or re-defining the ready-queue scheduler in a different section.

**Plan-QA falsification on every sub-drop FROM 5.4 ONWARD (and every post-DROP_5 SPEC-amending drop)** MUST attack the "missing cross-ref to §1.1.17 / §7" case as a SUBSTANTIVE finding when any of the above operation paths appear without anchor. This is non-negotiable in the hybrid pattern.

**Sub-drops 5.1 / 5.2 / 5.3 are exempt at their own SKETCH/build time** (5.7 hasn't landed yet) — DROP_5b absorbs their cross-refs retroactively, mechanically, orch-direct.

**The 5.7 SKETCH author's prompt** carries the directive: "*Your job is to author the §1.1.17 invariant + §7 execution model + 1 concurrency tuple sub-axis addition (`capability_tier.concurrency_max`; `capability_tier.dispatch_priority` and `scope_binding.tenant_id` were removed — NO multi-tenant in Hylla, per dev decision 2026-05-14; the visibility sub-axes were DROPPED from MVP per dev simplification 2026-05-12 — see §1 row + design notes Part XVIII.6 + SKETCH §15.13), AND to extend this OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring. Future sub-drops anchor to your SPEC additions; you cannot retroactively change the invariant text without dev approval.*"

### §6.5 Tool-keyed namespace mandate — file-centric, not project-language-keyed (dev-confirmed 2026-05-14)

**Polyglot-from-start (§1.1.2) means file-centric / tool-keyed config, NOT project-language-keyed.** No real repo is monoglot — code repos mix Go + JS + Python + Shell + Markdown + TOML + JSON; doc dirs mix PDF + DOCX + MD + TXT + EPUB. A "project language" is the wrong abstraction for tool configuration. Hylla operates on FILES; each file has a kind (detected by extension + tree-sitter grammar); TOOLS (parsers, LSPs, linters, formatters, doc adapters) attach to file kinds via their own internal manifests.

**Canonical cascade keypath family for tool configuration:**

- **Process default:** `[tools.<category>.<tool-name>]` — e.g., `[tools.lint.golangci-lint]`, `[tools.format.gofumpt]`, `[tools.lsp.gopls]`, `[tools.parser.tree-sitter-go]`, `[tools.doc.md-adapter]`.
- **Per-graph override:** `[graphs.<key>.tools.<category>.<tool-name>]` — graph-specific tool tuning, including disabling a tool per-graph.
- **NEVER use a `<language>` axis as a tool-config grouping key.** `<language>` is a node-attribute query axis (§3.1.3 `language_allow/deny` filters search results by node language), NOT a tool-config grouping axis.

**Existing SPEC text that ALREADY uses tool-keyed framing (canonical examples; verbatim alignment with this mandate):**

- §6.11.1 Formatters: tool-named with file-types in parens (`gofumpt (Go)`, `prettier (JS / TS / CSS / HTML / Markdown)`, `ruff (Python)`, etc.). Tool axis primary; file-types are tool internal.
- §6.6 ingest scope: file-pattern based (`basename_literal`, `basename_suffix`, etc.) — file kind detected per file.
- §6.7 dep trichotomy: `deps_internal / deps_stdlib / deps_external` — explicitly polyglot; "Language does NOT determine dep_kind; PROJECT MEMBERSHIP does" per §1 OWNERSHIP_CONTRACT row.
- §6.8 LSP shipping 3-tier: tools-keyed (gopls, pyright, etc.).

**Plan-QA falsification on every sub-drop FROM 5.5 ONWARD (and every post-DROP_5 SPEC-amending drop)** MUST attack the "language-axis-as-tool-config-grouping" regression as a SUBSTANTIVE finding when any `<language>` axis appears in a cascade keypath for tool configuration. Falsification CE if SKETCH or SPEC proposes `[graphs.<key>.lint.<language>]` or similar `<language>`-keyed tool-config namespace.

**Acceptable language-axis usages (NOT regressions):**

- §3.1.3 `language_allow/deny` — query-time filter on node `node_language` attribute.
- §6.5 "12 MVP languages" — describes parser/LSP coverage scope.
- Tool-internal file-kind manifests — each tool internally knows which file kinds it handles (e.g., gofumpt's internal mapping `.go` files → format).

**DROP_5.5 SKETCH R2 is the first sub-drop where this mandate is enforced** (5.5 SKETCH R1 surfaced the proposed regression; R2 absorbs the mental-model shift). 5.5 R2's cascade keypath family for tool config uses `[tools.<category>.<tool-name>]` exclusively.

---

## §7. DQL discipline mandate (dev-confirmed 2026-05-12)

**All sub-drop SKETCH authors + builders + plan authors for DB-touching sub-drops (5.5 config cascade, 5.6 algo registry + shadow + canonical-ID, 5.7 DB concurrency contract, DROP_11 DGraph adapter, all post-DROP_5 drops touching DB)** MUST be prompted to **use Context7 for current DGraph v25+ DQL semantics**.

The rebuild SPEC commits Hylla to:

- **DGraph v25+ as the version target** (latest stable; not v24 or earlier).
- **Writing raw DQL queries directly** (no ORM layer).
- **Marshaling / unmarshaling JSON internally as needed** — JSON-on-node fields are first-class.
- **`@index` decorations on hot query paths** — e.g. `enrichment_review_due: bool @index(bool)` (5.3 — flat top-level scalar predicate per SKETCH R3 §4 + LOCK §14.3; REPLACES R2's `enrichment_metadata.review_due` JSON-wrapper sub-field), `enrichment_algo_provenance: string @index(hash)` (5.3), `algo_provenance` field in algo registry entries (5.6). NOTE: `visibility` (classifier) was DROPPED from MVP per dev simplification 2026-05-12 — see design notes Part XVIII.6 + SKETCH §15.13; do NOT carry forward as an `@index` example.
- **Remote-service connection pooling** — Hylla remote-service mode requires appropriately-sized connection pools for concurrent multi-graph multi-user access; pool size is configurable per §7.2 and §7.5.

This becomes a SPAWN-PROMPT discipline mandate: every Agent dispatch for the named sub-drops includes a clause directing the agent to invoke Context7 for current DGraph v25+ semantics before authoring.

---

## §8. Audit allow-list — single mechanism: binary defaults + config.toml overrides (dev-rule 2026-05-12)

**Final design and ONLY design** (per dev rule 2026-05-12: "no needless extra files / no plain-text config formats users don't already trust"):

- Audit allow-list **defaults compiled into the Hylla Go binary** (compile-time consts; single source of truth that ships with the binary release).
- Consumer **overrides + additions** live in `config.toml` (Hylla's existing user-config file; Hylla's standard format users already trust). Consumer extends the binary's defaults with their own project-specific allow-list entries.
- **NO standalone audit-allow file in any form** — no `.txt`, no `.toml`, no `.json`, no `.audit-allow.*`. NO Python helper. NO Bash extraction layer. NO temporary "transition" file.

**Current state (post-2026-05-12 cleanup)**:

- The legacy `.audit-allow.txt` was DELETED. The earlier orch-attempted `.audit-allow.toml` + Bash/Python helper was DELETED. Both wrong; neither aligned with dev rule.
- For sub-drops authored from 2026-05-12 forward (DROP_5.2 R2 onward, DROP_5.3, DROP_5.4-5.7, DROP_5b, DROP_6+), the v2 audit sentinel uses a TIGHTENED Hylla-specific pattern that doesn't need allow-listing for legitimate third-party version refs:
  - Replace broad `grep -E '[Vv]2|version 2|next-gen|successor|Mark II|revision 2'` with Hylla-targeted `grep -E '\bHylla v2\b|\bHylla 2\b|next-gen Hylla|Hylla successor|Hylla[ -]?[Vv]2'` (or equivalent).
  - Third-party refs (`GoReleaser v2`, `Dgraph v25`, `Bubble Tea v2`, `tree-sitter v0.20`, etc.) don't match the tightened pattern — no allow-list needed.
- The Hylla Go binary will ship audit-allow defaults as compile-time consts when the binary-defaults code lands (likely DROP_8+ once Config-cascade infrastructure is in place); `config.toml` overrides plumb through the same cascade.

**Closed drops (DROP_2 / DROP_3 / DROP_4) reference the old `.audit-allow.txt` in their committed audit-trail artifacts (BUILDER_QA, SKETCH_QA, PLAN_QA, etc.).** Those references are HISTORY — they record what existed at time-of-close. DO NOT rewrite closed-drop audit-trail docs.
