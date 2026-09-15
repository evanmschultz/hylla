VERDICT: SUPPORTED · WA-SEAL-v4-plan-qa-proof (plan-QA PROOF) · 0 BLOCKING, 2 MAJOR, 2 MINOR

Graphify calls: 2 run (CLI `graphify query "workflow spawn input route resolution cli workflow.rs"`; CLI `graphify explain "spawn_inputs"` -> ambiguous, routes.rs / production_compose.rs). A third invocation was part of a compound command the rundir gate rejected and never ran. Real bytes after that: node.py show, Read, rg, jq, and read-only scratch scripts (wasealv4_proof/sweep.py, sweep2.py, disch.py, defer.py, cap.py). They load records and write nothing.
Shell-I/O override directive: NONE received this session. Two of my own compound Bash calls were refused by rundir_gate as "shell-mediated file write" (a `2>/dev/null` redirect and a `cp`). Neither ran, and I used no workaround beyond dropping the redirect.
Record read in full: WA-SEAL-v4, including comments (1, 2026-09-14T21:31:55Z). WA-SEAL-v3 round-2 lens outcomes read for regression context only; not relied on as evidence.

## VALIDATION PLAN
[1] `python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/45-2026-09-08-workflow-autonomy` -> `nodes=278  qa_nodes=211  problems=0  advisories=21` / `RESULT: GREEN`. All 21 advisories are duty-shaped GUARD or reference-only symbol advisories. PASS.
[2] blocked_by graph re-derived from all 278 record files (sweep.py), not from planner edge lists. Selection: 278 files = 59 build (50 pending, 1 blocked WA-0, 9 failed+superseded), 1 probe, 3 plan, 4 seal, 110 qa-falsification, 99 qa-proof (kind/status counter in sweep output). Live (superseded_by null) build/probe = 51 (WA-R3 30, WA-v2 21).

## SEVEN CHECKS
1. Blocker graph acyclic: DFS over every blocked_by edge found 0 cycles. PASS.
2. Sibling droplets sharing a file without blocked_by: every pair of the 51 live build/probe records was checked (a stricter superset of per-parent siblings), with transitive reach in either direction. 0 unordered shared-path pairs. PASS. The 100+ raw collisions in the unfiltered pass involve only superseded records (WA-13, WA-14, WA-R3-13, WA-R3-13A, WA-R3-14, WA-R3-14V, WA-v2-S, WA-11, WA-11W).
3. Leaf acceptance composes into WA-v2's outcome: WA-v2.validation_plan[0] jq recogniser run verbatim over `docs/cascades/45-.../*.json` (278 files) printed `true`, exit 0. It checks 51 rows, 51 unique labels, each row's owner live, build/probe, under WA-v2 and carrying exactly one matching assertion key, owner set == live descendant set (my independent count is also 51), plus required authoring paths. RANGES tier over the live-record production set; record coverage only, not runtime semantics, as WA-v2's own comment states. The three cap-audit defects are answered structurally: WA-R3-6E acc[0] walks every .rs under crates/hylla-workflow/src with no allowlist for `enum EventName`, a syntax recogniser whose limit is stated; WA-R3-6V owns declared events. WA-v2-C `seven_path_exact_causal_join` names resume and expiry labels and is transitively after WA-R3-13B, 14T, 14R, 14X, 7D, 12, 11W and 11K (cap.py, all True). WA-R3-11W acc[0] drives the two cascade.json variants it authors, and the recogniser requires cascade.json in its paths. PASS.
4. No orphan droplets: 0 unresolved parents. The parent=null records are only root plans/seals, their QA twins, and superseded WA-11W/13/14. Every live build/probe is under WA-v2 or WA-R3 (under WA-v2). PASS.
5. Every blocked_by resolves: 0 unresolved. PASS.
6. No duplicate id: 278 files, 278 ids, every filename == id. PASS.
7. Seam-deferral hunt: I scanned objective/acceptance/unknowns/validation_plan of live non-QA records for defer/owned by/belongs to/moved to naming an id (defer.py), and read every `seams` entry.
   - External: `crates/hylla-cli/src/cmd/workflow.rs:232` `// EMPTY by design` and `:234` `spawn_inputs: HashMap::new(),` (rg-verified). Owner is cascade 38 DG-2d, status `pending`, outcome null (node.py show). Disclosed on WA-v2 seams and WA-R3, not discharged.
   - Internal deferrals all name a live owner that carries the obligation. WA-10 -> WA-R3-10S `seed_rows_preserved`. WA-R3-6V -> WA-R3-6S. WA-R3-13I -> 13J (serialization) and 13D (pin). WA-R3-14T -> 14M/N/O/P. WA-R3-1K -> WA-1, whose acc[0] carries the undeclared-name / contract typed failure. WA-R3-11W -> WA-8 `escalation_delivery_receipt`. WA-R3-13K -> 13M. 13K is blocked_by 13M. PASS, except MINOR 2.
   Extra objective check: `python3 -B .claude/skills/cascade/planner_behind_seal.py <dir> WA-SEAL-v4` -> `OK — no kind=plan node is transitively behind WA-SEAL-v4`. My traversal agrees: 174 nodes behind the seal, 0 plan. All 51 live build/probe are behind the seal (0 not behind). Live plans WA-v2 and WA-R3 are pending and not behind it. The only live seal is WA-SEAL-v4. No builder is in_progress or complete; WA-0 is `blocked`.

