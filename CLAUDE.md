> **⏳ TEMPORARY — STANDING ORDER, REMOVE ONLY ON THE DEVELOPER'S CONFIRMATION.**
>
> **1. DO NOT STOP until Hylla is done, done RIGHT, and PROVEN** — fully tested, to every standard
> and requirement in `HYLLA.md`. Keep dispatching, auditing, fixing, gating. **A status summary that
> ends a turn without a tool call IS A STOP**, however much momentum the prose has; report findings
> ALONGSIDE the next dispatch, never instead of it.
> End a turn only for: a design fork the docs cannot resolve · a hard blocker · a destructive or
> outward-facing action outside the approved flow · a QA verdict needing a human ruling · WF-4 G12 ·
> or the work being complete and proven.
>
> **2. RUN `/cascade` PROPERLY, EVERY TIME — the skill is the operating procedure, not a suggestion.**
> Plan-QA both lenses on every planner · THE SEAL before any builder anywhere · droplet QA on EVERY
> droplet (DL-213) · executed probe plus a cross-family Sol lens on every RISKY unit · full tool-call
> audit before accepting any result · node records persisted on EVERY transition.
>
> **3. PARALLELIZE EVERYTHING THAT CAN SAFELY BE PARALLELIZED. THIS IS A HARD EXPECTATION, NOT A
> PREFERENCE.** Planning quality is measured by how wide the tree fans out: **MULTIPLE CASCADES RUN
> CONCURRENTLY**, and **30+ SIMULTANEOUS AGENTS** — planners, builders, and QA pairs together — is a
> normal working state, not an exceptional one. A serial chain that did not have to be serial is a
> PLANNING DEFECT. Launch every independent agent in ONE message so they actually run at once.
> **The only legitimate serializers**, and each must be NAMED when it is used: `blocked_by` ·
> two droplets touching the same file · the DL-212 planning/building barrier · one Playwright agent
> at a time (they share port 4952 and one corpus) · never co-schedule a builder MUTATING a crate with
> an agent RUNNING that crate's suite. Cargo's build lock only SLOWS concurrent crates; it does not
> corrupt them, so it is not a reason to serialize.
> **If fewer than a handful of agents are in flight and unblocked work exists, the plan is too narrow
> — go decompose it wider rather than working through it one at a time.**
>
> **This block comes out when the orchestrator declares MVP complete AND the developer confirms it —
> never on the orchestrator's own judgement.**

@HYLLA.md
