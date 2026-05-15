# DROP_5.5 — Plan QA Falsification (R4)

**Verdict:** fail (R4) — 1 CONFIRMED CE (critical, blocks Phase 4 verification) + 1 CONFIRMED CE (high; cross-file authority contradiction); 6 vectors PASS; A8 routed to future cleanup per spawn directive; 0 unknowns.

**Drop:** DROP_5.5_CONFIG_CASCADE
**Round:** 4
**Reviewer:** go-qa-falsification-agent
**Reviewed:** SKETCH.md §14.44 (R4 rewrite, line 270), SKETCH.md §2.6 (line 33), SKETCH.md header (line 1, 3, 5), PLAN.md R3 EDIT MANIFEST (lines 73-326), PLAN.md post-edit verification (line 324), OWNERSHIP_CONTRACT.md §6 line 144, SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md (pre-Phase-4 state for §14.44 simulation), R3 plan-QA Proof + Falsification reports.
**Authority sources read:** dev decision 2026-05-14 (multi-tenant rip-out scope), R3 plan-QA verdicts (both FAIL on CE1 sentinel-unsatisfiability), R4 absorption mandate (narrow §14.44 scope + add negation-context exclusion filter + SKETCH §2.6 micro-edit + header bump).

R4's narrow scope is what made aggressive attack possible: only the §14.44 sentinel grammar + one SKETCH micro-edit are in scope, R3 substantive design is locked. I attacked the §14.44 grammar exhaustively against both the live pre-Phase-4 grep AND simulated post-Phase-4 state by walking every R3 EDIT MANIFEST `after` text through the new negation filter. One `after` text survives the filter as positive-use residue — CE1. A separate stale-grammar copy of the sentinel in PLAN.md's post-edit verification step contradicts the R4 SKETCH grammar and would route builder to the unsatisfiable R3 version — CE2.

---

## §1 Per-vector status (A1-A8)

