# DROP_5.7 Plan-QA Falsification — Round 4

**Verdict:** fail

**Round:** 4
**Authored:** 2026-05-14
**Scope:** post-R4 orch-direct absorption pass (3 R3 findings — CE-R3.1 PLAN ASCII hyphens, CE-R3.2 7-instance algo-registry phrase residue, SUS-R3.1 fantasy library coupling at SPEC level).
**Attack discipline:** R5-broad-sweep mandate (the orch-direct narrow-scope-fix pattern has hit 4+ times; sweep all live files + verify CONCEPT-level cleanliness, not just named lines).

---

## §1. Per-attack-vector verdict

| Vector | Status | Notes |
|---|---|---|
| A1 — SUS-R3.1 refactor residue sweep | **confirmed CE** (CE-R4.1) | Fantasy type `ObjectMode` survives in NORMATIVE DISPATCHER LOCK at SKETCH line 201. |
| A2 — Behavioral content semantic preservation | mitigated | Bullets at lines 195-197 + LOCK §14.12 + sentinel §13.54 align coherently. |
| A3 — CLAUDE.md fantasy line correctness | mitigated | Line 156 API surface matches SKETCH §4.7 builder note; forbid-list scope appropriate (LLM providers only; DGraph not forbidden). |
| A4 — PLAN.md en-dash sweep completeness | mitigated | Numeric ranges in table columns (lines 39-40) fixed; section-ref ranges in prose are a different lexical category and conventionally use ASCII hyphens. |
| A5 — Algo-registry phrase substitution completeness | mitigated | All "future X drop" phrasings name the specific drop (5.5 / 5.6 / DROP_5b / POST-MVP). No residue across SKETCH/PLAN/OWNERSHIP_CONTRACT. |
| A6 — Forward-reference grammar consistency | mitigated | §4.3 / §4.5 / §9 / §15 prose parses cleanly post-substitution. |
| A7 — Non-normative-vs-normative boundary | **suspected CE** (SUS-R4.1) | No sentinel enforces "fantasy library names absent from SPEC §7.6 additions"; only prose discipline at SKETCH line 199. |
| A8 — R5-broad-sweep concept attacks | covered by A1/A4/A5 | No additional residue surfaced. |
| A9 — Standing R3-REFUTED attacks re-test | mitigated | OWNERSHIP_CONTRACT.md rows for §1.1.17 / §7 / §7.6 / §7.7 attribute correctly to 5.7 + 5.5/5.6 split. |
| N1 — Sentinel-vs-content alignment | mitigated | §13.53/§13.54 pass against refactored bullets; PLAN A43/A44 also pass. |
| N2 — Builder confusion risk | **confirmed via CE-R4.1** | DISPATCHER LOCK at line 201 contains library type without "non-normative" caveat — builder reading this will likely import `ObjectMode` into SPEC. |
| N3 — CLAUDE.md fantasy line as binding contract | mitigated | Spec-driven-development WHAT-vs-HOW separation preserved; library binding lives in HOW per dev decision SUS-R3.1 option (ii). |

---

## §2. Confirmed counterexamples

### CE-R4.1 — `ObjectMode` survives in normative DISPATCHER LOCK at SKETCH §4.7 line 201

