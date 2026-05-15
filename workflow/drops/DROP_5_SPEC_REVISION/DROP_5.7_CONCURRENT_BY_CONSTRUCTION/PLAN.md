# DROP_5.7 — Concurrent-by-construction invariant + execution model + concurrency tuple sub-axes

**State:** building (plan accepted 2026-05-14 after plan-QA R5 both pass)
**Blocked by:** 5.3 (5.7's §7 Execution Model anchors to 5.3's §6.3 cascade ORDER; 5.3 must land first per dev-confirmed 2026-05-12 sequencing)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments) + `POLYGLOT_GDD_DESIGN_NOTES.md` (Part XVII line ~1256 single-line tier-prose strip per B1 dev decision) + `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (append 3 new §1 rows per B1/B2/B3)
**Packages (expected):** —
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.7 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-12
**Closed:** —

## Scope

Amend `SPEC.md` to land the **concurrent-by-construction** invariant + execution model + multi-tenant dispatch + DB concurrency contract + 3 new tuple sub-axes. This sub-drop is the canonical-source author for ALL concurrency-related SPEC text. Subsequent sub-drops (5.4 / 5.5 / 5.6) and post-DROP_5 drops cross-reference §1.1.17 / §7 — they do NOT duplicate or override.

Source-of-truth inputs:

- `POLYGLOT_GDD_DESIGN_NOTES.md` **Part XVII** — canonical design content (concurrent-by-construction invariant text, execution model section, multi-tenant model, decision-maker LLM pattern, DB concurrency contract, 3 tuple sub-axes, back-ingest forward-pointer). Authored 2026-05-12 by orchestrator after dev-confirmed hybrid pattern.
- `workflow/drops/DROP_5_SPEC_REVISION/RESEARCH_PARALLELIZATION.md` — current Hylla gap analysis (structural fully sequential; enrichment serial-with-correct-dep-ordering; no doc path).
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` — 5.7 owns concurrent-by-construction + execution model + decision-maker LLM + multi-tenant + DB concurrency + 3 tuple sub-axes per §1.

Specifically authors:

- **NEW §1.1.17 invariant — "Concurrent-by-construction"**. Six falsification sub-clauses (a-f from Part XVII.1):
  - (a) first-ingest 100k-LOC > 10min on commodity 16-core
  - (b) incremental 100-file PR > 3min on same hardware
  - (c) level-by-level serial behavior (ready-queue MUST dispatch as soon as deps satisfied, regardless of level)
  - (d) DB write path that serializes writes when batching is safe
  - (e) parallel ingest not ≥ 50× serial baseline (relative invariant for hardware-aging)
  - (f) goroutine holding lock across LLM call, DB call, or network call (locks SHORT + FINE-GRAINED)
- **NEW §7 "Execution Model" section** with 5 sub-sections per Part XVII.2:
  - §7.1 Ready-queue scheduler (dispatch as soon as deps satisfied)
  - §7.2 Goroutine pool sizing + back-pressure (default `min(NumCPU * 2, 16)`; per-tenant cap; per-algo cap)
  - §7.3 Decision-maker LLM pattern for non-code corpora (DM-LLM → unit boundary detection → ready-queue dispatch)
  - §7.4 Multi-tenant dispatch model (per-tenant goroutine quota; weighted-round-robin per `dispatch_priority`; tenant isolation)
  - §7.5 DB concurrency contract (StoragePort impls MUST support concurrent read AND write; batching MUST NOT block reads)
