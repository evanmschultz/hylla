# DROP_5.5 — Plan QA Falsification (R3)

**Verdict:** fail (R3) — 2 CONFIRMED counterexamples (one critical, one moderate); 9 vectors PASS; 0 unknowns.

**Drop:** DROP_5.5_CONFIG_CASCADE
**Round:** 3
**Reviewer:** go-qa-falsification-agent
**Reviewed:** PLAN.md (R3 EDIT MANIFEST), SKETCH.md (R3 LOCK §14.12 + sentinel §14.44), OWNERSHIP_CONTRACT.md (rows 34/36/144/152/193), SPEC.md (Phase 4 edit targets), POLYGLOT_GDD_DESIGN_NOTES.md (Phase 4 edit targets)
**Authority sources read:** dev decision 2026-05-14 (no multi-tenant in Hylla MVP), R2 absorbed artifacts (CE1/CE2/CE3 + tool-keyed cascade), prior PLAN_QA_FALSIFICATION.md (R1 verdict), prior PLAN_QA_PROOF.md (R1 verdict), R3 EDIT MANIFEST in PLAN.md Notes section (S1-S9 + P1-P10), §14 LOCK table in SKETCH.md.

R3 is the broadest-scope cross-doc rip-out attempted by DROP_5.5. Independent grep ran across full canonical doc set. Findings below.

---

## §1 R5-broad-sweep posture

Full broad-sweep across A1-A11. Independent §14.44 sentinel grep executed before any per-vector verification. Every R3 EDIT MANIFEST line target Read-verified against SPEC.md / POLYGLOT line numbers. Replacement-text quality attacked structurally — not only do edits remove residue, but the replacement must NOT smuggle in primitives via negation phrasing that still trips sentinels. The §14.12 LOCK + §14.44 sentinel pair received the deepest scrutiny because LOCK-vs-sentinel coherence is load-bearing for the entire rip-out.

---

## §2 Per-vector status (A1-A11)

