# Plan-QA Proof Review — DROP_5b Round 3

**Drop:** DROP_5b retroactive cleanup
**Round:** 3 (Phase 2 after R3 + R4 planner cycles; R4 absorbed UN-R2-1)
**Reviewer:** go-qa-proof-agent (subagent, opus)
**Date:** 2026-05-16
**Target PLAN.md:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` (post-R4 state, commit `dbd92d0`)
**Sibling:** `PLAN_QA_FALSIFICATION_R3.md` (separate spawn)
**Verdict: pass**
**Global-sweep flag:** no
**Findings count:** 2 (1 medium, 1 low)
**AC count for 5b.6 (confirmed):** 11

---

## Scope of Round 3 Review

R3 (initial) had landed prior; R4 was an in-place absorption of UN-R2-1 (DROP_X numbering collision surfaced by 5b.2 R2 falsification, dev decision 2026-05-16 to absorb in 5b.6 rather than defer to REFINEMENTS.md). This Round 3 plan-QA proof reviews the R4 delta plus regression-tests the prior-round state.

**R4 delta scope** (verified via `git diff dbd92d0~1 dbd92d0`, 16 insertions / 9 deletions in 3 hunks):

1. **Part A scope** (line 185 insertion): new bullet describing the SPEC.md §11.10 vs POLYGLOT Part XII.2 DROP_X collision.
2. **AC block rewrite** (lines 199-211 substitution): new AC 2 with two builder options + post-build constraint; old ACs 2-10 renumbered to 3-11.
3. **Notes §7 R4 addition** (line 306 insertion): paragraph recording UN-R2-1 absorption and renumbering.

Droplets 5b.1-5b.5, §3 dependency chain, Notes §1-§6, and Notes §8 are UNCHANGED.

---

## Verification Pass — Eight Required Checks

### Check 1 — AC 2 (new, DROP_X reconciliation): two options + rg-verifiable constraint

**Claim**: AC 2 names both option (i) cross-ref replacement AND option (ii) full renumber as admissible, with the same `rg`-verifiable post-build constraint.

**Evidence**: PLAN.md lines 199-204 (Read).

> "2. **[R4 — DROP_X numbering reconciliation]** §11.10's stale single-track DROP_N assignments are eliminated. Builder picks ONE of:
>   - **(i) Cross-ref replacement**: Replace §11.10's 14-item numbered list with a one-sentence cross-ref ... Verify: `rg "DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer" SPEC.md` returns 0 matches ...
>   - **(ii) Renumber to match Part XII.2**: Update §11.10's numbered list to match POLYGLOT Part XII.2's canonical 33-drop assignments (DROP_6=Logger port, DROP_7=StoragePort interface, DROP_8=Algorithm registry skeleton, DROP_9=Concept registry+canonical-ID, DROP_16=Go language adapter, etc.) ... Verify: same `rg` pattern returns 0 matches.
>   - Post-build constraint (either path): `rg "DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer" SPEC.md` returns **0 matches** — the collision with POLYGLOT Part XII.2 is resolved."

**Cross-check**:
- Pattern is concrete, content-bearing (not line-number-anchored). Robust to line-number shifts from 5b.1-5b.5 edits.
- Both options have identical post-build verification. ✓
- Anti-false-positive note included: "§4.2.x uses 'adapter drops (DROP_16+)' form only, without 'storage adapter' or 'ingest pipeline' phrasing". Verified via rg below.

**Verification of current rg state** (pre-build, against current SPEC.md):
```
$ rg -n "DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer" SPEC.md
1688:4. **DROP_6**: storage adapter (DGraph; multi-graph registry per §3.6).
1689:5. **DROP_7**: ingest pipeline foundation (structural + enrichment + embeddings; forward-only per §3.7).
1690:6. **DROP_8**: per-language tree-sitter adapters (Go + Python + TypeScript / JavaScript + Rust per §6.5; sub-drops per language; markdown adapter per §6.6 with ta-inspired hand-rolled scanner option per §6.7).
1691:7. **DROP_9**: service layer per DROP_1 §6.2 (`internal/service/{search,artifact,refs,nav,node,run,ingest}/` + `graph_edit/` + `shadow/` + `chat/`).
```
**4 matches today**, exactly the §11.10 stale slots the AC is designed to eliminate. Post-build target = 0. Yes/no verifiable. ✓

**Cross-check of "service layer" / "ingest pipeline" false-positive risk**:
- `rg "service layer" SPEC.md` → 2 matches: line 1691 (in stale §11.10) + line 284 ("share handler bodies via the service layer" — no DROP_9 anchor on same line, so AC 2's pattern correctly excludes it).
- `rg "ingest pipeline" SPEC.md` → 2 matches: line 1689 (stale §11.10) + line 23 ("reingest pipeline" — no DROP_7 anchor on same line, so AC 2's pattern correctly excludes it).

Pattern discrimination is sound. **PASS.**

### Check 2 — AC count integrity (sequential 1-11, no gaps, no duplicates)

**Claim**: AC count for 5b.6 = 11; numbering sequential 1-11.

**Evidence**: PLAN.md lines 198-211 (Read). Verified ACs 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11 present in order. No gap; no duplicate.

**PASS.**

### Check 3 — ACs 3-11 preserve R3 ACs 2-10 verbatim

**Claim**: New AC 2 inserted; old ACs 2-10 (R3 numbering) renumbered to ACs 3-11 (R4 numbering) with content preserved.

**Evidence**: `git diff dbd92d0~1 dbd92d0` shows 9 deletions of `2.`, `3.`, ..., `10.` numbered ACs and 9 corresponding re-additions as `3.`, `4.`, ..., `11.` — with identical body text. Spot-check:

- R3 AC 2 = R4 AC 3: `rg "XII\.2\|POLYGLOT_GDD_DESIGN_NOTES" SPEC.md` returns ≥1 match. ✓ (verbatim match)
- R3 AC 6 = R4 AC 7: `rg "§1\.1\.19" SPEC.md` returns ≥1 match. ✓ (verbatim match)
- R3 AC 9 = R4 AC 10: Builder re-anchors against current §1.1.18, §11.10, §11.11, §2.4, §2.5, §2.8 positions ... ✓ (verbatim match)

All 9 renumberings are content-preserving. **PASS.**

### Check 4 — Part A scope prose integration

**Claim**: New "DROP_X NUMBERING RECONCILIATION" bullet integrates coherently into Part A scope.

**Evidence**: PLAN.md line 185 (Read). The bullet appears as a 4th item under Part A scope, after the existing three bullets (sentence-to-§11.10, Track 2 block appended, NOTE re proposed qualifier). Form matches the existing prose-bullet style. Content provides:

- Source of collision: "§11.10's 14-item numbered list ... assigns DROP_6=storage adapter, DROP_7=ingest pipeline foundation, DROP_8=per-language tree-sitter adapters, DROP_9=service layer, DROP_16=hosted API+cloud-auth."
- Canonical reference: "POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2's canonical 33-drop numbering (DROP_6=Logger port, DROP_7=StoragePort interface, DROP_8=Algorithm registry skeleton, DROP_9=Concept registry+canonical-ID, DROP_16=Go language adapter; verified at POLYGLOT:707-732)."
- Routing: "Builder must pick one of two options and execute it within this same builder round — see AC 2."
- Cite of line range: "verified at SPEC.md:1685-1698 post-5.6 close; re-find line numbers after 5b.5 edits" — line numbers verified accurate against current SPEC.md (see Check 7).

Integration is coherent. **PASS.**

### Check 5 — Notes §7 R4 paragraph

**Claim**: Notes §7 has R4 addition paragraph present + references UN-R2-1.

**Evidence**: PLAN.md line 306 (Read).

> "**R4 addition (2026-05-16):** UN-R2-1 (DROP_X numbering collision, surfaced by 5b.2 R2 falsification) absorbed as explicit Part A AC sharpening. Dev decision 2026-05-16: option (a) — add AC to cover DROP_X reconciliation in same 5b.6 builder round. Original UN-R2-1 routing ('surface in REFINEMENTS.md for post-MVP SPEC harmonization') superseded by this dev decision. Collision site: SPEC.md §11.10 lines 1685-1698 ... vs POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 lines 707-732 ... New AC 2 added; old ACs 2-10 renumbered 3-11. Total AC count for 5b.6: 11."

References:
- ✓ UN-R2-1 explicitly named
- ✓ Dev decision date + direction recorded
- ✓ Prior routing supersession noted
- ✓ Collision-site line ranges accurate (SPEC:1685-1698; POLYGLOT:707-732 — both verified independently below)
- ✓ Renumbering math sums correctly (10 + 1 new = 11)

**PASS.**

### Check 6 — No regression on droplets 5b.1-5b.5

**Claim**: Droplets 5b.1-5b.5 unchanged from R3 state.

**Evidence**: `git diff --unified=0 dbd92d0~1 dbd92d0 -- workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` shows ONLY three hunks: line 185 (Part A bullet), lines 199-211 (AC block), line 306 (Notes §7 paragraph). Droplet sections 5b.1 (PLAN.md lines 66-84), 5b.2 (87-103), 5b.3 (106-121), 5b.4 (124-138), 5b.5 (141-166) are entirely outside the diff range.

**PASS.**

### Check 7 — SPEC.md §11.10 line range citation

**Claim**: Planner cites SPEC.md:1685-1698 as the stale numbered list.

**Evidence**: `Read SPEC.md lines 1680-1705`:
- Line 1681: `### 11.10 Drop sequence (proposed; subject to dev direction)`
- Lines 1685-1698: 14-item numbered list (DROP_3 through DROP_16)
- Line 1700: text after the list ("Drop sequence may evolve...")

