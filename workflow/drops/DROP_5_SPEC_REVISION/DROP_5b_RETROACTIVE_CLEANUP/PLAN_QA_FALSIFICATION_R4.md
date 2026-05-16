# DROP_5b — Plan-QA Falsification (Round 4)

**Verdict:** pass
**Round:** 4
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-16
**Plan under review:** post-R5 (`PLAN.md` rev 2026-05-16 — R5 absorbed all 4 R3 falsification CEs; AC 2 is now single-option (full renumber) with hard floor DROP_6-18 + positive+negative rg checks; Notes §8 carries pre-R4 numbering preamble; Notes §9 records R5 absorption). 5b.6 total ACs: 11 (unchanged from R4). Drop total ACs: 40 (6+6+6+5+6+11).
**Round scope:** attack R5 absorption only. Per orchestrator brief, R1/R2/R3-refuted attacks (5b.1-5b.5 audit, droplet decomposition shape, sequential chain, _BLOCKERS.toml, §-slot collisions, Wails, R4 numbering shift integrity, R4 in-place edit cleanliness, R4 rg pattern false-positives) are out of bounds.

---

## §1. R5-absorption attack sweep

10 R4-specific attack axes from spawn brief. Each attempted with concrete evidence from current PLAN.md / SPEC.md / POLYGLOT_GDD_DESIGN_NOTES.md.

### Attack R4-1 — Single-option escape attack (REFUTED)

**Claim under attack:** can a builder satisfy AC 2 verbatim (negative rg = 0 + 5 positive rg patterns each ≥1) while leaving §11.10 with internal inconsistency (e.g. extra non-canonical DROP_X numbering elsewhere in the list)?

**Concrete attack construction:** builder writes a renumbered list satisfying all 5 positive rg patterns:
```
4. **DROP_6**: Logger port (slog-backed; per Part XII.2)
5. **DROP_7**: StoragePort interface
6. **DROP_8**: Algorithm registry skeleton
7. **DROP_9**: Concept registry + canonical-ID
8. **DROP_10**: Shadow-graph implementation
9. **DROP_11**: DGraph adapter
10. **DROP_99**: legacy storage adapter (DEPRECATED — see DROP_6)
11. **DROP_16**: Go language adapter
```

- Negative rg: `DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer` — 0 matches (stale phrases gone). PASS.
- Positive rg: all 5 patterns match (Algorithm registry, Concept registry, Shadow, DGraph adapter, Go). PASS.
- BUT: item 10 (`DROP_99: legacy storage adapter`) is non-canonical noise.

**Why this attack fails (REFUTED):** AC 2's main clause is "§11.10's numbered list is FULLY RENUMBERED to match POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 (lines 707-786)." The phrase "match POLYGLOT Part XII.2" is a positive structural constraint, not just a negative one. A builder injecting `DROP_99` is not "matching POLYGLOT Part XII.2" — POLYGLOT has no DROP_99 entry. Builder-QA falsification on the resulting build would catch this. Additionally, the hard-floor enumeration in AC 2 (`DROP_6=Logger port, DROP_7=StoragePort interface, DROP_8=Algorithm registry skeleton, DROP_9=Concept registry+canonical-ID, DROP_10=Shadow-graph, DROP_11=DGraph adapter, DROP_11.5=Config cascade, DROP_12-15=Doc adapters, DROP_16=Go adapter, DROP_17=TS+JS adapter, DROP_18=Swift adapter`) is exhaustive for DROP_6-18 — there is no slot for `DROP_99` in the floor. While AC 2 doesn't have a separate rg check banning non-POLYGLOT entries, the prose-level "match POLYGLOT Part XII.2 ... DROP_6-18 is the minimum" reads as authoritative. Build-QA reading AC 2 prose can falsify the noise injection.

A more sophisticated escape — builder adds informational annotations like `(was: DROP_6 storage adapter pre-R5)` — would not match the negative rg pattern (the stale phrase reappears) and would FAIL AC 2's negative check.

**Severity:** N/A (REFUTED).

**Verdict:** REFUTED. Single-option pinning + explicit floor enumeration + "match POLYGLOT Part XII.2" prose closes the escape window. The degenerate escape would require building-QA agreement that "DROP_99 noise" matches POLYGLOT — which it doesn't.

---

