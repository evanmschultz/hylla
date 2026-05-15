# PLAN_QA_PROOF_R4 — DROP_5.5 Config Cascade

**Verdict:** fail

R4 absorbed two of the three artifacts the R3 verdict required: (a) SKETCH §14.44 negation filter + scope narrowing, (b) SKETCH §2.6 line 33 reframe, (c) SKETCH header bump. The R3 EDIT MANIFEST design is preserved verbatim. **But the R4 absorption did not propagate to PLAN.md line 324**, and the new R4 §14.44 filter does not catch three specific phrasings the R3 EDIT MANIFEST itself authors into POLYGLOT_GDD_DESIGN_NOTES.md. Those two regressions (CE1.R4a + CE1.R4b) re-instantiate the structural-unsatisfiability shape of CE1; the builder will fail Phase 4 post-edit verification step 1 (PLAN.md line 324) as currently written.

---

## §1 Per-area verification

### §1.1 §14.44 sentinel satisfiability post-R4 — FAIL

**SKETCH §14.44 as authored (R4 rewrite — line 270):**

```
git grep -iE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md | grep -ivE 'NOT used|does NOT (exist|use)|REMOVED|removed (per|by|in)|Falsifiable.*tenant|Multi-tenant.*NOT|namespace separation.*NOT|\bsingle.tenant\b|namespace 0|guest namespace|no multi.tenant|NO multi.tenant'
```

Scope narrowed to **SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md only** (coordination docs out of scope). ✓ Acknowledged.

**Simulation procedure:** mentally apply S1-S9 to current SPEC.md (lines 41 / 243 / 253 / 1128 / 1156-1158 / 1183 / 1189-1204 / 1218 / §7.7) and P1-P10 to current POLYGLOT_GDD_DESIGN_NOTES.md (lines 1209 / 1223 / 1245 / 1256 / 1260-1272 / 1280 / 1291-1292 / 1298 / 636 / 1312). For each surviving line containing `tenant` (positive `grep -iE`), evaluate each negation pattern.

**Verified filtered (sentinel correctly excludes):**