## ACCEPTANCE CLAUSES
[0] ORACLE (seven checks reported by name): gradeable, and each check has an instrument above. SUPPORTED.
[1] GUARD forward barrier: all 51 live build/probe are transitively behind WA-SEAL-v4. 0 builders started. SUPPORTED.
[2] GUARD latest-round twins ordered + created-time comparison: PARTIAL, see MAJOR 1. Every live target's latest SEALING twin is ordered: the 48 blockers cover 26 twinned live targets. The created-time comparison over the 26 live leaves without their own pair found 0 findings. Newest such WA-v2 leaf is WA-v2-C at 2026-09-10T18:52:48Z, before WA-v2's newest plan-QA outcome 2026-09-12T22:01:12Z. Newest such WA-R3 leaf is 2026-09-10T14:56:19Z, before 2026-09-10T16:24:52Z.
[3] GUARD merge order: re-derived live builds with `crates/hylla-cli/src/cmd/workflow.rs` in paths = 15: WA-1, WA-2, WA-3, WA-4, WA-5, WA-6, WA-7, WA-9, WA-10, WA-12, WA-R3-13B, WA-R3-13D, WA-R3-13G, WA-R3-13J, WA-R3-13L. That matches the clause exactly. DG-2d is pending. SUPPORTED as list; see MAJOR 2 for the count prose.
[4] GUARD discharge re-grade. All 8 discharges were re-graded against current records (disch.py). None of the findings still holds:
   - WA-R3-plan-qa-falsification-r2: WA-7 acc[0] `declared_activation_causal_join` carries no replay/idempotency conjunct. WA-7 vp[4] says "WA-R3-7D alone owns replay/live overlap"; WA-R3-7D acc[0] = `replay_live_overlap_activates_once`. Does not hold.
   - 13D-f-r2: 13D acc[0] replaces CURRENT with a boolean-requiring declaration, and asserts ResponsePayloadInvalid at the exact path. The kind matrix is on 13I (`response_kind_matrix`), the version golden on 13J. 13D blocked_by 13J. Does not hold.
   - 13F-f-r2: vp[0] `cargo nextest run -p hylla-runtime --lib` for `losing_response_does_not_advance`. The race moved to 13K; 13F blocked_by 13K. Does not hold.
   - 13G-f-r2: acc[0] grants A and excludes U as an exact element, with a proper-prefix pair. Producer 13L; 13G blocked_by 13L. DL-327 exists (docs/MVP_DECISIONS_LOG.md hit). Does not hold.
   - 13I-f-r2: acc[0] is an external integration test `crates/hylla-workflow/tests/response_kind_matrix.rs` importing public `hylla_workflow::validate`/`def`. `pub mod def;` at crates/hylla-workflow/src/lib.rs:51 and `pub mod validate;` at :58 (rg-verified). Does not hold.
   - 13K-f-r2: targeting is on 13M `claim_changes_only_addressed_wait`. 13K acc[1] defers targeting to 13M; 13K blocked_by 13M; 13F blocked_by 13K. Does not hold.
   - 13L-f-r2: acc[0]/[1] fix per-wait placement (DL-327). vp[2] has the CURRENT-lookup falsifier and decoy falsifiers; 13J retains the golden. Does not hold.
   - 14T-proof-r2: acc[1] names four components. vp[4] falsifier (4) always runs baseline target X, and the Y variant must fail. Does not hold.
   Every named test is prospective (the records measure exit 101 or selected 0). That is correctly disclosed, not claimed GREEN.

## MAJOR 1 — acceptance[2] "a DISCHARGED refutation stays ordered" is false against WA-SEAL-v4's own blocked_by
None of the 8 discharged refutations is in WA-SEAL-v4.blocked_by, directly or transitively (cap.py):
- WA-R3-plan-qa-falsification-r2
- WA-R3-13D-plan-qa-falsification-r2
- WA-R3-13F-plan-qa-falsification-r2
- WA-R3-13G-plan-qa-falsification-r2
- WA-R3-13I-plan-qa-falsification-r2
- WA-R3-13K-plan-qa-falsification-r2
- WA-R3-13L-plan-qa-falsification-r2
- WA-R3-14T-plan-qa-proof-r2

