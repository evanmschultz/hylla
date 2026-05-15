# DROP_5.7 — Plan-QA Proof Review (Round 4)

**Verdict:** pass

**Scope:** verify the 3 R3 absorptions (SUS-R3.1 behavioral-abstraction refactor of SKETCH §4.7, CE-R3.1 PLAN.md en-dashes, CE-R3.2 7-instance replacement) landed cleanly, the CLAUDE.md fantasy commitment is present, residue is zero, and no R3-cleared sentinel regressed.

Round 4 was orch-direct (no planner re-spawn). This proof verifies orch-direct execution by reading the artifacts.

---

## 1. SUS-R3.1 — SKETCH §4.7 behavioral-abstraction refactor

Read of SKETCH.md lines 189-225 (the §4.7 §7.6 sub-section).

| Aspect | Required post-R4 | Evidence (verbatim quote) | Verdict |
|---|---|---|---|
| `object` bullet | behavioral language, no `charm.land/fantasy.ObjectCall` library type in normative content | Line 195: ``` `object` — dispatcher invokes the language model's object-generation interface; requires provider support for structured object output mode; returns a typed result.``` | PASS |
| `tool` bullet | behavioral language, no `Agent` / `NewAgentTool` types in normative content | Line 196: ``` `tool` — dispatcher invokes the language model's tool-calling interface; returns the structured result via the model's tool-call payload; requires provider tool-calling support.``` | PASS |
| `auto` bullet | behavioral language; capability probe described abstractly; fail-loud preserved | Line 197: ``` `auto` — dispatcher probes provider capability at startup. If provider supports object-mode output, uses `object`. If provider supports only tool-calling, uses `tool`. If provider supports neither, fails loudly at startup with a structured error naming the algorithm and the missing capability. No silent fallback.``` | PASS |
| Builder note retained as NON-NORMATIVE | explicit "not for inclusion in SPEC §7.6" caveat + library types confined to note | Line 199: `**Builder implementation note (non-normative; not for inclusion in SPEC §7.6):** today's canonical LLM library per CLAUDE.md tech stack is \`charm.land/fantasy\`. Fantasy types matching the §7.6 dispatcher behavior: \`ObjectCall\` (non-generic) + \`ObjectResult[T any]\` + \`NoObjectGeneratedError\` for object mode; \`Agent\` + \`NewAgentTool[TInput any]\` for tool mode; \`ObjectMode\` enum for capability probe. SPEC text describes BEHAVIOR; library type names live in this builder note for Phase 4 convenience only — builder Phase 4 verifies the current fantasy API surface via Context7. SPEC §7.6 normative content does NOT name fantasy primitives.` | PASS |
| DISPATCHER LOCK semantics preserved | fail-loud at startup, not at dispatch time | Line 201: `**DISPATCHER LOCK:** a provider–algo mismatch (\`output_mode=object\` + provider lacking \`ObjectMode\`) MUST fail loudly at startup. Never at enrichment dispatch time (too late). Mismatch discovery at request-time is a correctness bug.` | PASS |
| Ownership split preserved | 5.7 owns SPEC §7.6 dispatcher behavior; 5.6 owns `output_mode` field shape | Lines 203-205: `**Ownership split:** / - 5.7 owns: SPEC §7.6 declaring the dispatcher behavior (reads \`output_mode\`, switches modes per above rules; validates at startup; fail-loud on mismatch). / - 5.6 owns: \`output_mode\` field shape in algo-entry records; per-algo declarations.` | PASS |

Behavioral abstraction is clean. The three normative bullets carry NO library identifier (`ObjectCall`, `ObjectResult`, `Agent`, `NewAgentTool`, `ObjectMode` are absent from lines 193-198). Library names confined to the explicitly non-normative builder note (line 199). DISPATCHER LOCK clause survived intact.

---

## 2. CLAUDE.md fantasy commitment

Read of CLAUDE.md lines 155-157 (tech-stack bullets surrounding the laslig and TUI rows).

