# DROP_5.6 — Plan-QA Falsification Round 1

**Verdict:** fail
**Round:** 1
**Reviewer:** go-qa-falsification-agent (opus, background)
**Reviewed:** PLAN.md at `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.6_CONCEPT_REGISTRY_AND_SHADOW_AND_ALGO_REGISTRY/PLAN.md`
**Target SPEC state:** `SPEC.md` (1627 lines, post-5.5 close) + `POLYGLOT_GDD_DESIGN_NOTES.md` (1656 lines) + `OWNERSHIP_CONTRACT.md` (215 lines)

---

## 1. Verdict summary

| Severity | Count | Mitigated | Unmitigated |
|---|---|---|---|
| blocker | 0 | — | 0 |
| major | 3 | 0 | 3 |
| minor | 2 | 0 | 2 |
| **Total** | **5** | **0** | **5** |

Three MAJOR unmitigated cross-cut gaps in the planner's §2 audit produce SPEC states a builder could land that pass all 12 ACs verbatim while leaving stale forward-pointers, naming-conflict ambiguity, and partial §4.10 reframe coverage. None is a blocker (build can begin); all surface as build-QA-round-2 risk if unaddressed before build dispatch. Recommend Phase 3 dev discussion + planner R2 absorption.

---

## 2. Attack vectors attempted

### 2.1 Attack 1 — Single-droplet sizing (REFUTED, no counterexample)

**Premise**: a single droplet landing §1.1.18 + §4.2 + §4.3 + §3.8 + 2 mechanical updates in one builder round might require ordering between sites that the AC list does not enforce.

**Evidence**: PLAN.md scope steps 1-4 (lines 47-78) target distinct SPEC anchors with no inter-site ordering dependency. §1.1.18 invariant is a self-contained clause; §4.2 amends an existing bulleted list; §4.3 expands an existing 9-line stub; §3.8 is a NEW section under §3; §3.1.15 L5 row + §3.1.3 trust sub-axis are mechanical text substitutions. Builder can author in any order; ACs verify presence post-build, not order.

**Trace**: hypothetical orderings — (a) §1.1.18 → §4.2 → §4.3 → §3.8 → mechanical updates; (b) reverse; (c) §3.8 first then §1.1.18. None produces a SPEC state that fails ACs.

**Conclusion**: single-droplet sizing is correct. No multi-droplet decomposition is warranted from sequencing risk.

**Unknowns**: builder author-time effort (~600-1000 lines of net SPEC content) is large for one round; could trip build-QA on prose-density attacks. Not a falsification finding, just an authoring-time observation.

### 2.2 Attack 2 — §3.8 numbering (REFUTED on numbering; MINOR finding on §-prefix style)

**Premise**: §3.8 might collide with an existing §3.X subsection, or might not slot cleanly given §3's current shape.

**Evidence**: SPEC.md §3 currently runs §3.1 → §3.2 → §3.3 → §3.4 → §3.5 → §3.6 → §3.7. §3.8 is the next available top-level subsection in §3. Section §3.1.15 L5 row at line 304 carries the verbatim forward-pointer `§3.X shadow-graph implementation`; AC 11 targets this row.

**Trace**: AC 9 ("new `§3.8 Shadow-graph implementation strategy` section") + AC 11 ("§3.1.15 L5 row updated to `§3.8 Shadow-graph implementation strategy`") cohere with current numbering.

**Conclusion**: numbering is clean; AC 11 target exists at the expected line.

**MINOR style finding**: SPEC.md §3.6 (line 399) and §3.7 (line 408) use header form `### 3.6 Title` / `### 3.7 Title` (no `§`-prefix). PLAN.md AC 9 asks for `§3.8 Shadow-graph implementation strategy`. This is a stylistic inconsistency — both forms appear in SPEC (cf. §3.1.X subsections use `### §3.1.X`). Builder may pick either; AC 9 is satisfied by either; recommend builder follow §3.6/§3.7 sibling convention (no §-prefix) for consistency at the section level, keeping `§`-prefix for cross-refs.

