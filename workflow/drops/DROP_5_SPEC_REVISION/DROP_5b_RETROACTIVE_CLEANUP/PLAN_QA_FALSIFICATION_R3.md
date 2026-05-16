# DROP_5b — Plan-QA Falsification (Round 3)

**Verdict:** fail
**Round:** 3
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-16
**Plan under review:** post-R4 (`PLAN.md` rev 2026-05-16 — R4 absorbed UN-R2-1 into 5b.6 Part A as new AC 2; old ACs 2-10 shifted to ACs 3-11). 5b.6 total ACs: 11. Drop total ACs: 40 (6+6+6+5+6+11).
**Round scope:** attack R4 absorption only. Per orchestrator brief, R1- and R2-refuted attacks (5b.1-5b.5 audit, droplet decomposition shape, sequential chain, _BLOCKERS.toml, §-slot collisions for §1.1.19/§2.9/§11.11, Wails) are out of bounds.

---

## §1. R4-absorption attack sweep

10 attack axes from spawn brief. Each attempted with concrete evidence from current PLAN.md / SPEC.md / POLYGLOT_GDD_DESIGN_NOTES.md.

### Attack B1 — AC 2 degenerate satisfaction (CONFIRMED, MEDIUM, unmitigated)

**Claim under attack:** PLAN.md:199-202 AC 2 admits options (i) cross-ref replacement OR (ii) full renumber, with post-build constraint `rg "DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer" SPEC.md = 0 matches`.

**Attack:** can a builder satisfy the rg-zero-matches constraint via a third path, e.g. appending a DISCLAIMER footnote to §11.10 ("the following list is stale; see POLYGLOT Part XII.2") WITHOUT removing the stale numbering or replacing it?

**Concrete repro:** the post-build rg pattern only checks for ABSENCE of the four exact phrases (`DROP_6.*storage adapter`, etc.). A builder who appends a disclaimer sentence ABOVE the list but does NOT delete the list itself would FAIL the rg check (the list lines remain, so the patterns still match). Good. So the rg constraint mechanically forces deletion or transformation of the list — degenerate "disclaimer only" path is blocked by the rg constraint.

However, a different degenerate path: builder removes ONLY the four discriminating phrases (e.g. replaces "DROP_6: storage adapter" with "DROP_6: foundation work") while keeping the rest of the 14-item list AND its incorrect drop ordering. rg returns 0 matches (phrases removed) BUT §11.10 still carries stale single-track ordering with DROP_5 → 6 → 7 → 8 → 9 → 10 → 11 → 12 → 13 → 14 → 15 → 16 (POLYGLOT says DROP_5 → 6 → 7 → 8 → 9 → 10 → 11 → 11.5 → 12-15 doc adapters → 16-18 first-wave langs → 19-21 GDD → 22-28 second-wave → 29+ algos → 30+ re-review → 31+ auth → DROP_X release).

**Severity:** MEDIUM. The rg constraint is too narrow — it only catches the four specific phrase collisions UN-R2-1 originally flagged, not the broader stale-numbering condition. A builder optimizing for rg-pass-through can land §11.10 with non-canonical drop topology that nevertheless passes AC 2.

**Mitigation:** strengthen AC 2 either by (a) making the rg pattern exhaustive (e.g. add `DROP_10.*MCP server|DROP_16.*hosted API|DROP_12.*cross-artifact|DROP_15.*Tillsyn dogfood`), (b) adding a positive-content AC: option (ii) path must produce `rg "DROP_8.*Algorithm registry|DROP_16.*Go language adapter" SPEC.md ≥ 1 match`, or (c) adding plain-prose constraint: "if option (ii) is chosen, the renumbered list MUST match POLYGLOT Part XII.2 lines 707-732 verbatim or be a strict subset thereof."

**Verdict:** CONFIRMED, MEDIUM, unmitigated.

---

### Attack B2 — rg pattern false-positive verification (REFUTED — pattern is clean in current SPEC)

**Claim under attack:** PLAN.md:200,202 rg pattern `DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer` may produce false positives outside §11.10.

**Live execution:** `rg -n "DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer" SPEC.md` returns:

