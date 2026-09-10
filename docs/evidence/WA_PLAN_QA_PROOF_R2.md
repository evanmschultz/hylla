VERDICT: SUPPORTED · node `WA-plan-qa-proof-r2` · 0 BLOCKING, 4 MAJOR, 4 MINOR
recorded: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/45-2026-09-08-workflow-autonomy/WA-plan-qa-proof-r2.json` (full per-finding evidence in `outcome.evidence`, 11 entries)

Clause `wa_capability_coverage` holds: all 11 capabilities in `WA.json:9` map to a non-retired leaf with a named falsifiable assertion; the four explicitly-named owners (durable causal join WA-7, restart-safe suspension WA-12, resume-without-re-execution WA-13, bounded unanswered wait WA-14) are present. r1's BLOCKING is repaired — `WA-11C.json:23` and `WA-7.json:37` both kill the output-driven-loop/timestamp-predecessor counterexample. 21 existing anchors resolve, 8 planned-new consistently absent, all symbol premises re-derived true.

Findings, by severity:

- MAJOR-1 | `WA-11.json:22-28` | acceptance array still lists `declared_policy_trace` + 4 GUARDs | contradicts `WA-11.json:10` ("owns no remaining implementation or acceptance"); retired by hand, zero `superseded_by` in cascade 45 vs 84 records elsewhere. No stranded dependent; all five clauses re-homed. OWED NON-WRITABLE FIELD EDIT: `node.py supersede docs/cascades/45-2026-09-08-workflow-autonomy --id WA-11 --onto WA-11C`.
- MAJOR-2 | `WA-11P.json:21` | "a scripted agent's message reaches the independently observed peer…" | no production agent-to-peer messaging route located; WA-11P owns 0 prod paths/LOC and no other leaf owns the route; also outside `WA.json:9`'s objective list.
- MAJOR-3 | `WA-7.json:10` vs `:37` | universal over seven activation paths instrumented only by "every executed activation in the fixture" — ENUMERATION tier; nothing makes an uninstrumented activation site fail to compile.
- MAJOR-4 | `WA-0.json:13-15`, `:32` | WA-1 blocked_by WA-0 with empty path intersection, propagating an external stall: `DG-2` failed, `DG-2d` pending, 8 DG sub-droplets pending — WA-0 not dispatchable, 15 leaves behind it.
- MINOR-1 `WA-9.json:13-16` WA-8 edge unearned (empty intersection) · MINOR-2 all 8 `check_nodes` advisories are literal-token false positives · MINOR-3 `WA-2.json:28` zero-cap sub-clause already green at `validate.rs:277,282` · MINOR-4 `WA.json:16` "pass before dogfood" has no owner.

Notable non-finding, byte-checked: `crates/hylla-cli/tests/workflow_run_executes.rs:221` already joins reported `run_id` to the event log, but `:216-219` states no route is declared and the agent step spawns nothing — WA-0's agent-bearing completed-step join is a real delta, not a rebuild.

`brief.py` render was refused by the persona allowlist gate; I graded from records directly. No shell-I/O-preferring instruction was received this session.
