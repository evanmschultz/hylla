# Lessons for Hylla's own workflow engine, learned from cascade-as-python

The cascade tooling is a stepping stone toward cascade AS a Hylla workflow definition. These are the
failure modes it produced, stated as constraints the workflow engine must satisfy so they cannot
recur. Every one is measured, not theorised; the evidence is in `docs/evidence/DEAD_SEALS_2026-09-06.md`
and the cascade-32 records.

## 1. A terminal state that a gate depends on is a deadlock generator

**What happened.** A QA lens that refutes goes `failed`. `failed` is terminal — no legal transition
out. A seal blocks on every lens. So a refuted lens permanently kills its seal unless a human mints a
successor round and repoints the edge by hand. **15 of 34 cascades reached that state.** 29 of 30
cascade roots never closed.

**Constraint for the engine.** A gate must depend on the LATEST GRADED attempt of a step, never on
the historical record of every attempt. Superseded attempts stay visible for audit and stop
participating in scheduling. **If a dependency edge can point at a state with no exit, the graph can
wedge, and it will.**

## 2. Manual repointing is where graphs die

**What happened.** `rerun` mints the successor AND repoints holders — correct, and it worked every
time it ran. The wedges are all cases where a status was set by hand and the repoint step was simply
not performed. Nothing detected the omission because no instrument looked at the whole graph.

**Constraint.** Any state transition that invalidates an edge must repoint that edge in the same
atomic operation. Never offer a transition that leaves the caller owing a second write.

## 3. Scope-limited validators cannot see graph-level defects

**What happened.** The record validator reads exactly ONE directory per invocation and globs
non-recursively. Cross-directory edges were therefore reported as dangling; a `superseded/` subdir
holding records was invisible; and a 2-cycle spanning ten nodes went unnoticed for weeks. Meanwhile
the per-dispatch audit reconciles one agent against one brief and its output contract has no field
that can express a graph property. **A perfect audit of every dispatch still reports clean over a
wedged graph.**

**Constraint.** Validation needs two tiers with different scopes: per-unit (does this step conform?)
and whole-graph (is the graph orderable, reachable, acyclic, and closable?). The second tier must run
automatically on an event that already happens, not on request.

## 4. A count that a rule reports is not the count of real problems

**What happened.** The split-verdict rule reported ~50 problems in one cascade; the actionable number
was 8. The rest were rulings already made, with debt carried and the chain closed. Three separate
headline figures produced this session — 407 kept-work records, 356 blocking splits, 119 dead
blockers — were each inflated between 2x and 8x by counting rule hits rather than actionable states.

**Constraint.** A finding must carry its disposition, not only its detection. A workflow surface that
reports "N problems" without separating ALREADY-RULED from OPEN trains its operators to ignore it.

## 5. A guard whose governed set excludes the problem is theatre

**What happened.** A prose-state lint was planned whose governed set was one file that did not exist
yet, authored specifically to be dense in the shape the lint detects. The two files carrying the
actual drift were declined by name, with the recorded reason that governing them "would make the gate
permanently red." That is the eighth documentation sweep rebuilt in Rust, and only an adversarial
lens caught it.

**Constraint.** A guard is defined by its governed set, never by its logic. The engine must make the
governed set a first-class, reviewable input, and a guard whose set excludes the known-bad population
must be refused. **Where the population is genuinely bad today, the answer is a baseline that MAY ONLY
SHRINK — green now, red on any new offender, and the diff is the progress bar.**

## 6. Caps force escalation; they do not force resolution

**What happened.** The two-round review cap exists because an earlier cascade ran 11-12 rounds without
converging, burning ~350 dispatches for zero production lines. The cap works — it stops the spiral.
But when both rounds refute, the cap plus rule 1 produce a dead gate with no defined next step, and
the run stops with no path forward except a human ruling.

**Constraint.** Every cap needs a defined exit: what happens when it is reached. "Escalate to a human"
is a legitimate exit and must be MODELLED as a state, not left as the absence of one.

## 7. Repairs introduce defects at a rate worth budgeting for

**What happened.** Measured across six repaired plans: a symlink fix introduced a self-re-entrant test
that spawns unbounded processes; a move-detection oracle used substring matching so a CORRECT move
would fail; an enumeration fix added an unreachable member. All were caught by the review round AFTER
the repair.

**Constraint.** A repair is a change and needs the same review as the original. An engine that reviews
plans but not their repairs has a hole exactly one step wide.