### 2.3 Attack 3 — §1.1.18 + §1.1.19 dependency (REFUTED)

**Premise**: if §1.1.19 (algo replay invariant) is needed to make §1.1.18 (slug stability) falsifiable, the planner's "builder decides §1.1.19" framing is wrong.

**Evidence**: §1.1.18 falsifiable forms (PLAN.md line 47) are: (a) code path changes a concept's slug post-creation; (b) code path uses external_refs as join key; (c) MCP response joins via external ID rather than slug. None of these depends on `algo_provenance` replay semantics; slug stability is about concept-node-shape identity, not edge-computation auditability.

§1.1.19 falsifiable form (PLAN Notes §1) is about "every edge's `algo_provenance@<semver>` + `algo_metadata` is sufficient to reproduce the algorithm's result" — concerns algorithm registry replay, an entirely different invariant axis.

**Trace**: dependency chain check — §1.1.18 → concept-node identity → §4.10 join key. §1.1.19 → edge-level algo registry → §4.3 registry. Two disjoint subsystems; no transitive dependency in either direction.

**Conclusion**: §1.1.18 lands cleanly with or without §1.1.19. Builder-decides framing on §1.1.19 is safe; logically independent.

### 2.4 Attack 4 — AC vagueness (MINOR CONFIRMED — AC 5 verbatim-but-thin)

**Premise**: at least one AC permits a degenerate satisfying interpretation that passes the verbatim check but underspecifies the planner's design intent.

**Evidence**: AC 5 (PLAN.md line 85): "`§4.3 contains §4.3.1 (three load-bearing reasons), §4.3.2 (three concrete relation_kind examples), §4.3.3 (registry storage: edge-level fields, version lifecycle, replay semantics, output_mode field, model_keypath field)`."

A degenerate builder could author §4.3.3 as a single sentence: "Edge-level fields: `algo_provenance`, `algo_metadata`, `algo_confidence`. Version lifecycle: registry entries are immutable. Replay semantics: see §1.1.19. `output_mode`: enum. `model_keypath`: string." This passes AC 5 verbatim — every named element appears — but fails the planner's design intent (cf. PLAN.md scope step 3, lines 63-71, which authors ~200 lines of registry storage prose).

**Trace**: ACs are presence checks; PLAN scope prose contains the substance. A builder reading ACs without re-reading the scope prose could under-author.

**Conclusion**: MINOR risk; defended in practice by the build-QA twins reading PLAN scope, not just ACs. Recommend adding a thin "depth-of-coverage" rubric to ACs 5 + 8 + 9 — e.g., "§4.3.3 carries at least one example per field (edge-level fields each with example value; version lifecycle with example deprecation entry; replay semantics with example `replayable: false` entry; `output_mode` with example values; `model_keypath` with example keypath)."

### 2.5 Attack 5 — Cross-cut audit completeness (3 MAJOR + 1 MINOR CONFIRMED counterexamples)

**Premise**: cross-cuts the planner enumerated in Notes §2 (rows 1-7) may not exhaust the actual cross-cut surface. Run a SPEC-wide grep against the names 5.6 introduces or reframes.

**Counterexample 5a (MAJOR, unmitigated)**: **§4.1 line 432 `metadata` field vs §4.3.3 `algo_metadata` reconciliation gap.**

**Evidence**: SPEC.md §4.1 (line 432) currently reads: *"`metadata` — open key/value bag for algorithm-specific or human-curated annotation."* PLAN AC 5 + scope step 3 (line 64) introduce edge-level `algo_metadata: JSON object (optional)` in §4.3.3 with algorithm-specific params (e.g. `{"embedder_model": "starcoder-1.3b", "threshold": 0.78}`). OWNERSHIP_CONTRACT.md row 38 (line 38) confirms: *"The edge-level `algo_metadata` (design notes Part IX.4) is DISTINCT — different graph element, different schema."*