### Attack R4-2 — DROP_6-18 floor under-spec (CONFIRMED, LOW, mitigated by prose constraint)

**Claim under attack:** AC 2 says "Hard floor: DROP_6 through DROP_18 inclusive". Current §11.10 list (SPEC:1685-1698) has 14 numbered items DROP_3 through DROP_16. POLYGLOT items beyond DROP_16 (DROP_17, DROP_18, plus DROP_11.5) are absent from current §11.10. Does AC 2 require ADDING new entries, or just RENUMBERING existing entries?

**Evidence — AC 2 wording PLAN.md:199:**
> "§11.10's numbered list is FULLY RENUMBERED to match POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 (lines 707-786). Hard floor: DROP_6 through DROP_18 inclusive (foundation layer through first-wave language adapters: DROP_6=Logger port, DROP_7=StoragePort interface, DROP_8=Algorithm registry skeleton, DROP_9=Concept registry+canonical-ID, DROP_10=Shadow-graph, DROP_11=DGraph adapter, DROP_11.5=Config cascade, DROP_12-15=Doc adapters, DROP_16=Go adapter, DROP_17=TS+JS adapter, DROP_18=Swift adapter). Builder may extend through DROP_31+/DROP_X if structurally coherent, but DROP_6-18 is the minimum."

The AC literally enumerates 12 entries in the floor (DROP_6, 7, 8, 9, 10, 11, 11.5, 12-15 [four entries], 16, 17, 18). Current §11.10 has only 11 entries from DROP_6 onward (DROP_6 through DROP_16, single-track ordering). Builder MUST add at minimum DROP_11.5, DROP_17, DROP_18 (3 new entries — DROP_11.5 doesn't exist today, DROP_17/18 don't either). Also DROP_12-15 in POLYGLOT are FOUR doc-adapter drops (12=spike, 13=Markdown, 14=HTML, 15=CSS); current §11.10 has different content at those numbers. Builder MUST add the doc-adapter content.

**Attack:** could a builder interpret "renumber" as a pure rename operation (preserving the 14-item structure, just changing labels)? E.g., keep 14 items but relabel "DROP_6: storage adapter" → "DROP_6: Logger port (slog)", "DROP_7: ingest pipeline" → "DROP_7: StoragePort", etc. — this preserves the 14-item count but loses POLYGLOT entries DROP_11.5, DROP_17, DROP_18.

**Concrete repro of degenerate interpretation:** builder produces an 11-or-fewer-entry list:
```
4. **DROP_6**: Logger port (slog-backed)
5. **DROP_7**: StoragePort interface
6. **DROP_8**: Algorithm registry skeleton
7. **DROP_9**: Concept registry + canonical-ID
8. **DROP_10**: Shadow-graph implementation
9. **DROP_11**: DGraph adapter
10. **DROP_12**: Doc adapter spike
11. **DROP_13**: Markdown doc adapter
12. **DROP_14**: HTML doc adapter
13. **DROP_15**: CSS doc adapter
14. **DROP_16**: Go language adapter
```

This 11-entry post-DROP_5 list satisfies the negative rg = 0 + all 5 positive rg patterns BUT is missing DROP_11.5, DROP_17, DROP_18. AC 2's "Hard floor: DROP_6 through DROP_18 inclusive" prose constraint is violated, but only on prose reading — there is no automated rg check for DROP_11.5 / DROP_17 / DROP_18 presence.

**Why this attack lands but is mitigated:** the prose constraint ("Hard floor: DROP_6 through DROP_18 inclusive") is explicit and the enumerated floor names all 12 entries. A build-QA proof reviewer reading AC 2 verbatim can falsify a missing-DROP_17 outcome by direct prose check. However, the AC mixes machine-verifiable (5 positive rg patterns) with human-verifiable (prose enumeration) — there is no positive rg for DROP_11.5, DROP_17, DROP_18 individually. A rigorous build-QA must rely on the prose, not just the rg patterns.

**Severity:** LOW. The prose constraint catches this; the gap is only on automation completeness. Adding positive rg patterns for DROP_11\.5, DROP_17, DROP_18 would tighten verification, but the current AC is build-QA-falsifiable as-is.

**Mitigation:** none required from PLAN.md (build-QA will catch via prose). Optional improvement: add positive rg `DROP_11\.5.*[Cc]onfig` AND `DROP_17.*TypeScript` AND `DROP_18.*Swift` to AC 2 — three more positive checks. NOT blocking.

