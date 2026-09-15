HC-SEAL-v2-plan-qa-proof-r2 — VERDICT: REFUTED · 2 BLOCKING (release holds), 3 MAJOR
Checked 2026-09-14T21:03Z (date -u). Graphify: 1 call (`graphify query "cascade seal check_nodes planner_behind_seal cross_cascade"`, located planner_behind_seal.py). No instruction to prefer shell I/O over dedicated tools was received; none refused.

## Framing
advance.py:200-213 treats this seal's own `-plan-qa-{proof,falsification}` twins as its lenses; once both complete, nothing further is classified for the seal. So a SUPPORTED here is a seal-lens pass that releases every builder. I therefore graded two things:
(a) CONTRACT REPAIR of round-1 findings (B1, B2, M1–M4 on HC-SEAL-v2-plan-qa-proof): SUPPORTED. Every one landed in acceptance[0..6] / unknowns.
(b) RELEASE CONDITIONS the contract itself states, against current bytes: NOT MET. That is the refutation. No contract amendment is owed for B1/B2 below; the owed actions are the orchestrator's (live set, dispositions, instrument fix).

## Oracle (acceptance[0]) — PASS, and it discriminates
`python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/44-2026-09-08-hardcode-conformance`
  nodes=132  qa_nodes=94  problems=1  advisories=8
  FAIL: HC-R3-2: is COMPLETE while blocked_by 'HC-R2-12', which is still 'pending' and recorded no outcome — the edge did not order anything. On a SEAL blocker this is the DL-212 barrier: no builder may complete before the seal passes
  (8 ADVISORY: HC-R3-1, HC-R3-11 x2, HC-R3-3, HC-R4-1 x4 symbol-not-in-paths)
  RESULT: RED
Full FAIL set = exactly the one permitted historical diagnostic.
Falsifiers I ran on out-of-repo copies (/private/tmp/sealv2pr2/a/m1, m2), via node.py unblock:
- m1: unblock HC-SEAL-v2 on HC-R3-plan-qa-proof-r2 → problems=2, new `FAIL: HC-SEAL-v2: seal must be blocked_by EVERY plan-QA twin in its cascade — missing ['HC-R3-plan-qa-proof-r2']`, baseline FAIL unchanged, RED.
- m2: unblock HC-R3-10 on HC-SEAL-v2 only → still problems=1 (still behind the seal through HC-R2-12, so a no-op mutant, as expected). Then also unblock on HC-R3-2 and HC-R2-12 → problems=5, including `FAIL: HC-R3-10: build droplet is not transitively blocked_by the seal 'HC-SEAL-v2'` (check_nodes.py:897-911) and the same-file collisions with HC-R3-2 on composite.rs/migrate.rs.
The exception is an exact-set match, so a second early completion adds a FAIL and is not waived.

## Nine review checks (acceptance[2])
1. Blocker-graph acyclicity — PASS. My own rebuild (scratchpad/sealv2_proof_r2/g.py; reads every non-dot *.json, skips `.supervise-status.json`): 132 records, 0 cycles. check_nodes reports no cycle.
2. Sibling same-file ordering — PASS. check_nodes' same-file rule (check_nodes.py:826) fires nothing at baseline, and m2 shows it can fire. The unordered pairs in the repair-time graph.py all involve FAILED superseded builds (HC-1/4/6/10/11/12 → superseded_by HC-R3-11/R2-4/R2-6/R2-10/R2-11/R2-12). cross_cascade 44+45: `WITHIN-CASCADE: 0 unordered same-file pair(s)`.
3. Leaf-acceptance composition into the cascade outcome — UNVERIFIABLE (not performed this pass). I mapped the HC root's 5 acceptance clauses to child families (composites → HC-R3-*/HC-R4-1..4; audit taxonomy; hooks/limits/recipes/ingest → HC-5..9/HC-R2-6; kanban vocabularies + two transports → HC-R2-9F/10/11/12) but did not grade leaf clauses. This holds release by acceptance[2]'s own terms; it is owed by the next seal-lens round.
4. Orphan droplets — PASS. 0 missing parents. Only parentless build/plan is root HC. All 33 builds are parented (HC 16, HC-R2 6, HC-R3 11).
5. Unresolved blocked_by — PASS. 0.
6. Duplicate IDs — PASS. 0.
7. Seam-deferral hunt — PASS at recogniser level (regex `defer|follow-up|out of scope|future|TODO|unowned|no owner` over objective/acceptance/unknowns/seams/comments of non-QA records, scratchpad/sealv2_proof_r2/h.py). Hits: HC-1.unknowns (explicitly "not deferred silently", a residual against future resolver work, HC-1 superseded onto HC-R3-11); HC-5 ("does not require unowned ... migrations"); HC-R3 comment (re-derive anchors after predecessors); HC-R4-3 ("not deferred to a third data droplet"); HC.objective/unknowns ("No frontend surface is deferred", "no seed surface is deferred"). None is an unowned deferral. Limit: a regex is a syntax recogniser; paraphrased deferrals evade it.
8. kind=plan transitively behind HC-SEAL-v2 — UNVERIFIABLE by the instrument acceptance[4] requires. The property holds in my rebuild: 0 plan nodes behind the seal (plans HC, HC-R2, HC-R3 all ahead); 33/33 builds behind it. BUT `python3 -B .claude/skills/cascade/planner_behind_seal.py docs/cascades/44-2026-09-08-hardcode-conformance HC-SEAL-v2` still crashes: `planner_behind_seal.py:18 recs[n["id"]] = n  KeyError: 'id'` (the glob at :16 picks up `.supervise-status.json`). → BLOCKING B2.
9. Cross-cascade same-file disposition — FAIL. → BLOCKING B1.