| Vector | Status | Notes |
|---|---|---|
| A1 — §14.44 R4 grammar correctness | PASS | Sentinel scope narrowed to SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md only (SKETCH.md §14.44 line 270 — coordination docs OWNERSHIP/SKETCH/PLAN excluded per R3 audit-trail rationale). `grep -ivE` negation-context filter present with 12 alternatives: `NOT used`, `does NOT (exist|use)`, `REMOVED`, `removed (per|by|in)`, `Falsifiable.*tenant`, `Multi-tenant.*NOT`, `namespace separation.*NOT`, `\bsingle.tenant\b`, `namespace 0`, `guest namespace`, `no multi.tenant`, `NO multi.tenant`. Grammar structurally satisfiable (a coherent positive-match line cannot be load-bearing rule-statement preservation simultaneously, given the negation alternatives) |
| A2 — §14.44 satisfiability simulation | FAIL — see CE1 | Live pre-Phase-4 grep returns 35 positive-match lines across SPEC.md (15 lines) + POLYGLOT_GDD_DESIGN_NOTES.md (20 lines). Each line cross-referenced against R3 EDIT MANIFEST: all 35 lines covered by S1-S9 + P1-P10 (no orphan pre-Phase-4 residue). Post-Phase-4 simulation by walking every MANIFEST `after` text against the R4 filter: 18 of 19 `after` texts either contain zero positive-match tokens OR are caught by negation filter. **One `after` text — Edit P1 (Part XVII title, POLYGLOT line 1209 replacement) — survives the filter as a positive `multi.tenant` match with NO negation pattern caught.** CE1 |
| A3 — Negation-pattern gaps (false-negatives) | FAIL — see CE1 | The negation filter's `removed (per\|by\|in)` pattern requires the literal token "removed". Edit P1 `after` text uses "**rip-out** per dev decision 2026-05-14" — "rip-out" is not "removed", so pattern misses. P1 `after` line: `"## Part XVII — Concurrent-by-construction invariant + execution model + multi-graph/multi-artifact dispatch (DROP_5.7; multi-tenant rip-out per dev decision 2026-05-14)"`. Positive `multi.tenant` matches "multi-tenant"; no negation pattern catches. Real false-negative gap. Other rule-preservation phrasings checked (`per dev decision` alone, `historical`, `prior model`, `legacy`, `obsolete`) — only `rip-out per` is in active manifest text |
| A4 — Negation-pattern over-broad (false-positives hide regressions) | PASS (advisory NIT only) | Per-line `grep -ivE` means whole-line filter. Theoretical risk: a future drop adds positive-use `[tenants.X]` on the same line as the word "removed" elsewhere → filter clears the regression. Risk is narrow (line-coincidence) and the §14.12 LOCK + manual review catches it in practice. No active CE for R4 |
| A5 — SKETCH §2.6 line 31 fix correctness | PASS | SKETCH §2.6 is at line 33 (R4 status text pushed line numbers down by 2). Read confirms: `"All operation paths covered (cascade walking, DGraph mirror reads/writes, MCP config dispatch, multi-graph/multi-artifact concurrent dispatch, shadow config reads/writes)."` — "multi-tenant scoping" replaced with "multi-graph/multi-artifact concurrent dispatch". Matches OWNERSHIP_CONTRACT.md §6 line 144 reframe (`"Multi-graph / multi-artifact concurrent dispatch (graph identity via predicate-field discriminator; concurrent ingestion and reads across graphs and artifacts per §7.4)."`). Alignment confirmed |
| A6 — R4 header bump correctness | PASS | SKETCH.md line 1: `"# DROP_5.5 — Config cascade + MCP config surface (SKETCH R4)"`. Line 3: `"**Status:** R4 — narrow R3 absorption of plan-QA R3 findings (sentinel §14.44 structural-unsatisfiability fix + SKETCH §2.6 line 31 stale-enumeration micro-edit)..."` — R4 marker present, R3 context preserved at line 5 (`"**R3 context preserved:** Comprehensive multi-tenant rip-out per dev decision 2026-05-14..."`) with R2 absorptions also intact |
| A7 — R3 substantive design preservation | PASS | R3 EDIT MANIFEST (PLAN.md lines 73-321) unchanged — S1-S9 + P1-P10 verbatim. LOCK §14.12 unchanged (SKETCH line 318). §3.2 §3.1.15 verbatim text unchanged. §6.2 §5.11 unchanged. §5.2 §1.1.15 unchanged. Tool-keyed cascade namespace (LOCK §14.11 + sentinels §14.42-§14.43) unchanged. CE1-CE3 R2 absorptions intact. R4 only touched §14.44 grammar + §2.6 line 31 + header (line 1) + Status line (3) + R3-context line (5) |
| A8 — §14 namespace collision (LOCK §14.1-§14.12 vs sentinel §14.1-§14.44) | ROUTED per spawn directive | Pre-existing R2 inheritance issue confirmed by Read: SKETCH §10 LOCKs §14.1-§14.12 (lines 307-318); SKETCH §8 sentinels §14.1-§14.44 (lines 209-270). Overlapping range §14.1-§14.12 makes references ambiguous (e.g., "§14.12" could be the LOCK or sentinel §14.12 if one existed). Not R4-introduced; not blocking R4 pass per prompt. Future SKETCH rename pass needed |

---

## §2 Counterexamples (CONFIRMED)

### CE1 — Edit P1 `after` text survives R4 §14.44 negation filter as positive-use residue (sentinel still fails post-Phase-4)

**Severity:** critical (blocks Phase 4 verification — R4 §14.44 will not return empty even after a clean MANIFEST execution).

**Where the gap lives.** Sentinel §14.44 (SKETCH.md line 270, R4 grammar):

```
git grep -iE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md | grep -ivE 'NOT used|does NOT (exist|use)|REMOVED|removed (per|by|in)|Falsifiable.*tenant|Multi-tenant.*NOT|namespace separation.*NOT|\bsingle.tenant\b|namespace 0|guest namespace|no multi.tenant|NO multi.tenant'
```