```
1688: 4. **DROP_6**: storage adapter (DGraph; multi-graph registry per §3.6).
1689: 5. **DROP_7**: ingest pipeline foundation (...).
1690: 6. **DROP_8**: per-language tree-sitter adapters (...).
1691: 7. **DROP_9**: service layer per DROP_1 §6.2 (...).
```

All four matches are inside §11.10 (lines 1685-1698). Zero false positives elsewhere. Verified by independent `rg "storage adapter|ingest pipeline|tree-sitter|service layer" SPEC.md` — phrases like "tree-sitter" appear ~20+ times in §6.X polyglot-tree-sitter-ingestion area but never preceded by `DROP_8.*` within the same line. Pattern is correctly discriminating.

PLAN.md:200 commentary ("§4.2.x uses 'adapter drops (DROP_16+)' form only, without 'storage adapter' or 'ingest pipeline' phrasing") matches the live behavior — §4.2.x and §6.X reference DROPs in different phrasing that doesn't trigger the pattern.

**Verdict:** REFUTED. rg pattern is clean.

---

### Attack B3 — AC numbering shift integrity (REFUTED — content faithfully preserved)

**Claim under attack:** R4 shifted old ACs 2-10 to ACs 3-11. Read content of ACs 3-11 and verify against R3-state ACs 2-10.

**Evidence — compare PLAN.md (post-R4) ACs 3-11 against R3-state ACs 2-10 (per PLAN_QA_FALSIFICATION_R2.md content snapshots and prior PLAN_QA_PROOF.md tables):**

| R4 AC# | R3 AC# | Content (post-R4) | Drift? |
|---|---|---|---|
| 3 | 2 | `rg "XII\.2\|POLYGLOT_GDD_DESIGN_NOTES" SPEC.md ≥1 in §11 area` | None |
| 4 | 3 | `rg "DROP_6F\|DROP_7F\|DROP_8F" SPEC.md ≥3` | None |
| 5 | 4 | Dual `Rebuild Logger port specification` + `^### 2\.9 ` | None |
| 6 | 5 | `rg "log/slog" SPEC.md ≥1` | None |
| 7 | 6 | `rg "§1\.1\.19" SPEC.md ≥1` | None |
| 8 | 7 | §2.4 Logger entry clarifies + cross-refs §2.9 + §1.1.19 | None |
| 9 | 8 | `rg "Electron" SPEC.md` all in parenthetical | None |
| 10 | 9 | Re-anchor list §1.1.18, §11.10, §11.11, §2.4, §2.5, §2.8 | None |
| 11 | 10 | No §1.1.17/§7 anchors needed for new content | None |

Content faithfully preserved across renumber. The R2 falsification file's verbatim quotes of these ACs (e.g. AC 4 dual-rg condition at A1 evidence — now AC 5; AC 9 re-anchor list at A4 evidence — now AC 10) match the post-R4 text exactly modulo number.

**Verdict:** REFUTED.

---

### Attack B4 — Cross-reference within 5b.6 ACs to "AC 2" that now mean different content (REFUTED — none found)

**Claim under attack:** if any 5b.6 AC contained an internal "per AC 2" or "per AC N" cross-ref where N got renumbered, the reference now points at the wrong AC.

**Evidence:** scanned PLAN.md:197-211 (5b.6 AC block) for internal "AC N" references. None present — each AC stands alone with rg patterns or prose without cross-referencing sibling ACs by number.

**Verdict:** REFUTED.

---

### Attack B5 — Notes section cross-refs to 5b.6 ACs by number (CONFIRMED, LOW, unmitigated)

**Claim under attack:** Notes §8 (R3 revision record, PLAN.md:301-329) references 5b.6 ACs by their R3 numbering ("AC 4", "AC 9"). After R4 renumbering, those references now point at DIFFERENT ACs.

**Concrete file:line evidence:**
- PLAN.md:316 (Notes §8 CE-1 absorption): *"AC 4 rewritten to content-bearing form: `rg -n 'Rebuild Logger port specification' SPEC.md ≥ 1` AND `rg -n '^### 2\.9 ' SPEC.md = 1`."* — this content is now at **AC 5** post-R4 (verified PLAN.md:205). Notes §8 still says "AC 4" — stale reference.
- PLAN.md:328-329 (Notes §8 CE-4 absorption): *"AC 9 previously named §11.10 / §11.11 / §2.4 / §2.5 but omitted §1.1.18 ... Resolution: AC 9 amended to include §1.1.18 and §2.8 in re-anchor list."* — this content is now at **AC 10** post-R4 (verified PLAN.md:210). Notes §8 still says "AC 9" — stale reference.
- PLAN.md:335-336 (Proof informational 1.2): *"AC 9 process-vs-outcome shape: Informational only; consistent with earlier droplet AC pattern."* — refers to the re-anchor AC, now AC 10. Stale.

