# DROP_5.3 — Plan QA Falsification (Round 4)

Adversarial review of the R3 fix-pass for DROP_5.3 (PLAN R3 + R3-fix-pass 2026-05-14) PLUS deep stale-content sweep across the coordination doc set per dev directive "NOTHING missed / NO old or misleading context."

Round 4. Charter (from spawn prompt):

1. F-R3-1 fix attacks — OWNERSHIP_CONTRACT §7 line 157.
2. F-R3-2 fix attacks — OWNERSHIP_CONTRACT §1 row 38 + POLYGLOT_GDD_DESIGN_NOTES Part XII.3 row 799.
3. Coverage-pattern attacks — sweep for OTHER places where the R2/R3 narrow scope missed the same stale-concept gap.
4. New gaps — anything else surfacing under dev directive "NOTHING missed."

---

## Evidence sources read

- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (full — all 181 lines)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md` (full)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md` (key sections — §4, §13, §14, §15)
- `POLYGLOT_GDD_DESIGN_NOTES.md` — Part XII.3 (lines 790-820), Part XVIII (lines 1331-1410), Part XIX (lines 1414-1432)
- `REFINEMENTS.md` — visibility classifier roadmap section (lines 31-42)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/FILE_UPDATE_TRACKER.md` (full)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN_QA_FALSIFICATION_R3.md` + `PLAN_QA_PROOF_R3.md`
- Repo-wide `rg` sweeps for: `enrichment_metadata`, `enrichment_metadata.`, `visibility`, `5 sibling top-level`, `algo_metadata`, `5 sibling top-level @index'd predicates`

---

## Verdict: FAIL — 3 confirmed counterexamples (2 MEDIUM, 1 LOW); 4 fix-attacks REFUTED

The dev directive "NOTHING missed / NO old or misleading context" is again partially violated. R3 absorbed F-R3-1 + F-R3-2 with **narrow scope** (only the two specific lines named in those findings), but the SAME stale-concept patterns persist in OTHER coordination-doc lines that R3 did not sweep.

**Critical pattern recurring across R2 → R3 → R4**: every fix-pass continues to land narrowly-scoped fixes (one or two specific lines named in the finding) rather than running a doc-wide sweep for the SAME stale-concept pattern. This is the same coverage-gap pattern F-R3-1 surfaced against F-R2-4, which the R3 fix-pass repeated against F-R3-1 itself and F-R3-2.

| ID | Severity | Issue |
|---|---|---|
| **F-R4-1** | MEDIUM | OWNERSHIP_CONTRACT.md §6 line 144 still carries STALE "5 tuple sub-axis additions (3 concurrency + 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution)" — visibility tuple sub-axes were DROPPED from MVP. Directly contradicts line 115 (same doc) which correctly says "NO visibility sub-axes — simplified away" |
| **F-R4-2** | MEDIUM | OWNERSHIP_CONTRACT.md §1 line 47 says "5.3 (`algo_metadata` field references registry entries)" — describes the WRONG field. Per post-R3 LOCK, the registry-pointer node-level field is `enrichment_algo_provenance`, not `algo_metadata`. Line 47 directly contradicts line 38 (same doc) which correctly identifies `enrichment_algo_provenance` as the STRING POINTER to registry |
| **F-R4-3** | LOW | F-R3-2 fix's narrow scope left 3 additional sites with the same "5 sibling top-level @index'd predicates" imprecision: PLAN.md line 21, SKETCH.md line 17, POLYGLOT_GDD_DESIGN_NOTES.md line 1432 |

| Refuted attacks | Outcome |
|---|---|
| F-R4-RA — `enrichment_metadata.<field>` dotted-pattern sweep beyond F-R3-1 fix | REFUTED — no remaining occurrences outside research/QA artifacts |
| F-R4-RB — `visibility` MVP-classifier sweep beyond F-R3-1 fix | PARTIALLY REFUTED (one MEDIUM finding raised as F-R4-1; otherwise sweep clean) |
| F-R4-RC — F-R3-1 fix line 157 introduces new contradictions | REFUTED — line 157 wording is internally consistent; the "do NOT carry forward as an `@index` example" trailing clause is mildly under-scoped but the leading "`visibility` (classifier) was DROPPED from MVP" carries the unambiguous truth |
| F-R4-RD — F-R3-2 fix wording introduces new ambiguity on its target lines | REFUTED — OWNERSHIP_CONTRACT row 38 + POLYGLOT_GDD_DESIGN_NOTES line 799 new wording is precise |