| Vector | Status | Notes |
|---|---|---|
| A1 — Zero-residue completeness (independent grep) | FAIL — see CE1 | Independent §14.44 grep returns ~80 hits across SPEC.md (8 lines), POLYGLOT_GDD_DESIGN_NOTES.md (10 lines), OWNERSHIP_CONTRACT.md (1 line), PLAN.md (>40 lines), SKETCH.md (5+ lines). MANY of these will REMAIN after Phase 4 — see CE1 |
| A2 — SKETCH §2.6 line 31 known stale reference | PASS | SKETCH line 31 still says "All operation paths covered (cascade walking, DGraph mirror reads/writes, MCP config dispatch, multi-tenant scoping, shadow config reads/writes)" — claims §6 covers "multi-tenant scoping". This text is itself flagged for cleanup by R3's design intent (no multi-tenant primitives) but does not REQUIRE manifest action — it's a meta-statement about prior OWNERSHIP_CONTRACT §6 mandate scope. Cataloged separately as Suspected, not CE — see §4 |
| A3 — R3 EDIT MANIFEST line-target accuracy | PASS | Verbatim line-target verification: S1 line 41 ✓, S2 line 243 ✓, S3 line 253 ✓, S4 line 1128 ✓, S5 lines 1156-1158 ✓, S6 line 1183 ✓, S7 lines 1189-1206 (range correctly captures the entire §7.4 sub-section including the Multi-form version pinning compatibility footer) ✓, S8 line 1218 ✓, S9 lines 1245 + 1252 ✓. POLYGLOT: P1 line 1209 ✓, P2 line 1223 ✓, P3 line 1245 ✓, P4 line 1256 ✓, P5 lines 1260-1272 ✓, P6 line 1280 ✓, P7 lines 1291-1292 ✓, P8 line 1298 ✓, P9 line 636 ✓, P10 line 1312 ✓. All `before` text matches |
| A4 — §7.4 replacement quality | PARTIAL FAIL — see CE2 | Replacement text preserves Multi-form version pinning compatibility ✓, has §1.1.17 + §7 cross-refs ✓, has Falsifiable clause ✓, has concurrent multi-graph + multi-artifact dispatch story ✓, includes single-DB rationale ✓. BUT the replacement INTENTIONALLY includes negation phrases ("Multi-tenant namespace separation ... is NOT used"; "ships a `tenant_id` per-spawn axis" inside the Falsifiable clause) that themselves trip §14.44. This is structurally inevitable for a coherent LOCK + replacement, but the sentinel must accommodate or the rip-out can NEVER satisfy §14.44 |
| A5 — §7 numbering stability | PASS | S7 replaces §7.4 in place ("REPLACE everything between `### §7.4 ...` and the start of `### §7.5 DB concurrency contract`"). §7.5/§7.6/§7.7 retain their numbers. No renumber proposed. ✓ |
| A6 — LOCK §14.12 wording | PASS | SKETCH §14.12 explicitly prohibits: `scope_binding.tenant_id` ✓, `capability_tier.dispatch_priority` ✓, `[tenants.<tenant_id>]` TOML table family ✓, "multi-tenant primitives" ✓, MVP scope ✓, "Any config keypath containing 'tenant' is a bug" ✓. Comprehensive prohibition |
| A7 — Sentinel §14.44 grammar | PASS (semantically) / FAIL (mechanically) — feeds CE1 | The regex catches all required forms: `multi-tenant` / `multi tenant` ✓ (`multi.tenant` with `.` wildcard); `tenant_id` ✓ (literal); `[tenants.` ✓ (literal); `per-tenant` / `per tenant` ✓ (`per.tenant`); `tenant.isolation` ✓; `tenant.scoping` ✓; `tenant.quota` ✓; `\btenant\b` bare word ✓. Grammar is comprehensive. The FAILURE mode is that the sentinel has NO negation-context exception, so legitimate negation/exclusion/sentinel-self-reference phrasing tripslit — see CE1 |
| A8 — R2 absorption preservation | PASS | CE1 (DROP-ID leak fix → §14.31 sentinel broadening) intact: SKETCH §14.31 unchanged with `^\+.*DROP_[0-9]+(\.[0-9]+)?` pattern. CE2 (§14.36 "exactly 2") intact: SKETCH §14.36 still names exactly 2 matches. CE3 (5th insertion site §5.5_5th) intact: SKETCH §5.5_5th + §14.40/§14.41 still defined. Tool-keyed cascade namespace (LOCK §14.11; sentinels §14.42-§14.43) intact in SKETCH. §1.1.15 + §3.1.15 + §5.11 + §3.1.6 append-text all unchanged in SKETCH §3-§6. ✓ |
| A9 — Cross-sub-drop boundary preservation | PASS | R3 EDIT MANIFEST retroactively edits 5.7-LANDED SPEC text (§1.1.17 §7.2 §7.3 §7.4 §7.5) — dev decision 2026-05-14 authorized this scope (PLAN.md line 25 + line 71 explicitly cite dev decision). OWNERSHIP_CONTRACT.md updates capture retroactive editing (rows 34 + 36 cleaned; row 152 carries the dev-decision-2026-05-14 rationale; row 144 names "Multi-graph / multi-artifact concurrent dispatch" as the replacement; row 193 names "concurrent multi-graph multi-user access" as the replacement for "large pool per tenant"). Cross-sub-drop authority chain intact |
| A10 — Hidden assumption check (§7.2 / §7.3 / §7.5 multi-tenant references) | PASS | §7.2 "Per-tenant cap (multi-tenant mode)" sub-section — Edit S5 deletes ✓; §7.3 "per-tenant LLM-call quota" — Edit S6 reframes to "global LLM-call rate limit" ✓; §7.5 "large pool per tenant" — Edit S8 reframes to "large pool for concurrent multi-graph multi-user access" ✓. All three sites covered by the manifest. The original spawn-prompt A10 hypothesis (§7.5 "per-tenant connection pool") is the same as S8's target — covered ✓ |
| A11 — Stale-concept axis | PASS | No `v2` framing, no `next-gen Hylla` regression, no fantasy library type names (no `ObjectCall` / `NewAgentTool` etc.), no Anthropic tier names, no `<language>`-axis cascade keys reintroduced. R3 cleanly preserves R2's stale-concept rip-out posture. ✓ |

---

