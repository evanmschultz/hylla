# DROP_5.6 — PLAN QA FALSIFICATION ROUND 4

**Verdict:** pass
**Round:** 4
**Reviewer role:** plan-QA falsification
**Date:** 2026-05-15

---

## Summary

R4 planner absorbed R3's "rg-not-Read" counterexample by running exhaustive rg searches and emitting a Notes §7 certificate documenting both rg result counts AND per-line classifications. This round independently re-runs the load-bearing rg verifications and attacks the R4 absorptions. All 9 R4-specific attacks land in REFUTED or EXHAUSTED states. No unmitigated counterexamples.

**Counterexample count:** 0 (severity ranges: 0 unmitigated, 0 mitigated).
**Verdict:** PASS — R4 plan is ready for builder.

---

## Load-Bearing Attack — Independent rg Verification

Per the orchestrator's appendix, attack #1 is load-bearing: if independent rg counts do not match the planner's Notes §7 certificate, R4 fails on fabricated evidence.

### Verification 1: `rg "SPEC-revision drop" SPEC.md`

Reviewer ran the command independently against the current SPEC.md state. Result:

| Line | Site (planner classification) | Independently verified? |
|---|---|---|
| :245 | GDD-primitives SPEC-revision drop (excluded from AC 12) | YES — confirms unrelated |
| :255 | §3.1.3 sub-axis registry table | YES — algo-registry |
| :273 | §3.1.3 trust behavioral rules | YES — algo-registry |
| :315 | §3.1.15 `models.<algo_id>` cascade keypath (R4 addition) | YES — algo-registry |
| :1229 | §7.2 Per-algo cap (distinct DROP_29+ target) | YES — algo-registry |
| :1266 | §7.4 cross-artifact concept-edge resolution | YES — algo-registry |
| :1289 | §7.6 algorithm registry entries clause | YES — algo-registry |
| :1299 | §7.6 ownership (`output_mode`) | YES — algo-registry |
| :1303 | §7.7 `model_keypath` shape | YES — algo-registry |
| :1315 | §7.7 `model_keypath` ownership scope | YES — algo-registry |

**Total: 10 matches.** Planner's count matches reviewer's count exactly. Line numbers match exactly. The 9-algo-registry + 1-GDD-primitives split is verified.

### Verification 2: `rg "concept_id" SPEC.md`

| Line | Planner classification | Reviewer verification |
|---|---|---|
| :466 | FIELD/PREDICATE — `- \`concept_id\` — stable identifier.` (§4.2 bullet) | CONFIRMED — read SPEC.md:466 |
| :501 | FIELD/PREDICATE — §4.2.1 `concept.Concept` enumeration | CONFIRMED — read SPEC.md:501 |
| :542 | PROSE-SYNONYM — `parent_concept_ids` field name (§4.8) | CONFIRMED — read SPEC.md:542 |
| :543 | PROSE-SYNONYM — `children_concept_ids` field name (§4.8) | CONFIRMED — read SPEC.md:543 |
| :556 | PROSE-SYNONYM — "use the SAME `concept_id`" (§4.10) | CONFIRMED — read SPEC.md:556 |
| :558 | PROSE-SYNONYM — "traverse by `concept_id`; the concept becomes the JOIN KEY" (§4.10) | CONFIRMED — read SPEC.md:558 |
| :591 | PROSE-SYNONYM — "return shared `concept_id`s" (§4.12) | CONFIRMED — read SPEC.md:591 |
| :606 | PROSE-SYNONYM — "same `concept_id` across multiple artifact graphs" (§4.13) | CONFIRMED — read SPEC.md:606 |

**Total: 8 matches.** Planner's count matches reviewer's count exactly. Line numbers match exactly. The 2-field/predicate + 6-prose-synonym split is verified.

**Conclusion of load-bearing attack #1:** Notes §7 rg certificate is genuine, accurate, and complete. The R3-falsification-driven asymmetry pattern (Read-survey misses sites; rg catches them) is broken in R4. The planner now uses rg as the authoritative tool for site enumeration and documents the certificate so future QA can audit.

---

## Attacks Attempted