PLAN.md is silent on whether `algo_metadata` (§4.3.3) **replaces** §4.1's existing `metadata` field, **renames** it, or **coexists** with it. AC 6 verifies the edge-vs-node distinction but not the §4.1↔§4.3.3 within-edge reconciliation. Three valid builder interpretations exist:

  - (i) Rename §4.1 `metadata` → `algo_metadata`; result: §4.1 + §4.3.3 use the same name.
  - (ii) Add §4.3.3 `algo_metadata` as a new field alongside §4.1 `metadata`; result: edge carries both `metadata` (free annotation) and `algo_metadata` (algorithm params).
  - (iii) Implicit (i) without amending §4.1 line 432; result: §4.1 still says `metadata`, §4.3.3 says `algo_metadata`, drift.

All three pass ACs 5 + 6 verbatim. The planner did not pick one.

**Recommended planner R2 absorption**: add explicit AC: *"§4.1 line 432 `metadata` field is renamed to `algo_metadata` (or the field is explicitly retained-as-distinct with a one-sentence why); the §4.1 + §4.3.3 naming is consistent."*

**Counterexample 5b (MAJOR, unmitigated)**: **Three stale "future algo-registry SPEC-revision drop" forward-pointers post-5.6 close.**

**Evidence**: AC 12 catches the §3.1.3 trust sub-axis forward-pointer at SPEC.md line 273. But identical stale-forward-pointer wording exists at three other sites that AC 12 does NOT enumerate:

  - **SPEC.md line 1266 (§7.4)**: *"Cross-artifact concept-edge resolution (§4.10; deep semantics in a future algo-registry SPEC-revision drop) traverses concurrently across listed artifacts."*
  - **SPEC.md line 1289 (§7.6)**: *"Algorithm registry entries (§4.3; deep detail in a future algo-registry SPEC-revision drop) carry an `output_mode` field..."*
  - **SPEC.md line 1303 (§7.7)**: *"...the algorithm registry (field shape owned by the algorithm registry per §4.3; deep detail in a future algo-registry SPEC-revision drop)..."*
  - **SPEC.md line 1315 (§7.7 closing)**: *"The `model_keypath` algo-entry field shape is owned by the algorithm registry (§4.3 algo-entry shape extension; a future algo-registry SPEC-revision drop specifies it)."*

5.6 IS the "future algo-registry SPEC-revision drop." Post-5.6 close, these four occurrences become stale references to a drop that has now landed. Builder will pass AC 12 by updating only §3.1.3 line 273 (the AC-named target); the §7.X sites remain.

**Pattern parity**: 5b retroactive items in OWNERSHIP_CONTRACT §1 rows 78-80 already enumerate mechanical wording cleanups of stale "forthcoming" notes from 5.2-owned text. The §7.X stale-pointer cleanup is the same pattern, with 5.6 as the parent (not 5b retroactive) since §7.X is 5.7-owned text and 5.6 is closing the "future" reference.

Three valid resolutions:

  - (i) Add AC 13 / AC 14 / AC 15 / AC 16 enumerating each §7.X site → 5.6 builder cleans up in scope.
  - (ii) Route the §7.X cleanup to **DROP_5b retroactive** as a mechanical wording fix (parity with the §3.1.3 row 78-79 absorption pattern).
  - (iii) Hybrid: AC 13 covers §7.4/§7.6/§7.7 since 5.6 is the closing drop; 5b retroactive remains the home for other 5b items.

**Recommended planner R2 absorption**: pick one — the planner Notes §2 row 5 already names "Acceptance criteria 11" for ONE forward-pointer site; this is the same pattern at four more sites.

**Counterexample 5c (MAJOR, unmitigated)**: **§4.10 reframe is incomplete — sibling §4.X sites still reference `concept_id` as the join key.**