**Severity:** LOW. Notes §8 is the R3 revision record — a historical/audit log. Builder reading the 5b.6 AC block at lines 197-211 does NOT rely on Notes §8's AC-number references. However, a future planner / reviewer doing a sweep will read Notes §8 and mis-resolve "AC 4" → current AC 4 (the FE track drops AC) which is the wrong content. This is an audit-trail integrity issue, not a build-blocking one.

**Mitigation:** PLAN.md Notes §8 should either (a) add a parenthetical "(now AC 5)" / "(now AC 10)" to each stale AC-number reference; (b) add a new Notes §9 R4 revision record header that explicitly notes "ACs 2-10 → ACs 3-11; all 'AC N' references in Notes §8 are pre-R4 numbering"; (c) leave-as-is is acceptable since R3 record is historical, but at minimum a one-line preamble to §8 stating "Pre-R4 AC numbering applies in this section" would prevent mis-resolution.

**Verdict:** CONFIRMED, LOW, unmitigated.

---

### Attack B6 — Option (i) cross-ref path completeness (CONFIRMED, MEDIUM, unmitigated)

**Claim under attack:** PLAN.md:200 AC 2 option (i) admits replacing §11.10's 14-item numbered list with "a one-sentence cross-ref". But §11.10's intro prose (SPEC:1683-1684) is:

> *"The rebuild's drop sequence is rebuild-drop scope, not SPEC scope. SPEC names what each drop must produce; the planner subagent at each drop's Phase 1 emits droplets. Likely shape:"*

The phrase "Likely shape:" is a colon-terminated lead-in that semantically REQUIRES a following list or shape description. If the list is replaced with "POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 is the canonical drop sequence...", the "Likely shape:" lead-in is left dangling.

**Concrete repro:** post-build SPEC §11.10 under option (i) would read:
```
### 11.10 Drop sequence (proposed; subject to dev direction)

The rebuild's drop sequence is rebuild-drop scope, not SPEC scope. SPEC names what each drop must produce; the planner subagent at each drop's Phase 1 emits droplets. Likely shape:

POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 is the canonical drop sequence and numbering; SPEC §11.10 is non-authoritative for drop ordering.

Drop sequence may evolve; this captures one valid shape. Each rebuild drop runs the cascade workflow (Plan → plan-QA → discuss → build → build-QA → verify → closeout).
```

This is awkward: "Likely shape:" is now followed by a meta-statement that says "look elsewhere" rather than a shape description. Also, the trailing prose "Drop sequence may evolve; this captures one valid shape" no longer makes sense — there is no "this" to refer to.

Additionally: §11.10's section header itself is `### 11.10 Drop sequence (proposed; subject to dev direction)`. PLAN.md:184 explicitly directs builder to PRESERVE the "proposed; subject to dev direction" qualifier. Option (i) leaves a near-empty section with a self-contradicting header (the section is named "Drop sequence" but its body says "see elsewhere for the drop sequence").

**Severity:** MEDIUM. Option (i) produces structurally awkward SPEC text. Option (ii) (full renumber) avoids this issue entirely.

**Mitigation:** AC 2 option (i) should either (a) specify rewriting the intro prose ("Likely shape:" → "Drop sequence is tracked outside SPEC:") and trailing prose; (b) specify deleting §11.10 entirely instead of leaving a near-empty section; or (c) be removed from AC 2, leaving only option (ii) (full renumber). Given the broader consistency finding in B7, option (ii) is the only structurally clean choice.

**Verdict:** CONFIRMED, MEDIUM, unmitigated.

---

### Attack B7 — Option (ii) renumber upper bound + cross-SPEC consistency (CONFIRMED, HIGH, unmitigated)

