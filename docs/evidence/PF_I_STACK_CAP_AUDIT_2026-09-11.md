# DL-292 audit — the plan-QA cap on PF-I-STACK (cascade 49)

`PF-I-STACK` consumed both DL-237 rounds. Round 1: proof SUPPORTED, falsification REFUTED (1 BLOCKING —
false workflow header comments unowned). Round 2: proof SUPPORTED (0 BLOCKING, 4 MAJOR), falsification
REFUTED (2 BLOCKING, 1 MAJOR). Round 1's BLOCKING is CLOSED in round 2.

## What the cap found — one systemic cause, not two bad rounds

The round-1 repair answered a single missing-owner finding by expanding the node into 13 sub-plans and 2
leaves. Round 2 then found that the expansion is where the new defects live:

1. **The coverage program checks record LABELS, not work.** Retyping 12 selection planners as `build` and
   one as `research` — adding nothing — made `--leaves` pass. An oracle that a relabel satisfies cannot fail
   for the reason it exists.
2. **The probe-delta check is declared-value readback** (methodology §6.1 shape 3): it compares a hash to a
   literal and derives its expected sets from the same delta comment, so an invented package passed.
3. **Over-decomposition (HYLLA.md §3, SEEK THE SIMPLEST SOLUTION):** `PF-ST-FE-01`..`08` and
   `PF-ST-FE-DELTA` are arbitrary lock-order partitions of ONE generated-lock population sharing one oracle.

**The shared cause:** the repair added structure to satisfy a coverage rule, and then needed a program to
prove the structure covered itself — a self-referential oracle over a partition that should not exist.

## Disposition

Supersede `PF-I-STACK` onto a re-cut `PF-I-STACK-v2` with fresh round-1 twins (DL-292, and the 2026-09-08
round-accounting ruling). The re-cut must: merge the FE-01..08 + FE-DELTA partitions into ONE FE
lock-selection unit, splitting only on real co-resolution families; keep `PF-ST-FE-RISKS` separate (distinct
compatibility observables); keep `PF-ST-WORKFLOW-METADATA` (it closed round 1's BLOCKING); make any coverage
check range over EXECUTED evidence — archived lock bytes hashed, risk owners required to be executable
probes — never over record kinds or declared values.

*Falsifiable: a re-cut whose coverage check still passes on a record-only relabel or an invented package; FE
lock partitions that still share one oracle.*
