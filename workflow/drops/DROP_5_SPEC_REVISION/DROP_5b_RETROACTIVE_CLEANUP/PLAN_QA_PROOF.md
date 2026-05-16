# PLAN_QA_PROOF.md — DROP_5b retroactive cleanup sweep

**Round:** 1
**Verdict:** **PASS**
**Reviewer role:** plan-qa-proof
**Reviewed plan:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` (R1+R2 combined — droplets 5b.1-5b.5 from R1 + droplet 5b.6 from R2)
**Reviewed blockers:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/_BLOCKERS.toml`
**Reviewed cleanup edits:** `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` rows 51, 52 annotations (planner-permitted under Scope §3)
**Date:** 2026-05-15

---

## 1. Summary

The plan correctly audits 12 OWNERSHIP_CONTRACT.md `DROP_5b retroactive` rows in §1 (rows 51, 52, 57, 58, 67, 71, 72, 73, 75, 78, 79, 80 — row 70 excluded per dev decision to DROP_5c). The audit verdicts (1 LANDED, 1 PARTIAL, 10 STILL NEEDED) are all grounded in independently-verifiable SPEC.md state. The decomposition into 6 sequential droplets (5b.1-5b.6, all chained via `blocked_by`) respects the SPEC.md single-file serialization constraint. The 39 ACs total across 6 droplets are each yes/no-verifiable by reading post-build SPEC.md.

Droplet 5b.6 (R2 addition) cleanly covers the REFINEMENTS.md:84 three-part deferral (SPEC §11.10/§11.11 parallel-track reframe + Logger port shape per Part XV + Wails verify-and-fix per Part XVI) without footprint conflict with 5b.1-5b.5. Section-slot picks (§1.1.19 for the Logger invariant; §2.6 for the rebuild Logger port specification subsection) are confirmed structurally free in current SPEC.md.

Two low-severity findings raised below — neither blocks build. PASS.

---

## 2. Evidence (independently verified)

### 2.1 OWNERSHIP_CONTRACT.md retroactive-row count

- `rg -F "DROP_5b retroactive" workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` returns **13** lines covering rows 51, 52, 57, 58, 67, 70, 71, 72, 73, 75, 78, 79, 80.
- Excluding row 70 (`Hexagonal violation fix` → DROP_5c per dev) leaves the **12-row markdown surface** the planner correctly enumerated.
- Matches PLAN.md §1 audit table row count (12 verdict rows).

### 2.2 rg pattern counts — cross-checked against planner Notes §1 + Notes §7

| Pattern | Planner-claimed | Independently observed | Match |
|---|---|---|---|
| `node_language` | 2 (SPEC:511, 513) | 2 | yes |
| `enrichment_status` | 0 | 0 | yes |
| `DepManifestParser` | 1 (SPEC:1195) | 1 | yes |
| `StdlibDetector` | 1 (SPEC:1198) | 1 | yes |
| `IDBuilder` | 0 | 0 | yes |
| `BuildID` | 0 | 0 | yes |
| `TailSymbolFor` | 1 (SPEC:1223) | 1 | yes |
| `code\.GoBlock` | 0 | 0 | yes |
| `forthcoming GDD-primitives` | 1 (SPEC:246) | 1 | yes |
| `hylla-applied-with-tests` | 1 (SPEC:25, §1.1.3 prose only) | 1 | yes |
| `doc\.Document` | 0 | 0 | yes |
| `§1.1.17` cross-ref | ~25 | 25 | yes |
| `Wails` (case-insensitive) | 14 | 14 | yes |
| `Electron` | 4 (all parenthetical "superseded by Wails") | 4 (SPEC:60, 64, 1536, 1640) | yes |
| `Logger` (capitalized) | (consistent with Notes §7 "logger\|Logger\|slog = 2") | 1 (SPEC:156) + lowercase `logger` at SPEC:175 path = 2 | yes |
| `log/slog` | 0 | 0 | yes |
| `Track 1\|Track 2` | 0 | 0 | yes |
| `DROP_6F`/`DROP_7F`/`DROP_8F` | 0 | 0 | yes |
| `§1.1.19` | 0 | 0 (slot structurally free) | yes |
| `§2.6` | 0 | 0 (slot structurally free) | yes |
| `Charm-log` | (consistent with §2.4 inventory) | 1 (SPEC:156) | yes |

