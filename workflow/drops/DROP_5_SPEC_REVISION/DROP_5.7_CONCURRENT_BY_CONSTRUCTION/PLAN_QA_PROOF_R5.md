# DROP_5.7 plan-QA proof — Round 5

**Verdict:** pass

**Drop:** DROP_5.7 (Concurrent-by-construction invariant + execution model + concurrency tuple sub-axes)
**Drop dir:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/`
**Round:** 5
**Inputs reviewed:**
- `PLAN.md` (post-R5)
- `SKETCH.md` (post-R5; header `Status: R3`)
- `OWNERSHIP_CONTRACT.md` (rows 76/77)
- `CLAUDE.md` (line 156 fantasy commitment)

---

## 1. CE-R4.1 absorption verification (DISPATCHER LOCK normative rewrite)

**Scope:** Verify SKETCH §4.7 line 201 DISPATCHER LOCK no longer contains library-specific fantasy type tokens; behavioral abstraction preserves semantics.

### 1.1 Library-type tokens absent from DISPATCHER LOCK line — PASS

**Evidence (SKETCH.md:201):**

> **DISPATCHER LOCK:** a provider–algo mismatch (`output_mode=object` + provider lacking structured object-mode output support) MUST fail loudly at startup. Never at enrichment dispatch time (too late). Mismatch discovery at request-time is a correctness bug.

The phrase `provider lacking structured object-mode output support` replaces R4's `provider lacking \`ObjectMode\``. Tokens scanned in line 201: zero matches for `ObjectMode`, `ObjectCall`, `ObjectResult`, `NoObjectGeneratedError`, `NewAgentTool`, `fantasy`.

### 1.2 LOCK semantics preserved — PASS

The three normative clauses are intact:
- "MUST fail loudly at startup" — fail-loud-at-startup.
- "Never at enrichment dispatch time (too late)" — never-at-dispatch-time.
- "Mismatch discovery at request-time is a correctness bug" — request-time-discovery-as-bug.

No semantic regression vs. R4 version; only the carrier-name was abstracted from library type to behavioral phrase.

### 1.3 Behavioral abstraction consistent with refactored §4.7 bullets — PASS

**Evidence (SKETCH.md:195-197):**

> - `object` — dispatcher invokes the language model's object-generation interface; requires provider support for structured object output mode; returns a typed result.
> - `tool` — dispatcher invokes the language model's tool-calling interface; returns the structured result via the model's tool-call payload; requires provider tool-calling support.
> - `auto` — dispatcher probes provider capability at startup. If provider supports object-mode output, uses `object`. ...

The `output_mode` value bullets use behavioral phrases ("object-generation interface", "tool-calling interface", "structured object output mode"). Line 201 LOCK uses the same vocabulary ("structured object-mode output support"). Internally consistent.

---

## 2. SUS-R4.1 absorption verification (no-fantasy-types sentinel + LOCK + PLAN bullet)

### 2.1 Sentinel §13.57 present with fantasy-token regex — PASS

**Evidence (SKETCH.md:474):**

> - **§13.57** `git diff HEAD SPEC.md | grep -cE '^\+.*\b(ObjectCall|ObjectMode|ObjectResult|NoObjectGeneratedError|NewAgentTool|fantasy)\b'` returns 0 (no fantasy library type names in SPEC additions; library binding lives in CLAUDE.md tech stack and SKETCH builder notes only — WHAT-vs-HOW spec-driven-development principle per SUS-R3.1 dev decision; §14.14 LOCK).

The alternation list covers: `ObjectCall | ObjectMode | ObjectResult | NoObjectGeneratedError | NewAgentTool | fantasy`. All six R4-identified fantasy tokens included.

### 2.2 Regex excludes bare `Agent` to avoid false-positives — PASS

**Evidence:** The regex alternation does NOT contain bare `Agent`. R4 falsification's recommendation was to exclude bare `Agent` (which would false-positive on "agent", "the agent dispatches", etc.). The chosen token list narrows to literal library-type identifiers, all of which are sufficiently library-specific that bare-word false positives are implausible. Word-boundary `\b...\b` further constrains matches.

### 2.3 LOCK §14.14 codifies no-fantasy-types-in-SPEC-additions rule — PASS

**Evidence (SKETCH.md:541-543):**

> ### §14.14 No fantasy library type names in SPEC §7.6 additions (WHAT-vs-HOW boundary)
>
> SPEC §7.6 normative content MUST NOT name fantasy library types (`ObjectCall`, `ObjectMode`, `ObjectResult`, `NoObjectGeneratedError`, `NewAgentTool`, or any `charm.land/fantasy` type). This rule implements the dev-decided WHAT-vs-HOW separation (SUS-R3.1): SPEC describes BEHAVIOR; library type names live in SKETCH builder notes (non-normative) and CLAUDE.md tech stack only. Builder authoring SPEC §7.6 text must use behavioral abstraction (e.g. "object-generation interface," "tool-calling interface," "structured object-mode output support") exclusively. Sentinel §13.57 enforces this as a pre-commit gate on the SPEC.md diff.

