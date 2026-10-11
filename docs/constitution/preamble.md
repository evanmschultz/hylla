# Constitution detail — Rule Zero, precedence, §4 how work is run, §13 recovery

> Detail tier of `HYLLA.md`, same authority. `HYLLA.md` states each rule here in brief and points
> here; "this file" below means the constitution. Read this when a question turns on precedence, on
> Rule Zero's exact wording, or on how work is dispatched.

> ## RULE ZERO — ACCESSIBLE, CLEAR, AND SEEN BY THE AGENT THAT BUILT IT (dev-ruled 2026-09-19)
>
> **1. WRITE AND LAY OUT EVERY SURFACE SO A DYSLEXIC READER CAN ACT ON IT.** Every word, button,
> action, warning, error, empty state and layout is SHORT, PLAIN and SCANNABLE, with MORE DETAIL
> AVAILABLE ON REQUEST — never a wall of text first. One idea per line. Verbosity is noise, and noise
> is an accessibility failure.
>
> **2. MEET ACCESSIBILITY PROPERLY, NOT JUST THE DYSLEXIA LENS.** Keyboard reachability, focus order
> and visible focus, accessible names and roles, contrast, motion, screen-reader output, target size.
> Research current best practice and apply it; fixes land in the FE components so the DEFAULTS are
> right rather than each screen re-deciding. **Automated accessibility checks are REQUIRED, and a
> check that no gate RUNS is not one** — an a11y tier reached by neither hosted CI nor the pre-push
> gate enforces nothing, however good its assertions. Whether a given tier runs is state: derive it
> from `.github/workflows/`, `xtask/src/ci_job.rs` and §2.1, never from this file.
>
> **3. NO AGENT SHIPS A SURFACE IT HAS NOT RUN AND SEEN.** Every agent and every
> workflow step: run the real app, or a simulator running the real thing, use it as a person would,
> and judge it on accessibility AND ordinary good design — wording, density, hierarchy, whether the
> next action is obvious. Screenshots are READ, not merely captured. A green suite is never acceptance
> for a surface (§3, §9).
>
> Where a rule below only half-covers this, this one supplements it; where one conflicts, this one
> wins.
> *Broken if: a shipped surface whose first screen cannot be acted on without reading a paragraph;
> UI work accepted with no executed run and no screenshot the agent actually read; an accessibility
> requirement asserted with no automated check behind it.*

