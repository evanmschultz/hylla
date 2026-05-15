# DROP_5.7 — Plan-QA Proof, Round 2

**Verdict:** pass

**Round:** 2
**Reviewer:** go-qa-proof subagent (opus)
**Date:** 2026-05-14
**Scope:** SKETCH.md R2 (553 lines; Status header `R2 — broad-sweep absorption ... 2026-05-14`) + PLAN.md R2 (state: planning, R2 in-place revision; 54 A-bullets A1-A46 with sub-bullets) + OWNERSHIP_CONTRACT.md (3 new rows at 75, 76, 77) + POLYGLOT_GDD_DESIGN_NOTES.md Part XVII (line 1256 tier-strip applied).

**Sources read (this session):**
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md` (full, R2)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/PLAN.md` (full, R2)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/PLAN_QA_PROOF.md` (R1, full — for absorption verification)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/PLAN_QA_FALSIFICATION.md` (R1, full — for absorption verification)
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (lines 60-77, 100-150)
- `POLYGLOT_GDD_DESIGN_NOTES.md` Part XVII (lines 1100-1340)
- `SPEC.md` (lines 15-20, 688-690, 1320-1325)

Verdict is `pass` because all 13 R1 absorption items resolve cleanly with quote evidence per item, no new gaps surface from R2 in cross-cutting verification, sentinel grammar is correct (including pre/post-renumber distinguishability), A-bullet ↔ sentinel mapping reconciles, OWNERSHIP_CONTRACT cross-refs are bidirectional, and the broad-sweep absorption (workflow-version-token scrub in SPEC-content SKETCH sections §4.3 + §4.5) is confirmed clean.

---

## 1. R1 findings — absorption verification table

Each R1 finding (proof + falsification) verified against the R2 SKETCH/PLAN with verbatim ≤2-line quote.

| R1 finding | Severity | Absorption verdict | Evidence quote |
|---|---|---|---|
| **A1** (renumber-completeness) | HIGH | RESOLVED | SKETCH §13.41-§13.41.f line 435-440: 6 top-level renumber sentinels (`^## 8\. Quality bars` … `^## 13\. References`) + §13.41.neg.a/b line 444-445 (old `## 7. Quality bars` / `## 12. References` must be 0). SKETCH §7 line 296-315 lists exhaustive 18+ inbound-ref table. |
| **A2 / C1** (SKETCH §4.0 line 74 mis-cites §13.5) | LOW | RESOLVED | SKETCH §4.0 line 74 now reads "Sentinels §13.41-§13.44 + §14.1 verification sentence both enforce this." (was "Sentinel §13.5 LOCK"). |
| **A3 / C2** (§13.10 unmapped) | LOW | RESOLVED | PLAN.md line 93 adds A2.5: "§1.1.17 slot still present after replacement edit: `grep -E '^- \*\*§1\.1\.17\b' SPEC.md` returns ≥1 (slot not accidentally deleted). (SKETCH §13.10)" — direct mapping. |
| **A9** (`enrichment_ineligible` hidden schema dependency) | HIGH | RESOLVED | SKETCH §14.2 line 492: "`enrichment_ineligible` is a LOGICAL STATE defined in §7.1 for scheduler semantics. The per-node DGraph predicate that STORES this state ... is NOT authored by 5.7 — it is owned by DROP_5b retroactive (§4.1.1 predicate registration). ... A `[FUTURE §4.1.1-status]` bracket-marker in §7.1 MUST mark this dependency explicitly". Plus OWNERSHIP_CONTRACT row 75. |
| **A10** (ceiling formula contradiction + missing SPEC text) | MEDIUM | RESOLVED | SKETCH §4.3 line 112: "the process ceiling is `min(NumCPU * 4, 64)` (hard maximum; never configurable above this). ... AND a structured WARNING-level log entry is emitted at startup ... No silent clamping — every ceiling-hit is visible in startup logs." SKETCH §14.3 line 495-496 codifies the fail-loud rule. |
| **A_open.1** (§12 References renumber omitted) | HIGH | RESOLVED | SKETCH §4.0 line 76: "**ALSO: §12 'References' → §13 'References' (CRITICAL — planner-QA confirmed SPEC has 12 sections, not 11).**" Plus sentinel §13.41.f + §13.41.neg.b. Plus SKETCH §11 line 359 corrected: "Before 5.7: SPEC.md has 12 numbered top-level sections ... After 5.7: 13 numbered top-level sections." |
| **A_open.2** (SKETCH SPEC-content contains 5.X tokens) | MEDIUM | RESOLVED | SKETCH §4.3 line 116: "config cascade (§3.1.X); one tenant cannot starve the pool. Default 4 workers per tenant; config-cascade-owned (exact storage in a future config-cascade SPEC-revision drop)." — replaced `L_3 / L_4 config (5.5 territory)`. SKETCH §4.5 line 155-157 similar: `§3.1.X` + "a future config-cascade SPEC-revision drop". Section §9 routing notes retain workflow IDs (SKETCH metadata, not SPEC text — out of §13.46 sentinel scope). |
| **F1** (no sentinel for §14.3 ceiling-text) | MEDIUM | RESOLVED | SKETCH §13.49 line 455: `awk '/^### §7\.2/,/^### §7\.3/' SPEC.md \| grep -cE 'ceiling\|process.wide'` returns ≥1. Plus §13.50 line 456 for the WARNING-log requirement. |
| **F2** (no sentinel for DM-LLM-dormant text) | LOW | RESOLVED | SKETCH §13.51 line 457: `awk '/^### §7\.3/,/^### §7\.4/' SPEC.md \| grep -cE 'dormant\|AST IS the decision\|no DM.LLM needed'` returns ≥1. PLAN A41 references it. |
| **F3** (no sentinel for multi-form pinning note) | LOW | RESOLVED | SKETCH §13.52 line 458: `awk '/^### §7\.4/,/^### §7\.5/' SPEC.md \| grep -cE 'artifact_allow.*version_pin\|version_pin.*artifact_allow'` returns ≥1. PLAN A42 references it. |
| **F4** (en-dash drift in §5.1 table) | HIGH | RESOLVED | SKETCH §5.1 line 237-238 uses ASCII hyphens `(1-256)` and `(1-100)` (visually-inspected match against sentinel `1-256` / `1-100` patterns). PLAN.md droplet builder-instruction item 5 (line 85): "ASCII hyphens in range columns, NOT en-dashes." — explicit directive. |
| **C1** (SKETCH §7 cross-ref slip `§13.8.a/b`) | LOW | RESOLVED | SKETCH §7 line 319: "Sentinel §13.41 verifies ... Sentinel §13.44 verifies `[FUTURE §7]` no longer appears in §6.3." (was `§13.8.a / §13.8.b`). |
| **C3** (§13.43 grammar weakness) | MEDIUM | RESOLVED | SKETCH §13.43.a line 449: positive `grep -cE '§11 migration\|§12 deferred' SPEC.md` returns ≥1; §13.43.b line 450: inverse `grep -cE '§10 migration\b\|§11 deferred\b' SPEC.md` returns 0. Distinguishability verified in §3.3 below. |

