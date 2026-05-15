# DROP_5.7 — Builder QA Falsification

Append a `## Droplet N.M — Round K` section per build-QA attack pass.

## Droplet 5.7.1 — Round 1

**Verdict:** fail (1 confirmed counterexample — narrow-scope-fix-pass renumber miss on `SPEC.md:52`)

**Attacker:** `go-qa-falsification-agent` (opus, cold-read on builder commit `f0e5e2d`)

**Attack scope:** R5-broad-sweep mandate per spawn prompt — 14 attack vectors enumerated, all run; SKETCH §13.1-§13.57 sentinel battery executed via `rg` against current SPEC.md + `git diff f0e5e2d~1..f0e5e2d -- SPEC.md` captured to `/tmp/spec_drop_5_7_diff.txt`.

### Attack-vector matrix

| # | Vector | Status | Notes |
|---|---|---|---|
| 1 | Renumber-sweep completeness (SKETCH §7 table) | **mitigated for table rows; one off-table CE** | Every line explicitly listed in SKETCH §7 table (17, 52, 185, 343, 590, 689, 827, 857, 873, 1158, 1169, 1302-1305, 1320, 1324, 1328-1340, 1344) verified renumbered correctly. CE-R1.1 below catches an unlisted same-line co-occurrence on line 52. |
| 2 | Sub-section header renumbers (§8.1-§8.5, §9.1-§9.6, §10.1-§10.4, §11.1-§11.12, §12.1-§12.13) | mitigated | `rg '^### [0-9]'` confirms all sub-section headers shifted correctly. Including `§12.1` through `§12.13` Deferred-body sub-section anchors. |
| 3 | §1.1.17 verbatim mismatch (SKETCH §3.2) | mitigated | SPEC.md:31 matches SKETCH §3.2 verbatim including all 6 falsification clauses (a)-(f), prohibition on locks across LLM/DB/network, forward-ref to §7. |
| 4 | §7.6 fantasy-library leakage (§13.57) | mitigated | `rg -nE '^\+.*\b(ObjectCall|ObjectMode|ObjectResult|NoObjectGeneratedError|NewAgentTool|fantasy)\b'` against diff returns 0. SPEC §7.6 uses behavioral abstraction only. §14.14 LOCK honored. |
| 5 | §7.3 anthropic-tier leakage (§13.56) | mitigated | `rg -niE '^\+.*(haiku\|sonnet\|opus\|cheap.{0,10}model\|expensive.{0,10}model\|model.class\|tier.class)'` against diff returns 0. SPEC §7.3 references `models.dm_llm` cascade keypath only (no provider tier names). |
| 6 | §13.46 bare workflow-version tokens | mitigated | `rg -nE '^\+.*[^§\d]\b5\.[1-7]\b'` against diff returns 0. Builder replaced bare `5.5`/`5.6` references with "a future config-cascade SPEC-revision drop" / "a future algo-registry SPEC-revision drop" prose. Verified at SPEC.md:1119, 1123, 1158, 1159, 1167, 1188, 1198, 1202, 1213, 1214. Builder bias suspected (worklog line 11 self-disclosure) — verified not regression. |
| 7 | `enrichment_ineligible` + `[FUTURE §4.1.1-status]` bracket-marker (§13.18, §13.18.b) | mitigated | `enrichment_ineligible` present at SPEC.md:1093, 1098. `[FUTURE §4.1.1-status]` (exact bracket-marker form, no drift) present at SPEC.md:1093. |
| 8 | Fail-loud rules in §7.2 + §7.6 + §7.7 | mitigated | §7.2:1115 has `min(NumCPU * 4, 64)` ceiling + WARNING-log-on-ceiling-hit ("structured WARNING-level log entry is emitted at startup"). §7.6:1196 has "MUST fail loudly at startup. Never at enrichment dispatch time (too late)". §7.7:1209 has "startup MUST fail with a structured error... No silent fallback to any default model. This is a hard invariant." |
| 9 | §3.1.3 table 3-row insertion correctness | mitigated | SPEC.md:233 (scope_binding.tenant_id), 242 (capability_tier.concurrency_max — en-dash `1–256` + default `min(NumCPU * 2, 16)`), 243 (capability_tier.dispatch_priority — en-dash `1–100` + default `50`). All 3 rows in the table block (not in prose). |
| 10 | §6.3 bracket-marker resolution + leave §4.11/§4.14/§6.7 markers intact | mitigated | SPEC.md:830 §6.3 boundary sentence: `per §1.1.17 and §7` (bracket-marker resolved). §4.11 marker still at SPEC.md:508 (`[FUTURE §1.1.17]` / `[FUTURE §7]`), §4.14 at SPEC.md:572, §6.7 at SPEC.md:990 — all 3 intact per SKETCH §9.6 / §14.8 scope. |
| 11 | Old §1.1.17 stub text gone (§13.9) | mitigated | `rg 'Bottom-up cascade ORDER is structurally observed' SPEC.md` returns 0. |
| 12 | Broad-sweep concept attacks beyond SKETCH §7 table | **CONFIRMED CE-R1.1** | Found one off-table same-line co-occurrence at SPEC.md:52 that SKETCH §7 table didn't enumerate (only listed the first `§8` ref on the line, not the second). See CE-R1.1 below. |
| 13 | Builder-bias regression on `5.5`/`5.6` replacement | refuted | Builder worklog line 11 self-disclosed replacing bare drop-numbers with "a future ... drop" prose. Sentinel §13.46 verified clean (vector 6 above). Pattern matches SKETCH author intent (SKETCH §4.4, §4.5, §4.6, §4.7, §4.8 all use the same "future ... drop" framing). Not a CE. |
| 14 | References renumber §12 → §13 (CE-R3.2 historical) | mitigated | SPEC.md:1479 `## 13. References` present. SPEC.md:1459 `## 12. Deferred / out-of-scope` present. `^## 12\. References` returns 0. |