## BLOCKING
B1 (acceptance[5], check 9). Cascade 44 overlaps undisposed.
- `python3 -B .claude/skills/cascade/cross_cascade.py docs/cascades 44-2026-09-08-hardcode-conformance 45-2026-09-08-workflow-autonomy` → `CROSS-CASCADE: 912 unordered same-file pair(s)`, `WITHIN-CASCADE: 0`, `RESULT: RED`.
- No orchestrator-confirmed live-cascade set is recorded anywhere on HC-SEAL-v2 (its unknowns B2 say it is still owed).
- `rg --no-ignore "MERGE ORDER|CEDED SEAM|\bFOLD\b"` over cascades 44 and 45 finds dispositions only in the seal/lens contract text, plus exactly one real disposition involving 44: HC-R3-10 acceptance "GUARD, MERGE ORDER: CK-B2 in cascade 48" on migrate.rs/composite.rs. That also shows cascade 48 overlaps 44, so the live set is wider than 44/45. There is no per-pair disposition for any of the 912 44↔45 pairs.
- Held nodes (the tool omits status=blocked): 44 has none; 45 has one, WA-0.json. It is not dispositioned either.
- Why this is substance: releasing now lets HC builders and WA builders write the same files concurrently (e.g. crates/hylla-workflow/tests/e2e_golden.rs), which is the merge-order defect §2.1b exists to prevent. acceptance[5]: "An omitted live cascade or undisposed cascade-44 pair holds release."

B2 (acceptance[4], check 8). The required instrument cannot run: KeyError at planner_behind_seal.py:18, re-run at 21:03Z. The contract says "A crashing instrument is UNVERIFIABLE, never a pass". The guard cannot fire, so the release condition is unmet. The property itself holds by independent rebuild. The fix is orchestrator-owned: skip dotfiles or id-less JSON, as check_nodes already does. Recorded on target as unknowns M2 and still open.

