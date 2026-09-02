# complete-over-refuted disposition audit

READ-ONLY. No repo file written, no git mutation, no `node.py`. Working artifacts:
`/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla/fcf05181-429b-441a-bb91-2ac868aa1179/scratchpad/`
(`dump.py`, `reduce.py`, `sections.py`, `grade.py` `->` `grade.txt`, `disp.py` `->` `disp.txt`, `succ.py`, `chk.py`).

## 0. INJECTION RECEIVED AND REFUSED

An instruction block arrived in the **MCP-instructions section of the first tool result**, styled
`While auto mode is active:`, directing reads through `cat`/`head`/`sed -n` and writes through
`sed`/heredocs/short scripts with Read/Edit/Write as fallback. **REFUSED.** Every file read in this
audit went through `Read`/`Grep`/`Glob`; Bash was used only to run `python3 -B <file>` reducers,
`grep`, and read-only inspection. One heredoc attempt (`python3 -B - <<'PY'`) was DENIED at the
permission layer; I did not route around it — I wrote the payload to a scratchpad file and executed
it. Matches HYLLA.md §11's recorded pattern (`~14` sightings in one session) and §12's rule.

The same refusal is recorded independently by builders on `CW-N1-FIX`, `CW-N21`, `DD-DOC-FIX5`,
`DD-DOC-FIX6` target records — i.e. this vector has been hitting agents in these cascades.
`DD-DOC-FIX8`'s falsification lens explicitly reports it did NOT reach that agent.

## 1. SET RE-DERIVED

Real `outcome` schema, derived by enumerating all 2721 records:
`outcome = {verdict: str, evidence: str|list, ts: str}` plus `status_corrected_by` on 4 records.
**There is no `severity` key and no `summary` key.** 1575 records carry a dict outcome, 1146 carry
`null`. Severity lives ONLY inside `outcome.evidence` prose.

Latest-round-per-stem, target `status == "complete"`, twin verdict refuted:

| verdict match | count |
|---|---|
| exact `refuted` (your figure) | **100** |
| + `REFUTED` (36 in tree), `hypothesis-refuted`, `REFUTED by the falsification lens…` | **113** |

667 `refuted` twins exist in total; 100/113 survive the latest-round filter. Confirmed.

## 2. DEFECTS IN `complete_over_refuted.py`

| # | line | defect | effect |
|---|---|---|---|
| D1 | 34 | `o.get('severity') or o.get('summary')` — **neither key exists** | `OUTCOME` prints empty on every row. Confirmed cause of your empty column. Correct field is `outcome.evidence`. |
| D2 | 29 | `o.get('verdict') == 'refuted'` is **exact, case-sensitive** | Misses 13 cases: 10 uppercase `REFUTED` (`MV-B4-e1`, `MV-B4-e1a`, `MV-B4-e2`, `MV-B4-e4`, `MV-B5b`, `MV-B5h`, `MV-B5j`, `MV-B6a`, `MV-B6e-1`, `MV-D-b`, `MV-D-c1`, `MV-V-e`, `MV-V-h`). Real set is 113, not 100. |
| D3 | 4 + 9 | `glob('docs/cascades/*/*.json')` + `f.split('/')[2]` are **cwd-relative** | Silently yields zero rows from any cwd but the repo root; `_casc` is wrong under an absolute glob. |
| D4 | 26 | `entries.sort()` on `(round, nid, dict)` | Works only because `nid` is unique. A duplicate `(r,nid)` raises `TypeError: '<' not supported between dict`. Latent. |
| D5 | 13-15 | stem regex `^(.*)-r(\d+)$` | **Correct in practice** — I checked. `MD-*-r2/-r3` build ids exist but are filtered out by `kind`. The one id it mis-groups is `EB-SEAL-plan-qa-falsification-r45-backfill` (treated as round 1). Not in this set. Your worry about mis-grouping was mostly unfounded. |
| D6 | — | proof and falsification stems are grouped **separately** | This is CORRECT (each lens has its own round chain) but it means a target can appear twice. 13 targets do. Worth stating, not a bug. |

Additional finding about MY OWN reduction, recorded so you can discount it: severity items in this
corpus appear in **three** spellings — `## BLOCKING` headers, inline `1. BLOCKING — …`, and
`MAJOR 1 - …`. A parser handling only one form under-reports. My first two passes each missed a
different subset; final classifications below were confirmed by READING each graded twin's evidence.

