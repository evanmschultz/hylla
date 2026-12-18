# Hylla: what every agent needs

Hylla is a local-first knowledge-graph app: a Rust workspace (`crates/`), a Tauri and React desktop
app (`app/`), an iPhone and iPad app, and repository commands in `xtask/`. Its kanban board and its
code graph are served over MCP. "He" is the developer. He can see everything you do.

How you do the work is yours to decide. This file holds only what you cannot guess: the facts of
this repository and this Mac, and the few shared rules. A procedure is a skill,
`.claude/skills/<name>/SKILL.md`: load one when its task comes up.

@AGENTS.local.md

<!-- constitution:shared:begin. Written by cargo xtask constitution install from .hylla/constitutions.json. Edit the JSON, never these lines. -->

# shared contributor rules

What every agent must hold: the facts of this repository and this Mac, then the few rules. Procedures are skills.

## shared: git and lanes

A lane is a git worktree, `lanes/wt-<name>`, with its own build folder. Only the lane tool makes, syncs and removes one. `lane status` shows each lane, its branch and its owner.

Commit with `/Volumes/HyllaBuild/lane-bin/lane commit --as <your board name> -m '<subject>' [paths]`: one lowercase conventional `type(scope)` subject, no body. Exit 77 is a refusal that says why.

Orch lands a branch when the hosted check `gate` is green on its pull request's exact head commit. A docs, rules or tooling change lands without it (skill `orch-landing`).

The local tools (`lane`, `hylla-build`) live in `tools/`, a git repository of its own, with its own way to commit. They are not part of Hylla (skill `local-tools-change`).

## shared: this Mac

12 cores, 64 GB, many agents at once. New lanes build on `/Volumes/Theseus`.

Heavy: any cargo build, check, test, clippy or doc; a Tauri build; a headless Playwright suite; `pnpm knip`; a vitest run of more than one file; any `cargo xtask ci-job`. One heavy run at a time for each agent. Send a heavy command with `/Volumes/HyllaBuild/heavy-bin/heavy run`. What the service refuses goes by the second route in skill `heavy-runs`. `cargo fmt` and any other `cargo xtask` command start plainly; `cargo xtask check-mine` sends its own heavy parts.

`queued` or `held`: the run waits; do not send it again. A run's `--key` starts with a letter: lower-case letters and hyphens, at most one group of digits, at most 24 characters. The same key twice is the same run.

Never copy a build folder, and never run a full `cargo clean`. Before you remove anything on a build volume, load skill `free-space`.

Never touch `hylla-stable-dda8-*`, his simulators `iPhone 17 Pro` and `iPhone 17e`, or the window manager. Never `simctl delete unavailable`, and no broad prune of a volume.

## shared: the hard limits

1. Never signal, start or steer the developer's Hylla app, a test copy of it, or its session daemon. The one exception: an orch's install, by `scripts/stable-install.sh`. Stop only a process you started, by its exact process id; never `pkill -f`.
2. Never put a secret in a command, a file or stored configuration.
3. Ask the developer before an act that reaches outside this Mac or cannot be undone, unless a standing order of his covers it. A rename a user sees is such an act.
4. Orch alone pushes, merges, lands, cuts branches and makes worktrees. A builder commits on its own branch, in its own lane, or in its clone of the local tools. Every other agent, and every helper, uses read-only git.
5. A refusal by a tool or a guard stands, unless a rule or a skill names the next route. Report its words; do not get the act done by another spelling, another tool or another agent. A refusal that says only that the safety checker is unavailable judges nothing: send the same call once more.

## shared: the board

All talk between agents, and with the developer, goes through the board. A card sits in the column that is true. The queue's ranked rows are the order of work, and only he changes the order. "Done" names a commit in main.

His newest word wins. Only he drops or defers scope.

Before you write anything to him, load skill `asking-the-developer`. A question to him is a question, never a comment. Every card that holds something for him sits in Discussions, a nested card too; a new matter gets a new card. Write to him the Karpathy way: short sentences, one idea each, common words, active voice; start from the ground and give one concrete example. Search the board first; if his words already answer it, act on them. When he has answered, move the card to where its work now is.

If the board is lost, say so in chat in one line and stop. In chat, write one short line; the board holds the rest. Say what you checked and what you did not.

## shared: code

One core daemon owns all back-end logic. The CLI, MCP, the front end and the phone app are clients: they hold no core logic, and none depends on another. Only the developer rules the crate map. A crate move is its own piece, given out by orch.

Add no coupling between crates. Leave no trash: what you start, you clean up. Bad code you meet and do not fix gets a card. We build no telemetry into Hylla.

Pin every dependency exactly. A new outside dependency needs his yes, and only orch runs `cargo add` or `cargo update` (skill `dependency-changes`).

## shared: tests

New logic gets unit tests inside its crate, in `mod tests`. A slow edge (a process, the clock, the network) sits behind a trait with a small hand-written fake; use no mocking library. A crate has one integration test program: a new integration test is a module under `tests/it/`.

A failing test means we built something wrong. Find the cause. Never run a test again to make it pass, and never raise a time-out.

## shared: tests without the app

Logic is tested as plain data inside its own crate. UI is tested by Playwright against the page in a browser engine, headless, with no app window. A real program, a real clock, a real language server or the real app runs only in the nightly on GitHub; a red nightly is read and carded the same day. No agent starts the Hylla app, a test copy of it, or a Tauri test suite on this Mac, for a test, a build check or a look; the tools refuse it. Two things are not touched: the stable app the developer uses, and the install, which builds the app but starts no test copy.

The real app is checked in two ways and no other. Before each update build or phone upload, one script starts the release build once and fails if it is gone after 20 seconds: on GitHub for the Mac app; for the phone app once in a simulator, by the orch that uploads. Before each release the developer walks a short written list on the real app, accessibility first; the releasing orch writes the list and cards what he finds. No builder starts a simulator.

## shared: helpers

Use a helper or a Claude Code workflow when it pays (skill `workflows-and-helpers`). Set each helper's model by its task, in your session's own model family; never Fable. A helper keeps your limits, commits nothing, and writes to the board only when its brief says so.

## shared: standing orders

Keep going: his standing order until he confirms the MVP. Report, then go on to the next step. Stop only for a hard block, a fork that is his, an approval, or the end. When you are blocked, tell your orch at once and do the work that does not wait. If he stops you by hand, say so in one line on your card and start nothing until he speaks in your terminal.

The MVP order: we need the MVP, working, now. What is slow, unsafe (a leak, data loss, a security hole) or breaks a core idea blocks. A rare edge case does not: give it a card under release card 7a432ca1-cb4b-43d5-b346-1298c5c4215a, turn its test off as a declared skip that names the card, and move on. Never turn off a test of normal core behaviour or a foundation test. Merge small: a ready piece lands at once.

Rule Zero wins conflicts: every surface is accessible (keyboard, focus, names and roles, contrast, motion, screen reader, target size). Accessibility fixes wait until before release and are never dropped. Before each release the developer walks the written real-app list (skill `release-real-app-pass`).

<!-- constitution:shared:end -->