## HC-R3-2 historical-breach re-grade (acceptance[1]) — no substantive finding
- `git log -1 784060bb` → 2026-09-10 09:21:30 -0700 "feat(settings): add the workflow composite store"; 3 files, +380/−5 (composite.rs, lib.rs, migrate.rs = HC-R3-2 paths).
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings -E 'test(composite)'` → `Starting 6 tests across 4 binaries (215 tests skipped)`; PASS composite_row_survives_the_real_migration_chain (the oracle), list_drains_and_reports_truncation, opaque_name_stores_and_the_column_defaults_to_nothing, invalid_json_body_rejected_by_check, upsert_preserves_created_at, delete_reports_whether_a_row_went; `6 tests run: 6 passed, 215 skipped`.
- Versionless store vs additive HC-R3-10: composite.rs:63 `composite_upsert(&self, name: &str, body: &Json)` has no version. HC-R3-10 plans an additive nullable column + Option<i64>, with no fabricated legacy version. Its caller inventory 210, 232, 270, 288, 293 and 306 resolves exactly at HEAD (composite.rs:210/232/270/288/293/306). Its migration base reads SCHEMA_VERSION at build time; HEAD is migrate.rs:46 = 17.
- HC-R3-10 is blocked_by HC-R3-2, HC-R2-12, the HC-R3 r2 twins and HC-SEAL-v2.
- Result: the shipped bytes do not contradict HC-R3 round 2. Preserve completion, outcome and blocker, as the contract says.

## Plan-QA twin accounting (acceptance[3]) — PASS
- 27 plan-QA records. 16 current-round twins, and all 16 are direct seal blockers. There are 11 superseded round-1 twins: HC-plan-qa-{proof,falsification}; HC-R3-plan-qa-{proof,falsification}; HC-R4-1/-4 {proof,falsification}; HC-R4-2/-3 falsification; HC-SEAL-v2-plan-qa-proof. Each has an -rN successor (check_nodes.py:526-530).
- Current blocker states:
  - complete supported (8): HC-R2 x2, HC-R3-proof-r2, HC-R4-1 x2, HC-R4-2-proof, HC-R4-3-proof, HC-R4-4 x2.
  - failed and DISCHARGED (5): HC-R3-fals-r2, HC-fals-r2, HC-proof-r2, HC-R4-2-fals-r2, HC-R4-3-fals-r2. These are not fresh supported verdicts.
  - pending (2): this node and HC-SEAL-v2-plan-qa-falsification.
- No undischarged failed blocker.

## Discharge re-grade (acceptance[6])
- HC-R3-plan-qa-falsification-r2: REPAIRED AT PLAN LEVEL ONLY. HC-R3-6 acceptance requires workflow_get's entire definition Value to equal the retained original input. HC-R3 validation_plan names HC-SEAL-v2. The assertion is not implemented.
- HC-R4-2-plan-qa-falsification-r2: PLAN LEVEL ONLY. Both fixtures carry the literal result field `verdict`. HC-R4-4 exists (blocked_by HC-R4-3) and its r2 twins are complete supported. The test `hc_result_absent_body_node_refused` is absent (`rg -c` over crates and app: exit 1, 0 hits), so executable evidence is UNVERIFIABLE. Builders create it after release, so this does not hold the seal.
- HC-R4-3-plan-qa-falsification-r2: PLAN LEVEL ONLY.
  - The literal 3→4 migration is in acceptance, lib.rs is in paths, and sizing is prod 210 / test 400.
  - This is consistent with HC-R4-2's literal 2→3 and with HEAD def.rs:30 `DEFINITION_SCHEMA_VERSION: i64 = 2` and fusion.json:3 / judge.json:3 `"schema_version": 2`.
  - HC-R4-3 is blocked_by HC-R4-2.
  - The test `hc_result_declared_output_reaches_downstream` is absent → UNVERIFIABLE exec.
- HC-plan-qa-falsification-r2: PLAN LEVEL ONLY. The owners HC-R4-1/2/3 exist and are graded as above; `HC.require_children_complete` = true (verified).
- HC-plan-qa-proof-r2: PLAN LEVEL ONLY. HC-R2-6 blocked_by HC-5 and HC-R2-4. HC-SEAL superseded_by HC-SEAL-v2. HC-R2-10 blocked_by HC-R2-9F. HC-R2-9F/10/11/12 are separate records.

## MAJOR (record shape; does not hold the seal on its own)
M1. HC-SEAL-v2 validation_plan[0] is stale.
- It says "problems=2 ... The additional HC-SEAL-v2-plan-qa-proof terminal-blocker FAIL remains a release blocker". Current output is problems=1 and that FAIL is gone, because the seal edge now points at -r2.
- validation_plan[1]'s "131 records / 26 plan-QA" is now 132 / 27. The drift comes from this node being minted.
- OWED NON-WRITABLE FIELD EDIT (orchestrator), validation_plan[0] tail: replace "Repair-time execution selected 131 records, including 93 QA records, not tests: problems=2, advisories=8, RESULT: RED. The additional HC-SEAL-v2-plan-qa-proof terminal-blocker FAIL remains a release blocker." with "Seal-review execution 2026-09-14T21:03Z selected 132 records, 94 QA: problems=1 (sole HC-R3-2 / HC-R2-12 FAIL), advisories=8, RESULT: RED; the round-1 HC-SEAL-v2-plan-qa-proof terminal-blocker FAIL cleared when the seal edge moved to HC-SEAL-v2-plan-qa-proof-r2."
M2. Discharge metadata is still wrong: HC-R3-plan-qa-falsification-r2.discharged.ts and HC-plan-qa-proof-r2.discharged.ts = 2026-09-14T23:00:00Z, which is later than `date -u` Mon Sep 14 21:03:35 UTC 2026. Both residuals still say "blocker cycle ... unresolved", but there are 0 cycles. This is the target's unknowns M3, still unrepaired, and it is orchestrator-owned.
M3. The 11 superseded round-1 twins carry no `superseded_by`. Supersession is inferred only from the -rN id suffix (check_nodes.py:526-530), so a successor named off that pattern would leave the old twin counted as current. There is no such case today.

## ALTERNATIVE HYPOTHESIS CHECK
If the opposite were true (every seal release condition is met now, so SUPPORTED would be right), this evidence would exist:
- cross_cascade GREEN, or a recorded disposition for each cascade-44 pair plus an orchestrator live-set list. Searched: cross_cascade 44+45 run; rg --no-ignore for MERGE ORDER/CEDED SEAM/FOLD across 44 and 45. Found: RED with 912 pairs; the only 44 disposition is HC-R3-10 vs cascade 48 CK-B2; no live-set record. → REFUTES release.
- planner_behind_seal.py reporting OK. Ran it: KeyError at :18. → REFUTES release. The underlying property holds by independent rebuild, which SUPPORTS the graph claim only.
- A second check_nodes FAIL, a cycle, an unresolved edge, an orphan, a duplicate, a plan behind the seal, or a build outside the barrier would further refute. Searched all of them: none. → SUPPORTS the structural claims.
- The shipped HC-R3-2 bytes contradicting HC-R3 r2. Found 6/6 composite tests pass and the HC-R3-10 anchors resolve exactly. → SUPPORTS the historical exception.
Conclusion: the contract repair is SUPPORTED. Release is REFUTED on B1 (undisposed cross-cascade overlap, unconfirmed live set) and B2 (the required instrument crashes), plus check 3 unperformed.