**Claim under attack:** PLAN.md:201 AC 2 option (ii) says *"Update §11.10's numbered list to match POLYGLOT Part XII.2's canonical 33-drop assignments (DROP_6=Logger port, DROP_7=StoragePort interface, ..., DROP_16=Go language adapter, etc.)"*. The "etc." leaves the upper bound unspecified.

**Concrete repro:** POLYGLOT Part XII.2 (lines 711-770) has 27 numbered entries (DROP_6 through DROP_31+ plus DROP_X) PLUS non-integer DROP_11.5, DROP_29+, DROP_30+, DROP_31+, DROP_X+1+, DROP_X+2+, DROP_X+3+. SPEC §11.10's current list has exactly 14 items (DROP_3 through DROP_16). Builder needs to know:

- Does "match Part XII.2" mean: (a) replace all 14 items with the first 14 POLYGLOT entries (DROP_6 through DROP_18-ish)? But §11.10 starts at DROP_3, not DROP_6 — POLYGLOT XII.2 doesn't enumerate DROP_3, 4, 5. So the first 3 items have no POLYGLOT mapping.
- Or: (b) include ALL ~27 POLYGLOT entries plus DROP_3/4/5 prefix = ~30 items?
- Or: (c) shrink §11.10 to a key-milestones-only list (e.g. DROP_6, DROP_11, DROP_16, DROP_21, DROP_X)?

AC 2 option (ii) gives no upper bound. Builder will guess.

**Cross-SPEC consistency finding (HIGH severity):** the rest of SPEC.md already uses POLYGLOT-canonical numbering for cross-refs. Live `rg`:
- SPEC:553: *"adapter drops (DROP_16+)"* — POLYGLOT DROP_16 = Go language adapter (consistent).
- SPEC:627: *"DROP_8 ships the registry skeleton"* — POLYGLOT DROP_8 = Algorithm registry skeleton (consistent).
- SPEC:628: *"deferred to DROP_8"* — same (consistent).
- SPEC:704: *"deferred to the concept-registry rebuild drop (DROP_9)"* — POLYGLOT DROP_9 = Concept registry (consistent).
- SPEC:432: *"validate at DROP_10"* — POLYGLOT DROP_10 = Shadow-graph validation drop (consistent).
- SPEC:441: *"does not pass DROP_10 validation"* — same (consistent).

ALL six DROP_N cross-refs outside §11.10 use POLYGLOT canonical numbering. §11.10's stale list is the ONLY non-canonical site in SPEC.md.

**Implication:** under option (i) (cross-ref replacement), SPEC remains internally consistent (§11.10 says "see POLYGLOT" while other sections reference POLYGLOT-numbered drops as canonical). Under option (ii) (renumber), the renumbered §11.10 matches existing cross-refs IF AND ONLY IF builder picks the same POLYGLOT numbering. If builder accidentally renumbers to a NON-POLYGLOT scheme (e.g. preserving DROP_3-16 sequential window but with different content assignments), §11.10 would conflict with SPEC:553/627/704/432/441.

AC 2 doesn't surface this — builder picking option (ii) needs explicit guidance that §11.10's renumber MUST match POLYGLOT exactly to preserve the existing cross-ref consistency.

**Severity:** HIGH. Option (ii) under-specified upper bound + cross-SPEC consistency risk. A builder who chooses option (ii) without realizing SPEC:627 and friends already reference POLYGLOT-canonical numbering could land an inconsistent §11.10.

**Mitigation:** AC 2 option (ii) needs:
1. Explicit upper bound: "renumber to enumerate POLYGLOT XII.2 entries 1-7 (foundation layer DROP_6-11.5) + section headers for doc adapter / first-wave language / GDD primitives / second-wave language / algorithm-registrations / auth-cloud-release waves, naming only the wave-anchor drops (DROP_12, DROP_13, DROP_16, DROP_19, DROP_22, DROP_29+, DROP_31+, DROP_X) for each wave."
2. Explicit consistency constraint: post-build AC verifies `rg "DROP_8.*[Aa]lgorithm registry|DROP_9.*[Cc]oncept registry|DROP_10.*[Ss]hadow-graph|DROP_16.*Go.*adapter" SPEC.md ≥ 4 matches` if option (ii) was chosen — confirming the renumber aligns with existing SPEC cross-refs.

