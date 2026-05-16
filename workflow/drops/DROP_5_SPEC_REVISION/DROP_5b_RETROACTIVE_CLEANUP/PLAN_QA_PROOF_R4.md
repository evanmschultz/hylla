# PLAN_QA_PROOF — DROP_5b Round 4

**Verdict:** pass
**Round:** 4
**Reviewer:** plan-QA proof subagent
**Reviewed file:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` (post-R5)
**Date:** 2026-05-16
**Global-sweep:** no (incremental R3-CE-absorption review)

---

## Scope of this round

Verify that planner R5 absorbed all four R3 falsification counter-examples (CE-R3.1 MED, CE-R3.2 MED, CE-R3.3 HIGH, CE-R3.4 LOW) into 5b.6 Part A and Notes §8/§9, and that the resulting plan:

- Has AC 2 rewritten as a single-option specification (option (i) cross-ref dropped; option (ii) full renumber pinned with DROP_6-18 hard floor).
- Carries both negative and positive rg constraints in AC 2.
- Cites cross-SPEC consistency rationale in Part A scope prose (6 SPEC evidence sites).
- Carries an updated Notes §8 (preamble + 3 stale AC references retroactively rewritten with pre-R4 parentheticals).
- Carries a new Notes §9 absorption record covering all four CEs + dev directive.
- Preserves AC count integrity (11 sequential ACs, no gaps, no duplicates).
- Leaves droplets 5b.1-5b.5 and 5b.6 Parts B + C unchanged.

---

## 1. AC 2 single-option correctness (CE-R3.3 HIGH absorption)

**1.1 Option (i) cross-ref language removed.** AC 2 header (`PLAN.md:199`) explicitly states "option (i) dropped; option (ii) pinned". AC 2 body (lines 199-201) contains no cross-ref-replacement language; specifies "FULLY RENUMBERED to match POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 (lines 707-786)" as the single mandate.

**1.2 Single-option specification with DROP_6-18 hard floor.** `PLAN.md:199` "Hard floor: DROP_6 through DROP_18 inclusive (foundation layer through first-wave language adapters: DROP_6=Logger port, DROP_7=StoragePort interface, DROP_8=Algorithm registry skeleton, DROP_9=Concept registry+canonical-ID, DROP_10=Shadow-graph, DROP_11=DGraph adapter, DROP_11.5=Config cascade, DROP_12-15=Doc adapters, DROP_16=Go adapter, DROP_17=TS+JS adapter, DROP_18=Swift adapter)". Hard floor + permissive ceiling ("Builder may extend through DROP_31+/DROP_X if structurally coherent") matches Part XII.2 canonical ordering.

**1.3 Negative rg check present.** `PLAN.md:200`: `rg "DROP_6.*storage adapter\|DROP_7.*ingest pipeline\|DROP_8.*tree-sitter\|DROP_9.*service layer" SPEC.md` returns **0 matches**. Discriminates against the four stale single-track phrases currently at SPEC.md:1688-1691.

**1.4 Positive rg checks present.** `PLAN.md:201`: 5 patterns — `DROP_8.*[Aa]lgorithm registry`, `DROP_9.*[Cc]oncept registry`, `DROP_10.*[Ss]hadow`, `DROP_11.*DGraph adapter`, `DROP_16.*Go`. Each ≥1 match required post-build. Together they discriminate against any rename-only renumber that fails to commit to the canonical DROP_N→concept mapping.

**1.5 DROP_3/4/5 retention permitted.** `PLAN.md:199`: "DROP_3 / DROP_4 / DROP_5 entries are correct as-is and may be retained; the renumber obligation covers DROP_6 onward only." Correct — these entries are not in the collision and Part XII.2 reaffirms them.

**1.6 §4.2.x false-positive guard.** `PLAN.md:199` notes "§4.2.x uses 'adapter drops (DROP_16+)' form only, without 'storage adapter' or 'ingest pipeline' phrasing — the negative rg pattern below does not false-positive against §4.2.x." Verified against SPEC.md:511, 553, 566, 567, 570 — all use generic "adapter drops (DROP_16+)" form. ✓

---

## 2. Part A scope prose — cross-SPEC consistency rationale (CE-R3.3 HIGH absorption)

**2.1 Rationale present.** `PLAN.md:185` (Part A scope, R4-addition paragraph): "Per dev decision 2026-05-16: option (i) cross-ref replacement was considered and dropped — cross-SPEC consistency evidence shows 6 SPEC sections outside §11.10 ALREADY use POLYGLOT-canonical numbering ... making §11.10 the ONLY non-canonical site; option (ii) full renumber is the only clean-consistent path."

**2.2 All 6 evidence sites cited.** `PLAN.md:185`: "SPEC:432/441 — DROP_10 shadow-graph; SPEC:553 — DROP_16+ adapters; SPEC:627/628 — DROP_8 algorithm registry; SPEC:704 — DROP_9 concept registry". Six SPEC line citations present. ✓

**2.3 Independent SPEC verification of cited sites:**
- SPEC.md:420-441 (vicinity of 432/441) — read directly: line 432 "Validation caveat — validate at DROP_10"; line 441 "DROP_10 validation". Both reference DROP_10 as the shadow-graph validation drop. ✓
- SPEC.md:553 — read directly: "Concrete predicates per extension type land in adapter drops (DROP_16+) per §4.2.2." ✓
- SPEC.md:627 — read directly: "DROP_8 ships the registry skeleton (the Go interface and `init()` wiring). Algorithm-shipping drops (DROP_29+) register concrete algorithm entries." ✓
- SPEC.md:628 — read directly: "The full per-artifact scoping mechanism is deferred to DROP_8". ✓
- SPEC.md:704 — read directly: "Concrete predicate enumeration for `kind=ConceptAlias` nodes is deferred to the concept-registry rebuild drop (DROP_9)." ✓

All six sites genuinely use POLYGLOT-canonical DROP_N→concept mappings (DROP_8→algorithm registry, DROP_9→concept registry, DROP_10→shadow, DROP_16→adapter drops). §11.10 (lines 1685-1698) is the only non-canonical site in SPEC.md.

**2.4 Cross-check against POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2.** POLYGLOT:715-718 + 732 confirm canonical assignments: DROP_8=Algorithm registry skeleton, DROP_9=Concept registry + canonical-ID, DROP_10=Shadow-graph implementation, DROP_11=DGraph adapter, DROP_16=Go language adapter. Hard floor in AC 2 matches. ✓

---

## 3. Notes §8 update (CE-R3.4 LOW absorption)

**3.1 Preamble present.** `PLAN.md:309`: "Note: AC numbering in this section is pre-R4. R4 renumbered ACs 2-10 → ACs 3-11; R5 rewrote AC 2 in place (count unchanged at 11). References to 'AC 4' below mean current AC 5; references to 'AC 9' below mean current AC 10."

**3.2 Stale AC references retroactively updated.** Spawn prompt expectation: "3 stale AC references updated." Audit count:
- `PLAN.md:317` (CE-1): "AC 5 (pre-R4: 'AC 4') rewritten to content-bearing form" — pre-R4 "AC 4" → current AC 5. ✓
- `PLAN.md:328` (CE-4 header): "AC 10 (pre-R4: 'AC 9') §1.1.18 omission..." — pre-R4 "AC 9" → current AC 10. ✓
- `PLAN.md:329` (CE-4 body): "AC 10 (pre-R4 numbering: AC 9) previously named §11.10 / §11.11 / §2.4 / §2.5..." — second update inside CE-4. ✓
- `PLAN.md:336` (informational 1.2): "AC 10 (pre-R4: 'AC 9') process-vs-outcome shape" — pre-R4 "AC 9" → current AC 10. ✓

Total updated: **4 references** (one more than the spawn-prompt summary of "3" — R5 was slightly more thorough than summary stated; this is a positive variance, not a defect).

**3.3 Cross-verify pre-R4 AC content against current AC.** Spot-check CE-1's content claim:
- Pre-R4 "AC 4" content per `PLAN.md:317`: `rg -n "Rebuild Logger port specification" SPEC.md ≥ 1` AND `rg -n "^### 2\.9 " SPEC.md = 1`.
- Current AC 5 (`PLAN.md:204`): "`rg -n "Rebuild Logger port specification" SPEC.md` returns ≥1 match AND `rg -n "^### 2\.9 " SPEC.md` returns exactly 1 match" — **identical**. ✓

Spot-check CE-4's content claim:
- Pre-R4 "AC 9" content per `PLAN.md:329`: previously named §11.10/§11.11/§2.4/§2.5; resolution adds §1.1.18 + §2.8.
- Current AC 10 (`PLAN.md:209`): "Builder re-anchors against current §1.1.18, §11.10, §11.11, §2.4, §2.5, §2.8 positions after 5b.5's edits" — **§1.1.18 + §2.8 included**. ✓

---

## 4. Notes §9 absorption record (R5 record)

**4.1 Section present.** `PLAN.md:339-359` carries "### §9 R5 absorption record (2026-05-16)".

**4.2 All four R3 CEs covered:**
- **CE-R3.3 HIGH** (`PLAN.md:343-346`): option (i) dropped, option (ii) pinned with DROP_6-18 hard floor + DROP_3/4/5 retention + extension permitted up to DROP_31+/DROP_X. ✓
- **CE-R3.2 MEDIUM** (`PLAN.md:348-349`): resolved as moot by option (i) removal — "Likely shape:" lead-in attack no longer applies. ✓
- **CE-R3.1 MEDIUM** (`PLAN.md:351-353`): rg constraint widened to positive + negative content check (five positive patterns + one negative pattern). ✓
- **CE-R3.4 LOW** (`PLAN.md:355-357`): Notes §8 preamble + 3 stale AC references updated. (Note: §9 entry says "Three stale 'AC 4'/'AC 9' references in CE-1, CE-4, and informational 1.2 updated"; actual audit count is 4 with one extra inside CE-4. Spawn prompt also said "3"; both summary statements are conservative-by-one.) ✓

**4.3 Memory + dev directive reference.** `PLAN.md:359`: "Authority reference: always-lean-clean-consistent principle (dev directive 2026-05-16, `feedback_always_lean_clean_consistent`). R5's option-pruning decision flows directly from this directive." Memory file referenced; dev directive date pinned. ✓

---

## 5. AC count integrity

**5.1 Sequential 1-11 verified.** `PLAN.md:197-210` enumerates ACs 1 through 11. Each AC carries a distinct concern:
- AC 1 — Track 1/Track 2 framing
- AC 2 — full renumber + negative/positive rg checks (R5 in-place rewrite)
- AC 3 — XII.2 cross-reference
- AC 4 — FE track drops named
- AC 5 — Logger port specification header at §2.9
- AC 6 — log/slog backing
- AC 7 — §1.1.19 invariant
- AC 8 — §2.4 amendment
- AC 9 — Electron parenthetical-only constraint
- AC 10 — re-anchor list (§1.1.18/§11.10/§11.11/§2.4/§2.5/§2.8)
- AC 11 — no §1.1.17/§7 anchors needed for new content

No gaps; no duplicates; total = 11. R5 modifies AC 2 in place (no count change). ✓

---

## 6. Droplet 5b.1-5b.5 + 5b.6 Parts B + C — no-regression check

**6.1 Droplets 5b.1-5b.5 unchanged.** State markers verified:
- 5b.1 (`PLAN.md:71`) — `done`
- 5b.2 (`PLAN.md:92`) — `done`
- 5b.3 (`PLAN.md:110`) — `todo`
- 5b.4 (`PLAN.md:128`) — `todo`
- 5b.5 (`PLAN.md:146`) — `todo`

Scope text for each droplet unchanged from R3 close (no R5 edits touched droplet bodies). ✓

**6.2 5b.6 Part B (Logger) unchanged.** `PLAN.md:187-192` carries unchanged Logger port specification:
- §2.4 amendment specifies "5-method slog-backed port (§2.9 + §1.1.19)".
- New §2.9 slot at correct position (after §2.6/§2.7/§2.8 OCCUPIED).
- New §1.1.19 hard invariant: slog-backed; falsifiable via `github.com/charmbracelet/log` import check.

No R5 edits to Part B body. ✓

**6.3 5b.6 Part C (Wails) unchanged.** `PLAN.md:194-195` carries the Wails framing rationale and `rg "Electron" SPEC.md` audit. No R5 edits to Part C. ✓

---

## 7. Independent rg-pattern verification against SPEC.md

Run today (2026-05-16) against current SPEC.md. Note: shell's `rg` is intercepted by RTK proxy and routes to `grep`-style output; line citations confirmed by direct `Read` of cited SPEC.md positions.

**7.1 Negative pattern (AC 2 stale-assignment check).** `rg "DROP_6.*storage adapter\|DROP_7.*ingest pipeline\|DROP_8.*tree-sitter\|DROP_9.*service layer" SPEC.md` — confirmed **4 matches** at SPEC.md:1688 (DROP_6 storage adapter), 1689 (DROP_7 ingest pipeline), 1690 (DROP_8 tree-sitter), 1691 (DROP_9 service layer). All four are the §11.10 single-track list entries that the builder will renumber. Matches spawn-prompt prediction. ✓

**7.2 Positive patterns (AC 2 canonical-assignment check) — today-state.** Result table:

| Pattern | Matches today | Today match site(s) | Post-build expectation |
|---------|---------------|---------------------|------------------------|
| `DROP_8.*[Aa]lgorithm registry` | 0 | — (line 627 has "DROP_8 ... Algorithm-shipping" — phrase order doesn't fit pattern) | ≥1 (builder adds canonical assignment to §11.10) |
| `DROP_9.*[Cc]oncept registry` | 0 | — (line 704 has "concept-registry ... (DROP_9)" — DROP_9 AFTER concept-registry) | ≥1 |
| `DROP_10.*[Ss]hadow` | ≥1 | line 420 ("DROP_10 is the first shadow-implementation drop") | ≥1 (already satisfied; builder's renumber makes it ≥2) |
| `DROP_11.*DGraph adapter` | 0 | — (no SPEC reference to DROP_11 DGraph adapter today; expected per spawn prompt) | ≥1 |
| `DROP_16.*Go` | 0 | — (lines 511/553/566/567/570 use "DROP_16+" generic or with Python/TS contexts) | ≥1 |

Spawn-prompt expectation: "Positive patterns: at least DROP_8/9/10/16 should return ≥1 today (cross-SPEC anchors at SPEC:432/441/553/627/628/704)." **Actual today-state: only DROP_10 returns ≥1.** The cited SPEC cross-refs use canonical DROP_N→concept mappings but in phrasings that don't satisfy the rg pattern as a literal substring (e.g. line 627 has DROP_8 before "Algorithm" but "Algorithm registry" as a phrase is not present; line 704 has concept-registry BEFORE DROP_9). This is **not a defect in AC 2** — AC 2 is a post-build constraint; the builder's renumber will trivially commit canonical phrasing like `**DROP_8**: Algorithm registry skeleton...` to §11.10 that satisfies each positive pattern. AC 2 remains valid as a post-build verification gate.

**See Finding 8.1 below** for related minor advisory on the Part A scope prose's wording.

---

## 8. Findings

**8.1 [Axis: specify-block-well-formedness] [severity: low] AC 2 positive-check rationale prose overstates today-state alignment.**

`PLAN.md:185` and `PLAN.md:201` both claim the positive rg patterns "align with existing SPEC cross-refs at SPEC:432/441/553/627/628/704". The intent is correct (the canonical DROP_N→concept mappings ARE used in those SPEC sites in non-rg-matchable phrasing) but the literal phrasing "align with" implies the rg patterns would already match those sites today — they don't (only DROP_10 matches today; DROP_8/9/11/16 patterns return 0).

This does NOT invalidate AC 2 — AC 2 is a post-build constraint and the builder's renumber will trivially satisfy each pattern.

- **Evidence**: SPEC.md:627 ("DROP_8 ships the registry skeleton ... Algorithm-shipping drops"); SPEC.md:704 ("concept-registry rebuild drop (DROP_9)"); my independent rg-via-grep counts confirm DROP_8/9/11/16 patterns return 0 today.
- **Fix hint**: optional — could tighten Part A prose to "aligns with the canonical DROP_N→concept mappings used in the existing cross-refs at SPEC:432/441/553/627/628/704 (different surface phrasing; same concept assignment)". Not blocking. Builder reads AC 2 itself, not Part A prose, for the verification gate.

**No other findings.**

---

## 9. Missing Evidence

None — every claim verified against PLAN.md or SPEC.md content with direct line citations or `Read` of cited line ranges. POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 canonical ordering independently verified.

---

## 10. Verdict

**Verdict:** PASS

R5 cleanly absorbs all four R3 falsification counter-examples:

- CE-R3.3 HIGH (option-pruning + DROP_6-18 hard floor) — **absorbed**.
- CE-R3.2 MEDIUM (Likely-shape dangling) — **resolved as moot**.
- CE-R3.1 MEDIUM (positive content check) — **absorbed** via 5 positive rg patterns + 1 negative pattern.
- CE-R3.4 LOW (Notes §8 stale references) — **absorbed** via preamble + 4 retroactive updates.

AC count integrity preserved (11 sequential ACs, no gaps, no duplicates). Droplets 5b.1-5b.5 and 5b.6 Parts B + C unchanged from R3 close. Cross-SPEC consistency evidence cited correctly (6 SPEC sites). Dev directive (`feedback_always_lean_clean_consistent` 2026-05-16) referenced as authority for option-pruning decision.

One low-severity advisory (Finding 8.1) on Part A prose's "align with" phrasing — does not block PASS.

---

## 11. Hylla Feedback

N/A — this round verified markdown-only plan files (PLAN.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md); Hylla covers only committed Go code.

---

## TL;DR

- **T1**: AC 2 single-option (option ii) correctly specified with DROP_6-18 hard floor + DROP_3/4/5 retention + negative + 5 positive rg checks.
- **T2**: Part A scope prose carries cross-SPEC consistency rationale citing all 6 evidence sites (SPEC:432/441/553/627/628/704); each site verified by `Read`.
- **T3**: Notes §8 preamble + 4 stale AC references updated to current numbering (one more than spawn-prompt summary of "3" — positive variance).
- **T4**: Notes §9 absorption record covers all 4 R3 CEs + cites `feedback_always_lean_clean_consistent` 2026-05-16 dev directive.
- **T5**: AC count integrity preserved — 11 sequential ACs, no gaps, no duplicates; R5 modifies AC 2 in place.
- **T6**: Droplets 5b.1-5b.5 + 5b.6 Parts B + C unchanged.
- **T7**: Independent rg verification: negative pattern matches 4 stale §11.10 lines as predicted; positive patterns return only DROP_10 today (DROP_8/9/11/16 = 0). Spawn prompt's "DROP_8/9/16 ≥1 today" expectation off; AC 2 still valid as post-build gate.
- **T8**: One low-severity advisory (8.1) on Part A "align with" prose tightness; non-blocking.
- **T9**: No missing evidence.
- **T10**: Verdict PASS, finding count 1 (low), AC count 11.
- **T11**: N/A Hylla feedback — markdown-only review.