R3 EDIT MANIFEST Edit P1 (PLAN.md lines 191-200) replaces POLYGLOT_GDD_DESIGN_NOTES.md line 1209. The `after` text (PLAN.md line 199):

```
## Part XVII — Concurrent-by-construction invariant + execution model + multi-graph/multi-artifact dispatch (DROP_5.7; multi-tenant rip-out per dev decision 2026-05-14)
```

**Positive-pattern match.** `multi.tenant` (regex `.` = any char, `-i` case-insensitive) matches the literal substring "multi-tenant" in "multi-tenant rip-out per dev decision". Line is a positive match.

**Negation-filter walk — all 12 alternatives miss:**

1. `NOT used` — no "NOT" anywhere on line → miss
2. `does NOT (exist|use)` — no → miss
3. `REMOVED` (case-insensitive, so also "removed") — line says "rip-out", not "removed" → miss
4. `removed (per|by|in)` — line says "rip-out per", not "removed per" → miss
5. `Falsifiable.*tenant` — no "Falsifiable" on line → miss
6. `Multi-tenant.*NOT` — "multi-tenant rip-out per dev decision" has no "NOT" → miss
7. `namespace separation.*NOT` — no → miss
8. `\bsingle.tenant\b` — no → miss
9. `namespace 0` — no → miss
10. `guest namespace` — no → miss
11. `no multi.tenant` — the text is "**multi-tenant** rip-out" (no preceding "no") → miss
12. `NO multi.tenant` — same as #11 under -i → miss

**Conclusion.** Edit P1's `after` text survives the negation filter as a positive-match line. Sentinel §14.44 will return non-empty after Phase 4 builder applies the MANIFEST exactly as specified. R4's narrowing-plus-negation strategy is sound in principle but the filter's `removed (per|by|in)` alternative does NOT cover the "rip-out per" phrasing R3 chose for the Part XVII title.

**Independent cross-check: all other 18 MANIFEST `after` texts pass.**

| Edit | `after` text positive-match check | Negation filter catches? |
|---|---|---|
| S1 | "multi-graph/multi-artifact concurrent dispatch" — zero positive | n/a |
| S2 | row REMOVED — zero positive | n/a |
| S3 | row REMOVED — zero positive | n/a |
| S4 | "multi-graph/multi-artifact concurrent dispatch" — zero positive | n/a |
| S5 | section REMOVED — zero positive | n/a |
| S6 | "global LLM-call rate limit" — zero positive | n/a |
| S7 line "Multi-tenant namespace separation (DGraph Enterprise feature) is NOT used" | positive `Multi-tenant` + `namespace separation` | `NOT used` ✓ AND `Multi-tenant.*NOT` ✓ AND `namespace separation.*NOT` ✓ |
| S7 line "Falsifiable: a Hylla rebuild that requires per-namespace data separation (DGraph Enterprise multi-tenancy) for routine multi-graph operation; OR a Hylla rebuild that ships a `tenant_id` per-spawn axis as part of MVP" | positive `tenant_id`, `multi-tenancy` | `Falsifiable.*tenant` ✓ |
| S8 | "large pool for concurrent multi-graph multi-user access" — zero positive | n/a |
| **P1** | **"multi-graph/multi-artifact dispatch (DROP_5.7; multi-tenant rip-out per dev decision 2026-05-14)" — positive `multi.tenant`** | **MISS — no negation pattern matches "rip-out per"** |
| P2 | "multi-graph/multi-artifact concurrent dispatch" — zero positive | n/a |
| P3 | bullet REMOVED — zero positive | n/a |
| P4 | "global LLM-call rate limit... per-algo cap in §XVII.2.2" — zero positive | n/a |
| P5 line "Multi-tenant namespace separation... no `scope_binding.tenant_id`; no per-tenant goroutine quota" | positive `Multi-tenant`, `tenant_id`, `per-tenant` | `NOT used` not literal in this exact line; let me re-check — actual line in PLAN.md 249: "Single-DB model... `[graphs.<key>]` config sections per §XIV.1 L3). No DGraph namespace separation; no `scope_binding.tenant_id`; no per-tenant goroutine quota." → `no multi.tenant` not literal here; positive `tenant_id` + `per-tenant`; negation: `\bsingle.tenant\b` matches "single-tenant"? Line has "Single-DB" not "single-tenant" on its own — needs careful check |
| P5 Falsifiable line | "a Hylla rebuild that ships `tenant_id` per-spawn axis, OR uses DGraph Enterprise namespace isolation for routine multi-graph operation" | `Falsifiable.*tenant` ✓ (line begins "**Falsifiable**:") |
| P6 | "large pool for concurrent multi-graph multi-user access" — zero positive | n/a |
| P7 intro `after` | "One new sub-axis added... `dispatch_priority` and `tenant_id` removed per dev decision 2026-05-14 — no multi-tenant in Hylla MVP" — positive `tenant_id` + `multi-tenant` | `removed (per|by|in)` ✓ AND `no multi.tenant` ✓ |
| P8 | "XVII.2.4's concurrent multi-graph/multi-artifact model... single spawn's query" — zero positive | n/a |
| P9 | "DGraph 25 designed for this predicate-namespace pattern" — zero positive | n/a |
| P10 | "multi-graph dispatch, DB concurrency" — zero positive | n/a |