**Verdict:** CONFIRMED, HIGH, unmitigated.

---

### Attack B8 — Line-citation staleness in 5b.6 builder brief (REFUTED — re-anchor discipline catches this)

**Claim under attack:** 5b.6 is BLOCKED BY 5b.5 (PLAN.md:176). 5b.6 builder runs LAST after 5b.1-5b.5. Line citations in 5b.6 brief (SPEC.md:1685-1698 for §11.10 per PLAN.md:185) will be STALE by 5b.6 dispatch time.

**Evidence — current AC 10 (re-anchor) PLAN.md:210:**

> *"10. Builder re-anchors against current §1.1.18, §11.10, §11.11, §2.4, §2.5, §2.8 positions after 5b.5's edits (do NOT rely on pre-5b-5 line numbers 43, 1649, 1670, 150, 164, 199 literally — re-read to find current positions). §1.1.19 appends after §1.1.18; §2.9 appends after §2.8."*

AC 10 names §11.10 in the re-anchor list and explicitly tells builder NOT to rely on pre-5b-5 line numbers. Builder is mandated to `rg`/`Read` §11.10's current line range before editing. The "SPEC.md:1685-1698" citation in PLAN.md:185 (Part A prose) is paired with the explicit re-find instruction "re-find line numbers after 5b.5 edits" inline in the same Part A paragraph.

The re-anchor discipline (also at PLAN.md:184 Part A inline: *"verified at SPEC.md:1685-1698 post-5.6 close; re-find line numbers after 5b.5 edits"*) catches the staleness.

**Verdict:** REFUTED. AC 10 + Part A inline re-find instruction explicitly mandate re-anchor before edit.

---

### Attack B9 — UN-R2-1 scope-creep into 5b.6 (REFUTED — dev decision is explicit)

**Claim under attack:** UN-R2-1 emerged from 5b.2 R2 falsification. PLAN.md Notes §7 line 305 says original UN-R2-1 routing was "surface in REFINEMENTS.md for post-MVP SPEC harmonization". R4 absorbs into 5b.6. Was UN-R2-1 truly out-of-scope earlier but now in-scope, or is this scope-creep?

**Evidence:**
- UN-R2-1 surfaced from 5b.2 R2 falsification on 2026-05-15.
- Dev decision 2026-05-16 (per PLAN.md:305-306): *"option (a) — add AC to cover DROP_X reconciliation in same 5b.6 builder round. Original UN-R2-1 routing ('surface in REFINEMENTS.md for post-MVP SPEC harmonization') superseded by this dev decision."*

The collision site is SPEC §11.10 — which is ALREADY in 5b.6's scope (Part A reframes §11.10). Adding the DROP_X numbering fix to the same droplet that already touches §11.10 is logically cohesive — single droplet, single section, one builder pass. This is NOT scope-creep; it is scope-consolidation. The original "defer to REFINEMENTS.md" routing was a workaround when no in-flight droplet was touching §11.10. Now that 5b.6 IS touching §11.10, absorbing the collision fix is the cleaner choice.

The dev decision is explicit and post-dates the original routing. PLAN.md:305-306 records it cleanly.

**Verdict:** REFUTED. Dev-decision-explicit absorption; not scope-creep.

---

### Attack B10 — R4 in-place edit integrity (Parts B + C + ACs 3-11) (REFUTED for content; one stale Notes §-record found — covered in B5)

**Claim under attack:** R4 in-place edit on PLAN.md may have damaged R3-state Parts B + C + ACs 3-11.

**Evidence — diff baseline against R2 falsification file's verbatim quotes:**

- **Part A header line** (PLAN.md:180): "§11.10 + §11.11 reframe (parallel-track model per Part XII.2)" — unchanged from R3.
- **Part A intro** (PLAN.md:181-183): unchanged from R3.
- **Part A append-only / no-restructure clause** (PLAN.md:183): unchanged from R3 (matches R2 PLAN_QA_FALSIFICATION verbatim quote at A2 evidence).
- **Part A new DROP_X numbering bullet** (PLAN.md:185): NEW R4 addition — fits at end of Part A bullet list cleanly.
- **Part B** (PLAN.md:187-192): three paragraphs covering §2.4 amendment + new §2.9 + new §1.1.19 — content matches R3 PLAN_QA_PROOF table verbatim quotes.
- **Part C** (PLAN.md:194-195): Wails audit content unchanged from R3.
- **AC 1** (PLAN.md:198): Track 1/Track 2 — unchanged.
- **AC 2** (PLAN.md:199-202): NEW R4 — DROP_X numbering reconciliation.
- **ACs 3-11** (PLAN.md:203-211): content matches R3 ACs 2-10 verbatim (per B3 above).
- **Verification mage target** (PLAN.md:213): unchanged.