---

## F-R4-1 — OWNERSHIP_CONTRACT.md §6 line 144 carries STALE "5 tuple sub-axis additions (3 concurrency + 2 visibility)" — visibility tuple sub-axes DROPPED from MVP (CONFIRMED, MEDIUM)

**Attack:** F-R3-1 confirmed OWNERSHIP_CONTRACT.md §7 line 157 carried a stale `visibility` reference. Per dev directive "NO old or misleading context" sweep the rest of the same doc for OTHER stale `visibility` references that R3 fix-pass narrow scope missed.

**Counterexample (verbatim quote, file:line):** `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` line 144:

```
**The 5.7 SKETCH author's prompt** carries the directive: "*Your job is to author the §1.1.17 invariant + §7 execution model + 5 tuple sub-axis additions (3 concurrency + 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution), AND to extend this OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring. Future sub-drops anchor to your SPEC additions; you cannot retroactively change the invariant text without dev approval.*"
```

The phrase "5 tuple sub-axis additions (3 concurrency + 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution)" is STALE per dev simplification 2026-05-12.

**Direct contradiction within the same doc:** OWNERSHIP_CONTRACT.md line 115 (just 29 lines above) says (verbatim quote, file:line):

```
- DROP_5b (SPEC-revision absorbing ... 5.2's §3.1.3 tuple table (cross-ref to 5.7's concurrency sub-axes; NO visibility sub-axes — simplified away), ...
```

Line 115's "NO visibility sub-axes — simplified away" is the CORRECT current position. Line 144's "2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution" is the PRE-simplification (out-of-date) position.

**Cross-verification — visibility tuple sub-axis DROPPED:**

- `POLYGLOT_GDD_DESIGN_NOTES.md` line 1342: `"**NO** public/internal classifier in MVP. **NO** visibility node-level field. **NO** visibility tuple sub-axis. **NO** ingest-mode CLI args. **NO** LLM-driven anything at ingest time."`
- `OWNERSHIP_CONTRACT.md` line 56: `"5.2 (LANDED) | NO new visibility-specific tuple sub-axis in MVP"`
- `OWNERSHIP_CONTRACT.md` line 100: `"visibility 3-vs-2 + ingest-mode arg taxonomy resolved by dev simplification simultaneously. All prior open questions closed."`

All confirm visibility tuple sub-axes were DROPPED. Line 144's "2 visibility" is stale.

**Why F-R3-1's narrow scope missed it:** F-R3-1 swept for `visibility` references in OWNERSHIP_CONTRACT §7 line 157 ONLY — it did not extend the sweep to §6 (cross-ref discipline addendum) which carries the 5.7 SKETCH author's prompt directive. The 5.7 SKETCH author reading line 144 will be directed to author "2 visibility" tuple sub-axes that should not exist.

**Severity rationale:** MEDIUM not HIGH because (a) line 144 is a 5.7 SKETCH author prompt directive (future drop), not current-drop-blocking text; (b) the 5.7 SKETCH author at spawn time will also receive OWNERSHIP_CONTRACT line 115's "NO visibility sub-axes — simplified away" and Part XVIII.6 evidence — so a careful reader catches the contradiction. But the SAME load-bearing-canonical-coordination-doc has two flatly contradictory statements 29 lines apart. That is exactly the "old or misleading context" the dev directive forbids.

**Mitigation in doc set:** PARTIAL — line 115 of the same doc carries the correct position, but a reader who lands on line 144 first (because they're searching the 5.7 SKETCH author's prompt directive) will read the stale "2 visibility" first.

**Suggested fix:** Replace line 144 with (delete the "+ 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution" suffix):

```
**The 5.7 SKETCH author's prompt** carries the directive: "*Your job is to author the §1.1.17 invariant + §7 execution model + 3 concurrency-related tuple sub-axis additions (per OWNERSHIP_CONTRACT §1 `capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id` rows), AND to extend this OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring. NOTE: visibility tuple sub-axes were DROPPED from MVP per dev simplification 2026-05-12 — do NOT add them. Future sub-drops anchor to your SPEC additions; you cannot retroactively change the invariant text without dev approval.*"
```

