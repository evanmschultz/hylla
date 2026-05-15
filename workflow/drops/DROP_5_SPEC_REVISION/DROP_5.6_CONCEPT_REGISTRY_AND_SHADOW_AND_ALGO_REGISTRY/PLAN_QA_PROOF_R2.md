# DROP_5.6 — Plan-QA proof review (round 2)

**Verdict:** pass
**Round:** 2
**Reviewer mode:** proof discipline — every claim grounded in current-state evidence (Read of R2 PLAN.md + SPEC.md at the 7 cited line sites + §6.9 + §4.1).
**Scope:** R2 absorption audit of dev-accepted R1 findings (majors 5a/5b/5c + minors 3.1/3.2/3.3 + proof advisory A3). Single-droplet markdown-only sub-drop; no global sweep.

R2 absorbs all dev-accepted R1 findings cleanly. AC count went 12 → 14 (additions: 13, 14). ACs widened: 2, 5, 8, 9, 12. R1-PASSED ACs 1, 3, 4, 6, 7, 10, 11 preserved unchanged. Every R2 widening or addition is yes/no-verifiable against post-build SPEC.md, every line citation in AC 12 resolves to actual stale wording, and AC 8's synonym statement is quoted verbatim in a form QA can grep.

---

## Grounded checks (each backed by an actual Read of R2 PLAN.md + SPEC.md)

### A. AC 12 — 7-site table accuracy (R1 5b absorption)

Each cited SPEC.md line was Read and confirmed to carry the stale forward-pointer wording AC 12's table claims:

| AC 12 row | SPEC.md line | Verified content present at that line | Stale wording present? |
|---|---|---|---|
| ~255 | 255 | `\| trust \| trust.algo_provenance_allowlist \| ... entry format defined in a forthcoming algo-registry SPEC-revision drop \|` | yes — "forthcoming algo-registry SPEC-revision drop" |
| ~273 | 273 | "Entry format is defined in a forthcoming algo-registry SPEC-revision drop; ..." | yes — "forthcoming algo-registry SPEC-revision drop" |
| ~1266 | 1266 | "Cross-artifact concept-edge resolution (§4.10; deep semantics in a future algo-registry SPEC-revision drop) ..." | yes — "deep semantics in a future algo-registry SPEC-revision drop" |
| ~1289 | 1289 | "Algorithm registry entries (§4.3; deep detail in a future algo-registry SPEC-revision drop) carry an `output_mode` field ..." | yes — "deep detail in a future algo-registry SPEC-revision drop" |
| ~1299 | 1299 | "... The `output_mode` field shape in algo-entry records is owned by the algorithm registry (deep detail in a future algo-registry SPEC-revision drop)." | yes — "deep detail in a future algo-registry SPEC-revision drop" |
| ~1303 | 1303 | "... `model_keypath: string` field (field shape owned by the algorithm registry per §4.3; deep detail in a future algo-registry SPEC-revision drop). ..." | yes — "deep detail in a future algo-registry SPEC-revision drop" |
| ~1315 | 1315 | "... the algorithm registry (§4.3 algo-entry shape extension; a future algo-registry SPEC-revision drop specifies it)." | yes — "a future algo-registry SPEC-revision drop specifies it" |

Cross-ref target context-appropriateness check:

- Sites 255 + 273 are trust-sub-axis sites that ask "what entry format does `algo_provenance_allowlist` accept?" — AC 12 maps to `§4.3 committed format (<algo-name>@<semver> or human-curated)`. Correct: §4.3 is the format-commit site.
- Site 1266 is §7.4 cross-artifact concept-edge resolution — AC 12 maps to `§4.3 / §4.10 deep semantics`. Correct: §4.10 carries the cross-graph concept join key; §4.3 carries the algorithm-registry deep semantics; both are relevant to the §7.4 sentence.
- Site 1289 is §7.6's general algorithm-registry entries reference (not specifically `output_mode` ownership; that is site 1299). AC 12 maps to `§4.3 deep detail`. Correct: the generic §7.6 entries reference is satisfied by §4.3 alone.
- Sites 1299 + 1303 + 1315 are `output_mode` and `model_keypath` field-shape ownership sites. AC 12 maps to `§4.3 / §4.3.3`. Correct: §4.3.3 is the specific algo-entry storage shape sub-section the planner committed to author; routing field-shape sites to §4.3.3 (the most-specific cross-ref per "Builder picks the most-specific cross-ref per site context") is the right precision.

