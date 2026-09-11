# DL-292 audit — four PF-I-STACK-v2 sub-plans capped on one cause (cascade 49)

After two plan-QA rounds each: `PF-ST-RUST` passed both lenses; `PF-ST-ACTIONS`, `PF-ST-NODE-POLICY`,
`PF-ST-FE-RISKS` and `PF-ST-FE-LOCK` are refuted at the DL-237 cap. This follows the earlier cap on
`PF-I-STACK` (`docs/evidence/PF_I_STACK_CAP_AUDIT_2026-09-11.md`) and its re-cut.

## The systemic cause — one object, refuted six times across rounds

Every BLOCKING in round 2 lands on the same hand-written JavaScript coverage program embedded in the
`PF-ST-COVERAGE` record, not on the pin work itself:

- ACTIONS: occurrence coverage is vacuous — 14 family labels stand in for 28 occurrences and replay reads
  one declared target, so omitted release/coverage occurrences cannot fail it; a leaf owning labels plus
  one risk skips production-byte binding, and literal non-production bytes passed.
- NODE-POLICY: the same labels-plus-one-risk bypass; selection evidence derives its expectation from the
  target bytes it grades (methodology §6.1 shape 3).
- FE-LOCK: replay accepts any single target and a boolean distinguishing arbitrary bytes — a corrupted
  `pnpm-lock.yaml` still printed `PASS`.
- FE-RISKS: split verdict; the proof lens's BLOCKING again rests on the oracle's evidence contract.

Each repair round added special cases to the program and the next round found the next spelling. That is
methodology §2.9b's non-converging series: the domain (arbitrary record-shaped evidence graded by a
program the planner also writes) admits no total recogniser, and extending it is an infinite tail.
HYLLA.md §3 (SEEK THE SIMPLEST SOLUTION) names the answer: the program is a design standing in for tests.

## Disposition

Supersede the four capped sub-plans onto re-cut successors with fresh round-1 twins, and REMOVE the
coverage program from every acceptance clause. Coverage is proven by EXECUTED EVIDENCE the lenses can
re-run, not by a self-grading program:

1. Each pin change carries its own executed probe (the compatibility observable for its risk), run by a
   build/probe persona and captured verbatim.
2. `PF-V`'s final reconciliation diffs the ACTUAL pins in the tree after the bumps against the PF-R
   ledgers (`docs/evidence/PF-R_PIN_LEDGER_2026-09-11.md` + supplement) — every occurrence, including
   release and coverage workflows and `app/pnpm-workspace.yaml` — and fails on any unaccounted pin.
3. Structural completeness (no open descendant, seal reachability, shared files) stays with
   `check_nodes.py`.

`PF-ST-COVERAGE` keeps its archived inventory (the counted ledger data) as evidence; its program is no
longer an oracle. Also fix the §7.0b violations both proofs named: plan nodes (`PF-ST-NODE-POLICY` →
`PF-ST-RUST`, `PF-ST-FE-RISKS` → `PF-ST-NODE-POLICY`) must not block on plan nodes; order the DROPLETS.

*Falsifiable: a re-cut acceptance clause that still names the coverage program as its oracle; a plan node
blocked on a sibling plan node; a pin changed with no executed probe or no PF-V reconciliation row.*
