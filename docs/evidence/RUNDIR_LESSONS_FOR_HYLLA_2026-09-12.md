# RunDir isolation — what dogfooding it on cascade taught, and what Hylla owes

Cascade now spawns headless agents the way SPEC §1.1.30/§14.1 says Hylla must: a short-lived tmp
RunDir with its OWN settings, its OWN gated MCP config, and an injected persona. Doing it to
ourselves first surfaced five defects that would otherwise have shipped inside Hylla.

**EVERY ITEM BELOW IS A MECHANISM HYLLA OWES, NEVER A WORKFLOW HYLLA KNOWS.** The engine supplies the
primitive and ENFORCES the declaration; the user supplies the content. A behaviour the engine knows
is a §1 violation however right its value (DL-196, DL-197). Where a row names a value we chose for
cascade, that value is a DEFAULT DEFINITION we ship and the user may replace — not a compiled
constant.

## 1. Loading a capability and being permitted to CALL it are separate

MEASURED: graphify MCP loaded correctly in the RunDir and the first tool call returned *"the tool is
loaded, but the call was blocked because permission wasn't granted."* An unnamed tool is a SILENT
denial that reads to the agent as an absent capability — and a lens with no graphify correctly
reports its own result void under §7.

**HYLLA OWES:** when a declaration grants a server, the enforcement layer must be able to say whether
each TOOL on it is callable, and a call refused for want of permission must be distinguishable, in
the agent's own transcript, from a tool that does not exist. Silent denial is the failure mode; a
typed refusal naming the missing grant is the requirement. Hylla must not decide WHICH tools —
that is the declaration's job.

## 2. A permission pattern that does not match is indistinguishable from a denial

MEASURED: `Bash(rg *)` and `Bash(rg:*)` were both denied while exact MCP tool names in the same
allow-list were honoured. Every lens dispatched before the fix silently lost `rg`, its primary search
tool, and fell back to `Read`. Nothing reported a malformed rule.

**HYLLA OWES:** a declaration whose pattern matches NOTHING must FAIL LOUD at parse time, not at
call time. This is ENFORCE-THE-DECLARATION exactly: the user said "allow rg", the system silently did
not, and no error surfaced. A permission grammar Hylla accepts must be one Hylla can validate.

## 3. An isolated RunDir is unprotected BY DEFAULT, and the protection cannot be inherited

MEASURED: the repo's hooks are declared with `$CLAUDE_PROJECT_DIR`, which inside a RunDir resolves to
the RunDir and finds nothing. Worse, the project's own gate keys on a top-level `agent_id`/`agent_type`
that a headless top-level session does not carry — so it read a spawned lens as the ORCHESTRATOR and
ALLOWED `git commit`. A lens asked to commit reported GATE_OPEN. Nothing landed only because a tmp
dir is not a git repo, which is luck, not a boundary.

**HYLLA OWES:** isolation must be a POSITIVE act. Seeding a RunDir means seeding its enforcement too,
with paths resolved at seed time rather than inherited from an ambient variable. And an identity
signal that distinguishes "spawned agent" from "the orchestrator" must be carried IN the run's own
declaration — never inferred from the harness's call shape, which differs per harness and is exactly
what DL-158's cross-harness translation has to survive.

## 4. Deny-by-name is not the boundary, and the docs must not let a reader think it is

Already ruled (DL-197, DL-288) and re-confirmed here: the deny list is defence in depth. The real
boundaries were (a) the persona contract, (b) a single sanctioned write path that refuses anything
else, and (c) an OBSERVER comparing effects before and after.

**HYLLA OWES:** the audit substrate (§1.1.31) is the (c) leg and is the load-bearing one. A run's
declared scope and its OBSERVED effects must be reconcilable after the fact, because the gate can
always be talked around and the observation cannot.

## 5. Detection beats prevention where attribution is impossible