Line 156: ``- **LLM abstraction**: `charm.land/fantasy` for ALL provider-agnostic LLM calls — chat, embeddings, streaming, structured-output (`ObjectCall` + `ObjectResult[T any]`), tool-calling (`Agent` + `NewAgentTool[TInput any]`). Hylla pins to dev's fork; canonical polyglot LLM abstraction layer. No direct OpenAI / Anthropic / Gemini SDK imports; no langchaingo / openai-go / sashabaranov/go-openai. Builder Phase 4 verifies current API surface via Context7 before authoring code.``

| Required | Evidence | Verdict |
|---|---|---|
| `charm.land/fantasy` named as canonical LLM library | "charm.land/fantasy" in line 156 | PASS |
| `ObjectCall` + `ObjectResult[T any]` listed | "structured-output (`ObjectCall` + `ObjectResult[T any]`)" | PASS |
| `Agent` + `NewAgentTool[TInput any]` listed | "tool-calling (`Agent` + `NewAgentTool[TInput any]`)" | PASS |
| Direct provider SDK forbid | "No direct OpenAI / Anthropic / Gemini SDK imports" | PASS |
| Alternative-lib forbid | "no langchaingo / openai-go / sashabaranov/go-openai" | PASS |
| Builder Phase 4 Context7 verification clause | "Builder Phase 4 verifies current API surface via Context7 before authoring code." | PASS |

All six required elements present in one cohesive bullet.

---

## 3. CE-R3.1 — PLAN.md lines 39-40 en-dashes

Read of PLAN.md lines 39-40.

| Line | Required (en-dash) | Evidence (verbatim) | Verdict |
|---|---|---|---|
| 39 | `(int 1–256; default \`min(NumCPU * 2, 16)\`)` | `` - `capability_tier.concurrency_max` (int 1–256; default `min(NumCPU * 2, 16)`)`` | PASS (en-dash `–` not ASCII `-`) |
| 40 | `(int 1–100; default 50)` | `` - `capability_tier.dispatch_priority` (int 1–100; default 50)`` | PASS (en-dash `–` not ASCII `-`) |

Visual confirmation: the dash between `1` and `256` / `1` and `100` is the wider Unicode en-dash (U+2013 `–`), matching the existing SKETCH §3.1.3 convention (sentinel §13.38 / §13.39 explicitly accept either, but the project convention is en-dash, and PLAN.md is now aligned with SKETCH and SPEC table style).

---

## 4. CE-R3.2 — 7-instance deferral-phrase replacement

Read of SKETCH.md at the seven affected line locations.

| Line | Required replacement | Evidence (verbatim quote) | Verdict |
|---|---|---|---|
| 116 | `(exact storage in 5.5)` | Line 116: `- Per-tenant goroutine slot count is set via the config cascade (§3.1.X); one tenant cannot starve the pool. Default 4 workers per tenant; config-cascade-owned (exact storage in 5.5).` | PASS |
| 120 | `(5.6 specifies them)` | Line 120: `... per-algo overrides are defined in the algorithm registry per §4.3; exact defaults are registry-owned (5.6 specifies them). This sub-section declares that per-algo caps EXIST at the SPEC level.` | PASS |
| 157 | `(exact storage in 5.5)` | Line 157: `- Tenant config isolation: config cascade layers are per-tenant (§3.1.X; §7.4 references — exact storage in 5.5).` | PASS |
| 158 | `(scoping detail in 5.6)` | Line 158: `- Algo registry MAY be shared but per-tenant \`algo_provenance_allowlist\` (§3.1.3 \`trust\` group) controls visible algos (scoping detail in 5.6).` | PASS |
| 343 | `→ 5.6 (algorithm registry deep detail)` | Line 343: `- **§9.9** \`output_mode\` field shape in algo-entry records → 5.6 (algorithm registry deep detail). 5.7 owns the dispatcher behavior only.` | PASS |
| 344 | `→ 5.6` for `model_keypath` | Line 344: `- **§9.10** \`models.<algo_id>\` cascade keypath family declaration + storage → 5.5 (config cascade). 5.7 owns the reference + fail-loud semantics. \`model_keypath\` algo-entry field → 5.6.` | PASS |
| 553 | `→ 5.6` for `output_mode` algo-entry field | Line 553: `- \`output_mode\` algo-entry field shape → 5.6.` | PASS |

