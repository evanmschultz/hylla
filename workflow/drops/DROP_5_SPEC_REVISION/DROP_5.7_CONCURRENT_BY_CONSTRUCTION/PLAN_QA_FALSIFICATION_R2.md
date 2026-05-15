# DROP_5.7 — Plan-QA Falsification Round 2

**Verdict:** fail

**Reviewer:** go-qa-falsification-agent (opus, cold-read)
**Date:** 2026-05-14
**Round:** 2
**Inputs:**
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md` (R2)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/PLAN.md` (R2)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/PLAN_QA_FALSIFICATION.md` (R1 — for residual-sweep cross-check)
- `SPEC.md` (worktree root; 1391 lines; 12 top-level sections §1-§12 pre-5.7)
- `POLYGLOT_GDD_DESIGN_NOTES.md` Part XVII (canonical 5.7 source) — ALREADY POST-STRIP per commit 7dfa2e8
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (post-R2 with 5 new rows at lines 73-77)
- git diff `aec0838..7dfa2e8` (R2 absorption commit)

---

## Summary

R2 planner absorbed the R1 findings reasonably but the broad-sweep posture has CHERRY-PICKED loci. Five new CEs found:

- **One HIGH** — R2 planner edited POLYGLOT_GDD_DESIGN_NOTES.md (content file) directly in the absorption commit (a Phase-3 planner-role boundary violation per CLAUDE.md "Orchestrator NEVER writes Go code" extended to "planner never writes content files"). The strip task in PLAN.md step 6 is now a no-op because the planner already did it.
- **One MEDIUM** — §13.55 sentinel under-covers LOCK §14.13 (no detection for fail-loud-if-unset language in §7.7).
- **One MEDIUM** — PLAN A8 / SKETCH §13.18 sentinel-claim mismatch: A8 asserts §13.18 verifies the `[FUTURE §4.1.1-status]` bracket-marker, but §13.18 only checks `enrichment_ineligible` term — no sentinel detects bracket-marker presence.
- **One MEDIUM** — ASCII-hyphen-vs-en-dash table consistency contradiction. Existing SPEC §3.1.3 table uses en-dashes (`–`) for ranges (lines 236, 245); SKETCH §5.1 prescribes ASCII hyphens (`-`); sentinels §13.38/§13.39 require ASCII. Builder forced to choose between sentinel-pass-table-inconsistent or sentinel-fail-table-consistent. No reconciliation in SKETCH.
- **One LOW** — OWNERSHIP_CONTRACT row 73 (§6.2 doc-catalog) added by R2 planner outside spawn-prompt scope ("Three new rows added at lines 75-77" — planner added five, including two from other drops' build-QA). Process-discipline issue per OWNERSHIP_CONTRACT §4 "Update protocol".
- **One LOW** — fantasy-API drift in SKETCH §4.7: `ObjectCall[T]` and `ObjectMode` cited but Context7 confirms `fantasy.ObjectCall` is non-generic (generic on `object.Generate[T]` / `*fantasy.ObjectResult[T]`); no `ObjectMode` exported symbol. Builder-deferred per §4.7 line 207.
- **One LOW** — PLAN A-bullet acceptance criteria references "sentinel battery §13.1-§13.56" but actual sentinels include sub-letter labels (.c, .d, .e, .f, .neg.a, .neg.b, .43.a, .43.b) — count understates total (~63 actual sentinels). Cosmetic.
- **One LOW** — ambiguous ownership phrase in OWNERSHIP_CONTRACT rows 76/77: "future algorithm-registry SPEC-revision drop" is not pinned to 5.6 (SKETCH §9.10 clarifies "5.6 territory" but OWNERSHIP_CONTRACT rows omit it).

**Tier-strip residual sweep: clean** across SPEC.md / SKETCH.md / PLAN.md / POLYGLOT_GDD_DESIGN_NOTES.md / OWNERSHIP_CONTRACT.md (all "haiku/sonnet/opus/cheap-model/expensive-model/tier-class/model-class" hits are rule-statement contexts, NOT violations).

**Workflow-token residual sweep: clean** in SKETCH SPEC-content sections §4.3-§4.5 (R1 A_open.2 absorbed).

**§12→§13 renumber sweep: clean** in SKETCH §4.0 + §7 cross-ref table + §11 + sentinel battery §13.41.f + §13.41.neg.b (R1 A_open.1 absorbed).

Recommend planner R3 absorption for HIGH (revert R2's POLYGLOT_GDD_DESIGN_NOTES.md edit and re-stage as builder task OR remove the no-op step from PLAN.md), MEDIUM CEs (add §13.55-bracket-marker + §13.55-fail-loud-on-unset sentinels; resolve hyphen-vs-en-dash conflict). LOW items can route to PLAN.md `Notes` clarifications + OWNERSHIP_CONTRACT row tidying without R3.

---

## R1-residual sweep verdicts (A1-A12 + A_open.1 + A_open.2)

| R1 vector | R1 verdict | R2 fix applied? | R2 residual? |
|---|---|---|---|
| **A1** Renumber-completeness | CONFIRMED HIGH | YES — §13.41.a-§13.41.f + §13.41.neg.a/b + §13.43.a/b positive+inverse pair | **CLEAN.** Sentinels expanded from 4 to 11; cover all 6 top-level renumbers + 2 negative + positive+inverse cross-ref pair. |
| **A2** SKETCH §13.5 cross-ref bug | CONFIRMED LOW | YES — SKETCH §4.0 line 74 now reads "Sentinels §13.41-§13.44 + §14.1 verification sentence both enforce this" | **CLEAN.** §13.5 misreference replaced with §13.41-§13.44 range. |
| **A3** A-bullet vs sentinel count gap | CONFIRMED LOW | PARTIAL — A2 still covers §13.2-§13.7 group; §13.10 now has A2.5 (line 93) | **MOSTLY CLEAN.** A2.5 added for §13.10. New labeling drift (see L_3 below). |
| **A4** §1.1.17 ID rename impact | REFUTED | N/A | N/A. |
| **A5** `[FUTURE §7]` partition | REFUTED | N/A | N/A. |
| **A6** Single-droplet defensibility | REFUTED | N/A | N/A. |
| **A7** §7.3 model-class naming | SUSPECTED LOW | YES — B1 dev decision absorbed: tier names stripped, replaced with `models.<algo_id>` cascade keypath family | **CLEAN.** SKETCH §4.4 / §7.3 use cascade-keypath model binding; no haiku/sonnet/opus in SPEC additions. POLYGLOT_GDD_DESIGN_NOTES Part XVII line 1256 already post-strip (see HIGH CE below). |
| **A8** §7.4 multi-form version pinning | REFUTED | N/A | N/A. |
| **A9** `enrichment_ineligible` schema-slot | CONFIRMED HIGH | YES — `[FUTURE §4.1.1-status]` bracket-marker prescribed in §7.1 (SKETCH §4.2 line 93 + §14.2 line 492); OWNERSHIP_CONTRACT.md row 75 routes to DROP_5b | **MOSTLY CLEAN.** Bracket-marker prescribed but NO sentinel detects its presence (see N7 CE below). |
| **A10** Ceiling formula silent vs loud | CONFIRMED MEDIUM | YES — process ceiling = `min(NumCPU * 4, 64)` named explicitly; WARNING-log required at startup; §13.49 + §13.50 sentinels added | **CLEAN.** |
| **A11** Inherited-input verification | REFUTED | N/A | N/A. |
| **A12** Stale-concept axis sweep | REFUTED | N/A | N/A. |
| **A_open.1** §12 References renumber | CONFIRMED HIGH | YES — §13.41.f sentinel for `## 13. References`; §13.41.neg.b for old `## 12. References` returns 0; SKETCH §11 says "12→13"; §4.0 lists §12 → §13 renumber | **CLEAN.** |
| **A_open.2** Workflow-version tokens in SKETCH content | CONFIRMED MEDIUM | YES — `5.5 territory` / `5.6 territory` / `L_3 / L_4` tokens scrubbed from §4.3-§4.5; replaced with "config-cascade-owned" / "future config-cascade SPEC-revision drop" / "future algorithm-registry SPEC-revision drop" | **CLEAN** in SKETCH SPEC-content sections; verified line-by-line for §4.3-§4.5 (lines 106-170). |