**Sub-finding (CE1.a — additional false-negative risk in P5 `after`).** The P5 §XVII.2.4 `after` text (PLAN.md line 249) reads `"Single-DB model. Hylla uses one DGraph instance. \"Graphs\" partition data via predicate-field discriminator..."` and a few lines later `"No DGraph namespace separation; no \`scope_binding.tenant_id\`; no per-tenant goroutine quota."` Two issues to verify on this line:

- The line `"No DGraph namespace separation; no \`scope_binding.tenant_id\`; no per-tenant goroutine quota."` contains positive `tenant_id` AND positive `per-tenant`. Negation: `\bsingle.tenant\b` — no "single-tenant" on this exact line. `no multi.tenant` — no "multi-tenant" with preceding "no" on this line. **`namespace separation.*NOT`** — line has "No DGraph namespace separation" (lowercase "no", not "NOT") — `-i` makes pattern case-insensitive so `NOT` ALSO matches "no" / "No" ✓. **Pattern hits.** Filter catches.

So P5 is OK after careful case-insensitive verification. The only confirmed gap is P1.

**Resolution route.** Two equally good fixes for R5 absorption:

- **Option A (preferred — adjust manifest):** rewrite Edit P1 `after` to use "removed" instead of "rip-out". E.g.: `"## Part XVII — Concurrent-by-construction invariant + execution model + multi-graph/multi-artifact dispatch (DROP_5.7; multi-tenant primitives REMOVED per dev decision 2026-05-14)"`. This trips `REMOVED` ✓ AND `removed (per|by|in)` ✓ AND `\bsingle.tenant\b` no. Two negations hit, filter catches.
- **Option B (adjust sentinel):** add `rip-out (per|by|in)` to the negation alternatives in §14.44. Less preferred — "rip-out" is jargon and broadens filter surface area; it's cleaner to keep the rule-statement vocabulary aligned with `removed`/`NOT used` already in the filter.

Recommendation: Option A. One-character category change ("rip-out" → "primitives REMOVED") in PLAN.md line 199. No other manifest edits required.

---

### CE2 — PLAN.md post-edit verification step (line 324) carries STALE R3 §14.44 sentinel command, contradicts R4 SKETCH §14.44

**Severity:** high (drives builder to run the unsatisfiable R3 sentinel against the wider doc set, all 5 docs; if builder treats PLAN.md as authoritative for Phase 4 verification — which it is, per "Phase 4 builder targets" framing of the EDIT MANIFEST and "Post-edit verification (builder runs in order)" subsection title — they will execute the wrong sentinel and Phase 4 will fail).

**Where the contradiction lives.** PLAN.md line 322-326:

```
#### Post-edit verification (builder runs in order)

1. Run sentinel §14.44: `git grep -ciE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/SKETCH.md workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/PLAN.md` — MUST return 0.
2. Run existing sentinels §14.1-§14.43 (from SKETCH §8).
3. `mage check` from `next/` exits 0.
```

