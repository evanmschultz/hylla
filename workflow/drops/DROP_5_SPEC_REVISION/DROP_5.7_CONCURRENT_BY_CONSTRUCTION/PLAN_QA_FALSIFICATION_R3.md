# DROP_5.7 Plan-QA Falsification — Round 3

**Drop:** DROP_5.7 — Concurrent-by-construction invariant + execution model + tuple sub-axes
**Round:** 3 (orch-direct absorption review)
**Reviewer:** go-qa-falsification-agent (opus, cold-read with R5-broad-sweep posture)
**Authored:** 2026-05-14
**Posture:** R5-broad-sweep — R3 absorbed 6 CEs via 13 surgical orch-direct edits. Recurring failure mode in DROP_5 has been narrow-scope-fix-pass leaving cherry-picked residue. Attack accordingly.

---

## Verdict: **FAIL** (2 confirmed CEs; 2 suspected; 11 mitigated; 4 R2-residual REFUTED)

R3 absorption is **narrow-cherry-pick**, exactly the dev-flagged failure mode. R3 fixed the surfaces R2 named (table headers in SKETCH §5.1, sentinels §13.38/§13.39, PLAN A28/A29, OWNERSHIP_CONTRACT rows 76/77) but left **parallel residual instances** of two of those concepts elsewhere in the same files. R5-broad-sweep is mandatory; R3 did not run it.

---

## Per-vector summary

| Vector | Status | Note |
|---|---|---|
| **A1** Hyphen/en-dash R3 sweep completeness | **CONFIRMED CE** | PLAN.md lines 39-40 still carry ASCII `1-256` / `1-100` |
| **A2** §13.55.b sentinel grammar | mitigated | Grammar sound; PLAN step 4 + §14.13 LOCK feed builder text the regex catches |
| **A3** §13.18.b sentinel grammar | mitigated | Grammar sound; over-permissive (`.` matches `.` or `-`), not buggy |
| **A4** Anthropic tier-token strip residue | mitigated | Clean across SKETCH/PLAN/OWNERSHIP_CONTRACT/design-notes (rule-statement contexts only) |
| **A5** ObjectCall / fantasy library-naming softening completeness | **SUSPECTED CE** | SKETCH §4.7 lines 195-197 still inline `charm.land/fantasy.ObjectCall`/`ObjectMode`/`ObjectResult[T]`/`Agent`/`NewAgentTool[TInput any]` in normative bullets that builder will copy verbatim into SPEC §7.6 |
| **A6** OWNERSHIP_CONTRACT 5.6 pinning consistency / R5 broad-sweep | **CONFIRMED CE** | 5 surviving "future algorithm-registry SPEC-revision drop" instances in SKETCH (lines 120, 158, 343, 344, 553) + 2 parallel "future config-cascade SPEC-revision drop" instances (SKETCH lines 116, 157) not absorbed when OWNERSHIP_CONTRACT rows 76/77 were pinned to 5.6 |
| **A7** PLAN step 6 no-op annotation | mitigated | Annotation clear; design-notes line 1256 strip confirmed in-place |
| **A8** Sentinel count label drift | mitigated | Range §13.41-§13.56 is correct; "~63" sub-letter count is approximate but not load-bearing |
| **N1** New sentinel grammar bugs | mitigated | §13.18.b / §13.55.b / §13.38 / §13.39 / §13.43.b all parse correctly, no over/under-match |
| **N2** PLAN A8 splitting risk | mitigated | A8 + A8.b cleanly map to §13.18 + §13.18.b respectively |
| **N3** SKETCH §4.7 fail-loud DISPATCHER LOCK | mitigated | Line 201 LOCK text unchanged + strong ("MUST fail loudly at startup. Never at enrichment dispatch time (too late). Mismatch discovery at request-time is a correctness bug.") |
| **N4** §13.55.b vs §14.13 LOCK alignment | mitigated | §14.13 text uses "fail with a structured error"; §13.55.b regex `fail.{0,10}loud\|unset.*fail\|hard invariant` matches "hard invariant per `feedback_fail_loud_always`" — present at SKETCH line 218 — builder will preserve when authoring §7.7 |
| **A_R2-residual** A4/A5/A6/A8/A11/A12 REFUTED status | preserved | All R2 REFUTED attacks still hold; R3 absorption did not break them |

---

## Confirmed counterexamples (CE)

### CE-R3.1 (MEDIUM) — A1 broad-sweep: PLAN.md lines 39-40 carry ASCII hyphens after R3 en-dash sweep