R4 in-place edit appears surgical and content-preserving. The only stale-reference issue is Notes §8's AC-number references (covered in B5).

**Verdict:** REFUTED for content integrity. Stale Notes §8 references handled in B5.

---

## §2. Counterexamples

### CE-R3.1 — AC 2 rg constraint too narrow → degenerate pass (CONFIRMED, MEDIUM, unmitigated)

Promoted from B1. **File:line:** PLAN.md:200, AC 2 rg pattern.

**Repro:** builder renames stale phrases in §11.10 (e.g. "DROP_6: storage adapter" → "DROP_6: foundation work") without correcting the stale single-track topology. rg returns 0 matches; AC 2 passes; §11.10 still wrong.

**Fix recommendation:** strengthen AC 2 either by (a) exhaustive rg pattern covering DROP_10/12/15/16, (b) positive-content rg requiring POLYGLOT-canonical assignments, or (c) plain-prose constraint pinning option (ii) to "POLYGLOT XII.2 lines 707-732 verbatim or strict subset thereof."

**Severity:** MEDIUM. Build-blocking: borderline — degenerate pass is possible but unlikely in good-faith builder execution. Plan-completeness-blocking: yes — AC 2 should constrain the success state, not just the failure state.

---

### CE-R3.2 — Option (i) cross-ref path leaves §11.10 structurally awkward (CONFIRMED, MEDIUM, unmitigated)

Promoted from B6. **File:line:** PLAN.md:200, AC 2 option (i).

**Repro:** under option (i), §11.10 becomes:
```
### 11.10 Drop sequence (proposed; subject to dev direction)

[intro prose ending in "Likely shape:"]

POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 is the canonical drop sequence...

Drop sequence may evolve; this captures one valid shape...
```
"Likely shape:" lead-in dangles; "this captures one valid shape" has no "this" referent.

**Fix recommendation:** AC 2 option (i) needs to either (a) specify rewriting intro + trailing prose to make the cross-ref a clean replacement, (b) specify deleting §11.10 entirely, or (c) remove option (i) and leave only option (ii). Combined with B7 finding (option (ii) is the only structurally clean choice given cross-SPEC consistency), the cleanest mitigation is to drop option (i).

**Severity:** MEDIUM. Build-blocking: no. Plan-completeness-blocking: yes — option (i) as specified leaves a structurally awkward SPEC section.

---

### CE-R3.3 — Option (ii) under-specified upper bound + cross-SPEC consistency risk (CONFIRMED, HIGH, unmitigated)

Promoted from B7. **File:line:** PLAN.md:201, AC 2 option (ii).

**Repro:** AC 2 option (ii) says "match Part XII.2's canonical 33-drop assignments (DROP_6=Logger port, ..., DROP_16=Go language adapter, etc.)". "etc." leaves upper bound unspecified. POLYGLOT XII.2 has ~27 numbered entries + ~7 non-integer entries (DROP_11.5, DROP_29+, etc.). SPEC §11.10 currently has 14 items (DROP_3-16). Builder cannot determine: full enumeration (~30 items)? Match-current-window (DROP_3 + canonical DROP_6-16)? Wave-anchors only?

**Live SPEC cross-ref evidence (HIGH-severity consistency risk):**
- `rg "DROP_8|DROP_9|DROP_10|DROP_16" SPEC.md` outside §11.10 returns matches at SPEC:432, 441, 553, 627, 628, 704 — ALL using POLYGLOT-canonical numbering.
- If builder renumbers §11.10 to a non-POLYGLOT scheme (e.g. preserving DROP_3-16 window with different content assignments), §11.10 conflicts with SPEC:553 ("adapter drops DROP_16+"), SPEC:627 ("DROP_8 ships the registry skeleton"), SPEC:704 ("concept-registry rebuild drop DROP_9"), SPEC:432/441 ("validate at DROP_10").

