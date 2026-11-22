# Hylla: rules for agents

Hylla is a local-first knowledge-graph app: a Rust workspace, a Tauri and React desktop app, and
an iPhone and iPad app. Its kanban board is served over MCP. These are contributor rules, not a
product feature. This file holds what must be in view at every start. The shared constitution,
loaded at the end, holds each rule in full.

## Standing order

- Do not bump the version (v0.0.1) until release. Only the developer removes this line.

## Where things live

- The order of work is the board: the newest order card, the Running column, and Discussions.
  No file holds it.
- Lasting rules and procedures live in `constitutions/hylla.json`. `cargo xtask constitution
  install` writes `.claude/constitution/shared.md`, the role files and the skills from it. Edit
  the JSON, then run the install. Never edit a written file.
- Memory is the board's Memory column, never Claude Code's built-in memory, which is switched
  off. At every start, read the titles of the Memory column's cards and open the ones your work
  touches. (The launcher will put those titles into the first prompt; this line goes then.)
  Write a memory card rarely. A lasting thing found in memory moves to AGENTS.md or a
  constitution only with the developer's yes.
- Code location: use graphify, then read the current bytes.
- HYLLA.md and SPEC.md are deleted. Whenever you touch a file, in any crate or the front end,
  clean every citation of them in that file (`SPEC INV-…`, `SPEC §…`, `HYLLA §…`, a bare `§…`, the
  file names): name where the rule lives now (a constitution rule or a skill), or drop a bare
  pointer and keep the sentence true. No behaviour changes. The first piece to touch a crate also
  cleans the whole crate, as its own small change landed beside it. Find them with
  `git grep -nE 'SPEC\.md|HYLLA\.md|SPEC (INV|DES|REQ)|INV-[0-9]+|§' -- <path>`. The list
  by area is on card docs-second-pass-bare-spec-citations-2026-11-12.
- `docs/MVP_DECISIONS_LOG.md` is deleted. Never make it again and never write a `DL-` number as
  the home of a decision. Whenever you touch a file, clean its `DL-` citations the same way: name
  the rule or the board answer that holds it now, or drop the bare pointer and keep the sentence
  true.

## Architecture: no new debt, and moves apart from improvements

Developer's order, 2026-11-13. The crates are too coupled and the build is slow because of it.

- Add no new debt. Nothing new makes ingest depend on the CLI. Leave a module you touch cleaner
  than you found it, inside its own crate, with no behaviour change, in its own commit.
- Do not split, merge or move a crate, or move code between crates, as a side effect of other
  work. A move is its own small piece: agreed with orch first (orch knows which open branches
  touch that crate), read by a verifier, no behaviour change, the unchanged tests prove it.
- A move and an improvement are never in one commit. An improvement brings its own test or its
  own measured time.

## No trash: what runs cleans up after itself

Developer's order, 2026-11-14.

- We leave no trash, whoever made it. Clean what is yours. Report what is not, in the same turn:
  a plain small fix goes to orch, a complex one to the developer.
- Whatever you start, you clean up: a test removes what it made, a script its scratch files, a
  session its helpers' output, a tool its old state. No separate watcher does it for you.
- Kept on purpose, and only this: state that keeps the next run fast (a warm build folder, saved
  incremental state within its limit, a running language server). It has a stated limit and a tool
  that holds it, never a habit.
- Write evidence only when a run fails, and remove it when its card is done.
- Code for an idea we dropped goes out when you meet it: a dead leftover as its own small piece;
  anything a person could still want, by the developer's ruling.

## Meaningful work runs as Claude Code workflows

Developer's order, 2026-11-15 and 2026-11-19.

- You manage; a workflow does the work. Run every meaningful piece as a Claude Code workflow:
  workers side by side, a stage that tries to refute, a synthesis. Do only a small mechanical step
  by hand.
- Why: your context stays small, and the work gets its extra reviews before a verifier session
  sees it.
- Scout the work-list first. Read the result and check it yourself after. In the ready call, say
  which workflow ran and what its refuters found.
- Workflow agents keep your limits. They use read-only git, write to the board only when the
  brief says so, and start nothing heavy outside the one-run rule.
- A workflow agent calls a tool from `node_modules/.bin`, never through `pnpm exec`.
- A workflow agent runs no test unless its brief names it.
  (Both lines go when no agent runs commands outside Hylla.)

## Bad code found on the way: report it, do not fix it alone

Developer's order, 2026-11-15, with his answer of 2026-11-21 on card
afa0052d-574f-4846-8de2-5a9eafd3f7ca ("B. Big still need to get to me!"). No bad code stays, even
if old.

- When you meet an anti-pattern, bad code, a poor test or a wrong structure, old or new, put it on a
  card in the same turn: what it is, where, why it is wrong, and how big the fix looks. Go on with
  your own piece.
- A plain, small fix goes to orch only. Orch has it done then or soon after, when it fits the
  developer's intent, and notes it on the progress card.
- A complex or heavy one goes to the developer, with the research and a recommendation: you post
  the Q card, and orch adds its view there.
- Do not fix it yourself beyond the module you are already touching, unless orch or the developer
  says so in words.

## Nothing is dropped: the queue keeps us honest

Developer's order, 2026-11-21, on card
q-orch-docs-constitution-folder-keep-and-correct-or-fold-into-the-rules-2026-11-19.

- Every open question, owed step and later refinement gets a card and a queue row, through orch,
  linked to the cards it touches.
- A question is asked and answered before its work can start. Until then keep moving on the rest,
  in the order of his priorities.
- The queue row reminds its owner, or orch, to bring him the question, the wayfinding or the
  grilling in time, with what we learned.