**Anti-fabrication discipline:** verified by `Read PLAN.md offset 36 limit 10` + `rtk grep -n "1-256\|1-100" PLAN.md`.

**Verbatim violation (PLAN.md lines 39-40):**

> ```
>   - `capability_tier.concurrency_max` (int 1-256; default `min(NumCPU * 2, 16)`)
>   - `capability_tier.dispatch_priority` (int 1-100; default 50)
> ```

**Authority canonical:** SPEC §3.1.3 existing rows use en-dashes (verified at SPEC.md lines 236 `int (0–200)` and 245 `float 0.0–1.0`). SKETCH §5.1 R3-updated table at line 237-238 now uses en-dashes (`1–256`, `1–100`). PLAN.md A28/A29 R3-updated to declare en-dash compliance. But PLAN.md Scope-section bullets at lines 39-40 — the enumeration of the 3 new sub-axes — were **NOT swept**. They still carry ASCII hyphens, inconsistent with the R3-updated SKETCH table and SPEC §3.1.3 style.

**Why this matters under R5-broad-sweep:** R3 absorbed 6 CEs by editing SKETCH §5.1 table headers + §13.38/§13.39 sentinels + PLAN A28/A29 acceptance bullets + OWNERSHIP_CONTRACT rows. It did NOT sweep the PLAN.md *Scope section* enumeration of the same sub-axes. A builder consulting PLAN.md as the spec-of-truth will see ASCII hyphens in the Scope bullets and authoritative en-dashes in A28/A29 — internally inconsistent within a single file. The narrow-cherry-pick failure mode is on display.

**Mitigation route:** R4 surgical edit — PLAN.md lines 39-40 ASCII `1-256` / `1-100` → en-dash `1–256` / `1–100`. One-line orch-direct fix. No SKETCH or sentinel changes needed.

**Severity:** MEDIUM. Builder will probably author the SPEC additions correctly anyway (SKETCH table is canonical for what builder writes into SPEC.md, and sentinels accept both forms). But the PLAN.md inconsistency is exactly the cherry-pick failure mode the orch is supposed to catch in R3 absorption.

---

### CE-R3.2 (MEDIUM) — A6 broad-sweep: SKETCH carries 5+2 surviving "future X-SPEC-revision drop" instances after OWNERSHIP_CONTRACT rows 76/77 pinned to 5.6

**Anti-fabrication discipline:** verified by `rtk grep -nE "future algo|future algorithm|algorithm-registry SPEC-revision|algorithm registry SPEC-revision" SKETCH.md` + `rtk grep -nE "future config.cascade SPEC.revision|future config-cascade SPEC-revision" SKETCH.md`.

**Verbatim violations (algorithm-registry phrasing — 5 surviving instances):**

- SKETCH §4.3 line 120: *"Default values + per-algo overrides are defined in the algorithm registry per §4.3; exact defaults are registry-owned (a future algorithm-registry SPEC-revision drop specifies them)."*
- SKETCH §4.5 line 158: *"Algo registry MAY be shared but per-tenant `algo_provenance_allowlist` (§3.1.3 `trust` group) controls visible algos (scoping detail in a future algorithm-registry SPEC-revision drop)."*
- SKETCH §9.9 line 343: *"`output_mode` field shape in algo-entry records → a future algorithm-registry SPEC-revision drop (5.6 territory). 5.7 owns the dispatcher behavior only."*
- SKETCH §9.10 line 344: *"`models.<algo_id>` cascade keypath family declaration + storage → 5.5 (config cascade). 5.7 owns the reference + fail-loud semantics. `model_keypath` algo-entry field → a future algorithm-registry SPEC-revision drop (5.6 territory)."*
- SKETCH §15 line 553: *"`output_mode` algo-entry field shape → future algorithm-registry SPEC-revision drop (5.6)."*

**Verbatim violations (config-cascade phrasing — 2 surviving instances; parallel pattern):**

- SKETCH §4.3 line 116: *"...one tenant cannot starve the pool. Default 4 workers per tenant; config-cascade-owned (exact storage in a future config-cascade SPEC-revision drop)."*
- SKETCH §4.5 line 157: *"Tenant config isolation: config cascade layers are per-tenant (§3.1.X; §7.4 references — exact storage in a future config-cascade SPEC-revision drop)."*