> Loaded as common project memory from workspace root by Claude Code. **THIS FILE IS THE OPERATIVE
> AUTHORITY** for architecture, quality, safety, sequencing, AND dispatch/model policy: where it and
> another doc conflict on HOW TO EXECUTE, this file wins.
>
> **PRECEDENCE — INTENT vs EXECUTION.** This file SUMMARIZES ratified rulings, and a summary can
> lose a clause. **The ratification record governs INTENT; this file governs EXECUTION.** Records,
> in order: `docs/MVP_DECISIONS_LOG.md` (dated rulings, most recent wins) then
> `docs/PLATFORM_VISION.md`. **If this file is NARROWER than the record it summarizes, the record
> wins and THIS file is what must be corrected. A clause present in a record and absent here is a
> DEFECT HERE, never a repeal — reversal requires a new dated ruling naming what it supersedes.**
> Any §1 edit summarizing a ruling cites the record by DL number or heading and is diffed
> clause-by-clause against it. `docs/PLATFORM_VISION.md` is NOT protected: it is a summary, and the
> decisions log wins (DL-449). **A document points at another by HEADING or a searchable phrase,
> never by line range**: line identities drift, so locate a ruling by its text before citing it.
>
> `AGENTS.md` was DELETED 2026-08-04 (developer decision); do not recreate it. `CLAUDE.md` in
> both bare root and `main/` = POINTER to this file, carries no independent rules. Any other
> document contradicting this one on EXECUTION loses.
> Read-first set: the BOARD first — it holds the order of work, what is running and the developer's
> open questions. There is no handoff file (DL-447) ·
> `docs/PLATFORM_VISION.md` (ratified rulings) · `docs/DEFERRED.md` (everything postponed +
> why). `docs/MVP_EXECUTION_PLAN.md` holds unit specs and tracks only; its header points at the
> board for order and status (DL-544 item 4).
> **DEPENDENCY STATE IS THE MANIFESTS AND NOTHING ELSE: `Cargo.toml` + `Cargo.lock` for Cargo, and
> `app/package.json` + `app/pnpm-workspace.yaml` + `app/pnpm-lock.yaml` for the FE tree.** A held-back
> FE pin moves into a pnpm catalog in `app/pnpm-workspace.yaml`, which `app/package.json` references —
> YAML, where a `WHY` comment can sit beside the version that JSON cannot carry (DL-323 item 1).
> Whether that catalog exists yet is state: read the file. Do not create a prose pin
> ledger (DL-305): a pin in prose is state in prose and drifts from the manifest — a catalog is a
> MANIFEST, not prose. Deviation rationale — observed
> failure, rejected alternatives, advisory/yank status, re-evaluation trigger — lives in
> `docs/MVP_DECISIONS_LOG.md`, beside a `WHY` comment at the pin itself. Never re-create a successor.
> **NOTHING STALE IS KEPT (DL-540, superseding DL-203's archive folder).** No finished plan,
> point-in-time snapshot, old evidence or archive folder stays in the tree or in an untracked
> folder "in case"; git history is where to find it again. Evidence lives only while a live card,
> an open lane or the prototype links to it, and is deleted when that ends.

## 4. How work is run

Work runs as Claude Code workflows. **How a workflow is designed is Claude Code's own best practice,
not a method this file restates** (DL-355, DL-368). What belongs here is only what is ours:

- **EVERY WORKFLOW AGENT RUNS ON OPUS 5.5, EXCEPT A SIMPLE READ-ONLY TASK (DL-392, narrowing DL-364).**
  Sonnet is ONLY for a simple, read-only task: a lookup, a count, reading one known file. Anything
  that builds, breaks, plans, reviews, verifies, researches, merges or digs runs on Opus. When unsure,
  Opus. Effort is still picked per task — a small Opus job runs low. Never haiku or luna.
  These are the harness's own per-agent settings, set in the dispatch. Never a compiled routing table
  and never new orchestration code.
- **WORK THAT CAN BE WRONG EXPENSIVELY GETS A VERIFY STAGE.** A separate agent tries to break it:
  it mutates the code the change guards, runs the test, and confirms the guard fires. A finding is a
  CLAIM until verified — verify in both directions, since a review can invent a defect as readily as
  miss one. When uncertain, "not proven".
- **A BOUNDED PASS SAYS WHAT IT DROPPED.** Top-N, no retry, sampling: name it in the result. Silent
  truncation reads as full coverage.
- **A mutating agent works in its own lane and build dir** — never the live tree, never a lane another
  agent holds. A mutation on a shared tree poisons every suite run against it.
- **AT MOST TWO RUST WORKFLOWS RUN AT ONCE, AND TWO IS THE TARGET (DL-431).** Do not idle at one when
  a second is ready. Up to three front-end-only workflows may run beside them.
  - A front-end-only lane closes with no cargo test, clippy or nextest step, because no Rust changed.
  - A check confirms no Rust file changed before its closing tests run. If one did, it is a Rust lane
    and takes the Rust gate.
  - It still proves itself against the real thing: a real Rust backend and server, the real app, and
    a simulator, seen.
  - WHY: cargo bogs the machine down, and buys nothing when no Rust changed.
- **UNTIL MVP, SPEED FIRST (DL-436).**
  - Test fixes are not one separate job. Every lane brings the crate or area it works in up to DL-435
    (`docs/constitution/quality.md`): it removes the stand-ins for Hylla's own code there, moves
    those tests onto the real thing or one fake at the true boundary, turns repeated cases into
    tables, makes skips honest, and adds that area's real-tier test.
  - The lane's independent check refuses the lane if a stand-in for Hylla's own code is left in the
    area it touched.
  - Two pieces go ahead of the lanes, because every lane needs them: honest skips everywhere, and
    the harness the real tier runs in.
  - The orchestrator uses the board ONLY through the MCP. Any workaround of that kind is reported to
    the developer.
  - The push rule is in §2.1 (`docs/constitution/gate.md`).
- **The orchestrator does not write production Rust or TS.** It plans, dispatches, verifies against
  real bytes, transitions state and commits; it writes governance, docs and config.
- **A fork the orchestrator can recommend on is the orchestrator's to rule**, recorded. It reaches the
  developer only when options exist and no recommendation does (DL-337 item 10). **A fork touching the
  SCOPE of a ruled requirement is NEVER the orchestrator's to rule** — order of work is ours, scope is
  his, and silence is never consent (DL-348 item 11).
- **NO AGENT WORKS AROUND TOOLING (DL-455).** A refused action is never redone another way: no
  script written to carry it, no other spelling, no other tool to the same effect. A refusal of
  honest work is a defect in the tooling: report the exact command and refusal, and the tool is
  fixed with a test. A refusal that is right changes what the agent does.
- **A DENIED ATTEMPT OUTSIDE THE ALLOWLIST STILL FAILS THE DISPATCH; a forbidden call that SUCCEEDED
  is an immediate stop and a security finding.** This is a boundary, not a review step: what an agent
  reached for is evidence even when the reach was refused.

## 13. Recovery after session restart

1. `git status` + `git log --oneline -20`. 2. `git worktree list` — the open lanes.
3. Re-read HYLLA.md + the board (running and waiting columns, the newest order card) +
`docs/DEFERRED.md`. For dependency state read `Cargo.lock`, never a doc.
4. Refresh Graphify, then run the appropriate quiet-tree gate before pushing.