All 7 line citations are genuine; all 7 replacement cross-refs are context-appropriate. **Pass.**

### B. AC 13 — `algo_metadata` vs §4.1 `metadata` coexistence rule (R1 5a absorption)

R2 AC 13 (PLAN.md:106) reads: "§4.1 area (near line 432 in pre-build SPEC state) carries a clarifying sentence that distinguishes `metadata` (the generic open key/value annotation bag) from `algo_metadata` (algorithm-specific structured params per §4.3.3); AND §4.3.3 prose explicitly states both fields coexist on cross-artifact edges. Neither field replaces or renames the other."

Verifiability check: QA reads post-build SPEC.md and runs three discrete yes/no checks:

1. §4.1 area (near line 432) contains a new sentence cross-referencing §4.3.3 — yes/no.
2. §4.3.3 prose explicitly states both fields coexist — yes/no.
3. §4.1's `metadata` field entry is NOT removed (SPEC.md:432 in pre-build state confirms `metadata` is the existing generic bag); QA confirms it survives — yes/no.

All three are yes/no-verifiable. AC 13 names BOTH locations (§4.1 + §4.3.3) explicitly — a builder cannot satisfy AC 13 by stating the coexistence in only one of the two sites. **Pass.**

Grounding confirmation: SPEC.md:432 was Read; current content is "`metadata` — open key/value bag for algorithm-specific or human-curated annotation." This is the generic free-form bag AC 13 says must remain. The R1 5a falsification's concern (proposed `algo_metadata` field on edges would shadow the existing `metadata` field — silent rename / replacement risk) is correctly absorbed by AC 13 forcing both sites to declare coexistence.

### C. AC 14 — per-artifact informational mention (R1 proof A3 absorption)

R2 AC 14 (PLAN.md:107) reads: "§4.3 prose contains a one-sentence informational mention that algorithm registrations may be per-artifact-scoped (a per-graph `[graphs.<key>]` section at L3 can override the default registry entry for that graph). Full per-artifact mechanism is deferred to DROP_8."

Over-delivery catch check: AC 14 specifies "one-sentence informational mention" AND "confirms it does NOT attempt to specify the full per-artifact mechanism." This is a two-sided constraint:

- Under-delivery (no mention): caught by the first clause ("one-sentence informational mention").
- Over-delivery (writes a §4.3.4 sub-section or commits override-resolution rules): caught by the second clause ("does NOT attempt to specify the full per-artifact mechanism. Full per-artifact mechanism is deferred to DROP_8").

A QA reviewer reading post-build SPEC.md can yes/no-verify both: count sentences (≥1); check for sub-section depth or rule prose that would constitute mechanism specification. **Pass.**

Coverage path against the R1 A3 advisory: A3 flagged that the planner had moved the per-artifact informational mention into PLAN.md droplet scope item 3 (PLAN.md:65) but had NOT created an AC to anchor the verification. R2 AC 14 fills the AC anchor. The droplet scope sentence on PLAN.md:65 is preserved verbatim ("**Per-artifact scoping (informational):** algorithm registrations may be per-artifact-scoped — a per-graph `[graphs.<key>]` section at L3 can override the default registry entry for that graph. Full per-artifact mechanism is deferred to DROP_8; §4.3 prose carries a one-sentence informational mention of this scoping capability.") and AC 14 now binds builder delivery to that line.