---

## Per-N-vector verdicts (new content attacks)

### N1 — Fail-loud gaps in new SKETCH §4.7 (B2 dispatcher) — REFUTED

Reviewed §4.7 lines 189-207 + §14.12 line 530-532.

- **`auto` mode fail-loud at startup:** §4.7 line 197 verbatim: *"If provider supports neither, fails loudly at startup with a structured error naming the algorithm and the missing capability. No silent fallback."* — explicit.
- **`object` mode fail-loud:** §4.7 line 201 (DISPATCHER LOCK): *"a provider–algo mismatch (`output_mode=object` + provider lacking `ObjectMode`) MUST fail loudly at startup. Never at enrichment dispatch time (too late). Mismatch discovery at request-time is a correctness bug."* — explicit for `object`.
- **`tool` mode fail-loud:** LOCK §14.12 line 532: *"`object` / `tool` modes verify provider support at startup."* — covers both.
- Sentinel §13.54 (`awk '/^### §7\.6/,/^### §7\.7|^## [89]\./' SPEC.md | grep -cE 'fail.{0,10}loud|startup.*fail|fail.*startup'`) catches the presence of fail-loud language.

**Verdict:** No counterexample. Fail-loud language adequate at SKETCH-level; mode-specific gaps small enough that builder's §7.6 prose will resolve naturally.