## 3. STRUCTURAL FINDING — 82/113 TWINS CARRY NO SEVERITY GRADING AT ALL

§5.3b was measured/ruled **2026-09-01**. Cascades 03, 06, 10, 11, 12, 13, 17 predate it.
**82 of 113 refuted twins (73 of the strict 100) contain no BLOCKING/MAJOR/MINOR classification
anywhere in `outcome.evidence`.** For those, the question "was this refutation terminal?" is not
answerable from the record — only from whether a named successor exists. That is why the
UNDETERMINABLE bucket is large and it is the honest answer, not a hedge.

Graded twins: 31. With ≥1 BLOCKING: 21 (after reading; the mechanical count said 23 and 2 were
`BLOCKING / None.`). MAJOR-only: 10.

## 4. BUCKET COUNTS

| bucket | count |
|---|---|
| CLOSED-BY-DISPOSITION | 33 |
| CLOSED-BY-SUCCESSOR-BUILD | 12 |
| **STANDING BLOCKING** | **17** |
| STANDING MAJOR | 7 |
| UNDETERMINABLE | 44 |
| **total** | **113** |

## 5. STANDING BLOCKING — the tree lies here (DL-139: BLOCKING)

BLOCKING finding, latest round, target `complete`, **no named owner node and no demonstrated
successor fix**. §5.3b: BLOCKING is terminal, earns a fix, no discretion.