WA-SEAL-v3.blocked_by carried all 8. WA-R3-plan-qa-falsification-r2 had been explicitly RESTORED there after a round-1 MAJOR (WA-SEAL-v3 comment "the discharged WA-R3-plan-qa-falsification-r2 edge restored"). So the successor mint regressed a repaired finding. check_nodes cannot see this: check_nodes.py:534 treats failed twins as `dead` (exempt from the seal-wiring rule), and :632-633 skips discharged blockers.

Why MAJOR, not BLOCKING (DL-316): these 8 are terminal, and a discharged blocker never gates. All 8 findings are re-graded above as no longer holding, so no builder's code or oracle changes. The loss is traceability of the disposition on the barrier record.

OWED (orchestrator, on WA-SEAL-v4): `node.py block <dir> --id WA-SEAL-v4 --on <id>` for each of the 8 ids above. rule_blocker_is_not_terminal already skips discharged deps (check_nodes.py:632), so this stays GREEN.

## MAJOR 2 — acceptance[3] count prose stale: "the ten records without their own DG-2d line"
The actual count is 11. Of the 15 seam builders, these lack any `DG-2d` text (sweep2.py, whole record including comments): WA-1, WA-2, WA-3, WA-4, WA-5, WA-6, WA-7, WA-9, WA-10, WA-12, WA-R3-13J. WA-SEAL-v3-plan-qa-falsification-r2 reported the same eleven; the successor fixed the list but not the count. The binding enumeration of 15 is correct and re-derive-before-dispatch governs, so no dispatch changes. Record shape only.

OWED NON-WRITABLE FIELD EDIT (WA-SEAL-v4.acceptance[3]): replace "so the ten records without their own DG-2d line" with "so the eleven records without their own DG-2d line (WA-1, WA-2, WA-3, WA-4, WA-5, WA-6, WA-7, WA-9, WA-10, WA-12, WA-R3-13J)".

## MINOR 1 — outcome.ts earlier than created
- WA-v2-plan-qa-proof-r2: created 2026-09-12T21:59:35Z, outcome.ts 2026-09-12T00:00:00Z.
- WA-R3-14N-plan-qa-proof and WA-v2-S2-plan-qa-proof: created 2026-09-14T19:13:29Z/19:13:30Z, outcome.ts 2026-09-14T00:00:00Z.

These are date-only stamps padded to midnight. They do not change acceptance[2]'s created-time result: WA-v2's governing newest outcome is falsification-r2 at 22:01:12Z. But a max-outcome comparison that trusted them would be off by up to a day.

## MINOR 2 — WA-R3-7C acc (STATED COVERAGE LIMIT) names two owners for the decoy
It names "WA-7's fixture-wide join and ... WA-v2-C" as decoy-cause owners. WA-7 vp[3] disclaims that decoy ("graded ONCE, by ... WA-v2-C"). The real owner WA-v2-C is live and named, so no seam is orphaned. The citation of WA-7 is inconsistent.

## ALTERNATIVE HYPOTHESIS CHECK
If the opposite conclusion were true (the seal cannot hold, or its sweep over-claims), what evidence would exist?
- Searched for: a live build/probe not behind WA-SEAL-v4. A plan transitively behind it. A cycle, dangling edge, duplicate id, or unordered live shared-path pair. The root recogniser printing false, or owner-set inequality. A live leaf newer than its governing plan-QA outcome with no pair. A live target whose latest twin is refuted and undischarged, or pending and unordered. A discharged finding still present in current acceptance bytes. A deferral naming a superseded or non-owning id. A seam builder list diverging from the records. DG-2d complete (which would make the hold moot) or the spawn_inputs anchor gone.
- Found: 0 unbarriered live leaves. 0 plans behind (planner_behind_seal.py OK). 0 cycles, unresolved edges or duplicates. 0 unordered live shared-path pairs. jq recogniser `true`/exit 0. 0 created-time findings. Every live target's latest sealing twins are ordered. Undischarged refuted latest rounds exist only on superseded targets (WA, WA-R3-13A, WA-R3-14V, WA-v2-S, WA-SEAL-v2, WA-SEAL-v3). All 8 discharges re-graded as not holding. Deferrals all resolve to live owners. Seam list = 15, exact. DG-2d `pending`; anchor at crates/hylla-cli/src/cmd/workflow.rs:232/:234. Real defects found are record-shape only (MAJOR 1: 8 discharged edges missing; MAJOR 2: "ten" should be "eleven").
- Conclusion: REFUTED (the opposite hypothesis). The sweep claims are supported; two owed record repairs do not hold the seal under DL-316.

git status --short: empty. No source or record mutation; no listening socket.