**Surface:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md` line 201.

**Verbatim evidence (line 201):**

> **DISPATCHER LOCK:** a provider–algo mismatch (`output_mode=object` + provider lacking `ObjectMode`) MUST fail loudly at startup. Never at enrichment dispatch time (too late). Mismatch discovery at request-time is a correctness bug.

**Why this is a counterexample:**

Per dev decision on SUS-R3.1 (R3 → R4 routing): SPEC = WHAT (behavioral abstraction, no library types); CLAUDE.md = HOW (library binding lives here). The R4 refactor moved §4.7 bullets to behavioral abstraction successfully (lines 195-197 — "object-generation interface," "tool-calling interface," "structured object output mode") AND tagged the "Builder implementation note" at line 199 as **non-normative** with explicit caveat "not for inclusion in SPEC §7.6."

But the **DISPATCHER LOCK** at line 201 is normative (LOCK statements are SPEC-author-binding) and continues to name the fantasy library type `ObjectMode`. The LOCK is:
- NOT prefaced as "non-normative."
- NOT inside the "Builder implementation note" block.
- A standalone `**DISPATCHER LOCK:**` bold-prefix statement — the exact form other LOCKs in §14 take.

The builder reading SKETCH §4.7 sees:
1. Behavioral bullets (lines 195-197) — clean.
2. Builder note labeled "non-normative" (line 199) — explicit caveat.
3. **DISPATCHER LOCK** (line 201) — no caveat, but uses `ObjectMode` (fantasy library type).

The builder's reasonable inference: the DISPATCHER LOCK is normative SPEC text (matching the form of §14.12 LOCK), and `ObjectMode` is the SPEC-level term. SPEC §7.6 additions will include `ObjectMode`. This violates the WHAT-vs-HOW separation that SUS-R3.1's dev decision was supposed to enforce.

**Pattern recurrence:** this is the fourth iteration of the orch-direct narrow-scope-fix pattern. R3 → R4 absorbed three findings via 11 edits; one of those edits refactored bullets 195-197 to behavioral abstraction but missed the LOCK at line 201 immediately below. The pre-commit grep that claimed "zero residue" appears to have searched only the bullets (or the substitution didn't run against the full §4.7 block).

**Severity:** MEDIUM (same surface, same severity-class as R3 SUS-R3.1).

**Resolution route — option (a) preferred:**

Rewrite line 201 to use behavioral abstraction matching the bullets. Suggested verbatim:

> **DISPATCHER LOCK:** a provider–algo mismatch (`output_mode=object` + provider lacking structured object-mode output support) MUST fail loudly at startup. Never at enrichment dispatch time (too late). Mismatch discovery at request-time is a correctness bug.

Substitution: `provider lacking \`ObjectMode\`` → `provider lacking structured object-mode output support`.

This matches the bullet at line 195 ("requires provider support for structured object output mode") and line 197 ("If provider supports object-mode output, uses `object`").

**Resolution route — option (b) alternative:**

Move the entire DISPATCHER LOCK into the "Builder implementation note (non-normative)" block at line 199. This explicitly scopes `ObjectMode` to non-normative. But this weakens the LOCK's authority — LOCKs are durable invariants the builder cannot relax.

**Recommendation:** option (a). The LOCK is normative; the library type name is non-normative; behavioral abstraction satisfies both.

---

## §3. Suspected counterexamples

### SUS-R4.1 — No sentinel enforces "fantasy library names absent from SPEC §7.6 additions"

**Surface:** SKETCH §13 sentinel battery + PLAN.md acceptance criteria.

**Verbatim evidence (SKETCH §13.56, line 473):**

> **§13.56** `git diff HEAD SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md | grep -ciE '^\+.*(haiku|sonnet|opus|cheap.{0,10}model|expensive.{0,10}model|model.class|tier.class)'` returns 0 (no Anthropic-tier-coupled prose in additions).

**Why this is suspected:**

§13.56 is the only "no-X-in-SPEC-additions" sentinel and it covers Anthropic-tier-coupled prose ONLY. There is NO sentinel matching the form:

```
grep -cE '^\+.*\b(ObjectCall|ObjectMode|ObjectResult|Agent|AgentTool|NewAgentTool|NoObjectGeneratedError|fantasy)\b' SPEC.md returns 0
```

The builder is told twice (SKETCH line 199 + line 199 trailing sentence) that SPEC §7.6 normative content does NOT name fantasy primitives, but a sentinel would harden this against accidental inclusion. Given that CE-R4.1 already shows one library type (`ObjectMode`) sneaking into normative SKETCH content, the risk of builder accidentally importing such terms into SPEC §7.6 is non-trivial.

**Severity:** LOW–MEDIUM (builder-discipline gap; explicit prose discipline exists but no automated enforcement).

**Resolution route:**

Add SKETCH sentinel §13.57:

> **§13.57** `git diff HEAD SPEC.md | grep -cE '^\+.*\b(ObjectCall|ObjectMode|ObjectResult|NoObjectGeneratedError|NewAgentTool|fantasy)\b'` returns 0 (no fantasy library type names in SPEC additions; library binding lives in CLAUDE.md tech stack only per WHAT-vs-HOW spec-driven-development principle).

Add PLAN.md acceptance A47:

> A47. No fantasy library type names (ObjectCall / ObjectMode / ObjectResult / NoObjectGeneratedError / NewAgentTool / fantasy) appear in SPEC.md additions. (SKETCH §13.57)