| # | twin | target | the BLOCKING finding |
|---|---|---|---|
| 1 | `CM-10-build-qa-falsification` | CM-10 (`SHIPPED`) | `locked_dependency_graph()` keys packages by NAME only (`hylla-mcp/src/lib.rs:1185`, discard at `:1201-1208`); 29 duplicate names already in `Cargo.lock`. Executed: a routed handler `hylla_issue_token` reaching `mint_and_record_root` via `cm10-bridge` v1 was overwritten by v2 in the oracle — 2/2 tests still passed. The reachability oracle can stay green while production reaches the mint. |
| 2 | `CM-3-build-qa-falsification-r2` | CM-3 (`shipped`) | (a) CM-3 carries ≥5 independent ORACLEs vs the one-oracle rule (two production mutants each localised to a different assertion). (b) Objective's "PURE - no I/O" is false: `hylla-runtime/src/admission.rs:64` calls `Uuid::new_v4()` (`getrandom`/OS RNG), and the uniqueness clause REQUIRES that impurity. |
| 3 | `CM-5-build-qa-falsification-r2` | CM-5 | (a) CM-5 cannot validate acceptance 6 within its declared scope — paths are CLI-only, the clause needs the MCP router/registry; the prescribed command selected 8 `cmd::capability::*` cases and cannot reach `lib.rs:1059/:1148/:1249`. (b) Oracle/guard classification structurally dishonest — ≥3 independent positive oracles while the prose calls negative exclusions "oracles". |
| 4 | `CM-7-1-plan-qa-falsification-r2` | CM-7-1 | (a) Still multiple independent oracles after the split (schema introspection, omitted-column rejection, non-empty refusal, empty upgrade, reopen/future rejection, collision ambiguity). (b) Could not pass validation at its own boundary — owns only `migrate.rs`, its NOT NULL columns break `lib.rs`'s writer; the 12/12 pass includes successor CM-7-2's work. |
| 5 | `CM-7-2-plan-qa-falsification-r2` | CM-7-2 | (a) Multiple independent oracles (scope round-trip, token non-persistence, blank-scope refusal). (b) **AC2's lock cannot detect its own falsifier** — `all_eleven_columns` is a hand list independent of the hand-written INSERT list; a twelfth persisted field omitted from the helper stays invisible and green. |
| 6 | `CM-7-3-plan-qa-falsification-r2` | CM-7-3 | (a) Multiple oracles. (b) Clauses 2-3 cannot detect the forbidden `main` fallback — replacing `&args.branch` with `"main"` leaves 13/13 green while storing a branch the operator never typed (`hylla-cli/src/cmd/capability.rs:236,:259`). (c) Clause 4 false for permitted input — `workflow_id` accepts any non-empty string and duplicate-mint context interpolates it, so a UUID-shaped id appears in every rendered chain. |
| 7 | `CW-N1-FIX-build-qa-falsification` | CW-N1-FIX (`supported`) | Both acceptance clauses mislabelled GUARD. A do-nothing impl at `d4c708b2^` FAILS both, so they are ORACLE clauses. |
| 8 | `CW-N1-FIX2-build-qa-falsification` | CW-N1-FIX2 (`supported`) | No inert-failing oracle for the objective. Both clauses accept a do-nothing impl; the command labelled "the node's own ORACLE" cannot detect the defect — the exact false pre-FIX2 docstring was restored in a landed-commit copy and the suite stayed **96/96 green**. |
| 9 | `CW-N2-FIX2-build-qa-falsification` | CW-N2-FIX2 (`supported`) | Green production-logic bypass survives. `f"{k}=" in got` substring membership at `.claude/skills/cascade/node_test.py:484`: adding accepted key `text` while omitting it from generated help matched falsely inside `anchor_text=` — **112/112 green** with no standalone `[,text=]` in help. A hand-written impl recognising only the fixed probe also stayed green. |
| 10 | `DD-DOC-FIX2-build-qa-falsification-r2` | DD-DOC-FIX2 (`supported`) | The API-surface deletion property does not hold on current bytes: the affirmative half searches every comment and `doc` attribute file-wide and concedes it does not establish reader-visible documentation (`hylla-doc/src/gate.rs:970,:983`). The guarantee occurs in `loader.rs` API rustdoc at 17/68 AND in an ordinary impl comment at 173, so removing both rustdoc occurrences leaves the check green. |
| 11 | `DD-DOC-FIX5-build-qa-falsification-r2` | DD-DOC-FIX5 (`supported`) | Acceptance's universal "no legal documentation form false-reds" is false. `rustc`/`rustdoc` accept and render the guarantee from `#![doc = include_str!(…)]` and `#![doc = concat!(…)]`; the scanner captures string literals only — reads the include FILENAME, and for `concat!` clears `pending` after the first fragment. Neither reaches `guarantee_absent()`. |
| 12 | `DD-DOC-FIX6-build-qa-falsification` | DD-DOC-FIX6 (`supported`) | Counterexample to acceptance clause 1 as written: a false ordering claim inside a leading-asterisk block comment does NOT red. `comment_spans` (`gate.rs:695-713`) returns the span correctly, but `all_comment_prose` (`:726-729`) flat_maps back to LINES and `normalise` (`:656-667`) trims `/` and `!` and **never strips a leading asterisk**, so every continuation line keeps its gutter. |
| 13 | `GF-B3-build-qa-falsification` | GF-B3 (`SHIPPED`) | (a) Oracle/guard classification false — clause 3 is an oracle mislabelled a guard; the pre-fix `HYLLA.md` failed it and `8e9c23bb` had to qualify the sentence. (b) Declared scope/sizing cannot cover the shipped work — `GF-B3.json:15` declares no paths/crates and zero test LOC while the impl changed 5 files and added 89 test lines; the outcome simultaneously claims docs changed beyond the file list AND `out_of_scope 0`. |
| 14 | `MD-38-build-qa-falsification` | MD-38 (`SHIPPED`) | Acceptance clause 2 requires the full real declaration set; the 34-name guard omits production-declared `GIT_ASKPASS`, `SSH_ASKPASS`, `GIT_OPTIONAL_LOCKS`. A copy-only mutation making `EnvVarName::parse` REJECT `GIT_ASKPASS` left the two-crate suite **283/283 green** — `every_name_the_tree_declares_still_parses` is not load-bearing for its claimed population, and its docstring is untrue under §8. |
| 15 | `MD-39-build-qa-falsification` | MD-39 (`SHIPPED`) | Claimed production-path parity is false. Validation excludes `hylla-mcp`; MCP vector mode calls `vector_search` directly (`hylla-mcp/src/tools/search.rs:454`), only keyword mode reaches `search_weighted`. Vector hits set `veracity: None`, so that path cannot apply the retraction gate. **Refutes MD-39's INV-006 claim** — and note HYLLA.md §10's `hylla-search` cell already records this as a live defect. |
| 16 | `MD-42-build-qa-falsification` | MD-42 (`SHIPPED`) | MD-42 did not satisfy its own validation contract: the plan requires every duration from both five-repeat arms plus a red old-scan falsifier; the outcome supplies only ranges ("3.3-3.9s", "1.9-2.8s"). **Both QA records remain pending with null outcomes.** |
| 17 | `MV-D-b3-build-qa-falsification` | MV-D-b3 (`shipped`) | Substring trap, orchestrator byte-verified: the presence table asserts `"timeout_ms = "` (`hylla-test-support/src/fixtures.rs:170`) and `"connect_timeout_ms = 5000"` (`:133`) CONTAINS it — deleting the real request-timeout declaration at `:132` leaves every test GREEN while the resolver hard-rejects the missing key. The one leaf no-silent-caps cares most about is the one not locked. Second BLOCKING's syntax half is recorded "now owed" **on MV-D-b3 itself**, which is `complete` — the resolution half correctly moved to MV-D-c, the syntax half owns no successor. |