## §3 Counterexamples (CONFIRMED)

### CE1 — §14.44 sentinel is structurally unsatisfiable: self-referential pattern + LOCK §14.12 + manifest quoting + replacement-text negation all trip the zero-count regex

**Severity:** critical (blocks Phase 4 close — sentinel CANNOT return 0 even after a perfect manifest execution)

**Sentinel definition** (SKETCH.md line 268; PLAN.md line 324):

> **§14.44** `git grep -ciE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/SKETCH.md workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/PLAN.md` returns 0 — zero multi-tenant residue across the canonical doc set after Phase 4 builder edits complete.

**Why this is a CE — four independent self-trip surfaces:**

1. **Self-referential sentinel pattern.** The sentinel pattern STRING itself contains the literal tokens `multi.tenant`, `tenant_id`, `[tenants.`, `per.tenant`, `tenant.isolation`, `tenant.scoping`, `tenant.quota`, `\btenant\b`. The sentinel is DEFINED in SKETCH.md line 268 AND PLAN.md line 324, both of which are TARGETS of the sentinel grep. **The sentinel command WILL match its own definition lines** — `git grep` does not exclude the line that contains the regex it executes. This alone is at least 2 hits the moment Phase 4 ends (sentinel definitions don't get deleted by Phase 4).

2. **LOCK §14.12 wording is intentionally explicit.** SKETCH.md line 316 defines LOCK §14.12 with verbatim "`scope_binding.tenant_id` does NOT exist", "`capability_tier.dispatch_priority` does NOT exist", "`[tenants.<tenant_id>]` TOML table family does NOT exist", "Any config keypath containing 'tenant' is a bug", "Per dev decision 2026-05-14". These exclusion phrasings are LOAD-BEARING — without them the LOCK has no enforcement teeth. Each phrasing trips the regex. The LOCK MUST remain in SKETCH (planner artifact for Phase 4 builder authority) — Phase 4 builder does NOT delete the LOCK from SKETCH.

3. **R3 EDIT MANIFEST quoting in PLAN.md.** PLAN.md lines 79-321 contain the R3 EDIT MANIFEST verbatim — each edit (S1-S9, P1-P10) quotes the BEFORE text the builder finds and removes/replaces. Every `before` block contains tenant tokens (that's why it's being removed). Independent grep counted >40 hits in PLAN.md from this manifest. Phase 4 builder does NOT delete PLAN.md's Notes section — it executes the manifest against SPEC.md / POLYGLOT, not against the planning artifact that records the manifest. PLAN.md MUST retain the manifest as audit-trail per the cascade workflow (drop dir is git-tracked forever; manifests are part of the planning record).

4. **Replacement-text negation phrasing in SPEC.md + POLYGLOT (post-Phase-4).** Even SPEC.md + POLYGLOT will NOT be tenant-free after Phase 4:
   - **S7 §7.4 replacement** (PLAN.md lines 143-156) intentionally contains: "Multi-tenant namespace separation (DGraph Enterprise feature) is NOT used." (line 145) AND "ships a `tenant_id` per-spawn axis as part of MVP" (line 155 Falsifiable clause). These negation phrases are LOAD-BEARING for the replacement's coherence — the new §7.4 must explain WHY single-DB and what would falsify the claim. The Falsifiable clause specifically NAMES `tenant_id` as the prohibited primitive.
   - **P5 §XVII.2.4 replacement** (PLAN.md lines 247-258) intentionally contains: "REPLACES former multi-tenant model" (line 247), "no `scope_binding.tenant_id`; no per-tenant goroutine quota" (line 249), "without per-tenant weighting" (line 253), "`tenant_id` per-spawn axis" (line 255 Falsifiable). Same load-bearing negation structure.
   - **P3 alternate replacement form** (PLAN.md lines 220-221) preserves "no per-tenant cap exists in MVP — multi-tenant dispatch is NOT in Hylla" — load-bearing negation.
   - **P7 §XVII.3 intro replacement** (PLAN.md line 286) preserves "`dispatch_priority` and `tenant_id` removed per dev decision 2026-05-14 — no multi-tenant in Hylla MVP".

   None of these negation phrases can be removed without losing the LOCK's enforcement context. Yet all of them trip the sentinel.

5. **OWNERSHIP_CONTRACT.md row 152** contains "`scope_binding.tenant_id` were removed — NO multi-tenant in Hylla, per dev decision 2026-05-14" — load-bearing dev-decision rationale, not deletable.

6. **Existing §14.44 self-references in PLAN.md (line 324) and SKETCH.md (line 268)** include the FULL sentinel pattern as command-line text — every regex alternation token is itself a match.

**Independent grep evidence** (full output above 30KB; sample lines):

```
SPEC.md:41:- **§1.1.17 — ... multi-tenant dispatch, and consumer-tuple-spawned operations ...
SPEC.md:243:| `scope_binding` | `scope_binding.tenant_id` | str | unset | Multi-tenant isolation key ...
SPEC.md:1189:### §7.4 Multi-tenant dispatch model
POLYGLOT_GDD_DESIGN_NOTES.md:636:- DGraph 25 designed for this multi-tenant pattern.
POLYGLOT_GDD_DESIGN_NOTES.md:1260:#### XVII.2.4 — Multi-tenant dispatch model
OWNERSHIP_CONTRACT.md:152:**The 5.7 SKETCH author's prompt** carries the directive: "*Your job is to ... `scope_binding.tenant_id` were removed — NO multi-tenant in Hylla ...
PLAN.md:79:**Edit S1 — §1.1.17 invariant — strip "multi-tenant dispatch" ...
PLAN.md:90:**Edit S2 — §3.1.3 table — REMOVE `scope_binding.tenant_id` row ...
SKETCH.md:268:- **§14.44** `git grep -ciE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' ...
SKETCH.md:316:- **§14.12** LOCK: NO multi-tenant primitives in Hylla MVP ...
```

After Phase 4 builder runs the manifest perfectly:
- SPEC.md residue: 4-6 hits (S7 replacement + S1 §1.1.17 if line 41 still contains "multi-tenant dispatch" replaced with "multi-graph/multi-artifact concurrent dispatch" — clean; S2/S3 deleted rows — clean; S4 cleaned; S5 deleted — clean; S6 reframed — clean; S8 cleaned. BUT the S7 replacement text itself contains "Multi-tenant namespace separation ... is NOT used" + "ships a `tenant_id` per-spawn axis" — these REMAIN and trip the sentinel).
- POLYGLOT_GDD_DESIGN_NOTES.md residue: 4-6 hits from P5 replacement negations + P7 intro negation.
- OWNERSHIP_CONTRACT.md residue: 1 hit on row 152 (dev-decision rationale, not deletable).
- PLAN.md residue: >40 hits (manifest quoting + sentinel definition).
- SKETCH.md residue: ~5+ hits (LOCK §14.12 + sentinel §14.44 + §9.1 MOOT + §2.6 / status note).

**Total post-Phase-4 residue: ~55+ hits across the doc set.** Sentinel returns count >> 0. Phase 4 builder cannot mark droplet 5.5.1 `done` because acceptance criterion "All §14.1-§14.44 sentinels in SKETCH.md §8 pass (R3 adds §14.44 zero-residue multi-tenant sweep)" (PLAN.md line 52) FAILS structurally.

**Resolution route** (recommended; dev signs off):

The sentinel must be redesigned with one of these mitigations — pick ONE:

- **Option A (recommended): Narrow the sentinel target list.** Restrict §14.44 to SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md ONLY. Drop OWNERSHIP_CONTRACT.md / SKETCH.md / PLAN.md from the target set. The cascade-workflow MD files (SKETCH / PLAN) are planning artifacts that legitimately catalog removed text + LOCK exclusion phrasing — they are not normative SPEC. AND tighten the regex to use negation-aware lookbehind OR exclude lines containing "NOT used" / "removed" / "is a bug" / "does NOT exist" / "Falsifiable" / "rip-out" / explicit-negation contexts.

- **Option B: Restructure the LOCK + replacement to use positive-only phrasing.** Rewrite LOCK §14.12 + the S7 §7.4 replacement + the P5 §XVII.2.4 replacement to AVOID naming the prohibited primitives. E.g., replace "no `scope_binding.tenant_id`" with "single-DB single-graph-discriminator model" + leave the prohibition implicit. Risky — loses enforcement specificity.

- **Option C: Change the sentinel to a count-bounded sentinel** ("returns ≤ N matches, all in known-acceptable contexts") and document the acceptable contexts explicitly per file. Less satisfying than zero-count but matches the structural reality.

- **Option D (NOT recommended): Delete the SKETCH and PLAN.md after Phase 4 close.** Violates the cascade audit-trail rule ("every QA round and every builder round stays in the tree forever" per CLAUDE.md). Don't.

Recommended: **Option A** — narrow target list to SPEC.md + POLYGLOT only; tighten regex with negation-aware exclusions for any remaining replacement-negation phrasings in SPEC + POLYGLOT.

---

### CE2 — Replacement-text negation phrases in S7 + P5 are structurally inevitable but unaccounted for in sentinel design

**Severity:** moderate (sub-failure of CE1 root cause; resolved by same Option A above)

**Verbatim evidence:**

S7 §7.4 replacement text (PLAN.md lines 143-156):

> ### §7.4 Concurrent multi-graph + multi-artifact dispatch
>
> **Graph identity**: graphs are organized by predicate-field discriminator on nodes (existing 5.2 `[graphs.<key>]` config + `core.GraphConfig` pattern + `graph_key` node-level field). Hylla is single-DB; "graphs" partition data within the single DGraph instance, NOT across namespaces. **Multi-tenant namespace separation (DGraph Enterprise feature) is NOT used.**
>
> ...
>
> **Falsifiable**: a Hylla rebuild that requires per-namespace data separation (DGraph Enterprise multi-tenancy) for routine multi-graph operation; OR a Hylla rebuild that ships a `tenant_id` per-spawn axis as part of MVP.

P5 §XVII.2.4 replacement (PLAN.md lines 247-258):

> Single-DB model. Hylla uses one DGraph instance. "Graphs" partition data via predicate-field discriminator (`graph_key` on nodes; `[graphs.<key>]` config sections per §XIV.1 L3). No DGraph namespace separation; **no `scope_binding.tenant_id`; no per-tenant goroutine quota.**
>
> ...
>
> - **Concurrent ingestion across graphs/artifacts**: each graph or artifact runs its own ready queue; shared worker pool from XVII.2.2. Dispatch fairness: process-level round-robin **without per-tenant weighting** (`dispatch_priority` removed — YAGNI).
> - **Falsifiable**: a Hylla rebuild that ships **`tenant_id` per-spawn axis**, OR uses DGraph Enterprise namespace isolation for routine multi-graph operation.

**Why this is a CE:**

The §14.44 sentinel pattern matches each bolded phrase above. These phrases are NOT residue — they are load-bearing LOCK enforcement context in the replacement text. The Falsifiable clauses in both replacements specifically NAME `tenant_id` as the prohibited primitive — that's the whole point of a Falsifiable clause. Removing the name would gut the falsifiability.

The PLAN.md R3 EDIT MANIFEST design implicitly assumed Phase 4 builder would remove all tenant tokens from SPEC + POLYGLOT, but the replacement text intentionally re-introduces them inside negation contexts. The sentinel pattern is unaware of this contradiction.

**Resolution route:**

Resolved by CE1 Option A — narrow §14.44 target list AND tighten regex to exclude negation contexts. Specifically:

- Add a negative pattern exclusion: lines containing `NOT used` / `not used` / `removed` / `does NOT exist` / `ships a `tenant_id`` / `without per-tenant` / `no per-tenant` / `Multi-tenant namespace separation` / `Falsifiable.*tenant` should be COUNTED-OUT.
- Or rewrite the sentinel as a structural assertion ("no positive use of multi-tenant primitives outside explicit-negation contexts") with explicit allowlisted phrases.

The simpler fix: narrow the sentinel target to non-planning-artifact files AND accept that replacement-text negations in SPEC + POLYGLOT are acceptable (they ARE the LOCK enforcement). Either revise the sentinel definition OR change the acceptance criterion to "all sentinels EXCEPT §14.44 pass; §14.44 returns ≤ N with all N matches in known acceptable contexts listed in the sentinel definition."

---

## §4 Suspected / Borderline (not promoted to CE)

### S1 — SKETCH §2.6 line 31 stale catalog (BORDERLINE)

SKETCH.md line 31 still reads:

> All operation paths covered (cascade walking, DGraph mirror reads/writes, MCP config dispatch, multi-tenant scoping, shadow config reads/writes).

This text exists to assert "no OWNERSHIP_CONTRACT.md §6 extension needed in this SKETCH". Post-R3, OWNERSHIP_CONTRACT §6 has been retroactively edited (row 144 = "Multi-graph / multi-artifact concurrent dispatch"). The §2.6 sentence still lists "multi-tenant scoping" as one of the operation paths supposedly covered by §6 — but §6 no longer covers "multi-tenant scoping" (it was replaced).

This is a **stale catalog**, not a primitive smuggling. The catalog is meta-statement about whether the SKETCH needs to ADD operation paths to §6. The accurate post-R3 reading is "the operation paths covered by §6 in R2 are still covered (none added in R3 SKETCH); §6 row 144 was REPLACED by R3 planner editing OWNERSHIP_CONTRACT pre-Phase-4, but that edit is documented in PLAN.md Notes, not in the SKETCH §2.6 catalog".

**Why borderline, not CE:**

- The sentence's INTENT is to assert "SKETCH adds no new §6 rows" — that intent is still TRUE in R3.
- The catalog's PHRASING ("multi-tenant scoping") is now stale because §6 no longer carries that path under that name.
- If the dev wants the SKETCH catalog to perfectly track OWNERSHIP_CONTRACT §6's current content, replace "multi-tenant scoping" with "multi-graph / multi-artifact concurrent dispatch" in SKETCH §2.6 line 31.
- Either way, this is cosmetic — does not block Phase 4 builder action, does not corrupt the cascade specification.

**Routing**: orchestrator/dev decides whether to do a tiny SKETCH §2.6 line 31 micro-edit, or leave the stale-catalog phrasing intact as planner-context-history. NOT a CE.

### S2 — Manifest delta-block in PLAN.md (S2, S3, S5) shows the `before` row only, no explicit `after` (DESIGN INTENT, not a CE)

Edits S2 (line 90), S3 (line 98), S5 (line 117) instruct the builder to "remove entire row" / "remove entire sub-section" without showing a replacement. The PLAN.md text is explicit ("No replacement — the row is deleted"; "No replacement — section is deleted").

This is correct manifest design. Verified clarity. NOT a CE.

### S3 — POLYGLOT P3 "simpler" footnote may confuse builder (NOT a CE; advisory)

Edit P3 (PLAN.md lines 213-229) first proposes a complex replacement with a Per-algo cap re-author, then footnotes "Simpler: remove ONLY the per-tenant bullet line" (line 225). A Phase 4 builder reading the manifest sequentially may apply the complex replacement (PLAN.md line 221 replacement text), accidentally over-replacing the existing "Per-algo cap" bullet that already lives at POLYGLOT line 1246.

**Mitigation already present**: PLAN.md line 223 explicitly says "Note: 'Per-algo cap' was already a separate bullet; the per-tenant bullet is the one being REMOVED. The replacement is the deletion of the per-tenant bullet only — keep the per-algo bullet as-is." And the manifest concludes "Simpler: remove ONLY the per-tenant bullet line".

Builder discipline (per cascade) is to read the entire P3 block before acting. The footnote IS the authoritative directive. Not a CE — but worth flagging as a small builder-cognitive-load risk if Phase 4 happens via a sub-spawn that processes manifest blocks atomically.

**Resolution route**: NONE required. Builder Spawn Contract preamble already mandates reading the full action item before executing. Advisory only.

---

## §5 §14.44 sentinel zero-residue grep result classification (independent run)

Ran the verbatim sentinel command (with `-n` added) against the canonical doc set on the current tree (pre-Phase-4 state).

**Result**: ~80 hits across 5 files, classified:

| File | Hits | Classification |
|---|---|---|
| SPEC.md | 8 (lines 41, 243, 253, 1128, 1156, 1158, 1183, 1189-1204 range, 1218) | All targeted by manifest S1-S9. POST-PHASE-4: ~2 negation residues from S7 replacement (REAL residue per CE2 — sentinel mis-design, NOT spec residue) |
| POLYGLOT_GDD_DESIGN_NOTES.md | 10 (lines 636, 1209, 1223, 1245, 1256, 1260-1272 range, 1280, 1291-1292, 1298, 1312) | All targeted by manifest P1-P10. POST-PHASE-4: ~4-6 negation residues from P5 + P3 + P7 replacement (REAL residue per CE2) |
| OWNERSHIP_CONTRACT.md | 1 (line 152) | Dev-decision rationale; intentional; not deletable. POST-PHASE-4: still 1 hit |
| PLAN.md | >40 (lines 25, 32, 46, 52, 69, 71, 79, 83, 90, 94, 102, 106, 110, 117, 121, 123, 127, 131, 140, 145, 155, 158, 162, 191, 195, 199, 202, 206, 213, 217, 221, 223, 225, 227, 231, 235, 242, 244, 247, 249, 253, 255, 260, 264, 271, 273, 275, 276, 286, 289, 293, 300, 304, 311, 315, 324) | R3 EDIT MANIFEST quoting + sentinel definition. POST-PHASE-4: PLAN.md not edited by builder; ALL hits remain |
| SKETCH.md | 5+ (lines 3, 5, 15, 31, 113, 266, 268, 296, 316) | LOCK §14.12 definition + sentinel §14.44 definition + status note + §9.1 MOOT + §2.6 catalog. POST-PHASE-4: SKETCH.md not edited by builder; ALL hits remain |

**Post-Phase-4 residue total estimate: ~55+ hits.** Sentinel returns count >> 0. CE1 confirmed via independent verification.

---

## §6 Acceptance-criteria delta

PLAN.md line 52 currently reads:

> All §14.1-§14.44 sentinels in SKETCH.md §8 pass (R3 adds §14.44 zero-residue multi-tenant sweep).

Post-CE1 resolution (Option A recommended), this acceptance criterion must be either:

- **Revised** to "All §14.1-§14.43 sentinels pass; §14.44 returns ≤ N matches with each match documented in §14.44's known-acceptable-context list."
- **Revised** to "§14.44 zero-residue check applies to SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md ONLY; the cascade-workflow planning artifacts (PLAN.md / SKETCH.md) and OWNERSHIP_CONTRACT.md are exempt because they legitimately catalog removed text and dev-decision rationale."
- **Revised** with the regex tightened to exclude negation contexts AND target list narrowed.

Without revision, this acceptance criterion is unsatisfiable and Phase 4 builder cannot mark the droplet `done`.

---

## §7 Hylla Feedback

N/A — this is a planning-artifact review touching only markdown files; no Hylla MCP queries were attempted (Hylla covers committed Go code only, not markdown / TOML / YAML planning artifacts per the cascade evidence-order rule). All evidence gathered via direct `Read` / `git grep`.

---

## §8 Convergence

- **QA Falsification**: 2 CONFIRMED counterexamples (CE1 critical + CE2 moderate, with shared root cause). 2 Suspected / Borderline routed to orchestrator (S1 stale catalog + S2/S3 manifest cognitive-load advisories) but not promoted.
- **QA Proof side check**: line-target accuracy across all S1-S9 + P1-P10 verified ✓. R2 absorptions intact ✓. Stale-concept axis clean ✓. LOCK §14.12 wording comprehensive ✓. §14.44 grammar correct (catches all required forms) but UNSATISFIABLE given current target list + lack of negation-context exception (root of CE1).
- **Verdict**: FAIL — Phase 4 cannot close with §14.44 in its current shape. Resolution: planner-R4 revises §14.44 (and PLAN.md acceptance criterion line 52) per CE1 Option A, then Phase 4 proceeds. No other vector blocks; R3's substantive design (single-DB single-tenant, multi-graph + multi-artifact dispatch model, OSS-first paradigm, LOCK §14.12 prohibition list) is sound. The defect is in the SENTINEL DESIGN, not in the DECISION.
- **Unknowns**: routed back to orchestrator — dev signs off on the CE1 resolution Option (A / B / C). Recommended: A.