**Verdict:** CONFIRMED, LOW, mitigated by prose constraint. No R5 escalation required.

---

### Attack R4-3 — DROP_3/4/5 retention attack (REFUTED — POLYGLOT XII.2 omits DROP_3/4/5; current §11.10 assignments accurate)

**Claim under attack:** AC 2 says "DROP_3 / DROP_4 / DROP_5 entries are correct as-is and may be retained". Current §11.10 (SPEC:1685-1687) assigns:
- DROP_3 = "scaffold rebuild branch"
- DROP_4 = "ports interfaces"
- DROP_5 = "core types + config"

POLYGLOT XII.2 (lines 711-786) does NOT enumerate DROP_3, DROP_4, DROP_5 — the foundation layer starts at DROP_6. So "match POLYGLOT" is impossible for DROP_3-5 — they have no POLYGLOT mapping.

**Evidence — POLYGLOT_GDD_DESIGN_NOTES.md lines 711-712:**
```
#### Foundation layer (sequential, blocking)

1. **DROP_6 — `Logger` port (slog-backed)** ...
```

POLYGLOT XII.2's enumeration starts at DROP_6. DROP_3/4/5 are not in POLYGLOT XII.2's drop list — they are the pre-XII.2-rewrite branch-scaffold + ports + core-types drops that landed BEFORE the parallel-track decision (2026-05-12). Their assignments in current §11.10 are historical-correct.

