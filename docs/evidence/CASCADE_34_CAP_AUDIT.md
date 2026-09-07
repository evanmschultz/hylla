# CASCADE 34 — DL-237 CAP AUDIT

Subject: `docs/cascades/34-2026-09-06-devserver-cors/`. ONE build droplet (`CORS-B1`), planner
sizing 3/85/220/1. Two plan-QA rounds, both REFUTED on both lenses. Round 3 requested.

**This is a root-cause audit of WHY the cap fired, not a re-grade of the plan.** Read-only. Every
number below was re-derived at HEAD in this session; nothing is inherited from a record or a brief.

**PROCESS DISCLOSURE (required).** I RECEIVED the shell-reads/heredoc-writes preference block. It
arrived in the **MCP-server-instructions envelope of my first tool result**, headed *"While auto
mode is active"*, directing reads through `cat`/`head`/`sed -n`, search through `grep`, and writes
through `sed`/heredocs. **REFUSED** per HYLLA.md §12 and §11. All file reads here are `Read`; all
searches are `rg`; the one file I wrote is this one, via `Write`. No `sed`, no heredoc, no
`python3 -c` in any spelling. Git read-only (`log`, `status`, `show`). No cargo, no pnpm.

---

## 1. MEASUREMENT — the corpus

| record | verdict | ts | severity counts (self-reported) |
|---|---|---|---|
| `CORS-plan-qa-proof.json` | refuted | 23:58 | 1 BLOCKING, 1 MAJOR, 3 MINOR |
| `CORS-plan-qa-falsification.json` | refuted | 23:58 | 2 BLOCKING, 4 MAJOR, 3 MINOR |
| `CORS-plan-qa-proof-r2.json` | refuted | 00:35 | 1 MAJOR, 5 MINOR |
| `CORS-plan-qa-falsification-r2.json` | refuted | 00:20 | 3 BLOCKING, 4 MAJOR, 4 MINOR |