Or a more surgical fix: delete "+ 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution" and update "5 tuple sub-axis additions (3 concurrency + 2 visibility ...)" → "3 tuple sub-axis additions (all concurrency-related ...)".

---

## F-R4-2 — OWNERSHIP_CONTRACT.md §1 line 47 contradicts line 38 — `algo_metadata` field is described as "references registry entries" but per post-R3 LOCK the registry-pointer node-level field is `enrichment_algo_provenance` (CONFIRMED, MEDIUM)

**Attack:** Sweep for OTHER places where the F-R2-4 / F-R3-1 conflation of node-level `enrichment_*` vs edge-level `algo_metadata` could persist undetected after R3 fix-pass narrow scope.

**Counterexample (verbatim quote, file:line):** `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` line 47:

```
| Algorithm registry deep detail (§4.3 — `internal/algoregistry/` shape + provenance lookup + version semantics + replay) | **5.6** | 5.2 (`algo_provenance_allowlist/denylist` format defined here, NOT in 5.2), 5.3 (`algo_metadata` field references registry entries) |
```

The clause "5.3 (`algo_metadata` field references registry entries)" claims `algo_metadata` is the field 5.3 uses to reference registry entries.

**Direct contradiction within the same doc:** OWNERSHIP_CONTRACT.md line 38 (just 9 lines above) says (verbatim quote, file:line):

```
| `enrichment_*` as 5 sibling top-level scalar predicates (§4.1.1 NEW; REPLACES R2's JSON-wrapper proposal) — ... | **5.3** | 5.6 (`enrichment_algo_provenance` is STRING POINTER to algo registry entry — 5.3 defines pointer field; 5.6 defines what it points to) |
```

Line 38 explicitly states the registry-pointer NODE-LEVEL field is `enrichment_algo_provenance`. Line 47 says it's `algo_metadata`. These two lines flatly disagree about which 5.3 field references the algo registry.

**Cross-verification — post-LOCK shape:**

- `SKETCH.md` line 97 (§4.2 Field semantics): `"enrichment_algo_provenance — string pointer to algorithm registry entry (5.6's §4.3). Queryable via eq(enrichment_algo_provenance, "<provenance-string>")."`
- `SKETCH.md` line 109 (§4.4 Distinction from edge-level `algo_metadata`): the edge-level `algo_metadata` is for algorithm parameters, NOT registry pointer.
- `POLYGLOT_GDD_DESIGN_NOTES.md` line 603 (Part IX.4): `algo_metadata` carries `{"embedder_model": "starcoder-1.3b", "threshold": 0.78}` — algorithm parameters, not registry-entry pointer.
- `POLYGLOT_GDD_DESIGN_NOTES.md` line 602 (Part IX.4): the registry-pointer field at the edge level is `algo_provenance` (string `<algo-name>@<semver>`), NOT `algo_metadata`.

So the CORRECT post-R3-LOCK position is:
- Node-level registry pointer = `enrichment_algo_provenance` (5.3 SKETCH §4.2 LOCK §14.3).
- Edge-level registry pointer = `algo_provenance` (Part IX.4 line 602).
- Edge-level algorithm parameters = `algo_metadata` (Part IX.4 line 603; SKETCH §4.4) — NOT a registry-entry reference field.

Line 47's "5.3 (`algo_metadata` field references registry entries)" describes the WRONG field. The closest correct phrasing would be "5.3 (`enrichment_algo_provenance` node-level field references registry entries; `algo_provenance` edge-level field also references registry entries)".

**Why F-R3-1 / F-R3-6 missed it:** F-R3-1 sweep was scoped to `enrichment_metadata` JSON-wrapper pattern + `visibility` references in OWNERSHIP_CONTRACT §7 line 157. F-R3-6 verified the F-R2-4 fix's design-notes Part XII.3 row 798/799 split. Neither sweep checked the algorithm-registry row (line 47) in §1 of OWNERSHIP_CONTRACT for the same edge-level vs node-level conflation. Same narrow-scope pattern that F-R3-1 itself surfaced against F-R2-4.

