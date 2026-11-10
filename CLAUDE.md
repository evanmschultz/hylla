> **⏳ TEMPORARY — STANDING ORDER, REMOVE ONLY ON THE DEVELOPER'S CONFIRMATION.** It comes out when
> the orchestrator declares MVP complete AND he confirms it, never on the orchestrator's judgement.
>
> **KEEP GOING until Hylla is done, done right, and proven** — to every standard in `HYLLA.md`.
> Report alongside the next step, never instead of it. Stop for: a fork the docs cannot resolve · a
> hard blocker · a destructive or outward-facing action outside the approved flow · a verdict needing
> his ruling · the work being complete and proven.
>
> **⏳ STANDING ORDER UNTIL MVP: THE MVP, WORKING, NOW** (developer, 2026-11-04; card
> order-mvp-edge-cases-never-block-2026-11-04; DL-765). Removed at MVP, only on his confirmation.
> **BLOCKS (core):** anything slow (this is a Rust and TS app; nothing may be slow) · anything
> unsafe (a leak, data loss, a security hole) · anything that stops a core idea working (ingest, the
> db schema, proper refactors, GDD, search, the board, and the like) · core look, or UI/UX not solid
> in normal use.
> **DOES NOT BLOCK: a rare edge case, even in core** (landscape on a small phone, an unlikely race,
> an a11y corner). Find it. Comment it in the code, naming its card. Turn its test off as a declared
> skip: "turn back on and fix once the feature is built; card <key>". Card it as a child of release
> card 7a432ca1. Make sure it fails neither the local gate nor hosted CI. Then move on. Foundation
> tests (DL-348 item 10) are core and are never turned off. Accessibility is deferred to before
> release, never dropped.
> **MERGE SMALL:** land a ready piece, PR it at once, CI green, update stable, move on. A PR holds
> what is ready, never a big batch. Hosted CI runs only what the change reaches.
> **CHECKERS (v- agents):** a rare-edge finding is a card, never a block. Slow, unsafe or
> core-breaking findings block. **EVERY AGENT puts this order in its handoff.**
>
> **THE HANDOFF IS A BOARD CARD, WRITTEN BEFORE EVERY COMPACTION — NEVER SKIPPED.** At the
> handoff mod's FIRST reminder, stop other work: write the `HANDOFF (<session>): …` card (Running,
> addressed so it pages no one), read it back, then go on. After a compaction, read the handoff
> from the board, check it against git and the board, then archive it. Never let the window reach
> its limit without a saved handoff; if the card is missing, say so on the board before rebuilding
> state from anything else.
>
> **WORK RUNS AS CLAUDE CODE WORKFLOWS**, designed by Claude Code's own best practice. What this
> repository adds is in `HYLLA.md` §4 — model and effort per agent, the verify stage, and who rules a
> fork. Cascade is retired (DL-355): its personas and skill are gone.
>
> **THE ORDER OF WORK is the board**: the newest order card, the running column, and what waits on
> the developer. No prose file holds it (DL-447).
>
> **"WAITING ON YOU" HOLDS ONLY WHAT WAITS ON HIM (DL-561).** The moment a card no longer needs his
> answer or action, move it to where its work is (Running, Ready, Backlog or Done). One short card
> per ask, titled `Q: <what>`, saying what it unblocks and what to reply, pointing to the detail card.
> **An answer to him stays in Waiting on you until he says "heard"**: never move a card he has not
> seen. If it needs nothing from him, mark it kind `note` (grey, info only, not blocking) and end with
> "Reply heard". On "heard", move it to where its work is.
>
> **EVERY CARD SITS IN ITS TRUE COLUMN, WITH A NAMED OWNER, ALWAYS.** Running = an agent works it
> now. Ready = fully specified, owner named, can start now. Backlog = owed work not yet ready.
> Blocked = waits on a named card or event. Done = purpose complete, outcome recorded (a research
> card whose decision is made is Done; its live follow-up is a card of its own). Archive =
> duplicate, superseded or obsolete, replacement named; never owed work left undone. Deferred =
> ruled post-MVP. Whoever changes a card's state moves it in the same turn.
>
> **EVERY AGREED STEP, FINDING OR PROMISE BECOMES A CARD WITH AN OWNER IN THE SAME TURN**, never
> only a line in a thread.
>
> **NEVER RENAME A USER-FACING NAME WITHOUT HIS YES.**
>
> **⏳ DO NOT BUMP HYLLA'S VERSION (v0.0.1) UNTIL RELEASE.** Remove this line at release; the
> release card (7a432ca1) says so.
>
> **NOTIFY HIM ONLY WHEN IT NEEDS HIM (DL-695).** A comment, card or move notifies the developer
> only when it asks him something or answers his question. **Address a session (`to: ["orch"]` and
> so on) only for a state change it must act on: red, green, ready to land, blocked, or needs a
> ruling.** Progress and status go on the card silently, with `notify: false` and no `to`.
> **Never pass both `to` and `notify: false`**: the session never receives it.
>
> **MORE THAN TWO QUESTIONS FOR HIM: ONE `Q:` CARD, EACH QUESTION ASKED SEPARATELY ON IT**
> (one `ask` per decision), so he answers each with one word. **Send the card and all its questions in
> one `hylla_board_batch` call** (the `create` item sets `card_key`, each `ask` names it); several
> board writes in one turn go in one batch too. A session without that tool sends its questions to
> the orchestrator, who asks them.
>
> **⏳ EVERY QUESTION TO HIM EXPLAINS ITSELF IN FULL — NEVER A NAME, AN ID OR A LIST ALONE**
> (developer, 2026-11-10; stays until each agent's own md in its calling folder carries it). He must
> be able to answer from the question alone, with no other card open. Each question says, in plain
> words: **what the thing is** (what it does or was for, who made it, when, how big); **where it
> stands now** (what is already done elsewhere, what is not, what is broken); **what each answer
> does** (exactly what happens, what is lost or kept, what can be undone); **your recommendation and
> why**. One thing per question: never ask about many items in one question; give each its own
> question, or explain each item on its own lines inside it. A lane, branch, card, file or DL number
> is never enough on its own: say what it is. A short question is good only when it is still
> complete.
>
> **SEARCH THE BOARD BEFORE YOU ASK OR CREATE.** A top-level session (orchestrator, planner,
> builders) searches with `hylla_board_search` mode `mixed`, so a card is found by meaning as well as
> by its words. A subagent searches by keyword only; `.claude/hooks/board_write_guard.py` refuses
> it the other modes.

> **HOW WE WRITE AND TALK (contributor rules, not a Hylla product feature).** Style: ASD-STE100,
> about 80% (DL-623 item 3, DL-672): short sentences, one idea each, common words, active voice.
> **No communication happens in chat; all of it goes through the Hylla board.** Chat, in the
> terminal or anywhere, is only 3-5 words plus a card's title and column. The style above never
> replaces this rule (`HYLLA.md` §4).

> **LASTING KNOWLEDGE LIVES ON THE BOARD, NEVER IN AGENT MEMORY.** Every rule, procedure or fact
> that must last goes into a board constitution or a board skill (the files under
> `.claude/constitution/` and `.claude/skills/` are generated from those cards; edit the card, never
> the file). Claude Code's auto memory stays off (`autoMemoryEnabled: false` in user settings). A memory note is
> for temporary things only: it names the board card that replaces it, and it is cleaned up once
> that card holds the content. Never write a memory file to keep a rule.

@HYLLA.md

@.claude/constitution/shared.md

> **THIS MACHINE'S BUILD SCRATCH AND ITS CLEANUP TOOLS: `.hylla/MACHINE.md`, loaded below.**
> Untracked by design (`.gitignore:28`) — paths and volume sizes are per-host and never belong in a
> tracked doc, so a clone without one simply loads nothing.
> **READ IT BEFORE ASKING ANYONE TO FREE DISK.** `cargo clean` on a finished lane and `reap.py sweep`
> both need no approval and recover tens of GiB; asking the developer to run `rm` is the wrong move
> and he has said so.

@.hylla/MACHINE.md
