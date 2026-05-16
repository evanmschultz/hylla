# DROP_5b — Plan-QA Falsification (Round 2)

**Verdict:** pass
**Round:** 2
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-15
**Plan under review:** post-R3 (`PLAN.md` rev 2026-05-15 — R3 absorbed R1's 4 CEs + Proof 1.1). 6 droplets 5b.1-5b.6 sequential chain; 39 ACs total.
**Round scope:** attack R3 absorptions only. Per orchestrator brief, R1-refuted attacks (row 52 LANDED, row 51 §6.5, cross-droplet line drift, Wails paraphrase, OWNERSHIP_CONTRACT annotations, `_BLOCKERS.toml` schema) are out of bounds.

---

## §1. R3-absorption attack sweep

10 attack axes from spawn brief. Each attempted concretely against current PLAN.md + SPEC.md state.

### Attack A1 — CE-1 absorption: AC 4 dual-rg condition completeness (REFUTED — minor textual nit only)

**Claim under attack:** PLAN.md:200 AC 4 reads: *"`rg -n "Rebuild Logger port specification" SPEC.md` returns ≥1 match AND `rg -n "^### 2\.9 " SPEC.md` returns exactly 1 match — new Logger port specification section exists at the correct §2.9 slot (§2.6 "Error contracts", §2.7 "Magefile target surface", and §2.8 "Non-Go contract artifacts" are OCCUPIED and must remain untouched)."*

**Attack:** can a degenerate builder satisfy both rg conditions while still placing Logger content wrongly? Specifically: builder creates `### 2.9 Some Unrelated Title` AND, separately, the phrase "Rebuild Logger port specification" appears in a different section (e.g. inline in §2.4's parenthetical clarification). Both `rg` conditions pass; §2.9 holds non-Logger content.

**Concrete repro attempt:** PLAN.md:187 already directs builder to amend §2.4: *"§2.4 Logger entry clarifies '10 methods (Charm-log-backed)' is current-tree and names the rebuild replacement (cross-ref §2.9 + §1.1.19)."* AC 7 reinforces this. So §2.4 will reference "§2.9 + §1.1.19" but it is unlikely to use the exact phrase "Rebuild Logger port specification" — that phrase only naturally appears in the §2.9 section header itself or in a header-derived reference. Inspection of PLAN.md:189 (Part B): *"Builder adds NEW §2.9 'Rebuild Logger port specification' (after existing §2.8...)"*. The phrase IS scoped to the §2.9 header text.

The degenerate scenario (§2.9 with non-Logger content + phrase floating elsewhere) requires a builder who actively writes against the spec — failure mode is bad-faith, not natural drift. Combined with AC 5 (`rg "log/slog" SPEC.md` ≥1 in §2.9 or §1.1.19), AC 7 (§2.4 entry cross-refs §2.9 + §1.1.19), and the prose scope description in PLAN.md:189-190, a natural builder cannot land §2.9 with non-Logger content.

**Verdict:** REFUTED. AC 4 is content-bearing enough in conjunction with ACs 5 + 7 + the prose scope. No concrete bad-faith counterexample possible without a builder ignoring the prose scope entirely. **Minor textual NIT (not a CE):** AC 4 could be tightened by adding a third clause like "`rg -n "^### 2\.9 Rebuild Logger port specification" SPEC.md = 1` (header text matches scope verbatim)." Optional refinement; not blocking.

---

### Attack A2 — CE-2 absorption: §11.11 implicit-Track-1 framing risk (REFUTED)

**Claim under attack:** PLAN.md:183 (Part A) reads: *"Builder DOES NOT restructure existing §11.11 bullets under a new `Track 1` sub-header — the existing bullets implicitly ARE Track 1 and must remain as-is. Builder DOES NOT create a new `### 11.X` slot for this content; all Track 2 content appends inside the existing §11.11 body."* Notes §8 CE-2 absorption (PLAN.md:312-314) repeats this.

**Attack:** if existing §11.11 bullets ARE Track 1, does the append-Track-2 instruction implicitly create a Track 1 framing that demands a Track 1 label? AC 1 (PLAN.md:197) requires *"`rg "Track 1\|Track 2" SPEC.md` returns ≥2 matches"*. So Track 1 MUST appear in some form somewhere in the SPEC after build.

**Evidence — read SPEC.md §11.11 (lines 1670-1677):**
```
### 11.11 Parallel vs sequential

- **Sequential** (deps stack): DROP_3 → 4 → 5 → ...
- **Parallel-eligible after the foundation**:
  - Per-language adapters (DROP_8a/b/c/d): all parallel after DROP_4 + DROP_5 + DROP_7 land.
  - Per-tool MCP service entries (within DROP_10): parallel within the package set.
  - DROP_13 (TUI) + DROP_14 (CLI): parallel after DROP_10.
  - DROP_15 (Tillsyn dogfood) + DROP_16 (hosted API): parallel after the rebuild MVP.
```

Every bullet here is intra-Track-1 work (per-language adapters, TUI, CLI, Tillsyn dogfood — all Hylla-core / non-FE). They DO read as implicitly Track 1.

The append-Track-2 instruction (PLAN.md:183) requires the builder to add a `**Track 2 — Hylla FE (parallel with Track 1)**` bold-label block AT THE END. The phrase "parallel with Track 1" inside the new Track 2 label itself satisfies AC 1 (`Track 1|Track 2 ≥ 2 matches`: "Track 2" in the bold label + "Track 1" in the parenthetical "(parallel with Track 1)") without restructuring existing bullets.

**Concrete repro check:** can a builder satisfying PLAN.md:183 still produce a Track 1 framing? Only if they restructure — but PLAN.md:183 explicitly forbids that. The instruction is unambiguous: NO new sub-header for Track 1, only an append for Track 2. The Track 1 reference required by AC 1 lands inside the Track 2 label text itself ("parallel with Track 1"), not as a Track 1 header.

**Verdict:** REFUTED. PLAN.md:183 + Notes §8 CE-2 resolution are explicit enough that a natural-faith builder cannot accidentally restructure §11.11. The "implicit Track 1" framing of existing bullets is preserved by NOT adding a label.

---

### Attack A3 — CE-3 absorption: REFINEMENTS.md:41 stale wording NOT updated (CONFIRMED, LOW, unmitigated — NIT)

**Claim under attack:** PLAN.md Notes §8 CE-3 (lines 315-318) says: *"REFINEMENTS.md:41 (DROP_5.3 group, sentinel-pattern-tightening) is an explicit 'DROP_5b retroactive' annotation. Sentinels are plan-QA validation discipline (regex patterns for plan-author checks), NOT SPEC.md content. Resolution: defer to post-DROP_5 SPEC-tooling drop. NOT a new 5b.7 droplet. ... No new droplet added. Explicit deferral recorded here to prevent re-discovery in future sweeps."*

**Attack:** the deferral is recorded in PLAN.md Notes §8. But REFINEMENTS.md:41 STILL CARRIES THE STALE WORDING `"DROP_5b retroactive sweep can tighten these patterns."` Future planners reading REFINEMENTS.md (not the DROP_5b drop's PLAN.md Notes — DROP_5b's drop dir is internal to the drop) will see the deferral-pending text and re-discover the same gap.

**Evidence:** `REFINEMENTS.md:41` verbatim (Read 2026-05-15):
> `**DROP_5b SPEC sentinel pattern improvements** — multiple sentinels in 5.1 / 5.2 SKETCH §13 have known over-breadth issues (A14 \b5\.[1-9]\b matches SPEC §-anchors not just drop-IDs; §14.15 <name>@|semver matches version_pin row legitimately). **DROP_5b retroactive sweep can tighten these patterns.** Not blocking 5.2/5.3 close. _Source: DROP_5.2 BUILDER_QA_FALSIFICATION.md C1+§14.15 NIT._`

The phrase "DROP_5b retroactive sweep can tighten these patterns" was NOT updated to reflect the post-DROP_5b deferral routing. A future planner doing a REFINEMENTS sweep will read this entry and think it's still pending DROP_5b absorption — which by then will be closed.

**Severity:** LOW (NIT). The OWNERSHIP_CONTRACT staleness pattern that the R1 falsification CE-3 warned against (REFINEMENTS:78) is exactly what's happening here in miniature: an explicit DROP_5b-routed item that gets reclassified mid-flight without updating the source-of-truth pointer.

**Mitigation:** one-line REFINEMENTS.md:41 edit replacing the "DROP_5b retroactive sweep can tighten these patterns" line with "Deferred to post-DROP_5 SPEC-tooling drop — sentinel tightening is plan-authoring process discipline, not SPEC.md content, per DROP_5b PLAN.md Notes §8 CE-3 ruling (2026-05-15)." Could be folded into the planner's permitted-edit scope for cleanup audits (already authorized in PLAN.md §1 Scope for OWNERSHIP_CONTRACT.md — extend by analogy to REFINEMENTS.md when the deferral is explicit and routed). Alternative: orchestrator does it directly as a mechanical post-plan-QA edit before builder Phase 4 starts.

**Verdict:** CONFIRMED, LOW (NIT). One-line REFINEMENTS.md edit fully mitigates. Per the spawn brief's anti-fabrication discipline and per `feedback_nits_first_class.md`, this is a real gap — but it's blocking-priority NIT, not blocking-priority CE. Build-blocking: NO. Plan-completeness-blocking: NO. But mark for fix.

---

### Attack A4 — CE-4 absorption: AC 9 re-anchor list completeness (REFUTED for listed scope; mitigated by AC 9's narrative completeness)

**Claim under attack:** PLAN.md:205 AC 9 names `§1.1.18, §11.10, §11.11, §2.4, §2.5, §2.8` as the re-anchor list.

**Attack:** are there OTHER §-anchors that 5b.5's edits could shift that aren't in AC 9's list and that 5b.6 will touch? Candidates:
- **§1.1.17** — 5b.5 ADDS anchors to it from §1.1.7 / §1.1.16 / §3.1.3 Rules 4-6. §1.1.17's content itself isn't modified (its body stays at SPEC:42); the new anchors point INTO it. 5b.6 doesn't edit §1.1.17. OK.
- **§3.1.3** — 5b.4 touches the file_write_mode row; 5b.5 touches Rules 4-6. 5b.6 doesn't touch §3.1.3. OK.
- **§4.1.1** — 5b.2 touches it (predicate addition). 5b.6 doesn't touch §4.1.1. OK.
- **§6.1 / §6.2 / §6.5** — 5b.1/5b.3 touch these. 5b.6 doesn't touch them. OK.
- **§7.1** — 5b.2 removes a bracket-marker at SPEC:1328 vicinity. 5b.6 doesn't touch §7.1. OK.

**5b.6 actual touchpoints** (from PLAN.md:174-194):
- §11.10 paragraph addition ✓ (listed)
- §11.11 Track 2 append ✓ (listed)
- §2.4 Logger entry parenthetical ✓ (listed)
- §2.8 — 5b.6 doesn't EDIT §2.8 but APPENDS §2.9 after §2.8; needs anchor ✓ (listed)
- §1.1.18 — 5b.6 doesn't EDIT §1.1.18 but APPENDS §1.1.19 after §1.1.18; needs anchor ✓ (listed)
- §2.5 — 5b.6 doesn't EDIT §2.5; was previously listed pre-R3 as the predecessor of §2.6 Logger location; now legacy. Still listed in AC 9 for harmless completeness.

No 5b.6 touchpoint missing from AC 9's re-anchor list.

**One harmless redundancy:** §2.5 is listed but 5b.6 doesn't actually touch §2.5 (since Logger moved to §2.9 in R3). Harmless — re-anchoring an untouched section costs nothing.

**Verdict:** REFUTED. AC 9 covers every section 5b.6's edits actually touch or append-after.

---

### Attack A5 — Proof 1.1 absorption: §1.1.19 OWNERSHIP_CONTRACT row content accuracy (REFUTED)

**Claim under attack:** OWNERSHIP_CONTRACT.md:99 row reads: `| §1.1.19 | Logger backed by stdlib log/slog (rebuild) | 5b.6 | Pinned at 5b.6 plan time per dev decision 2026-05-15 |`.

**Attack:** does the row text drift from POLYGLOT Part XV intent?

**Evidence — read POLYGLOT_GDD_DESIGN_NOTES.md Part XV.1 (lines 985-992):**
> "The rebuild's default Logger adapter is `log/slog`-backed (Go stdlib, no CGO, no third-party dep). Rationale: ... Stdlib zero-dep. Removes `github.com/charmbracelet/log` transitive dep tree."

PLAN.md:191 NEW §1.1.19 hard invariant text:
> *"Logger backed by stdlib `log/slog`; no Charm-log or other third-party logger dependency in Hylla source. Falsifiable: any `github.com/charmbracelet/log` import OR any non-stdlib logger import in Hylla source."*

OWNERSHIP_CONTRACT.md:99 row description: *"Logger backed by stdlib log/slog (rebuild)"*.

The row description is a faithful abbreviation of PLAN.md:191's first clause + Part XV.1's intent (slog over Charm-log; stdlib zero-dep). No drift.

**Verdict:** REFUTED.

---

### Attack A6 — R3 regression on R1+R2 content (REFUTED)

**Claim under attack:** R3 absorption may have damaged 5b.1-5b.5 droplet content or Part C (Wails) wording.

**Evidence — diff baseline check:**
- 5b.1 ACs (PLAN.md:78-83) — 6 ACs all present; bullet content for the 4 ports (DepManifestParser/StdlibDetector/IDBuilder/TailSymbolFor) at PLAN.md:73-76 unchanged.
- 5b.2 ACs (PLAN.md:96-101) — 6 ACs all present; scope text for §4.2 code.Block decomp + §4.1.1 enrichment_status at PLAN.md:93-94 unchanged.
- 5b.3 ACs (PLAN.md:114-119) — 6 ACs all present; scope text for §6.2 doc-namespace + §6.5 amendment at PLAN.md:111-112 unchanged.
- 5b.4 ACs (PLAN.md:134-137) — 5 ACs all present; scope text for §3.1.3 enum + note at PLAN.md:129-131 unchanged.
- 5b.5 ACs (PLAN.md:160-165) — 6 ACs all present; site list at PLAN.md:149-156 unchanged.
- Part C (Wails — PLAN.md:193-194) — content unchanged.

§1 audit table (PLAN.md:43-56) verdicts unchanged: row 52 LANDED + row 51 PARTIAL + 10 STILL NEEDED.

R3's changes were surgical:
- 5b.6 Part B Logger placement §2.6 → §2.9 (PLAN.md:189).
- 5b.6 AC 4 rewritten to dual-rg condition (PLAN.md:200).
- 5b.6 Part A clarified to append-only / no-restructure (PLAN.md:183).
- AC 9 re-anchor list adds §1.1.18 + §2.8 (PLAN.md:205).
- Notes §8 added recording all four CE absorptions (PLAN.md:301-329).

No regression on R1+R2 content.

**Verdict:** REFUTED.

---

### Attack A7 — AC count drift (REFUTED — 39 total verified)

**Claim under attack:** PLAN_QA_PROOF.md (R1) table totals 39 ACs across 6 droplets; R3 absorption claims AC count stays 39.

**Independent count from PLAN.md:**
- 5b.1: ACs 1-6 at PLAN.md:78-83 → 6 ACs.
- 5b.2: ACs 1-6 at PLAN.md:96-101 → 6 ACs.
- 5b.3: ACs 1-6 at PLAN.md:114-119 → 6 ACs.
- 5b.4: ACs 1-5 at PLAN.md:134-137 → 5 ACs.
- 5b.5: ACs 1-6 at PLAN.md:160-165 → 6 ACs.
- 5b.6: ACs 1-10 at PLAN.md:197-206 → 10 ACs.
- **Total: 6 + 6 + 6 + 5 + 6 + 10 = 39.** Matches.

**Verdict:** REFUTED.

---

### Attack A8 — 5b.6 internal AC consistency (REFUTED)

**Claim under attack:** ACs 4 / 5 / 7 / 9 interlock. Can a builder satisfy any one and fail another?

**Cross-check:**
- AC 4 (PLAN.md:200): §2.9 with header "Rebuild Logger port specification" AND content phrase present.
- AC 5 (PLAN.md:201): `rg "log/slog" SPEC.md` ≥ 1 — Logger slog backing named in §2.9 OR §1.1.19. Either location satisfies.
- AC 6 (PLAN.md:202): `rg "§1\.1\.19" SPEC.md` ≥ 1 — new Logger invariant present.
- AC 7 (PLAN.md:203): §2.4 entry cross-refs §2.9 + §1.1.19.

Hypothetical builder satisfying AC 4 but failing AC 5: §2.9 exists with the title phrase, but `log/slog` written elsewhere (e.g. only in §1.1.19 — which still satisfies AC 5 since it's "§2.9 OR §1.1.19"). AC 5 is permissive on placement. AC 7's §2.4 cross-ref is independent — doesn't conflict.

Hypothetical builder satisfying AC 6 but failing AC 4: §1.1.19 cross-ref appears somewhere but no §2.9 header. AC 4's dual condition (`rg "^### 2\.9 " = 1`) catches this — §1.1.19 added without §2.9 header fails AC 4.

No contradictory pair found.

**Verdict:** REFUTED.

---

### Attack A9 — §2.9 free-slot durability across 5b.5 → 5b.6 chain (REFUTED)

**Claim under attack:** 5b.6 builder runs AFTER 5b.5 builder per `blocked_by`. Can 5b.5 incidentally create a `### 2.9` heading that would collide with 5b.6's §2.9?

**5b.5 scope (PLAN.md:142-155):** adds `§1.1.17`/`§7` cross-reference anchors to §1.1.7 / §1.1.16 / §3.1.3 Rules 4-6 / §3.1.3 trust sub-axis. NO §2.X section is in 5b.5's footprint.

**Evidence:** 5b.5 Part B verifies no §2.X edits — the touch sites are §1.1.X and §3.1.3 only. No new `### N.M` headers are created by 5b.5; only inline anchor additions to existing prose.

AC 4's dual-rg condition (`rg -n "^### 2\.9 " SPEC.md = 1`) catches a hypothetical 5b.5-introduced §2.9 (`= 1` not `≥ 1`), so even if 5b.5 accidentally introduced a §2.9 header (which its scope forbids), 5b.6 AC 4 would FAIL because two `### 2.9 ` headers would exist — preventing the bad state from being treated as success.

**Verdict:** REFUTED. 5b.5 scope is §1.1.X + §3.1.3 anchors only, and AC 4's exact-1 condition acts as a belt-and-braces guard.

---

### Attack A10 — Cross-droplet content boundary 5b.5 ↔ 5b.6 (REFUTED)

**Claim under attack:** 5b.5 touches §1.1.16 / §1.1.7 / §3.1.3 Rules 4-6. 5b.6 touches §1.1.19 / §2.9 / §11.11 / §2.4. Any overlap?

**Cross-check:**
- 5b.5 footprint: §1.1.7 (SPEC:32), §1.1.16 (SPEC:41), §3.1.3 Rules 4-6 (SPEC:267-269), §3.1.3 trust sub-axis (SPEC:271+).
- 5b.6 footprint: §1.1.18+ append-after (NEW §1.1.19), §2.4 parenthetical, §2.8 append-after (NEW §2.9), §11.10 paragraph, §11.11 Track 2 append.

No section overlap. §1.1.7 / §1.1.16 (5b.5) vs §1.1.18 (5b.6 anchor) — different invariant slots in the §1.1.X list. §3.1.3 Rules 4-6 (5b.5) vs §3.1.3 file_write_mode row (5b.4, not 5b.6) — different rows within §3.1.3. 5b.6 doesn't touch §3.1.3 at all.

**Verdict:** REFUTED.

---

## §2. Counterexamples

### CE-R2.1 — REFINEMENTS.md:41 stale-pointer not updated (CONFIRMED, LOW NIT, unmitigated)

Promoted from Attack A3 above. **Severity:** LOW NIT. **Status:** unmitigated.

**One-line file:line ref:** `REFINEMENTS.md:41` (verbatim quoted in A3 evidence).

**Recommended fix:** orchestrator-direct one-line edit on REFINEMENTS.md:41 either before builder Phase 4 starts on 5b.6 OR as part of DROP_5b closeout (Phase 7). Edit replaces "DROP_5b retroactive sweep can tighten these patterns" with explicit deferral text pointing to DROP_5b PLAN.md Notes §8 CE-3 routing. Non-blocking; routine cleanup-audit-permitted edit per the spirit of PLAN.md §1 Scope clause.

**Why not blocking:** per `feedback_nits_first_class.md`, NITs are first-class fixes but this one is (a) markdown-only, (b) one-line, (c) doesn't affect any 5b droplet builder's behavior, (d) doesn't risk being "lost" if surfaced as a deferred-to-Phase-7 cleanup. The closeout sweep is the natural absorption point.

---

## §3. Summary

**Verdict: PASS** (with one LOW NIT.)

Counterexample inventory:
- **CONFIRMED unmitigated**: 1 (CE-R2.1 LOW NIT — REFINEMENTS.md:41 stale wording).
- **REFUTED**: 9 (Attacks A1, A2, A4, A5, A6, A7, A8, A9, A10).

R3 successfully absorbed all 4 R1 CEs:
- CE-1 (HIGH §2.6 collision): resolved by §2.6 → §2.9 move + content-bearing AC 4 dual-rg condition + explicit OCCUPIED guard for §2.6/§2.7/§2.8.
- CE-2 (MEDIUM §11.11 restructure ambiguity): resolved by append-only / no-restructure / no-new-section explicit prose.
- CE-3 (LOW-MEDIUM REFINEMENTS:41 absorption): resolved as explicit-deferral, not new droplet — defensible per scope-creep rationale, BUT source-of-truth update not propagated (this round's CE-R2.1).
- CE-4 (LOW AC 9 re-anchor completeness): resolved by §1.1.18 + §2.8 additions to AC 9 list.

Proof informational 1.1 (§1.1.19 OWNERSHIP_CONTRACT row) also absorbed cleanly at OWNERSHIP_CONTRACT.md:99.

The remaining NIT does NOT block builder Phase 4 startup on droplet 5b.1. CE-R2.1 can land as a Phase-7 closeout cleanup or as an orchestrator-direct mechanical edit before commit — either timing works.

**Hylla-side workflow note:** every CE in this round is markdown / SPEC-text / REFINEMENTS related; no Go-code path. Hylla MCP not queried (out of scope per CLAUDE.md "Non-Go code" rule).

---

## §4. Hylla Feedback

N/A — this plan-QA round touched non-Go files only (SPEC.md, OWNERSHIP_CONTRACT.md, REFINEMENTS.md, POLYGLOT_GDD_DESIGN_NOTES.md, drop-dir PLAN.md, PLAN_QA_PROOF.md, PLAN_QA_FALSIFICATION.md R1). Per project CLAUDE.md "Non-Go code (markdown, TOML, YAML, magefile, SQL, etc.): use Read, Grep, Glob, Bash directly. Hylla doesn't cover non-Go files," Hylla MCP was correctly bypassed and no Hylla-miss feedback applies.

---

## §5. Unknowns routed back to orchestrator

- **U-R2.1**: CE-R2.1 routing timing. Two acceptable paths: (a) orchestrator-direct REFINEMENTS.md:41 edit before builder Phase 4 starts (consistent with the cleanup-audit-permitted edit pattern in PLAN.md §1 Scope, by analogy extended from OWNERSHIP_CONTRACT.md to REFINEMENTS.md); (b) defer to DROP_5b closeout Phase 7 as a routine REFINEMENTS roll-up edit. Orchestrator picks the timing per workflow taste; both are non-blocking on R3 plan-QA pass.

---

## §6. Closing certificate

- **Premises**: R3 absorbed R1's 4 CEs (HIGH §2.6, MEDIUM §11.11, LOW-MEDIUM REFINEMENTS:41, LOW AC 9) + Proof 1.1 (§1.1.19 OWNERSHIP_CONTRACT row). AC count claimed to stay 39. R1-refuted attacks (row 52 LANDED, row 51 §6.5 scope, Wails paraphrase, annotation regression, `_BLOCKERS.toml` schema) are out of bounds.
- **Evidence**: independent reads of PLAN.md (R3), SPEC.md §2/§11.11/§1.1.18/§1.1.19 area, OWNERSHIP_CONTRACT.md:99 new row, REFINEMENTS.md:41 verbatim, POLYGLOT_GDD_DESIGN_NOTES.md Part XV.1-2; AC count manually verified as 39 (6+6+6+5+6+10).
- **Trace or cases**: 10 R3-specific attack axes A1-A10 from spawn brief; each attempted with concrete file:line evidence. 9 REFUTED with reasoning; 1 CONFIRMED as LOW NIT.
- **Conclusion**: PASS — no blocking CE. One LOW NIT (CE-R2.1: REFINEMENTS.md:41 stale wording not propagated) routed to orchestrator for either pre-builder or Phase-7 cleanup absorption.
- **Unknowns**: U-R2.1 (CE-R2.1 routing timing) — orchestrator picks; non-blocking.