**Cross-verification:** DROP_3 = scaffold (matches `git log` history — DROP_3 was the rebuild-branch scaffold). DROP_4 = ports interfaces (matches DROP_4 SKETCH + closeout). DROP_5 = core types + config (matches DROP_5's SPEC-revision scope absorbing core-type definitions). All three are historical accurate.

**Why retention is safe:** AC 2 explicitly carves out DROP_3/4/5 from the renumber obligation: "the renumber obligation covers DROP_6 onward only." Builder retains DROP_3/4/5 verbatim from current §11.10; the renumber starts at item 4 (DROP_6).

**Verdict:** REFUTED. POLYGLOT XII.2 doesn't enumerate DROP_3/4/5; current §11.10 assignments are historical accurate; AC 2's retention clause is correct.

---

### Attack R4-4 — Positive rg pattern fragility (REFUTED — patterns are flexible enough for common builder phrasings)

**Claim under attack:** AC 2 has 5 positive rg patterns:
- `DROP_8.*[Aa]lgorithm registry`
- `DROP_9.*[Cc]oncept registry`
- `DROP_10.*[Ss]hadow`
- `DROP_11.*DGraph adapter`
- `DROP_16.*Go`

Could plausible builder wording variations FAIL the patterns?

**Live execution against representative builder phrasings:**

| Phrasing | Pattern | Match? |
|---|---|---|
| `1. **DROP_8**: Algorithm registry skeleton (per Part XII.2)` | `DROP_8.*[Aa]lgorithm registry` | YES |
| `DROP_8 (Algorithm registry skeleton): foundation drop` | `DROP_8.*[Aa]lgorithm registry` | YES |
| `**DROP_8 — Algorithm registry skeleton**` | `DROP_8.*[Aa]lgorithm registry` | YES |
| `Algorithm registry (DROP_8)` (reverse order) | `DROP_8.*[Aa]lgorithm registry` | NO |
| `**DROP_11**: DGraph adapter (StoragePort concrete impl)` | `DROP_11.*DGraph adapter` | YES |
| `DROP_16 — Go language adapter (LSP-required)` | `DROP_16.*Go` | YES |

The patterns are FLEXIBLE for the natural builder convention of `DROP_N: <description>` or `DROP_N — <description>` or `**DROP_N**: <description>`. The patterns fail only on REVERSE-ORDER phrasings like `Algorithm registry (DROP_8)` — which is not a plausible builder wording for a primary entry in a numbered drop-sequence list. Standard numbered-list convention is `[index]. **DROP_N**: <description>` per the existing §11.10 style (verified at SPEC:1685-1698 — every entry is `[index]. **DROP_N**: <description>`).

Builder is highly likely to follow the existing §11.10 style — no rg-fragility risk in practice.

**Cross-verification — POLYGLOT XII.2 style:**
```
1. **DROP_6 — `Logger` port (slog-backed)** ...
2. **DROP_7 — `StoragePort` interface (no implementation)** ...
3. **DROP_8 — Algorithm registry skeleton** ...
```

POLYGLOT uses `**DROP_N — <description>**` with em-dash. Pattern `DROP_8.*[Aa]lgorithm registry` matches both POLYGLOT em-dash AND current §11.10 colon style. Flexible across both conventions.

**Verdict:** REFUTED. rg patterns match plausible builder wording variants. The reverse-order edge case (`Algorithm registry (DROP_8)`) is not a credible builder choice.

---

### Attack R4-5 — Cross-SPEC consistency drift attack (REFUTED — six SPEC sites verified to use POLYGLOT-canonical numbering; builder cannot accidentally renumber elsewhere)

**Claim under attack:** 6 SPEC sites (SPEC:432/441/553/627/628/704) use POLYGLOT-canonical numbering today. After 5b.6 builder renumbers §11.10, will those 6 sites still align?

**Live cross-ref check (independent rg execution against current SPEC.md):**

| SPEC site | Cross-ref content | POLYGLOT XII.2 alignment | Verified line |
|---|---|---|---|
| SPEC:432 | "validate at DROP_10" (shadow-graph) | DROP_10 = Shadow-graph implementation (PASS) | "Validation caveat — validate at DROP_10." |
| SPEC:441 | "does not pass DROP_10 validation" | DROP_10 = Shadow-graph (PASS) | "If DGraph predicate-prefix isolation does not pass DROP_10 validation..." |
| SPEC:553 | "adapter drops (DROP_16+)" | DROP_16 = Go language adapter (first first-wave) (PASS) | "Concrete predicates per extension type land in adapter drops (DROP_16+) per §4.2.2." |
| SPEC:627 | "DROP_8 ships the registry skeleton" | DROP_8 = Algorithm registry skeleton (PASS) | "DROP_8 ships the registry skeleton (the Go interface and `init()` wiring)." |
| SPEC:628 | "deferred to DROP_8" (per-artifact scoping) | DROP_8 = Algorithm registry (PASS) | "the full per-artifact scoping mechanism is deferred to DROP_8" |
| SPEC:704 | "concept-registry rebuild drop (DROP_9)" | DROP_9 = Concept registry + canonical-ID (PASS) | "deferred to the concept-registry rebuild drop (DROP_9)." |

All 6 sites use POLYGLOT-canonical numbering. AC 2's renumber of §11.10 to POLYGLOT-canonical is consistent with these 6 sites — no breakage.

**Could builder accidentally renumber SOMETHING ELSE?** AC 2 explicitly says "§11.10's numbered list is FULLY RENUMBERED" — scope is the §11.10 numbered list only. AC 10 (re-anchor list, PLAN.md:210) names "§1.1.18, §11.10, §11.11, §2.4, §2.5, §2.8" as the re-anchor sites — these are 5b.6's scope. Builder is NOT directed to edit §3.6, §4.2.2, §7.1, etc. (where SPEC:432/441/553/627/628/704 live). The 6 cross-ref sites are out-of-scope for 5b.6 edits.

**Build-QA falsification will verify:** any 5b.6 build edit to SPEC.md outside §11.10's numbered list (and the §11.10/§11.11 surrounding prose, §2.4 Logger line, new §2.9, new §1.1.19) is an out-of-scope edit and will be flagged.

**Verdict:** REFUTED. 6 SPEC cross-ref sites independently verified as POLYGLOT-canonical; 5b.6 scope is §11.10/§11.11/§2.4/§2.9/§1.1.19 — cross-ref sites are out-of-scope; no accidental-renumber attack vector.

---

### Attack R4-6 — Notes §8 preamble correctness (REFUTED — preamble accurate + correctly positioned)

**Claim under attack:** Notes §8 preamble (PLAN.md:309) must accurately describe R4 + R5 changes and be positioned where future readers see it before reading individual entries.

**Evidence — PLAN.md:307-309:**
```
### §8 R3 revision record — plan-QA R1 falsification CE absorptions (2026-05-15)

**Note: AC numbering in this section is pre-R4. R4 renumbered ACs 2-10 → ACs 3-11; R5 rewrote AC 2 in place (count unchanged at 11). References to "AC 4" below mean current AC 5; references to "AC 9" below mean current AC 10.**

Revisions applied in-place per WORKFLOW.md Phase 3 step 4. No round-heading bumps; R1 QA files remain in tree as audit.
```

Preamble checks:
- (a) Positioned immediately after the `### §8` header, BEFORE the first entry (`Revisions applied in-place...`). Correct positioning.
- (b) Describes R4: "R4 renumbered ACs 2-10 → ACs 3-11". Accurate (verified: AC 2 at R3 → AC 3 at R4 is the FE-track-drops AC, etc.).
- (c) Describes R5: "R5 rewrote AC 2 in place (count unchanged at 11)". Accurate (R5 absorbed CEs into AC 2; count = 11 verified).
- (d) Tells reader how to resolve stale references: "References to 'AC 4' below mean current AC 5; references to 'AC 9' below mean current AC 10." Accurate (per attack R4-7 below).
- (e) Bold-emphasized for visibility.

Each subsequent §8 entry (CE-1 through CE-4) carries inline pre-R4 annotations (e.g., `AC 5 (pre-R4: "AC 4")` at line 317; `AC 10 (pre-R4: "AC 9")` at line 328-330, 336) for redundant safety.

**Verdict:** REFUTED. Preamble is accurate, correctly positioned, and reinforced by inline per-entry annotations.

---

### Attack R4-7 — Notes §9 absorption record completeness (REFUTED — all 4 R3 CEs explicitly covered + memory + directive cited)

**Claim under attack:** Notes §9 (PLAN.md:339-359) must cover all 4 R3 CEs explicitly, reference the `always-lean-clean-consistent` memory, and cite the dev directive 2026-05-16.

**Evidence — PLAN.md:339-359:**
- CE-R3.3 (HIGH) absorbed: lines 343-346. Cross-SPEC consistency evidence cited (six SPEC sites at SPEC:432/441/553/627/628/704); option (i) dropped; option (ii) pinned with hard floor DROP_6-18; dev directive cited.
- CE-R3.2 (MEDIUM) resolved: lines 348-349. Marked moot by option (i) removal — automatic resolution.
- CE-R3.1 (MEDIUM) absorbed: lines 351-353. rg constraint widened to positive + negative; explicit content of both checks.
- CE-R3.4 (LOW) absorbed: lines 355-357. Notes §8 preamble + per-reference parenthetical annotation.
- Authority reference: lines 359 — "always-lean-clean-consistent principle (dev directive 2026-05-16, `feedback_always_lean_clean_consistent`)".

All four R3 CEs covered. Memory reference `feedback_always_lean_clean_consistent` cited. Dev directive date `2026-05-16` cited.

**Cross-verification:** mapping R3 falsification CEs to §9 entries:
- R3.1 (MEDIUM, AC 2 rg too narrow) → §9 CE-R3.1 ✓
- R3.2 (MEDIUM, option (i) awkward) → §9 CE-R3.2 ✓
- R3.3 (HIGH, option (ii) under-spec + cross-SPEC risk) → §9 CE-R3.3 ✓
- R3.4 (LOW, Notes §8 stale references) → §9 CE-R3.4 ✓

Complete coverage.

**Verdict:** REFUTED. All 4 R3 CEs covered; memory + directive cited.

---

### Attack R4-8 — AC numbering integrity after R5 (REFUTED — sequential 1-11; AC 2 content fully replaced; no orphan old-option references)

**Claim under attack:** R5 modified AC 2 in place — no count change (still 11). Verify ACs are still sequential 1-11; AC 2's prior content fully replaced (not just appended); no orphan reference to the old option (i) in other ACs.

**Evidence — PLAN.md:197-211 read top-to-bottom:**

| Number | Content (abbreviated) |
|---|---|
| AC 1 | Track 1/Track 2 rg ≥2 |
| AC 2 | DROP_X numbering reconciliation — single-option (full renumber), DROP_6-18 floor, neg+pos rg |
| AC 3 | XII.2 / POLYGLOT_GDD_DESIGN_NOTES cross-ref rg ≥1 |
| AC 4 | DROP_6F/7F/8F rg ≥3 |
| AC 5 | "Rebuild Logger port specification" + "^### 2.9 " rg |
| AC 6 | log/slog rg ≥1 |
| AC 7 | §1.1.19 rg ≥1 |
| AC 8 | §2.4 Logger entry clarifies + cross-refs |
| AC 9 | Electron all in parenthetical |
| AC 10 | Re-anchor list §1.1.18, §11.10, §11.11, §2.4, §2.5, §2.8 |
| AC 11 | No §1.1.17/§7 anchors needed for new content |

Sequential 1-11. Count = 11. ✓

**AC 2 prior content (R4) verification:** R4 AC 2 had two options — "option (i) cross-ref replacement OR option (ii) full renumber". R5 AC 2 is now single-option. Reading PLAN.md:199-201 carefully:
- Lead-in: "**[R5 — DROP_X numbering reconciliation; option (i) dropped; option (ii) pinned]** §11.10's numbered list is FULLY RENUMBERED..."
- No "either... or..." structure remains.
- No reference to "option (i)" except in the R5-marker bracket itself (which is meta-history annotation, not a live alternative).
- No "alternatively..." / "or builder may choose..." escape.

**Orphan-old-option-reference scan (across all 11 ACs and droplet 5b.6 prose lines 169-213):**
- `rg "option \(i\)" PLAN.md` — only appears in the R5 marker bracket at AC 2 line 199 ("option (i) dropped") and in Notes §9 line 343 / 348 (R5 absorption record). NO live references in other ACs or droplet prose.
- `rg "cross-ref replacement" PLAN.md` — only appears in Notes §9 historical record.
- No orphan references to the R4-only path.

**Verdict:** REFUTED. ACs sequential 1-11; AC 2 single-option; no orphan old-option references in live ACs/scope prose.

---

### Attack R4-9 — §11.10 surrounding-prose damage (REFUTED — option (ii) renumber preserves "Likely shape:" + "this captures one valid shape" referent)

**Claim under attack:** AC 2 says renumber §11.10's numbered list. But §11.10 has surrounding prose ("Likely shape:" lead-in at SPEC:1683 + "Drop sequence may evolve; this captures one valid shape" closing paragraph at SPEC:1700). Does AC 2 specify what happens to surrounding prose? If not, does the post-build §11.10 lose structural coherence?

**Evidence — current SPEC §11.10 structure (SPEC:1681-1700):**
```
### 11.10 Drop sequence (proposed; subject to dev direction)

The rebuild's drop sequence is rebuild-drop scope, not SPEC scope. SPEC names what each drop must produce; the planner subagent at each drop's Phase 1 emits droplets. Likely shape:

1. **DROP_3**: ...
   [14 items DROP_3-DROP_16]
14. **DROP_16**: hosted API + cloud-auth (§10; greenfield).

Drop sequence may evolve; this captures one valid shape. Each rebuild drop runs the cascade workflow (Plan → plan-QA → discuss → build → build-QA → verify → closeout).
```

Under R5's option (ii) (single-option full renumber):
- "Likely shape:" lead-in is FOLLOWED BY a numbered list (just a different list — renumbered to POLYGLOT-canonical). The lead-in still lands — the list IS the shape.
- "this captures one valid shape" trailing prose has the renumbered list as the referent for "this". Still lands.

Both surrounding-prose elements are PRESERVED structurally. The renumbered list replaces the stale list 1:1 in role; the surrounding prose's semantic role is identical.

**Contrast with R3's option (i) (cross-ref replacement, R5-dropped):** under option (i), the numbered list would be REPLACED with a meta-sentence ("see POLYGLOT XII.2"), leaving "Likely shape:" dangling (no shape follows) and "this captures one valid shape" referenceless. R3 attack B6 caught this. R5's dropping of option (i) eliminates this attack vector entirely.

**Could the "proposed; subject to dev direction" qualifier in the section header be considered hedging that conflicts with clean-consistency?** Possibly — but this is pre-existing prose, not 5b.6's scope. AC 2 doesn't direct touch to the section header. The qualifier IS preserved per PLAN.md:184 ("Builder preserves the 'proposed; subject to dev direction' qualifier on the section header while adding Track 2 as confirmed content"). The renumber lands inside the "proposed" framing — semantically consistent: a renumbered list is still a "proposed" drop sequence.

**Verdict:** REFUTED. Single-option (full renumber) preserves surrounding prose structural role. The "Likely shape:" / "this captures one valid shape" axis is the exact reason option (i) was dropped — option (ii) preserves it cleanly.

---

### Attack R4-10 — Cross-droplet consistency (REFUTED — Part B (Logger DROP_6) aligns with renumber assigning DROP_6 = Logger port)

**Claim under attack:** 5b.6 Part B (Logger port at new §2.9 + §1.1.19 invariant) commits SPEC content that references Logger port = DROP_6 per POLYGLOT XII.2. Does Part A's renumber align with Part B's implicit DROP_6 = Logger assignment? Could the renumber land a DIFFERENT DROP_6 assignment that breaks Part B's cross-ref?

**Evidence — Part B prose PLAN.md:190:**
> "Note: 'Logger SPEC text pre-committed in DROP_5b; implementation lands in DROP_6 per Part XII.2 ordering.'"

Part B explicitly anchors Logger implementation at DROP_6, citing Part XII.2.

**Evidence — AC 2 floor enumeration PLAN.md:199:**
> "DROP_6=Logger port, DROP_7=StoragePort interface, DROP_8=Algorithm registry skeleton, DROP_9=Concept registry+canonical-ID, ..."

AC 2 explicitly assigns DROP_6 = Logger port. Part A's renumber and Part B's cross-reference are aligned: both name DROP_6 = Logger port (slog-backed) per POLYGLOT XII.2.

**Could builder pick a different DROP_6 assignment in the renumber?** AC 2's floor enumeration is explicit — "DROP_6=Logger port". A builder deviating from this assignment fails AC 2's prose constraint AND fails the implicit cross-reference from Part B's "implementation lands in DROP_6" prose. Build-QA falsification would flag the inconsistency.

**Cross-reference completeness check:** Part B's §2.9 content (PLAN.md:190) cross-references §1.1.19 (Logger invariant). §1.1.19 (PLAN.md:192) defines the slog-backed Logger invariant. Both new sections reference Logger qua Logger — neither names a DROP_X number for the Logger implementation explicitly within the SPEC prose itself (only in the Part B PLAN.md prose). So even if Part A's renumber had a different DROP_6 assignment, §2.9 and §1.1.19 in SPEC wouldn't directly conflict — they would conflict only with Part B's PLAN.md note, not with SPEC's text itself.

**Verdict:** REFUTED. Part A's renumber DROP_6 = Logger port matches Part B's implicit DROP_6 = Logger assumption. No cross-droplet inconsistency.

---

## §2. Counterexamples

Counterexamples promoted to formal CE entries:

### CE-R4.1 — DROP_11.5/17/18 not in rg automation (CONFIRMED, LOW, mitigated)

**Promoted from:** Attack R4-2.
**File:line:** PLAN.md:199 AC 2 floor enumeration vs PLAN.md:201 positive rg patterns.

**Repro:** AC 2 prose floor enumerates DROP_6, 7, 8, 9, 10, 11, 11.5, 12, 13, 14, 15, 16, 17, 18 (12 distinct entries with 11.5 + the 12-15 range expansion). AC 2 positive rg checks cover only DROP_8 / DROP_9 / DROP_10 / DROP_11 / DROP_16. A builder producing an 11-entry post-DROP_5 list that omits DROP_11.5, DROP_17, DROP_18 satisfies all 5 positive rg patterns + the negative rg = 0 but violates the prose floor.

**Severity:** LOW. Build-QA reading AC 2's prose enumeration falsifies the missing entries; automation gap is purely on the rg layer, not on QA-reviewability. Not build-blocking.

**Fix recommendation:** OPTIONAL — add 3 more positive rg patterns to AC 2:
- `rg "DROP_11\.5.*[Cc]onfig" SPEC.md ≥1`
- `rg "DROP_17.*TypeScript|DROP_17.*TS" SPEC.md ≥1`
- `rg "DROP_18.*Swift" SPEC.md ≥1`

Marks AC 2 fully machine-verifiable on the DROP_6-18 floor. NOT BLOCKING (current AC is build-QA-falsifiable as-is via prose constraint).

**Mitigation status:** mitigated by prose constraint + AC 2 reading discipline.

---

## §3. Summary

**Verdict: PASS.**

R5 absorption is clean. All 4 R3 CEs are correctly addressed:
- **CE-R3.1 absorbed** — AC 2 now carries positive + negative rg checks (verified at PLAN.md:200-201).
- **CE-R3.2 resolved (moot)** — option (i) dropped entirely; the "Likely shape:" dangling attack is structurally impossible under single-option (ii) (Attack R4-9 REFUTED).
- **CE-R3.3 absorbed** — option (ii) pinned with explicit hard floor (DROP_6-18) + 12-entry POLYGLOT enumeration; cross-SPEC consistency at SPEC:432/441/553/627/628/704 independently verified (Attack R4-5 REFUTED).
- **CE-R3.4 absorbed** — Notes §8 preamble (PLAN.md:309) + per-reference parentheticals (PLAN.md:317, 328-330, 336) (Attack R4-6 REFUTED).

10 attack axes against R5 absorption attempted:
- **REFUTED**: 9 attacks (R4-1, R4-3, R4-4, R4-5, R4-6, R4-7, R4-8, R4-9, R4-10).
- **CONFIRMED but mitigated (LOW)**: 1 attack (R4-2 → CE-R4.1, mitigated by prose constraint).
- **CONFIRMED unmitigated**: 0.

R5 closes all unmitigated R3 CEs. The single CONFIRMED CE (R4.1) is LOW severity, mitigated by prose-level constraint, and is an automation-completeness optional improvement — not blocking.

**Cross-SPEC consistency finding (independent verification — passes):** 6 SPEC cross-ref sites (SPEC:432, 441, 553, 627, 628, 704) all use POLYGLOT-canonical drop numbering today. AC 2's pinned option (ii) renumber of §11.10 to POLYGLOT-canonical aligns with all 6 sites. No drift introduced.

**Always-lean-clean-consistent principle (dev directive 2026-05-16):** R5's option-pruning decision (drop option (i) entirely) is direct application of this principle. The plan now has ONE path forward, not two competing paths. Single-option AC 2 is leaner, cleaner, and more internally consistent.

**Builder Phase 4 dispatch readiness:** 5b.6 is plan-QA-clear. Earlier droplets 5b.1-5b.5 (unaffected by R4/R5 absorption) remain plan-QA-clear from prior rounds. Build phase may proceed on 5b.6 in sequential `blocked_by` chain order (after 5b.1-5b.5 close).

---

## §4. Hylla Feedback

N/A — this plan-QA round touched non-Go files only (PLAN.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md, prior PLAN_QA_FALSIFICATION_R3.md). Per project CLAUDE.md "Non-Go code (markdown, TOML, YAML, magefile, SQL, etc.): use Read, Grep, Glob, Bash directly. Hylla doesn't cover non-Go files," Hylla MCP correctly bypassed.

---

## §5. Unknowns routed back to orchestrator

- **U-R4.1**: optional improvement — add 3 positive rg patterns for DROP_11.5/17/18 to AC 2 for machine-verifiable full floor coverage. Currently mitigated by prose constraint; orchestrator may defer to closeout REFINEMENTS.md or apply now. NOT BLOCKING — verdict is PASS regardless.

---

## §6. Closing certificate

- **Premises**: R5 absorbed all 4 R3 falsification CEs; AC 2 is single-option (full renumber) with hard floor DROP_6-18; AC count unchanged at 11; Notes §8 carries pre-R4 numbering preamble; Notes §9 records R5 absorption explicitly with cross-SPEC evidence + dev-directive reference.
- **Evidence**: independent reads of PLAN.md (post-R5) lines 169-360; SPEC §11.10 structure at SPEC:1681-1700; SPEC cross-ref sites at SPEC:432/441/553/627/628/704 (all verified POLYGLOT-canonical); POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 (lines 707-786) full canonical enumeration; live rg execution of negative pattern (`DROP_6.*storage adapter|...`) confirming 4 matches inside §11.10 only; live rg execution of positive patterns against representative builder phrasings (flexible enough for natural variation).
- **Trace or cases**: 10 R4-specific attack axes from spawn brief; each attempted with concrete file:line evidence. 9 REFUTED, 1 CONFIRMED-but-mitigated (LOW). 0 unmitigated CEs.
- **Conclusion**: PASS. R5 absorption is structurally clean; cross-SPEC consistency holds; AC 2 single-option pinning eliminates option (i) attack surface entirely; surrounding prose preserved; Notes §8 + §9 record audit-clean.
- **Unknowns**: U-R4.1 (optional positive rg patterns for DROP_11.5/17/18 — non-blocking).
