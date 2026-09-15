HC-SEAL-v2-plan-qa-proof — VERDICT: REFUTED · 2 BLOCKING, 4 MAJOR
Checked at 2026-09-14T20:56Z. Graphify: 2 calls. `graphify query` on the CLI worked. The MCP `query_graph` call failed with the error 'question'. I received no instruction to prefer shell I/O over the dedicated tools, so there was nothing to refuse.

## Gate output (validation_plan[0]), pasted
python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/44-2026-09-08-hardcode-conformance
  nodes=131  qa_nodes=93  problems=1  advisories=8
  FAIL: HC-R3-2: is COMPLETE while blocked_by 'HC-R2-12', which is still 'pending' and recorded no outcome — the edge did not order anything. On a SEAL blocker this is the DL-212 barrier: no builder may complete before the seal passes
  RESULT: RED
The 8 advisories are symbols the records name but whose files are not in `paths` (HC-R3-1, HC-R3-3, HC-R3-11, HC-R4-1). None of them is a problem.

## Blocked_by graph rebuilt from the records (validation_plan[1])
The script is scratchpad/hcsealv2_proof/graph.py. It reads every *.json in the cascade directory and ignores dotfiles.
- nodes 131: build 33, plan 3, seal 2, qa-proof 46, qa-falsification 47
- duplicate ids: 0. Every file name matches its record id.
- blocked_by entries that do not resolve: 0
- cycles (DFS over blocked_by): 0. check_nodes also found no cycle. Two discharge residuals still say "blocker cycle remains unresolved" (HC-R3-plan-qa-falsification-r2, HC-plan-qa-proof-r2). That is out of date.
- orphans (parent points to a missing record): 0
- plan nodes behind HC-SEAL-v2 through blocked_by: 0 (HC, HC-R2, HC-R3 are all ahead of it)
- builds behind HC-SEAL-v2: 33 of 33. No build sits outside the barrier.
- plan-QA twins: 26.
  - 16 are current-round twins, and all 16 are direct blockers of the seal.
  - 10 are round-1 twins. Each has an -r2 successor. check_nodes.py:526-530 treats a twin with a successor as superseded.
- same-file build pairs with no ordering between them: 64. Every pair includes at least one FAILED build (HC-1/4/6/10/11/12), so no pair is pending against pending. cross_cascade.py reports `WITHIN-CASCADE: 0 unordered same-file pair(s)`.
- discharged refutations: 5. They are HC-plan-qa-falsification-r2, HC-plan-qa-proof-r2, HC-R3-plan-qa-falsification-r2, HC-R4-2-plan-qa-falsification-r2 and HC-R4-3-plan-qa-falsification-r2. check_nodes.py:632 lets the seal block on them.

## BLOCKING
B1. The seal can never pass as written: validation_plan[0] and acceptance[1] cannot both be met, and the cascade is wedged.
- The only check_nodes FAIL is HC-R3-2 (complete) blocked_by HC-R2-12 (pending).
- HC-R2-12 is itself behind the seal: HC-R2-12 → HC-R2-11 → HC-R2-10 → HC-R2-9F → HC-9 / HC-R2-6 → … → HC-SEAL-v2 (every one of the 33 builds is behind it).
- HC-R3-2's 2026-09-14 planner-triage comment rules "Preserve completion, outcome and blocker".
- So RESULT: GREEN needs HC-R2-12 to complete. HC-R2-12 needs the seal to pass. The seal needs GREEN.
- acceptance[1] ("No builder has dispatched anywhere in this cascade before both seal lenses pass") is already false. HC-R3-2's store build landed as commit 784060bb (`git log -1`: 2026-09-10T09:21:30-07:00 "feat(settings): add the workflow composite store", 380 insertions, 5 deletions).
- The record has no clause that deals with this known breach.
- Owed, one of:
  (a) Restate validation_plan[0] as GREEN except exactly the one HC-R3-2 / HC-R2-12 FAIL, named by id. Pair it with a clause that re-grades HC-R3-2's shipped bytes against HC-R3's round-2 plan.
  (b) Supersede or re-scope HC-R3-2 so that no complete node is left on a pending blocker.
  Either way, restate acceptance[1] to cover the future ("no builder dispatches from now on") and name the recorded breach as the one exception.

B2. The objective's cross-cascade hold and its plan-behind-seal check have no acceptance clause and no validation step. Nothing in the contract can fail on them.
- The objective says to hold builders "until cross_cascade.py over every live cascade is clean or each cross-cascade same-file pair is disposed" (METHODOLOGY §2.1b, docs/CASCADE_METHODOLOGY.md:132-151).
- acceptance[0..3] and validation_plan[0..1] never mention cross_cascade.py or a disposition.
- Running `python3 -B .claude/skills/cascade/cross_cascade.py docs/cascades 44-2026-09-08-hardcode-conformance 45-2026-09-08-workflow-autonomy` today gives `RESULT: RED`. Example pairs: HC-R4-2 and HC-R4-3 vs WA-1/2/3/4/5/6/7/9/10/12/WA-R3-13J/WA-R3-6V on crates/hylla-workflow/tests/e2e_golden.rs.
- No disposition is recorded on the seal. Searching HC-SEAL-v2.json for `MERGE ORDER|CEDED SEAM|FOLD` matches only the objective text at line 10.
- No script calls cross_cascade.py (`rg -n cross_cascade .claude/skills/cascade/*.py *.sh` finds no caller). The §2.1b falsifier ("a seal passing while cross_cascade.py … reports an undisposed pair") therefore has nothing to fire it.
- Owed:
  - a validation step that runs cross_cascade.py over every live cascade and requires RESULT: GREEN, or one disposition per pair recorded on the seal;
  - a validation step that runs planner_behind_seal.py <dir> HC-SEAL-v2 and requires OK.