**Fix recommendation:** AC 2 option (ii) needs:
1. Explicit upper bound — e.g. "renumber to enumerate POLYGLOT XII.2 foundation layer (DROP_6-11.5 = 7 items) plus wave-anchor drops for each subsequent wave (DROP_12 doc adapters, DROP_16 first-wave langs, DROP_19 GDD, DROP_22 second-wave langs, DROP_29+ algos, DROP_31+ auth-cloud, DROP_X release)."
2. Positive consistency constraint — post-build `rg "DROP_8.*[Aa]lgorithm registry|DROP_9.*[Cc]oncept registry|DROP_10.*[Ss]hadow-graph|DROP_16.*Go.*adapter" SPEC.md ≥ 4` confirming alignment with existing cross-refs.

**Severity:** HIGH. Build-blocking: yes — under-specified option (ii) admits a builder choice that breaks existing SPEC cross-ref consistency. Plan-completeness-blocking: yes — AC 2 must constrain option (ii) to match POLYGLOT canonically.

---

### CE-R3.4 — Notes §8 AC-number references stale post-R4 (CONFIRMED, LOW, unmitigated)

Promoted from B5. **File:line:** PLAN.md:316 ("AC 4 rewritten"), PLAN.md:328-329 ("AC 9 previously named ... AC 9 amended"), PLAN.md:335-336 ("AC 9 process-vs-outcome shape").

**Repro:** Notes §8 was authored in R3 using R3 numbering. R4 renumbered ACs 2-10 → 3-11. Notes §8's "AC 4" references now point at AC 4 in R4 (the FE-track-drops AC), not at AC 5 (the Logger AC). Future planner reading Notes §8 will mis-resolve.

**Fix recommendation:** (a) add parenthetical "(now AC 5)" / "(now AC 10)" to each stale reference; (b) add new Notes §9 R4 revision record with explicit note "all AC-number references in Notes §8 are pre-R4 numbering"; or (c) prepend a one-line preamble to Notes §8: "Pre-R4 AC numbering applies in this section; ACs 2-10 shifted to ACs 3-11 in R4 — see Notes §7 R4 addition."

**Severity:** LOW. Audit-trail integrity issue; not build-blocking.

---

## §3. Summary

**Verdict: FAIL** (3 CONFIRMED unmitigated CEs with at least one HIGH severity).

Counterexample inventory:
- **HIGH unmitigated**: 1 (CE-R3.3 — option (ii) under-specified + cross-SPEC consistency risk).
- **MEDIUM unmitigated**: 2 (CE-R3.1 — AC 2 rg too narrow; CE-R3.2 — option (i) structurally awkward).
- **LOW unmitigated**: 1 (CE-R3.4 — Notes §8 stale AC-number references).
- **REFUTED**: 6 (Attacks B2, B3, B4, B8, B9, B10).

**rg pattern verification result:** R4's rg pattern (`DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer`) is **clean** — 4 matches, all inside §11.10 (SPEC:1688-1691). Zero false positives elsewhere in SPEC.md. (B2 REFUTED.)

**Cross-SPEC consistency finding (load-bearing):** §11.10 is the ONLY non-canonical-numbering site in SPEC.md. SPEC:432, 441, 553, 627, 628, 704 ALL use POLYGLOT-canonical drop numbering. This finding makes option (ii) (full renumber to POLYGLOT) structurally preferable to option (i) (cross-ref replacement) — option (ii) preserves SPEC's existing internal consistency while option (i) leaves a near-empty section with dangling lead-in prose. AC 2 should reflect this preference.

**R4 absorption quality:** AC numbering shift is content-preserving (B3 REFUTED). R4 in-place edit did not damage Parts B + C + ACs 3-11 (B10 REFUTED). UN-R2-1 scope absorption is dev-decision-explicit (B9 REFUTED). The R4 failures are concentrated in AC 2 itself — the AC that absorbed UN-R2-1 is under-specified on both option paths and on the rg constraint discrimination power.

