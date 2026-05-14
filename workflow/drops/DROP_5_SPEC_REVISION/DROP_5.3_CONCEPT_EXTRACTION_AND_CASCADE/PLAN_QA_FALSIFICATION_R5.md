# DROP_5.3 — Plan QA Falsification (Round 5)

Adversarial review of the R4 fix-pass for DROP_5.3 (commit `aec0838` 2026-05-14 — "plan qa r4 + stream f llm-api research + 4 fixes") PLUS the BROADEST possible stale-content + sentinel-precision sweep across the full coordination doc set. Charter: break the R4 fix-pass OR confirm pattern-break convergence.

Round 5. Charter (from spawn prompt):

1. R4 fix-site attacks — verify each of the 4 R4 fixes is durably correct AND attack edge cases.
2. Broader pattern sweep — same patterns as R5 proof charter (visibility / enrichment_metadata / algo_metadata / Option B / 4-way deps / ta-MCP / closed scheme / Part XX(?) / 5-predicate wording / DROP_5.7 / bare workflow-version tokens) plus extra sentinel-precision + cross-ref-typo axes.
3. Cross-doc consistency — pairs that contradict on any of the 25 LOCKS or 8 dev decisions.
4. Forward-looking sentinel viability — would the A-bullet sentinels actually catch what they claim to catch when run against a hypothetical correct + a hypothetical wrong SPEC.md amendment?
5. Pattern-break test — if ZERO findings, the recurring narrow-scope-fix-pattern is broken. If findings, classify each as (a) regression from R4 fix-pass; (b) fresh gap; or (c) pattern persistence (same coverage-gap signature as R2→R3→R4).

---

## Evidence sources read (Round 5)

- `git log --oneline -25` + `git show --stat aec0838` + `git show aec0838 -- <coordination docs>` (R4 absorption diff verified — 4 fixes landed cleanly across OWNERSHIP_CONTRACT.md + POLYGLOT_GDD_DESIGN_NOTES.md + PLAN.md + SKETCH.md)
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (full — all 180 lines)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md` (full — 263 lines)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md` (full — 711 lines)
- `POLYGLOT_GDD_DESIGN_NOTES.md` — Part XII.3 (lines 788-820), Part XVIII (lines 1331-1410), Part XIX (lines 1414-1574), Part XX (lines 1577-1660)
- `REFINEMENTS.md` (full — 65 lines)
- `SPEC.md` lines 230-263 (current §3.1.3 tuple table — pre-amendment baseline that A27/A29 modify)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN_QA_FALSIFICATION_R4.md` + `PLAN_QA_PROOF_R4.md` for context
- Repo-wide `rg` sweeps for the R4 axis set + extra axes: `2 visibility`, `5 tuple sub-axis`, `3+2`, `5.3-C8`, `3-vs-2`, `algo_metadata`, `5 sibling top-level`, `visibility`, `enrichment_metadata`, `Option A/B`, `deps_project/deps_third_party/deps_package`, `closed.scheme`, `Part XX(?)`, `forthcoming`, `JSON-wrapper`, `ta-as-MCP`, `MCP-composition`, `DROP_5.7`, `DROP_5b`, `pool sizing`, `ready-queue`, `back-pressure`, `dispatch quota`, `Path A/B`, `UNKNOWN`

---

## Verdict: FAIL R5 — 3 confirmed counterexamples (all LOW); 9 attack families REFUTED

R4 absorption commit `aec0838` correctly landed all 4 prior-round findings (F-R4-1, F-R4-2, F-R4-3 across 3 sites). The stale-concept pattern (visibility / algo_metadata / 5-predicate imprecision) that drove R2 → R3 → R4 IS now broken — the broader sweep across 9 prior axes found ZERO stale-canonical residue.

However, R5's BROADER charter ("NOTHING missed") uncovered 3 fresh LOW-severity findings on a DIFFERENT axis — **sentinel-precision + cross-ref-typo within the PLAN A-bullets and SKETCH §13/§11 sentinel list**. These were NOT caught by R1-R4 falsification because the prior rounds were anchored on stale-concept content, not on sentinel-cross-ref hygiene.

### Pattern classification

- **NOT a regression from R4 fix-pass.** R4 absorption diff (`aec0838`) does NOT touch any of the 3 sites surfaced below; these were already present in the pre-R4 PLAN R2 + SKETCH R3 text.
- **NOT pattern persistence on the stale-concept axis.** The R5 sweep across all 9 R4-charter axes returned ZERO stale-canonical hits. The recurring stale-concept narrow-scope-fix pattern IS broken at R5.
- **Fresh gap on the sentinel-precision axis.** R1-R4 falsification anchored on stale-concept content; the sentinel-precision axis hadn't been swept exhaustively. R5 broader sweep surfaces 3 sentinel-precision / cross-ref-typo NITs.

| ID | Severity | Issue |
|---|---|---|
| **F-R5-1** | LOW | PLAN.md A29 sentinel-coverage gap — description requires "pending qualifier removed" from SPEC.md line 237 but the only sentinel listed (`grep -cE 'summary_policy\.doc_files' SPEC.md ≥ 2`) verifies presence-of-keypath only; nothing in A29 negatively verifies "pending" wording is gone. A29 differs from A27 (which DOES have a negative-sentinel `grep -E 'capability_tier.review_cadence.*Shape pending' SPEC.md returns 0`). |
| **F-R5-2** | LOW | SKETCH §11.4 line 439 cites the WRONG sentinel ID — claims "Sentinel §13.49 verifies" the no-scheduler/pool/back-pressure forbidden-content rule, but §13.49 is actually the "No bare 'forthcoming'" sentinel. The actual forbidden-scheduler-content sentinel is §13.44 (correctly cited by PLAN A31). SKETCH §11.4 → §13.49 mismatch is a fresh typo. |
| **F-R5-3** | LOW | SKETCH §13 sentinel list does NOT include §13.47.b — PLAN A33 cites `Sentinel §13.47 (primary)` + `Sentinel §13.47.b (tightened per plan-QA R2 F-R2-6)` — two sentinels — but SKETCH §13.47 only enumerates the primary. The tightened bare-workflow-version-token sentinel (`grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'`) is missing from the canonical SKETCH §13 list. PLAN-vs-SKETCH sentinel coverage drift introduced in PLAN R2 absorbing F-R2-6, never back-propagated to SKETCH. |