### Attack 1 — rg-result fabrication (LOAD-BEARING)

**Status:** REFUTED.

**Reasoning:** Independent rg execution produced exactly 10 matches for `"SPEC-revision drop"` (matching planner's 9+1 split) and exactly 8 matches for `"concept_id"` (matching planner's 2+6 split). All line numbers in Notes §7 match independent verification. No fabrication.

### Attack 2 — Adjacent phrase variant search (paraphrased stale-pointers)

**Status:** EXHAUSTED, no counterexample found.

**Reasoning:** Reviewer ran the following paraphrase variants against SPEC.md:

- `rg -i "future drop"` → 1 hit at :32 ("per-spawn dynamic-schema MCP service-layer drop"). NOT algo-registry-adjacent (about dynamic-schema MCP).
- `rg -i "later spec"` → 0 hits.
- `rg "TBD"` → 1 hit at :1519 ("dev to choose"; naming convention). NOT algo-registry-adjacent.
- `rg -i "to be defined"` → 0 hits.
- `rg -i "will be specified"` → 0 hits.
- `rg -i "forthcoming"` → 3 hits at :245, :255, :273 (all already in the 10 enumerated; :245 is GDD-primitives, excluded from AC 12 correctly).
- `rg -in "deferred to|defer to"` → 0 hits.

No paraphrased algo-registry stale-pointer exists outside the 9 enumerated sites. The certificate's enumeration is exhaustive.

### Attack 3 — `concept_id` per-line classification audit

**Status:** REFUTED.

**Reasoning:** Reviewer read SPEC.md lines 466, 501, 542, 543, 556, 558, 591, 606 directly:

- :466 is `- \`concept_id\` — stable identifier.` in §4.2 predicate bulleted list (genuine field/predicate enumeration). FIELD/PREDICATE classification correct.
- :501 is the `concept.Concept` type-family entry literally enumerating `concept_id`. FIELD/PREDICATE classification correct.
- :542 is `- \`parent_concept_ids\` — list (DAG, not strict tree).` — compound field name in §4.8 predicate list. Note: this is technically a FIELD name (`parent_concept_ids`, a SEPARATE field from `concept_id`), not a prose use of bare `concept_id`. The planner labels this PROSE-SYNONYM-COMPOUND. The substring `concept_id` is part of the larger compound field name `parent_concept_ids`. Since the field name `parent_concept_ids` is preserved (not renamed to `parent_slug` per AC 8 synonym rule), the classification is operationally correct — this site needs NO rewrite at the substring level. PROSE-SYNONYM classification is acceptable in context (and the AC 8 7-point checklist explicitly preserves these field names as point (d)).
- :543 same reasoning as :542 — `children_concept_ids` compound field name preserved.
- :556 — "All three artifact graphs use the SAME `concept_id` — Hylla's concept registry assigns canonical IDs". §4.10 prose. PROSE-SYNONYM correct.
- :558 — "Cross-graph queries traverse by `concept_id`; the concept becomes the JOIN KEY". §4.10 prose. PROSE-SYNONYM correct.
- :591 — "concept-coverage query across all 3 artifact graphs, return shared `concept_id`s". §4.12 use case prose. PROSE-SYNONYM correct.
- :606 — "Cross-graph concept join (§4.10) — same `concept_id` across multiple artifact graphs". §4.13 distinguisher prose. PROSE-SYNONYM correct.

All 8 classifications verified. No miscoding.

### Attack 4 — Other identity-field rename collisions

**Status:** EXHAUSTED, no counterexample found.

**Reasoning:** Reviewer ran:

- `rg "concept-id" SPEC.md` → 0 hits (no hyphenated variant).
- `rg "concept\.id" SPEC.md` → 0 hits (no dotted variant).
- `rg "ConceptID|conceptID|conceptId" SPEC.md` → 0 hits (no CamelCase variants).
- `rg "concept" SPEC.md | rg -i "\bid\b"` → 1 hit at :1089 (`concept:<slug>` in an ID format example — already uses `slug`).

No alternative identity-field spellings exist that would collide with the §4.10 `slug` reframe. The planner's targeting of `concept_id` is the complete renaming surface.