**Authority canonical:** OWNERSHIP_CONTRACT.md rows 44 (`Config cascade L0-L6 (§3.1.X new)` → **5.5**), 47 (`Algorithm registry deep detail (§4.3)` → **5.6**), 76 (`output_mode` → **5.7 + 5.6**), 77 (`models.<algo_id>` → **5.5 + 5.6 + 5.7**). R3 absorption pinned rows 76/77 to explicit 5.6/5.5 sub-drop labels but did NOT sweep SKETCH for the parallel "future X-SPEC-revision drop" phrasing that the rows directly contradict.

**Why this matters under R5-broad-sweep:** SKETCH §9.9 + §9.10 + §15 (lines 343, 344, 553) reference deferred items that map to 5.6 (algo-entry shape) and 5.5 (cascade declaration) — these are NAMED sub-drops with explicit OWNERSHIP_CONTRACT rows. Using "a future algorithm-registry SPEC-revision drop" / "a future config-cascade SPEC-revision drop" phrasing instead of the canonical "5.6" / "5.5" sub-drop labels:

1. Hides the sub-drop binding from readers who don't cross-check OWNERSHIP_CONTRACT.
2. Makes future sub-drop renaming silently break in 7 places.
3. Contradicts the R3 absorption itself — orch pinned the OWNERSHIP rows to 5.6/5.5 specifically to fix this kind of vagueness.

The orch's R3 absorption was 30% complete on this axis: 2 OWNERSHIP rows fixed; 7 SKETCH references missed.

**Mitigation route:** R4 surgical edit — sweep SKETCH for `future (algorithm-registry|algo-registry|config-cascade) SPEC-revision drop` → replace with explicit `5.6` (algo-registry phrasing) or `5.5` (config-cascade phrasing). 7 one-line replacements. No PLAN.md or sentinel changes needed.

**Severity:** MEDIUM. Doesn't break the build (sentinels don't check for this), but is the exact-shape of the cherry-pick failure mode dev is asking us to catch.

---

## Suspected counterexamples (separate per anti-fabrication discipline)

### SUS-R3.1 (LOW-MEDIUM) — A5: SKETCH §4.7 still inlines fantasy library type names in normative bullets despite R3 softening header

**Anti-fabrication discipline:** verified by `Read SKETCH.md offset 185 limit 50` + `rtk grep -n "fantasy\|ObjectCall\|NewAgentTool\|ObjectMode\|ObjectResult" SKETCH.md PLAN.md OWNERSHIP_CONTRACT.md`.

**Verbatim text under attack (SKETCH lines 195-197 + 199):**

> ```
> - `object` — dispatcher uses the language model's object-generation interface (today via `charm.land/fantasy.ObjectCall`); requires provider `ObjectMode` support; returns a typed result (today via `fantasy.ObjectResult[T]`).
> - `tool` — dispatcher uses the language model's tool-calling interface (today via `charm.land/fantasy.Agent` + `NewAgentTool[TInput any]`); returns structured result via tool-calling; requires provider tool-calling support.
> - `auto` — dispatcher probes provider capability at startup. If provider supports `ObjectMode`, uses `object`. If provider supports only tool-calling, uses `tool`. If provider supports neither, fails loudly at startup with a structured error naming the algorithm and the missing capability. No silent fallback.
> ...
> **Fantasy type references (today's implementation library):** `charm.land/fantasy.ObjectMode`, `ObjectCall` (non-generic), `ObjectResult[T any]`, `NoObjectGeneratedError`, `Agent`, `NewAgentTool[TInput any]`. SPEC text describes BEHAVIOR; library type names are illustrative of current implementation only — builder Phase 4 verifies the current fantasy API surface via Context7.
> ```

**Attack:** R3's softening (line 199 disclaimer) tells builder "library type names are illustrative." But lines 195-197 are the NORMATIVE bullets that builder will copy verbatim into SPEC §7.6 (PLAN.md step 4: *"Insert new §7 'Execution Model' between §6 and §8 (formerly §7). 7 sub-sections...§7.6 Structured-output dispatch...Content per SKETCH §4.1-§4.8."*). The bullets STILL say "today via `charm.land/fantasy.ObjectCall`" / "today via `fantasy.ObjectResult[T]`" / "today via `charm.land/fantasy.Agent`" / "`NewAgentTool[TInput any]`". A builder following the SKETCH bullets faithfully will inline `charm.land/fantasy.*` library type names directly into SPEC.md.

**Authority canonical:** Memory `project_hylla_rebuild_gdd_vision` calls Hylla "polyglot, decoupled, consumer-customizable." SKETCH §14.11 LOCK prohibits Anthropic-specific tier names in SPEC.md. Library-coupling at SPEC level (vs cost-tier coupling) is a parallel concern: SPEC describes BEHAVIOR; library type names should appear (if at all) only in code or in builder-side reference notes, not in normative SPEC bullets.

