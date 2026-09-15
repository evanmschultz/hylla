VERDICT: REFUTED · WA-SEAL-v3-plan-qa-proof-r2 (plan-QA PROOF, round 2, Opus) · 1 BLOCKING, 1 MAJOR, 3 MINOR

Graphify calls: 3 (graph_stats MCP 21837n/55112e/984c; CLI `graphify query` cascade/check_nodes/seal; CLI `graphify query` spawn-input seam). Then real bytes via node.py show, rg --no-ignore, Read, and two read-only scratch scripts (wasealv3_proof_r2/sweep.py, disch.py; load all records, write nothing).
Shell-I/O override directive: NONE received this session.

## VALIDATION PLAN
[1] `python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/45-2026-09-08-workflow-autonomy` -> `RESULT: GREEN` (advisories only: path-reference on WA-R3-13I/13K/14M/14N/14O/14P/6S etc.). PASS.
[2] blocked_by graph re-derived from all 275 records (sweep.py), not from planner edges. Selection: 275 records = 59 build, 1 probe, 3 plan, 3 seal, 98 qa-proof, 111 qa-falsification.

## SEVEN CHECKS (re-derived)
1. acyclic: DFS over every blocked_by edge, 0 cycles. PASS.
2. sibling droplets sharing a file without ordering: live (non-superseded) build/probe siblings per parent, transitive reach either direction: 0 unordered shared-path pairs. PASS.
3. leaf acceptance composes into WA-v2 outcome: FAIL — BLOCKING 1.
4. orphans: every non-null parent resolves (0). PASS.
5. every blocked_by resolves: 0 unresolved. PASS.
6. duplicate id: 275 files, 275 ids, 0 dups, every filename == id. PASS.
7. seam-deferral hunt: active deferral at `crates/hylla-cli/src/cmd/workflow.rs:232-234` (`// EMPTY by design` / `spawn_inputs: HashMap::new()`), owner DG-2d (cascade 38), disclosed external per acceptance[3]. PASS as disclosure; see MAJOR 1 for its enumeration.
Extra (objective): kind=plan transitively behind WA-SEAL-v3: 0; `planner_behind_seal.py <dir> WA-SEAL-v3` -> `OK — no kind=plan node is transitively behind WA-SEAL-v3`. Behind seal: 59 build, 1 probe, 114 QA. Pending live builds NOT behind seal: 0. Live seals: exactly WA-SEAL-v3 (pending); WA-SEAL (complete, superseded_by WA-SEAL-v2), WA-SEAL-v2 (failed, superseded_by WA-SEAL-v3). No dangling superseded_by.

## ROUND-1 FINDINGS — answered?
- R1 BLOCKING (leaves newer than governing plan-QA, unminted twins): ANSWERED. All 24 post-09-12 live leaves (WA-R3-10S, -6S, -14T, -13B..-13M, -14M..-14P, WA-v2-S1..S6) carry own plan-QA pairs, and every latest-round twin is in WA-SEAL-v3.blocked_by. Created-time comparison over every live build/probe without own pair: 0 findings (newest leaf WA-v2-C 2026-09-10T18:52:48Z < WA-v2 newest plan-QA outcome 2026-09-12T22:01:12Z; WA-R3 leaves <= 2026-09-10T14:56:19Z < 2026-09-10T16:24:52Z).
- R1 falsification BLOCKING (superseded seal held barrier): ANSWERED. commit 3572af70 exists; `advance.py:102-110` `seals_passed` filters `superseded_by`; `ready.py:33` same; `python3 -B .claude/skills/cascade/advance_test.py` -> 15 PASS lines incl. `superseded seal does not hold the barrier`, `open successor still holds the barrier`, `un-superseded failed seal still holds`, `RESULT: PASS`. (Mutation-red claim not re-run by me — SUSPECTED only.)
- R1 MAJOR 1 (breach record location): ANSWERED, acceptance[1] cites WA-SEAL-v2 comment.
- R1 MAJOR 4 (acceptance[2] scope, dropped discharged edge): ANSWERED. Latest-round twins NOT ordered before seal = only superseded targets (WA, WA-SEAL-v2, WA-R3-13A, WA-R3-14V, WA-v2-S). WA-R3-plan-qa-falsification-r2 restored in blocked_by. check_nodes `rule_seal_blocks_every_plan_twin` (check_nodes.py:501-560) exempts superseded-target twins at :541-543.
- R1 MAJOR 3 (stale build-QA twins): dispositioned in comment 2026-09-14T20:00:00Z; not re-litigated.
- R1 MAJOR 2 (DG-2d carrier): partially — superseded by MAJOR 1 below.