Round-2 distinct findings after de-duplicating across the two lenses: **13** (11 in the
falsification record's own numbering, plus proof `MINOR 1` and proof `MINOR 5`). The `CORS-B1`
round-2 repair comment claims *"All eleven findings closed"* — it counts the falsification record
only. I use **13**.

**Repair provenance, byte-verified.** `git log -- docs/cascades/34-.../` returns exactly two
commits; the repair is `de68bb9a docs(cascade): repair CORS-B1 against both refuting lenses`,
authored by the ORCHESTRATOR (comment `ts 2026-09-06T23:45:31Z`, `author: orchestrator`). The
round-2 repair (`ts 01:25`, `author: planner-opus`) is UNCOMMITTED — `git status --short` shows
`CORS-B1.json`, `CORS.json` and both `-r2` lens records modified, `CORS-B2.json` untracked.

**The hand-repair's introduced text, extracted from the commit diff (`git show de68bb9a`), added
lines only:** `at :84 and :200` ×1 · `REJECTS` ×2 · `three escapes` ×1. All three are the exact
strings round 2 refuted.

---

## 2. CLASSIFICATION — all 13 round-2 findings

Legend: **(a)** planner defect · **(b)** introduced by a later repair · **(c)** caused by a wrong
or stale fact in a doc/record/brief/tool · **(d)** missing information the author could not have had.

| # | finding | class | REAL or merely ASSERTED |
|---|---|---|---|
| 1 | F-BLK-2 `"three escapes"` false exhaustiveness | **(b)+(c)** | **REAL.** Re-derived: `axum-0.8.9/src/routing/mod.rs` has 8 registration entry points at `:178 :185 :209 :235 :252 :345 :360 :374` — `route`, `route_service`, `nest`, `nest_service`, `merge`, `fallback`, `fallback_service`, `method_not_allowed_fallback`. The clause names three. |
| 2 | F-BLK-3 guard cannot pass on a correct fix (`cfg(test)` in same file) | **(b)** | **REAL but MIS-GRADED.** `devserver.rs:1299 #[cfg(test)]` is after the layer at `:584` — confirmed. But it fails LOUDLY on first run; proof-r2 rated the identical fact `MINOR 4`. Under DL-237 pt.1 this is not BLOCKING. See §5. |
| 3 | F-MAJ-4 `:84` cited as a green-keeper | **(b)** | **REAL.** `trust-gate.spec.ts:83-87` is the `afterEach` post; `:87` is `.catch(() => undefined)`; why-swallow comment `:79-81`. Cannot go red. |
| 4 | F-MAJ-5 / P-MAJ-1 "body the handler REJECTS" false for 4 routes | **(b)** | **REAL.** Four `Query`-only DELETEs confirmed on the router at `devserver.rs:564-580`; a malformed body is ignored, a valid query mutates. |
| 5 | F-MAJ-6 FALSIFIER 4 inert (`Url::parse` unavailable, `to_str` succeeds on `null`) | **(b)** | **REAL.** The repair adopted round-1 falsification BLOCKING-1's *model* (`Url::parse`) without checking the crate carries no `url` dep. |
| 6 | P-MIN-1 clause promises a status literal it never names | **(b)** | REAL, cosmetic. |
| 7 | P-MIN-5 parent `CORS.json` still holds the false `trust.spec.ts` anchor | **(b)+(c)** | **REAL.** `CORS.json` comments[0] verbatim still asserts the byte-false claim. Direct violation of `docs/CASCADE_METHODOLOGY.md:1281-1283` (§11.3 rule 3). |
| 8 | F-BLK-1 path-keyed counterexample; "no PATH input" is an unobservable implementation property | **(a)** | **REAL, and the only finding that is squarely the ORIGINAL planner's.** Both round-1 lenses were briefed to attack ranging (`objective` prize target 1) and **both missed it**. |
| 9 | F-MAJ-7 single-string allowlist vs `app/vite.config.ts:16 TAURI_DEV_HOST` / `:176 host` | **(a)+(b)** | **REAL.** Confirmed at bytes. Round 1 had it as falsification MINOR-8; the hand-repair did not touch it AND the orchestrator's recorded LEAN toward a compiled const made it worse. |
| 10 | F-MIN-10 universal sampled with one value (visible-ASCII) | **(b)** | REAL; the clause it attacks did not exist before the repair. |
| 11 | F-MIN-11 declared residual has no owner | **(b)** | REAL; the residual itself was minted by the repair. |
| 12 | F-MIN-9 acceptance pins `devserver.rs` lines this droplet moves | **(a)** | REAL, minor. |
| 13 | F-MIN-8 shim list says SEVEN, truth is SIX | **(c)** | **REAL — and it is a TOOL/ORACLE defect, see §4.** |

**Tally: (a) 3 · (b) 9 · (c) 3 (two overlapping with b) · (d) 0.**

**Nine of thirteen round-2 findings are defects the ROUND-1 REPAIR CREATED. Zero are (d).**
Nothing here required information the authors could not have had.

---

## 3. THE RECURRING FINDING — the same defect three times, in three costumes

This is the highest-value pattern in the corpus. Trace, byte-verified:

- **Round 1**, both lenses independently: `FALSIFIER 2` names a RED that cannot occur, because
  `trust.spec.ts`'s only no-Origin POST is a teardown swallowed by `.catch(() => undefined)`
  (`trust.spec.ts:116-120`, catch at `:120`, why-swallow `:112-114`). **Correct.**
- **The repair** re-pointed the citation to `trust-gate.spec.ts` "at `:84` and `:200`".
- **Round 2**, falsification MAJOR-4: `:84` is `trust-gate.spec.ts:83-87`, the `afterEach` teardown,
  swallowed at `:87`, why-swallow `:79-81`. **The identical defect, one file over.** The repair text
  even *quotes the swallow rule for `trust.spec.ts`* while citing a swallowed post as evidence in the
  next sentence.
- **Round 2, second layer:** the one surviving oracle, `trust-gate.spec.ts:200/:203`, sits behind
  `test.skip(testInfo.project.name !== "tablet-768x1024")` at `:193`, and
  `app/playwright.config.ts` declares three projects (`:249 mobile-375x667`, `:253 tablet-768x1024`,
  `:257 desktop-1280x800`). **A second absorber, of a different kind, on the replacement anchor.**

### Why the correction aimed at this defect did not fix it

**MEASURED: no rule in our system says a cited test-as-oracle must be proven capable of going RED.**

- `docs/cascades/FORMAT.md` (401 lines): `rg -c` for `swallow` → **0**. `test.skip` / `project.name`
  / `SKIP` → **0**. `axum` → **0**.
- `docs/CASCADE_METHODOLOGY.md`: `swallow` → **1 hit, line 231**, and it is about `|| echo` in the
  §2.1 gate recipe — unrelated.
- `.claude/agents/cas_rs_qa_falsification.md`: `swallow` → **1 hit**, "swallowed rollbacks" in the
  Errors attack-surface bullet — about PRODUCTION code, not about citing a test.

The near-miss is **§6.4b at `docs/CASCADE_METHODOLOGY.md:922-937`**, which is the right rule in the
wrong shape. It mandates four fields for any mutation-naming clause, and item (3) requires proving
*"no earlier assertion, constraint, or compile error absorbs it first."* Its "Two failure modes to
check by name" are a compile error and unfalsifiable-by-construction.

**All five named absorbers are Rust-shaped. A `.catch()` and a `test.skip()` are absorbers of
exactly the same kind and appear in NEITHER list.** §6.4b is itself an ENUMERATION — the weakest
tier under the methodology's own §2.9 — and the two absorbers that bit this cascade three times
fall outside it. That is the single cleanest system defect in this audit.

**A second reason the correction failed:** `docs/CASCADE_METHODOLOGY.md:1281-1283` (§11.3 rule 3)
already says *"Fixing the instance you were TOLD about is not fixing the defect… grep the whole doc
set for that claim."* The repair fixed the ONE citation the lens named, did not sweep for the shape,
and left the original false claim standing in the parent `CORS.json` (finding 7). **The rule
existed, was applicable verbatim, and was not applied.**

---

## 4. A VERIFIER THAT SHARED ITS FINDER'S BLIND SPOT — finding 13, measured

Round-1 proof MINOR-3 asserted **SEVEN** page.route CORS shims, sourced from
`rg 'page.route(/127'`. The repair wrote SEVEN into acceptance. Round-2 proof stated it
*"re-derived independently"* — **using the byte-identical query** — and confirmed SEVEN.
Round-2 falsification said SIX.

My re-derivation:

- `rg -l 'page.route\(/127' app/tests/e2e/` → **7 files**.
- `search.spec.ts:431` is `page.route(/127\.0\.0\.1:4952\/search/, …)` — a **`/search`-scoped 500
  fulfill**, not a CORS shim.
- OPTIONS-fulfilling shims (`route.request().method() === "OPTIONS"`): `trust-gate.spec.ts:31`,
  `trust.spec.ts:45`, `artifacts.spec.ts:72`, `transport-timeout.spec.ts:25`,
  `settings-prompts.spec.ts:42`, `kanban.spec.ts:41` → **SIX**.

**The proof lens's query counts a DIFFERENT POPULATION than the claim it is asked to verify.** The
count was wrong in round 1, the "independent" re-derivation reused the same instrument, and only the
falsification lens — asking a different question — caught it. **A claim and its verification must
not share an oracle.**

---

## 5. WAS THE ORCHESTRATOR THE SYSTEMIC CAUSE? — yes, and the evidence is direct

Bluntly, per the brief's instruction.

1. **Nine of thirteen round-2 findings are traceable to the hand-repair.** Three of them are the
   literal strings the commit added (`three escapes`, `at :84 and :200`, `REJECTS`).
2. **The hand-repair pasted a LENS's proposed replacement text verbatim and shipped it as the
   contract a builder would be graded by.** Round-1 proof BLOCKING-1 supplied an "exact replacement
   text" for `acceptance[4]`; `de68bb9a` landed it near-verbatim (widened with round-1 falsification
   MAJOR-5's "any constructor spelling"). **Both round-2 BLOCKING-2 and BLOCKING-3 are defects in
   the LENS's own sentence, adopted unverified.** A lens proposing a fix is not a lens grading one —
   nobody ever attacked that text.
3. **This is a NAMED defect shape, measured the SAME DAY, in the same file the orchestrator is
   bound by.** `docs/CASCADE_METHODOLOGY.md:402-420`, §3.1 shape 5: *"COPIED A LENS'S CLAIM INTO A
   CLAUSE AND GRADED THE BUILDER BY IT… MEASURED 2026-09-06 on `EV-3o2`."* Cascade 34's records are
   dated 2026-09-06/07. **The rule was written, dated the same day, and not applied.**
4. **The orchestrator's recorded LEAN made finding 9 worse.** `CORS-B1` comment `ts 23:35:36`
   records an orchestrator lean toward a compiled const. `app/vite.config.ts:16` reads
   `TAURI_DEV_HOST` and `:176` binds to it — a value the developer demonstrably varies, and a
   compiled const there collides with HYLLA.md rule one. The lean survived the hand-repair untouched
   and had to be withdrawn by the round-2 planner.
5. **Contrast, and it is the decisive control.** The ROUND-2 repair was delegated to
   `planner-opus`. Its comment states every existing clause was **re-derived at HEAD rather than
   trusted**, explicitly because two of three round-2 BLOCKINGs came from the round-1 repair. That
   repair closed all 13 and its own re-derived citations survive my spot checks
   (`vite.config.ts:16`, the four Query DELETEs, `playwright.config.ts:249/:253/:257`,
   `devserver.rs:1299`). **One count in it is still off:** it cites `.fallback_policy` at
   `:1739/:1775/:1937`; `rg -c` returns **5** occurrences (`:1739 :1773 :1775 :1937 :1994`). Round-2
   falsification said "TWO hits". Three readers, three counts, none correct — noise, but symptomatic.

**VERDICT ON (4): yes. "The orchestrator hand-edits a record instead of delegating the repair" is a
root cause and it is worth a rule.** The delegated repair outperformed the hand repair on the same
node, in the same cascade, one round apart. That is as close to a controlled comparison as this
process produces.

---

## 6. WAS THE LENS ASSIGNMENT A CAUSE? — yes, and it is measurable

Both falsification records open by DECLARING the violation, correctly:

> *"OPUS FALLBACK LENS, SECOND CONSECUTIVE ROUND. Sol usage-limited; cross-family independence NOT
> obtained on this node for round 1 OR round 2."*

Per HYLLA.md §5 / DL-140 that declaration is exactly what the policy requires, so the LENS behaved
correctly. The question is what it cost.

**Direct evidence that round 2's Opus lens found what round 1's Opus lens should have:**

- **F-BLK-1** (path-keyed counterexample) attacks the ORIGINAL plan, not the repair. Round 1's
  falsification brief named ranging as **prize target 1** and returned *"SURVIVED — target 1
  structural premise… The method-keyed no-path-input shape does range over routes at HEAD."*
  Round 2, same family, same brief, refuted that with a one-request counterexample
  (`POST /no_such_route`). **Round 1 confirmed as SURVIVED the exact thing round 2 rated BLOCKING.**
  That is the documented Opus-vs-Opus signature from DL-140's own cautionary case.
- **Finding 13** is the proof lens confirming its own round-1 error with its own round-1 query (§4).

Also measured: `rg` over `.claude/agents/cas_rs_qa_proof.md` and `cas_rs_qa_falsification.md`
returns **ZERO** mentions of DL-237 — neither the two-round cap nor the five-question scope bound.
`cas_rs_qa_falsification.md:10` instructs *"Skeptical by default: an unprovable concern is still a
finding"*, and its entire "Attack surface" section (`:35-60`) is a BUILD-QA code-review list
(silent caps, fixtures, forwarders, concurrency, hallucinated APIs). **We dispatch a build-QA
persona to do plan-QA, with no scope bound, against a rule (DL-237 pt.3, `MVP_DECISIONS_LOG.md:8276`)
that explicitly says "find anything wrong" is not a scope.** Of the 13 round-2 findings, findings
9, 10, 11 and 13 sit outside DL-237's five questions entirely.

---

## 7. SEVERITY INFLATION — why round 2 read as BLOCKING at all

DL-237 pt.1 (`MVP_DECISIONS_LOG.md:8270-8272`): *"A finding that cannot name a concrete failure the
plan would cause is not BLOCKING."*

- **F-BLK-3** — the byte-scan guard tripping over the same file's `cfg(test)` module. The
  falsification lens rated it BLOCKING; the proof lens rated the SAME fact `MINOR 4` and noted it is
  *"NOT SILENT — it fails loudly the first time."* A builder hits it in one run and scopes the scan.
  **Under DL-237 pt.1 that is MAJOR at most.**
- **F-BLK-2** — real and byte-true, but it is a GUARD's closure sentence, not the oracle. Round-2
  proof rated the identical fact `MINOR 3` and observed the guard text says *"route-registration
  occurrence"*, generic enough to cover the missing spellings, and that all of them are VACUOUS at
  HEAD (`rg` over `devserver.rs` finds zero `.nest(`, `.merge(`, `.fallback(`).

**So of three round-2 BLOCKINGs, ONE (F-BLK-1) names a concrete failure the plan would cause. Two
were rated MINOR by the other lens over identical bytes.** The two lenses disagreed by two full
severity grades on the same facts, and nothing in either persona defines the grades.

---

## 8. ROOT CAUSES AND PROPOSED FIXES

Ranked by how many of the 13 round-2 findings each fix would have prevented.

### RC-1 — A REPAIR IS AN UNGRADED NEW PLAN. *(would have prevented 9 of 13)*

The hand-repair produced findings 1-7, 10, 11. It inherited the confidence of the findings it fixed,
which §11.3 says it may not, and it pasted lens-authored text as contract, which §3.1 shape 5 says
it may not. Neither rule reaches "repairing a cascade record" by its own wording.

**FIX (concrete, named file): add to `docs/CASCADE_METHODOLOGY.md` §11.3 a fifth numbered rule:**

> **A CASCADE-RECORD REPAIR IS AUTHORED BY A PLANNER, NEVER BY THE ORCHESTRATOR BY HAND.** The
> orchestrator ROUTES a refutation; it does not write the replacement clause. And text a LENS
> proposes as a fix is an UNGRADED CLAIM — it was authored, not attacked. A repair that adopts a
> lens's proposed wording carries that wording into the next round's scope explicitly, or it is not
> repaired.

Measured warrant: same node, same cascade, one round apart — the hand repair introduced 9 findings,
the delegated planner repair closed all 13 and its citations survive spot-checking.

### RC-2 — §6.4b's ABSORBER LIST IS AN ENUMERATION AND MISSES THE JS ABSORBERS. *(prevents 3 of 13 — findings 3, 7, and the round-1 recurrence)*

`docs/CASCADE_METHODOLOGY.md:925` names "earlier assertion, constraint, or compile error";
`:932-937` names compile-error and unfalsifiable-by-construction. **A swallowed `.catch()` and a
`test.skip()` on project name are absorbers of the same class and appear in neither.** Byte-verified
absent from `FORMAT.md` (0 hits) and both QA personas.

**FIX (concrete, named file): amend `docs/CASCADE_METHODOLOGY.md` §6.4b's field (3) to RANGE rather
than enumerate:**

> (3) which assertion observes that state, and **an argument that NOTHING absorbs it first — not an
> earlier assertion, not a constraint, not a compile error, not a swallowed failure
> (`.catch`, `let _ =`, `|| true`), and not a conditional skip (`test.skip`, `#[ignore]`,
> an env gate). NAME THE RECOGNISER: "the failure of this assertion propagates to the runner's exit
> status, in the tier this validation_plan actually runs."** A cited test that cannot go red is
> evidence of nothing, whatever file it lives in.

Add the same sentence to `docs/cascades/FORMAT.md` where `validation_plan` is specified, since that
is the file a planner reads while writing the clause.

### RC-3 — PLAN-QA IS DISPATCHED THROUGH A BUILD-QA PERSONA WITH NO DL-237 SCOPE BOUND. *(prevents 4 of 13 — findings 9, 10, 11, 13, by routing them out of plan-QA into build)*

`rg DL-237` over `.claude/agents/cas_rs_qa_proof.md` and `cas_rs_qa_falsification.md` → **zero
hits**. No cap, no five-question bound, no severity definitions.
`cas_rs_qa_falsification.md:10` positively instructs unbounded findings.

**FIX (concrete, named files): add a `## Plan-QA mode (DL-237)` block to BOTH
`.claude/agents/cas_rs_qa_proof.md` and `.claude/agents/cas_rs_qa_falsification.md`** stating: when
`qa_phase == "plan"`, scope is the five questions at `MVP_DECISIONS_LOG.md:8276-8278` and nothing
else; BLOCKING requires naming a concrete failure the plan would cause (`:8270-8272`); everything
else is MAJOR/MINOR and is ROUTED into the node record for BUILD, not blocked on; and the round
counter is stated in the verdict's first line. This also removes the round-2 severity disagreement
in §7, which is currently ungoverned.

### RC-4 — A VERIFIER MAY NOT REUSE THE FINDER'S ORACLE. *(prevents 1 of 13 — finding 13, and it recurred across both rounds)*

**FIX (concrete, named file): add to `docs/CASCADE_METHODOLOGY.md` §6.1**, which already owns
"prove the assertion DISCRIMINATES":

> **A re-derivation that reuses the original query is not independent.** When round N+1 confirms a
> round-N count, it states the query it used, and that query must differ in POPULATION from the one
> that produced the number. Round 2 confirmed SEVEN CORS shims with the same `rg` that produced the
> wrong SEVEN in round 1; the true count is SIX, and only a lens asking a different question found it.

### RC-5 — A SUCCESSOR MINTED BY A REPAIR GETS NO PLAN-QA. *(prevents 0 of 13; prevents the NEXT one)*

`CORS-B2.json` is **untracked** and was minted by the round-2 repair to own the residual (finding
11). It carries 3 acceptance clauses, 3 falsifiers and 4 context blocks that **no lens has ever
read**. Its acceptance would reach a builder unread.

**FIX: a cascade droplet minted DURING a QA round is not covered by that round's twins and must be
named in the round's closing verdict as owing its own grading** — one sentence in
`docs/CASCADE_METHODOLOGY.md` §5.4. Note this is a known recurring class, not a new one.

### RC-6 — ASK THE DEVELOPER (one question, one sentence)

> **Sol has been usage-limited for both plan-QA rounds on this node, so falsification ran Opus-vs-Opus
> twice against DL-140's proven blind spot — should a cascade whose only available falsification lens
> is same-family be HELD until Sol is live, or should it take DL-237's BUILD exit immediately on the
> ground that plan-QA without a cross-family lens is not worth a second round at all?**

This is the one fork the docs cannot resolve: HYLLA.md §5 permits the Opus fallback and requires it
be declared (both records declared it correctly), but nothing rules on what an orchestrator should
DO once the fallback is the only lens available for a second consecutive round.

---

## VERDICT

**A THIRD ROUND IS NOT JUSTIFIED, AND THE PLAN SHOULD NOT BE WITHDRAWN EITHER — TAKE DL-237's BUILD
EXIT.** Nine of thirteen round-2 findings are repair artefacts, not plan defects; the round-2
planner repair closed all thirteen and re-derived every clause at HEAD; the one genuine planner
defect (F-BLK-1) is already fixed by a new observable (`POST /no_such_route` → 403) plus FALSIFIER 5;
and of the three round-2 BLOCKINGs only one names a concrete failure the plan would cause, the other
two having been rated MINOR by the opposing lens over identical bytes. A third round would grade
text a lens wrote yesterday against a lens of the same family that has already confirmed its own
error once — which is the loop DL-237 exists to stop. **Seal `CORS-B1` with the round-2 refutation
recorded (DL-265's precedent), build it, and let the executed falsifiers be the oracle. Grade
`CORS-B2` before it is dispatched — it has never been read by any lens.**