NOTE: do NOT match bare `Agent` — that token is too generic and would false-positive against legitimate prose (e.g. "the agent dispatches"). Use the more specific tokens.

---

## §4. R5-broad-sweep result summary

The broad-sweep mandate covered all live files: SKETCH.md, PLAN.md, OWNERSHIP_CONTRACT.md, CLAUDE.md.

| Sweep axis | Result |
|---|---|
| Fantasy library type names in normative content | CE-R4.1 (`ObjectMode` in SKETCH line 201 DISPATCHER LOCK). Library names elsewhere all in non-normative contexts (builder note, evidence cite, CLAUDE.md tech stack — all by design per SUS-R3.1 dev decision). |
| En-dash vs ASCII hyphen in numeric ranges (PLAN.md) | Mitigated. Range table columns fixed; section-ref ranges are a different lexical category. |
| "future X drop" phrasings | Mitigated. All forward-pointers name the specific drop (5.5 / 5.6 / DROP_5b / POST-MVP). |
| Anthropic tier-coupled language | Mitigated. Sentinel §13.56 covers this; no residue in current SKETCH/PLAN/OWNERSHIP_CONTRACT. |
| Sentinel-vs-content alignment post-refactor | Mitigated for §13.53/§13.54; SUS-R4.1 (no fantasy-name sentinel) flagged separately. |

**Pattern observation:** the orch-direct narrow-scope-fix pattern recurred again. R4 made 11 edits across three concerns; one edit (the §4.7 refactor) was narrow enough that the LOCK statement two lines below the refactored bullets escaped the substitution. The pre-commit grep that orch claimed showed "zero residue" was apparently scoped narrower than the broad sweep this falsification pass ran.

**Recommended discipline for R5:** when refactoring a SKETCH sub-section, sweep the ENTIRE sub-section (intro + bullets + builder notes + LOCKs + evidence cite + ownership split + any prose after the LOCKs) for the term being eliminated. Do not assume that fixing the bullets fixes the LOCKs.

---

## §5. Routes for orchestrator

- **Required for R5 PASS:** absorb CE-R4.1 by rewriting SKETCH §4.7 line 201 DISPATCHER LOCK to use behavioral abstraction (option (a) above). Single-line edit. Pre-commit grep: `grep -E 'ObjectCall|ObjectMode|ObjectResult|NoObjectGeneratedError|NewAgentTool|fantasy' workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md` should match only lines 5 (Part XVII reference — but actually no, that line refs `POLYGLOT_GDD_DESIGN_NOTES.md` Part XVII not fantasy), 199 (builder note, non-normative), 207 (evidence cite, non-normative). Lines 201 and any other normative occurrence should not match.
- **Recommended for R5 PASS:** absorb SUS-R4.1 by adding sentinel §13.57 + acceptance A47. Hardens against future regression. Two-line addition to SKETCH §13 + one-line addition to PLAN.md acceptance criteria.
- **Dev review point:** confirm option (a) (behavioral abstraction in LOCK line 201) is the correct resolution. Option (b) (move LOCK into non-normative block) is structurally feasible but weakens LOCK authority.

After R4-R5 absorption (whether orch-direct or planner-routed), spawn fresh R5 plan-QA twins. R5 attack vectors should remain broad-sweep but narrower — primary surfaces: SKETCH §4.7 post-edit + sentinel battery additions.

---

## §6. Hylla Feedback

N/A — action item touched non-Go files only (SKETCH.md, PLAN.md, OWNERSHIP_CONTRACT.md, CLAUDE.md are all markdown).

---

## §7. Verdict synopsis

**Verdict:** fail

**Findings:**
- 1 confirmed CE (CE-R4.1) — MEDIUM severity — `ObjectMode` survives in normative DISPATCHER LOCK at SKETCH §4.7 line 201.
- 1 suspected CE (SUS-R4.1) — LOW–MEDIUM severity — no sentinel enforces fantasy-name absence in SPEC additions.

**Pattern:** orch-direct narrow-scope-fix pattern recurred for the fourth time. CE-R4.1 is precisely the kind of one-line residue a broader sweep at R4 time would have caught — the DISPATCHER LOCK is two lines below the bullets R4 refactored.

**Recommendation:** orch-direct R5 absorption is feasible (single-line LOCK edit + 2-line sentinel addition + 1-line acceptance addition) but the pattern repeating four times suggests the next absorption should route to planner subagent for fresh-context review, not another orch-direct pass.