### Counterexamples

#### CE-R1.1 — `SPEC.md:52` retains stale `§8` ref where renumber should have shifted to `§9` (CONFIRMED — narrow-scope-fix-pass miss)

**Severity:** medium (semantic; non-blocking for §7 Execution Model insertion but is a renumber-sweep audit failure that the very-discipline-this-drop-was-supposed-to-prove-out caught)

**Verbatim violating text** (SPEC.md:52):

> Build-order sequencing per dev (one of multiple valid framings — see §9): Swift app first (`stil-swift`), Wails desktop + bubbletea TUI roughly parallel (FE skeleton starts ASAP per dev direction 2026-05-12 / design notes Part XVI; lykta-styled bubbletea per `hylla-architecture.md §1.1` + `§2.2`), then hosted web. Architectural primary-UI identity per `hylla-architecture.md §1.1` + `hylla-project.md:146`: Wails desktop (formerly designated Electron — superseded by Wails per design notes Part XVI) is the primary UI for non-developer reach. **Both framings carry forward to §8.**

Pre-5.7 (git `f0e5e2d~1:SPEC.md` line 52) contained TWO `§8` references on the same line:

1. `(one of multiple valid framings — see §8)` — listed in SKETCH §7 inbound-ref table line 299 → renumbered to `see §9`. CORRECT.
2. `Both framings carry forward to §8.` — NOT listed in SKETCH §7 inbound-ref table → builder followed the table literally → renumber MISSED. Now points at §8 "Quality bars" instead of §9 "Consumer contracts".

**Semantic verification of the intended target:** the sentence enumerates two consumer-roadmap framings (build-order + architectural-primary-UI), both of which are detailed in the "Consumer contracts" section (post-5.7 §9, was §8 pre-5.7). "Quality bars" (post-5.7 §8) has no Wails / TUI / Swift / Tillsyn consumer detail — semantic match for `Consumer contracts` only. Reference should be `§9`.