| Refuted attacks | Outcome |
|---|---|
| F-R5-RA — R4 fix-pass introduces new contradictions or regressions at the 4 fix sites | REFUTED — `git show aec0838` diff inspected per fix site; each fix is precise + matches the suggested R4 fix wording or is strictly more informative |
| F-R5-RB — `enrichment_metadata.<field>` dotted-pattern sweep beyond R4 fix | REFUTED — zero remaining occurrences in canonical coordination docs |
| F-R5-RC — `visibility` MVP-classifier sweep beyond R4 fix | REFUTED — all 11 `visibility` token sites correctly historical / DROPPED-flagged / distinct-concept (Go-symbol-visibility on `code.Block`) |
| F-R5-RD — `algo_metadata` registry-pointer conflation sweep beyond R4 fix | REFUTED — all 7 sites correctly distinguish edge-level (Part IX.4 algo params) from node-level (`enrichment_algo_provenance` STRING POINTER) |
| F-R5-RE — "5 sibling top-level @index'd predicates" imprecision sweep beyond R4 fix | REFUTED — 3 fixed sites verified; remaining `5 sibling top-level predicates` headings/labels carry per-predicate enumeration within ≤6 lines OR are concept-anchor headings |
| F-R5-RF — Option A/B framing + 4-way deps + closed-scheme + ta-as-MCP + Part XX(?) + forthcoming + DROP_5.7 stale-concept axes | REFUTED — every hit either historical (REPLACES-framing / NO-form / "correcting prior") or sentinel-discipline reference (deliberately mentions the OLD shape to forbid it) |
| F-R5-RG — A30 / A31 / A33 sentinel viability (do the regexes actually catch what they claim?) | REFUTED — sentinels are appropriately permissive but functional; minor description-vs-regex precision NITs (§6.3 boundary line claimed to match A31 doesn't actually trip the regex) are description-only artifacts that don't cause false-pass |
| F-R5-RH — Cascade-vocabulary attacks (cascade-tree shape, sibling-overlap-without-blockers, orphan-droplet, §4.4 plan-QA sweep) | REFUTED — single-droplet 5.3.1 with `blocked_by: 5.2 (done)` upstream; no siblings; no cycles; acceptance criteria A1-A38 are yes/no verifiable + compose into L1 outcome cleanly |
| F-R5-RI — A24 / A23 sentinel precision (trailing-dot in `node_language` schema decl; 15-of-22 doc.* type enumeration) | REFUTED — A24 sentinel intentionally permissive (matches `node_language: string @index(hash)` with or without trailing dot — schema syntax irrelevant for inline doc reference); A23 floor of ≥10 satisfied by SKETCH §5.1's 22-type list verbatim |

---

## F-R5-1 — PLAN.md A29 sentinel-coverage gap; description requires "pending" qualifier removed but no negative sentinel verifies it (CONFIRMED, LOW)

**Attack:** R5 charter calls out forward-looking sentinel attacks — when the builder runs PLAN A-bullets against SPEC.md in Phase 4, would each A-bullet's sentinel actually catch the intended failure case? Walk every A-bullet looking for description-vs-sentinel coverage mismatches.

**Counterexample (verbatim quotes, file:line):**

`workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md` line 177:

```
- **A29 — §3.1.3 table entry for `summary_policy.doc_files` updated: "pending" qualifier removed.** Sentinel: `grep -cE 'summary_policy\.doc_files' SPEC.md` returns ≥2 (§3.1.3 keypath + §1.2.4.5 rule definition — sentinel §13.39 overlap). The §3.1.3 table entry for `capability_tier.summary_policy.doc_files` had "Rule definition pending §1.2.4.5" note from DROP_5.2. The builder updates this: removes the "pending" qualifier, adds cross-ref to §1.2.4.5 ("Rule defined in §1.2.4.5"). Per SKETCH §9.3. Sources: SKETCH §9.3.
```

The DESCRIPTION says: "'pending' qualifier removed." The SENTINEL says: `grep -cE 'summary_policy\.doc_files' SPEC.md returns ≥2`. The sentinel verifies the keypath APPEARS in ≥2 places (table + rule definition); it does NOT verify the "pending" qualifier is REMOVED.

**Current SPEC.md baseline (file:line, verbatim):**

`SPEC.md` line 237:

```
| `capability_tier` | `capability_tier.summary_policy.doc_files` | enum: `summary_long_only` / `summary_all` / `concept_extraction_only` / `disabled` | `summary_long_only` | Rule definition pending §1.2.4.5 (forthcoming in a subsequent SPEC-revision drop). This drop registers the tuple keypath only. Cross-ref §1.2.4 when §1.2.4.5 lands. |
```

The current text carries `"Rule definition pending §1.2.4.5 (forthcoming in a subsequent SPEC-revision drop)"`.

**Counterexample scenario:** a builder modifies line 237 to add a new sentence ("Cross-ref §1.2.4.5") WITHOUT removing the "Rule definition pending §1.2.4.5 ... forthcoming ..." prefix. The result:

```
| ... | Rule definition pending §1.2.4.5 (forthcoming in a subsequent SPEC-revision drop). This drop registers the tuple keypath only. Cross-ref §1.2.4 when §1.2.4.5 lands. Cross-ref §1.2.4.5. |
```

Now run the sentinels:

- A29 sentinel: `grep -cE 'summary_policy\.doc_files' SPEC.md` → still returns ≥2 (keypath in §3.1.3 + new §1.2.4.5 rule body) → PASSES.
- A35 sentinel §13.49: `git diff HEAD SPEC.md | grep -cE '^\+.*forthcoming'` → the diff `+` line for the modified line 237 DOES contain "forthcoming" → returns ≥1 → FAILS (returns ≥1, not 0).

So A35 saves the case IF the builder makes the modification via `+/-` line-replacement that preserves "forthcoming." But if the builder modifies line 237 by ADDING a sentence WITHOUT removing the "forthcoming" text, the diff shows `-` of the OLD line and `+` of the NEW line; the `+` line still contains "forthcoming." A35 catches it.

But the SUBTLER case: the builder modifies line 237 by removing only "forthcoming in a subsequent SPEC-revision drop" but KEEPING the "pending §1.2.4.5" prefix. Result:

```
| ... | Rule definition pending §1.2.4.5. This drop registers the tuple keypath only. Cross-ref §1.2.4 when §1.2.4.5 lands. |
```

Now run sentinels:

- A29: `grep -cE 'summary_policy\.doc_files' SPEC.md ≥ 2` → PASSES.
- A35: `git diff | grep -cE '^\+.*forthcoming'` → the new `+` line does NOT contain "forthcoming" → returns 0 → PASSES.
- Both sentinels PASS even though "pending §1.2.4.5" remains — directly violating A29's description ("pending qualifier removed").

**Contrast with A27 (correctly designed):**

`PLAN.md` line 169:

```
- **A27 — §3.1.3 table row for `capability_tier.review_cadence` updated: "Shape pending" note removed.** Sentinel: `grep -E 'capability_tier.review_cadence.*Shape pending' SPEC.md` returns 0.
```

A27's sentinel `grep -E 'capability_tier.review_cadence.*Shape pending' SPEC.md returns 0` is a NEGATIVE sentinel — it directly verifies "Shape pending" is absent. A29 lacks the equivalent.

**Severity rationale:** LOW because (a) the description text is unambiguous ("pending qualifier removed"); builders read descriptions, not just sentinels; (b) A35's "forthcoming" sentinel partially covers the most common case (where "pending" and "forthcoming" co-occur in the original); (c) build-QA reads the full A-bullet including description. But it IS a description-vs-sentinel coverage gap that would let a non-conforming build pass the sentinel layer.

**Suggested fix:** add a negative sentinel parallel to A27's. Insert into A29:

```
A29 sentinel: `grep -cE 'summary_policy\.doc_files' SPEC.md` returns ≥2. Additional negative sentinel: `grep -cE 'summary_policy\.doc_files.*pending' SPEC.md` returns 0 (the "pending" qualifier MUST be removed from the §3.1.3 row per A29's description).
```

Mechanical 1-line addition to PLAN.md A29. Could land orch-direct.

---

## F-R5-2 — SKETCH §11.4 cites the WRONG sentinel ID (§13.49 instead of §13.44) (CONFIRMED, LOW)

**Attack:** R5 charter calls for cross-doc consistency attacks. Sweep SKETCH §11.4 prose for sentinel ID references and verify each cross-ref lands at the actual sentinel.

**Counterexample (verbatim quote, file:line):**

`workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md` line 439:

```
Strict: 5.3 SPEC text does NOT contain scheduler, pool, back-pressure, dispatch-quota content. Sentinel §13.49 verifies (≤2 lines total in `git diff` containing those substrings — the §6.3 boundary line + the §1.1.17 stub forward-pointer line).
```

The cited "Sentinel §13.49" is described as verifying the no-scheduler/pool/back-pressure/dispatch-quota rule with a `≤2 lines` count.

**Actual §13.49 verbatim (`SKETCH.md` line 519):**

```
- **§13.49** No bare "forthcoming": `git diff HEAD SPEC.md | grep -cE '^\+.*forthcoming'` returns 0.
```

§13.49 is the **forthcoming**-token sentinel — NOT the scheduler/pool/back-pressure forbidden-content sentinel. The §13.49 sentinel returns 0, not ≤2. It uses `forthcoming` as its regex, not the scheduler/pool/back-pressure/dispatch-quota alternation.

**Actual scheduler-content sentinel (`SKETCH.md` line 514):**

```
- **§13.44** §1.1.17 stub forbidden-content: `git diff HEAD SPEC.md | grep -cE '^\+.*(ready-queue scheduler|goroutine pool size|back-pressure semantics|dispatch quota)'` returns ≤2 (§6.3 boundary line + §1.1.17 stub forward-pointer line only).
```

§13.44 matches SKETCH §11.4's description verbatim: `≤2` count + scheduler/pool/back-pressure/dispatch-quota substrings + §6.3-boundary-line + §1.1.17-stub-line description.

**Cross-verification:** PLAN.md A31 (line 185) correctly cites §13.44:

```
- **A31 — §1.1.17 stub forbidden-content: no scheduler / pool / back-pressure prose beyond the forward-pointer line.** Sentinel §13.44: `git diff HEAD SPEC.md | grep -cE '^\+.*(ready-queue scheduler|goroutine pool size|back-pressure semantics|dispatch quota)'` returns ≤2 (the §6.3 boundary line + §1.1.17 stub forward-pointer line are the ONLY permissible lines containing these substrings).
```

PLAN A31 cites §13.44 (correct). SKETCH §11.4 cites §13.49 (incorrect — typo).

**Why prior rounds missed it:** R1-R4 plan-QA focused on stale-concept content (`enrichment_metadata.` / `visibility` / `algo_metadata` / `5 sibling top-level @index'd predicates`). Sentinel cross-ref typos within SKETCH prose was not anchored as an attack axis. R5's broader sweep catches it.

**Severity rationale:** LOW because (a) PLAN A31 carries the correct sentinel ID; build-QA reads PLAN A-bullets primarily for sentinel discipline, not SKETCH prose; (b) a builder consulting SKETCH §11.4 for "which sentinel verifies the no-scheduler rule" would land on §13.49 (forthcoming sentinel) which doesn't match SKETCH §11.4's description — but the discrepancy itself signals "this cross-ref is wrong" to a careful reader. NIT-level, not blocking.

**Suggested fix:** mechanical inline edit on SKETCH.md line 439. Change "Sentinel §13.49 verifies" → "Sentinel §13.44 verifies". One-character substitution (`9` → `4`).

---

## F-R5-3 — SKETCH §13 sentinel list does NOT enumerate §13.47.b; PLAN A33 references a sentinel that's missing from the canonical SKETCH list (CONFIRMED, LOW)

**Attack:** R5 charter calls for cross-doc consistency. Sweep PLAN A-bullets for every cited sentinel ID; verify each cited sentinel appears in the canonical SKETCH §13 list.

**Counterexample (verbatim quotes, file:line):**

`workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md` line 193 (A33):

```
- **A33 — No workflow drop-IDs or bare workflow-version tokens in 5.3 SPEC additions.** Sentinel §13.47 (primary): `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/)'` returns 0. Sentinel §13.47.b (tightened per plan-QA R2 F-R2-6): `git diff HEAD SPEC.md | grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'` returns 0 (catches bare `5.7`-style tokens NOT preceded by `§` or digit; allows legitimate §5.X anchor references and version strings like `v5.2.1`).
```