Citation **1685-1698** matches exactly. The list spans lines 1685 (item 1: DROP_3) through 1698 (item 14: DROP_16). ✓

Sub-cite cross-check (POLYGLOT canonical numbering 707-732):
- `Read POLYGLOT_GDD_DESIGN_NOTES.md lines 700-790`:
  - Line 707: `### XII.2 Proposed DROP_6+ ordering (after SPEC revision)`
  - Line 713: `1. **DROP_6 — Logger port (slog-backed)**`
  - Line 714: `2. **DROP_7 — StoragePort interface (no implementation)**`
  - Line 715: `3. **DROP_8 — Algorithm registry skeleton**`
  - Line 716: `4. **DROP_9 — Concept registry + canonical-ID mechanism**`
  - Line 732: `11. **DROP_16 — Go language adapter**`

All 5 canonical Part XII.2 DROP_N assignments verified accurate against PLAN.md's Part A bullet AND Notes §7 R4 paragraph. ✓

**PASS.**

### Check 8 — No regression on R1-R3 audit table + Notes §1-§6 + Notes §8

**Claim**: Notes §1 (audit certificate), §2 (OWNERSHIP_CONTRACT stale-row annotations), §3 (row 52 YAGNI), §4 (§6.1 four-ports rationale), §5 (discovered Unknown), §6 (cross-row dependencies), and §8 (R3 revision record) are unchanged.