**Two divergences from R4 SKETCH §14.44 (line 270):**

1. **Scope:** PLAN.md targets 5 files (SPEC + POLYGLOT + OWNERSHIP_CONTRACT + SKETCH + PLAN). R4 §14.44 narrowed scope to 2 files (SPEC + POLYGLOT only). R3 proved the wider scope is structurally unsatisfiable because OWNERSHIP/SKETCH/PLAN carry load-bearing rule-statement preservations + manifest audit-trail.
2. **No negation filter:** PLAN.md command has no `grep -ivE` pipe. R4 §14.44 added the negation filter so legitimate rule-statement-form text (`NOT used`, `Falsifiable.*tenant`, etc.) doesn't trip the sentinel.

**Effect on Phase 4 builder.** Builder reading PLAN.md (the planning artifact whose "Post-edit verification" subsection is explicitly the Phase 4 closeout gate) will run the broader, no-negation command — which is exactly the R3 unsatisfiable form rejected in R3 plan-QA. Builder will fail the gate and either:

- (a) escalate back to the orchestrator (best case — wastes one builder round but recoverable);
- (b) ignore the failure and proceed (silent-fail — violates `fail loudly is ALWAYS the principle`);
- (c) try the SKETCH §14.44 command instead and bypass PLAN — but then PLAN's audit-trail of "MUST return 0" against 5 docs sits in the drop dir as a permanent inconsistent record.

**Resolution route.** Single-line PLAN.md edit. Replace line 324 with:

```
1. Run sentinel §14.44: `git grep -iE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md | grep -ivE 'NOT used|does NOT (exist|use)|REMOVED|removed (per|by|in)|Falsifiable.*tenant|Multi-tenant.*NOT|namespace separation.*NOT|\bsingle.tenant\b|namespace 0|guest namespace|no multi.tenant|NO multi.tenant'` — MUST return empty (zero lines).
```

(Note: change `-ciE` to `-iE` + pipe-through-negation; change "MUST return 0" to "MUST return empty (zero lines)" to match the new shape — the `grep -ivE` pipe returns lines not a count.)

This brings PLAN.md verification step into alignment with SKETCH §14.44. Single source of truth for the R4 sentinel grammar.

---

## §3 §14.44 pre-Phase-4 simulation result

**Live `git grep` against current SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md (positive-pattern only, no negation filter):** 35 lines surface.

- SPEC.md: lines 41, 243, 253, 1128, 1156, 1158, 1183, 1189, 1191, 1193, 1195, 1196, 1197, 1198, 1202, 1218 (16 lines).
- POLYGLOT_GDD_DESIGN_NOTES.md: lines 636, 1209, 1223, 1245, 1256, 1260, 1262, 1264, 1265, 1266, 1267, 1268, 1269, 1271, 1280, 1291, 1292, 1298, 1312 (19 lines).

**Coverage check against R3 EDIT MANIFEST (S1-S9, P1-P10):**

| Pre-Phase-4 line | MANIFEST edit | Outcome |
|---|---|---|
| SPEC 41 | S1 | reframed to multi-graph/multi-artifact |
| SPEC 243 | S2 | row REMOVED |
| SPEC 253 | S3 | row REMOVED |
| SPEC 1128 | S4 | reframed to multi-graph/multi-artifact |
| SPEC 1156, 1158 | S5 | section REMOVED |
| SPEC 1183 | S6 | reframed to global LLM-call rate limit |
| SPEC 1189-1206 (incl. 1191/1193/1195/1196/1197/1198/1202) | S7 | §7.4 REPLACE in place |
| SPEC 1218 | S8 | reframed to multi-graph multi-user |
| POLY 636 | P9 | reframed to predicate-namespace |
| POLY 1209 | **P1** | **reframed to multi-graph/multi-artifact + "rip-out per" — CE1 gap** |
| POLY 1223 | P2 | reframed to multi-graph/multi-artifact |
| POLY 1245 | P3 | bullet REMOVED |
| POLY 1256 | P4 | reframed to global LLM-call rate limit |
| POLY 1260-1272 (incl. 1262/1264/1265/1266/1267/1268/1269/1271) | P5 | §XVII.2.4 REPLACE in place |
| POLY 1280 | P6 | reframed to multi-graph multi-user |
| POLY 1291, 1292 | P7 | rows REMOVED + intro replaced |
| POLY 1298 | P8 | reframed to multi-graph/multi-artifact |
| POLY 1312 | P10 | reframed (multi-tenant → multi-graph dispatch) |