- SPEC §7.4 replacement intro (S7): `Multi-tenant namespace separation (DGraph Enterprise feature) is NOT used.` — caught by `Multi-tenant.*NOT`. ✓
- SPEC §7.4 replacement Falsifiable line (S7): `Falsifiable: a Hylla rebuild that ... ships a tenant_id per-spawn axis ...` — caught by `Falsifiable.*tenant`. ✓
- POLYGLOT §XVII.2.4 replacement Falsifiable line (P5): `Falsifiable: a Hylla rebuild that ships tenant_id per-spawn axis ...` — caught by `Falsifiable.*tenant`. ✓
- POLYGLOT P5 replacement: `Dispatch fairness: process-level round-robin without per-tenant weighting (dispatch_priority removed — YAGNI).` — caught by `REMOVED` (case-insensitive matches `removed`). ✓ (Side note: this line is filtered because of a `removed` mention elsewhere in the line, suppressing the substantive `per-tenant` mention — over-suppression coincidentally helps here, but it's brittle.)
- POLYGLOT P7 intro replacement: `... dispatch_priority and tenant_id removed per dev decision 2026-05-14 — no multi-tenant in Hylla MVP):` — caught by both `removed (per|by|in)` and `no multi.tenant`. ✓

**Verified NOT filtered (sentinel leaks — POST-Phase-4 residue):**

- **CE1.R4a — POLYGLOT P1 title replacement (line 1209 after Phase 4):**
  > `## Part XVII — Concurrent-by-construction invariant + execution model + multi-graph/multi-artifact dispatch (DROP_5.7; multi-tenant rip-out per dev decision 2026-05-14)`
  - Positive match: `multi-tenant` (in "multi-tenant rip-out").
  - Negation filter check: `removed (per|by|in)` doesn't match — literal text is "rip-out per", not "removed per". No other filter alternative matches "multi-tenant rip-out". **LEAKS.**

- **CE1.R4b — POLYGLOT P5 §XVII.2.4 replacement opener (line ~1262 after Phase 4):**
  > `#### XVII.2.4 — Concurrent multi-graph + multi-artifact dispatch (REPLACES former multi-tenant model; dev decision 2026-05-14)`
  - Positive match: `multi-tenant` (in "former multi-tenant model").
  - Negation filter check: no pattern matches "REPLACES former multi-tenant". `REMOVED` doesn't match `REPLACES`. **LEAKS.**

- **CE1.R4c — POLYGLOT P5 replacement body (line ~1263 after Phase 4):**
  > `Single-DB model. ... No DGraph namespace separation; no scope_binding.tenant_id; no per-tenant goroutine quota.`
  - Positive matches: `tenant_id`, `per-tenant`, `tenant` (multiple substrings).
  - Negation filter check: `no multi.tenant` doesn't match `no scope_binding.tenant_id`. No filter matches `no per-tenant goroutine quota`. (Note: `No DGraph namespace separation` doesn't contain `tenant`, so the `namespace separation.*NOT` filter is irrelevant to this line — there's no `NOT` on that clause.) **LEAKS.**

**Three post-Phase-4 leaks confirmed.** The R4 negation filter was authored against a hypothetical phrasing set ("REMOVED", "NOT used", "Multi-tenant ... NOT", etc.) but the R3 EDIT MANIFEST itself authors three different phrasings ("rip-out per", "REPLACES former multi-tenant", "no scope_binding.tenant_id; no per-tenant") that the filter does not catch.

**This recapitulates CE1.** R3 plan-QA's diagnosis was: "the sentinel structurally cannot pass because the rule-statement preservations match the pattern." R4 narrowed scope (correct) and added a negation filter (correct in shape) but **the negation filter is incomplete relative to the actual phrasings authored by the same R3 EDIT MANIFEST that the sentinel is meant to verify**.

### §1.2 SKETCH §2.6 line 33 fix — PASS

**Note:** the orchestrator prompt referenced "§2.6 line 31"; in the current SKETCH (R4 header expanded lines 1-3) §2.6 is on line **33**. Line drift is a consistent consequence of R4 prose growth in the header.

SKETCH line 33 reads (verbatim):

```
- **§2.6 No OWNERSHIP_CONTRACT.md §6 extension in this SKETCH.** All operation paths covered (cascade walking, DGraph mirror reads/writes, MCP config dispatch, multi-graph/multi-artifact concurrent dispatch, shadow config reads/writes). Cross-refs to §1.1.17/§7 are added in the new SPEC text per the mandate — no new §6 rows needed.
```

Contains "multi-graph/multi-artifact concurrent dispatch" — matches OWNERSHIP_CONTRACT.md §6 line 144 reframe (verified: `Multi-graph / multi-artifact concurrent dispatch (graph identity via predicate-field discriminator; concurrent ingestion and reads across graphs and artifacts per §7.4).`). No stale "multi-tenant scoping" remains. ✓

### §1.3 R4 header bump — PASS

SKETCH lines 1-3 verified:

- Line 1: `# DROP_5.5 — Config cascade + MCP config surface (SKETCH R4)` — version label bumped to R4. ✓
- Line 3 prose: explicitly names "R4 — narrow R3 absorption of plan-QA R3 findings (sentinel §14.44 structural-unsatisfiability fix + SKETCH §2.6 line 31 stale-enumeration micro-edit)" and itemizes both fixes (the sentinel scope narrowing + the §2.6 reframe). ✓

(Side note: line 3 still says "§2.6 line 31" referring to the pre-R4 line position; the actual fixed line is now line 33 post-header-bump. Not a verdict-changer — the description in prose correctly identifies which fix it is even if the line number drifted.)

### §1.4 R3 substantive design preserved — PASS

Spot-checks:

- **LOCK §14.12 wording (SKETCH line 318):** verbatim preservation of R3 text — "NO multi-tenant primitives in Hylla MVP — single-tenant single-DB model ... `scope_binding.tenant_id` does NOT exist in the tuple sub-axis registry. `capability_tier.dispatch_priority` does NOT exist ... `[tenants.<tenant_id>]` TOML table family does NOT exist ... Per dev decision 2026-05-14." ✓
- **R3 EDIT MANIFEST in PLAN.md Notes:** S1-S9 + P1-P10 + intro all present and intact at PLAN.md lines 73-320. Edits are surgical, in-place, no renumbering. ✓
- **OWNERSHIP_CONTRACT.md 5 R3 edits:**
  - Row 34: `Concurrent multi-graph + multi-artifact dispatch model (§7.4 sub-section NEW)` ✓
  - Row 36: `Tuple sub-axis additions: capability_tier.concurrency_max` (dispatch_priority + tenant_id stripped) ✓
  - §6 line 144: `Multi-graph / multi-artifact concurrent dispatch` ✓
  - Line 152: 5.7 SKETCH-author prompt names "`capability_tier.dispatch_priority` and `scope_binding.tenant_id` were removed — NO multi-tenant in Hylla, per dev decision 2026-05-14" ✓
  - Line 193: `large pool for concurrent multi-graph multi-user access` (replacing "per tenant") ✓
- **R2 absorptions intact:**
  - CE1 DROP-ID leak: §14.31 sentinel `^\+.*DROP_[0-9]+(\.[0-9]+)?` covers any DROP-ID leak generically ✓
  - CE2 sentinel miscalibration: §14.36 `hylla.config.set` count = exactly 2 ✓
  - CE3 §6.11.2 5th insertion site: SKETCH §5.5_5th present (lines 274-292) ✓
  - Tool-keyed cascade LOCK §14.11 (line 317) ✓
  - Sentinels §14.40-§14.43 (lines 260-266) ✓

### §1.5 Open issue — PLAN.md line 324 verification stale (NEW R4 finding)

**MEDIUM (cascading into HIGH if builder executes PLAN.md verification literally).** PLAN.md line 324 — the Phase-4 builder's first post-edit verification step — still carries the **R3** sentinel pipeline + scope:

```
1. Run sentinel §14.44: `git grep -ciE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/SKETCH.md workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/PLAN.md` — MUST return 0.
```

This differs from SKETCH §14.44 (R4) in three ways:

1. **Scope wider** — includes OWNERSHIP_CONTRACT, SKETCH, PLAN.md itself; R4 narrowed sentinel scope to SPEC.md + POLYGLOT only.
2. **No negation filter** — uses `-c` count (no `grep -ivE` pipeline).
3. **Gate is "MUST return 0"** — even the R4 SKETCH-narrowed pipeline produces non-zero on coordination docs (LOCK §14.12 + EDIT MANIFEST + OWNERSHIP §6 reframe all legitimately contain `tenant`).

A builder following PLAN.md line 324 literally will treat the R3 (broad-scope, no-filter) sentinel as the gate, fail it, and either rip out legitimate rule-statement preservations or escalate. This is the **same propagation gap pattern** as CE1's underlying cause — the R4 absorption updated SKETCH §14.44 but did not propagate the new sentinel formulation downstream into the PLAN.md verification step.

### §1.6 §14 namespace collision advisory carryforward

§10 LOCKs use §14.1-§14.12; §8 sentinels use §14.1-§14.44. Two §14.N spaces sharing the same numeric prefix. Pre-existing R2 inheritance — not introduced by R4. Flagged as remaining advisory per the orchestrator's R4 prompt; not a verdict-blocker for this round. Recommend a future micro-edit drop renumbering the LOCK series to §15.N (or similar) to remove the collision before another planner mistakenly cross-references.

---

## §2 Anti-fabrication audit (5 clauses)

- **Tool-call-per-claim** — every quoted line read via `Read` against the actual file. ✓
- **Quote-actual-content** — verbatim quotes from SKETCH lines 1, 3, 33, 270, 317, 318; PLAN.md lines 1-326; OWNERSHIP_CONTRACT rows 34/36/144/152/193. ✓
- **Verify-existence** — confirmed all three CE1.R4a/b/c phrasings exist in PLAN.md's R3 EDIT MANIFEST (P1 line 199, P5 line 247, P5 line 249) before claiming the sentinel will leak. ✓
- **Block-not-invent** — claims about leakage backed by mental application of the documented `grep -ivE` filter against documented EDIT MANIFEST replacement text; no invented phrasings. ✓
- **Self-audit-before-write** — re-checked the negation patterns against each leak candidate (lowercase `-i` interpretation, `.*` greediness, substring semantics like `tenancy` containing `tenant`). ✓

---

## §3 Hylla Feedback

None — no Hylla queries needed for an MD-only SPEC-amendment-plan QA pass. All evidence sourced from `Read` against the relevant drop dir + project-root MD files.

---

## §4 Verdict synopsis

**FAIL — two R4-introduced gaps re-instantiate CE1's structural-unsatisfiability shape:**

1. **CE1.R4 — SKETCH §14.44 negation filter is incomplete** relative to phrasings the R3 EDIT MANIFEST authors ("rip-out per", "REPLACES former multi-tenant", "no scope_binding.tenant_id"). Post-Phase-4, three leaked lines fail any "MUST be empty" gate.
2. **CE1.R4-propagation — PLAN.md line 324 still carries the R3 broad-scope + no-filter sentinel as the Phase-4 verification step.** Builder executing literally will fail.

**R3 substantive design is preserved verbatim** (multi-tenant rip-out, LOCK §14.12, EDIT MANIFEST S1-S9 + P1-P10, OWNERSHIP 5 edits). The R4 absorption correctly identified the two surface-level edits (§14.44 rewrite + §2.6 fix + header bump) and executed both. The propagation gap is mechanical — the new sentinel formulation needs to either:

- **Option A** — extend the negation filter to also catch `rip-out (per|by|in)`, `(REPLACES|replaces) (former|prior) multi.tenant`, and `no (scope_binding\.tenant_id|per.tenant)`.
- **Option B** — rephrase the three R3 EDIT MANIFEST replacement texts to use only filter-friendly phrasings (e.g., "multi-tenant REMOVED per dev decision" instead of "multi-tenant rip-out per dev decision"; "REMOVES former multi-tenant model" instead of "REPLACES former multi-tenant model"; "NOT used: scope_binding.tenant_id; NOT used: per-tenant goroutine quota" instead of "no scope_binding.tenant_id; no per-tenant goroutine quota").
- **Option C** — change the §14.44 gate semantics from "empty output" to "all lines explained" — list each expected residual line as a known-good exemption.

PLAN.md line 324 must be updated to match whichever option is chosen.

**Advisory carryforward:** §10 LOCK §14.N / §8 sentinel §14.N namespace collision — not a verdict-blocker; defer to a future micro-edit drop.