LOCK §14.14 names the prohibited token set, declares the WHAT-vs-HOW principle, and cross-refs §13.57 as the enforcement sentinel.

### 2.4 PLAN.md A47 references §13.57 — PASS

**Evidence (PLAN.md:147):**

> - A47. No fantasy library type names (ObjectCall / ObjectMode / ObjectResult / NoObjectGeneratedError / NewAgentTool / fantasy) appear in SPEC.md additions; behavioral abstraction only per WHAT-vs-HOW spec-driven-development principle. (SKETCH §13.57; §14.14 LOCK)

A47 is the 47th A-bullet (PLAN.md acceptance-criteria list now A1-A47, was A1-A46 in R4); cross-refs both §13.57 sentinel and §14.14 LOCK.

---

## 3. Broad-sweep claim verification

### 3.1 SKETCH §4.7 lines 189-225 — fantasy tokens isolated to non-normative blocks — PASS

**Evidence:**
- SKETCH.md:199 — builder note: "today's canonical LLM library per CLAUDE.md tech stack is `charm.land/fantasy`. Fantasy types matching the §7.6 dispatcher behavior: `ObjectCall` (non-generic) + `ObjectResult[T any]` + `NoObjectGeneratedError` for object mode; `Agent` + `NewAgentTool[TInput any]` for tool mode; `ObjectMode` enum for capability probe."
  - The line is prefixed with `**Builder implementation note (non-normative; not for inclusion in SPEC §7.6):**`. Explicitly marked non-normative.
- SKETCH.md:207 — evidence cite: "fantasy types from `charm.land/fantasy` API (new, not yet in tree — builder verifies current fantasy API surface at Phase 4 time via Context7)."
  - Evidence-cite line, not normative SPEC content.

No fantasy tokens appear in §4.7 normative bullets (lines 193-198, 201, 203-205) or the DISPATCHER LOCK (line 201). The two non-normative occurrences are appropriately fenced.

### 3.2 SKETCH §13 sentinels — sentinels use fantasy tokens only as rule-statement context — PASS

**Evidence (SKETCH.md:474):** §13.57 sentinel itself contains fantasy tokens IN THE REGEX (`ObjectCall|ObjectMode|ObjectResult|NoObjectGeneratedError|NewAgentTool|fantasy`). This is correct usage — the sentinel is the gate, so it must enumerate the forbidden tokens. Rule-statement context, not propagation of fantasy types into normative SPEC.

No other §13 sentinel contains fantasy tokens.

### 3.3 SKETCH §14 LOCKs — LOCKs name fantasy types only as enumeration of forbidden tokens — PASS

**Evidence (SKETCH.md:541-543):** §14.14 contains the forbidden-token enumeration as the subject of the prohibition rule. Correct usage. No other §14 LOCK names fantasy types.

### 3.4 PLAN.md A-bullets — behavioral language, not library types — PASS

**Evidence:** A1-A46 use behavioral / regex-grep terminology (`§1.1.17`, `Concurrent-by-construction`, `back-pressure`, `enrichment_ineligible`, `tenant_id`, `weighted-round-robin`, `output_mode`, `model_keypath`, etc.). A47 is the enumeration-as-forbidden-token bullet (correct usage — listing what is prohibited).

No fantasy types appear in A-bullets except as the prohibited-token enumeration in A47.

---

## 4. R4-prior absorption regression check (R3 + R4 absorptions intact)

### 4.1 SKETCH §13.18.b + §13.55.b sentinels present — PASS

**Evidence:**
- SKETCH.md:402 — `**§13.18.b** \`awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE '\[FUTURE §4\.1\.1.status\]'\` returns ≥1 ...`
- SKETCH.md:469 — `**§13.55.b** \`awk '/^### §7\.7/,/^## [89]\./' SPEC.md | grep -cE 'fail.{0,10}loud|unset.*fail|hard invariant'\` returns ≥1 (§14.13 LOCK — fail-loud-on-unset clause present in §7.7).`

Both R4-added sentinels present.

### 4.2 SKETCH §13.38 + §13.39 en-dash-accepting regex — PASS

**Evidence:**
- SKETCH.md:428 — `**§13.38** \`grep -cE '1[–-]256' SPEC.md\` returns ≥1 ... existing §3.1.3 convention uses en-dash`.
- SKETCH.md:429 — `**§13.39** \`grep -cE '1[–-]100' SPEC.md\` returns ≥1 ... accepts en-dash or ASCII hyphen`.

Character class `[–-]` accepts U+2013 en-dash OR U+002D ASCII hyphen.

### 4.3 SKETCH §13.41-§13.56 heading present with correct count — PASS

**Evidence (SKETCH.md:432):**

> ### §13.41-§13.56 — Section renumbering + internal cross-ref updates + new sentinels (R3 expanded; ~63 individual sentinels counting sub-letter variants)

Heading covers §13.41 through §13.56; sub-letter variants (§13.41.c, §13.41.d, §13.41.e, §13.41.f, §13.41.neg.a, §13.41.neg.b, §13.43.a, §13.43.b) push individual-sentinel count to ~63.