**Why suspected rather than confirmed:** This is a B2 dev decision — dev may have intentionally accepted SPEC-level fantasy library coupling because Hylla pre-MVP runs against a known fantasy library. The R3 disclaimer at line 199 acknowledges the issue ("library type names are illustrative") but doesn't restructure the normative bullets. Routes to dev:

1. **Accept:** dev confirms fantasy library names in SPEC §7.6 are intentional for pre-MVP simplicity; CE drops.
2. **Refactor (R4):** restructure SKETCH §4.7 bullets to describe behavior in library-agnostic terms ("`object` — dispatcher uses the provider's object-generation interface, when supported") with a non-normative "Reference implementation (today)" subsection that lists the fantasy types. This matches the §14.11 LOCK's spirit (no provider-coupling at SPEC) extended one level to library-coupling.

**Severity:** LOW-MEDIUM. SPEC-level library coupling has a smell but B2 dev decision may have explicitly accepted it. Flag for dev awareness; not blocking.

---

## Mitigated vectors (full evidence per anti-fabrication)

### A2 — §13.55.b sentinel grammar

**Sentinel (SKETCH line 469):** `awk '/^### §7\.7/,/^## [89]\./' SPEC.md | grep -cE 'fail.{0,10}loud|unset.*fail|hard invariant'`

**Builder input (PLAN.md step 4 §7.7 sub-point line 82-83):** *"§7.7 `models.<algo_id>` cascade keypath family (resolver semantics; fail-loud if unset at all cascade layers)"*. SKETCH §14.13 LOCK (line 536-538) reinforces: *"startup MUST fail with a structured error. No silent fallback...The fail-loud rule applies at startup, not at first invocation."* + SKETCH line 218 explicitly: *"This is a hard invariant per `feedback_fail_loud_always`."*

**Grammar test:** "fail-loud" matches `fail.{0,10}loud` (one `-` in 0-10 window). "fail with a structured error" matches `fail.{0,10}loud`? No — needs "loud" within 10 chars. "fail-loud" is the canonical wording the builder will use; "hard invariant" is an alternate that matches the third branch. Sentinel sound; under-match risk LOW.

**Verdict:** mitigated.

---

### A3 — §13.18.b sentinel grammar

**Sentinel (SKETCH line 402):** `awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE '\[FUTURE §4\.1\.1.status\]'`

**Grammar test:** Awk range valid (§7.1 to §7.2 sub-section). Bracket escapes correct (`\[` and `\]`). The `.` between `1` and `status` is a regex any-char metacharacter — matches `-`, `.`, `/`, etc. Builder per PLAN.md step 4 will write `[FUTURE §4.1.1-status]` literally → regex matches.

**Over-match concern:** would also match `[FUTURE §4X1X1Xstatus]` — vanishingly unlikely in SPEC body. Not a real concern.

**Verdict:** mitigated.

---

### A4 — Anthropic strip residue

**Sweep result (`rtk grep -nE "(haiku|sonnet|opus|claude|gpt|anthropic|openai|gemini)" SKETCH.md PLAN.md OWNERSHIP_CONTRACT.md`):**

- SKETCH.md lines 471 (§13.56 sentinel regex literal) + 528 (§14.11 LOCK rule statement) — both rule-statement contexts, not violations.
- PLAN.md line 87 (R2-complete annotation) + line 146 (A46 verifying the no-tier-name rule) — both rule-statement contexts.
- OWNERSHIP_CONTRACT.md — zero hits.
- POLYGLOT_GDD_DESIGN_NOTES.md line 1256 — verified clean post-R2 strip (Read confirmed: *"DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.X resolves the model identifier. No provider-coupled tier names in SPEC — model binding lives in the cascade."*).

**Verdict:** mitigated.

---

### A7 — PLAN step 6 no-op annotation

**PLAN.md line 87 verbatim:** *"6. **[R2-complete; builder verifies no regression]** Tier-coupled prose strip from `POLYGLOT_GDD_DESIGN_NOTES.md` line ~1256 landed in R2 absorption commit. Builder takes NO action on the design-notes file; sentinel §13.56 (zero `haiku|sonnet|opus|cheap.{0,10}model|expensive.{0,10}model|model.class|tier.class` matches in builder diff) verifies no regression introduced in SPEC additions."*

**Builder misread risk:** the annotation explicitly says "Builder takes NO action on the design-notes file" — explicit. Builder-discipline gate.

**Verdict:** mitigated.