All planner rg counts reconcile within ±0. No drift between audit-table evidence and current SPEC.md state.

### 2.3 Per-row audit verdict grounding (12 rows)

- **Row 51 — PARTIAL.** SPEC.md:511-513 confirms `node_language` predicate in §4.2.1 universal predicate set (satisfies §4.2 obligation). SPEC.md:1046-1054 (§6.5) contains MVP language list with NO `node_language` cross-reference and NO code-vs-human language clarification. §6.5 amendment STILL OWED. Verdict consistent with planner.
- **Row 52 — LANDED.** SPEC.md:513 `node_language: string @index(hash) .` covers the 5b-scoped "schema locked; language field on node shape" obligation. The row's own text explicitly routes "detection sophistication phases" to "future doc-adapter drops" — that piece is NOT 5b-scoped. Planner's YAGNI ruling (PLAN.md Notes §3, lines 250-252) is defensible. No over-claim.
- **Row 57 — STILL NEEDED.** SPEC.md:928-931 §6.1 lists 4 ports (Grammar, StructuralMapper, EnrichmentHooks, RefResolver) — `DepManifestParser` absent. SPEC.md:1195 names it with literal annotation "(named here; added retroactively to §6.1 adapter contract)" — the retroactive-add into §6.1 is exactly the row's obligation.
- **Row 58 — STILL NEEDED.** Same pattern as row 57; SPEC.md:1198 names `StdlibDetector` with the same retroactive annotation.
- **Row 67 — STILL NEEDED.** SPEC.md:1223 `tail_symbol: string @index(term)` mentions `TailSymbolFor(id)` as "moves to per-language adapter contract" but §6.1 bullet list lacks a `TailSymbolFor` port.
- **Row 71 — STILL NEEDED.** `rg -F "code.GoBlock" SPEC.md` returns 0 — no SPEC text declares the `code.Block` decomposition into language-neutral core + per-language extension types (`code.GoBlock` / `code.PythonBlock` / `code.TSBlock`).
- **Row 72 — STILL NEEDED.** `rg "IDBuilder" SPEC.md` returns 0; `rg "BuildID" SPEC.md` returns 0. Per-language `IDBuilder` port entirely absent.
- **Row 73 — STILL NEEDED.** SPEC.md:965 verbatim: `Document, Section, Heading, Paragraph` (unprefixed) in §6.2 Structural row. `rg "doc.Document" SPEC.md` returns 0. Substitution to `doc.Document, doc.Section, doc.Heading, doc.Paragraph` owed.
- **Row 75 — STILL NEEDED.** SPEC.md:472-482 §4.1.1 predicate block contains 5 predicates; `enrichment_status` absent. SPEC.md:1328 `[FUTURE §4.1.1-status]` bracket-marker confirms the slot is expected but not filled.
- **Row 78 — STILL NEEDED.** SPEC.md:246 §3.1.3 enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` (3 values). SPEC.md:25 §1.1.3 prose names `hylla-applied-with-tests`. Enum row missing the 4th value.
- **Row 79 — STILL NEEDED.** SPEC.md:246 verbatim note: "mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop" — stale wording post-5.4 close. `rg -F "forthcoming GDD-primitives"` returns 1 match at SPEC:246 only.
- **Row 80 — STILL NEEDED.** SPEC.md:32 (§1.1.7), SPEC.md:41 (§1.1.16), SPEC.md:267-269 (§3.1.3 Rules 4-6) — each describes operation paths; none carries a direct `§1.1.17` / `§7` anchor. OWNERSHIP_CONTRACT §6 mandate grandfathers pre-5.4 text but ledger 5b retroactive anchor addition.

### 2.4 §-slot picks for 5b.6 are structurally free

- `rg -F "§1.1.19" SPEC.md` returns 0 matches — slot free.
- `rg -F "§2.6" SPEC.md` returns 0 matches — slot free.
- SPEC.md:43 confirms `§1.1.18` is the last invariant. OWNERSHIP_CONTRACT §2 line 98 reserved `§1.1.18+` for 5.6, but post-5.6 close (REFINEMENTS.md:73-79 DROP_5.6 closeout) only `§1.1.18` was claimed in SPEC; §1.1.19+ implicitly available.
- §2.5 confirmed last §2 subsection (SPEC:164); §2.6 free for new Logger port specification subsection.

### 2.5 `_BLOCKERS.toml` consistency

- 5 blocker rows in TOML (5b.2 → 5b.1; 5b.3 → 5b.2; 5b.4 → 5b.3; 5b.5 → 5b.4; 5b.6 → 5b.5).
- Matches inline `Blocked by:` bullets in PLAN.md droplet headers.
- Reasons are concrete (SPEC.md single-file serialization + line-number drift across edits) — not perfunctory.

### 2.6 REFINEMENTS.md:84 authority quote

- REFINEMENTS.md:84 verbatim covers all three 5b.6 sub-parts: SPEC §10 reframe (planner correctly noted the "§10" refers to §11.10 — verified by SPEC structure where §10 is "Cloud + auth boundary" at SPEC:1562 and §11.10 is "Drop sequence" at SPEC:1649), Wails (Part XVI) absorption, Logger port (Part XV) absorption.
- POLYGLOT_GDD_DESIGN_NOTES.md heading verification: Part XII at line 697, Part XV at line 981, Part XVI at line 1101. Sub-part XII.2 ordering content (DROP_6F → DROP_10F+) at lines 778-786. Planner quoted lines 778-786 content verbatim into 5b.6 Part A scope.

### 2.7 5b.6 footprint vs 5b.1-5b.5 footprints — no collision

- 5b.1 footprint: §6.1 bullet list at SPEC:928-931 (+4 bullets).
- 5b.2 footprint: §4.1.1 predicate block at SPEC:472-482 (+1 predicate); §4.2 area (new prose); §7.1 bracket-marker at SPEC:1328 (remove).
- 5b.3 footprint: §6.2 Structural row at SPEC:965; §6.5 area (SPEC:1046-1054); §4.2.1 SPEC:513 (clarification per Option K, if needed).
- 5b.4 footprint: §3.1.3 enum row at SPEC:246; note at SPEC:246.
- 5b.5 footprint: §1.1.7 (SPEC:32); §1.1.16 (SPEC:41); §3.1.3 Rules 4-6 (SPEC:267-269); §3.1.3 trust sub-axis behavioral rules (SPEC:271+).
- 5b.6 footprint: §1.1.19 (NEW after §1.1.18 at SPEC:43); §2.4 Logger entry parenthetical (SPEC:156); §2.6 (NEW after §2.5 at SPEC:164+); §11.10 + §11.11 area (SPEC:1649-1677).

No section-range collision across droplets. Each droplet's footprint is disjoint from the prior. The serial chain prevents line-number-drift incoherence.

### 2.8 OWNERSHIP_CONTRACT.md row 51 + 52 annotations applied

- Row 51 (line 51) carries annotation: `*(§4.2 obligation LANDED VIA 5.3 at SPEC.md:513 in §4.2.1; §6.5 catalog amendment STILL OWED — absorbs in 5b.3)*`. Matches audit verdict.
- Row 52 (line 52) carries annotation: `*(LANDED VIA §4.2.1 SPEC.md:513 — schema-lock obligation satisfied; behavioral per-language-sub-node semantics belong to future doc-adapter drops per this row's own text; 5b scope closed for this row)*`. Matches LANDED verdict + YAGNI ruling.
- Annotation form is consistent with OWNERSHIP_CONTRACT §4 "mechanical row additions ... orch-direct" exception authorized in PLAN.md Scope §3.

---

## 3. Findings

### 3.1 [Axis: spec-conformance] [severity: low] §1.1.19 slot reservation not recorded in OWNERSHIP_CONTRACT §2 slot table

**Claim:** Planner R2 correctly identifies §1.1.19 as the next available §1.1.X slot based on `rg -F "§1.1.19" SPEC.md` returning 0 + SPEC.md:43 §1.1.18 being the last invariant. However, OWNERSHIP_CONTRACT §2 slot table (lines 90-98) does not yet record §1.1.19's claim by 5b.6 for the Logger invariant. The slot table's last entry is `§1.1.18+ | Reserved for 5.6` (line 98).

**Evidence:**
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md:98` — `§1.1.18+ | Reserved for 5.6 (concept canonical-ID + shadow impl + algo registry) | 5.6 | Reserved; pinned at 5.6 SKETCH time`.
- 5.6 closed 2026-05-15 per REFINEMENTS.md:73 (`DROP_5.6 — Concept canonical-ID + shadow + algo registry (closed 2026-05-15)`); only §1.1.18 actually landed in SPEC.
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md:202` — AC 6: `rg "§1\.1\.19" SPEC.md` returns ≥1 match — new Logger invariant present.

**Fix hint:** Before builder Phase 4 starts on droplet 5b.6, orchestrator (per OWNERSHIP_CONTRACT.md:117 — "Mechanical row additions ... can happen orch-direct") should add a §1.1.19 row to the OWNERSHIP_CONTRACT §2 slot table: `| §1.1.19 | Logger backed by stdlib log/slog (rebuild) | 5b.6 | Pinned at 5b.6 plan time |`. This is non-blocking — the slot is structurally free; the cleanup is bookkeeping. Could also be absorbed by 5b.6 builder as part of the OWNERSHIP_CONTRACT-planner-edit-permitted scope already authorized in PLAN.md Scope §3.

**Not blocking PASS.**

---

### 3.2 [Axis: spec-conformance] [severity: low] 5b.6 AC 9 footnotes line-number drift but does not name new positions

**Claim:** 5b.6 AC 9 (PLAN.md:205) says "Builder re-anchors against current §11.10, §11.11, §2.4, §2.5 positions after 5b.5's edits (do NOT rely on pre-5b-5 line numbers 1649, 1670, 150, 164 literally — re-read to find current positions)." This is a correct discipline ask, but the AC is verifying a builder-process discipline rather than a SPEC outcome. By contrast, ACs 1-8 + AC 10 each map to a verifiable SPEC.md state.

**Evidence:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md:205`.

**Fix hint:** AC 9 is acceptable as-is — every 5b droplet (5b.1 AC 6, 5b.2 AC 6, 5b.3 AC 6, 5b.4 AC 5, 5b.5 AC 6) carries the same re-anchor discipline AC. Pattern is consistent. **Informational only — no PLAN.md edit recommended.** Build-QA falsification will be the load-bearing check that re-anchoring actually happened (by reading the builder's edits and confirming no line-number-stale citations); this AC is a behavior pointer, not a content gate.

**Not blocking PASS.**

---

## 4. AC count

| Droplet | AC count | Notes |
|---|---|---|
| 5b.1 | 6 | §6.1 4-port addition |
| 5b.2 | 6 | §4.2 code.Block decomp + §4.1.1 enrichment_status + §7.1 bracket removal |
| 5b.3 | 6 | §6.2 doc-namespace + §6.5 catalog + §4.2.1 Option K clarification |
| 5b.4 | 5 | §3.1.3 enum + note cleanup |
| 5b.5 | 6 | 5-7 §-anchor additions |
| 5b.6 | 10 | §11.10/§11.11 reframe + Logger port (§1.1.19 + §2.4 + §2.6) + Wails verify |
| **Total** | **39** | |

Orchestrator pre-flight expectation in spawn brief was "11 obligation-pieces" — the planner correctly decomposed 11 obligations into 39 individually-verifiable yes/no ACs. The 11→39 expansion is appropriate (each obligation breaks into add-text + count-after + form-check ACs). Not a finding.

---

## 5. Convergence

- (a) QA Falsification produced no unmitigated counterexample to PASS. Attacks on row 52 LANDED verdict, on §-slot collisions, on `_BLOCKERS.toml` consistency, on Part XV/XVI line ranges, on Electron parenthetical form, and on cross-droplet footprint disjointness all cleared.
- (b) QA Proof confirmed evidence completeness. Every audit-table verdict is grounded in actual SPEC.md content (independently verified via Read + rg). All planner rg counts reconcile.
- (c) Remaining Unknowns: two low-severity findings (§3.1 and §3.2) routed back to orchestrator. Neither blocks builder Phase 4 startup.

**Verdict: PASS.**