## MAJOR
M1. acceptance[0] says "each of the seven checks". The objective lists seven checks plus two more gates in capitals: planner-behind-seal and cross-cascade. A sweep can therefore report "all seven" and skip both of them silently, which is the exact failure the clause is meant to forbid. Owed: list every check by name, nine in total.

M2. The only tool for the objective's planner-behind-seal check crashes on this directory. `python3 -B .claude/skills/cascade/planner_behind_seal.py docs/cascades/44-2026-09-08-hardcode-conformance HC-SEAL-v2` raises KeyError: 'id' at planner_behind_seal.py:18. The glob on line 16 (`d.glob("*.json")`, Python 3.14) picks up the dotfile `.supervise-status.json`, which has no id. My own rebuild found 0 plan nodes behind the seal, but whoever runs the seal needs a working instrument. The script is outside the seal's paths, so this goes to the orchestrator as a tool defect.

M3. Two discharge timestamps are later than the current clock: HC-R3-plan-qa-falsification-r2 and HC-plan-qa-proof-r2 carry `discharged.ts` 2026-09-14T23:00:00Z, while `date -u` returned 2026-09-14T20:56:20Z. Their "blocker cycle remains unresolved" residuals are also out of date (see the rebuild above).

M4. The record's shape is incomplete: `unknowns` is [], even though the HC-R3-2 breach (B1) and the RED cross-cascade scan (B2) are both known open conditions. Sizing is all zeros, which is fine for a seal.

## Per-acceptance grade (plan level: can each clause be graded, and would its check fire?)
- acc[0] ORACLE (seven checks): SUPPORTED only for the seven checks it names. It does not cover the objective's two extra gates (M1, B2).
- acc[1] GUARD (no builder before the seal): REFUTED. Already false because of 784060bb, and there is no exception clause (B1).
- acc[2] GUARD (every plan-QA twin ordered before the seal, including later ones): SUPPORTED, but only as a check over the records present, not as a proof for every possible twin.
  - check_nodes.py:492-497 builds the set of required twins at run time from every kind=plan record plus every lens with qa_phase=plan. It does not use a copied list, so a twin minted later is caught.
  - check_nodes.py:544 fails the seal when an edge is missing.
  - Stated limit: a twin whose id is not of the form `{plan}-plan-qa-{lens}` and that lacks qa_phase=plan is not required. By my measurement no such twin exists today: all 26 twins follow the id form.
- acc[3] GUARD (re-grade each discharge): the clause can be graded; the 5 discharges can be listed from the `discharged` field. It can fire: two residuals name tests that do not exist, `hc_result_absent_body_node_refused` (HC-R4-2) and `hc_result_declared_output_reaches_downstream` (HC-R4-3). The seal-time lens must report those two findings as unverifiable rather than repaired.

## Observation (not a finding)
HC and HC-R3 are plan nodes with require_children_complete=true. They are joins, so their `status` can only become complete after their children, and those children are behind the seal. That is not a planner stuck behind the seal (their plan-QA twins ran), but the objective's wording "planning to COMPLETE before the seal" should be read as "plan-QA passed", not as the plan node's status.

## ALTERNATIVE HYPOTHESIS CHECK
If the opposite were true (the seal contract is supported and can pass), this evidence would exist:
- Searched for: check_nodes GREEN, or a disposition on the seal for the HC-R3-2 / HC-R2-12 FAIL.
  Found: RESULT: RED (1 FAIL). HC-R3-2's comment rules the blocker must be kept. HC-SEAL-v2.json has no exception clause. → REFUTED
- Searched for: HC-R2-12 not behind the seal, which would make the deadlock go away.
  Found: 33 of 33 builds behind the seal; chain HC-R2-12 → HC-R2-11 → HC-R2-10 → HC-R2-9F → HC-R2-6. → REFUTED
- Searched for: some other tool that enforces cross-cascade disposition, which would make B2 harmless.
  Found: no caller of cross_cascade.py in .claude/skills/cascade; the scan today is RED. → REFUTED
- Searched for: a cycle, orphan, duplicate id, unresolved edge, a plan node behind the seal, or a build outside the barrier, any of which would add to the refutation.
  Found: none (rebuild above). The graph-structure claims hold.
- Conclusion: the graph is sound, but the seal contract cannot be satisfied (B1) and does not grade its own cross-cascade gate (B2). REFUTED.