**Evidence**: PLAN AC 1 introduces §1.1.18 with the parenthetical clause *"Cross-artifact concept joins use `slug` (the `concept_id` = slug) as the exclusive join key."* AC 8 commits §4.10 to the full hybrid mechanism with `slug` as primary ID. But three sibling SPEC sites still reference `concept_id` as the join axis:

  - **SPEC.md line 542-543 (§4.8 Recursive concept hierarchies)**: *"`parent_concept_ids` — list (DAG, not strict tree). `children_concept_ids` — computed inverse."*
  - **SPEC.md line 591 (§4.12 Demonstration use cases)**: *"'What concepts unite these 3 codebases?' — concept-coverage query across all 3 artifact graphs, return shared `concept_id`s."*
  - **SPEC.md line 606 (§4.13 Why this is different)**: *"**Cross-graph concept join** (§4.10) — same `concept_id` across multiple artifact graphs spanning multiple domains."*

Post-5.6 ACs 1 + 8 land, §4.10 will commit `slug` as the join key but §4.8 / §4.12 / §4.13 still say `concept_id`. The PLAN parenthetical "(the `concept_id` = slug)" leaves three interpretive paths:

  - (i) `concept_id` is renamed to `slug` everywhere → §4.8/§4.12/§4.13 must update.
  - (ii) `concept_id` remains the field name on `concept.Concept`, with `slug` as a synonym → §4.8/§4.12/§4.13 unchanged; ACs land. But then AC 8's "slug-as-primary-ID" framing is mildly confusing — the primary ID field is still named `concept_id` per §4.2 line 466.
  - (iii) `concept_id` is dropped and replaced by `slug` → §4.2 line 466 must change too.

The planner Notes §4 routes §4.11 cross-ref to 5b retroactive (acknowledging §4.11 is 5.3-owned). But §4.8 / §4.12 / §4.13 ARE within 5.6's scope (§4 = 5.6-touchable per OWNERSHIP_CONTRACT row 48). The planner did NOT enumerate §4.8 / §4.12 / §4.13 in the cross-cut audit.

**Recommended planner R2 absorption**: pick the §4.2 `slug` vs `concept_id` semantics — additive synonym, full rename, or aliased — and add an AC covering §4.8 / §4.12 / §4.13 updates accordingly. If aliased (interpretation ii), explicitly say so in §4.2 prose so the §4.8/§4.12/§4.13 `concept_id` references stay valid post-5.6.

**Counterexample 5d (MINOR, unmitigated)**: **§6.9 doc-section slug-derivation rule already exists; §4.2 slug derivation rule duplicates it without cross-ref.**

**Evidence**: SPEC.md §6.9 lines 1135-1141 already establish slug derivation for `doc.Section` hierarchical IDs: *"Format: `<artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>`. Slug derivation: deterministic from heading title. `## Quick Start` → `quick-start` (lowercase, spaces → hyphens, non-alphanumeric stripped, leading/trailing hyphens removed)."*

PLAN AC 2 introduces §4.2 `slug` field for `concept.Concept` with derivation: *"lowercased, spaces → hyphens, non-alphanumeric stripped. Example: `Convex Optimization` → `convex-optimization`. Immutable post-creation (per §1.1.18)."*

The two derivation algorithms are textually identical. The two slugs apply to DIFFERENT subjects (doc-section title vs concept canonical name) — legitimately distinct usages — but the term and algorithm are shared. Builder may either:

  - (i) Duplicate the derivation rule in §4.2 (verbose, drift risk).
  - (ii) Cross-ref §6.9 ("slug derivation per §6.9 algorithm") (clean, but creates an implicit "slug" abstraction).
  - (iii) Refactor §6.9 to expose a "slug derivation algorithm" as a shared SPEC primitive (heavy; out of 5.6 scope).

Planner did not name §6.9 in Notes §2. Recommended planner R2 absorption: add a one-line note in §4.2 prose: *"Slug derivation algorithm shared with §6.9 doc-section hierarchical-ID slug derivation; rule is identical."* or equivalent cross-ref.

### 2.6 Attack 6 — YAGNI rulings (REFUTED)

**Premise**: external-ontology-integration-at-ingest DEFERRED past MVP — does any other 5.x or DROP_6 obligation implicitly require external_refs to be more than consumer-curated metadata?