### Attack 5 — Type-family-entry siblings reference concept fields

**Status:** REFUTED.

**Reasoning:** Reviewer read SPEC.md §4.2.1 in full (:471–:508). The `doc.*` and `paper.*` type-family entries are STUB entries that do NOT enumerate concept-node fields. Only the `concept.Concept` entry at :501 enumerates concept-node fields. Furthermore, :475 says: "All `doc.*` / `concept.*` / `paper.*` types share the universal predicate set from §4.1 + §4.1.1 + §4.2" — meaning all types inherit §4.2 predicates by reference. Since AC 2 mandates the §4.2 :466 bullet replacement, the inherit-by-reference mechanism propagates the change to `doc.*` and `paper.*` automatically. Only :501 needs explicit update because it literally enumerates field names. R4's targeting of :501 (and ONLY :501) for explicit update is correct.

### Attack 6 — AC 12 row 8 (:1229) replacement target re-attack

**Status:** REFUTED.

**Reasoning:** Reviewer read SPEC.md:1229 directly. Wording: "Default values + per-algo overrides are defined in the algorithm registry per §4.3; exact defaults are registry-owned (a future algo-registry SPEC-revision drop specifies them)."

The wording has two parts:

1. "defined in the algorithm registry per §4.3" — the REGISTRY CONTRACT (5.6 owns).
2. "exact defaults are registry-owned (a future algo-registry SPEC-revision drop specifies them)" — the EXACT VALUES (DROP_29+ algorithm-shipping drops own).

R4's framing distinguishes "registry contract" (5.6 = §4.3) from "algorithm defaults" (DROP_29+). This is the correct read of the wording. The phrase "exact defaults are registry-owned" means defaults live IN registry entries, which are populated by future algorithm-shipping drops, not by 5.6. The R4 plan correctly defers this site to DROP_29+ while routing other 8 sites to §4.3/§4.3.3. The distinct-target framing is sound.

### Attack 7 — Notes §7 certificate completeness

**Status:** REFUTED.

**Reasoning:** Reviewer read PLAN.md Notes §7 (lines 166–191) directly. The certificate documents:

- MANDATE 1 result count: 10 matches.
- MANDATE 1 site list with line numbers and section context for all 10.
- MANDATE 1 exclusion of :245 with reason (GDD-primitives, not 5.6 scope).
- MANDATE 2 result count: 8 matches.
- MANDATE 2 per-line classification (FIELD/PREDICATE vs PROSE-SYNONYM) with section anchoring for all 8.
- Post-build expected state for both mandates.

Audit-completeness check: future QA can re-run both rg commands and compare counts + line lists against the certificate. Certificate is complete and auditable.

### Attack 8 — R3 → R4 widening regressions

**Status:** REFUTED.

**Reasoning:** Reviewer verified each widened AC retained its prior-round content:

- **AC 12 :1229 distinct DROP_29+ framing (R3 addition):** PRESENT in R4 plan line 99 — "Rewrite to defer to algorithm-shipping drops (DROP_29+): per-algo concurrency cap defaults are NOT 5.6 scope; §4.3 specifies the registry contract within which defaults live, but exact defaults are owned by algorithm-shipping drops (DROP_29+)."
- **AC 2 §6.9 by-reference framing (R3 addition):** PRESENT in R4 plan line 82 — "derivation prose CROSS-REFS §6.9 by reference (e.g., 'derived per §6.9 hierarchical-ID slug generation algorithm') — does NOT re-list normalization rules inline."
- **AC 8 6-point checklist (R2 content) widened to 7-point (R4 addition):** PRESENT in R4 plan line 88 — points (a) through (g) enumerated. Point (g) is the R4 addition for §4.2.1 :501. Points (a)-(f) match R3 plan content (R3 had (a) through (f) covering :466 + §4.10 synonym statement + §4.8/§4.12/§4.13 preserved field names).
- **AC 2 §4.2 REPLACE wording (R2 content):** PRESENT in R4 plan line 82 — "REPLACEMENT for the existing `concept_id` bullet at SPEC.md:466 (the `concept_id` bullet does NOT remain as a separate predicate entry after the build)".
- **AC 13 :432 AMEND wording (R2 content widened R3):** PRESENT in R4 plan line 110 — full AMEND wording for `metadata` field with rewrite text retained.