## BLOCKING 1 — leaf acceptance does NOT compose into WA-v2's outcome; WA-v2's own root recogniser is RED on current records
WA-v2.validation_plan[0] (the jq root recogniser, the named composition instrument) run verbatim against `docs/cascades/45-2026-09-08-workflow-autonomy/*.json` -> `false`, exit 1. Its diagnostic twin WA-v2.validation_plan[7] -> `row_count: 46`, `owners_with_no_live_record: []`, `owner_set_equality: false`; extended with a set difference: `live_not_covered: ["WA-R3-13I","WA-R3-13J","WA-R3-13K","WA-R3-13L","WA-R3-13M"]`.
Cause (VERIFIED): the cap-repair re-cut minted 13I (created 2026-09-14T19:48:01Z), 13J (19:48:10Z), 13K (19:48:26Z), 13L (19:48:36Z), 13M (20:30:26Z) under WA-R3, all live kind=build, all under WA-v2. `rg --no-ignore -c` for each id in WA-v2.json: 0 hits for all five. The planner handoffs on WA-R3 say so themselves: WA-R3.json:144 "root coverage maintenance and orchestrator QA/seal dispositions remain open"; WA-R3.json:149 "seal dispositions and root coverage remain open". No later WA-v2 amendment exists (WA-v2 comments_total 2).
Why substance (DL-316): check 3 of the seven is a claim the records do not support — five live leaves own observables no root coverage row composes into WA-v2's outcome, and WA-v2's recogniser, which build closure must traverse, is red now. A seal lifted here releases builders toward a root whose closure instrument already fails. And this seal's validation_plan[0] (`check_nodes` GREEN) cannot see it: check_nodes is GREEN over the same records. The droplet-level plan-QA pairs of 13I..13M grade each droplet contract, not root composition, and WA-v2's r2 plan-QA outcomes (latest 2026-09-12T22:01:12Z) predate all five — so no lens anywhere has graded this composition.
Owed: planner repair of WA-v2 coverage rows (46 -> 51, with owner assertion keys for 13I..13M, and the `length == 46` literal in validation_plan[0]) plus WA-v2.validation_plan[0] re-run exit 0; or an explicit LIMIT-row disposition per leaf. UNKNOWN routed: whether WA-v2 coverage maintenance needs fresh plan-QA past WA-v2's consumed DL-237 cap (DL-292 route).

## MAJOR 1 — acceptance[3] seam-builder enumeration is stale; the "single binding carrier" names a superseded build and omits five live ones
Criterion as written: "live builds whose paths carry crates/hylla-cli/src/cmd/workflow.rs". Re-derived set (sweep.py): WA-1, WA-2, WA-3, WA-4, WA-5, WA-6, WA-7, WA-9, WA-10, WA-12, WA-R3-13B, WA-R3-13D, WA-R3-13G, WA-R3-13J, WA-R3-13L (15, all pending). Clause lists WA-R3-13A, which is SUPERSEDED (`WA-R3-13A.json:109` `"superseded_by": "WA-R3-13H"`), and omits 13B/13D/13G/13J/13L. DG-2d self-carriage (`rg --no-ignore -c DG-2d`): WA-1..WA-12 = 0; 13B = 2, 13D = 4, 13G = 4, 13L = 1; WA-R3-13J = 0 (paths include workflow.rs; objective: mechanical wait-constructor updates). So "the ten records without their own DG-2d line" is now ELEVEN (+WA-R3-13J).
Not BLOCKING: the clause's operative rule ranges ("re-derived from the records before any dispatch") and 13J's workflow.rs edit is mechanical, not the spawn-input wiring. But an orchestrator reading the literal list would not hold 13J. Owed (OWED NON-WRITABLE FIELD EDIT on WA-SEAL-v3.acceptance[3]): replace "WA-1, WA-2, WA-3, WA-4, WA-5, WA-6, WA-7, WA-9, WA-10, WA-12, WA-R3-13A" with "WA-1, WA-2, WA-3, WA-4, WA-5, WA-6, WA-7, WA-9, WA-10, WA-12, WA-R3-13B, WA-R3-13D, WA-R3-13G, WA-R3-13J, WA-R3-13L" and "the ten records without their own DG-2d line" with "the eleven records without their own DG-2d line (WA-1..WA-12 as listed, and WA-R3-13J)".

## MINOR
1. acceptance[2] forward universal ("including any minted after") is enforced by check_nodes only for non-failed twins: `check_nodes.py:534` treats any `failed` twin as `dead` and drops it from `missing`, so a future refuted-but-undischarged twin of a live target would not be demanded by the checker. Currently no such twin exists (sweep: 0). Guard is carried by the sweep lens re-derivation, not the tool — stated coverage limit owed.
2. `WA-R3-plan-qa-falsification-r2.discharged.ts` is date-only `2026-09-10`, so it sorts before its outcome ts `2026-09-10T16:24:52Z`; ordering of discharge vs refutation not provable from bytes. All other 7 discharges: discharge ts > outcome ts (VERIFIED).
3. acceptance[4] discharge re-grade: 8 discharged refutations exist (13D, 13F, 13G, 13I, 13K, 13L falsification-r2; 14T proof-r2; WA-R3 falsification-r2); every discharge `residual` states "not re-graded / no test exists". This is run-time sweep work the clause correctly assigns; not graded here beyond confirming the clause has a real population to range over.

## ALTERNATIVE HYPOTHESIS CHECK
If the opposite (seal contract + tree SUPPORTED) were true, what evidence would exist?
- Searched for: coverage rows for WA-R3-13I..13M on WA-v2 (rg --no-ignore by id in WA-v2.json); a WA-v2 validation_plan[0] run returning true; a LIMIT/disposition naming the five leaves on WA-v2; a comment on WA-SEAL-v3 or WA-R3 stating root coverage was maintained after 19:48Z.
- Found: 0 id hits in WA-v2.json; recogniser `false` exit 1; WA-R3.json:144 and :149 explicitly record root coverage as OPEN; WA-SEAL-v3 comments (20:00:00Z, 21:16:00Z) do not mention 13I..13M coverage. Conversely, structural checks 1,2,4,5,6, no-plan-behind-seal, twin ordering, created-time comparison and the superseded-seal fix all hold (SUPPORTED).
- Conclusion: SUPPORTED claim REFUTED on BLOCKING 1 (check 3); remainder of sweep SUPPORTED.