**Evidence**: OWNERSHIP_CONTRACT row 48 names 5.6 as owner of `external_refs` + concept-node shape. Cross-ref from 5.3 (concept-extraction populates identity-lane fields). 5.3's §4.11 LLM-driven concept extraction flow (SPEC.md line 571-582) emits edges with `algo_provenance=llm-concept-extraction@<model-id>@<prompt-version>` — does NOT depend on external_refs values. Cross-artifact join semantics (§4.10) use `slug` as join key (per PLAN AC 1), explicitly NOT external_refs. No downstream drop in 5.x or DROP_6+ requires Hylla to FETCH from Wikidata/DBPedia/etc.

**Trace**: scan all 5.x sub-drop scope rows in OWNERSHIP_CONTRACT — none introduce a path requiring external_refs ↔ ontology fetch. DROP_6+ Go code drops are clean-slate from SPEC; SPEC explicitly defers ontology integration past MVP.

**Conclusion**: YAGNI ruling on external ontology integration is safe; no implicit cross-drop dependency violates the deferral. The other three YAGNI rulings (algorithm defaults, ConceptAlias predicates, DGraph namespace details) are similarly clean — defer to specified later drops.

### 2.7 Attack 7 — Library choice / contention (REFUTED)

**Premise**: stdlib sync.RWMutex-guarded Go map for algoregistry may not service the throughput targets §1.1.17 names.

**Evidence**: §1.1.17 throughput targets (SPEC.md line 42) — first-ingest 100k LOC ≤10 min on 16-core; parallel ≥50× serial baseline; lock-across-LLM-call-or-DB-call forbidden. Algoregistry use pattern: (a) startup-time registration via `init()` for ~10-50 algorithm entries; (b) per-edge lookup by `(name, semver)` returning entry or `ErrAlgoNotFound`. Lookup is in-memory map read; sub-microsecond per call; 16-core concurrent reads against sync.RWMutex with no writes are fully parallel (RLock holds are non-exclusive). No path holds the registry lock across an LLM call or DB call — lookup returns immediately, caller proceeds.

**Trace**: contention scenario — 16 cores doing 100k edge enrichments, each doing one registry lookup = 1.6M lookups in ~600s = ~2.6K lookups/sec/core. sync.RWMutex RLock handles >100M ops/sec; trivially within budget.

**Conclusion**: stdlib choice fits the throughput target with substantial margin. Notes §6 commit is safe.

### 2.8 Attack 8 — Forward-pointer hygiene (subsumed by Attack 5b)

See Counterexample 5b — three §7.X stale "future algo-registry SPEC-revision drop" forward-pointers AND one §3.1.3 line 273 already enumerated by AC 12.

### 2.9 Attack 9 — Edge-level vs node-level algo provenance (REFUTED)

**Premise**: AC 6 claims edge-level `algo_provenance` differs from node-level `enrichment_algo_provenance`; is the node-level predicate actually established?

**Evidence**: SPEC.md §4.1.1 lines 442-447 declare the 5 sibling top-level scalar predicates including `enrichment_algo_provenance: string @index(hash) .` on node level. SPEC.md §4.1 line 430 declares edge-level `algo_provenance` as the algorithm that COMPUTED the edge. Distinct subjects, distinct predicates, both grounded in committed SPEC.

**Trace**: AC 6 verifies the distinction is preserved in §4.3.3 prose. The distinction is real and pre-existing; planner's claim is not invented.

**Conclusion**: AC 6 is verifiable against current SPEC; not a falsification finding.

### 2.10 Attack 10 — Replay semantics rigor (REFUTED)

**Premise**: PLAN Notes §1 §1.1.19 framing — *"an algo-entry without replay path MUST declare `replayable: false`; no silent unreplayable entries"* — may be unenforceable without a registry-time validation hook the builder is not asked to commit.

