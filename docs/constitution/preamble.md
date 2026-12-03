# Constitution detail — Rule Zero, precedence, how work is run, recovery

> Detail tier of the constitution, same authority. "this file" below means the constitution. Read this when a question turns on precedence, on
> Rule Zero's exact wording, or on how work is dispatched.

> ## RULE ZERO — ACCESSIBLE, CLEAR, AND SEEN BY THE AGENT THAT BUILT IT (dev-ruled 2026-09-19)
>
> **1. WRITE AND LAY OUT EVERY SURFACE SO A DYSLEXIC READER CAN ACT ON IT.** Every word, button,
> action, warning, error, empty state and layout is SHORT, PLAIN and SCANNABLE, with MORE DETAIL
> AVAILABLE ON REQUEST — never a wall of text first. One idea per line. Verbosity is noise, and noise
> is an accessibility failure. Our default writing style is ASD-STE100, about 80%, not formal
> compliance: short sentences, one idea each, common words, active voice,
> plain verbs. It never overrides a user's CLAUDE.md, AGENTS.md or agent files.
>
> **2. MEET ACCESSIBILITY PROPERLY, NOT JUST THE DYSLEXIA LENS.** Keyboard reachability, focus order
> and visible focus, accessible names and roles, contrast, motion, screen-reader output, target size.
> Research current best practice and apply it; fixes land in the FE components so the DEFAULTS are
> right rather than each screen re-deciding. **Automated accessibility checks are REQUIRED, and a
> check that no gate RUNS is not one** — an a11y tier reached by neither local checkpoint
> enforces nothing, however good its assertions. No hosted job runs an accessibility check. Whether a given tier runs
> is state: derive it from `xtask/src/ci_job.rs`, the gate map and "2.1 Pre-push gate recipe" in `docs/constitution/gate.md`, never from this file.
>
> **3. NO AGENT SHIPS A SURFACE IT HAS NOT RUN AND SEEN.** Every agent and every
> workflow step: run the real app, or a simulator running the real thing, use it as a person would,
> and judge it on accessibility AND ordinary good design — wording, density, hierarchy, whether the
> next action is obvious. Screenshots are READ, not merely captured. A green suite is never acceptance
> for a surface.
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
> in order: the developer's answers on the board (his latest answer wins) then
> `docs/PLATFORM_VISION.md`. **If this file is NARROWER than the record it summarizes, the record
> wins and THIS file is what must be corrected. A clause present in a record and absent here is a
> DEFECT HERE, never a repeal — reversal requires a new dated ruling naming what it supersedes.**
> Any edit of the constitution's "what Hylla is" section summarizing a ruling cites the record by heading and is diffed
> clause-by-clause against it. `docs/PLATFORM_VISION.md` is NOT protected: it is a summary, and the
> developer's latest answer on the board wins. **A document points at another by HEADING or a searchable phrase,
> never by line range**: line identities drift, so locate a ruling by its text before citing it.
>
> `AGENTS.md` is deleted (developer decision); do not recreate it. `main/CLAUDE.md` points here.
> It also carries the temporary standing order and the brief contributor speaking rules.
> The bare root has no CLAUDE.md. Any other
> document contradicting this one on EXECUTION loses.
> Read-first set: the BOARD first — it holds the order of work, what is running and the developer's
> open questions. There is no handoff file ·
> `docs/PLATFORM_VISION.md` (ratified rulings) · `docs/DEFERRED.md` (everything postponed +
> why). `docs/MVP_EXECUTION_PLAN.md` holds unit specs and tracks only; its header points at the
> board for order and status.
> **DEPENDENCY STATE IS THE MANIFESTS AND NOTHING ELSE: `Cargo.toml` + `Cargo.lock` for Cargo, and
> `app/package.json` + `app/pnpm-workspace.yaml` + `app/pnpm-lock.yaml` for the FE tree.** A held-back
> FE pin moves into a pnpm catalog in `app/pnpm-workspace.yaml`, which `app/package.json` references —
> YAML, where a `WHY` comment can sit beside the version that JSON cannot carry.
> Whether that catalog exists yet is state: read the file. Do not create a prose pin
> ledger: a pin in prose is state in prose and drifts from the manifest — a catalog is a
> MANIFEST, not prose. Deviation rationale — observed
> failure, rejected alternatives, advisory/yank status, re-evaluation trigger — lives on
> a card with the evidence, linked from a `WHY` comment at the pin itself. Never re-create a successor.
> **NOTHING STALE IS KEPT.** No finished plan,
> point-in-time snapshot, old evidence or archive folder stays in the tree or in an untracked
> folder "in case"; git history is where to find it again. Evidence lives only while a live card,
> an open lane or the prototype links to it, and is deleted when that ends.