- **§3.1.3 tuple sub-axis additions** (open-registry append per 5.2's §3.3) — **3 sub-axes** (visibility sub-axes REMOVED 2026-05-12 per dev simplification — ingest-all-minus-skip-list + read-time filtering via existing tuple sub-axes; NO visibility tuple sub-axis in MVP):
  - `capability_tier.concurrency_max` (int 1–256; default `min(NumCPU * 2, 16)`)
  - `capability_tier.dispatch_priority` (int 1–100; default 50)
  - `scope_binding.tenant_id` (str; unset = single-tenant CLI mode)
- **Multi-form version pinning compatibility note** (cross-ref to 5.2's §8.1 artifact_allow + version_pin shape; multi-tenant + multi-artifact + concurrent-resolution coherence).
- **Back-ingest forward-pointer** (XVII.5 — NOT MVP; future capability; tuple shape supports without schema change).
- **Cross-ref discipline mandate confirmation** (XVII.6 — 5.7 SKETCH author extends OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring).

Deferred to later sub-drops (NOT in 5.7 scope):

- `[tuples.<id>]` config storage for the 3 new sub-axes (`concurrency_max`, `dispatch_priority`, `tenant_id`) → 5.5 (config cascade layer).
- Per-tenant algo registry scoping (algorithm visibility filtered by tenant) → 5.6 (algo registry deep detail).
- Concept canonical-ID per-tenant scoping → 5.6.
- Read replicas (DGraph cluster leader/follower model) → POST-MVP.
- Back-ingest builder (the future drop that implements back-ingest itself) → POST-MVP (5.7 only writes the forward-pointer).

## Planner

**Round:** 2 (in-place revision — plan-QA R1 produced FAIL verdicts; R2 absorbs all findings)
**Decision:** single droplet (5.7.1) — mirrors DROP_5.1.1 / DROP_5.2.1 / DROP_5.3.1 precedent.
**Rationale:** One SPEC.md diff in one builder pass. The additions are substantial but share a single logical insertion + renumbering axis: one §1.1.17 bullet replacement, one new §7 section (7 sub-sections after B2/B3 additions), 3 §3.1.3 table rows, 18+ internal cross-ref updates from the §7+ renumber (including §12→§13 References), two new SPEC sub-sections (§7.6 structured-output dispatch, §7.7 model-keypath family), and one bracket-marker resolution in §6.3. A single QA pass can verify all acceptance criteria via the expanded sentinel battery (§13.1-§13.56). Multi-droplet split would fragment a naturally cohesive set of edits without improving QA locality.

### Droplet 5.7.1 — SPEC.md: §1.1.17 expansion + §7 Execution Model + 3 tuple sub-axes

**State:** done  
**Paths:** `SPEC.md`, `POLYGLOT_GDD_DESIGN_NOTES.md`, `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md`
**Packages:** — (no Go code; markdown-only)
**Blocked by:** (none within 5.7; DROP_5.3 must be done before this droplet is started — confirmed via state: blocked→unblocked at 5.3 close)

**What the builder does:**

1. **Replace §1.1.17 stub** with the full concurrent-by-construction invariant text (SKETCH §3.2 verbatim — 6 falsification clauses a-f, prohibition on level-by-level serial, prohibition on locks across LLM/DB/network, forward-ref to §7). No provider-coupled model tier names.

2. **Renumber ALL 6 affected sections** — current §7→§8, §8→§9, §9→§10, §10→§11, §11→§12, §12 References→§13 References. Update ALL 18+ inbound cross-references per SKETCH §7 exhaustive table. Update all sub-section headers (§8.X, §9.X, §10.X, §11.X) that shift. Verify with full-sweep BEFORE inserting new §7.

3. **Resolve `[FUTURE §7]` bracket-marker** in §6.3 boundary sentence: replace `[FUTURE §7]` with `§7`. Do NOT touch other `[FUTURE §7]` or `[FUTURE §1.1.17]` bracket-markers (§4.11, §4.14, §6.7) — those stay for DROP_5b.

4. **Insert new §7 "Execution Model"** between §6 and §8 (formerly §7). 7 sub-sections:
   - §7.1 Ready-queue scheduler (including `enrichment_ineligible` logical state + `[FUTURE §4.1.1-status]` bracket-marker for schema-slot dependency)
   - §7.2 Goroutine pool sizing + back-pressure + ceiling fail-loud rule (process ceiling = `min(NumCPU * 4, 64)`; WARNING log on ceiling-hit — no silent clamping)
   - §7.3 Decision-maker LLM pattern for non-code corpora (DM-LLM uses `models.dm_llm` cascade keypath per §7.7; no provider tier names)
   - §7.4 Multi-tenant dispatch model + multi-form version pinning compatibility note
   - §7.5 DB concurrency contract (back-ingest forward-pointer NOT MVP)
   - §7.6 Structured-output dispatch (`output_mode` dispatcher behavior; fail-loud at startup on mismatch; no fallback)
   - §7.7 `models.<algo_id>` cascade keypath family (resolver semantics; fail-loud if unset at all cascade layers)
   Content per SKETCH §4.1-§4.8.

5. **Append 3 rows** to §3.1.3 sub-axis registry table per SKETCH §5.1 (en-dashes in range columns matching existing §3.1.3 style; sentinels §13.38/§13.39 accept en-dash or ASCII hyphen). Placement: `capability_tier.concurrency_max` and `capability_tier.dispatch_priority` adjacent to existing `capability_tier.*` rows; `scope_binding.tenant_id` adjacent to existing `scope_binding.*` rows.

6. **[R2-complete; builder verifies no regression]** Tier-coupled prose strip from `POLYGLOT_GDD_DESIGN_NOTES.md` line ~1256 landed in R2 absorption commit. Builder takes NO action on the design-notes file; sentinel §13.56 (zero `haiku|sonnet|opus|cheap.{0,10}model|expensive.{0,10}model|model.class|tier.class` matches in builder diff) verifies no regression introduced in SPEC additions.

**Acceptance criteria (build-QA verifies all — R2 expanded from 38 to 54 bullets):**

- A1. `grep -E '§1\.1\.17.*Concurrent-by-construction' SPEC.md` returns ≥1 match. (SKETCH §13.1)
- A2. §1.1.17 text contains all 6 falsification clauses (a) through (f) — sentinel battery §13.2-§13.7 each return ≥1.
- A2.5. §1.1.17 slot still present after replacement edit: `grep -E '^- \*\*§1\.1\.17\b' SPEC.md` returns ≥1 (slot not accidentally deleted). (SKETCH §13.10)
- A3. §1.1.17 text contains forward-ref to §7. (SKETCH §13.8)
- A4. `grep -cE 'Bottom-up cascade ORDER is structurally observed' SPEC.md` returns 0 (stub replaced, not supplemented). (SKETCH §13.9)
- A5. `grep -E '^## 7\. Execution Model' SPEC.md` returns ≥1 match. (SKETCH §13.11)
- A6. All 7 §7 sub-sections present: §7.1 through §7.7 headers match. (SKETCH §13.12-§13.16 + §13.53-§13.55 for §7.6/§7.7)
- A7. §7 opening text anchors to §1.1.17. (SKETCH §13.17)
- A8. `enrichment_ineligible` state defined in §7.1. (SKETCH §13.18)
- A8.b. `[FUTURE §4.1.1-status]` bracket-marker present in §7.1 (schema-slot dependency on DROP_5b retroactive). (SKETCH §13.18.b)
- A9. `ready-queue` terminology present in §7.1. (SKETCH §13.19)
- A10. `back-pressure` terminology present in §7.2. (SKETCH §13.20)
- A11. Goroutine pool formula `min(NumCPU` present in §7.2. (SKETCH §13.21)
- A12. `concurrency_max` referenced in §7.2. (SKETCH §13.22)
- A13. `DM-LLM` or "Decision-maker LLM" terminology in §7.3. (SKETCH §13.23)
- A14. `enrichment_lane` field in §7.3. (SKETCH §13.24)
- A15. `tenant_id` referenced in §7.4. (SKETCH §13.25)
- A16. `weighted-round-robin` in §7.4. (SKETCH §13.26)
- A17. `dispatch_priority` referenced in §7.4. (SKETCH §13.27)
- A18. `StoragePort` named in §7.5. (SKETCH §13.28)
- A19. `back-ingest` forward-pointer in §7.5. (SKETCH §13.29)
- A20. Forward-pointer explicitly NOT MVP. (SKETCH §13.30)
- A21. `concurrency_max` appears ≥2 times in SPEC.md (§3.1.3 row + §7 reference). (SKETCH §13.31)
- A22. `dispatch_priority` appears ≥2 times in SPEC.md (§3.1.3 row + §7 reference). (SKETCH §13.32)
- A23. `scope_binding.*tenant_id` row present in §3.1.3 table. (SKETCH §13.33)
- A24. `tenant_id` appears ≥3 times in SPEC.md. (SKETCH §13.34)
- A25. No visibility sub-axes in SPEC.md diff. (SKETCH §13.35)
- A26. `concurrency_max` row in the §3.1.3 sub-axis registry table itself. (SKETCH §13.36)
- A27. `dispatch_priority` row in the §3.1.3 sub-axis registry table itself. (SKETCH §13.37)
- A28. Range `1–256` declared (for `concurrency_max`) with en-dash matching existing §3.1.3 style. (SKETCH §13.38; sentinel accepts en-dash or ASCII hyphen)
- A29. Range `1–100` declared (for `dispatch_priority`) with en-dash matching existing §3.1.3 style. (SKETCH §13.39; sentinel accepts en-dash or ASCII hyphen)
- A30. `unset` / "single-tenant CLI" semantics for `tenant_id` declared. (SKETCH §13.40)
- A31. `grep -E '^## 8\. Quality bars' SPEC.md` returns ≥1 (§7→§8 renumber). (SKETCH §13.41)
- A32. `grep -E '^## 9\. Consumer contracts' SPEC.md` returns ≥1 (§8→§9 renumber). (SKETCH §13.42)
- A31.c. `grep -E '^## 10\.' SPEC.md` returns ≥1 (§9→§10 renumber). (SKETCH §13.41.c)
- A31.d. `grep -E '^## 11\. Migration' SPEC.md` returns ≥1 (§10→§11 renumber). (SKETCH §13.41.d)
- A31.e. `grep -E '^## 12\. Deferred' SPEC.md` returns ≥1 (§11→§12 renumber). (SKETCH §13.41.e)
- A31.f. `grep -E '^## 13\. References' SPEC.md` returns ≥1 (§12→§13 renumber — CRITICAL). (SKETCH §13.41.f)
- A31.neg.a. `grep -cE '^## 7\. Quality bars' SPEC.md` returns 0 (old §7 header gone). (SKETCH §13.41.neg.a)
- A31.neg.b. `grep -cE '^## 12\. References' SPEC.md` returns 0 (old §12 References header gone). (SKETCH §13.41.neg.b)
- A33.a. (positive) `grep -cE '§11 migration|§12 deferred' SPEC.md` returns ≥1 (new cross-ref forms present). (SKETCH §13.43.a)
- A33.b. (inverse) `grep -cE '§10 migration\b|§11 deferred\b' SPEC.md` returns 0 (old cross-ref forms gone). (SKETCH §13.43.b)
- A34. `[FUTURE §7]` does NOT appear in §6.3 section body. (SKETCH §13.44)
- A35. No workflow drop-IDs in diff. (SKETCH §13.45)
- A36. No bare `5.7` workflow-version tokens in diff. (SKETCH §13.46)
- A37. No Hylla-v2 framing in diff. (SKETCH §13.47)
- A38. `mage check` from `next/` exits 0. (SKETCH §13.48)
- A39. Ceiling-enforcement text present in §7.2 body. (SKETCH §13.49)
- A40. WARNING-log for ceiling-hit present in §7.2 body. (SKETCH §13.50)
- A41. DM-LLM dormant for code corpora stated in §7.3. (SKETCH §13.51)
- A42. Multi-form version-pinning compatibility note (`artifact_allow.*version_pin`) present in §7.4. (SKETCH §13.52)
- A43. `output_mode` referenced in §7.6. (SKETCH §13.53)
- A44. Fail-loud startup mismatch language in §7.6. (SKETCH §13.54)
- A45. `model_keypath` or `models.<algo_id>` keypath family referenced in §7.7. (SKETCH §13.55)
- A45.b. Fail-loud-on-unset clause (`fail.{0,10}loud|unset.*fail|hard invariant`) present in §7.7. (SKETCH §13.55.b)
- A46. No provider-coupled tier names (haiku/sonnet/opus) in SPEC.md additions or POLYGLOT_GDD_DESIGN_NOTES.md Part XVII changes. (SKETCH §13.56)
- A47. No fantasy library type names (ObjectCall / ObjectMode / ObjectResult / NoObjectGeneratedError / NewAgentTool / fantasy) appear in SPEC.md additions; behavioral abstraction only per WHAT-vs-HOW spec-driven-development principle. (SKETCH §13.57; §14.14 LOCK)

**Mage verification target:** `mage check` from `next/` (SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md edits only; trivially green; target verifies no accidental Go file edits crept in).

## Notes

**Single-droplet decision (Round 2):** confirmed in SKETCH §12. One builder pass, SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md line-1256 strip. The substantial size (§1.1.17 expansion + §7 with 7 sub-sections + §7+ renumbering including §12→§13 + 3 tuple sub-axis rows + bracket-marker resolution + 18+ inbound cross-ref line updates + B2 §7.6 + B3 §7.7) is a quality-bar for the builder but does not require decomposition: the changes are logically sequential within a single file and QA failure locality is preserved (any sentinel failure points to a specific sub-section).

**CRITICAL builder gate:** the section renumbering (SKETCH §14.1 LOCK) must happen BEFORE authoring §7 content. Recommended order: (1) renumber §7→§8 through §11→§12 and fix all cross-refs, (2) replace §1.1.17 stub, (3) resolve §6.3 bracket-marker, (4) insert new §7 Execution Model, (5) append §3.1.3 rows, (6) run sentinel battery.

**Routed concern from 5.3 build-QA R2 — stub-node deadlock:** SKETCH §4.2 + SKETCH §14.2 define `enrichment_ineligible` as the explicit state for external/stdlib stub nodes. A34/A8 sentinels verify the state is present in §7.1. This resolves OWNERSHIP_CONTRACT.md §1 row 74 without editing §6.3.

**No OWNERSHIP_CONTRACT.md §6 extension needed:** verified in SKETCH §6.1. All 11 existing operation paths cover 5.7's §7 content. No new paths discovered.

**OWNERSHIP_CONTRACT.md §1 new rows (R2; R3-pinned to 5.6):** 3 new rows added per B1/B2/B3 dev decisions: (1) `enrichment_status` predicate → DROP_5b retroactive; (2) `output_mode` dispatcher behavior → 5.7, algo-entry field → 5.6 (algorithm registry deep detail); (3) `models.<algo_id>` cascade keypath family → 5.5, `model_keypath` field → 5.6.

**POLYGLOT_GDD_DESIGN_NOTES.md scope extension (R2):** Part XVII line ~1256 — single-line strip of Anthropic tier prose (B1 dev decision). No other Part XVII content changed.

**YAGNI rulings:** documented in SKETCH §10. DM-LLM provider config reuses existing §2.1 capability axis; no new sub-axis. `dispatch_priority` accepted in single-tenant mode without error; no special-casing. `concurrency_max` ceiling enforcement declared in SPEC text; implementation details are builder scope.