**Root cause:** builder treated the SKETCH §7 inbound-ref table as exhaustive when it was illustrative. SKETCH explicitly says (line 293): *"the builder must search SPEC.md for all occurrences of `§7`, `§8`, `§9`, `§10`, `§11`, `§12` (as SPEC section references — NOT sub-section refs within the new §7 itself, such as `§7.1`, `§7.2`) and update to new numbers."* Builder followed the enumerated table rows but did not do the full-sweep. This is the exact narrow-scope-fix-pass failure mode the spawn prompt flagged.

**Repro:**

```
rg -nE '§8\.' /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/SPEC.md | head
rg -nE 'carry forward to §[0-9]' /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/SPEC.md
```

Compare against pre-5.7 (`git show f0e5e2d~1:SPEC.md | rg '^52:'`) and SKETCH §7 inbound-ref table (workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md:296-315) — line 52 second `§8` occurrence absent from table.

**Resolution route:** orch-direct one-line edit. `Both framings carry forward to §8.` → `Both framings carry forward to §9.` Trivial; does not require builder R2 spawn. Recommend orch handle in fix-pass commit and append CLOSEOUT.md.

### Suspected counterexamples (block-not-invent buffer)

#### SUS-R1.1 — `SPEC.md:441` `(§8.4 lighter-touch)` semantic-stability question (NOT a 5.7-introduced bug)

**Status:** NOT a CE for 5.7. Pre-existing pre-5.7 ref. Documented for orch's wider stale-ref triage.

**Pre-5.7 state:** `git show f0e5e2d~1:SPEC.md:438` already contained `(§8.4 lighter-touch)`. Pre-5.7 §8.4 was "Tillsyn (orchestrator-side stdio-MCP-consumer)" — semantically wrong target for an algorithm-registry "lighter-touch" framing.

**Post-5.7 state:** `SPEC.md:441` unchanged; `(§8.4 lighter-touch)` now points at §8.4 "Concurrency" — semantically PLAUSIBLE target (algorithm registry being lighter-touch about concurrency rules). Accidentally landed correct via the renumber.

