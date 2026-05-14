# DROP_5.3 — Concept extraction + cascade ORDER + ingest + dep-tracking refined-hybrid + doc-side type families

**State:** done
**Blocked by:** — (5.2 done 2026-05-12; plan-QA R5 converged 2026-05-14 with pattern broken on stale-concept axis; orch+dev accepted Path B advance-to-building)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments); `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/ta_inspiration_history.md` (archive for existing §6.7 ta-patterns prose)
**Packages (expected):** — (markdown only; no Go packages)
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.3 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-12
**Closed:** 2026-05-14
**R2 absorption:** clean rewrite 2026-05-13; supersedes R1 in full per dev directive. R1 in git history (commit 0d468a4).

---

## Scope

Amend `SPEC.md` to land:

- **§4.11 reframe** — LLM-driven concept extraction flow replacing "auto-create" framing.
- **§4.1.1 NEW** — `enrichment_*` as 5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — NOT a JSON wrapper.
- **§4.2.X NEW** — `doc.*` / `concept.*` / `paper.*` type families (stubs only; concrete predicates in DROP_16+).
- **§4.X NEW** — re-review cadence shape (consumer-configurable lane).
- **§1.2.4.5 NEW** — `summary_policy.doc_files` rule (the rule 5.2 registered as keypath-pending).
- **§1.1.17 NEW (stub)** — bottom-up cascade ORDER invariant; full clauses 5.7-owned.
- **§6.3 amend** — bottom-up topological cascade ORDER + SCC + multi-root + ancestor-only merge.
- **§6.6 amend** — ingest-all-minus-binary-skip-list with 5-predicate skip-list grammar (literal-only; no regex; no globs).
- **§6.7 REPLACE** — dep-tracking refined-hybrid (c'); existing ta-patterns prose archived to `RESEARCH/ta_inspiration_history.md`.

Source: SKETCH R3 §1 Goal. After 5.3, hylla-next has a polyglot-coherent SPEC for concept extraction + cascade order + ingest scope + dep tracking + doc-side type families. Per-format adapter implementations land in DROP_16+ via ta per `POLYGLOT_REQUIREMENTS_FOR_TA.md`.

---

## Cross-sub-drop boundaries

Per OWNERSHIP_CONTRACT.md §1 + SKETCH R3 §10. Items OUT OF SCOPE for 5.3:

- **Concept canonical-ID** (`slug`, `aliases`, `external_refs`) — 5.6 (§4.10). 5.3 SPEC text says "per §4.10" — NOT "per 5.6."
- **Algorithm registry entry shape** — 5.6 (§4.3). 5.3 defines `enrichment_algo_provenance` as a STRING POINTER to registry entries; 5.6 defines entries.
- **Concurrent execution model** — 5.7 (§1.1.17 full clauses + §7). 5.3 lands §1.1.17 SLOT + invariant paragraph stub only.
- **Decision-maker LLM for non-code** — 5.7 (§7.3).
- **Config storage** — 5.5.
- **Skip-list binary const code** — DROP_8+.
- **DepManifestParser + StdlibDetector port additions to §6.1** — DROP_5b retroactive.
- **Per-language adapter implementations** — per-language adapter drops (DROP_16+).
- **code.Block decomposition** — DROP_5b retroactive into 5.1 §4.2.
- **Per-language IDBuilder** — DROP_5b retroactive into 5.1 §6.1.
- **§6.2 tier-1 doc-catalog ↔ §4.2.1 namespace reconciliation** — DROP_5b retroactive into 5.1 §6.2 `Structural` row (substitute `doc.Document, doc.Section, doc.Heading, doc.Paragraph`). Per build-QA R2 CE 2.2-R2 (2026-05-14).
- **§6.3 dep-set ORDER + stub-node enrichment-state semantics** — 5.7 scope (execution model owns dep-set + stub-node behavior). Per build-QA R2 SUSPECTED finding (2026-05-14).
- **Per-type predicate enumeration for doc.*/concept.*/paper.*** — per-format adapter drops (DROP_16+).

---

## Planner

### Droplet 5.3.1 — SPEC.md amendments

- **State:** `done`
- **Paths:** `SPEC.md` (worktree root) + `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/ta_inspiration_history.md` (archive for current §6.7 ta-patterns prose; new file)
- **Packages:** — (markdown only; no Go)
- **Blocked by:** — (single droplet, no sibling)

#### Acceptance criteria

Each bullet is yes/no verifiable by build-QA via SPEC.md read and/or the grep sentinels cited. Sentinels run from the worktree root. Source citations use "SKETCH §X" format. Every sentinel number matches SKETCH R3 §13.X.

---

**GROUP 1 — §4.11 LLM-driven concept extraction**

- **A1 — §4.11 LLM-driven concept-extraction 6-step flow with canonical provenance string.** `grep -E 'algo_provenance=llm-concept-extraction' SPEC.md` returns ≥1 match inside §4.11 prose (sentinel §13.1). The amended §4.11 replaces any "auto-create" framing with an explicit 6-step LLM-driven production flow: (1) LLM processes tier-1 node summary + content + docstring; (2) LLM identifies concept references; (3) LLM emits candidate concept-edges with model-reported confidence scores; (4) Hylla persists edges with `algo_provenance=llm-concept-extraction@<model-id>@<prompt-version>` and `confidence=<model-score>`; (5) periodic re-review hooks on the consumer-configurable cadence (§4.X); (6) human-curated overrides land as separate edges with `algo_provenance=human-curated`, `confidence=1.0`. No "auto-create" vocabulary remains in §4.11. The §4.11 cross-language docs↔code framing names the concept's canonical slug per §4.10 as the join key — NOT a workflow-drop-ID reference. Sources: SKETCH §3, §3.1, §3.2.

- **A2 — §4.11 human-curated override semantics + forward-pointer discipline.** `grep -E 'human-curated' SPEC.md` returns ≥2 matches (sentinel §13.2): one in §4.11 for the override semantics (`algo_provenance=human-curated`, confidence=1.0 is ceiling; `trust.algo_provenance_allowlist` can enforce preference), one elsewhere in §4.11 or §4.1.1 cross-ref. §4.11 operation paths anchor to `[FUTURE §1.1.17]` and `[FUTURE §7]` using bracket-marker form only — per LOCK §14.15. No bare "forthcoming" in any 5.3 SPEC additions: `git diff HEAD SPEC.md | grep -cE '^\+.*forthcoming'` returns 0 (sentinel §13.49 partial — see also A28). Sources: SKETCH §3.2, §3.3, §3.4, §14.15.

---

**GROUP 2 — §4.1.1 enrichment_metadata as 5 flat top-level predicates**

- **A3 — NEW §4.1.1 sub-section created; all 5 sibling top-level enrichment predicates declared.** `grep -cE 'enrichment_algo_provenance|enrichment_algo_version|enrichment_review_due|enrichment_last_reviewed_at|enrichment_review_pass' SPEC.md` returns ≥5 (sentinel §13.4; each predicate named at least once). The §4.1.1 sub-section is placed immediately after the §4.1 field list. It declares 5 sibling top-level SCALAR predicates on every enriched graph node — NO JSON wrapper, NO `enrichment_metadata: string` JSON blob:

  ```
  enrichment_algo_provenance: string @index(hash) .
  enrichment_algo_version: string @index(hash) .
  enrichment_review_due: bool @index(bool) .
  enrichment_last_reviewed_at: datetime .
  enrichment_review_pass: int .
  ```

  This is NOT a JSON sub-field model. Per LOCK §14.3 + Stream A §5.1: DGraph v25 `@index` works on top-level scalar predicates only; sub-field indexing on a JSON blob is unsupported. The flat-predicate shape matches current Hylla's pattern (`task_status: string @index(hash)`, `summary_available: bool @index(bool)`). Sources: SKETCH §4, §4.1, §14.3; Stream A §5.1 (research confirmation of flat-predicate pattern).

- **A4 — enrichment_review_due carries @index(bool); enrichment_algo_provenance and enrichment_algo_version carry @index(hash).** `grep -E '@index\(bool\)' SPEC.md` returns ≥1 match in §4.1.1 (sentinel §13.5). `grep -E '@index\(hash\)' SPEC.md` returns ≥7 (sentinel §13.6 — existing ≥5 + 2 new from `enrichment_algo_provenance` + `enrichment_algo_version`). The §4.1.1 prose states `enrichment_review_due` is the hot re-review query path: `@filter(eq(enrichment_review_due, true))`. `enrichment_last_reviewed_at` (datetime) and `enrichment_review_pass` (int) are non-indexed — date arithmetic and pass-count comparisons happen client-side. Field semantics per SKETCH §4.2: `enrichment_algo_provenance` = string pointer to algorithm registry entry (5.6's §4.3); `enrichment_algo_version` = string version dimension; `enrichment_review_due` = boolean flag; `enrichment_last_reviewed_at` = datetime; `enrichment_review_pass` = int monotonic counter. Sources: SKETCH §4.2, §4.3, §14.3; sentinel §13.3 (`grep -E 'enrichment_review_due' SPEC.md` returns ≥3 matches: §4.1.1 definition + §4.X cadence connection + §4.4 query example).

---

**GROUP 3 — §6.3 bottom-up cascade ORDER**

- **A5 — §6.3 amended with bottom-up topological ORDER: level assignment + ORDER invariant.** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '(bottom-?up|leaves.{0,20}root).{0,80}(dep|enrich|level)'` returns ≥1 (sentinel §13.7). The §6.3 amended text declares: Level 0 = nodes with NO project-internal deps (leaves); Level N = nodes whose dep-set includes Level-(N-1) nodes; ORDER invariant: parent enrichment MUST NOT begin until ALL of a parent's dep-set is in status `enriched`. The dep-set is defined per the refined-hybrid pattern (§6.7): denormalized scalar lists (`deps_internal`, `deps_stdlib`, `deps_external`) plus typed `[uid] @reverse` edges. Sources: SKETCH §6.1, §6.2.

- **A6 — §6.3 multi-root independence declared.** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '(multi.?root|multiple roots|independent cascade)'` returns ≥1 (sentinel §13.9). The §6.3 text states: repos with multiple top-level packages (no shared root) run N independent cascade enrichments concurrently — one per root. No synthetic repo-root node injected. Per LOCK §14.12. Sources: SKETCH §6.3.

- **A7 — §6.3 SCC-collapse + fail-loud cross-level cycle rule.** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '(SCC|strongly[- ]connected)'` returns ≥1 (sentinel §13.8). The §6.3 prose declares: cyclic dep → Hylla collapses the strongly-connected component (SCC) to a single enrichment unit; all SCC-member nodes enriched together in one combined LLM context call; SCC marker recorded. A cross-level cycle (NOT within an SCC) is a config-error fail-loud — Hylla halts enrichment for the affected subtree. Per LOCK §14.13. Sources: SKETCH §6.4.

- **A8 — §6.3 merge-cascade ancestors-only invariant + children-never-re-touched.** `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -iE 'children.{0,40}never.{0,40}re-touch'` returns ≥1 (sentinel §13.10). When node X merges into live, X's children are NEVER re-enriched as part of the merge cascade — O(depth × cost) invariant. Sibling-edge clarification in prose: concept-edges are properties of the source node (X); removing/updating an edge during X's re-enrichment does NOT write to the target node (S). Hylla does NOT materialize denormalized inverse-edge fields on sibling nodes. Per LOCK §14.4. Sources: SKETCH §6.5.

- **A9 — §6.3 forward cross-refs: `[FUTURE §7]` retained; concrete `§1.1.17` anchor substituted for all `[FUTURE §1.1.17]` markers.** Two-part sentinel §13.45: (a) `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '\[FUTURE §1\.1\.17\]'` returns 0 (no remaining bracket-markers to §1.1.17 in §6.3); (b) `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '§1\.1\.17'` returns ≥1 (concrete reference present). The §6.3 boundary sentence reads: "The ORDER is the dependency constraint graph. The EXECUTION MODEL — concurrent dispatch, scheduling, pool sizing — is per §1.1.17 and `[FUTURE §7]`." `[FUTURE §7]` remains as a bracket-marker (absorbed by DROP_5b). Only §6.3's `[FUTURE §1.1.17]` markers are replaced with the concrete anchor; `[FUTURE §1.1.17]` markers elsewhere in 5.3 SPEC additions (§4.X cadence, §6.7) remain. Per SKETCH §11.3. Sources: SKETCH §6.6, §11.3, §14.15.

---

**GROUP 4 — §6.6 ingest-all-minus-skip-list**

- **A10 — §6.6.5 sub-section landed with ingest-all-minus-binary-skip-list declaration; §6.6 sub-headings numbered.** `awk '/^### §6\.6/,/^### §6\.7/' SPEC.md | grep -cE 'ingest.{0,40}all'` returns ≥1 (sentinel §13.11). `awk '/^### §6\.6/,/^### §6\.7/' SPEC.md | grep -cE 'skip-list|skip.list'` returns ≥1 (sentinel §13.12). Before adding §6.6.5, the builder FIRST numbers the existing §6.6 level-4 unnumbered sub-headings with these specific heading texts (per plan-QA R2 F-R2-3 — heading-text guidance now explicit):

  - `#### §6.6.1 Doc-format table` — wraps the existing doc-format table (Markdown / HTML / RST / plain text MVP; AsciiDoc / LaTeX post-MVP).
  - `#### §6.6.2 Research-spike gate` — wraps the existing research-spike-as-implementation-gate prose.
  - `#### §6.6.3 Never-use-ta-directly discipline` — wraps the existing import-grep discipline prose.
  - `#### §6.6.4 Markdown load-bearing for docs and source-docstrings` — wraps the existing markdown-ingestion-load-bearing paragraph (currently SPEC.md ~line 738, beginning "Markdown ingestion is load-bearing for research-paper artifacts...").
  - `#### §6.6.5 Ingest scope — all-minus-binary-skip-list` — NEW; declares the ingest-all-minus-skip-list pattern.

  Sentinel for sub-heading numbering: `grep -cE '^#### §6\.6\.[1-5]' SPEC.md` returns ≥5 after the diff. The §6.6.5 text declares: Hylla ingests EVERY file in the corpus by default; EXCEPT files on a hardcoded Go-const skip-list (not configurable in MVP; Go const implementation in DROP_8+). No existing §6.6 prose content is removed or revised except adding the numbered sub-headings above the existing paragraphs. Per LOCK §14.5. Sources: SKETCH §6 (§6.1, §6.2); plan-QA R2 F-R2-3.

- **A11 — §6.6.5 skip-list contents enumerated; manifests explicitly excluded.** `grep -E 'go\.sum|Cargo\.lock|node_modules' SPEC.md` returns ≥2 (representative skip-list items — sentinel §13.13). `grep -E 'go\.mod|requirements\.txt|package\.json' SPEC.md` returns ≥2 (representative manifests NOT on skip-list — sentinel §13.14). The §6.6.5 prose names the skip-list content groups: lockfiles (`go.sum`, `Cargo.lock`, `package-lock.json`, `yarn.lock`, etc.); build outputs (`target/`, `build/`, `dist/`, `bin/`); vendored deps (`node_modules/`, `vendor/`); tool caches (`__pycache__/`, `.pytest_cache/`, etc.); binaries (`*.exe`, `*.dll`, `*.so`, `*.pyc`, etc.); OS junk (`.DS_Store`, `Thumbs.db`); `.git/` internals (NOT `.github/`); archive files (`*.zip`, `*.tar`, `*.gz`, etc.). Per-language dep manifests (`go.mod`, `go.work`, `requirements.txt`, `pyproject.toml`, `package.json`, `Cargo.toml`, `pom.xml`, etc.) are EXPLICITLY NOT on the skip-list — ingested for dep tracking. Sources: SKETCH §6 (§6.2).

- **A12 — §6.6.5 skip-list 5-predicate grammar declared; literal-only; no regex; no globs; fail-loud on cross-predicate duplicates.** Sentinel §13.15: `awk '/^### §6\.6\.5/,/^### §[0-9]/' SPEC.md | grep -c basename_literal` returns ≥1; same for `basename_suffix`, `dir_component`, `exact_relative_path`, `basename_prefix` (5 predicates — each must appear at least once in §6.6.5). The §6.6.5 prose declares the 5 literal-only predicate kinds: (1) `basename_literal` — exact filename match; (2) `basename_suffix` — exact extension match including the dot (NOT a glob — literal trailing-string on basename); (3) `basename_prefix` — exact filename prefix match (catches Mac `._*` resource forks — e.g. `._`); (4) `dir_component` — any path component equals one of a literal set; (5) `exact_relative_path` — exact relative-path match from corpus root (initial MVP set may be empty). NO regex. NO glob library. Match order: `basename_literal` → `basename_suffix` → `basename_prefix` → `dir_component` → `exact_relative_path` (short-circuit on first hit). Fail-loud rule stated: if the same literal appears under two different predicate types in the binary const, Hylla's test suite must fail at `mage check` time (a dedicated test `TestSkipListNoDuplicates` scans all 5 sets and calls `t.Fatal` on duplicates — this is `mage test`-time enforcement, not runtime-init). Per LOCK §14.5.1. Sources: SKETCH §14.5.1, §14.5.

---

**GROUP 5 — §6.7 dep-tracking refined-hybrid (c') [REPLACES existing ta-patterns prose]**

- **A13 — Existing §6.7 ta-patterns prose REMOVED from SPEC and ARCHIVED.** Sentinel §13.30: `grep -cE 'Patterns from ta worth evaluating' SPEC.md` returns 0 (existing §6.7 ta-patterns prose REMOVED). As part of the same diff: the builder creates `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/ta_inspiration_history.md` and moves the full text of the existing §6.7 ta-patterns section there (preserve for reference; not discarded). Sentinel §13.16: `grep -E '^### §6\.7' SPEC.md` returns ≥1 (new §6.7 dep-tracking section header landed). Both removals and additions happen in the same diff. Per LOCK §14.16 + SKETCH §7 (opening). Sources: SKETCH §7 preamble.

- **A14 — NEW §6.7 refined-hybrid (c') declared: 3-layer model + 3-way dep_kind trichotomy.** Sentinel §13.17: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'refined-hybrid'` returns ≥1. The §6.7 text declares the 3-layer dep-tracking model: (1) denormalized scalar-list predicates `deps_internal: [string] @index(exact) .`, `deps_stdlib: [string] @index(exact) .`, `deps_external: [string] @index(exact) .` for filter-by-membership; (2) typed `[uid] @reverse` edges for graph traversal; (3) `@facets` on edges for queryable per-edge attributes. NO stringified-JSON relation maps — anti-pattern per Stream C §3.

  3-way universal dep_kind trichotomy (sentinel §13.18 + §13.19 + §13.20): `deps_internal` (target within same artifact_ref / project boundary), `deps_stdlib` (language stdlib; empty list for languages without clear stdlib boundary), `deps_external` (everything else: third-party, external papers, cross-language, cross-artifact). Language does NOT determine dep_kind; PROJECT MEMBERSHIP does. This REPLACES current Hylla's Go-influenced 4-way split. Per LOCK §14.16. Sources: SKETCH §7.1, §7.2.

- **A15 — §6.7 typed edge families declared across code / doc / concept / cross domains; `code.depends_on_package` collapsed to facet.** Sentinel §13.21: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE '(code\.contains|code\.depends_on|code\.defines_value_of)'` returns ≥3. Sentinel §13.22: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE '(doc\.contains|doc\.cites|doc\.references|doc\.links_to)'` returns ≥4. Sentinel §13.23: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'concept\.(relates_to|is_a|part_of)'` returns ≥3.

  Code-domain (universal naming): `code.contains: [uid] @reverse .`, `code.depends_on: [uid] @reverse .`, `code.defines_value_of: [uid] @reverse .`. `code.depends_on_package` (current Hylla schema:103) COLLAPSES to facet `dep_target_kind` (package/module/function/type) on `code.depends_on` — sentinel §13.24: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'dep_target_kind'` returns ≥1.

  Doc-domain (NEW): `doc.contains: [uid] @reverse .`, `doc.cites: [uid] @reverse .`, `doc.references: [uid] @reverse .`, `doc.links_to: [uid] @reverse .`. Concept-domain (NEW): `concept.relates_to: [uid] @reverse .`, `concept.is_a: [uid] @reverse .`, `concept.part_of: [uid] @reverse .`. Cross-domain (NEW, sparse): `cross.mentions: [uid] @reverse .`, `cross.implements: [uid] @reverse .`. Sources: SKETCH §7.3.

- **A16 — §6.7 edge facets declared: per-edge queryable attributes enumerated.** Sentinel §13.25: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'is_test_only'` returns ≥1. Sentinel §13.26: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'is_cross_language'` returns ≥1. The §6.7 prose enumerates facets on `code.depends_on`, `doc.cites`, `concept.relates_to`, etc.: `relation_kind` (calls / imports / cites / extends / references), `dep_kind` (internal / stdlib / external), `dep_target_kind` (package / module / function / type), `target_language`, `is_test_only` (bool), `is_cross_language` (bool), `is_external_non_ingested` (bool), `module_version` (string), `line` (int), `col` (int), `declared_in` (string). Facets are NOT declared in DGraph schema — they are mutation-time edge attributes. Current Hylla confirms facet usage (`storage.go` lines 515-526, 546-561, 829, 951). Regarding `@facets(eq(...))` FILTER syntax for per-edge filtering: builder verifies via Context7 at build time (SKETCH §7.5 marks this UNKNOWN). If Context7 confirms filter syntax, SPEC text commits to it; if not, SPEC text declares retrieve-then-filter-in-Go pattern (matching current Hylla). Builder does not author this without verification; escalate to orch if still inconclusive. Per LOCK §14.16. Sources: SKETCH §7.4.

- **A17 — §6.7 two-pass dep resolution declared.** The §6.7 text declares: Pass 1 — `DepManifestParser` reads each manifest, emits Module nodes + declared-version `depends_on` edges (relation_kind=`imports`, declared_in=manifest_path); Pass 2 — tree-sitter + RefResolver/LSP parses imports in source, resolves each to stdlib / manifest-declared / in-project / undeclared-fail-loud targets. Reconciliation surfaces drift candidates. Both passes run per `[FUTURE §1.1.17]` / `[FUTURE §7]`. Sources: SKETCH §7.6.

- **A18 — §6.7 DepManifestParser + StdlibDetector ports named with DROP_5b retroactive cross-ref.** Sentinel §13.27: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'DepManifestParser'` returns ≥1. Sentinel §13.28: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'StdlibDetector'` returns ≥1. The §6.7 text names both ports. The cross-ref form is: "DepManifestParser and StdlibDetector ports per §6.1 (retroactively added by DROP_5b)" — NOT a DROP_5b workflow-ID reference in SPEC text. These are 5.3's scope to NAME; DROP_5b owns adding them to the §6.1 table. Sources: SKETCH §7.10.

- **A19 — §6.7 test-dep direction declared with `is_test_only` facet.** Sentinel §13.25 (already covered above). The §6.7 text declares: tests carry OUTBOUND `depends_on` edges to (a) code under test and (b) external test deps; production code does NOT carry inbound edges from tests; LSP + tree-sitter detect test direction natively via build tags / file-naming conventions (`_test.go` suffix, `#[cfg(test)]`, etc.). `is_test_only: true` facet marks test-only dep edges. Sources: SKETCH §7.7.

- **A20 — §6.7 cross-language deps declared with `is_cross_language` facet; MVP detection scope + post-MVP phasing.** Sentinel §13.26 (already covered). Schema supports cross-language deps day-one via `is_cross_language: true` facet + `target_language` attribute on target nodes. MVP detection: FFI declarations, subprocess literals, WASM imports, build-tool invocations. Post-MVP: lower-confidence cases. Per LOCK §14.16. Sources: SKETCH §7.8.

- **A21 — §6.7 `target_id` declared as `string @index(hash)` single predicate; NO scheme registry; informational namespace-prefix conventions only.** Sentinel §13.29: `awk '/^### §6\.7/,/^### §[0-9]/' SPEC.md | grep -cE 'target_id: string @index\(hash\)'` returns ≥1. The §6.7 text states `target_id: string @index(hash) .` — single string predicate matching current Hylla schema line 18. NO registered-scheme list. Type-prefix discriminators (`project:`, `concept:`, `paper:`, `doc:`) are documented as INFORMATIONAL conventions, not an enforced registry. External-source identifiers (`arxiv:1234.5678`, `doi:10.1234/...`, `pypi:cobra`, `npm:react`, `https://...`, etc.) are open values. Unknown "scheme" does NOT fail — Hylla doesn't gate sources; it tracks them. Fail-loud rules ONLY for structural malformation: empty string fails; control chars fail; same `target_id` resolving to different target-node UIDs across two adapters fails (consistency check at edge-write time). Per LOCK §14.17. Sources: SKETCH §7.9.

- **A22 — §6.7 cross-language + cross-artifact + external-non-ingested targets supported.** `is_cross_language` and `is_external_non_ingested` facets (sentinels §13.25/§13.26 cover booleans). The §6.7 text explains: schema supports cross-language deps day-one via `is_cross_language: true` facet; cross-artifact + external-non-ingested targets use `target_id` (open-value string); stub nodes may stand in for not-yet-ingested targets; future ingest of the target source promotes stub to full node; edge retains validity. Sources: SKETCH §7.8, §7.9.

---

**GROUP 6 — §4.2.X doc.*/concept.*/paper.* type families + node_language**

- **A23 — NEW §4.2.X type-family stubs declared: doc.* / concept.* / paper.* families named; per-type concrete predicates DEFERRED to DROP_16+.** Sentinel §13.31: `grep -cE '^- \*\*`doc\.(Doc|Section|Paragraph|CodeBlock|List|Table|Blockquote|Image|Link|Figure|Equation|Citation|Abstract|Footnote|Frontmatter)`' SPEC.md` returns ≥10 (doc.* type families declared). Sentinel §13.32: `grep -cE 'concept\.Concept' SPEC.md` returns ≥1. Sentinel §13.33: `grep -cE 'paper\.(Paper|Reference)' SPEC.md` returns ≥2. The §4.2.X stub section declares the type-family namespace only — NO concrete predicate enumeration per type (those land in per-format adapter drops DROP_16+). The full 22-entry shape-enum is per `POLYGLOT_REQUIREMENTS_FOR_TA.md` §4.1. All `doc.*` / `concept.*` / `paper.*` types share the universal predicate set authored in §4.1 + §4.1.1 + §4.2. Per LOCK §14.22. Sources: SKETCH §5, §5.1, §5.2.

- **A24 — `node_language: string @index(hash)` declared as a universal predicate in §4.2.X or §4.2 universal-predicates section.** Sentinel §13.34: `grep -E 'node_language: string @index\(hash\)' SPEC.md` returns ≥1. Language identifier field (e.g. `en`, `es`, `zh`, `go`, `python`, `<empty>`). Language is a NODE ATTRIBUTE, NOT an ID prefix — per LOCK §14.18. Sources: SKETCH §5.2.

---

**GROUP 7 — §4.X re-review cadence shape**

- **A25 — NEW §4.X re-review cadence section landed; mode enum (4 values) + scheduling fields declared.** Builder runs `grep -nE '^### §4\.[0-9]+' SPEC.md` at build time to determine the next available §4.X slot (expected §4.14 per SKETCH §16.5 — see Notes for slot recheck). Sentinel §13.35: `awk '/^### §4\.(1[4-9]|[2-9][0-9])/,/^### §[0-9]/' SPEC.md | grep -cE 'continuous|on-write|scheduled|disabled'` returns ≥4 (one per mode enum value within the cadence section; NOTE: if the slot is not §4.14, the builder updates the awk range in the sentinel to match the actual slot before running it — this is a build-time adaptation, not a PLAN error). Sentinel §13.36: `grep -E 'sample_rate' SPEC.md` returns ≥1. Sentinel §13.37: `grep -E 'min_confidence_delta' SPEC.md` returns ≥1. The section declares the `capability_tier.review_cadence` object schema: `mode` enum with values `continuous`, `on-write`, `scheduled`, `disabled`; `interval` (ISO 8601 duration string, mode=scheduled only); `sample_rate` (float 0.0–1.0, mode=scheduled only); `min_confidence_delta` (float 0.0–1.0, all modes); `algo_scope` (list of algo-ref strings, empty=all; entry format defers to §4.3 per LOCK §14.6 — NOT a drop-ID reference). Per LOCK §14.2, §14.6. Sources: SKETCH §8, §8.1, §14.2, §14.6.

- **A26 — §4.X cadence defaults: `mode: disabled` + startup warning when `review_due=true` nodes exist + `on-write` declared BACKGROUND.** The §4.X section states: `mode: disabled` is the built-in default. When any node has `enrichment_review_due=true` and the spawn's cadence is `disabled`, Hylla emits a startup warning (e.g. "WARNING: algo '<name>' has N unreviewed nodes; consider setting review_cadence.mode to a non-disabled value"). Warning is suppressable via config. `on-write` mode: merge-cascade (§6.3) triggers re-review BACKGROUND (non-blocking); consumer who queries immediately after a merge may see stale enrichment until background job completes — expected behavior, noted in SPEC prose. `continuous` mode description anchors to `[FUTURE §1.1.17]` / `[FUTURE §7]` for scheduling semantics. `disabled` mode notes: consumer queries `WHERE eq(enrichment_review_due, true)` to find candidates. Per LOCK §14.2, §14.14. Sources: SKETCH §8.2, §8.3, §8.4.

- **A27 — §3.1.3 table row for `capability_tier.review_cadence` updated: "Shape pending" note removed.** Sentinel: `grep -E 'capability_tier.review_cadence.*Shape pending' SPEC.md` returns 0. The §3.1.3 table entry for `capability_tier.review_cadence` currently reads "Shape pending a forthcoming SPEC-revision drop. This drop registers the keypath name only." The builder updates this note to reference the new §4.X slot (e.g. "Shape defined in §4.14 (re-review cadence). Default: mode=disabled."). Sources: SKETCH §8.4; plan-QA F10 finding.

---

**GROUP 8 — §1.2.4.5 doc_files rule**

- **A28 — NEW §1.2.4.5 sub-rule with 4-value enum + composition rules.** Sentinel §13.38: `grep -E '§1\.2\.4\.5' SPEC.md` returns ≥1. Sentinel §13.39: `grep -E 'summary_long_only' SPEC.md` returns ≥2 (§3.1.3 keypath from 5.2 + §1.2.4.5 definition). Sentinel §13.40: `grep -E 'concept_extraction_only' SPEC.md` returns ≥2. The §1.2.4.5 rule defines the 4-value enum: `summary_long_only` (DEFAULT — LLM summary on `kind=Section` ONLY; all other doc-side tier-1 kinds skip); `summary_all` (every doc-side tier-1 node; tier-2 skip still unconditional); `concept_extraction_only` (skip ALL LLM summary on doc-format nodes; run only concept-extraction pass); `disabled` (no LLM activity on doc-format nodes). Composition rules explicitly stated: (1) tier-2 always-skip-summary (§1.2.4.4) is UNCONDITIONAL and overrides `doc_files=summary_all` — hard rule, no override path; (2) `per_kind` (§1.2.4.3) is a VETO-and-GRANT over `doc_files`; (3) token-count floor (§1.2.4.1) applies ON TOP. Per LOCK §14.7, §14.8. Sources: SKETCH §9, §9.1, §9.2.

- **A29 — §3.1.3 table entry for `summary_policy.doc_files` updated: "pending" qualifier removed.** Sentinel: `grep -cE 'summary_policy\.doc_files' SPEC.md` returns ≥2 (§3.1.3 keypath + §1.2.4.5 rule definition — sentinel §13.39 overlap). Negative-sentinel (per plan-QA R5 F-R5-1 — coverage-gap fix): `grep -cE 'summary_policy\.doc_files.*pending' SPEC.md` returns 0 (the "pending" qualifier MUST be removed; parallel to A27's pattern). The §3.1.3 table entry for `capability_tier.summary_policy.doc_files` had "Rule definition pending §1.2.4.5" note from DROP_5.2. The builder updates this: removes the "pending" qualifier, adds cross-ref to §1.2.4.5 ("Rule defined in §1.2.4.5"). Per SKETCH §9.3. Sources: SKETCH §9.3; plan-QA R5 F-R5-1.

---

**GROUP 9 — §1.1.17 stub**

- **A30 — §1.1.17 SLOT + invariant paragraph stub landed.** Sentinel §13.41: `grep -E '^- \*\*§1\.1\.17\b' SPEC.md` returns ≥1. Sentinel §13.42: `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '(dep-set|dep set|dependency set)'` returns ≥1. Sentinel §13.43: `awk '/^- \*\*§1\.1\.17\b/,/^- \*\*§1\.1\.18\b|^### §/' SPEC.md | grep -cE '(level-by-level-serial|level by level serial)'` returns ≥1. The §1.1.17 entry is a SINGLE BULLET stating: a node N is eligible for enrichment dispatch IFF every member of N's dep-set (defined per §6.3) has reached status `enriched`; level-by-level-serial dispatch (waiting for every Level-K node before any Level-(K+1) node) is FORBIDDEN — once N's specific dep-set is satisfied, N is dispatch-eligible regardless of other Level-K peers' state. The §1.1.17 entry MUST end with: "Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7." NOTE: the stub text MUST NOT contain the literal `DROP_5.7` — per SKETCH §11.2 and sentinel §13.47 (see A35). Use `§7` only. Per LOCK §14.10. Sources: SKETCH §11, §11.1, §11.2.

- **A31 — §1.1.17 stub forbidden-content: no scheduler / pool / back-pressure prose beyond the forward-pointer line.** Sentinel §13.44: `git diff HEAD SPEC.md | grep -cE '^\+.*(ready-queue scheduler|goroutine pool size|back-pressure semantics|dispatch quota)'` returns ≤2 (the §6.3 boundary line + §1.1.17 stub forward-pointer line are the ONLY permissible lines containing these substrings). 5.3 does NOT author execution model content — those are 5.7's scope. Per LOCK §14.10 + SKETCH §11.4. Sources: SKETCH §11.4.

- **A32 — §1.1.X slot preservation: pre-existing slots intact; §1.1.17 is the only new slot.** Sentinel §13.46: `grep -cE '^- \*\*§1\.1\.(1[0-7]|[1-9])\b' SPEC.md` returns ≥15 (14 existing §1.1.X bullets + 1 new §1.1.17 = 15; §1.1.14 and §1.1.15 are RESERVED-but-not-yet-landed per OWNERSHIP_CONTRACT §2). Builder verifies at build time via `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md` that the slot list ends at exactly §1.1.17 after the 5.3 diff lands (one new slot claimed by 5.3, none beyond). Sources: SKETCH §13.46; OWNERSHIP_CONTRACT §2.

---

**GROUP 10 — Cross-ref discipline + preservation**

- **A33 — No workflow drop-IDs or bare workflow-version tokens in 5.3 SPEC additions.** Sentinel §13.47 (primary): `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/)'` returns 0. Sentinel §13.47.b (tightened per plan-QA R2 F-R2-6): `git diff HEAD SPEC.md | grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'` returns 0 (catches bare `5.7`-style tokens NOT preceded by `§` or digit; allows legitimate §5.X anchor references and version strings like `v5.2.1`). The §1.1.17 stub's forward-pointer uses `§7` only — NOT `DROP_5.7`, NOT bare `5.7` — per SKETCH §11.2 and LOCK §14.15. All cross-sub-drop references in SPEC text use canonical §-anchor form (e.g. "per §4.10", "per §6.1", "per §4.3") — not drop-ID workflow shorthand. Sources: SKETCH §14.15, §11.2; plan-QA R2 F-R2-6.

- **A34 — No `v2` Hylla-framing in 5.3 SPEC additions.** Sentinel §13.48: `git diff HEAD SPEC.md | grep -cE '^\+.*(\bHylla v2\b|\bHylla 2\b|next-gen Hylla|Hylla successor)'` returns 0. Third-party semver strings (`v0.4.0`, `DGraph v25`, etc.) do NOT trigger this. Sources: SKETCH §13.48; memory `feedback_no_v2_naming.md`.

- **A35 — No bare "forthcoming" in 5.3 SPEC additions; `[FUTURE §X]` bracket-marker form used for all unresolved forward-pointers.** Sentinel: `git diff HEAD SPEC.md | grep -cE '^\+.*forthcoming'` returns 0. All not-yet-landed §X anchors use `[FUTURE §X]` bracket-marker form. Exception: §6.3's anchor to §1.1.17 uses the concrete `§1.1.17` (now resolved — per A9). `[FUTURE §7]` and `[FUTURE §1.1.17]` markers in §4.X cadence and §6.7 remain as bracket-markers (DROP_5b absorbs retroactively). Per LOCK §14.15. Sources: SKETCH §14.15.

- **A36 — Heading sigil normalization: all §4.X / §5.X / §6.X headings in scope normalized to `### §X.Y` prefix.** Per plan-QA R2 F-R2-7: scope EXTENDED to include §5.X (whatever §5.X headings exist within the touch surface; specifically the §5 area adjacent to the §4.X cadence section and the §6 area touched by 5.3 amendments). The builder normalizes all §4.X headings it touches (§4.1 through at least §4.14 or whatever the new slot is) + all §5.X headings within the touch surface (e.g. §5.1 if currently missing `§`) + all §6.X headings it touches (§6.1 through at least §6.7, and all adjacent §6 headings that lack the `§` prefix). This ensures ALL awk-range sentinels in A5-A22 + A25 + adjacent sentinels work correctly — they all use `^### §N.X` start anchors. Consistency sentinel: `grep -cE '^### [0-9]+\.[0-9]' SPEC.md` in the §4, §5, §6 heading ranges returns 0 after the diff (no un-prefixed `### N.M` headings remain in those sections). This is a SAME-DIFF action: the builder normalizes headings AS PART OF the §6.3, §6.6, §6.7, §4.X authoring, not as a separate pass. Sources: plan-QA P4 + F6 (R1); plan-QA R2 F-R2-7 (§5.X scope extension); SKETCH §13 (all sentinels assume `§` prefix).

- **A37 — `mage check` from `next/` exits 0.** Sentinel §13.50. SPEC.md edits don't touch Go code; trivially green. Sources: SKETCH §2.7, §13.50.

- **A38 — `parent_id` and `tail_symbol` predicates retained in SPEC text; no language-prefix in node IDs.** No SPEC lines are added that propose dropping `parent_id` or `tail_symbol` or adding a language prefix to node IDs. Per LOCK §14.18 (no language-prefix in IDs), §14.19 (KEEP parent_id), §14.20 (KEEP tail_symbol + per-language derivation moves to per-language adapter contract). `tail_symbol` per-language derivation is NOT authored in 5.3 — that moves to per-language adapter contract via DROP_5b. Sources: SKETCH §7.11, §14.18, §14.19, §14.20; Stream E §6.2, §6.3.

---

## Notes

### Single-droplet rationale

DROP_5.3 is a markdown-only SPEC-amendment sub-drop. The single-file constraint (`SPEC.md`) makes multi-droplet splits add serialization overhead (blocked_by on the same file) with no QA-locality benefit — build-QA falsification attacks every section regardless of droplet count. Same rationale as DROP_5.1 §14.1 + DROP_5.2 §12, confirmed by SKETCH R3 §12 + LOCK §14.1.

Exception trigger (per SKETCH R3 §12): if build-QA finds the single-droplet is producing ambiguous QA verdicts, split into two droplets: 5.3.1a (§4.11 + §4.1.1 + §4.2.X + §1.2.4.5 + §4.X) and 5.3.1b (§6.3 + §6.6 + §6.7 + §1.1.17), with 5.3.1b blocked by 5.3.1a. This determination is the QA agents' call to escalate if needed.

### Build-time slot recheck procedures

**§4.X slot recheck (for re-review cadence section):**

Before authoring the new re-review cadence section, builder MUST run:

```
grep -nE '^### §4\.[0-9]+' SPEC.md
```

This returns the full list of existing §4.X sections. Verify: (a) §4 ends at a slot ≤ §4.13 (expected; §4.14 is the next available slot per SKETCH §16.5); (b) §4.14 is available. If §4.14 is taken, the builder STOPS and returns to the orchestrator for slot reassignment before authoring. The sentinel A25 awk range `§4\.(1[4-9]|[2-9][0-9])` must be updated to match the actual claimed slot.

**§1.1.X slot recheck (for new-slot confirmation):**

Before authoring, builder MUST run:

```
grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md
```

Verify: (a) §1.1.7 still exists at expected location (amended by 5.2); (b) highest existing slot ≤ §1.1.16; (c) §1.1.17 NOT present (reserved for 5.7 conceptually — but 5.3 is landing the stub per LOCK §14.10). If §1.1.17 is already present (5.7 built ahead), update sentinel A32 count accordingly — builder adjusts and proceeds.

**§6.6 sub-heading numbering (F14 fix):**

Before adding §6.6.5, builder MUST run:

```
grep -nE '^#### ' SPEC.md
```

and locate the §6.6 level-4 sub-headings. Number them in order: doc-format table → §6.6.1, research-spike gate → §6.6.2, never-use-ta-directly → §6.6.3, markdown-load-bearing prose → §6.6.4. Then add §6.6.5. Sentinel: after the diff, `grep -cE '^#### §6\.6\.[1-4]' SPEC.md` returns ≥4.

**Heading sigil normalization scope (F6 fix):**

Builder normalizes ALL `### N.M` headings to `### §N.M` within the §4 and §6 heading ranges. This includes §6.1 (currently missing `§`) through §6.7 minimum. Also §4.1 through §4.14 (or whatever slot is claimed). Check §5.X headings: if the sentinel `awk '/^### §4\.14/,/^### §[0-9]/'` terminator needs §5.X to have a `§` prefix, normalize those too. Authoritative check: `grep -nE '^### [0-9]+\.[0-9]' SPEC.md` should return zero matches in §4 and §6 ranges after the diff.

### @facets filter syntax — build-time Context7 verification

Per SKETCH §7.5: DGraph v25 `@facets(eq(...))` FILTER syntax for per-edge filtering remains UNVERIFIED in Context7 budget. Builder attempts Path A: verifies via Context7 + DGraph release notes at SPEC-author time. If supported, SPEC text commits the filter syntax. If not, SPEC text declares retrieve-then-filter-in-Go pattern (matches current Hylla). If Context7 is still inconclusive, builder escalates to orch before authoring §6.7's GDD validation patterns section. Per SKETCH §7.5.

### Cross-sub-drop boundary acknowledgments

See the "Cross-sub-drop boundaries" section above. Key: no concept-canonical-ID authoring; no algorithm-registry-entry-shape authoring; no execution-model authoring (§1.1.17 stub only); no config-storage authoring; no Go-const skip-list code; no per-language adapter implementations; no code.Block decomp; no per-language IDBuilder.

---

## Hylla Feedback

N/A — planning touched non-Go files only. Hylla MCP was not queried in this planning pass; planning derived entirely from SKETCH R3, plan-QA R1 findings, and research deliverables (RESEARCH/*.md). No Hylla MCP calls = no misses to report. Per memory `feedback_hylla_feedback_rebuild_only`: this section is for rebuild-MCP-friction-only; "N/A" is the correct entry when no MCP queries were run.
