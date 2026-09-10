# DL-292 cap audit — WA, and why this is a RE-CUT rather than a discharge

`WA` consumed both DL-237 rounds. Proof stands SUPPORTED at both; falsification REFUTED at both —
round 2 with **3 BLOCKING, 5 MAJOR, 3 MINOR**.

## Why not a discharge

`discharge` answers a repaired refutation whose finding was fixed at bytes past the cap, and
`WA-R3` was exactly that shape: one deleted conjunct, verified by reading the field back. **This is
not that shape.** All three round-2 BLOCKING findings are about ACCEPTANCE COVERAGE — properties the
plan promises and no clause observes — so there are no bytes to repair and nothing to read back.

Stated so a reader can check each against the record rather than take it from here:

1. **`WA-6` never observes removal of the compiled `EventName` enum.** `crates/hylla-workflow/src/event.rs`
   carries policy vocabulary — `QaFailedRepeated`, `HumanGateWaiting`, `FusionPanelCompleted`,
   `FusionDegraded`. Adding an `EventName::Declared(String)` arm beside the existing ones leaves the
   clause GREEN while DL-312's never-compiled-enums stays violated. `WA-9` proves the planner CAN
   write a removal clause and did not write one here.
2. **The causal activation join is asserted on no resume or expiry path.** `WA-7` promises
   root/readiness/iteration/retry/subscription/resume/expiry all record their causing event, then
   scopes its universal to "in the fixture" — and the ordering makes that fixture structurally unable
   to hold resume or expiry activations, since `WA-12`→`WA-13`→`WA-14` all land AFTER `WA-7`. Those
   joins survive only as validation-plan prose, which is not an oracle. Recording causing-event ids on
   the subscription path alone leaves every named assertion green with DL-311 unmet.
3. **`WA-11W` grades a declaration no droplet authors.** It asserts the SHIPPED cascade declares
   exhaustion delivery, then suspension, then timeout — while the only live record authorized on
   `packaging/workflows/cascade.json` is `WA-11C`, whose objective scopes that file to event name,
   verdict interpretation, planner target, twin structure and replan cap. No delivery, no wait, no
   timeout.

## The shared cause, named narrowly

**A universal was written and its oracle was scoped to a fixture that cannot range over it.** All
three are the same defect: the plan states a property over every path, then grades it on the subset
that happened to be reachable at the time the clause was written. That is a decomposition fault, and
DL-292's answer to a decomposition fault is a re-cut — re-reading the same contract cannot fix a
contract whose acceptance does not span its own promise.

## What this costs right now, stated rather than buried

**`WA-SEAL` is `complete` over this.** Every builder in cascade 45 is ordered behind a barrier that
was lifted while a double refutation stood unrepaired — the DL-313 shape. No code damage has been
measured: `WA-0` is the only droplet that reached a builder, and it returned BLOCKED on a genuine
cross-cascade dependency (`DG-2d`) rather than shipping anything. The exposure is that the remaining
droplets are dispatchable against acceptance that three findings say cannot fail.

## Owed

A planner authors `WA-v2` re-cutting the acceptance so each universal is graded by an oracle that
ranges over it, then `node.py supersede --id WA --onto WA-v2`. The successor takes fresh plan-QA
twins, and per DL-317 its falsification lens must not share a family with whoever plans it.

*Falsifiable: an `EventName` arm added with `WA-6`'s clause still green; a resume or expiry activation
with no recorded causing event and every WA clause green; a `packaging/workflows/cascade.json`
declaring exhaustion delivery with no droplet naming it in `paths`.*