**Routing:** orch should flag for dev clarification. If dev confirms `(§8.4 lighter-touch)` was always meant to reference Concurrency, no fix needed (5.7's renumber accidentally fixed a pre-existing bug). If dev says the intent was different, fix in a separate non-5.7 PR.

#### SUS-R1.2 — `SPEC.md:1291` `hylla-architecture.md §1.1 + §9.1` — unchanged through 5.7

**Status:** NOT a CE. The `§9.1` token here is preceded by an inline `hylla-architecture.md` external-doc citation; reading the syntax as `per <ext-doc> §1.1 + <ext-doc> §9.1` makes both refs external. Number unchanged because the renumber-sweep correctly treated it as external.

**Routing:** no action.

### R5-broad-sweep concept-sweep summary

- **§7 sub-section structure** (7 sub-sections §7.1-§7.7): all present, correctly headed, correctly ordered (SPEC.md:1091, 1109, 1132, 1150, 1169, 1186, 1200).
- **§1.1.17 verbatim text** (SKETCH §3.2): present at SPEC.md:31, character-for-character match including all 6 falsification clauses (a)-(f) and forward-ref to §7.
- **§3.1.3 table 3 rows**: present at SPEC.md:233, 242, 243. En-dashes verified (`1–256`, `1–100`). Defaults verified.
- **Section renumber top-level**: all 6 sections shifted (§7→§8 Quality bars, §8→§9 Consumer contracts, §9→§10 Cloud+auth, §10→§11 Migration, §11→§12 Deferred, §12→§13 References). All 6 positive sentinels (§13.41, §13.42, §13.41.c, §13.41.d, §13.41.e, §13.41.f) and both negative sentinels (§13.41.neg.a, §13.41.neg.b) PASS.
- **Sub-section renumber sweep**: §8.1-§8.5 (Quality bars), §9.1-§9.6 (Consumer contracts), §10.1-§10.4 (Cloud auth), §11.1-§11.12 (Migration), §12.1-§12.13 (Deferred) all renumbered.
- **Inbound cross-ref sweep**: all 18 enumerated SKETCH §7 table rows verified renumbered correctly via direct Read of post-5.7 SPEC.md. **One unlisted same-line co-occurrence missed (CE-R1.1).**
- **Bracket-marker discipline**: §6.3 resolved (no `[FUTURE §7]` in 6.3 body). §4.11 (SPEC.md:508), §4.14 (SPEC.md:572), §6.7 (SPEC.md:990) retain `[FUTURE §1.1.17]` and `[FUTURE §7]` per DROP_5b deferral. §7.1 has `[FUTURE §4.1.1-status]` (SPEC.md:1093) per §14.2 schema-slot dependency LOCK.
- **No-drop-ID / no-tier / no-v2 / no-fantasy negative sentinels** (§13.45, §13.46, §13.47, §13.56, §13.57): all 5 PASS (zero matches in `git diff f0e5e2d~1..f0e5e2d -- SPEC.md`).

### Builder self-report cross-check

Worklog (BUILDER_WORKLOG.md:5-83) claims 54/54 A-bullets PASS. Independent verification confirms **53/54 A-bullets pass; A-bullet implicit-coverage gap on line 52 second `§8` co-occurrence** (not in SKETCH §13 sentinel battery; revealed by R5-broad-sweep beyond-table sweep). Builder did NOT lie about the 54 enumerated sentinels — those all pass — but the sentinel battery itself was incomplete relative to the renumber-sweep discipline SKETCH §7 mandated in prose.

### Recommendations

1. **Orch-direct fix-pass:** edit SPEC.md:52 — `Both framings carry forward to §8.` → `Both framings carry forward to §9.` Single-line touch; no builder R2 spawn needed.
2. **Routed observation (REFINEMENTS.md candidate):** when a SKETCH enumerates an inbound-ref table for a renumber, the table SHOULD say "exhaustive grep result + line numbers" — and Phase 3 plan-QA SHOULD verify by re-running the grep. The current SKETCH §7 table was illustrative (only listed 18 lines); the prose at SKETCH:293-294 mandated full-sweep but the builder followed the table. Future SPEC-renumber drops: include the verification grep command in the SKETCH and run it during plan-QA to seed the sentinel battery.
3. **SUS-R1.1 routing:** ask dev about pre-existing `(§8.4 lighter-touch)` at SPEC.md:441 — if intent was always Concurrency, no action; otherwise fix in separate PR.

## Hylla Feedback

N/A — droplet 5.7.1 touched non-Go files only (SPEC.md is markdown). Hylla indexes Go only; no Hylla query attempted or needed for this falsification pass. All evidence gathered via `Read`, `Bash` (`rg`), and `git show` against the post-5.7 worktree state + pre-5.7 captured to `/tmp/spec_pre5_7.md` and `/tmp/spec_drop_5_7_diff.txt`.

---

## Droplet 5.7.1 — Round 2

**Verdict:** pass

**Attacker:** `go-qa-falsification-agent` (opus, cold-read on R2 fix commit `64b3422`)

**Attack scope:** Orch-direct R2 fix landed a single-line edit at `SPEC.md:52` (the second `§8` → `§9`). R2 attacks: (A1) R2-fix correctness, (A2) **multi-occurrence-line broad sweep — the recurring pattern**, (A3) semantic-target validation, (A4) sub-section header consistency, (A5) negative-sentinel re-test on R2 diff, (A6) REFINEMENTS sanity check, (A7) SUS-R1.1 re-attack with `lighter-touch` semantic search.

### Attack-vector matrix (R2)

| # | Vector | Status | Notes |
|---|---|---|---|
| A1 | CE-R1.1 fix correctness | mitigated | `git diff 64b3422~1..64b3422 -- SPEC.md` shows exactly 1 line changed (50% insert / 50% delete of same line). Both `§N` refs on SPEC.md:52 now resolve to `§9` (`see §9` + `carry forward to §9`). Surrounding grammar / sentence flow intact. Semantic intent preserved — both refs now point at "Consumer contracts." |
| A2 | **Multi-occurrence-line broad sweep — THE PATTERN** | mitigated | Per-line scan of SPEC.md against `git diff f0e5e2d~1..f0e5e2d -- SPEC.md` (the pre-R2 renumber-sweep diff dump, all 425 diff lines + 1526 SPEC lines reviewed) for ANY OTHER line containing two-or-more top-level `§N` refs (N∈{7-13}). **Result:** every multi-§ line either (i) has all refs in non-renumber-impacted ranges (`§1.X`, `§3.X`, `§4.X`, `§5.X`, `§6.X`), (ii) is an external-doc cross-ref where `§N` is bound to a preceding external doc name (`hylla-architecture.md §N`), or (iii) was correctly bumped by R1 sweep. **No additional miss found. Pattern broken.** Detailed enumeration below. |
| A3 | Semantic-target validation per remaining §8-§13 ref | mitigated | Every `§8`, `§9`, `§10`, `§11`, `§12`, `§13` literal-top-level ref in current SPEC.md verified against semantic target. All match post-renumber section headers. No drift discovered. |
| A4 | Sub-section header consistency | mitigated | All §8.X (1221-1255), §9.X (1262-1331), §10.X (1343-1371), §11.X (1379-1456), §12.X (1463-1475), §13 (1479 — no §13.X subsections) headers correctly numbered. No header at old §7.X / §8.X positions. |
| A5 | Negative-sentinel re-test on R2 diff | mitigated | R2 diff = 1 line (SPEC.md:52). Sentinels §13.45/§13.46/§13.47/§13.56/§13.57 re-applied: zero matches. R2 fix introduces zero drop-ID / tier-name / v2-naming / fantasy-leakage / anthropic-tier-leakage strings. |
| A6 | REFINEMENTS sanity check | mitigated | `REFINEMENTS.md:68-71` contains two new bullets under `### DROP_5.7 — Build-QA R1 dispositions + SUS-R1.1 deferral (queued 2026-05-14)`: (i) SUS-R1.1 ref deferral with future-fix candidate + dev rationale ("Pre-existing line, not 5.7-introduced. Dev accepted (ii) leave-as-is + flag here for future SPEC-hygiene drop"), and (ii) CE-R1.1 root-cause lesson ("SKETCH renumber-enumeration tables must list per-occurrence, not per-line"). Both bullets accurate; no fabrication. |
| A7 | **SUS-R1.1 re-attack — `lighter-touch` semantic-target search** | **resolves SUS-R1.1: EXTERNAL ref (R1's analysis on this point was incomplete)** | See SUS-R1.1-resolved below. |

### Multi-occurrence-line sweep — explicit per-line enumeration

Read of SPEC.md (1526 lines, fully captured) + cross-check against R1 renumber diff (425 lines). Lines with two-or-more top-level `§N` refs where N∈{7-13}:

1. **SPEC.md:17** — `(it lives only in §11 migration and §12 deferred, never as a target capability)`. Two refs: §11, §12. **Verified:** §11=Migration, §12=Deferred. Both correctly bumped from pre-5.7 §10/§11. Semantically intact (HTTP transport drop discussed in §11.5; HTTP/HTTPS hosted API deferred per §12 framing). PASS.
2. **SPEC.md:52** — R2-fix target. Two refs: `§9` + `§9` (post-R2). **Verified:** both correct. PASS.
3. **SPEC.md:1291** — `per hylla-architecture.md §1.1 + §9.1`. The trailing `§9.1` is bound to the preceding `hylla-architecture.md` external-doc citation (syntax: `<ext-doc> §1.1 + §9.1` reads as `<ext-doc> §1.1 + <ext-doc> §9.1`). Pre-5.7 form was identical (`f0e5e2d~1:SPEC.md:1156` already had `§9.1` — not §8.1). **External-doc ref, unchanged through renumber.** PASS.
4. **SPEC.md:1394** — `Tillsyn's drop_4c_6/4c.7/4c.8 wiring lands the per-kind plumbing on the Tillsyn side; the rebuild's MCP receiver handles the dynamic config tuple per §5.` Single internal ref `§5` (unchanged through renumber); the `4c_6/4c.7/4c.8` are Tillsyn drop names, not §-refs. PASS.
5. **SPEC.md:1402** — `HTTP MCP transport on :7389/mcp exists on current tree (per §2.2).` Single ref. PASS.
6. **SPEC.md:1455** — `Per §3.7 + §3.1.13: rebuild MVP enforces forward-only ingest. "Go back to older versions" planning is roadmap-deferred per §12; the SPEC does not design for it now.` Three refs: §3.7 (unchanged), §3.1.13 (unchanged), §12 (renumbered from §11). All correct. PASS.
7. **SPEC.md:1511** — `Tillsyn-side anchors (cited in §5 / §9)`. Two refs: §5 (unchanged), §9 (renumbered from §8). §5=Capability axes, §9=Consumer contracts. Both load-bearing for Tillsyn. PASS.

**No additional unlisted multi-occurrence miss found.** The R1 narrow-scope pattern that caused SPEC.md:52 second-occurrence miss is the SOLE instance of the recurring failure mode in the SPEC.md surface.

### Suspected counterexamples (R2)

#### SUS-R1.1-resolved — `SPEC.md:441 (§8.4 lighter-touch)` ref is EXTERNAL to SPEC, references DROP_2 SKETCH §8.4 (NOT internal SPEC §8.4)

**Status:** Disposition LEAVES the ref unchanged, but the R1 falsification's claim that `(§8.4 lighter-touch)` "accidentally landed correct via the renumber" pointing at post-renumber §8.4 Concurrency is **INCORRECT**. The ref is and always was EXTERNAL — it cites the DROP_2 SKETCH dev decision about cross-artifact graph design depth, NOT any internal SPEC section.

**Evidence (git archaeology):**

- `git log --all --oneline -S 'lighter-touch'` shows the term was introduced at commit `00419af docs(drop-2): spec round 3 reframe and expansion`.
- `git grep --line-number 'lighter-touch' 274bf2d` (drop-2 first commit) returns three matches in SPEC.md (lines 160, 209, 239) plus ONE critical match in `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:63`:

  > **`SKETCH.md §8` open decisions remaining for Phase 3 dev discuss**: **8.4** (cross-artifact graph design depth — recommend **lighter-touch** "any-edge supported with relation kind + algo provenance"; algorithm choice is rebuild-drop concern); 8.6 (sibling-repo audit deferrals — re-judged after Agent C surfaces any non-priority-chain current-tree consumer).

- The DROP_2 PLAN.md explicitly names "SKETCH.md §8.4" as the originator of the "lighter-touch" recommendation for the cross-artifact graph design. SPEC.md §4.3 heading `### 4.3 Algorithm registry — pluggable per dev decision (§8.4 lighter-touch)` cites THAT external SKETCH §8.4 decision — the parenthetical is shorthand for "see DROP_2 SKETCH §8.4 for the lighter-touch dev decision rationale."

- Cross-check: SPEC.md §8.4 (current) is "Concurrency" (goroutines, ctx, race detector). Pre-renumber §8.4 was "Tillsyn (orchestrator-side stdio-MCP-consumer)". NEITHER section contains "lighter-touch" framing OR algorithm-registry discussion. The internal-ref hypothesis fails on semantic check both pre-renumber and post-renumber.

**Resolution:** dev's R1 disposition ("leave as external + flag for future SPEC-hygiene drop") is **correct** — the ref is external. The REFINEMENTS bullet at line 70 is well-routed. R1 falsification's separate hypothesis that "the renumber accidentally fixed a pre-existing bug" is unsupported; the ref was never broken — only ambiguous to cold-readers who assume internal-SPEC numbering. The future SPEC-hygiene drop should clarify the external citation rather than renumber it.

**Severity:** none for 5.7 close. Stylistic clarity issue, queued in REFINEMENTS.

### R2 broad-sweep concept summary

- **CE-R1.1 fix:** correctly landed at SPEC.md:52 (1 line, both refs now `§9`). Surrounding text intact. PASS.
- **Multi-occurrence sweep:** 7 multi-§ lines audited (17, 52, 1291, 1394, 1402, 1455, 1511); all PASS. No additional renumber miss.
- **Semantic-target sweep:** every `§8..§13` literal-top-level ref in current SPEC.md mapped to correct post-renumber section. No drift.
- **Sub-section header sweep (A4):** §8.1-§8.5, §9.1-§9.6, §10.1-§10.4, §11.1-§11.12, §12.1-§12.13, §13 (no sub) all correctly headed.
- **R2 negative-sentinel re-test (A5):** zero matches for §13.45 / §13.46 / §13.47 / §13.56 / §13.57 against R2 diff.
- **REFINEMENTS audit (A6):** entries at lines 70-71 accurate; no fabrication.
- **SUS-R1.1 re-attack (A7):** ref is EXTERNAL (DROP_2 SKETCH §8.4). R1's "accidentally landed correct" framing was a misreading; correct framing is "ref is external, always was external, leave unchanged." REFINEMENTS bullet at line 70 correctly routes the SPEC-hygiene clarification request.

### Recurring narrow-scope pattern — status

R1 caught one multi-occurrence-line failure (SPEC.md:52). R2 R5-broad-sweep on the entire SPEC.md surface found **zero additional instances** of the same pattern. The pattern is BROKEN on the SPEC.md:52 axis. The lesson captured at `REFINEMENTS.md:71` (SKETCH renumber-enumeration tables must list per-occurrence, not per-line) carries forward to future SPEC-revision drops.

### Recommendations (R2)

1. **Accept R2 verdict:** CE-R1.1 mitigated; multi-occurrence-pattern sweep clean; no new findings. Builder-QA closes green at R2.
2. **SUS-R1.1 disposition adjusted:** R1's hypothesis that the ref "accidentally landed correct" was incomplete. Correct disposition: ref is EXTERNAL (cites DROP_2 SKETCH §8.4 dev decision), always was external, leave unchanged per R1 dev disposition. Future SPEC-hygiene drop should clarify the external citation by adding a comment OR rewriting the parenthetical to `(per DROP_2 SKETCH §8.4 lighter-touch dev decision)`. Routing: the existing REFINEMENTS bullet at line 70 covers this; no edit needed for 5.7 close.
3. **Cascade lesson reinforced:** the R5-broad-sweep + R5-build-QA discipline (per `REFINEMENTS.md:66`) caught what the narrow-scope SKETCH §7 table missed. Pattern continues to validate the broad-sweep discipline as load-bearing for renumber drops.

## Hylla Feedback (R2)

N/A — droplet 5.7.1 R2 touched non-Go files only (SPEC.md is markdown). Hylla indexes Go only; no Hylla query attempted or needed for this R2 falsification pass. All evidence gathered via `Read` (SPEC.md, REFINEMENTS.md, BUILDER_QA_FALSIFICATION.md R1), `git diff` / `git show` / `git log` / `git grep` against post-R2 worktree state + commit history. The git-archaeology pass (locating "lighter-touch" introduction via `git log -S` then `git grep --line-number`) was the load-bearing evidence path for SUS-R1.1-resolved; all four steps executed within Bash tool scope without permissioned-grep workarounds.