**Evidence**: PLAN Notes §6 lines 137-142 specifies algoregistry implementation contract — DROP_8 implements the Go interface; registration via `init()` side-effect. SPEC-level commitments (PLAN Notes §6 line 142): *"§4.3.3 names the BEHAVIOR CONTRACT (registration, lookup, version lifecycle, replay flag); DROP_8 names the Go interface shape."* The enforcement hook lives in DROP_8 (Go code drop), not in SPEC. SPEC declares the invariant; DROP_8 enforces. Standard SPEC-vs-implementation split.

**Trace**: builder authors §1.1.19 (if pinned) as a declarative invariant on registry entries. DROP_8 builder writes the validation hook in the registry init path. SPEC's role is naming the rule, not running the validator.

**Conclusion**: SPEC-level declarative + DROP_8-level enforcement is the correct planner discipline. Attack rejected; planner framing is sound.

---

## 3. Unmitigated counterexamples summary

| ID | Attack | Severity | Affected ACs | Resolution path |
|---|---|---|---|---|
| 5a | §4.1 `metadata` vs §4.3.3 `algo_metadata` reconciliation gap | MAJOR | AC 5, AC 6 | Add explicit AC on §4.1 line 432 fate; planner R2 absorption |
| 5b | §7.4/§7.6/§7.7 stale "future algo-registry SPEC-revision drop" forward-pointers | MAJOR | AC 12 (one site catches; three uncaught) | Add AC 13 enumerating §7.X sites OR route to 5b retroactive |
| 5c | §4.10 reframe — §4.8/§4.12/§4.13 still reference `concept_id` as join key | MAJOR | AC 1, AC 8 | Pick `slug` vs `concept_id` semantics; add AC covering §4.8 / §4.12 / §4.13 |
| 2 | §3.8 §-prefix style inconsistency vs §3.6/§3.7 sibling convention | MINOR | AC 9 | Build-time consistency call; builder follows §3.6/§3.7 form |
| 4 | AC 5 verbatim-but-thin under-authoring risk | MINOR | AC 5 | Add depth-of-coverage rubric to AC 5 / AC 8 / AC 9 |
| 5d | §6.9 doc-section slug-derivation duplication without cross-ref | MINOR | AC 2 | Add §6.9 cross-ref note in §4.2 slug prose |

**3 MAJOR / 3 MINOR — all unmitigated.**

---

## 4. Recommended Phase 3 discussion topics

1. **Counterexample 5a (algo_metadata reconciliation)**: pick a §4.1 line 432 fate — rename to `algo_metadata`, retain `metadata` distinct, or coexist with explicit semantics.
2. **Counterexample 5b (stale §7.X forward-pointers)**: in-scope cleanup via new AC 13 OR route to 5b retroactive (pattern parity with §3.1.3 row 78-79 cleanups).
3. **Counterexample 5c (§4.10 reframe semantics)**: pick `slug` vs `concept_id` semantics — additive alias, full rename, or partial sync — and enumerate the sibling §4.X updates required.
4. **Minor 4 (AC 5 depth)**: add a depth-of-coverage rubric to ACs 5 / 8 / 9 to defend against degenerate verbatim satisfaction.
5. **Minor 5d (§6.9 cross-ref)**: add a one-line §6.9 cross-ref in §4.2 slug prose.
6. **Minor 2 (§-prefix style)**: optional; builder picks one.

---

## 5. Unknowns

- **Whether dev wants 5b retroactive vs in-scope absorption for counterexample 5b** — both are valid; 5b retroactive matches the §3.1.3 row 78-79 pattern; in-scope absorption keeps 5.6 closeout cleaner.
- **Whether `concept_id` is a rename target or a synonym for `slug`** (counterexample 5c) — needs dev call; affects §4.2 / §4.8 / §4.10 / §4.12 / §4.13 reframe scope.
- **Whether the planner's "builder decides §1.1.19" framing should be tightened** — orthogonal to the 6 counterexamples; current framing is defensible per Attack 3 + Attack 10 analysis.

---

## 6. Hylla Feedback

N/A — action item touched non-Go files only (SPEC.md + PLAN.md + OWNERSHIP_CONTRACT.md + POLYGLOT_GDD_DESIGN_NOTES.md are all markdown; Hylla is Go-only today).