**Total R1 items absorbed: 13/13.** No R1 finding left open. Routed to dev (A7 SUSPECTED) was absorbed at source via dev decisions B1/B2/B3.

---

## 2. Dev design decisions (B1/B2/B3) — absorption verification

### 2.1 B1 — kill Anthropic tier abstraction at SOURCE

**Source change verified (POLYGLOT_GDD_DESIGN_NOTES.md line 1256):**

> "**Cost model**: DM-LLM dispatch counts against the per-tenant LLM-call quota. DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.X resolves the model identifier. No provider-coupled tier names in SPEC — model binding lives in the cascade."

Prior R1 text was: "DM-LLM is a cheap-model role (e.g. haiku-class); per-unit enrichment is the expensive-model role (sonnet/opus-class)." — fully replaced. No `haiku|sonnet|opus|cheap.{0,10}model|expensive.{0,10}model|model.class|tier.class` matches in the line.

**SKETCH §4.4 line 141 confirms:** "DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.X resolves the model identifier. No provider-coupled tier names in SPEC — model binding lives in the cascade."

**SKETCH §14.11 LOCK line 528:** "SPEC.md and POLYGLOT_GDD_DESIGN_NOTES.md Part XVII MUST NOT contain Anthropic-model-class names (`haiku`, `sonnet`, `opus`) or cost-tier framing (`cheap-model role`, `expensive-model role`, `model-class`, `tier-class`)."

**Sentinel §13.56 line 471:** `git diff HEAD SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md | grep -ciE '^\+.*(haiku|sonnet|opus|cheap.{0,10}model|expensive.{0,10}model|model.class|tier.class)'` returns 0.

**PLAN A46 line 144** maps the sentinel to acceptance criterion. **Cascade-reference replacement coherent.**

### 2.2 B2 — hybrid Option C structured-output dispatch

**SKETCH §4.7 line 189-207 authored as new §7.6.** Enum confirmed at lines 193-197:

> "- `object` — dispatcher uses `ObjectCall[T]` (requires provider `ObjectMode` support); returns an `ObjectResult[T]`.
> - `tool` — dispatcher uses `AgentTool[T]` via `NewAgentTool[TInput any]`; returns structured result via tool-calling (requires provider tool-calling support).
> - `auto` — dispatcher probes provider capability at startup. If provider supports `ObjectMode`, uses `object`. If provider supports only tool-calling, uses `tool`. If provider supports neither, fails loudly at startup with a structured error naming the algorithm and the missing capability. No silent fallback."

**Fantasy type references (line 199):** "`charm.land/fantasy.ObjectMode`, `ObjectResult[T]`, `NoObjectGeneratedError`, `Agent`, `NewAgentTool[TInput any]`. These are the fantasy-layer primitives the dispatcher uses — new, not yet in tree." All 5 cross-refs present (`ObjectCall[T]` named in line 193, `AgentTool` named in line 194, `Agent` + `ObjectMode` + `NoObjectGeneratedError` in line 199).