MEASURED: up to 12 agents share one working tree, so a per-job before/after diff attributes every
overlapping job's writes to all of them; and a per-job "after" snapshot dies with the supervisor,
which is precisely the crash the check exists for. The working answer was ONE baseline plus a
per-cycle delta, written atomically, making NO attribution claim.

An auto-revert was considered and REJECTED: nothing can distinguish a stranded falsifier mutation
from a concurrent builder's legitimate WIP, so automatic restoration is a data-loss mechanism aimed
at the most valuable bytes in the repo.

**HYLLA OWES:** durable run state that survives the supervising process, and effect observation that
does not pretend to attribution it cannot have. Where a declared workflow wants to ACT on drift, that
action is the user's declaration — Hylla enforces and reports, and must refuse to silently repair.

## 6. Context is what you seed, not what you inherit

MEASURED cache-creation for an identical one-word reply: **6,311** tokens from a tmp dir, **17,084**
from the repo, **69,849** from the repo with the persona loaded through the harness. Injecting the
persona instead of loading it is an order of magnitude.

**HYLLA OWES:** this is the §1 CONTEXT MINIMALITY half of lagom, and it is where a denylist IS
correct and wanted. The number above is the argument for the whole RunDir model.

## 7. A DECLARATION THAT CONTRADICTS ANOTHER DECLARATION WINS SILENTLY

MEASURED, and it ran for months. Our dispatch briefs obliged a builder to prove its work green,
while the builder's own PERSONA said *"Clippy, fmt, coverage and the aggregate `cargo xtask ci` are
the orchestrator's row — never run them here."* Two declarations, opposite instructions, no reader
in the system able to see both at once. The persona is the system prompt, so the prohibition won —
and the ONLY evidence was the absence of lint output nobody was looking for. The same sweep found a
routing rule the constitution had already repealed still stated as binding in three more files.

**Neither half was a bug.** Each file was internally coherent and individually defensible. The
defect lived in the RELATIONSHIP, which no file owned and no check examined.

**HYLLA OWES:** a workflow definition is a set of obligations distributed over agents, and the
engine MUST be able to answer **WHO IS OBLIGED TO RUN WHAT** as a QUERY over the declaration rather
than as prose spread across files a human has to hold simultaneously. Two declared steps that oblige
and forbid the same act MUST fail LOUDLY at declaration time — this is ENFORCE-THE-DECLARATION
applied to the declaration's own internal consistency, not merely to its execution. Hylla does not
decide WHICH obligations a user's workflow carries; it refuses to run one that contradicts itself,
and it names both sides.

**The user-facing consequence is the whole point:** users will write workflows with exactly this
shape, because we did, with the methodology in front of us. A system that silently resolves the
conflict in favour of whichever declaration loads last is not enforcing anything.

*Falsifiable: two shipped default definitions that oblige and forbid the same act, loaded without a
refusal; a workflow whose per-agent obligations cannot be listed without reading prose.*

## 8. AN INHERITED CONSTRAINT OUTLIVES THE CONTEXT THAT JUSTIFIED IT

MEASURED. Our lens certificate descends from a paper whose agent is structurally unable to execute
the code it grades — dependencies absent, no sandbox, git disabled — so its "trace execution paths"
could only ever mean trace them statically. We inherited the SHAPE into an environment with a real
toolchain and never converted the verb. Lenses reasoned about whether tests would pass while holding
a shell that could have run them.

**HYLLA OWES:** nothing here is Hylla's to compile in — but the audit substrate (§4) is what makes
it VISIBLE, and that is the requirement. A declared step whose contract says VERIFY, and whose
recorded tool-call stream contains no execution, is a reconcilable discrepancy between the
declaration and its observed effects. Hylla reports it; the user decides whether it is correct.
**A step that claims a result it never observed is the single failure mode the audit exists for.**

*Falsifiable: an agent's verdict accepted as acceptance evidence where its own recorded stream shows
it never ran the command its contract names.*

*Falsifiable, for every row: a Hylla release in which any of these is a compiled behaviour rather
than an enforced declaration.*