**Severity rationale:** MEDIUM not HIGH because (a) line 38 (same doc, 9 lines above) carries the correct identification; (b) any 5.6 SKETCH author reading line 47 will see the rest of the 5.6 ownership row context (line 47 is the "Cross-referenced from" column of the algo-registry row). But it's a direct internal contradiction in the same doc — exactly the "misleading context" the dev directive forbids. A 5.6 SKETCH author landing on line 47 first would author cross-ref docs assuming `algo_metadata` is the registry-pointer, which contradicts both 5.3's SKETCH §4 and Part IX.4 §4.3 of design notes.

**Mitigation in doc set:** PARTIAL — line 38 carries truth; lines 602-603 of design notes carry truth; SKETCH §4.4 carries truth. But line 47 itself flatly contradicts them.

**Suggested fix:** Replace line 47's "5.3 (`algo_metadata` field references registry entries)" with "5.3 (`enrichment_algo_provenance` node-level field is a STRING POINTER to algo registry entry — see OWNERSHIP_CONTRACT §1 row 38 LOCK §14.3; edge-level `algo_provenance` field on `depends_on` edges per design notes Part IX.4)".

Or a more surgical fix: change `algo_metadata` → `enrichment_algo_provenance` (single-token replacement). But the edge-level `algo_provenance` also points to the registry, so the full fix should name both.

---

## F-R4-3 — F-R3-2 fix's narrow scope left 3 additional sites with the same "5 sibling top-level @index'd predicates" imprecision (CONFIRMED, LOW)

**Attack:** F-R3-2 fix was scoped to OWNERSHIP_CONTRACT row 38 + POLYGLOT_GDD_DESIGN_NOTES line 799 only. Sweep the rest of the coordination-doc set for the same imprecise "5 sibling top-level @index'd predicates" summary phrase (which implies all 5 carry `@index`, but only 3 of 5 do).

**Counterexamples:**

**Site 1 — `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md` line 21** (verbatim):

```
- **§4.1.1 NEW** — `enrichment_*` as 5 sibling top-level `@index`'d predicates (NOT a JSON wrapper).
```

PLAN.md TOC bullet. Same imprecision: "5 sibling top-level `@index`'d predicates" reads as universal. Truth at PLAN.md lines 80-82 lists the schema with only 3 of 5 carrying `@index`. Distance between summary and truth: ~60 lines.

**Site 2 — `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md` line 17** (verbatim):

```
- **§4.1.1 NEW** — `enrichment_metadata` as 5 sibling top-level `@index`'d predicates (NOT JSON sub-field wrapper).
```

SKETCH.md TOC bullet. Same imprecision. Truth at SKETCH.md §4.2 lines 96-101 with explicit "Non-indexed" tags on `enrichment_last_reviewed_at` + `enrichment_review_pass`. Distance: ~80 lines.

(Bonus stale: SKETCH.md line 17 still uses `enrichment_metadata` as the section-header label, but SKETCH.md §4 line 77 confirms the canonical naming is `enrichment_*` flat sibling predicates with NO `enrichment_metadata` predicate. The SKETCH section header naming is the SPEC §4.1.1 sub-section name choice — that's a builder-Phase-4 question, not a R4 finding. Noted not raised.)

**Site 3 — `POLYGLOT_GDD_DESIGN_NOTES.md` line 1432** (verbatim):

```
- **`enrichment_metadata` JSON-blob shape is REJECTED** — see SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4. Instead: 5 sibling top-level scalar predicates with `@index` (`enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)`, `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int`). Matches current Hylla's queryable-scalar pattern.
```

Part XIX.0 banner. Summary phrase "5 sibling top-level scalar predicates with `@index`" reads as universal. The per-predicate enumeration in parentheses immediately following shows only 3 of 5 have `@index`, so mitigation is co-located here (unlike PLAN/SKETCH where summary is ~60-80 lines from truth). Lowest severity of the 3 sites.

**Why F-R3-2 narrow scope missed them:** F-R3-2 fix landed at OWNERSHIP_CONTRACT row 38 + POLYGLOT_GDD_DESIGN_NOTES Part XII.3 row 799 only. The fix-pass did NOT run a doc-wide sweep for the same imprecise summary phrase elsewhere. Same narrow-scope pattern that F-R3-1 surfaced against F-R2-4 AND that F-R4-1 + F-R4-2 surface again against R3 fix-pass.

