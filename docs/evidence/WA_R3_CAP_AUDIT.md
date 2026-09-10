# DL-292 audit — the plan-QA cap on WA-R3, and why the seal opens

`WA-R3` consumed both DL-237 rounds. Round 2: proof **SUPPORTED, 0 BLOCKING**; falsification
**REFUTED, 1 BLOCKING**.

## The single round-2 BLOCKING, and its disposition

`WA-R3-7D.json:10` stated that the idempotency property *"was carried inside WA-7's causal-join
clause, which made that clause reddenable by two independent mutations. WA-7's clause is trimmed of
it by an owed edit recorded on WA-R3."* **The owed edit did not exist** — `WA-R3.comments` was
empty — and the clause was not trimmed. So `WA-7` and `WA-R3-7D` both graded one property, leaving
`WA-7`'s clause with two oracles and no ability to discriminate which mutation reddened it.

**That met the DL-316 substance bar and correctly held the seal.** It is now REPAIRED at bytes: the
conjunct *"and overlapping replay/live delivery produces one logical activation per
event-rule-target-instance key"* is removed from `WA-7.acceptance[0]`, leaving that property owned
solely by `WA-R3-7D`'s `replay_live_overlap_activates_once`.

## Why this is a discharge and not a supersession

DL-292 exists for a contract refuted TWICE for the SAME systemic cause — a plan that needs re-cutting
rather than re-reading. **That is not this shape.** Round 1 raised four BLOCKING; round 2 raised one,
and it was a DIFFERENT finding, created BY the round-1 repair: a planner asserted an owed edit and
never wrote it. The contract itself was not re-refuted; a repair left one thread loose.

So the audit's answer to "what is the shared cause" is narrow and nameable: **a planner recorded a
consequence in prose and did not perform the write it described.** The repair is one deleted
conjunct, verified by reading the field back.

## What is being decided here, stated plainly rather than buried

The orchestrator is treating a repaired round-2 finding as DISCHARGED and opening `WA-SEAL`, instead
of superseding `WA-R3`. The reasoning: the proof lens passed clean, the sole falsification BLOCKING
is fixed in the bytes, and re-cutting a plan over one deleted clause would cost a full round and
change nothing else. **The residual risk is real and belongs on the record: no lens has graded the
tree since the trim.** Whatever the trim disturbed is unverified until the build-QA twins run on
`WA-7` and `WA-R3-7D`, which they will before either droplet can close under DL-213.

*Falsifiable: `WA-7.acceptance[0]` still containing the idempotency conjunct; `WA-R3-7D` not owning
`replay_live_overlap_activates_once`; a second droplet found grading the same property.*