**Evidence**: `git diff --unified=0` confirms no edits below line 306 (Notes §7's new R4 paragraph). Notes §8 starts at PLAN.md line 308 and is entirely outside the diff. §3 Droplet Dependency Chain at PLAN.md lines 217-223 is also outside the diff.

§1 audit-summary table (PLAN.md line 58) still reads: "1 LANDED (row 52) | 1 PARTIAL with §4.2 LANDED + §6.5 still owed (row 51) | 10 STILL NEEDED" — unchanged.

**PASS.**

---

## Findings

- 1.1 [Axis: specify-block-well-formedness] [severity: medium] AC 2 option (ii) ("Renumber to match Part XII.2") admits a partial-fix loophole. The post-build constraint `rg "DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer" SPEC.md = 0` is anchored only to DROP_6-9 slots. A builder under option (ii) could update DROP_6/7/8/9/16 to match Part XII.2 and leave DROP_10-15 stale (e.g., "DROP_10: MCP server with stdio transport" at SPEC:1692, "DROP_11: GDD primitives" at SPEC:1693, etc.) — none of these stale assignments match the discriminator pattern, so AC 2 would PASS while §11.10 remains partially incoherent. Mitigations already present: AC 2 option (ii) prose says "to match POLYGLOT Part XII.2's canonical 33-drop assignments" (implies full update), and build-QA reviews intent. → PLAN.md:201 → optional R5 tightening: add a second `rg` pattern under option (ii)'s constraint capturing DROP_10-15 stale phrasing, OR add an AC checking total `DROP_N` count in §11.10 matches Part XII.2's count, OR explicitly require option (ii) to replace ALL 14 list items. Not a R3 fail because the dominant collision (DROP_6-9 vs POLYGLOT) is correctly gated, and option (i) cross-ref replacement (the simpler path) is unaffected.

- 1.2 [Axis: specify-block-well-formedness] [severity: low] Part A's first scope sentence (PLAN.md line 181) still cites "SPEC:1649-1668" as §11.10's line range, but current SPEC.md has §11.10 at line 1681 and the numbered list at 1685-1698 (post-5b.1 + 5b.2 commits shifted positions). The new Part A bullet (line 185) has accurate citation 1685-1698 AND instructs "re-find line numbers after 5b.5 edits", so builder is not misled. Cosmetic staleness only. → PLAN.md:181 → optional one-line update of the leading scope cite, OR accept as-is since the AC-2 bullet's accurate cite + re-anchor directive dominate.

## Missing Evidence

- 2.1 None. Every R4 claim is backed by Read or `rg` evidence.

## Hylla Feedback

N/A — this Round 3 plan-QA proof reviewed markdown files only (PLAN.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md). Hylla is Go-only today and was not queried.

## Summary

**Verdict: PASS.**

R4 absorption is mechanically correct:
- AC 2 is well-formed, yes/no-verifiable, with both builder options admissible under one rg-anchored post-build constraint.
- AC count integrity holds (11 sequential, no gaps).
- ACs 3-11 preserve R3 ACs 2-10 verbatim.
- Part A scope bullet integrates coherently and cites accurate line ranges (SPEC:1685-1698, POLYGLOT:707-732 — both independently verified).
- Notes §7 R4 paragraph correctly records UN-R2-1 absorption with full citation.
- Zero regression on droplets 5b.1-5b.5, §3 dep chain, Notes §1-§6, Notes §8.

Two minor findings surfaced (1 medium, 1 low) — both compatible with PASS and addressable by optional R5 tightening or accepted as-is at orchestrator's discretion. The dominant DROP_6-9 collision (the actual UN-R2-1 trigger) is correctly gated by AC 2's post-build rg constraint.

Recommend orchestrator advance to Phase 4 (builder spawn for 5b.6) after deciding whether to absorb finding 1.1 as a R5 micro-tighten.

## TL;DR

- T1 (Scope): R4 added 1 new AC (DROP_X numbering reconciliation) + Part A scope bullet + Notes §7 paragraph; all 9 prior ACs renumbered 2-10 → 3-11; net 16/9 diff in 3 hunks; droplets 5b.1-5b.5 untouched.
- T2 (AC 2 verification): both options (i cross-ref / ii renumber) admissible under same `rg "DROP_6.*storage adapter|DROP_7.*ingest pipeline|DROP_8.*tree-sitter|DROP_9.*service layer" SPEC.md = 0` constraint; pre-build returns 4 matches today, exactly the §11.10 stale slots; pattern discrimination sound vs SPEC:284 ("service layer") and SPEC:23 ("reingest pipeline").
- T3 (AC count integrity): 11 sequential ACs, no gaps, no duplicates.
- T4 (Content preservation of ACs 3-11): 9 verbatim renumberings of R3 ACs 2-10.
- T5 (Part A bullet integration): coherent, accurate line cites.
- T6 (Notes §7 R4 paragraph): present, references UN-R2-1, correct collision-site citations.
- T7 (No 5b.1-5b.5 regression): confirmed via `git diff --unified=0`.
- T8 (SPEC.md §11.10 citation accuracy): line 1681 header + 1685-1698 list confirmed via Read; POLYGLOT XII.2 lines 707-732 also confirmed.
- T9 (No Notes §1-§6 / §8 regression): confirmed via diff scope.
- T10 (Findings): 2 minor (1.1 medium tightening for option-ii partial-fix loophole; 1.2 low cosmetic stale line cite in Part A leading sentence).

**Verdict: pass.**