## 4. How work is run

Work runs as Claude Code workflows. **How a workflow is designed is Claude Code's own best practice,
not a method this file restates**. What belongs here is only what is ours:

- **EVERY WORKFLOW AGENT RUNS ON OPUS 5.5, EXCEPT A SIMPLE READ-ONLY TASK.**
  Sonnet is ONLY for a simple, read-only task: a lookup, a count, reading one known file. Anything
  that builds, breaks, plans, reviews, verifies, researches, merges or digs runs on Opus. When unsure,
  Opus. Effort is still picked per task — a small Opus job runs low. Never haiku or luna.
  These are the harness's own per-agent settings, set in the dispatch. Never a compiled routing table
  and never new orchestration code.
  **This bullet governs Anthropic (`-an`) agents. Every agent's workers inherit that agent's own
  model family**: an `-oai` or
  `-ki` agent's workers, planner and librarian included, run on the session's own route with NO
  model override. Each worker reports the model it actually ran on and never claims another. Each
  lane keeps its own independent check, in its own family; a b-ki lane runs its own verify stage
  first, and an OpenAI verifier (v-oai) checks it before it lands. The v-oai check gets lighter
  only by a recorded decision of orch and the developer; it never drops without one. A worker on one of
  these routes that stops on the Opus wording above has hit this summary, not a rule.
- **WORK THAT CAN BE WRONG EXPENSIVELY GETS A VERIFY STAGE.** A separate agent tries to break it:
  it mutates the code the change guards, runs the test, and confirms the guard fires. A finding is a
  CLAIM until verified — verify in both directions, since a review can invent a defect as readily as
  miss one. When uncertain, "not proven".
- **A BOUNDED PASS SAYS WHAT IT DROPPED.** Top-N, no retry, sampling: name it in the result. Silent
  truncation reads as full coverage.
- **EVERY LANE THAT TOUCHES A USER SURFACE RUNS AN ENTROPY AGENT IN ITS CHECK.** It abuses
  the real app or simulator the way careless people do. Then it checks that the app relaunches with
  its data and old behaviour intact. Each failure becomes a reproducing test, then a fix. A sweep of
  the whole app runs before every release.
- **EVERY LANE MAPS WHAT IT CAN BREAK, WITH GRAPHIFY, BEFORE IT BUILDS AND AGAIN IN ITS CHECK.** The map covers every caller and consumer of what it changes, desktop and phone
  included. A payload that crosses a bounded transport gets a test at a realistic size against that
  bound.
- **A mutating agent works in its own lane and build dir** — never the live tree, never a lane another
  agent holds. A mutation on a shared tree poisons every suite run against it.
- **LANES POOL FREELY; NO LOAD LIMIT FOR BUILDS OR TESTS (developer, 2026-11-08, card
  ruling-chat-0833-0858-tooling-load-worktrunk-2026-11-08).**
  Each agent runs one heavy run at a time, and the disk floor still applies. The rest of the pool
  ruling stands: each builder works its whole queue at once, one lane per card; an agent that waits
  for a heavy run waits and does not die: it stays alive, watches its run's result and fixes a failure
  at once; more builder sessions may be started. Only the foundation suite keeps its own load gate,
  for its timing. A test never waits
  for a quiet machine: a failing test under load means the code is wrong, so look there first.
  - A front-end-only lane closes with no cargo test, clippy or nextest step, because no Rust changed.
  - A check confirms no Rust file changed before its closing tests run. If one did, it is a Rust lane
    and takes the Rust gate.
  - It still proves itself against the real thing: a real Rust backend and server, the real app, and
    a simulator, seen.
  - WHY: cargo bogs the machine down, and buys nothing when no Rust changed.