### N2 — §7.7 fail-loud-on-unset language in SKETCH — REFUTED (with N5 caveat)

Reviewed §4.8 line 218 verbatim:

> **Fail-loud if unset at every cascade layer:** if `models.<algo_id>` is unresolved (absent at all cascade layers for an algo that requires a model), startup MUST fail with a structured error naming the algorithm and the missing keypath. No silent fallback to any default model. This is a hard invariant per `feedback_fail_loud_always`.

Language present, explicit, cites the project memory. LOCK §14.13 line 536 restates: *"If `models.<algo_id>` is absent at ALL cascade layers for an algorithm that requires a model, startup MUST fail with a structured error."*

**Verdict:** SKETCH-level language adequate. But sentinel coverage is gap-prone (see N5 below).

### N3 — Fantasy API cross-ref accuracy — CONFIRMED, LOW (builder-deferred)

**Evidence — SKETCH.md:196 (verbatim):**

> `**`object` — dispatcher uses `ObjectCall[T]` (requires provider `ObjectMode` support); returns an `ObjectResult[T]`.`

**Evidence — SKETCH.md:199 (verbatim):**

> `**Fantasy type references (cross-ref for builder):** `charm.land/fantasy.ObjectMode`, `ObjectResult[T]`, `NoObjectGeneratedError`, `Agent`, `NewAgentTool[TInput any]`.`