**Fail-loud startup validation rule (line 201):** "**DISPATCHER LOCK:** a provider–algo mismatch (`output_mode=object` + provider lacking `ObjectMode`) MUST fail loudly at startup. Never at enrichment dispatch time (too late). Mismatch discovery at request-time is a correctness bug."

**Sentinel §13.53 line 462:** `grep -cE 'output_mode' SPEC.md` returns ≥1.
**Sentinel §13.54 line 463:** `awk '/^### §7\.6/,/^### §7\.7|^## [89]\./' SPEC.md | grep -cE 'fail.{0,10}loud|startup.*fail|fail.*startup'` returns ≥1.

**PLAN A43-A44 lines 141-142** map to both sentinels. **Verdict: B2 absorption clean.**

### 2.3 B3 — `models.<algo_id>` cascade keypath family

**SKETCH §4.8 line 209-225 authored as new §7.7.** Keypath family confirmed at lines 213-218:

> "- Each algorithm `<algo_id>` in the registry (e.g. `dm_llm`, `concept_extraction`, `summarization`) MAY have a corresponding `models.<algo_id>` key in the config cascade (§3.1.X).
> - The value at `models.<algo_id>` is the model identifier string (e.g. `anthropic/claude-3-5-haiku-20241022` or any provider-prefixed ID per §2.1 capability axis config).
> - Resolution follows the full cascade L_0-L_6; the most-specific non-empty layer wins.
> - **Fail-loud if unset at every cascade layer:** if `models.<algo_id>` is unresolved ... startup MUST fail with a structured error naming the algorithm and the missing keypath. No silent fallback to any default model."