PLAN A33 cites TWO sentinels: §13.47 (primary) + §13.47.b (tightened).

**Actual SKETCH §13.47 (`SKETCH.md` line 517):**

```
- **§13.47** No workflow drop-IDs: `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/)'` returns 0. (Note: A24 regex `\b5\.[1-9]\b` previously caught §-anchor refs; refined to exclude `§5\.[1-9]` pattern.)
```

SKETCH §13.47 carries ONLY the primary sentinel. The tightened `§13.47.b` regex (`^\+.*[^§\d]\b5\.[1-7]\b`) is NOT enumerated in SKETCH §13. The note at the end ("refined to exclude `§5\.[1-9]` pattern") gestures at the refinement but doesn't actually carry the §13.47.b regex.

**Origin trace:**

- Plan-QA R2 F-R2-6 (per PLAN.md A33 cross-ref) surfaced the bare-workflow-version-token coverage gap in the original §13.47 regex.
- PLAN R2 absorbed the fix by introducing §13.47.b as a parallel tightened sentinel in PLAN.md A33.
- SKETCH §13.47 was NOT updated to enumerate §13.47.b at the same time — the back-propagation step was skipped.

**Why prior rounds missed it:** R1-R4 plan-QA focused on PLAN A-bullets compliance + stale-concept content. Cross-checking PLAN A-bullet sentinel citations against the canonical SKETCH §13 enumeration was not an explicit attack axis. R5's broader sweep catches the drift.

**Severity rationale:** LOW because (a) PLAN A33 carries §13.47.b's full regex inline; build-QA reading PLAN A33 sees both sentinels; (b) the SKETCH §13 list is the canonical sentinel catalog but build-QA primarily reads PLAN A-bullets; (c) the §13.47 note ("refined to exclude `§5\.[1-9]` pattern") gestures at the refinement, partially mitigating discoverability. NIT-level coverage drift, not blocking.

**Suggested fix:** mechanical 1-line addition to SKETCH §13 after line 517. Add:

```
- **§13.47.b** (tightened per plan-QA R2 F-R2-6): `git diff HEAD SPEC.md | grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'` returns 0 (catches bare `5.7`-style tokens NOT preceded by `§` or digit; allows legitimate §5.X anchor references and version strings like `v5.2.1`).
```

One-line insertion. Could land orch-direct.

---

## F-R5-RA — R4 fix-pass introduces new contradictions or regressions at the 4 fix sites (REFUTED)

**Attack:** Verify each of the 4 R4 fixes (per commit `aec0838`) is durably correct + does not introduce new contradictions:

1. F-R4-1 fix at OWNERSHIP_CONTRACT.md line 144 (visibility sub-axis removal from 5.7-SKETCH-author-prompt directive).
2. F-R4-2 fix at OWNERSHIP_CONTRACT.md line 47 (`algo_metadata` → `enrichment_algo_provenance` registry-pointer correction).
3. F-R4-3 fix at POLYGLOT_GDD_DESIGN_NOTES.md line 1432 ("5 sibling top-level scalar predicates with `@index`" → "(3 with `@index` on hot query paths; 2 non-indexed)").
4. F-R4-3 fix at PLAN.md line 21 + SKETCH.md line 17 (same precision-phrasing applied).

**Trace:**

OWNERSHIP_CONTRACT.md line 144 post-fix (verbatim, current state):

```
**The 5.7 SKETCH author's prompt** carries the directive: "*Your job is to author the §1.1.17 invariant + §7 execution model + 3 concurrency tuple sub-axis additions (`capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id`; the visibility sub-axes were DROPPED from MVP per dev simplification 2026-05-12 — see §1 row + design notes Part XVIII.6 + SKETCH §15.13), AND to extend this OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring. Future sub-drops anchor to your SPEC additions; you cannot retroactively change the invariant text without dev approval.*"
```

The R4 fix replaced "5 tuple sub-axis additions (3 concurrency + 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution)" with "3 concurrency tuple sub-axis additions" + explicit DROPPED-MVP NOTE inline. The 3 concurrency sub-axis names (`capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id`) match OWNERSHIP_CONTRACT §1 row 36 verbatim. Cross-refs to §1 row + design notes Part XVIII.6 + SKETCH §15.13 all anchor to canonical-DROPPED positions. CLEAN.

OWNERSHIP_CONTRACT.md line 47 post-fix (verbatim):

```
| Algorithm registry deep detail (§4.3 — `internal/algoregistry/` shape + provenance lookup + version semantics + replay) | **5.6** | 5.2 (`algo_provenance_allowlist/denylist` format defined here, NOT in 5.2), 5.3 (`enrichment_algo_provenance` node-level scalar predicate per LOCK §14.3 references registry entries — distinct from edge-level `algo_metadata` per design notes Part IX.4) |
```

R4 fix replaced "5.3 (`algo_metadata` field references registry entries)" with "5.3 (`enrichment_algo_provenance` node-level scalar predicate per LOCK §14.3 references registry entries — distinct from edge-level `algo_metadata` per design notes Part IX.4)". Names the canonical node-level pointer + explicitly DISTINGUISHES the edge-level field. Matches the F-R4-2 suggested fix verbatim. CLEAN.

POLYGLOT_GDD_DESIGN_NOTES.md line 1432 post-fix (verbatim):

```
- **`enrichment_metadata` JSON-blob shape is REJECTED** — see SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4. Instead: 5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — `enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)` (indexed); `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int` (non-indexed — date arithmetic + counter comparisons client-side). Matches current Hylla's queryable-scalar pattern.
```

R4 fix replaced "5 sibling top-level scalar predicates with `@index`" with "5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed)" + REORGANIZED the per-predicate enumeration to group indexed-vs-non-indexed visually with parenthetical tags. STRICTLY MORE INFORMATIVE than the F-R4-3 baseline. CLEAN.

PLAN.md line 21 + SKETCH.md line 17 post-fix verified (both lines now say "5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — NOT a JSON wrapper" — precision phrasing applied per F-R4-3). CLEAN.

**Mitigation:** REFUTED — all 4 R4 fixes are durably correct; no new contradictions introduced.

---

## F-R5-RB — `enrichment_metadata.<field>` dotted-pattern sweep beyond R4 (REFUTED)

`rg -n "enrichment_metadata\." <coordination doc set>` returns:

```
workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md:157: ... REPLACES R2's `enrichment_metadata.review_due` JSON-wrapper sub-field ...
```

Only 1 hit — the F-R3-1 regression-prevention parenthetical (intentional historical reference). All other occurrences of the bare token `enrichment_metadata` (without dotted-sub-field) are concept-anchor labels (SKETCH §4 heading, group label, NO-form statement). REFUTED.

---

## F-R5-RC — `visibility` MVP-classifier sweep beyond R4 (REFUTED)

`rg -n "visibility" <coordination doc set>` returns 11 hits:

| File:line | Context | Verdict |
|---|---|---|
| POLYGLOT_GDD_DESIGN_NOTES.md:1333 | "dropped prior classifier-pipeline + visibility-node-field + visibility-tuple-sub-axis content" | revision banner — CORRECT historical |
| POLYGLOT_GDD_DESIGN_NOTES.md:1342 | "**NO** visibility node-level field. **NO** visibility tuple sub-axis." | explicit NO-form — CORRECT |
| POLYGLOT_GDD_DESIGN_NOTES.md:1410 | "no new visibility-specific sub-axis" | NO-new-axis — CORRECT |
| REFINEMENTS.md:54 | "current `code.Block` has `visibility`, `build_goos`, ..." | distinct concept (Go-symbol-visibility) — CORRECT |
| OWNERSHIP_CONTRACT.md:56 | "NO new visibility-specific tuple sub-axis in MVP" | NO-form — CORRECT |
| OWNERSHIP_CONTRACT.md:71 | "current `code.Block` baked with Go-specific `visibility`, ..." | distinct concept (Go-symbol-visibility) — CORRECT |
| OWNERSHIP_CONTRACT.md:100 | "visibility 3-vs-2 + ingest-mode arg taxonomy resolved by dev simplification" | resolution-history — CORRECT |
| OWNERSHIP_CONTRACT.md:102 | "prior open questions about visibility tuple sub-axis 3-vs-2 + ingest-mode CLI arg taxonomy RESOLVED" | resolution-history — CORRECT |
| OWNERSHIP_CONTRACT.md:115 | "NO visibility sub-axes — simplified away" | NO-form — CORRECT |
| OWNERSHIP_CONTRACT.md:144 | "the visibility sub-axes were DROPPED from MVP per dev simplification 2026-05-12" | DROPPED-flagged (R4 fix) — CORRECT |
| OWNERSHIP_CONTRACT.md:157 | "`visibility` (classifier) was DROPPED from MVP per dev simplification 2026-05-12" | DROPPED-flagged (R3 fix) — CORRECT |

REFUTED — every `visibility` site is properly historical / NO-form / DROPPED-flagged / distinct-concept.

---

## F-R5-RD — `algo_metadata` registry-pointer conflation sweep beyond R4 (REFUTED)

`rg -n "algo_metadata" <coordination doc set>` returns 7 hits:

| File:line | Context | Verdict |
|---|---|---|
| POLYGLOT_GDD_DESIGN_NOTES.md:603 | "`algo_metadata` (JSON object, optional): algorithm-specific parameters" (Part IX.4 edge-level) | edge-level — CORRECT |
| POLYGLOT_GDD_DESIGN_NOTES.md:798 | "Add edge-level `algo_metadata` JSON field ... (UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*)" | edge-level explicit — CORRECT |
| POLYGLOT_GDD_DESIGN_NOTES.md:799 | "REPLACES prior `algo_metadata` JSON-wrapper proposal for the node-level re-review-version-dimension role" | historical REPLACES — CORRECT |
| SKETCH.md:107 | "§4.4 Distinction from edge-level `algo_metadata`" | distinction heading — CORRECT |
| SKETCH.md:109 | "The edge-level `algo_metadata` field (design notes Part IX.4 ...) is a DISTINCT field" | distinction body — CORRECT |
| OWNERSHIP_CONTRACT.md:38 | "The edge-level `algo_metadata` (design notes Part IX.4) is DISTINCT" | distinction — CORRECT |
| OWNERSHIP_CONTRACT.md:47 | "distinct from edge-level `algo_metadata` per design notes Part IX.4" (R4 fix) | distinction (R4 fix) — CORRECT |

REFUTED — every `algo_metadata` site correctly distinguishes edge-level (Part IX.4 algo params) from node-level (`enrichment_algo_provenance` STRING POINTER).

---

## F-R5-RE — "5 sibling top-level @index'd predicates" imprecision sweep beyond R4 (REFUTED)

`rg -n "5 sibling top-level" <coordination doc set>` returns 10 hits. The 3 R4-fixed sites are verified above. The 7 remaining hits:

| File:line | Context | Verdict |
|---|---|---|
| POLYGLOT_GDD_DESIGN_NOTES.md:799 | "Add node-level `enrichment_*` as 5 sibling top-level scalar predicates per SKETCH R3 §4 + LOCK §14.3 (`enrichment_algo_provenance: string @index(hash)`, ... ). 3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed (client-side comparison)." | F-R3-2 precision phrasing — CORRECT |
| PLAN.md:77 | "**A3 — NEW §4.1.1 sub-section created; all 5 sibling top-level enrichment predicates declared.** ... It declares 5 sibling top-level SCALAR predicates on every enriched graph node — NO JSON wrapper, NO `enrichment_metadata: string` JSON blob:" followed by schema block | concept-anchor + schema block within 5 lines — CORRECT |
| SKETCH.md:77 | "## §4 SPEC §4.1.1 — `enrichment_metadata` as 5 sibling top-level predicates" (section heading) | concept-anchor heading — CORRECT |
| SKETCH.md:83 | "The amended SPEC declares 5 sibling top-level scalar predicates on every enriched graph node (DROP the JSON-wrapper framing entirely):" followed by schema block on lines 85-91 + §4.2 field semantics that explicitly tag the 2 non-indexed | concept-anchor + schema block + §4.2 field-semantic enumeration co-located — CORRECT |
| SKETCH.md:534 | "### §14.3 enrichment_metadata flattened to 5 sibling top-level predicates" (LOCK heading) | concept-anchor heading — CORRECT |
| SKETCH.md:687 | "**§16.2 `enrichment_metadata` JSON-vs-flat** — RESOLVED 2026-05-13: 5 sibling top-level predicates (LOCK §14.3); cite Stream A + Stream C." | resolved-question entry citing LOCK §14.3 (which carries the schema block) — CORRECT |
| OWNERSHIP_CONTRACT.md:38 | "`enrichment_*` as 5 sibling top-level scalar predicates (§4.1.1 NEW; REPLACES R2's JSON-wrapper proposal) — `enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)`, `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int`. **3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed**" | F-R3-2 precision phrasing — CORRECT |

REFUTED — every remaining occurrence either has the F-R3-2 precision phrasing inline OR is a concept-anchor heading with per-predicate enumeration / LOCK §14.3 cross-ref co-located within 5 lines.

---

## F-R5-RF — Stale-concept axes (Option A/B + 4-way deps + closed-scheme + ta-as-MCP + Part XX(?) + forthcoming + DROP_5.7) (REFUTED)

Sweep results across all coordination docs:

| Axis | Stale-canonical hits | Verdict |
|---|---|---|
| `Option A\|Option B` | 0 stale (2 hits — both inside POLYGLOT_GDD_DESIGN_NOTES Part XIX.0 banner OR Part XIX.3 heading; XIX.0 banner explicitly demarcates as journey-content) | CLEAN |
| `deps_project\|deps_third_party\|deps_package` (4-way Go-influenced) | 0 stale (3 hits — all REPLACES-framing on the chosen 3-way trichotomy) | CLEAN |
| `closed.scheme\|closed-scheme\|scheme.registry\|registered.scheme` | 0 stale (8 hits — all "NO scheme registry" / "correcting prior closed-scheme proposal" framing) | CLEAN |
| `ta-as-MCP\|MCP-composition` | 0 stale (5 hits — all "dev rejection" / "REPLACES prior MCP-composition" / "correcting prior MCP-composition proposal") | CLEAN |
| `Part XX\(\?\)` placeholder typos | 0 hits | CLEAN |
| `forthcoming` | 0 stale across coordination docs (4 hits in PLAN+SKETCH — all sentinel-discipline references; current SPEC.md baseline carries "forthcoming" at lines 232/237/238/241/259 but those are pre-amendment baselines that A27/A29/A35 modify) | CLEAN |
| `DROP_5\.7` | 0 stale (4 hits — all sentinel-discipline references prescribing the no-DROP-5.7-literal rule in the §1.1.17 stub) | CLEAN |
| `JSON-wrapper\|JSON wrapper` | 0 stale (8 hits — all "REPLACES R2's JSON-wrapper proposal" / "JSON-wrapper-with-@index proposal" historical-framing) | CLEAN |
| `2 visibility\|5 tuple sub-axis\|3+2\|5.3-C8\|3-vs-2 \|sub-axis additions \(3 concurrency \+ 2 visibility` | 0 hits | CLEAN |

REFUTED — every stale-concept axis swept clean. R4 + R3 + R2 fix-passes collectively eliminated stale-canonical residue across the prior 9-axis charter.

---

## F-R5-RG — A30 / A31 / A33 sentinel viability (REFUTED with description-precision NITs)

**A30 §1.1.17 stub viability:** sentinel §13.41 catches the stub bullet presence; §13.42 catches "dep-set" reference; §13.43 catches "level-by-level-serial" reference. All three regexes correctly anchor on the §1.1.17 bullet body. CLEAN.

**A31 forbidden-content viability:** sentinel §13.44 `git diff | grep -cE '^\+.*(ready-queue scheduler|goroutine pool size|back-pressure semantics|dispatch quota)' returns ≤2`. The §1.1.17 stub line contains "ready-queue scheduler" AND "goroutine pool sizing" (which matches `goroutine pool size` prefix) — 1 line with 2 substrings, counted as 1 line. The §6.3 boundary line ("concurrent dispatch, scheduling, pool sizing — is per §1.1.17 and `[FUTURE §7]`") does NOT contain any of the regex's substring alternatives ("scheduling" ≠ "ready-queue scheduler"; "pool sizing" without "goroutine" prefix doesn't match `goroutine pool size`). So count = 1, ≤2 passes. Description-precision NIT: A31 description says §6.3 boundary line is "one of two permissible lines" but the regex doesn't actually catch §6.3. Description-only artifact; doesn't cause false-pass. NIT.

**A33 bare-workflow-version-token viability:** sentinel §13.47.b `git diff | grep -cE '^\+.*[^§\d]\b5\.[1-7]\b' returns 0`. The regex requires the bare `5.X` token to be NOT preceded by `§` or a digit. So `§5.7` is excluded (preceded by `§`); `v5.2.1` excluded (`5.2.1` is `5` preceded by `.5` digit, but the regex `\b5\.[1-7]\b` would match `5.2` after the leading `.` from `v` — wait, `\b` is word-boundary; `v5.2.1` has `v` then `5` so `\b5\.2` matches starting at `5`; but the regex has `[^§\d]` before `\b5\.` — `v5.2.1`'s `5` is preceded by `v` which is `[^§\d]`; so `v5.2.1` WOULD match `5.2`). Possible regex false-positive on `v5.2.1`-style version strings.

Wait — looking again: PLAN A33 description says "allows ... version strings like `v5.2.1`". But the regex `[^§\d]\b5\.[1-7]\b` would match `v5.2` (the `v` is `[^§\d]`, `\b` at start of `5`, `5\.2` matches, `\b` at end before `.1`). So `v5.2.1` triggers the regex.

Severity: this is a regex-vs-description coverage gap. But — is there any `v5.X.X` token in the 5.3 SPEC additions? Probably not (5.3 amends SPEC.md narrative, not version strings). So the regex false-positive risk is theoretical only.

I'll mark this as a description-precision NIT but not a fresh counterexample. The regex catches what 5.3 builders would actually write.

REFUTED with description-precision NITs noted.

---

## F-R5-RH — Cascade-vocabulary attacks per §4.4 plan-QA methodology (REFUTED)

Per `ta-docs/cascade-methodology.md` §4.4 + `WIKI.md` Cascade Vocabulary:

1. **Blocker-graph acyclicity:** 5.3 is `blocked_by: 5.2 (done)`; 5.3.1 droplet has no `blocked_by`. No cycles. CLEAN.
2. **Sibling-overlap-without-blockers:** 5.3.1 is the ONLY droplet (single-droplet by design per LOCK §14.1). No siblings to overlap. CLEAN.
3. **Leaf-acceptance-criteria-compose-into-L1-outcome:** A1-A38 acceptance criteria each map to a §13.N sentinel + SKETCH §X anchor + LOCK §14.X anchor. Compose into "5.3 SPEC §4.11 + §4.1.1 + §4.2.X + §4.X + §1.2.4.5 + §1.1.17 stub + §6.3 + §6.6 + §6.7 amendments." Composition aligns. CLEAN.
4. **Orphan-droplet check:** 5.3.1 has parent (5.3) AND upstream `blocked_by` chain (5.3 → 5.2 done). NOT orphan. CLEAN.

REFUTED — cascade-tree shape is correct.

---

## F-R5-RI — A24 / A23 sentinel precision (trailing-dot + 15-of-22 type enumeration) (REFUTED)

**A24 trailing-dot:** SKETCH §5.2 line 152 declares `node_language: string @index(hash) .` with trailing dot. A24 sentinel `grep -E 'node_language: string @index\(hash\)' SPEC.md returns ≥1` doesn't require trailing dot. Permissive sentinel; matches valid DGraph schema syntax with or without `.`. INTENTIONAL.

**A23 15-of-22 type enumeration:** SKETCH §5.1 lists 22 doc.* / concept.* / paper.* types. A23 regex catches 15 (Doc, Section, Paragraph, CodeBlock, List, Table, Blockquote, Image, Link, Figure, Equation, Citation, Abstract, Footnote, Frontmatter). A23 threshold is ≥10. If the builder authors the SKETCH §5.1 verbatim 22-type list, A23 returns ≥15. Sentinel passes. The 7 types NOT in A23's regex (ListItem, TableRow, TableCell, FigureCaption, ReferenceEntry, DefinitionList — 6 doc.* types — plus concept.Concept and paper.Paper/Reference covered by A23 separately via §13.32/§13.33) compose into the broader floor. CLEAN.

REFUTED — sentinels are appropriately permissive.

---

## Verdict summary

**FAIL R5** with 3 confirmed counterexamples (all LOW). The doc set has NOT fully converged but the recurring stale-concept narrow-scope-fix pattern IS broken at R5. The 3 R5 findings live on a DIFFERENT axis (sentinel-precision + cross-ref-typo within PLAN/SKETCH coordination docs) and are NIT-level — they don't block build-QA correctness but they violate the dev directive "NOTHING missed."

### Substantive findings

| ID | Severity | Issue | Fix locus | Suggested next action |
|---|---|---|---|---|
| F-R5-1 | LOW | A29 sentinel-coverage gap; description requires "pending qualifier removed" but no negative-sentinel verifies it | PLAN.md A29 (line 177) | Add parallel negative-sentinel `grep -cE 'summary_policy\.doc_files.*pending' SPEC.md returns 0`; mechanical 1-line addition |
| F-R5-2 | LOW | SKETCH §11.4 cites wrong sentinel ID (§13.49 instead of §13.44) | SKETCH.md §11.4 (line 439) | One-character substitution `9` → `4`; mechanical inline edit |
| F-R5-3 | LOW | SKETCH §13 sentinel list missing §13.47.b; PLAN A33 cites it but SKETCH §13 doesn't enumerate | SKETCH.md §13 (after line 517) | Add §13.47.b enumeration to canonical list; mechanical 1-line addition |

### Pattern-break verdict

**The recurring stale-concept narrow-scope-fix-pattern IS BROKEN at R5.**

Evidence:

- R2 → R3 → R4 transitions each surfaced a STALE-CONCEPT carry-over (`enrichment_metadata.review_due` JSON sub-field / `visibility` MVP classifier / `algo_metadata` registry-pointer conflation / `5 sibling top-level @index'd predicates` imprecision) that the prior fix-pass missed via narrow scope.
- R4 → R5 transition: R5 sweep across ALL 9 stale-concept axes returns ZERO stale-canonical hits. The 3 R5 findings are NOT on the stale-concept axis — they're on a DIFFERENT axis (sentinel-precision + cross-ref-typo).
- R4 absorption commit `aec0838` correctly landed all 3 R4 fixes AND did not introduce new stale-concept residue (verified by 9-axis sweep).

**Pattern classification of R5 findings:**

- **(a) Regression from R4 fix-pass?** No — R4 absorption diff doesn't touch any of the 3 R5 finding sites; pre-existed in PLAN R2 + SKETCH R3 unchanged.
- **(b) Fresh gap?** YES — surfaces on a new axis (sentinel-precision / cross-ref-typo within PLAN A-bullets + SKETCH §13 list) that R1-R4 didn't sweep exhaustively.
- **(c) Pattern persistence on the stale-concept axis?** No — the stale-concept axis is clean.

The R5 findings represent **NEW axis exposure** rather than **pattern continuation**. The dev directive "NOTHING missed" surfaces these — but they are LOW-severity NITs that wouldn't block build-QA (PLAN A-bullets carry the canonical sentinel discipline; SKETCH §13 list is a secondary reference).

### Recommended next action

**Two paths for the orchestrator:**

**Path A (strict-convergence per "NOTHING missed"):** absorb F-R5-1 + F-R5-2 + F-R5-3 as 3 mechanical inline edits (1 PLAN.md line + 1 SKETCH.md char substitution + 1 SKETCH.md line addition) + re-spawn R6 QA twins for convergence check. All 3 are out-of-builder-scope (PLAN/SKETCH coordination-doc hygiene, not SPEC.md content). Same orch-direct path as F-R3-1 + F-R3-2 + F-R4-1 + F-R4-2 + F-R4-3.

**Path B (close-out-with-NITs-deferred per NIT-severity threshold):** accept the 3 R5 findings as NIT-level + log to REFINEMENTS.md as "DROP_5.3 sentinel-precision NITs surfaced post-R5; address in DROP_5b retroactive sweep or post-MVP polish drop"; close DROP_5.3 plan-QA loop as CONVERGED on the stale-concept axis. Builder proceeds with Phase 4 build using current PLAN A-bullets (which carry the canonical sentinel discipline).

Recommendation: **Path A** if the dev directive "NOTHING missed" remains strict; **Path B** if the dev considers sentinel-precision NITs in PLAN/SKETCH coordination docs (not SPEC.md content) below the absorb-threshold.

Both R5 findings are LOW-severity by themselves; pattern-break verdict stands regardless of which path the orch chooses.

---

## UNKNOWNS

- **U1 — Whether the `v5.X.X` regex false-positive risk in A33 §13.47.b actually matters.** The regex `[^§\d]\b5\.[1-7]\b` would match `v5.2.1`-style version strings if any landed in 5.3 SPEC additions. None expected (5.3 amends narrative, not version strings). Theoretical risk only. Not blocking.
- **U2 — Carry-forward from R4 UNKNOWN U2/U3 (`@facets(eq(...))` filter syntax Context7 verification + §4.X slot recheck).** Still routed via PLAN A16 Path A/B + Notes "Build-time slot recheck procedures". Not affected by R5 sweep. Carries forward to Phase 4.
- **U3 — Whether the SKETCH §11.4 → §13.49 typo (F-R5-2) was introduced in SKETCH R3 clean rewrite or carried forward from R2.** Doesn't affect fix path (mechanical inline edit either way). Historical-trace question only.

---

## Hylla Feedback

N/A — plan-QA R5 sweep touched non-Go files only (`OWNERSHIP_CONTRACT.md`, `POLYGLOT_GDD_DESIGN_NOTES.md`, `REFINEMENTS.md`, `SPEC.md`, `DROP_5.3/PLAN.md`, `DROP_5.3/SKETCH.md`, `PLAN_QA_*_R4.md`). Hylla MCP is Go-only today; per memory `feedback_hylla_feedback_rebuild_only`, N/A is the correct entry when no MCP queries were run.