### D. AC 8 — synonym statement unambiguous (R1 5c absorption)

R2 AC 8 (PLAN.md:88) reads:

> "**Synonym clarification required:** §4.10 text must contain an explicit synonym statement: 'The term `concept_id` throughout this SPEC refers to a concept's `slug` — they are synonymous. `slug` is the URL-safe canonical form derived from the human-readable concept name; `concept_id` and `slug` carry identical semantics in cross-artifact join contexts.' Existing `concept_id` references in §4.8 (`parent_concept_ids`, `children_concept_ids`), §4.12, and §4.13 are NOT renamed — they are valid field-name and prose uses of the same identity; the synonym statement makes their semantics coherent with `slug`. QA verifies the explicit synonym statement appears in §4.10 and that NO rename of `concept_id` was attempted in §4.8 / §4.12 / §4.13."

Verifiability checks:

1. Synonym statement appears verbatim in §4.10 — yes/no-grepable. The planner quoted the EXACT prose AC 8 requires; QA can string-match the leading clause "The term `concept_id` throughout this SPEC refers to a concept's `slug` — they are synonymous."
2. No rename in §4.8 — QA reads §4.8's `parent_concept_ids` / `children_concept_ids` fields and confirms field names unchanged.
3. No rename in §4.12 — QA reads §4.12 and confirms `concept_id` prose unchanged.
4. No rename in §4.13 — QA reads §4.13 and confirms `concept_id` prose unchanged.

The R1 5c falsification (single global rename of `concept_id` → `slug` would silently break §4.8 ID-prefix discipline + §4.12/§4.13 field semantics + downstream consumer expectations) is correctly absorbed: the AC explicitly forbids rename AND requires the synonym statement. Single-coherent solution; no split-personality between rename-some-sites + synonym-others. **Pass.**

### E. AC 2 — §6.9 cross-ref grounding (R1 minor 3.3 absorption)

R2 AC 2 (PLAN.md:82) reads: "§4.2 concept-node shape carries `slug` field with deterministic-derivation rule + immutability cross-ref to §1.1.18 + cross-ref to §6.9 noting that §4.2 concept-slug derivation applies the same normalization algorithm as §6.9 doc-section slug derivation (both: lowercase + spaces→hyphens + non-alphanumeric stripped)."

Grounding check against SPEC.md:1131-1141 (§6.9 Hierarchical-ID generation):

- SPEC.md:1135 says: "**Format**: `<artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>`"
- SPEC.md:1139 says: "**Slug derivation**: deterministic from heading title. `## Quick Start` → `quick-start` (lowercase, spaces → hyphens, non-alphanumeric stripped, leading/trailing hyphens removed)."

§6.9 DOES carry the doc-section slug-derivation rule, and its content matches the planner's claim of the shared normalization algorithm (lowercase + spaces→hyphens + non-alphanumeric stripped). The R1 3.3 concern (drift risk if §4.2 and §6.9 carry independent slug-derivation prose without cross-ref) is absorbed: AC 2 forces §4.2 to cross-ref §6.9 noting the same normalization rule. **Pass.**

Minor note: §6.9 prose ALSO carries "leading/trailing hyphens removed" — a fourth normalization rule the planner did not call out in the AC's parenthetical (which lists only 3 rules: lowercase + spaces→hyphens + non-alphanumeric stripped). This is not a blocker — the cross-ref AC is satisfied by §4.2 pointing AT §6.9 (single source of truth); the parenthetical in AC 2 is an illustrative summary, not the canonical enumeration. Builder writing §4.2 prose should defer to §6.9's full rule (cross-ref by reference, not by re-quoting). Captured as Informational F1 below.

### F. AC 5 — depth rubric concreteness (R1 minor 3.2 absorption)

R2 AC 5 (PLAN.md:85) reads:

