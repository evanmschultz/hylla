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
  A memory card is a temporary note only. Write one rarely, name the card that will replace it,
  and archive it when that card holds the content. Never keep a rule in memory. A lasting thing
  found in memory moves to AGENTS.md or a constitution only with the developer's yes.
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

- Add no new debt. New core logic never goes into `hylla-cli`. Nothing new makes MCP call the
  CLI or makes ingest depend on it. Leave a module you touch cleaner than you found it, inside
  its own crate, with no behaviour change, in its own commit.
- Do not split, merge or move a crate, or move code between crates, as a side effect of other
  work. A move is its own small piece: agreed with orch first (orch knows which open branches
  touch that crate), read by a verifier, no behaviour change, the unchanged tests prove it.
- A move and an improvement are never in one commit. An improvement brings its own test or its
  own measured time.
- The target crate map is ruled by the developer. Until it is, bring a proposed move to orch.
- The target, ruled 2026-11-15 (DL-773): one core daemon owns all back-end logic. MCP, the CLI,
  the front end and the iOS app are clients that hold none and never call each other. No new
  logic goes into a client crate; a fix of an existing rule in place is not held.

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

Developer's order, 2026-11-15.

- Run every meaningful piece of work as a Claude Code workflow, not by hand in your own context.
  You manage it: scout the work-list, write the workflow (workers side by side, a stage that tries
  to refute, a synthesis), read its result, and check it once more yourself before a verifier
  sees it. A small mechanical step needs no workflow.
- This keeps your own context small enough to finish your tickets, and keeps the verifier agents
  free of what a workflow's own checkers should catch.
- Workflow agents keep your limits: no git changes, board writes only when the brief says so,
  nothing heavy outside the one-run rule.
- A workflow agent calls a tool from `node_modules/.bin`, never through `pnpm exec`.
- A workflow agent runs no test unless its brief names it.
  (Both lines go when no agent runs commands outside Hylla.)

## Bad code found on the way: report it, do not fix it alone

Developer's order, 2026-11-15. No bad code stays, even if old.

- When you meet an anti-pattern, bad code, a poor test or a wrong structure, old or new, report it
  to orch and the developer on a card in the same turn: what it is, where, why it is wrong, and
  how big the fix looks. Go on with your own piece.
- Do not fix it yourself beyond the module you are already touching, unless orch or the developer
  says so in words.
- Orch has a plain, small fix that fits the developer's intent done then or soon after, and tells
  him. A complex or heavy one goes to the developer with the research and a recommendation.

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
- An orchestrator session or a verifier asks the developer directly, on its own question card. No
  session relays another's question or answer. Sessions settle their own work with each other on
  the piece's card. Go to orch for load, heavy slots, the gate, landing, the order of the queue,
  and when two sessions' work must be untangled.
- When you got something wrong, "I messed up" alone means nothing. Say three things: what you got
  wrong, the fix you have already started, and what you changed so that it cannot happen again.
  Then make a card on which the developer says whether he agrees.
- Search the board before you ask or create. Each question explains itself in full: what the
  thing is, where it stands, what each answer does, and your recommendation. One decision per
  ask; several asks go on one `Q:` card in one batch.

## Board state

- Every agreed step, finding or promise becomes a card with a named owner in the same turn.
- A decision of the developer is held only when a contract, a ticket or a rule carries it in his
  words, with a link to his answer. A "settled" list holds nothing. Orch runs the audit of his
  words once a day and after every long answer of his: each answer traced to where it lives now.
- Every card sits in its true column. Whoever changes a card's state moves it in the same turn.
- Discussions holds ONLY what the developer must address. Move a card out the moment it no longer
  needs him. If it needs him, ask.
- Before a compaction, write the handoff card the handoff mod asks for. After one, read it, check
  it against git and the board, then archive it.

- The board queue holds who owns what. Before you start, ask or create anything, search the board
  and read the queue. A card in Ready or Running has a queue row with its owner; orch writes the
  rows, and a session reports the state of its own row. What blocks a piece is its row's blocker
  and a link, never a column. The state `failed` is a verifier's finding: only orch sets and
  clears it.

## Git and worktrees

- Only an orchestrator session changes git. Every other agent uses read-only git.
- A commit message is one lowercase conventional subject, about 72 characters, with no body and
  no trailers.
- Make and remove worktrees only with worktrunk, from the main checkout:
  `wt switch --create <name> --no-cd --yes`, then `wt step copy-ignored --from main --to <name>`;
  remove with `wt remove <name> --yes` after its pull request is merged. Never use
  `git worktree add` or `git worktree remove`, `wt merge` or `wt step push`.
- Land through a pull request: the local gate passes on the exact commit
  (`cargo xtask ci-job changed --base origin/main`), then merge. Hosted CI is off by the
  developer's ruling; when it is on, its run of that commit must also end green.
- Never rename a user-facing name without the developer's yes. No new external dependency without
  his approval.
- No telemetry, ever. Developer's order, 2026-11-16: "we don’t do ANY telemetry in hylla. EVER!
  and anything we have as a dep that does, we turn that off!" Hylla sends no usage, crash or
  tracking data anywhere. Whoever adds or updates a dependency or a tool checks whether it sends
  any, turns it off in the same change, and says on the card how it is turned off and how that
  was checked. A dependency whose telemetry cannot be turned off is not used.
- Never signal the stable Hylla app or its session daemon. Never go around a refused action.
- One case is not going around. When the safety checker refuses a shell command that only read or
  edited a file inside the work's folders, do the same thing with the Read or Edit tool and report
  the refusal on your card. Anything else refused (a delete, a search outside the work's folders,
  a network call) stops and goes to the developer.

## What no hook checks: these rules hold by your own hand

Developer's ruling, 2026-11-15: five guards are removed. Three stay: they protect his app, his
keys and his data folder.

- A helper writes to the board or to git only when its brief says so. A brief never lifts the
  rule above: only an orchestrator session changes git.
- Images go under the folders named for them, never beside code.
- Never read or list the home folder, Documents, Downloads, Desktop, Mail or Messages. If macOS
  asks for access, the answer is deny.

@.claude/constitution/shared.md

<!-- This import leaves for orch's constitution once sessions are started by the launcher. -->
@.hylla/MACHINE.md