### 4.4 SKETCH §14.11-§14.13 LOCKs present — PASS

**Evidence:**
- SKETCH.md:529 — `### §14.11 No provider-coupled tier names in SPEC (B1 — kill tier abstraction)`
- SKETCH.md:533 — `### §14.12 Structured-output dispatch startup validation (B2)`
- SKETCH.md:537 — `### §14.13 \`models.<algo_id>\` fail-loud if unset (B3)`

All three R3-added LOCKs intact.

### 4.5 PLAN.md A28/A29 use en-dashes — PASS

**Evidence (PLAN.md:120-121):**

> - A28. Range `1–256` declared (for `concurrency_max`) with en-dash matching existing §3.1.3 style. (SKETCH §13.38; sentinel accepts en-dash or ASCII hyphen)
> - A29. Range `1–100` declared (for `dispatch_priority`) with en-dash matching existing §3.1.3 style. (SKETCH §13.39; sentinel accepts en-dash or ASCII hyphen)

Both A-bullets specify en-dashes; the literal range strings `1–256` and `1–100` contain U+2013 en-dashes.

### 4.6 OWNERSHIP_CONTRACT rows 76/77 pin to 5.7 + 5.6 (not "future ... drop") — PASS

**Evidence (OWNERSHIP_CONTRACT.md:76-77):**

Row 76 (`output_mode` field): pins to `**5.7** (SPEC §7.6 dispatcher behavior) + **5.6** (algorithm registry deep detail ...)`.
Row 77 (`models.<algo_id>` cascade keypath): pins to `**5.5** (cascade keypath family declaration + storage) + **5.6** (algorithm registry deep detail ...) + **5.7** (§7.7 resolution semantics + fail-loud rule)`.

Both rows pin to concrete drop IDs; no "future drop" placeholders.

### 4.7 PLAN.md step 6 annotated as R2-complete — PASS

**Evidence (PLAN.md:87):**

> 6. **[R2-complete; builder verifies no regression]** Tier-coupled prose strip from `POLYGLOT_GDD_DESIGN_NOTES.md` line ~1256 landed in R2 absorption commit. Builder takes NO action on the design-notes file; sentinel §13.56 ... verifies no regression introduced in SPEC additions.

Step 6 explicitly marked `[R2-complete; builder verifies no regression]`. Builder action scope is verification only, not new edit.

### 4.8 CLAUDE.md fantasy commitment line present — PASS

**Evidence (CLAUDE.md:156):**

> - **LLM abstraction**: `charm.land/fantasy` for ALL provider-agnostic LLM calls — chat, embeddings, streaming, structured-output (`ObjectCall` + `ObjectResult[T any]`), tool-calling (`Agent` + `NewAgentTool[TInput any]`). Hylla pins to dev's fork; canonical polyglot LLM abstraction layer. No direct OpenAI / Anthropic / Gemini SDK imports; no langchaingo / openai-go / sashabaranov/go-openai. Builder Phase 4 verifies current API surface via Context7 before authoring code.

CLAUDE.md tech stack line names `charm.land/fantasy` as the canonical LLM abstraction. The SKETCH §14.14 LOCK references this line as the legitimate home for library-type names.

---

## 5. SKETCH header version — `Status: R3` — PASS

**Evidence (SKETCH.md:1-3):**

> # DROP_5.7 — Concurrent-by-construction invariant + execution model + concurrency tuple sub-axes (SKETCH R3)
>
> **Status:** R3 — normative DISPATCHER LOCK behavioral-abstraction fix (CE-R4.1) + fantasy-name sentinel §13.57 + §14.14 LOCK (SUS-R4.1) (2026-05-14).

Header `Status: R3` reflects the substantive R5 content change (R2 → R3 bump consistent with absorbing a normative-text rewrite + new sentinel + new LOCK + new A-bullet).

---

## 6. Verdict synopsis

All R5 absorption items verified clean:

- **CE-R4.1 (DISPATCHER LOCK rewrite):** fantasy tokens removed from line 201; behavioral phrase `structured object-mode output support` substituted; LOCK semantics preserved.
- **SUS-R4.1 (no-fantasy-types sentinel + LOCK + A-bullet):** §13.57 sentinel + §14.14 LOCK + PLAN A47 all present and well-formed; regex excludes bare `Agent` per falsification recommendation.

Broad-sweep claim verified clean: fantasy tokens appear only in (a) non-normative §4.7 builder-note + evidence-cite lines (lines 199, 207), (b) sentinel enumeration §13.57, (c) LOCK enumeration §14.14, (d) PLAN A47 enumeration, (e) CLAUDE.md tech-stack line 156. No leakage into normative SPEC content.

R3 + R4 absorptions intact, no regression. SKETCH header `Status: R3` is current.

**Verdict: pass.**

---

## Hylla Feedback

N/A — action item touched non-Go files only (SKETCH.md, PLAN.md, OWNERSHIP_CONTRACT.md, CLAUDE.md). Hylla is Go-only and not in scope for plan-QA of markdown amendments.