**Note:** line 216 contains the example identifier `anthropic/claude-3-5-haiku-20241022`. This is **not** a tier name — it is a provider-prefixed concrete model ID. The B1 prohibition is on "model-class" / "tier-class" / `haiku-class` (the tier abstraction), not on concrete model IDs in cascade values. Sentinel §13.56 uses `haiku|sonnet|opus` patterns, so a SPEC additions diff containing this exact identifier WOULD trip §13.56. **Mitigation:** the SPEC text (5.7's actual diff into SPEC.md) does not duplicate this example — SKETCH §4.8 line 216 is SKETCH metadata illustrating the keypath VALUE shape; builder authoring §7.7 should describe the value as "the model identifier string" without inlining a `haiku`-bearing example. **Flagging as a low-severity builder caution** (not a planner finding — SKETCH explanatory examples are fair game). PLAN.md droplet "what builder does" item 4 §7.7 instruction (line 82) says "fail-loud if unset at all cascade layers" — no requirement to include the example. Builder discipline preserves §13.56.

**Algo-entry field reference (line 211):** "algorithm registry entries carry a `model_keypath: string` field ... `model_keypath` references the cascade location of the model identifier for that algorithm".

**Three-way ownership split (lines 220-223):**

> "- The `models.<algo_id>` cascade keypath FAMILY is 5.5-territory (config cascade owns keypath family declaration; a future config-cascade SPEC-revision drop specifies storage).
> - The `model_keypath` algo-entry field shape is a future algorithm-registry SPEC-revision drop territory.
> - 5.7 REFERENCES both (DM-LLM in §7.3 uses `models.dm_llm`; the DISPATCHER in §7.6 reads `model_keypath` to resolve the correct cascade key). §7 is the canonical cross-ref for the resolution-and-fail-loud behavior."

**L_0-L_6 cascade resolution (line 217):** confirmed.

**Fail-loud-if-unset rule (line 218):** confirmed.

**Sentinel §13.55 line 467:** `awk '/^### §7\.7/,/^## [89]\./' SPEC.md | grep -cE 'model_keypath|models\.<algo_id>'` returns ≥1.

**PLAN A45 line 143** maps to §13.55. **Verdict: B3 absorption clean.**

**Note on §13.55 grammar:** the sentinel checks `model_keypath` OR `models\.<algo_id>`. Either form satisfies. If builder uses ONLY `model_keypath` in §7.7 and doesn't use literal `models.<algo_id>`, sentinel still passes (the field name is the more naturally-described handle in SPEC text). Acceptable grammar.

---

## 3. Sentinel + A-bullet expansion verification

### 3.1 Sentinel count

Counted independently from SKETCH §13 lines 381-478:

| Sentinel range | Count | Lines |
|---|---|---|
| §13.1-§13.10 (invariant + 6 clauses) | 10 | 381-390 |
| §13.11-§13.20 (§7 structure) | 10 | 394-403 |
| §13.21-§13.30 (§7 content) | 10 | 407-416 |
| §13.31-§13.40 (§3.1.3 additions) | 10 | 420-429 |
| §13.41 + §13.42 + §13.41.c-f (top-level renumber positive) | 6 | 435-440 |
| §13.41.neg.a + §13.41.neg.b | 2 | 444-445 |
| §13.43.a + §13.43.b + §13.44 (cross-ref + bracket-marker) | 3 | 449-451 |
| §13.49 + §13.50 + §13.51 + §13.52 (LOCK coverage F1/F2/F3) | 4 | 455-458 |
| §13.53 + §13.54 (B2 dispatch) | 2 | 462-463 |
| §13.55 (B3 keypath) | 1 | 467 |
| §13.56 (B1 tier-strip) | 1 | 471 |
| §13.45-§13.48 (discipline) | 4 | 475-478 |

**Total: 63 sentinels.**

**Discrepancy from spawn-prompt:** spawn-prompt claimed planner said 56 (vs R1's 48). Actual R2 count is 63. R1 base 48 + R2 additions (§13.41.c/d/e/f = 4) + (§13.41.neg.a/b = 2) + (§13.43.a/b replaces single §13.43, net +1) + (§13.49-§13.52 = 4) + (§13.53-§13.54 = 2) + (§13.55 = 1) + (§13.56 = 1) = 48 + 4 + 2 + 1 + 4 + 2 + 1 + 1 = 63. Math checks. **Planner-claim of 56 understates by 7; not a substantive issue — count is higher (more coverage, not less). Flagging as housekeeping.**

### 3.2 A-bullet count

Counted independently from PLAN.md lines 91-144:

A1, A2, A2.5, A3, A4, A5, A6, A7, A8, A9, A10, A11, A12, A13, A14, A15, A16, A17, A18, A19, A20, A21, A22, A23, A24, A25, A26, A27, A28, A29, A30, A31, A32, A31.c, A31.d, A31.e, A31.f, A31.neg.a, A31.neg.b, A33.a, A33.b, A34, A35, A36, A37, A38, A39, A40, A41, A42, A43, A44, A45, A46

= **54 A-bullets.** Matches planner claim of "38→54".

### 3.3 §13.43.a/b distinguishability verification (C3-R2)

**Pre-renumber state — SPEC.md line 17 (verbatim, confirmed via Read this session):**

> "**§1.1.1 Stdio MCP only.** The rebuild's MCP transport is stdio. HTTP transport is dropped entirely (it lives only in §10 migration and §11 deferred, never as a target capability)."

**Pattern analysis:**

| Sentinel | Pattern | Pre-renumber line 17 | Post-renumber line 17 | Distinguishes? |
|---|---|---|---|---|
| §13.43.a positive | `§11 migration\|§12 deferred` | matches `§11 migration`? **NO** (line 17 has "§11 deferred", not "§11 migration"). Matches `§12 deferred`? **NO** (line 17 has "§11 deferred"). Pre-renumber count: 0 | After renumber line 17 becomes "§11 migration and §12 deferred". Matches `§11 migration` YES + `§12 deferred` YES. Count: ≥1 | YES (0 vs ≥1) |
| §13.43.b inverse | `§10 migration\b\|§11 deferred\b` | matches `§10 migration\b` YES + `§11 deferred\b` YES. Pre-renumber count: ≥1 | After renumber line 17 forms are gone. Count: 0 | YES (≥1 vs 0) |

**Both sentinels distinguish.** §13.43.a fires only post-renumber; §13.43.b fires only pre-renumber. The combined battery correctly gates the renumber sweep for line 17.

**Caveat (in scope per C1-R2):** §13.43.a/b only cover line 17's specific renumber. Lines 52, 185, 343, 590, 689, 857, 873, 1158, 1169, 1302-1305, 1320, 1328-1340 (the other 13 inbound cross-ref lines from SKETCH §7 table) have NO line-specific sentinel coverage. See §6 below for the C1-R2 detailed assessment.

### 3.4 A-bullet ↔ sentinel mapping

R1 had 1 unmapped sentinel (§13.10) and ambiguous group-coverage on A2/A6. R2:

- A2.5 (PLAN line 93) → §13.10 (SKETCH line 390): direct 1:1 mapping for the slot-survival check. RESOLVED.
- A2 → §13.2-§13.7 (group; 6 sentinels): unchanged grouping; fine.
- A6 → §13.12-§13.16 + §13.53-§13.55 (PLAN line 97): expanded to also cover §7.6 and §7.7 sub-section presence. Per the language of A6 "All 7 §7 sub-sections present: §7.1 through §7.7 headers match. (SKETCH §13.12-§13.16 + §13.53-§13.55 for §7.6/§7.7)" — note: §13.12-§13.16 only covers §7.1-§7.5. §13.53/§13.54 reference §7.6 content (output_mode + fail-loud) but do not check that `^### §7\.6` header LITERALLY exists. Similarly §13.55 covers §7.7 content but not header presence. **Header-presence sentinels for §7.6 and §7.7 are not directly in §13.12-§13.16 nor §13.53-§13.55.** §13.53/§13.54 use `awk '/^### §7\.6/,...'` ranges — which assume the header exists. If the header is missing, the awk range collapses and the sentinel returns 0 — sentinel still fails. **Indirect coverage acceptable.** A6 mapping accurate. RESOLVED.

All 63 sentinels map to at least one A-bullet (some via groupings A2, A6, A31, A33). A-bullet ↔ sentinel reconciliation clean.

---

## 4. OWNERSHIP_CONTRACT.md cross-ref verification

Read OWNERSHIP_CONTRACT.md §1 rows 75, 76, 77 (independently re-confirmed via Read offset=60 limit=100).

### 4.1 Row 75 — `enrichment_status` DGraph predicate

**Verbatim (line 75):**

> "`enrichment_status` DGraph predicate — per-node predicate storing enrichment state (`enriched`, `enrichment_ineligible`). 5.7 authors the LOGICAL STATE in §7.1 (scheduler semantics); the per-node DGraph predicate home in §4.1.1 is NOT authored by 5.7. A `[FUTURE §4.1.1-status]` bracket-marker in §7.1 marks the dependency. | **DROP_5b retroactive** (§4.1.1 predicate registration — adds `enrichment_status: string @index(hash)` or equivalent 6th sibling predicate) | 5.7 §7.1 (references state; depends on DROP_5b schema-slot)"

**Bidirectional cross-ref check:** Row 75 references 5.7 §7.1; SKETCH §14.2 LOCK (line 492) references "DROP_5b retroactive (§4.1.1 predicate registration)". Row 74 (the §6.3 stub-deadlock row from prior plan-QA) references 5.7 ownership for "execution model owns dep-set semantics + stub-node enrichment behavior". Triangle (74 ↔ 75 ↔ §14.2 LOCK) closed.

**Verdict: CLEAN.**

### 4.2 Row 76 — `output_mode` field in algo-entry records

**Verbatim (line 76):**

> "`output_mode` field in algo-entry records — declares structured-output mechanism (`object` / `tool` / `auto`) for each algorithm. The DISPATCHER behavior that reads `output_mode` and switches modes (including fail-loud startup validation) is 5.7-owned (§7.6). The algo-entry field shape is a future algorithm-registry SPEC-revision drop. | **5.7** (SPEC §7.6 dispatcher behavior) + **future algorithm-registry SPEC-revision drop** (algo-entry `output_mode` field shape) | 5.7 §7.6 cross-refs future drop; future drop cross-refs 5.7 §7.6 for dispatch semantics"

**Split-boundary check:** dispatcher behavior (read `output_mode`, switch modes, validate at startup) is 5.7 (§7.6). Field shape (where `output_mode` lives in the algo-entry record + valid enum values formalized) is the future algorithm-registry drop. **Clean boundary.** SKETCH §4.7 line 203-205 echoes the same split: "5.7 owns: SPEC §7.6 declaring the dispatcher behavior... Future algorithm-registry SPEC-revision drop owns: `output_mode` field shape in algo-entry records; per-algo declarations."

**Verdict: CLEAN.**

### 4.3 Row 77 — `models.<algo_id>` cascade keypath family

**Verbatim (line 77):**

> "`models.<algo_id>` cascade keypath family — each algorithm `<algo_id>` MAY have a `models.<algo_id>` key in the config cascade resolving to the model identifier string. `model_keypath: string` algo-entry field references the cascade location. Resolution follows L_0-L_6; fail-loud if unset at all layers. 5.7 owns the resolution + fail-loud semantics (§7.7). | **5.5** (cascade keypath family declaration + storage, future config-cascade SPEC-revision drop) + **future algorithm-registry SPEC-revision drop** (`model_keypath` algo-entry field shape) + **5.7** (§7.7 resolution semantics + fail-loud rule) | 5.7 §7.7 + §7.3 (DM-LLM uses `models.dm_llm`); 5.5 + algo-registry drop cross-ref 5.7 §7.7"

**Three-way split check:**
- Family declaration + storage → 5.5 (config cascade).
- Field shape → future algorithm-registry drop.
- Resolution + fail-loud semantics → 5.7 (§7.7).

Three boundaries cleanly separated. SKETCH §4.8 lines 220-223 echo identically. **No overlap.** Cross-refs in the "consumers" column flow correctly (5.7 §7.7 + §7.3 reads `models.dm_llm`; 5.5 + algo-registry drop reference 5.7 for resolution semantics).

**Verdict: CLEAN.**

---

## 5. C1-R2 / C2-R2 / C3-R2 verdicts (orchestrator-flagged)

### 5.1 C1-R2 — A1's 14 inbound cross-ref lines: per-line sentinel coverage

**Concern:** A1 (R1 falsification) enumerated 14 distinct SPEC.md lines (17, 52, 185, 343, 590, 689, 857, 873, 1158, 1169, 1302-1305, 1320, 1328-1340) that need renumber. Does R2 add sentinels covering EACH line individually?

**R2 sentinel inventory for cross-refs:**

- §13.41-§13.41.f: 6 sentinels for top-level header renumbers (§8 Quality bars, §9 Consumer contracts, §10, §11 Migration, §12 Deferred, §13 References).
- §13.41.neg.a/b: 2 negatives (old `## 7. Quality bars` and `## 12. References` must be 0).
- §13.43.a/b: positive + inverse for "§11 migration|§12 deferred" tokens (covers line 17).
- §13.44: `[FUTURE §7]` removed from §6.3.

**Coverage assessment:**
- Line 17 ("§10 migration and §11 deferred"): **covered** by §13.43.a/b (verified §3.3 above).
- Line 185 ("§11 deferred rationalization"): post-renumber becomes "§12 deferred rationalization" — §13.43.a matches `§12 deferred`, §13.43.b verifies `§11 deferred\b` is 0. Wait — would §13.43.b false-positive on line 185 *before* renumber? Line 185 contains "§11 deferred rationalization" — pattern `§11 deferred\b` requires word-boundary after "deferred". "deferred rationalization" — there's a space after "deferred", which is word-boundary. So yes, `§11 deferred\b` matches line 185 pre-renumber. So §13.43.b pre-renumber would return ≥1 from both line 17 AND line 185. Post-renumber both should be gone. Sentinel still distinguishes (≥1 pre vs 0 post). **Covered.**
- Line 52 ("see §8" / "carry forward to §8"): post-renumber "see §9" / "§9". Not directly verified by any sentinel — §13.43.a/b grammar doesn't include §8/§9 forms. **NOT covered by line-specific sentinel.**
- Line 343, 590, 689, 857, 873, 1158, 1169, 1302, 1304, 1305, 1320, 1328-1340: similar — these involve §8/§9/§10 inbound refs (not the §11/§12 forms §13.43.a/b checks). **NOT covered by line-specific sentinels.**

**Verdict: C1-R2 PARTIALLY RESOLVED.** R2 adds 10 renumber-related sentinels but the **per-line individual inbound cross-ref coverage is incomplete by sentinel-only metric.**

**Mitigating factors:**
1. SKETCH §7 lines 296-315 contains an exhaustive 18+ inbound-ref TABLE that the builder MUST reference (line 294: "The builder must search SPEC.md for all occurrences of `§7`, `§8`, `§9`, `§10`, `§11`, `§12` ...").
2. SKETCH §14.1 LOCK line 486: "Failing to update ANY cross-ref is a substantive build-QA finding." — gates build-QA explicitly.
3. SKETCH §7 line 317: "The builder audits ALL sub-section headers under renumbered sections, not just `##` top-level headers." — broadens builder responsibility.
4. The TOP-LEVEL renumber sentinels §13.41-§13.41.f catch the structural failure case (if §7 is not inserted or §8 doesn't become Quality bars). If the structural renumber is correct, the only way for individual inbound refs to be wrong is the builder skipping them — which §14.1 LOCK + the exhaustive table make a build-QA finding.

**Recommendation (low-severity, NOT a fail):** the per-line sentinel coverage gap is acknowledged. Build-QA falsification will need to manually verify each of the 14 lines was updated (cannot rely on sentinels alone). This is consistent with the spec-amendment drop pattern (DROP_5.1 / 5.2 / 5.3) where exhaustive inbound-ref tables + LOCKs replace per-line sentinels when the cardinality is high. **Not a blocking issue for R2 pass.**

### 5.2 C2-R2 — §12 References renumber explicit in §4.0 + §13.41.f

**SKETCH §4.0 line 76 (verbatim):**

> "**ALSO: §12 'References' → §13 'References' (CRITICAL — planner-QA confirmed SPEC has 12 sections, not 11).** The renumber table above is exhaustive; §12 References MUST shift to §13 References. Add sentinel §13.41.f (see §13 sentinels)."

**Sentinel §13.41.f (line 440):** `grep -E '^## 13\. References' SPEC.md` returns ≥1 (old §12 References now §13 — CRITICAL).

**Sentinel §13.41.neg.b (line 445):** `grep -cE '^## 12\. References' SPEC.md` returns 0 (old §12 References must not remain at §12).

**SKETCH §7 renumber table line 281-290:** includes the `§12 | §13 | References` row in the exhaustive table.

**SKETCH §11 line 359:** "Before 5.7: SPEC.md has 12 numbered top-level sections (§1-§12, with §12 References at the tail — confirmed by plan-QA-falsification review). After 5.7: 13 numbered top-level sections."

**Verdict: C2-R2 FULLY RESOLVED.** §12 → §13 renumber explicit at every level (§4.0 instruction, §7 table, §11 count claim, §13 sentinel positive, §13 sentinel negative). The omission from R1 is decisively fixed in R2.

### 5.3 C3-R2 — §13.43.a/b grammar distinguishability

**Already verified §3.3 above.** §13.43.a fires only post-renumber (0 → ≥1). §13.43.b fires only pre-renumber (≥1 → 0). Combined, the battery enforces the renumber for line 17 (and line 185 via §13.43.b inverse — bonus coverage).

**Verdict: C3-R2 FULLY RESOLVED.**

---

## 6. Broad-sweep coverage verification (planner R2 broad absorption)

**Spawn-prompt concern:** planner reported they caught `L_3 / L_4 config` workflow-version-adjacent tokens in §4.3 + §4.5 beyond brief and replaced with §-anchor refs.

**§4.3 sweep (SKETCH lines 106-127):**
- Line 116: "Per-tenant goroutine slot count is set via the config cascade (§3.1.X); ... config-cascade-owned (exact storage in a future config-cascade SPEC-revision drop)." — was `L_3 / L_4 config (5.5 territory)`. **Replaced clean.**
- Line 120: "Default values + per-algo overrides are defined in the algorithm registry per §4.3; exact defaults are registry-owned (a future algorithm-registry SPEC-revision drop specifies them)." — was `(§4.3 + 5.5/5.6 territory)`. **Replaced clean.**

**§4.5 sweep (SKETCH lines 149-168):**
- Line 155: "Each tenant has its own goroutine quota (default 4 workers per tenant; config-cascade-owned per §3.1.X; §7.4 declares the semantics)." — was `L_3 / L_4 config (5.5 territory)`. **Replaced clean.**
- Line 157: "Tenant config isolation: config cascade layers are per-tenant (§3.1.X; §7.4 references — exact storage in a future config-cascade SPEC-revision drop)." — was `L_3 / L_4 config layers are per-tenant (5.5 territory; §7.4 references)`. **Replaced clean.**
- Line 158: "Algo registry MAY be shared but per-tenant `algo_provenance_allowlist` (§3.1.3 `trust` group) controls visible algos (scoping detail in a future algorithm-registry SPEC-revision drop)." — was `Algo registry MAY be shared (5.6 territory) but ...`. **Replaced clean.**

**Other SPEC-content SKETCH sections (§3.2, §4.1, §4.2, §4.4, §4.6, §4.7, §4.8, §5.1) verified:** no `5\.[1-7]\b` workflow-version tokens that would trip §13.46 if builder copies verbatim.

**SKETCH metadata sections (§2, §6, §9, §10, §11, §12, §13, §14, §15) DO retain workflow-version tokens** (e.g. "5.5 territory" in §9 deferred-items, "5.6 territory" in §10 YAGNI rulings, "DROP_5b retroactive" in §14.2 LOCK). These are SKETCH-author guidance, not SPEC-text-to-copy. Builder copies only §3.2 + §4.1-§4.8 + §5.1 prose into SPEC. **Discipline holds.**

**Verdict: broad-sweep absorption FULLY CLEAN.** All workflow-version tokens that risked builder-verbatim-copy into SPEC have been replaced with `§3.1.X` anchors or "a future config-cascade SPEC-revision drop" / "a future algorithm-registry SPEC-revision drop" phrasing.

---

## 7. New gaps introduced by R2 — coverage attack

Beyond R1 absorption verification, scan for R2-introduced gaps:

### 7.1 §4.8 line 216 — example identifier `anthropic/claude-3-5-haiku-20241022` contains `haiku`

**Trigger:** sentinel §13.56 `grep -ciE '^\+.*(haiku|...)'` against SPEC additions. If builder verbatim-copies SKETCH §4.8 line 216 into SPEC §7.7, the SPEC diff additions WILL contain `haiku` → sentinel trips.

**Mitigation:** the example is in SKETCH metadata (SKETCH explanatory text, not SPEC-text guidance). PLAN.md droplet "what builder does" item 4 §7.7 (line 82) does NOT require the example to be copied — just the keypath family + resolution semantics + fail-loud rule. Builder should describe the value as "the model identifier string" without inlining the example.

**Severity:** LOW (builder discipline; not a planner gap). **Flagging as a builder-caution note** for the build agent — the SKETCH example must NOT be verbatim-copied. No PLAN-level fix needed.

### 7.2 §4.7 line 199 — fantasy-type cross-refs not verified by sentinel

**Trigger:** the fantasy type names `ObjectCall[T]`, `AgentTool`, `NoObjectGeneratedError`, `Agent`, `ObjectMode`, `NewAgentTool[TInput any]`, `ObjectResult[T]` are referenced in SKETCH §4.7 but no sentinel verifies them in the SPEC §7.6 diff.

**Risk:** builder might author §7.6 without naming these types — sentinel §13.53 only checks for `output_mode` literal. Sentinel §13.54 checks fail-loud-startup language.

**Mitigation:** the dispatcher LOCK §14.12 (line 532) only requires fail-loud-startup behavior, not type-naming. The fantasy type cross-refs are explicitly "cross-ref for builder" (SKETCH line 199). The SPEC text could legitimately describe `output_mode` enum behavior abstractly without naming the fantasy types directly (the types are implementation detail).

**Verdict:** acceptable. SPEC declares dispatcher semantics; the fantasy types are implementation library calls discovered at build-Phase-4 time via Context7. PLAN A43-A44 covers the dispatcher behavior at the SPEC level. **No gap.**

### 7.3 SKETCH §13.55 grammar — `models\.<algo_id>` literal-string match

**§13.55 (line 467):** `awk '/^### §7\.7/,/^## [89]\./' SPEC.md | grep -cE 'model_keypath|models\.<algo_id>'` returns ≥1.

The pattern `models\.<algo_id>` is literal "models.<algo_id>" (with `\.` escaping the dot in the regex, but `<` and `>` are not regex metachars). If builder uses `models.<algo_id>` literally in SPEC §7.7 (as a placeholder family name), sentinel matches. If builder uses `model_keypath` field name only, sentinel matches via the OR alternative. **Sentinel is correctly inclusive.**

### 7.4 SKETCH §11 line 359 — section-count update

**Verbatim (line 359):** "Before 5.7: SPEC.md has 12 numbered top-level sections (§1-§12, with §12 References at the tail — confirmed by plan-QA-falsification review). After 5.7: 13 numbered top-level sections. The new §7 is inserted between §6 (Polyglot tree-sitter ingestion) and §8 (Quality bars, formerly §7). §12 References shifts to §13 References."

R1 SKETCH §11 had said "11" before / "12" after. R2 updated to "12 before / 13 after" with §12 References explicit. **VERIFIED RESOLVED.**

### 7.5 `[FUTURE §4.1.1-status]` bracket-marker tracking

PLAN.md droplet "what builder does" item 4 §7.1 (line 76): "including `enrichment_ineligible` logical state + `[FUTURE §4.1.1-status]` bracket-marker for schema-slot dependency".

SKETCH §14.2 LOCK (line 492): "A `[FUTURE §4.1.1-status]` bracket-marker in §7.1 MUST mark this dependency explicitly".

**However, no sentinel in §13 verifies the bracket-marker is in §7.1.** §13.18 verifies `enrichment_ineligible` is in §7.1; A8 maps to §13.18. But no sentinel checks `\[FUTURE §4\.1\.1.status\]` literally appears in SPEC §7.1.

**Severity:** LOW. The bracket-marker is a builder instruction + LOCK directive; PLAN item 4 names it explicitly. Builder would need to consciously skip it to miss it. Build-QA falsification will catch.

**Optional R2 refinement:** add a sentinel `awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE '\[FUTURE §4\.1\.1.status\]'` returns ≥1, and a corresponding A8.5 mapping. **NOT a blocking issue** — flagging for orch consideration. R2 still passes without it.

### 7.6 §14.2 LOCK content — Part XVII source-fidelity

SKETCH §14.2 line 492 invokes "intentional deferred-schema" framing for `enrichment_ineligible`. Part XVII (POLYGLOT_GDD_DESIGN_NOTES.md lines 1209-1340) does NOT describe `enrichment_ineligible` — it describes only `enriched` status. The state name is a 5.7-authorial extension (resolving OWNERSHIP_CONTRACT row 74). This was already flagged in R1 proof §1.2 as acceptable authorial extension; R2 explicitly documents the schema-slot dependency in §14.2 LOCK + new row 75. **No regression.**

### 7.7 SKETCH §11 — "12 numbered top-level sections" — verified independently

Independently verified SPEC.md has 12 top-level sections by reading line 1320-1344 region (saw `## 11. Deferred / out-of-scope` and `## 12. References`). Matches §11 claim.

---

## 8. Summary

**R1 absorption: 13/13 items resolved cleanly with verbatim quote evidence.**

**Dev decisions B1/B2/B3 absorbed at source:**
- B1: POLYGLOT_GDD_DESIGN_NOTES.md line 1256 tier-strip applied; SKETCH §4.4 + §14.11 LOCK + sentinel §13.56 enforce.
- B2: SKETCH §4.7 new §7.6 authored with `output_mode` enum + fantasy types + fail-loud LOCK §14.12 + sentinels §13.53/§13.54.
- B3: SKETCH §4.8 new §7.7 authored with `models.<algo_id>` keypath family + 3-way ownership split + LOCK §14.13 + sentinel §13.55.

**Sentinel count:** 63 (R1 base 48 + 15 new). Planner-claim of 56 understates by 7 — actual is higher (more coverage). Not a substantive issue.

**A-bullet count:** 54 (R1 base 38 + 16 new). Matches planner claim.

**OWNERSHIP_CONTRACT cross-refs:** 3 new rows (75/76/77) verified bidirectional with SKETCH LOCKs §14.2/§14.12/§14.13 and clean ownership-split boundaries.

**C1-R2 / C2-R2 / C3-R2:**
- C1-R2: PARTIALLY RESOLVED (top-level renumber sentinels + 1 line-specific sentinel pair §13.43.a/b cover line 17; per-line sentinels for the other 13 lines are NOT added — relies on SKETCH §7 exhaustive table + §14.1 LOCK + builder discipline). Acceptable trade-off given spec-amendment cardinality.
- C2-R2: FULLY RESOLVED.
- C3-R2: FULLY RESOLVED.

**Broad-sweep:** `L_3 / L_4 config` workflow-version-adjacent tokens replaced with `§3.1.X` anchors in §4.3 + §4.5. SKETCH metadata sections retain workflow IDs (builder doesn't copy them). Clean.

**No new substantive gaps** introduced by R2. Two LOW-severity builder cautions flagged for orch awareness (§7.1 §4.8 line 216 `haiku` example must not be verbatim-copied; §7.5 optional `[FUTURE §4.1.1-status]` sentinel addition — both not blocking).

**Recommendation:** **PASS** R2 plan-QA proof. Route to builder phase pending falsification-twin's verdict.

---

## 9. Hylla Feedback

N/A — this round's evidence collection touched only non-Go artifacts (SPEC.md, SKETCH.md R2, PLAN.md R2, OWNERSHIP_CONTRACT.md, POLYGLOT_GDD_DESIGN_NOTES.md, PLAN_QA_PROOF.md R1, PLAN_QA_FALSIFICATION.md R1). Hylla (Go-only ingest) does not apply.