All 35 pre-Phase-4 lines are covered. Post-Phase-4 expected residue per R3 design: zero. Post-Phase-4 residue per R4 simulation: 1 line (Edit P1 `after` text on what is POLY line 1209 after replacement) — survives the negation filter due to "rip-out per" phrasing.

---

## §4 Suspected (not CONFIRMED CE; advisory)

- **§4.1 Edit P3 ambiguous instruction (pre-existing R3 issue).** PLAN.md lines 213-229: Edit P3 carries two replacement forms — a long replacement text followed by a "Simpler: remove ONLY the per-tenant bullet line:" clarification with deletion-only instruction. Builder must pick the deletion form per the clarification. NIT-grade clarity issue; not R4-introduced; dev decision 2026-05-14 context disambiguates. No R4 action needed.
- **§4.2 §14 namespace collision** (A8 above) — pre-existing R2 inheritance; routed to future SKETCH rename pass per spawn directive.

---

## §5 R3 substantive design preservation check

Re-verified PLAN.md and SKETCH.md for unintended changes during R4:

- PLAN.md R3 EDIT MANIFEST (lines 73-321): unchanged from R3 (S1-S9 + P1-P10 verbatim).
- SKETCH.md §3.2 §3.1.15 verbatim text (lines 53-111): unchanged.
- SKETCH.md §5.2 §1.1.15 text (line 152): unchanged.
- SKETCH.md §6.2 §5.11 text (lines 172-182): unchanged.
- SKETCH.md §5.5_5th §6.11.2 replacement (line 284): unchanged.
- SKETCH.md LOCK §14.12 (line 318): unchanged.
- SKETCH.md §14.1-§14.43 sentinels (lines 209-266): unchanged.
- SKETCH.md §14.44 (line 270): rewritten per R4 mandate — narrow scope + negation filter.
- SKETCH.md §2.6 (line 33): rewritten per R4 mandate — "multi-tenant scoping" → "multi-graph/multi-artifact concurrent dispatch".
- SKETCH.md header (line 1): "(SKETCH R3)" → "(SKETCH R4)".
- SKETCH.md Status (line 3): rewritten to summarize R4 absorption.
- SKETCH.md R3 context (line 5): preserved as "**R3 context preserved:**" with full R3 substance.

R4 minimal-edit discipline confirmed. R3 absorbed content + R2 + R1 substance all intact.

---

## §6 Hylla Feedback

None — files are markdown; Hylla doesn't cover non-Go content. Read / Grep / Bash were the right tools throughout. N/A for this review.

---

## §7 Summary

R4's strategy (narrow scope + negation filter) is the right move and is structurally satisfiable. One sentence in the manifest — Edit P1's `after` text in POLYGLOT_GDD_DESIGN_NOTES.md Part XVII title — uses "rip-out per" instead of "removed per", and that single phrasing escapes all 12 negation alternatives, leaving one positive-match residue post-Phase-4. The fix is a single-character category swap in PLAN.md line 199 (substitute "primitives REMOVED" for "rip-out") — no other manifest edit required. Separately, PLAN.md line 324's "Post-edit verification" command was not bumped to the R4 grammar — still carries the R3 broad-scope no-negation form. That contradicts SKETCH §14.44 and would route a builder to the unsatisfiable form. Single-line PLAN.md edit fixes it. Both are surgical R5 absorption candidates; neither requires re-planning. CE1 (critical) + CE2 (high) → R4 verdict FAIL.