**Context7 verification (charm.land/fantasy):**
- `fantasy.ObjectCall` is **non-generic** — a plain struct (`fantasy.ObjectCall{Prompt: ...}`). The generic lives on `object.Generate[T]` and the return type `*fantasy.ObjectResult[T]`. SKETCH says `ObjectCall[T]` — that's wrong: it should be `object.Generate[T]` (the call site) returning `*fantasy.ObjectResult[T]`.
- `ObjectMode` is NOT confirmed as an exported fantasy type in Context7's API docs. The actual API surface uses `object.Generate[T]` + provider capability detection; no public `ObjectMode` type was returned by the Context7 query.
- `NoObjectGeneratedError`, `Agent`, `NewAgent`, `ObjectResult[T]` — confirmed.
- `NewAgentTool[TInput any]` — not directly confirmed in queried docs (Context7 returned 5 snippets; this signature wasn't in them but may be elsewhere).

**Severity:** LOW — the SKETCH explicitly defers builder-side verification via line 207: *"builder verifies current fantasy API surface at Phase 4 time via Context7."* The deferred-verification clause mitigates. However, SPEC text in §7.6 should NOT name specific Go types (`ObjectCall[T]`, `ObjectMode`) — those are implementation details. SPEC describes contract behavior; the fantasy types live in builder territory.

**Suggested resolution:** R3 cosmetic — replace `ObjectCall[T]` with `object.Generate[T]` in SKETCH §4.7 line 196 to align with actual fantasy API, OR drop type names from SPEC-bound §4.7 text entirely (SPEC describes dispatcher behavior, not implementation classes). Keep the fantasy-type cross-ref list as a builder hint only.

### N4 — Negative sentinel pre/post-renumber detection — REFUTED

Reviewed §13.41.neg.a (`grep -cE '^## 7\. Quality bars' SPEC.md` returns 0) + §13.41.neg.b (`grep -cE '^## 12\. References' SPEC.md` returns 0).

These are post-build sentinels — run AFTER the builder commits the renumber. Before renumber: current SPEC.md has `## 7. Quality bars` (line 1084) and `## 12. References` (line 1344). Sentinels would FAIL pre-build (which is correct — they fire at build-QA time, not at plan-QA time). After renumber: §7→§8, §12→§13; both old positions cleared; sentinels return 0; pass.

The negative sentinels distinguish correctly. No counterexample.

### N5 — LOCK sentinel coverage — CONFIRMED, MEDIUM

**Evidence — SKETCH.md §14.13 line 536 verbatim:**

> If `models.<algo_id>` is absent at ALL cascade layers for an algorithm that requires a model, startup MUST fail with a structured error. No silent fallback to any default model identifier. The fail-loud rule applies at startup, not at first invocation.

**Evidence — SKETCH.md §13.55 line 467 verbatim:**

> **§13.55** `awk '/^### §7\.7/,/^## [89]\./' SPEC.md | grep -cE 'model_keypath|models\.<algo_id>'` returns ≥1 (§7.7 — model keypath family present).

**Problem:** §13.55 verifies the keypath family is REFERENCED in §7.7. It does NOT verify the fail-loud-on-unset rule. Builder could write §7.7 saying "the `models.<algo_id>` family resolves through cascade L_0-L_6" (matches §13.55) and OMIT the fail-loud-if-unset clause entirely — sentinel still returns ≥1 → PASS.

**Per `feedback_fail_loud_always` memory** (cited explicitly in SKETCH §4.8 line 218): "silent precedence / silent shadowing / silent default-coercion is always wrong; surface, error, validate-loudly." A LOCK that enforces fail-loud-on-unset is load-bearing; sentinel coverage for that LOCK is mandatory.

**Severity:** MEDIUM — same class of issue as R1's A10 (LOCK declaring fail-loud rule with no sentinel coverage of the rule). The fix pattern that landed for §14.3 (§13.49 + §13.50 = ceiling-text + WARNING-log) should mirror for §14.13.

**Suggested resolution:** R3 planner — add sentinel `§13.55.b` checking fail-loud-on-unset clause: `awk '/^### §7\.7/,/^## [89]\./' SPEC.md | grep -cE 'fail.{0,10}loud|unset.*fail|fail.*unset|hard invariant'` returns ≥1.

### N6 — §11 section-count math — REFUTED

Reviewed SPEC.md current headers (read directly):

```
## 1. Mission + invariants
## 2. Functional inventory — current tree
## 3. Rebuild target — concepts as contracts...
## 4. Cross-artifact graph + concept/category-edge model
## 5. Capability axes + dynamic stdio MCP
## 6. Polyglot tree-sitter ingestion
## 7. Quality bars                              [line 1084]
## 8. Consumer contracts                        [line 1123]
## 9. Cloud + auth boundary                     [line 1201]
## 10. Migration path                           [line 1240]
## 11. Deferred / out-of-scope                  [line 1324]
## 12. References                               [line 1344]
```

12 sections current. After insert + renumber: 13 sections. SKETCH §11 line 359: *"Before 5.7: SPEC.md has 12 numbered top-level sections... After 5.7: 13 numbered top-level sections."* — math correct.

### N7 — `[FUTURE §4.1.1-status]` bracket-marker sentinel — CONFIRMED, MEDIUM

**Evidence — PLAN.md:99 verbatim (A8):**

> A8. `enrichment_ineligible` state defined in §7.1 with `[FUTURE §4.1.1-status]` bracket-marker. (SKETCH §13.18)

**Evidence — SKETCH.md §13.18 line 401 verbatim:**

> **§13.18** `awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE 'enrichment_ineligible'` returns ≥1 (stub-node state defined in §7.1).

**Evidence — SKETCH.md §14.2 line 492 verbatim:**

> A `[FUTURE §4.1.1-status]` bracket-marker in §7.1 MUST mark this dependency explicitly — DROP_5b resolves it.

**Problem:** PLAN A8 asserts §13.18 covers BOTH `enrichment_ineligible` term AND the bracket-marker. §13.18 only checks `enrichment_ineligible`. The bracket-marker `[FUTURE §4.1.1-status]` has NO sentinel detection.

A builder could:
- Write `§7.1` with `enrichment_ineligible` term → §13.18 passes (≥1 match).
- Omit `[FUTURE §4.1.1-status]` bracket-marker → no sentinel catches this.

The LOCK §14.2 has a "MUST mark this dependency explicitly" requirement with no enforcement.

**Severity:** MEDIUM — A LOCK that says "MUST" requires sentinel detection. R2 R1-A9 absorption added the marker requirement but didn't add the matching sentinel. This is the same broad-sweep-cherry-pick pattern: the LOCK was added without the sentinel pair.

**Suggested resolution:** R3 planner — add sentinel `§13.18.b`: `awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE '\[FUTURE §4\.1\.1.status\]'` returns ≥1 (case-sensitive; bracket-marker present in §7.1 body). Update PLAN A8 to read "verified by §13.18 + §13.18.b".

---

## Tier-strip residual sweep — verdict CLEAN

Swept SPEC.md, SKETCH.md, PLAN.md, POLYGLOT_GDD_DESIGN_NOTES.md, OWNERSHIP_CONTRACT.md for surviving haiku/sonnet/opus/cheap-model/expensive-model/tier-class/model-class:

- **SPEC.md**: no hits in §1-§12 (pre-5.7 baseline).
- **SKETCH.md**: hits at line 528 (`§14.11` LOCK) state the prohibition: *"SPEC.md and POLYGLOT_GDD_DESIGN_NOTES.md Part XVII MUST NOT contain Anthropic-model-class names (`haiku`, `sonnet`, `opus`) or cost-tier framing..."* — RULE-STATEMENT context, NOT violation. Hits at line 471 (§13.56 sentinel regex) similarly RULE-STATEMENT context.
- **PLAN.md**: hits at line 87 reference the post-strip target text (`replace "DM-LLM is a cheap-model role (e.g. haiku-class); enrichment is the expensive-model role (sonnet/opus-class)."` is the strip-FROM-text being quoted, not living SPEC).
- **POLYGLOT_GDD_DESIGN_NOTES.md**: line 1256 ALREADY post-strip (see HIGH CE below). No surviving tier prose.
- **OWNERSHIP_CONTRACT.md**: no hits.

R5-style broad-sweep verified: tier-strip is comprehensive, no cherry-picked locus left behind. (One process-CE in how the strip was done — see HIGH below.)

---

## Workflow-version-token residual sweep — verdict CLEAN

Re-read SKETCH §4.3 (lines 106-127), §4.4 (lines 129-147), §4.5 (lines 149-168) line-by-line:

- Line 116: "config cascade (§3.1.X)" + "config-cascade-owned (exact storage in a future config-cascade SPEC-revision drop)" — no `5.5 territory` / `L_3 / L_4`.
- Line 120: "algorithm registry per §4.3; exact defaults are registry-owned (a future algorithm-registry SPEC-revision drop specifies them)" — no `5.5/5.6 territory`.
- Line 141: "DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.X resolves the model identifier" — clean.
- Line 155: "config-cascade-owned per §3.1.X; §7.4 declares the semantics" — clean.
- Line 157: "config cascade layers are per-tenant (§3.1.X; §7.4 references — exact storage in a future config-cascade SPEC-revision drop)" — clean.
- Line 158: "Algo registry MAY be shared but per-tenant `algo_provenance_allowlist` (§3.1.3 `trust` group) controls visible algos (scoping detail in a future algorithm-registry SPEC-revision drop)" — clean.

R1 A_open.2 absorbed correctly. Sentinel §13.46 (`grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'` returns 0) will pass on the diff.

---

## §12→§13 renumber residual sweep — verdict CLEAN

- SKETCH §4.0 line 76 explicitly: *"§12 'References' → §13 'References' (CRITICAL — planner-QA confirmed SPEC has 12 sections, not 11)."*
- SKETCH §7 cross-ref table (line 285): row `| §12 | §13 | References |` present.
- SKETCH §11 line 359: *"Before 5.7: SPEC.md has 12 numbered top-level sections... After 5.7: 13 numbered top-level sections."*
- Sentinel §13.41.f (line 440): `grep -E '^## 13\. References' SPEC.md` returns ≥1.
- Negative sentinel §13.41.neg.b (line 445): `grep -cE '^## 12\. References' SPEC.md` returns 0.
- Inbound cross-refs §7 table includes references to §12→§13 (line 315: `| 1344 | \`## 12. References\` header | \`## 13. References\``).

R1 A_open.1 absorbed correctly across all five locations (§4.0, §7 table, §11, §13.41.f, §13.41.neg.b).

---

## OWNERSHIP_CONTRACT row-quality findings

Five new rows added in R2 commit `7dfa2e8` to OWNERSHIP_CONTRACT.md §1 ownership table at lines 73-77 (verified via `git diff aec0838..7dfa2e8`):

| Line | Row concept | Status |
|---|---|---|
| 73 | §6.2 tier-1 doc-catalog ↔ §4.2.1 `doc.*` namespace reconciliation | **OUT OF SCOPE for 5.7 planner** — references "Per build-QA R2 CE 2.2-R2 (2026-05-14)" from a different drop's build-QA. Spawn prompt approved "Three new rows added at lines 75-77" only. |
| 74 | §6.3 dep-set ORDER + stub-node enrichment-state | **TANGENTIALLY in 5.7 scope** — owner row says "5.7 (execution model owns dep-set semantics)". Was referenced by R1 falsification ("row 74 stub-deadlock"). |
| 75 | `enrichment_status` DGraph predicate | **IN SCOPE** — B1/A9 absorption row. Routes to DROP_5b. |
| 76 | `output_mode` field in algo-entry records | **IN SCOPE** — B2 absorption row. |
| 77 | `models.<algo_id>` cascade keypath family | **IN SCOPE** — B3 absorption row. |

**Cross-ref bidirectionality (spawn-prompt item 6a):**
- Row 75: owner DROP_5b; cross-ref to 5.7 §7.1. Reverse direction implicit (5.7 §7.1 references state per row content).
- Row 76: owners 5.7 + future algo-registry drop. Cross-refs bidirectional ("5.7 §7.6 cross-refs future drop; future drop cross-refs 5.7 §7.6").
- Row 77: owners 5.5 + future algo-registry drop + 5.7. Cross-refs bidirectional ("5.7 §7.7 + §7.3 (DM-LLM uses `models.dm_llm`); 5.5 + algo-registry drop cross-ref 5.7 §7.7").

**Ownership-column scope match (spawn-prompt item 6b):**
- Row 76 split between 5.7 (dispatcher) + future algo-registry drop (field shape) — correct split.
- Row 77 three-way split (5.5 cascade + future algo-registry + 5.7 resolution) — correct.

**Ambiguous ownership phrases (spawn-prompt item 6c) — LOW:**

> "future algorithm-registry SPEC-revision drop"

appears in rows 76 + 77. SKETCH §9.10 line 344 clarifies *"(5.6 territory)"* — but OWNERSHIP_CONTRACT rows omit the clarifier. Existing OWNERSHIP_CONTRACT line 47 pins algorithm-registry deep detail to 5.6. A reader following only OWNERSHIP_CONTRACT can't tell if "future algorithm-registry SPEC-revision drop" === 5.6 or a separate downstream drop.

**Severity:** LOW — readable in context; could route to R3 row clarification ("5.6 OR a downstream algorithm-registry SPEC-revision drop") OR leave per planner intent.

---

## CE list (consolidated)

### CE-1 (HIGH) — Planner edited content-file POLYGLOT_GDD_DESIGN_NOTES.md in R2 absorption commit

**Evidence — git diff `aec0838..7dfa2e8`:**

```
POLYGLOT_GDD_DESIGN_NOTES.md
  @@ -1253,7 +1253,7 @@ Non-code corpora (markdown docs, research papers, doc-format extensions per 5.1'
  -- **Cost model**: DM-LLM dispatch counts against the per-tenant LLM-call quota. DM-LLM is a cheap-model role (e.g. haiku-class); enrichment is the expensive-model role (sonnet/opus-class).
  +- **Cost model**: DM-LLM dispatch counts against the per-tenant LLM-call quota. DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.X resolves the model identifier. No provider-coupled tier names in SPEC — model binding lives in the cascade.
```

**Evidence — PLAN.md:87 (verbatim, current):**

> 6. **Strip tier-coupled prose from POLYGLOT_GDD_DESIGN_NOTES.md line ~1256** — replace "DM-LLM is a cheap-model role (e.g. haiku-class); enrichment is the expensive-model role (sonnet/opus-class)." with "DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.X resolves the model identifier. No provider-coupled tier names." (B1 dev decision; sentinel §13.56 verifies).

**Problem:**

1. **Phase-3 planner role-boundary violation.** Per CLAUDE.md "Orchestrator NEVER writes Go code" extended by analogy to "planner never writes content files" — and per WORKFLOW.md Phase 3 ownership (planner revises PLAN.md / SKETCH.md / OWNERSHIP_CONTRACT.md only). The R2 planner directly edited POLYGLOT_GDD_DESIGN_NOTES.md (a content/design-notes file) in the absorption commit. That file is BUILDER territory per PLAN.md step 6.
2. **No-op builder task.** PLAN.md step 6 (line 87) still tells the builder to perform the strip with verbatim "old text" → "new text" instructions. But the old text no longer exists in the file. The builder will fail to find the search string when attempting the replace.
3. **Sentinel mismatch.** §13.56 sentinel (line 471): `git diff HEAD SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md | grep -ciE '^\+.*(haiku|sonnet|opus|...)'` returns 0. After R2 commit, POLYGLOT_GDD_DESIGN_NOTES.md has no pending diff for the strip — sentinel passes trivially because the strip is committed, not pending. This obscures whether builder did the strip OR planner did.

**Severity:** HIGH — process-discipline violation (mirrors R1 A1/A_open.1 cherry-pick pattern at a different layer). The planner cherry-picked one absorption task (the strip) and performed it directly rather than leaving it as a builder task; meanwhile PLAN.md still claims the strip as a builder task.

**Suggested resolution (two options):**

- **Option A (preferred):** R3 planner reverts the POLYGLOT_GDD_DESIGN_NOTES.md edit; leaves the strip as a builder task per PLAN.md step 6. Sentinel §13.56 fires on builder's diff as designed.
- **Option B:** R3 planner updates PLAN.md step 6 to drop the strip task (already done by planner); updates §13.56 sentinel to verify post-state (`grep -cE 'haiku|sonnet|opus|cheap.{0,10}model|expensive.{0,10}model' POLYGLOT_GDD_DESIGN_NOTES.md` returns 0 — not a diff sentinel). Acknowledge planner-edit in CLOSEOUT.md.

Either path closes the discrepancy; current state is inconsistent.

### CE-2 (MEDIUM) — §13.55 sentinel under-covers LOCK §14.13 fail-loud-on-unset

Detailed in N5 above. Suggested resolution: add `§13.55.b` sentinel for fail-loud-on-unset clause in §7.7.

### CE-3 (MEDIUM) — A8 / §13.18 sentinel-claim mismatch (bracket-marker undetected)

Detailed in N7 above. Suggested resolution: add `§13.18.b` sentinel for `[FUTURE §4.1.1-status]` bracket-marker presence in §7.1.

### CE-4 (MEDIUM) — ASCII hyphen vs en-dash table inconsistency

**Evidence — SPEC.md:236 (verbatim, existing tuple table):**

> `| `capability_tier` | `capability_tier.summary_policy.token_floor` | int (0–200) | 50 | Keypath surfacing §1.2.4.1 rule...`

**Evidence — SPEC.md:245 (verbatim):**

> `| `trust` | `trust.confidence_threshold` | float 0.0–1.0 | 0.0 | 0.0 = accept all confidence levels...`

Both use **EN-DASH** (`–`, U+2013) in range columns.

**Evidence — SKETCH.md:237-238 (verbatim, R2 prescribed rows):**

> `| `capability_tier` | `capability_tier.concurrency_max` | int (1-256) | `min(NumCPU * 2, 16)` | ...`
> `| `capability_tier` | `capability_tier.dispatch_priority` | int (1-100) | 50 | ...`

Both use **ASCII HYPHEN** (`-`, U+002D).

**Evidence — PLAN.md:85 (verbatim):**

> 5. **Append 3 rows** to §3.1.3 sub-axis registry table per SKETCH §5.1 (ASCII hyphens in range columns, NOT en-dashes).

**Evidence — SKETCH §13.38 + §13.39 sentinels:**

> `**§13.38** `grep -cE '1-256' SPEC.md` returns ≥1 (`concurrency_max` range declared with ASCII hyphen).`
> `**§13.39** `grep -cE '1-100' SPEC.md` returns ≥1 (`dispatch_priority` range declared with ASCII hyphen).`

**Problem:** Builder forced to choose:
- (a) ASCII hyphens (matches SKETCH/PLAN, sentinels pass) → table becomes punctuation-inconsistent (existing rows en-dash, new rows ASCII).
- (b) En-dashes (matches existing table) → sentinels §13.38/§13.39 FAIL (regex `1-256` won't match `1–256`).

No SKETCH/PLAN acknowledgment of this conflict. Either path is wrong.

**Severity:** MEDIUM — table-stylistic consistency vs sentinel-pass conflict. Builder will likely follow SKETCH/PLAN explicit guidance (ASCII), producing a sentinel-pass-table-inconsistent SPEC. Some future SPEC reader will notice the punctuation drift.

**Suggested resolution (R3 planner):**

Three options:
- **A.** Adopt en-dashes for new rows; update §13.38 to `grep -cE '1[–-]256'` (regex matches BOTH); update PLAN.md to "en-dashes in range columns to match existing table style".
- **B.** Adopt ASCII hyphens and add a separate orch-direct cleanup task to migrate existing en-dashes to ASCII (consistency sweep).
- **C.** Acknowledge in SKETCH §5.2 + PLAN.md notes that the mixed-style is intentional (e.g. "new rows use ASCII per planner decision; existing rows preserved as-is").

Recommend Option A — least disruptive, preserves SPEC text style, sentinels still verify range presence.

### CE-5 (LOW) — OWNERSHIP_CONTRACT row 73 added outside spawn-prompt scope

Detailed in "OWNERSHIP_CONTRACT row-quality findings" above. Suggested resolution: R3 planner clarifies in PLAN.md `Notes` section that R2 absorption added 5 rows (not 3 as currently claimed at line 158); credit the §6.2 + §6.3 rows to upstream-drop build-QA findings.

### CE-6 (LOW) — Fantasy API drift `ObjectCall[T]` / `ObjectMode`

Detailed in N3 above. Suggested resolution: R3 cosmetic edit to SKETCH §4.7 line 196 OR drop type names from SPEC-bound §4.7 prose.

### CE-7 (LOW) — Sentinel-count label drift "§13.1-§13.56"

**Evidence — PLAN.md:58 (verbatim):**

> Multi-droplet split would fragment a naturally cohesive set of edits without improving QA locality.

(Not quite the right line — actual claim is the §13.X count throughout.) The acceptance criteria list claims sentinel battery extends to §13.56 (PLAN.md line 144 final A46: `(SKETCH §13.56)`). But actual sentinels include sub-letter labels (.c, .d, .e, .f, .neg.a, .neg.b, .43.a, .43.b) bringing actual count to ~63.

**Severity:** LOW — cosmetic accounting; doesn't affect builder correctness.

**Suggested resolution:** R3 cosmetic — clarify in PLAN.md that "§13.1-§13.56" is a label range, not a sentinel count, with ~63 actual sentinels via sub-letter labels.

### CE-8 (LOW) — Ambiguous ownership phrase "future algorithm-registry SPEC-revision drop"

Detailed in "OWNERSHIP_CONTRACT row-quality findings" above. Suggested resolution: R3 planner appends "(5.6 territory per existing OWNERSHIP_CONTRACT row 47)" to rows 76 + 77 ownership column.

---

## Inputs verified (anti-fabrication audit)

Each CE backed by a Read tool call this session:

- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/PLAN.md` full read
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md` full read (554 lines)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/PLAN_QA_FALSIFICATION.md` (R1) full read
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` full read (186 lines)
- `POLYGLOT_GDD_DESIGN_NOTES.md` offset=1200, limit=200 (Part XVII full + Part XVIII.1-XVIII.6 head)
- `POLYGLOT_GDD_DESIGN_NOTES.md` offset=1249, limit=15 (line 1256 post-strip verification)
- `SPEC.md` offset=1, limit=60 (top + §1.1.17 stub line 31)
- `SPEC.md` offset=1080, limit=130 (§7-§9 verification)
- `SPEC.md` offset=810, limit=40 (§6.3 boundary sentence + [FUTURE §7])
- `SPEC.md` offset=1300, limit=91 (§10-§12 verification)
- `SPEC.md` offset=212, limit=60 (§3.1.3 existing table — en-dash discovery)
- `git -C ... log --oneline -10 POLYGLOT_GDD_DESIGN_NOTES.md` (R2 commit identification)
- `git -C ... show --stat 7dfa2e8` (R2 absorption commit confirmation)
- `git -C ... show 7dfa2e8 -- POLYGLOT_GDD_DESIGN_NOTES.md` (verbatim diff of strip)
- `git -C ... diff aec0838..7dfa2e8 -- workflow/.../OWNERSHIP_CONTRACT.md` (5 new rows confirmation)
- Context7 `/charmbracelet/fantasy` query for `ObjectCall`/`ObjectMode`/`ObjectResult`/`NoObjectGeneratedError`/`NewAgentTool`/`Agent` (N3 verification)

Verbatim quotes ≤2 lines each, source-line cited per CE.

---

## Hylla Feedback

N/A — this round's evidence collection touched only non-Go artifacts (SPEC.md, SKETCH.md, PLAN.md, POLYGLOT_GDD_DESIGN_NOTES.md, OWNERSHIP_CONTRACT.md, PLAN_QA_FALSIFICATION.md, git log/diff). Hylla (Go-only ingest) does not apply.