---

### A8 — Sentinel count label

**Heading (SKETCH line 432):** *"### §13.41-§13.56 — Section renumbering + internal cross-ref updates + new sentinels (R3 expanded; ~63 individual sentinels counting sub-letter variants)"*

**Audit:** range §13.41-§13.56 is the section *label* for this sub-block, plus sentinels §13.18.b live in the §13.11-§13.20 block (correct placement). Sub-letter sentinels in the §13.41-§13.56 block: §13.41.c/.d/.e/.f/.neg.a/.neg.b/.43.a/.43.b/.55.b/.18.b — sub-letter count ~10. Total individual sentinel count: 56 base + ~10 sub-letter = ~66 (claim says ~63). Off by 3 but the claim is approximate.

**Verdict:** mitigated. Not load-bearing.

---

### N1-N4 — R3-introduced bug attack vectors

All four hand-tested above; no grammar bugs, no LOCK-vs-sentinel mismatches, no PLAN A-bullet mapping breakage.

**Verdict:** mitigated.

---

### A_R2-residual — R2 REFUTED attacks (A4/A5/A6/A8/A11/A12)

R3 absorption made 13 surgical edits. None touched the surfaces that supported the R2 REFUTED rulings:
- A4 (§1.1.17 ID rename) — no §1.1.17 slot change in R3.
- A5 (`[FUTURE §7]` partition) — §6.3 resolution scope unchanged.
- A6 (single-droplet defensibility) — droplet count unchanged.
- A8 (§7.4 multi-form pinning) — §7.4 content unchanged.
- A11 (inherited-input verification) — no input contract changes.
- A12 (stale-concept axis sweep) — no concept-axis additions.

**Verdict:** all preserved.

---

## R5-broad-sweep audit verdict

R3 absorbed 6 CEs via 13 surgical edits but did **not** run R5-broad-sweep posture on:

1. **En-dash convention.** R3 swept SKETCH §5.1 table headers + sentinels + PLAN A28/A29. Missed PLAN.md Scope-section enumeration (lines 39-40). → CE-R3.1.
2. **Sub-drop pinning vs vague "future X-SPEC-revision drop" phrasing.** R3 pinned OWNERSHIP_CONTRACT rows 76/77 to 5.6. Missed 7 parallel "future algorithm-registry / config-cascade SPEC-revision drop" instances in SKETCH §4.3 / §4.5 / §9.9 / §9.10 / §15. → CE-R3.2.

This is **exactly** the narrow-cherry-pick failure mode the dev flagged. R3 was orch-direct surgical edits — historically the highest-risk path for this failure mode. R5 broad-sweep posture is mandatory and was not run.

---

## Resolution route

**R4 absorption — orch-direct 8 surgical edits:**

1. PLAN.md line 39: `1-256` → `1–256` (1 char).
2. PLAN.md line 40: `1-100` → `1–100` (1 char).
3. SKETCH.md line 116: `future config-cascade SPEC-revision drop` → `5.5`.
4. SKETCH.md line 120: `a future algorithm-registry SPEC-revision drop` → `5.6`.
5. SKETCH.md line 157: `a future config-cascade SPEC-revision drop` → `5.5`.
6. SKETCH.md line 158: `a future algorithm-registry SPEC-revision drop` → `5.6`.
7. SKETCH.md line 343: `a future algorithm-registry SPEC-revision drop (5.6 territory)` → `5.6` (the parenthetical is already 5.6 — drop the SPEC-revision phrasing).
8. SKETCH.md line 344: `a future algorithm-registry SPEC-revision drop (5.6 territory)` → `5.6`.
9. SKETCH.md line 553: `future algorithm-registry SPEC-revision drop (5.6)` → `5.6`.

(Edits 3-9 are 7 phrasing replacements; one orch-direct pass.)

**SUS-R3.1 (library-coupling)** routes to **dev decision** before any further edit. Two options:
- Accept fantasy coupling at SPEC level (B2 intent).
- R4 restructure SKETCH §4.7 normative bullets to library-agnostic prose with separated reference-implementation block.

**R5 re-validation after R4:** spawn paired plan-QA twins on the R4-updated PLAN/SKETCH/OWNERSHIP_CONTRACT bundle. Falsification re-run with R5-broad-sweep posture mandatory.

---

## Hylla Feedback

None — Hylla not invoked this review (SKETCH/PLAN/OWNERSHIP_CONTRACT are markdown; design-notes and SPEC.md likewise). All evidence gathered via Read + rtk grep on local files. No MCP friction encountered.