**Recommended planner R5 absorption:**
1. **CE-R3.3 (HIGH)** — tighten AC 2 option (ii): explicit upper bound + positive consistency rg check. Strongly consider dropping option (i) entirely; cross-SPEC evidence makes option (ii) the only structurally clean choice.
2. **CE-R3.2 (MEDIUM)** — if option (i) is retained, specify intro + trailing prose rewrite OR specify §11.10 deletion.
3. **CE-R3.1 (MEDIUM)** — strengthen AC 2 rg constraint with exhaustive pattern OR positive-content AC.
4. **CE-R3.4 (LOW)** — add Notes §8 preamble or per-reference parenthetical to disambiguate pre-R4 AC numbering.

Builder Phase 4 should not start on 5b.6 with current AC 2 wording. Earlier droplets 5b.1-5b.5 (which are unaffected by R4 absorption) are independent and could dispatch in parallel-tolerant chain order, but per the sequential `blocked_by` chain (PLAN.md:219-221), 5b.6 is gated on 5b.5; the R5 absorption can happen during the 5b.1-5b.5 build window.

---

## §4. Hylla Feedback

N/A — this plan-QA round touched non-Go files only (PLAN.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md, PLAN_QA_FALSIFICATION_R2.md). Per project CLAUDE.md "Non-Go code (markdown, TOML, YAML, magefile, SQL, etc.): use Read, Grep, Glob, Bash directly. Hylla doesn't cover non-Go files," Hylla MCP correctly bypassed.

---

## §5. Unknowns routed back to orchestrator

- **U-R3.1**: option (i) vs option (ii) — should AC 2 retain both options or pin to option (ii) only? Cross-SPEC consistency evidence (B7) suggests option (ii) is the only structurally clean choice given six existing POLYGLOT-canonical cross-refs in SPEC outside §11.10. Orchestrator should surface this to dev with the consistency-evidence summary before R5 absorption; dev may prefer option (i) for non-authoritative-list framing OR option (ii) for full consistency.
- **U-R3.2**: if option (ii) is selected, what upper bound? Three candidates: (a) foundation-only (7 items DROP_6-11.5), (b) wave-anchor list (~10-12 items), (c) full enumeration (~30 items). Dev call required.
- **U-R3.3**: CE-R3.4 (Notes §8 stale references) — orchestrator can mechanically fix in R5 absorption, or defer to closeout Phase 7. Either is acceptable since it's audit-trail-only.

---

## §6. Closing certificate

- **Premises**: R4 absorbed UN-R2-1 by adding new AC 2 in 5b.6 Part A (DROP_X numbering reconciliation, two-option path); old ACs 2-10 shifted to ACs 3-11; total 5b.6 ACs = 11; drop total ACs = 40. New post-build rg constraint added to AC 2.
- **Evidence**: independent reads of PLAN.md (post-R4) lines 169-211 + Notes §7 R4 record + Notes §8 R3 record; SPEC.md §11.10 (lines 1680-1700) live execution of R4 rg pattern (4 matches, all in-scope); SPEC.md cross-SPEC `rg "DROP_8|DROP_9|DROP_10|DROP_16"` showing 6 POLYGLOT-canonical cross-refs at SPEC:432, 441, 553, 627, 628, 704; POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 (lines 707-786) full canonical-numbering listing; PLAN_QA_FALSIFICATION_R2.md verbatim AC content quotes for R3-to-R4 drift comparison.
- **Trace or cases**: 10 R4-specific attack axes B1-B10 from spawn brief; each attempted with concrete file:line evidence. 6 REFUTED (B2 rg pattern clean; B3 AC content preserved; B4 no internal AC cross-refs; B8 re-anchor discipline catches line drift; B9 dev-decision-explicit absorption; B10 in-place edit content-clean). 4 CONFIRMED (B1 rg too narrow; B5 Notes §8 stale; B6 option (i) awkward; B7 option (ii) under-specified + cross-consistency risk).
- **Conclusion**: FAIL — 3 unmitigated CEs requiring R5 absorption: 1 HIGH (CE-R3.3 option (ii) + cross-SPEC consistency), 2 MEDIUM (CE-R3.1 rg too narrow, CE-R3.2 option (i) awkward), 1 LOW (CE-R3.4 Notes §8 stale).
- **Unknowns**: U-R3.1 (retain both options or pin to (ii)?); U-R3.2 (option (ii) upper bound?); U-R3.3 (Notes §8 fix timing).