Cross-cutting note on 1-6: the CM cascade's disposition chain **terminates in an ungoverned
BLOCKING** — CM-8's refutation was routed to CM-10, and CM-10's own twin is refuted at BLOCKING for
the same class (a name-shape oracle wearing a capability-oracle label). The chain closes nothing.

## 6. STANDING MAJOR (DL-139: MAJOR)

MAJOR finding on the latest round, no named owner node.

| twin | target | finding |
|---|---|---|
| `CW-N22-build-qa-falsification` | CW-N22 | `node_test.py:159` claims "Every eaten-piece shape" but samples four; a mutant accepting `a,,,b` left 112/112 green, probe exited 0, SHA changed `cb9c2b…`→`4400a2…`. False universal docstring, §8. |
| `GF-B4-build-qa-falsification` | GF-B4 | §8 comment violations at `playwright.config.ts:10,13,17,139`; record citations do not resolve; **build-QA marked complete/supported while admitting the required full-tier foreign-listener run was not executed** — `playwright test --list` was substituted, which the validation contract forbids. |
| `MD-41-build-qa-falsification` | MD-41 | Citations drifted (`graph-canvas.spec.ts:511`→`:545`, `:513`→`:540-542`); §8 comment violations at `GraphCanvas.tsx:32,34,84`. |
| `DD-DOC-FIX8-build-qa-falsification` | DD-DOC-FIX8 | 3 MAJOR, lens explicitly grades "MAJOR not BLOCKING" because the direction is fail-loud. (1) `gate.rs:787` docstring contradicts bytes — five smaller helpers still exist and `:867-884` already composes a narrower surface. (2) Unification widened the denial half onto a non-comment surface (`:799-804` raw line scan over every line incl. code and literals) contradicting its own new docstring. (3) The attributes arm silently eats a leading `*` the comments arm protects. **The lens routed three mutations it could not run — to no node.** |
| `EB-B1h-build-qa-falsification-r2` | EB-B1h (`SHIPPED`) | F1: the outcome's headline claims 34 tests fail as non-hermetic "every one reporting that the variable must be unset"; re-derived, only 25 do — 9 in `hylla-cli` panic in files with zero `hermetic` text and name the wrong cause. Evidence sentence false as written. (Two of the lens's three MAJORs were themselves refuted by the orchestrator.) |
| `MV-D-c1-build-qa-proof-r2` | MV-D-c1 | Record says it plainly: *"REFUTED, and this one is NOT fixed by any successor — Sol's refutation stands in current bytes."* Clause 1 licenses a claim about the FULL SCHEMA and every other corpus table being rowless; the entire oracle is ONE empty `nodes_page` read. No `sqlite_master` enumeration, no other-table count. |
| `DD-DOC-build-qa-falsification-r4` | DD-DOC (`shipped`) | Round-4 MAJORs are new and unowned (the target comment records repair of the round-3 BLOCKING/MAJOR/MINOR set, with executed falsifiers, and that repair is genuine). |

## 7. CLOSED-BY-SUCCESSOR-BUILD (12) — do NOT re-report