> "**Depth rubric:** each of §4.3.1, §4.3.2, §4.3.3 must include substantive coverage of ALL planner-named items — §4.3.1 covers all 3 load-bearing reasons (per-domain customization; replaceable-algorithm independent evaluation; trust-tier filtering by `algo_provenance`); §4.3.2 covers all 3 `relation_kind` examples (concept-shared, analogous-to, documents-edge); §4.3.3 covers ALL of: edge-level fields (`algo_provenance`, `algo_metadata` with coexistence rule, `algo_confidence`), registry internals (init() registration, DROP_8 skeleton), version lifecycle (immutable history, deprecation flag, `deprecated_at`, `replacement_version`), replay semantics (`replayable: false` requirement for entries without replay path), `output_mode` field (enum values + N/A for non-LLM), `model_keypath` field (string, omit for non-LLM), per-artifact scoping informational mention. A degenerate one-sentence-per-item treatment does NOT satisfy this criterion."

Item count by sub-section:

- §4.3.1 — 3 enumerated load-bearing reasons.
- §4.3.2 — 3 enumerated `relation_kind` examples.
- §4.3.3 — 7 enumerated sub-categories (edge-level fields with 3 named sub-fields + coexistence rule; registry internals with 2 named items; version lifecycle with 4 named items; replay semantics with `replayable: false`; `output_mode` with enum+N/A; `model_keypath` with string+omit; per-artifact scoping mention).

Total: 13 named items across the three sub-sections. The closing degenerate-treatment clause ("A degenerate one-sentence-per-item treatment does NOT satisfy this criterion") gives QA an explicit gate to reject a 13-bullet one-line-each pass. Rubric is concrete enough to catch the degenerate failure mode the R1 3.2 minor surfaced. **Pass.**

### G. AC 9 — heading style verbatim (R1 minor 3.1 absorption)

R2 AC 9 (PLAN.md:89) reads: "The heading MUST follow the §3.6/§3.7 sibling style (no leading `§` at the section level): `### 3.8 Shadow-graph implementation strategy`."

The exact heading form is given in backticks: `### 3.8 Shadow-graph implementation strategy`. No leading `§`. No bracketing prose ambiguity. QA can grep-match the exact line in post-build SPEC.md.

The R1 3.1 minor (advisory A2 in PLAN_QA_PROOF.md:112-118) asked the planner to commit a heading shape consistent with existing §3.X siblings rather than paraphrase. R2 AC 9 quotes the exact heading. **Pass.**

### H. AC numbering integrity

R2 PLAN.md acceptance criteria list (PLAN.md:79-107) runs:

1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14

Sequential, no duplicates, no gaps. AC count = 14, matching the pre-flight context's stated "AC count: 12 → 14" + "ACs added: 13, 14."

Notes §2 cross-cut audit (PLAN.md:120-134) references ACs by number:

- Row 1 → AC 12 ✓
- Row 2 → AC 6 ✓
- Row 3 → AC 5 ✓
- Row 4 → AC 5 ✓
- Row 5 → ACs 9 + 11 ✓
- Row 6 → 5b routing (no AC reference) — N/A
- Row 7 → ACs 7 + 10 ✓
- Row 8 → AC 14 (informational mention AC) ✓
- Row 9 → AC 13 ✓
- Row 10 → AC 8 (widened) ✓
- Row 11 → AC 2 (widened) ✓

All cross-cut references resolve to existing AC numbers. No dangling AC reference. **Pass.**

### I. R1-PASSED ACs preserved (1, 3, 4, 6, 7, 10, 11)

R1 PLAN_QA_PROOF.md PASSED ACs 1, 3, 4, 6, 7, 10, 11 (the seven not widened in R2). Each was Read in R2 PLAN.md and confirmed substantively unchanged:

- **AC 1** (PLAN.md:81) — §1.1.18 invariant clause with slug immutability + external_refs-not-join-key + three falsifiable forms. Unchanged from R1.
- **AC 3** (PLAN.md:83) — §4.2 `external_refs` field with consumer-curated semantics + no-Hylla-fetch + `graph_edit.update_metadata` population note. Unchanged from R1.
- **AC 4** (PLAN.md:84) — §4.2 `aliases` field framing (backward-compat list + `kind=ConceptAlias` graph-node pattern). Unchanged from R1.
- **AC 6** (PLAN.md:86) — edge-level algo fields vs node-level `enrichment_*` predicates distinction. Unchanged from R1.
- **AC 7** (PLAN.md:87) — §4.3 §1.1.17 / §7 cross-ref for algorithm registry invocation. Unchanged from R1.
- **AC 10** (PLAN.md:90) — §3.8 §1.1.17 / §7 cross-refs for shadow create/merge/delete. Unchanged from R1.
- **AC 11** (PLAN.md:91) — §3.1.15 L5 table forward-pointer update from `§3.X` to `§3.8 Shadow-graph implementation strategy`. Unchanged from R1.

All seven R1-PASSED ACs are present and unchanged in R2. No silent mutation. **Pass.**

---

## Informational notes (non-blocking)

### F1 (informational) — §6.9 has a fourth normalization rule beyond AC 2's parenthetical

AC 2's parenthetical names three normalization steps for §6.9's slug derivation (lowercase + spaces→hyphens + non-alphanumeric stripped). SPEC.md:1139 also includes "leading/trailing hyphens removed." Not a blocker: AC 2 forces §4.2 to cross-ref §6.9 as the canonical source, so any drift between §4.2's summary and §6.9's full rule resolves to §6.9. The builder writing §4.2 prose should defer to §6.9's full rule rather than re-state the parenthetical verbatim. Recommendation: builder picks "matches the §6.9 normalization algorithm" phrasing in §4.2 (rather than re-listing the rules), keeping §6.9 single-source-of-truth.

Severity: informational. Cross-ref discipline already absorbs the risk; this is a stylistic hint to the builder.

---

## Closing certificate

- **Premises:** every R1 dev-accepted finding must have a corresponding R2 AC carrying verifiable wording; every cited SPEC.md line must genuinely contain the claimed stale wording; AC numbering must run 1-14 with no gaps; R1-PASSED ACs must survive R2 unchanged; over-delivery / degenerate-delivery failure modes must be catchable yes/no.
- **Evidence:** R2 PLAN.md Read in full (PLAN.md:1-161); SPEC.md Read at lines 240-339, 425-475, 1125-1147, 1255-1316; R1 PLAN_QA_PROOF.md Read for change-tracking.
- **Trace or cases:** all 9 active-verification items from the orchestrator brief executed; AC 12 7-site table verified line-by-line; AC 13 coexistence rule verified against both §4.1 and §4.3.3; AC 14 over-delivery clause verified; AC 8 verbatim synonym quote verified; AC 2 §6.9 cross-ref grounded; AC 5 13-item rubric counted; AC 9 verbatim heading form confirmed; AC numbering integrity confirmed; all 7 R1-PASSED ACs confirmed unchanged.
- **Conclusion:** PASS. One informational note (F1) recommended for builder absorption; not a blocker.
- **Unknowns:** none. The dev-accepted R1 findings (5a / 5b / 5c / 3.1 / 3.2 / 3.3 / A3) are all absorbed; the dev-refuted R1 attacks are not re-litigated; the deferred items (per-artifact full mechanism → DROP_8; concept-extraction §4.11 cross-ref → 5b retroactive) are correctly routed in R2 Notes §2 + §4.

## Hylla Feedback

None — Hylla MCP was not used in this review (markdown-only verification of SPEC.md / PLAN.md / PLAN_QA_PROOF.md per project rule "Non-Go code: use Read, Grep, Glob, Bash directly. Hylla doesn't cover non-Go files."). N/A for this audit.