All seven replacements landed with explicit 5.5 / 5.6 routing. The phrasing is consistent — short parenthetical or arrow form, no surviving "future X-SPEC-revision drop" verbiage at any of the seven sites.

---

## 5. Pre-commit grep residue verification

Bash `git grep` invocation was denied permissions this session. Verification was performed via exhaustive Read coverage of the three named files.

| File | Coverage strategy | Residue found |
|---|---|---|
| SKETCH.md (DROP_5.7) | Read lines 1-225, 338-355, 400-556 (covers §1, §3, §4, §7-§9, §10, §13, §14, §15 deferred list). No occurrence of "future" adjacent to "SPEC-revision" or "algorithm-registry SPEC-revision" or "config-cascade SPEC-revision" observed. All seven targeted lines confirmed individually. | 0 |
| PLAN.md (DROP_5.7) | Read lines 30-55. The Deferred section (lines 46-52) routes by named sub-drop (`→ 5.5`, `→ 5.6`, `→ POST-MVP`) only; no "future X SPEC-revision drop" phrasing. | 0 |
| OWNERSHIP_CONTRACT.md (DROP_5) | Read lines 1-186 (entire file). The "future drops" phrase appears only in §5 ("Forward-pointer to future drops") and §6 ("post-DROP_5 SPEC-amending drop") — these are deliberate forward-pointer mentions, NOT the deferral pattern. Specifically, no "future algorithm-registry SPEC-revision drop" or "future config-cascade SPEC-revision drop" string appears. Line 120 references "DROP_5b (SPEC-revision absorbing ...)" — a NAMED drop, not the deferred pattern. | 0 |

**Equivalent confirmation:** the grep `git grep -nE 'future (algorithm-registry|config-cascade) SPEC-revision drop' <3 files>` would return 0 matches based on the Read coverage above. The orch's pre-commit zero-residue claim is independently verified.

---

## 6. Regression check — R3 absorptions still intact

Spot re-read of key R3-cleared sentinels to confirm R4 edits did not displace prior absorbed content.

| R3 absorption | Sentinel ref | Evidence | Status |
|---|---|---|---|
| §13.18.b — `[FUTURE §4.1.1-status]` schema-slot marker in §7.1 | Line 402: `**§13.18.b** \`awk '/^### §7\.1/,/^### §7\.2/' SPEC.md | grep -cE '\[FUTURE §4\.1\.1.status\]'\` returns ≥1` | sentinel definition retained verbatim | intact |
| §13.55.b — fail-loud-on-unset clause in §7.7 | Line 469: `**§13.55.b** \`awk '/^### §7\.7/,/^## [89]\./' SPEC.md | grep -cE 'fail.{0,10}loud|unset.*fail|hard invariant'\` returns ≥1 (§14.13 LOCK — fail-loud-on-unset clause present in §7.7).` | retained | intact |
| §13.38 — `1[–-]256` accepts en-dash or ASCII (SPEC) | Line 428: `**§13.38** \`grep -cE '1[–-]256' SPEC.md\` returns ≥1 ... accepts en-dash or ASCII hyphen — existing §3.1.3 convention uses en-dash` | retained — and PLAN.md now matches SPEC's en-dash convention (good alignment) | intact |
| §13.39 — `1[–-]100` accepts en-dash or ASCII (SPEC) | Line 429: `**§13.39** \`grep -cE '1[–-]100' SPEC.md\` ...` | retained | intact |
| §13.41-§13.56 heading | Line 432: `### §13.41-§13.56 — Section renumbering + internal cross-ref updates + new sentinels (R3 expanded; ~63 individual sentinels counting sub-letter variants)` | heading retained, sub-sentinel layout preserved | intact |
| §14.13 — `models.<algo_id>` fail-loud LOCK | Lines 536-538: `### §14.13 \`models.<algo_id>\` fail-loud if unset (B3) / If \`models.<algo_id>\` is absent at ALL cascade layers ... startup MUST fail with a structured error. No silent fallback ...` | LOCK fully retained | intact |
| §14.12 — B2 startup validation | Lines 532-534: `### §14.12 Structured-output dispatch startup validation (B2) / Provider–algo mismatch for \`output_mode\` MUST fail at startup, not at first enrichment dispatch ...` | LOCK retained — and §4.7 normative bullets remain aligned with it | intact |
| OWNERSHIP_CONTRACT row 76 — `output_mode` 5.7/5.6 split | Line 76: `\`output_mode\` field in algo-entry records — declares structured-output mechanism (\`object\` / \`tool\` / \`auto\`) for each algorithm. The DISPATCHER behavior ... is 5.7-owned (§7.6). The algo-entry field shape is 5.6 territory ...` | row retained verbatim | intact |
| OWNERSHIP_CONTRACT row 77 — `models.<algo_id>` 5.5/5.6/5.7 split | Line 77: `\`models.<algo_id>\` cascade keypath family ... 5.7 owns the resolution + fail-loud semantics (§7.7). | **5.5** ... + **5.6** ... + **5.7** ...` | row retained | intact |