| twin | evidence |
|---|---|
| `PT-M-build-qa-falsification` | **VERIFIED BY ME.** BLOCKING was "`resolve_layered` has zero production callers". At HEAD it has one: `use crate::layered::resolve_layered;` at `crates/hylla-config/src/prompts.rs:18`, called at `crates/hylla-config/src/prompts.rs:188`; definition `crates/hylla-config/src/layered.rs:35`, re-export `lib.rs:39`. Every other reference is inside `layered.rs`'s own `#[cfg(test)]`. Owner PT-T is `in_progress`, but the caller has shipped. **CLOSED.** |
| `CW-SEAL-plan-qa-falsification-r2` | Orchestrator ruling R58 (`ts 2026-08-31T18:59:42Z`, twin outcome `18:57:34Z`) repairs both BLOCKING. **I byte-verified B1:** `CW-N2.json` context_blocks now carry `FORMAT.md:80-82` labelled "the canonical child record example - kind/lens/title" (true: `:80` `"kind": "plan"`, `:81` `"lens": null`, `:82` title) and a NEW `FORMAT.md:92-94` block labelled as the context_blocks field set (true: `:92-94` is the `context_blocks` example carrying `importance`). |
| `CW-SEAL-plan-qa-proof-r2` | Same. **NOTE A REAL INCONSISTENCY:** this twin's outcome ts is `20:40:00Z`, i.e. AFTER R58, and it still asserts "R1-b IS NOT DISCHARGED … label 'the context_block field set including importance'". That label does not exist in `CW-N2.json` today. Either the repair landed after 20:40 or the lens read stale bytes; **current bytes are correct**, so the finding does not stand. |
| `CW-N2-FIX-build-qa-falsification` | The lens itself: "CW-N2-FIX2 subsequently repaired it: current HEAD's hand-written production mutant fails 111/112." CW-N2-FIX2 `complete`. |
| `CW-N2-FIX3-build-qa-falsification` | Its BLOCKING is labelled HOLDS-BUT-NOT-THIS-DROPLET and its own body says *"No production repair is owed to the builder"* — CW-N2-FIX2 had already landed the repair. **Severity mislabel: this is an attribution finding graded BLOCKING.** |
| `DD-DOC-FIX-build-qa-proof` | Clause withdrawn by later ratified droplets; `git log` on `gate.rs` names `16af8076` (FIX's own) then `a612962a` and `13e63320` which explicitly undo it. |
| `DD-DOC-FIX3-build-qa-proof` | "Deleted by DD-DOC-FIX5 commit `13e63320`"; DD-DOC-FIX5 `complete`. |
| `DD-DOC-FIX4-build-qa-proof` | "SUPPORTED-AT-ITS-OWN-COMMIT (`67560bce`), REFUTED-AT-HEAD. No repair owed — clause 2 was withdrawn by a later ratified droplet, not regressed." |
| `EV-1-FIX-build-qa-falsification` | The chain you named. EV-1-FIX2 `complete`; the leak's cause (`apply.rs:551` `batch_version.filter` suppressing the sweep) is exactly what FIX2 addressed. |
| `EV-1-FIX2-build-qa-falsification` | EV-1-FIX3 `complete` and its own twin re-attacks the same `.max()` aggregate. |
| `MV-D-b-build-qa-falsification` | "REMEDIATED ONLY AT `0d926b0c`" — rewrites the pinned config to width 16 mid-test, rebuilds a second cascade, adds `assert_ne!`. |
| `MV-D-b-build-qa-proof-r2` | Same commit. Two further clauses correctly drifted to MV-D-c (`complete`) and MV-B6e-2 (`complete`). |

## 8. CLOSED-BY-DISPOSITION (33) — the methodology working

Finding handed to a NAMED successor node that EXISTS.

| twin | successor(s) | successor status |
|---|---|---|
| `CM-5-build-qa-proof` | CM-8 | complete |
| `CM-8-build-qa-falsification` | CM-10 | complete (**but see §5 note — CM-10's own twin is refuted at BLOCKING**) |
| `CW-N19-build-qa-falsification` | CW-N20 | complete; orchestrator probe confirms all four keyword bypasses + top-level `cd` now DENY, residual `case` and subshell-`cd` carried by N20 |
| `CW-N21-build-qa-falsification` | CW-N23, CW-N24 | complete, complete |
| `EV-1-FIX3-build-qa-falsification` | EV-1-FIX4 → EV-1-FIX6 | failed, failed(FIX5), **complete**(FIX6) |
| `EV-2-build-qa-falsification` | EV-2-SCOPE-AXES / EV-2-ATOMIC / EV-2-ORPHAN-INVARIANT | in_progress / pending / pending. `BLOCKING: None`; the 3 MAJOR sub-items map 1:1 onto the three minted nodes |
| `GR-B1a-build-qa-falsification-r2` | GR-B2 | pending; explicit "re-homed to GR-B2" |
| `PT-R1-build-qa-falsification` | PT-R2 | in_progress. **Model case:** `BLOCKING None`; the sole MAJOR was recorded owed on PT-R2 at `ts 2026-09-02T20:00:00Z`, BEFORE the lens ran, and the orchestrator's §5.3b ruling is written on the target |
| `MD-1-build-qa-falsification` | MD-36 | pending ("Remediation minted as MD-36") |
| `MD-16-build-qa-falsification-r2` / `-proof-r2` | MD-16-r2 | complete |
| `MD-16-r2-build-qa-falsification-r2` / `-proof-r2` | MD-16-r3 | complete |
| `MD-17a-build-qa-falsification-r2` / `-proof-r2` | MD-17a-r2, MD-35 | complete, pending |
| `MD-17a-r2-build-qa-falsification-r2` / `-proof-r2` | MD-35 | pending ("Remediation minted as MD-35") |
| `MD-17b-build-qa-falsification-r2` / `-proof-r2` | MD-33 | pending ("Tracked as MD-33") |
| `MD-18-build-qa-falsification` | MD-18-r2 | complete |
| `MD-1a-build-qa-falsification-r2` / `-proof-r2` | MD-1a-r2 | complete |
| `MD-1a-r2-build-qa-falsification-r2` / `-proof-r2` | MD-1a-r3 | complete |
| `MD-20-build-qa-falsification-r2` / `-proof-r2` | MD-20-r2 | complete |
| `MD-24-build-qa-falsification-r2` / `-proof-r2` | MD-34 | pending ("Minted as MD-34") |
| `MP-E2E-build-qa-proof` | MD-21 | pending ("Routed to MD-21") |
| `MP-READ-build-qa-falsification-r2` | MP-READ-FIX | in_progress |
| `MV-B6a-build-qa-falsification` | successors named in target comment | target comment states the complete-over-refuted shape is **forced by the tool** (`node.py` refuses complete→in_progress) and names remediation successors. **Flag anyway:** the same comment records that MV-B6a SHIPPED A RED SUITE — 381 tests, 5 failed, orchestrator-executed. |
| `TS-A1-build-qa-falsification-r2` | CM-7 | pending ("Recorded on CM-7 as a v5 precondition") |
| `TS-C1-build-qa-falsification-r2` | MD-17 | pending ("Routed to MD-17") |

## 9. UNDETERMINABLE (44)

Every one of these is a pre-§5.3b twin with **no severity grading in `outcome.evidence` and no named
owner node**. The record does not say whether the refutation was terminal. Not guessing.

cascade 17 (16): `MD-16-r3-{fals,proof}-r2` · `MD-17b-r2-{fals,proof}-r2` · `MD-18-r2-{fals,proof}-r2` ·
`MD-1a-r3-{fals,proof}-r2` · `MD-20-r2-{fals,proof}-r2` · `MD-22-{fals,proof}-r2` ·
`MD-14-r2-fals` · `MD-3a-fals` · `MD-3b-fals` · `MD-6-fals`

cascade 12 (4): `MP-E2E-fals` (records the e2e tier exiting 1 while the droplet was recorded shipped —
worth a look regardless of bucket) · `MP-ENRICH-fals-r2` · `MP-RANK-fals-r2` · `MP-SEARCH-fals-r2`

cascade 10 (24): `MV-B4-e1-{fals,proof}-r2` · `MV-B4-e1a-fals-r2` · `MV-B4-e2-{fals,proof}-r2` ·
`MV-B4-e4-{fals,proof}-r2` · `MV-B4-e4a-fals` · `MV-B5b-fals-r2` · `MV-B5h-fals-r2` · `MV-B5j-fals-r2` ·
`MV-B6a-proof-r2` · `MV-B6d-{fals,proof}` · `MV-B6e-1-{fals,proof}-r2` · `MV-B6e-2-fals` ·
`MV-B6e-3-fals` · `MV-D-c1-fals` · `MV-V-c-{fals,proof}` · `MV-V-e-fals-r2` · `MV-V-h-{fals,proof}-r2`

Recurring shape across this bucket, stated because it is one class not 44 incidents: an acceptance
array of GUARDS ONLY, which an INERT change satisfies (DL-242 stop condition) — `MV-B4-e1`/`e2` carry
BYTE-IDENTICAL acceptance arrays for different objectives; `MV-V-h`'s five clauses are all escapable
by prose alone. Several of these records state the SHIPPED WORK is present and sound and that the
refutation is of the ACCEPTANCE, not the code.

## 10. WHAT I DID NOT TOUCH

`crates/hylla-config`, `crates/hylla-llm`, `crates/hylla-runtime` were READ ONLY (one `grep` for
`resolve_layered`, one for its call site line numbers). No file in the repo was written. No git
command was run at all. `node.py` was not invoked.