No widening regression. All prior-round content preserved alongside R4 additions.

### Attack 9 — Single-droplet sizing re-attack with widened scope

**Status:** REFUTED (with NOTE).

**Reasoning:** The single droplet now touches the following SPEC.md sites:

- §1.1 (add §1.1.18 invariant)
- §3.1.3 sub-axis table (:255 stale-pointer fix)
- §3.1.3 behavioral rules (:273 stale-pointer fix)
- §3.1.15 L5 cascade row (:304 area shadow-graph pointer + :315 cascade keypath stale-pointer)
- §3.8 NEW section (shadow-graph implementation strategy)
- §4.1 (:432 AMEND `metadata` field wording + clarifying sentence)
- §4.2 (:466 REPLACE `concept_id` with `slug` + add `external_refs` + extend `aliases` framing)
- §4.2.1 (:501 type-family entry update)
- §4.3 (expand 9-line stub to full §4.3.1+§4.3.2+§4.3.3 deep detail)
- §4.10 (full hybrid canonical-ID mechanism + synonym statement)
- §7.2 (:1229 DROP_29+ deferral rewrite)
- §7.4 (:1266 stale-pointer fix)
- §7.6 (:1289 + :1299 stale-pointer fix)
- §7.7 (:1303 + :1315 stale-pointer fix)

Total ~15 distinct edit sites in one file. LOC estimate: §4.3 expansion (50–80 lines net), §3.8 NEW (25–40 lines), §4.10 full mechanism (20–30 lines), §1.1.18 (5–8 lines), §4.2 :466 replacement + 2 new bullets (10–15 lines), §4.2.1 :501 update (1 line), §4.1 :432 amendment (2–3 lines), 9 stale-pointer rewrites (~1–2 lines each = 10–20 lines). Total net: ~125–200 LOC, within the cascade soft ceiling of ~200 LOC for atomic droplets. File count is 1 (well under the ≤3 limit).

**Counterexample risk:** builder context loss across 15 sites is real. However, every site has an explicit pre/post wording mandate or precise behavioral content requirement, and AC 12's table acts as a checklist (post-build `rg` re-run validates 9-site completion). The plan structure scaffolds against context-loss through:
- Explicit line-number navigation aids per site.
- AC 12 table format with stale wording pattern + replacement target per row.
- Post-build `rg` re-run instructions to confirm zero remaining stale-pointer matches.
- The 7-point checklist in AC 8 covers `concept_id` rename completeness.
- Notes §7 certificate provides reviewer-friendly audit trail.

**Verdict on atomicity:** at the edge of the soft ceiling, but with sufficient scaffolding that the single-builder-round risk is acceptable. No unmitigated counterexample. NOTE flagged for orchestrator: if builder R1 stalls or produces incomplete coverage, consider splitting at R2 into (a) §1.1+§3.8+§3.1.15 shadow-and-cascade-row group and (b) §4.X concept+algo-registry group, with the 9 stale-pointer fixes assigned to whichever group resolves them most coherently.

---

## Unknowns

None blocking. Builder discretion items already noted in plan:
- §1.1.19 algorithm-registry-replay invariant pinning (planner recommends; builder decides at SPEC-authoring time per Notes §1).

---

## Verdict

**Verdict:** pass
**Round:** 4
**Counterexamples:** 0 (0 unmitigated, 0 mitigated)
**Independent rg counts:** SPEC-revision drop = 10 (matches planner); concept_id = 8 (matches planner)
**Remaining Unknowns:** none blocking

R4 plan is ready for builder. The R3-falsification-driven asymmetry pattern (Read misses sites; rg catches them) is genuinely broken — the planner now uses rg as the authoritative tool, documents the certificate, and AC 8 + AC 12 both reference rg-verified exhaustive enumeration. No further plan-QA round is warranted on this plan structure.

## Hylla Feedback

N/A — action item touched non-Go files only (SPEC.md, PLAN.md, falsification MD output).