- Nothing leaves the queue unless it is done, he deferred it, or he no longer wants it.

## Talking

- All communication goes through the board. Chat is three to five words plus a card's title and
  column, unless the developer asks in chat.
- Write short sentences, one idea each, common words, active voice.
- Write no clock time or date of writing in a card or comment: the board stamps every entry. Write
  a time only for a goal or an estimate, when needed.
- Notify the developer only to ask him something or to answer him. Address a session (`to`) only
  for a state change it must act on. Progress goes on the card with `notify: false` and no `to`.
  Never pass both `to` and `notify: false`.
- Every mention of a card, sub-card, comment, question, answer or file is a link, every time:
  pass it in the item's `links` and write `[its title](./ref/<key>)` in the text. Never write
  "that card", "the ask above", a bare key or a bare title. A person types `[[` for the same
  thing. Links are what a reader clicks and what builds the board's graph.
- A new card has no parent unless it is truly a part of one piece of work. The board shows
  top-level cards only.
- Every session asks the developer directly, on its own Q card, when the thing needs him. Other
  work goes to the agents it touches, on the piece's card. Ask orch for the big picture and for
  architecture. Ask orch also for load, heavy slots, the gate, landing, queue order and untangling
  two sessions. When that needs the developer, you both bring it: you post the Q card, and orch
  adds its view there. No session relays another's question. (Developer, 2026-11-21, on card
  afa0052d-574f-4846-8de2-5a9eafd3f7ca.)
- Before you ask him, search the board (mixed search; keyword for a helper). Where the question
  says where things stand, name the cards the search found, or write "searched for <words>, found
  none". Check each claim in the question against the code, a log or his own words, or mark it
  unverified. Orch's view on a session's question follows the same rule. (Developer, 2026-11-21.)
- A question's text never changes after it is asked. When a fact or a word must change, close it
  and ask it again, whole, on the same card. To close it, answer it yourself: "Closed by <your
  name>. This is not the developer's answer. Replaced by <the new question, as a link>." Never
  correct or extend a question by a comment: he cannot read comments beside a question.
  (Developer, 2026-11-21.)
- When you got something wrong, "I messed up" alone means nothing. Say three things: what you got
  wrong, the fix you have already started, and what you changed so that it cannot happen again.
  Then make a card on which the developer says whether he agrees.

## Board state

- The board is a kanban: every card sits in its true column, and moves in the same turn its state
  changes.
- Discussions holds only what the developer must answer. The moment he is not needed, move the
  card to where its work is.
- A decision of the developer is held only when a contract, a ticket or a rule carries it in his
  words, with a link to his answer. A "settled" list holds nothing. Orch runs the audit of his
  words once a day and after every long answer of his: each answer traced to where it lives now.
- Before a compaction, write the handoff card the handoff mod asks for. After one, read it, check
  it against git and the board, then archive it.
- A session may read every hand-off card written under its name, archived or not, and every card
  assigned or reassigned to it. Orch may read any hand-off card it needs. None of this needs the
  developer's yes. (Developer, 2026-11-21.)
- The board queue holds who owns what. A session reads it before starting, asking or creating.
  Immediately before dispatching a code-only helper, the parent checks its own assignment and gives
  the helper the assignment, version and scope in its brief. The helper uses that check and makes
  no board calls. The parent checks the assignment again before accepting the result.
  A card in Ready or Running has a queue row with its owner; orch writes the rows, and a session reports
  the state of its own row. The state `failed` is a verifier's finding: only orch sets and clears
  it.

## Git and worktrees

- Only orch touches main: the gate, pushes, pull requests, merges, new branches, worktrees (always
  with worktrunk) and installs. A builder commits on its own branch in the worktree orch gave it,
  and changes no other git state. Every other agent uses read-only git.
- Never use `git worktree add` or `git worktree remove`, `wt merge` or `wt step push`.
- A change to docs or rules only needs no gate round: it lands at once, by its own pull request.
  While a gate round runs it waits for that round to end, because a moved main voids the round.
  In the same turn orch merges main into every worktree and tells every session, with the new
  words.
- When the developer says "update AGENTS.md" or "update the constitutions", orch does the steps
  here without asking him again. The edit is surgical: it changes only what the order names.
  Before it lands, a new helper with no context of the edit reads each changed file whole and
  reports anything confusing, contradicting or said twice. When several files change, a workflow
  with a refuter does that. Orch fixes what the read finds with the smallest change, lands it as
  the bullet above says, and runs the install. Each session then reads each changed file again,
  whole, and confirms on the card orch names. (Developer, 2026-11-21.)
- A change to the install script alone (`scripts/stable-install.sh` and its test file) needs no
  gate round either: it is not core logic. Its own script tests run, a verifier reads it, and it
  lands by its own pull request. (Developer, 2026-11-21.)
- Land through a pull request: the local gate passes on the exact commit
  (`cargo xtask ci-job changed --base origin/main`), then merge. Hosted CI is off by the
  developer's ruling: the local gate on the exact commit stands alone.

## What no hook checks: these rules hold by your own hand

Developer's ruling, 2026-11-15: five guards are removed. Three stay: they protect his app, his
keys and his data folder.

- A helper writes to the board or to git only when its brief says so. A brief never lifts the
  rule above: only orch touches main, and only a builder commits, on its own branch.
- Images go under the folders named for them, never beside code.
- We do not build telemetry into Hylla.
- Never read or list the home folder, Documents, Downloads, Desktop, Mail or Messages. If macOS
  asks for access, the answer is deny.

@.claude/constitution/shared.md

<!-- This import leaves for orch's constitution once sessions are started by the launcher. -->
@.hylla/MACHINE.md
