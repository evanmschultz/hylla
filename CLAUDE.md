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
> **2. WORK RUNS AS CLAUDE CODE WORKFLOWS, AND CASCADE IS RETIRED (dev-ruled 2026-09-21).**
> The `cas_*` personas are DELETED — do not recreate them, do not name one in `agentType`, and do not
> reach for cascade vocabulary: no lenses, no falsification twins, no verdict tokens, no BLOCKING
> grades, no node records. Ask for what you actually want in plain words — *review this, try to break
> it* — and say what evidence you expect back.
> What SURVIVES cascade, because it was never cascade's: **every mutating agent gets its own git
> worktree lane and its own build dir** · the work is reviewed by a second agent that tries to break
> it · **the orchestrator audits the real tool-call stream and real bytes, never a self-report** ·
> `.claude/tools/` holds the living tooling — `land.py`, `reap.py`, `worktrees.py`, all gated in CI.
> The cascade skill is DELETED; its history stays in git and `git show <sha>:<path>` still reads it.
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

> **THIS MACHINE'S BUILD SCRATCH AND ITS CLEANUP TOOLS: `.hylla/MACHINE.md`, loaded below.**
> Untracked by design (`.gitignore:28`) — paths and volume sizes are per-host and never belong in a
> tracked doc, so a clone without one simply loads nothing.
> **READ IT BEFORE ASKING ANYONE TO FREE DISK.** `cargo clean` on a finished lane and `reap.py sweep`
> both need no approval and recover tens of GiB; asking the developer to run `rm` is the wrong move
> and he has said so.

@.hylla/MACHINE.md