**Severity rationale:** LOW because (a) every site has per-predicate enumeration nearby (within 80 lines) that carries the precise truth, (b) the imprecision is cosmetic-precision-drift not a wrong-semantic claim. But the fact that this same imprecision pattern persists in 3 more sites after R3 fix-pass is the load-bearing signal: the fix-pass-narrow-scope pattern is RECURRING and the dev directive is not being met.

**Mitigation in doc set:** PARTIAL — per-predicate enumeration nearby; readable carefully. But the directive is "NO old or misleading context."

**Suggested fix:** Apply the same wording shape from the F-R3-2 fix verbatim at all 3 sites:
- PLAN.md line 21 + SKETCH.md line 17: "5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed)".
- POLYGLOT_GDD_DESIGN_NOTES line 1432: change "5 sibling top-level scalar predicates with `@index`" → "5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed)".

Mechanical 3-line edit across 3 files.

---

## F-R4-RA — `enrichment_metadata.<field>` dotted-pattern sweep outside R3 fix scope (REFUTED — no remaining stale sites)

**Attack:** F-R3-1 fix removed `enrichment_metadata.review_due` from OWNERSHIP_CONTRACT line 157. Sweep coordination docs for OTHER `enrichment_metadata.<field>` dotted-sub-field patterns that R3 fix-pass narrow scope might have missed.

**Trace:** `rg -n "enrichment_metadata\." workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md SKETCH.md OWNERSHIP_CONTRACT.md POLYGLOT_GDD_DESIGN_NOTES.md SPEC.md` returns:

```
workflow/.../DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md:157:- **`@index` decorations on hot query paths** — e.g. `enrichment_review_due: ...
```

Only match outside QA/research artifacts is line 157 ITSELF — which is the corrected wording referencing the OLD pattern only as historical context: "REPLACES R2's `enrichment_metadata.review_due` JSON-wrapper sub-field". That's the intentional R3 fix wording, not a stale leftover.

**Mitigation:** REFUTED — `enrichment_metadata.<field>` dotted pattern is correctly swept from all canonical coordination docs by R3 fix-pass + prior R2 fix-pass landings.

---

## F-R4-RB — `visibility` MVP-classifier sweep beyond R3 fix scope (PARTIALLY REFUTED — one MEDIUM finding raised as F-R4-1; otherwise clean)

**Attack:** F-R3-1 fix removed `visibility` MVP-classifier reference from OWNERSHIP_CONTRACT line 157. Sweep coordination docs for OTHER `visibility` references that incorrectly treat the classifier as in-MVP-scope.

**Trace:** `rg -n "visibility" workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md POLYGLOT_GDD_DESIGN_NOTES.md` returns:

| File:line | Context | Verdict |
|---|---|---|
| OWNERSHIP_CONTRACT.md:56 | "5.2 (LANDED) | NO new visibility-specific tuple sub-axis in MVP" | CORRECT |
| OWNERSHIP_CONTRACT.md:71 | "current `code.Block` baked with Go-specific `visibility`, `build_goos`, ..." | CORRECT — refers to current Hylla schema-field, not MVP classifier |
| OWNERSHIP_CONTRACT.md:100 | "visibility 3-vs-2 + ingest-mode arg taxonomy resolved by dev simplification simultaneously" | CORRECT — resolution-history rollup (allowed per memory `feedback_plan_docs_living_only` exception for closeout context) |
| OWNERSHIP_CONTRACT.md:102 | "prior open questions about visibility tuple sub-axis 3-vs-2 + ingest-mode CLI arg taxonomy RESOLVED" | CORRECT — resolution-history continuation |
| OWNERSHIP_CONTRACT.md:115 | "NO visibility sub-axes — simplified away" | CORRECT |
| OWNERSHIP_CONTRACT.md:144 | "5 tuple sub-axis additions (3 concurrency + 2 visibility ...)" | **STALE — F-R4-1** |
| OWNERSHIP_CONTRACT.md:157 | "NOTE: `visibility` (classifier) was DROPPED from MVP" | CORRECT (R3 fix landed) |
| POLYGLOT_GDD_DESIGN_NOTES.md:1333 | "Revised 2026-05-12 — dropped prior classifier-pipeline + visibility-node-field + visibility-tuple-sub-axis content" | CORRECT |
| POLYGLOT_GDD_DESIGN_NOTES.md:1342 | "**NO** public/internal classifier in MVP. **NO** visibility node-level field. **NO** visibility tuple sub-axis." | CORRECT |
| POLYGLOT_GDD_DESIGN_NOTES.md:1410 | "existing tuple sub-axes from 5.2 (no new visibility-specific sub-axis)." | CORRECT |
| REFINEMENTS.md:39 | "Visibility classifier (if Hylla-org \"context7-like info\" surface demands it) — pre-2026-05-12 design considered classifier-pipeline ... post-MVP add-on" | CORRECT — properly scoped to post-MVP |

**Mitigation:** PARTIALLY REFUTED. One stale site at OWNERSHIP_CONTRACT.md line 144 raised separately as F-R4-1. Otherwise the sweep is clean.

---

## F-R4-RC — F-R3-1 fix line 157 introduces new contradictions (REFUTED)

**Attack:** F-R3-1 fix replaced stale `enrichment_metadata.review_due` + `visibility` (5.3) with new wording. Verify new wording doesn't introduce contradictions:
1. New `enrichment_review_due: bool @index(bool)` example — matches SKETCH §4.1 schema declaration.
2. New `enrichment_algo_provenance: string @index(hash)` example — matches SKETCH §4.1.
3. Trailing "do NOT carry forward as an `@index` example" — somewhat narrowly scoped.

**Trace:**

- SKETCH.md line 86: `enrichment_algo_provenance: string @index(hash) .` — matches line 157 (drops the trailing `.` but DGraph schema syntax is irrelevant for an inline doc reference; semantic match).
- SKETCH.md line 88: `enrichment_review_due: bool @index(bool) .` — matches line 157.
- Line 157 trailing "do NOT carry forward as an `@index` example" is mildly under-scoped — could be read as "don't use as @index example, but other uses OK" rather than "don't use, period." BUT the leading "`visibility` (classifier) was DROPPED from MVP per dev simplification 2026-05-12" carries the unambiguous truth. A reader would not author a non-@index `visibility` reference under §7 DQL discipline mandate because the entire bullet is about `@index` examples.

**Mitigation:** REFUTED — F-R3-1 fix wording is internally consistent. The minor "do NOT carry forward as an `@index` example" narrow-scoping could theoretically allow non-@index visibility references but practically a §7 reader knows the entire bullet's about @index examples; not a counterexample.

---

## F-R4-RD — F-R3-2 fix wording introduces new ambiguity on the two target lines (REFUTED)

**Attack:** F-R3-2 fix replaced "5 sibling top-level @index'd predicates" with "5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed)" at OWNERSHIP_CONTRACT row 38 + POLYGLOT_GDD_DESIGN_NOTES row 799. Verify the new wording is precise.

**Trace:**

OWNERSHIP_CONTRACT.md line 38 post-fix verbatim:
```
**3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed** — date arithmetic + counter comparisons happen client-side.
```

POLYGLOT_GDD_DESIGN_NOTES.md line 799 post-fix verbatim:
```
3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed (client-side comparison).
```

Both lines explicitly count "3 of 5" + "2 (datetime + int counter)" — unambiguous, matches SKETCH §4.2 field-semantic enumeration verbatim. Reader cannot mis-parse.

**Mitigation:** REFUTED — F-R3-2 fix wording on its scoped target lines is precise. The remaining narrow-scope coverage gap (3 additional sites with the same OLD imprecise summary phrase) is raised separately as F-R4-3.

---

## Verdict summary

**FAIL — Round 4** with 3 confirmed counterexamples (2 MEDIUM, 1 LOW). The doc set has not yet converged.

### Substantive findings

| ID | Severity | Issue | Mitigation status |
|---|---|---|---|
| F-R4-1 | MEDIUM | OWNERSHIP_CONTRACT.md §6 line 144 carries stale "2 visibility" tuple-sub-axis reference in 5.7 SKETCH author's prompt directive; directly contradicts line 115 of the same doc | No mitigation; line 144 needs inline edit per suggested fix |
| F-R4-2 | MEDIUM | OWNERSHIP_CONTRACT.md §1 line 47 says `algo_metadata` is 5.3's registry-pointer field; this contradicts line 38 (same doc) which correctly identifies `enrichment_algo_provenance` as the node-level pointer; conflates edge-level algorithm-parameters with node-level registry-pointer | No mitigation; line 47 needs inline edit per suggested fix |
| F-R4-3 | LOW | F-R3-2 fix's narrow scope (OWNERSHIP_CONTRACT row 38 + design notes line 799) left 3 additional sites with the same imprecise summary phrase: PLAN.md line 21, SKETCH.md line 17, design notes line 1432 | Partial via per-predicate enumeration nearby; cosmetic-precision improvement available |

### Refuted

| ID | Outcome |
|---|---|
| F-R4-RA | REFUTED — `enrichment_metadata.<field>` dotted pattern correctly swept; only remaining occurrence is the R3 fix's intentional historical reference |
| F-R4-RB | PARTIALLY REFUTED — one stale `visibility` site raised as F-R4-1; otherwise sweep clean |
| F-R4-RC | REFUTED — F-R3-1 fix wording is internally consistent |
| F-R4-RD | REFUTED — F-R3-2 fix wording on its scoped target lines is precise |

### Recurring pattern alarm

Three rounds in a row, the fix-pass has landed narrow-scope (only the specific lines named in findings) rather than running a doc-wide sweep for the same stale-concept pattern:

- **R2 → R3 transition**: F-R2-4 fix scoped to design notes Part XII.3 row 798. Stale `enrichment_metadata.review_due` + `visibility` references persisted in OWNERSHIP_CONTRACT §7 line 157 — surfaced as F-R3-1 (HIGH).
- **R3 → R4 transition**: F-R3-1 fix scoped to OWNERSHIP_CONTRACT §7 line 157. Stale `visibility` reference persists in OWNERSHIP_CONTRACT §6 line 144 — surfaced as F-R4-1 (MEDIUM). Stale `algo_metadata` registry-pointer conflation persists at OWNERSHIP_CONTRACT §1 line 47 — surfaced as F-R4-2 (MEDIUM). Stale "5 sibling top-level @index'd predicates" summary phrase persists in 3 additional sites — surfaced as F-R4-3 (LOW).

**Recommended convergence action:** the R4 fix-pass MUST run an exhaustive doc-wide sweep for ALL stale-concept patterns surfaced across R1-R4, not just the 3 specific lines named in F-R4-1/F-R4-2/F-R4-3. Sweep targets:

1. `visibility` references — verify each one is either (a) about current Hylla schema-field at line 71, (b) historical resolution-context at lines 100, 102, (c) explicitly DROPPED-from-MVP at lines 56, 115, 144 (post-fix), 157, or (d) post-MVP REFINEMENTS scope.
2. `enrichment_metadata` JSON-wrapper / dotted-sub-field pattern — verify each occurrence is either (a) historical R2-superseded context (with explicit "REPLACES R2's" framing) or (b) SKETCH section-header naming (builder-Phase-4 question, not stale).
3. `algo_metadata` references — verify each clearly distinguishes edge-level parameters (Part IX.4 line 603) from node-level registry pointer `enrichment_algo_provenance` (SKETCH §4.2).
4. "5 sibling top-level [@index'd|scalar|...] predicates" summary phrase — verify each occurrence is precise about which 3 carry `@index` and which 2 don't OR has per-predicate enumeration co-located within 5 lines.

After this exhaustive sweep, R5 plan-QA should converge to empty-findings if dev directive "NOTHING missed" is to be met.

### Recommended next action

Orchestrator absorbs F-R4-1 + F-R4-2 + F-R4-3 as orch-direct edits (3 mechanical inline fixes across OWNERSHIP_CONTRACT + PLAN + SKETCH + design notes). After fix-pass, re-spawn R5 QA twins for the convergence check.

Both F-R4-1 + F-R4-2 are out-of-scope-for-builder (they're canonical coordination-doc hygiene, not SPEC.md content). F-R4-3 is out-of-scope-for-builder for the same reason.

---

## Hylla Feedback

N/A — plan-QA touched non-Go files only (PLAN.md, SKETCH.md, OWNERSHIP_CONTRACT.md, POLYGLOT_GDD_DESIGN_NOTES.md, REFINEMENTS.md, RESEARCH/FILE_UPDATE_TRACKER.md, PLAN_QA_*_R3.md). Hylla MCP is Go-only today; per memory `feedback_hylla_feedback_rebuild_only` — N/A is the correct entry when no MCP queries were run.