- **UNTIL MVP, SPEED FIRST.**
  - Test fixes are not one separate job. Every lane brings **every package it touches, whole,** up
    to "TESTS FOLLOW EACH ECOSYSTEM'S ESTABLISHED PRACTICE" (`docs/constitution/quality.md`): it removes the stand-ins for Hylla's own code
    there, moves those tests onto the real thing or one fake at the true boundary, turns repeated
    cases into tables, makes skips honest, and adds that package's real-tier test. Where a replaced
    test shows something was broken all along, the lane fixes that too.
  - The lane's independent check refuses the lane if a stand-in for Hylla's own code is left in a
    package it touched.
  - Once lanes stop finding bad tests, a research team sweeps for the rest and one cleanup lane
    finishes them.
  - Two pieces go ahead of the lanes, because every lane needs them: honest skips everywhere, and
    the harness the real tier runs in.
  - The orchestrator uses the board ONLY through the MCP. Any workaround of that kind is reported to
    the developer.
  - The push rule is in "2.1 Pre-push gate recipe" (`docs/constitution/gate.md`).
- **EVERY AGENT TALKS TO THE DEVELOPER ON THE BOARD, NEVER IN CHAT.** A chat reply is 3-5 words plus
  the card's title (truncated) and its column. Anything needing him is a `waiting_on_human` card or a
  comment on one. Never expect or wait for an answer in chat: he is not watching it.
- **"WAITING ON YOU" HOLDS ONLY WHAT WAITS ON HIM.** The moment a card no longer needs his
  answer or action, move it to where its work is: Running, Ready, Backlog or Done. A card waiting
  on him stays until he answers. One short card per ask, titled `Q: <what>`, says what it unblocks
  and what to reply, and points to the detail card.
- **KEEP WORK MOVING; NEVER BUILD ON AN ASSUMPTION.** A question only the
  developer can answer goes on the board at once; only the dependent part waits. If he is away or
  slow to answer, a short deliberate stopgap may ship, but only as a clear warning or error he
  cannot mistake for the real thing. Its card names the code, the question and the candidate fixes.
  Re-prompt him. After his answer, finish and remove the stopgap. No silent stopgap, no trash left behind.
- **The orchestrator does not write production Rust or TS.** It plans, dispatches, verifies against
  real bytes, transitions state and commits; it writes governance, docs and config.
- **A fork the orchestrator can recommend on is the orchestrator's to rule**, recorded. It reaches the
  developer only when options exist and no recommendation does. **A fork touching the
  SCOPE of a ruled requirement is NEVER the orchestrator's to rule** — order of work is ours, scope is
  his, and silence is never consent.
- **NO AGENT WORKS AROUND TOOLING.** A refused action is never redone another way: no
  script written to carry it, no other spelling, no other tool to the same effect. A refusal of
  honest work is a defect in the tooling: report the exact command and refusal, and the tool is
  fixed with a test. A refusal that is right changes what the agent does.
- **A DENIED ATTEMPT OUTSIDE THE ALLOWLIST STILL FAILS THE DISPATCH; a forbidden call that SUCCEEDED
  is an immediate stop and a security finding.** This is a boundary, not a review step: what an agent
  reached for is evidence even when the reach was refused.

## 13. Recovery after session restart

1. `git status` + `git log --oneline -20`. 2. `git worktree list` — the open lanes.
3. Re-read the loaded constitution + the board (running and waiting columns, the newest order card) +
`docs/DEFERRED.md` by search, never whole. For dependency state read `Cargo.lock`, never a doc.
4. Refresh Graphify, then run the appropriate still-tree gate before pushing.
5. Hosted CI has two schedules: the daily dependency scan (`ci.yml`) and the nightly jobs (`nightly.yml`: docs, hook suites, timing, real app). Neither holds a merge; no Python scheduled-run helper remains.
Scheduled advisory review, coverage and browser duties, and delivery of their failures, remain owed. Check their current
board work and recorded evidence; no run or unreadable evidence never means "all clear".
6. Before merge, require the exact-head `cargo xtask ci-job changed --base origin/main`
completion receipt (gate.md, "2.1 Pre-push gate recipe"). No hosted check supplies or replaces
it. Check active settings separately; automation deletion does not establish
which hooks a running session uses.