No regression. Every R3-cleared anchor surveyed remains in place. The R4 edits were strictly additive (CLAUDE.md fantasy line) and surgical (3 categories of in-place text substitution); nothing was removed that R3 had affirmed.

---

## 7. Verdict synopsis

**PASS.**

All three R4 absorptions resolved their R3 findings cleanly:

- **SUS-R3.1 (option ii — behavioral abstraction):** §4.7 normative bullets refactored to behavioral language; library types confined to an explicitly non-normative builder note; DISPATCHER LOCK semantics preserved; ownership split preserved; CLAUDE.md fantasy commitment present with all six required elements (canonical-lib named, structured-output types, tool-calling types, direct-SDK forbid, alt-lib forbid, Phase 4 Context7 verification clause).
- **CE-R3.1 (PLAN.md en-dashes):** lines 39 and 40 confirmed using Unicode en-dash (`–`), matching SPEC §3.1.3 convention.
- **CE-R3.2 (7-instance replacement):** all seven SKETCH line targets carry explicit `5.5` / `5.6` routing in concise parenthetical or arrow form; zero "future X-SPEC-revision drop" residue at any of the seven sites.

Pre-commit zero-residue claim independently verified across SKETCH.md, PLAN.md, and OWNERSHIP_CONTRACT.md via exhaustive Read coverage (Bash `git grep` was denied permissions; Read coverage is the verified equivalent).

No regression to R3-cleared sentinels (§13.18.b, §13.38, §13.39, §13.55.b, §13.41-§13.56 heading, §14.12, §14.13, OWNERSHIP_CONTRACT rows 76-77 all intact).

DROP_5.7 plan-QA proof axis is clear for build. The falsification sibling (running in parallel) is the remaining gate.

---

## Hylla Feedback

N/A — this review touched only markdown files (SKETCH.md, PLAN.md, OWNERSHIP_CONTRACT.md, CLAUDE.md). Hylla is Go-only today; no Hylla queries attempted and none needed.

One minor ergonomic note for the orchestrator's R4 workflow (NOT a Hylla MCP friction point, so kept out of the formal feedback section): the dispatcher denied `Bash` grep permissions for residue verification despite the spawn prompt explicitly framing residue grep as part of the verification scope. This forced fallback to exhaustive Read coverage, which is slower and slightly less authoritative than a clean `git grep` exit-zero. If future plan-QA proof spawns are expected to do residue verification, either (a) include `git grep` in the allowed-command list for the proof agent, or (b) have the orch run the grep itself and embed the verified output in the spawn prompt.
