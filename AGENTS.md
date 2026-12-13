# Hylla: rules for agents

Hylla is a local-first knowledge-graph app: a Rust workspace, a Tauri and React desktop app, and
an iPhone and iPad app. Its kanban board is served over MCP. This file holds what must be in view
at every start. An orch is a session of the orch agent type; the board says which orch manages
you ("Talking").


> [!IMPORTANT]
> Human dev can see everything done!

## Versions

- Each app update built on this Mac bumps the shared version (the `hylla` program and the Mac app) by one patch
  step (0.0.2, 0.0.3, ...); orch does it as part of the install duty. At release, when the
  repository moves to the hylla-up organisation, every version, the phone app's too, goes back to
  0.0.1. (card build-each-build-bumps-its-version-reset-to-0-0-1-at-release-2026-11-23)
- A build that GitHub makes (`.github/workflows/app-update.yml`) needs no bump by orch. It sets the
  shared version at build time to the committed patch number plus GitHub's count of that workflow's
  runs, and commits nothing; so its numbers rise and may skip. At the release reset the workflow
  gets a new name, so its count starts again. `scripts/update-from-github.sh` installs a build only
  when its commit is newer than the installed one. (card f1b39cc3-aad4-402a-833d-fd9d139e553b)
- The phone app has its own version; it moves one patch step only when the phone app is built and
  uploaded. Orch builds it and uploads it to TestFlight only when a change reaches it: a file the
  phone app is built from changed since its last upload, or no record says when it was last
  uploaded. (cards
  progress-where-we-are-and-how-we-move-again-2026-11-19,
  q-orch-phone-app-build-bump-and-upload-only-when-the-phone-changed-2026-11-24)

## Where things live

- The order of work is the queue: its ranked rows. No file holds it.
- Lasting rules and procedures live in `.hylla/constitutions.json`. `cargo xtask constitution
  install` writes the shared rules into this file between its marker lines, and the role files
  and the skills, from it. Edit the JSON, then run the install. Never edit a written file.
- Memory is the board's Memory column, never Claude Code's built-in memory, which is switched
  off. At every start, read the titles of the Memory column's cards and open the ones your work
  touches. Write a memory card rarely.
- At every start, read the glossary on the board: card `glossary-2026-11-16` and the cards it
  links. Use its words. If it has no word for a thing you must name, ask the developer on your own
  Q card.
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
- Docs match code and decisions. When a number, a path or a rule changes, the same turn changes
  every file that states it; whoever changes it reads those files back and says so on the
  card of the change. (card
  order-gate-only-on-the-gate-volume-and-every-heavy-run-through-the-run-service-find-the-gap-and-fix-it-2026-11-24)

## Architecture: no new debt, and moves apart from improvements

The crates are too coupled and the build is slow because of it.

- Add no new debt. Nothing new makes ingest depend on the CLI. Leave a module you touch cleaner
  than you found it, inside its own crate, with no behaviour change, in its own commit.
- Do not split, merge or move a crate, or move code between crates, as a side effect of other
  work. A move is its own small piece: agreed with orch first (orch knows which open branches
  touch that crate), read by a verifier, no behaviour change, the unchanged tests prove it.
- A move and an improvement are never in one commit. An improvement brings its own test or its
  own measured time.

## No trash: what runs cleans up after itself

- We leave no trash, whoever made it. Clean what is yours. Report what is not, in the same turn,
  as "Bad code found on the way" says.
- Whatever you start, you clean up: a test removes what it made, a script its scratch files, a
  session its helpers' output, a tool its old state. No separate watcher does it for you.
- Kept on purpose, and only this: state that keeps the next run fast (a warm build folder, the shared
  compile cache within its limit, a running language server). It has a stated limit and a tool
  that holds it, never a habit.
- Write a log or probe output only in your session scratchpad, or in the evidence folder of the
  card it serves when a run fails. Never write one loose on the build disk. Remove evidence when its
  card is done. One exception: the install script keeps the log of each install in
  `~/Library/Logs/Hylla/stable-install/` and itself removes its logs older than 30 days. (cards
  answer-docs-rules-and-constitutions-what-is-edited-now-what-closes-and-nine-questions-2026-11-23,
  ef05de66-2272-46c3-8f93-c86ef5111985)
- The output of a check that passed may be shown on the card of its piece: a short part of it,
  pasted into the comment or result entry that reports the check; no file is added to the card for
  it.
  (card q-orch2-the-verifiers-result-on-a-card-and-proofs-in-the-cascade-eight-decisions-2026-11-25)
- Code for an idea we dropped goes out when you meet it: a dead leftover as its own small piece;
  anything a person could still want, by the developer's ruling.

## Meaningful work runs as Claude Code workflows

- You manage. A meaningful piece has several parts, high risk or real judgement. It runs as a
  Claude Code workflow: workers side by side, a stage that tries to refute, a synthesis. One
  helper, or the session itself, does a small or mechanical piece. A builder's ticket that its
  orch marks as built without a workflow follows "Managing orchs and builders". Orch runs landing
  and its own git itself.
  (card q-orch3-where-we-waste-time-tokens-and-machine-against-terax-zephium-and-herdr-2026-11-29)
- A managing orch runs no workflow that builds: "Managing orchs and builders" says what it runs.
- Why: your context stays small, and the work gets its extra reviews before a verifier session
  sees it.
- Scout the work-list first. Read the result and check it yourself after. In the ready call, say
  which Claude Code workflow ran, if one ran, and what its refuters found.
- The agents of a Claude Code workflow keep your limits: see "What no hook checks" and the shared rules "non-orch agents
  use read-only git" and "read-only work never waits for load".
- Every agent a session starts, in a Claude Code workflow or not, runs on its session's model family: a
  Claude session's agents on Claude, an OpenAI session's on OpenAI, a Kimi session's on Kimi.
  (card q-unblock-agents-2026-10-29)
- A workflow helper runs on the session's model unless the script sets `model`. Set `model` on
  every helper, by its task. Never leave it to the session's model, and never Fable.
- In a Claude session: Haiku for a lookup or a count, Sonnet for a mechanical edit or a plain
  read, Opus for building, judging, refuting and synthesis. Size, complexity and risk decide. When
  unsure, go one step up. A session of another family picks the matching tier of its own family.
- Try a workflow on a slice first. Keep it under 10 helpers unless the work is wider; then say why.
- A research workflow compares independent alternatives on the same criteria and ends with a
  refuter.
  (card q-orch3-where-we-waste-time-tokens-and-machine-against-terax-zephium-and-herdr-2026-11-29)
- Every verifier read uses Claude Code's `/code-review` skill, in its workflows too.
  (card q-orch3-where-we-waste-time-tokens-and-machine-against-terax-zephium-and-herdr-2026-11-29)
- Say in the report which model each helper ran on. (cards
  find-agent-rules-and-workflows-where-we-waste-time-tokens-and-machine-against-terax-zephium-and-herdr-2026-11-29,
  q-orch3-where-we-waste-time-tokens-and-machine-against-terax-zephium-and-herdr-2026-11-29)
- An agent of a Claude Code workflow runs no test unless its brief names it.

## Managing orchs and builders

A managing orch is a session of the orch type that holds a set group of queued tickets and the
builders working on them. (card 6d2af882-3513-4b7d-a5fb-2c332a8bd5c9, question 36; cards
5fc83ecb-8ab7-4846-9a83-9eeab64ddad1, 938c2c6c-49c8-49f9-bf18-dfde4ac3351f)

- A managing orch's main work is to keep its builders moving on its group of tickets and to talk
  to the developer.
- A managing orch may do a short, simple fix itself or with one helper. It may run its own
  research workflow, or a research and debate workflow. It runs no workflow that builds: building
  goes to a builder.
- A builder is started by its managing orch through the launcher, as an astra session from the
  stored start profile, for one ticket or one small set the orch names. When the ticket is landed,
  the orch ends the builder through the board and starts a fresh one for the next ticket. The
  worktree and its warm build folder stay only as "Git and worktrees" says for its volume.
- When the orch that owns a builder's queue row writes on the ticket that the ticket is built
  without a workflow, the builder builds it itself with single helpers it starts, and names each
  helper's model and findings in its ready call. It asks nobody for a workflow opt-in. The orch's
  launch line may say the same; the ticket's words rule. (card
  c09816be-5f02-4cfe-a364-f0d62e34608d)
- When its group is done, a managing orch writes one hand-off card with the handoff skill, and a
  new session takes the next group.
- Until Hylla's own workflows can be seen in the board's graph and flow view, managing orchs start
  and end builders by hand through the board tools; no cascade does it.

## Bad code found on the way: report it, do not fix it alone

No bad code stays, even if old. (card afa0052d-574f-4846-8de2-5a9eafd3f7ca)

- When you meet an anti-pattern, bad code, a poor test or a wrong structure, old or new, put it on a
  card in the same turn: what it is, where, why it is wrong, and how big the fix looks. Go on with
  your own piece.
- A plain, small fix goes only to the orch that owns the queue row. That orch has it done then or soon after, when it fits the
  developer's intent, and notes it on the card the finder posted.
- A complex or heavy one goes to the developer, with the research and a recommendation: you post
  the Q card, and the orch that owns the queue row adds its view there.
- Do not fix it yourself beyond the module you are already touching, unless that orch or the developer
  says so in words.

## Nothing is dropped: the queue keeps us honest

- Every open question, owed step and later refinement gets a card. The orch that owns the queue row gives it a queue row and
  links it to the cards it touches.
- A question is asked and answered before its work can start. Until then keep moving on the rest,
  in the order of his priorities.
- The queue row reminds its assignee to bring him the question, the wayfinding or the grilling in
  time, with what we learned.
- Nothing leaves the queue unless it is done, he deferred it, or he no longer wants it.
- A row without an assignee and a rank is never handed out. The orch that owns the queue row
  keeps several ranked rows ahead in each managing orch's group, in the order he set, so that the
  orch starts a fresh builder on the next row when a ticket lands; orch still cuts its branch.
- Before the work of a queued piece starts, its assignee checks that the ticket is still right and
  good, and asks him where needed. A large or risky piece gets a full research workflow. A
  small or mechanical piece gets a short check: one Sonnet helper reads the ticket against the code
  and the board. (cards
  bc-performance-keep-1-2026-11-23,
  q-orch3-where-we-waste-time-tokens-and-machine-against-terax-zephium-and-herdr-2026-11-29)
- The daily audit of his words (see "Board state") lists three more things: every queue row with no
  rank or no assignee; every row blocked by a card that is Done or archived; every worktree or branch
  that holds unlanded work and has no row. The orch that owns the queue row fixes or cards each the
  same day. (card
  answer-the-load-balancer-in-hylla-and-work-queued-to-a-ready-agent-where-it-stands-2026-11-23)
- Queue first, then anything else. The moment an answer or an order of his is read, the orch that owns the queue row gives it
  its card and a ranked row with an assignee, placed by his priorities and beside the work it fits.
  Nothing else happens with it before that, an acknowledgement aside: no reply to him, no build, no
  research on it. (card f64edf49-d0d3-4f01-a8c0-faea038a7afc)
- An answer or a new idea of his changes what we build, not when: he often speaks of things
  several steps ahead. An answer unblocks its piece; the piece keeps its place in the queue.
- A standing order of his that moves rows: gate and tooling fixes are always the highest priority.
  The orch that owns the queue row ranks them ahead of every other row of the builder that holds them, and gives a second
  builder the follow-ups when one fix would wait behind another fix; there too they rank first.
  (cards
  order-find-why-the-gate-disk-is-too-tight-and-get-the-agreed-gate-and-cargo-fixes-done-2026-11-24,
  q-orch2-the-rules-read-ten-decisions-that-change-what-agents-do-2026-11-24)
- A fix he said yes to (to the gate, the tooling, the machine set-up, or a fault) ranks within its
  assignee's first three rows, unless he ranks it lower in words. It does not wait more than three days
  unstarted: on day three the orch that owns the queue row brings it to him with the reason. No two rows of one assignee share a
  rank. "Done" names a commit in main, or it is not done. An ask he repeats folds into its open
  row; no second row is made beside it. The daily audit also lists every such row older than three
  days with no branch, every row whose fix is already in main, every branch with a green ready call
  that has no pull request after a day, and every live setting that is only in an untracked file. (card
  order-find-why-the-agreed-gate-tooling-and-machine-fixes-are-still-not-in-the-repo-and-get-them-in-2026-11-24)
- Only he changes the order, in words. One exception: orch may run a small queued piece beside
  big pieces when a heavy slot is free and it slows nothing.
  (card q-fable4-workflow-step-agents-and-agent-types-2026-11-21)

## Talking

- Chat is one short line: a card's title and column and a few words. The board holds the rest.
  Write more in chat only when the developer asks there.
- One exception: if your connection to the board is lost, say so at once in chat, in one line that
  ends your turn, so the developer's terminal notifies him. Write nothing else in chat. When the
  connection is back, put what you did meanwhile on the card of your piece or duty.
  (card 11e50d79-27d4-4b1f-8eeb-dd3657fa2470)
- Your orch is the owner of your queue row. An orch takes a row over by writing its name as
  owner; the board tells the one who had it and you. The duties only one orch holds at a time (filing
  his answers and the queue, the daily audit) are standing rows on the board, each owned by one orch; no file names which orch. "Orch" is only the default
  name of the orch agent type. Any orch lands the pull requests of its own builders. (cards
  a62797e3-da9f-46eb-b543-914352be7c02,
  q-orch-many-orchs-the-queue-rows-owner-is-the-managing-orch-four-questions-2026-11-24,
  q-orch2-nine-hand-off-cards-of-sessions-that-are-gone-sit-in-running-may-orch-read-and-archive-them-2026-11-24)
- A decision of yours about what a name, an id or a record means goes to the developer first, as a
  question on your own Q card. "No user sees it" is not a reason to decide alone.
  (card q-orch-i-ruled-the-name-lock-without-asking-you-do-you-agree-with-what-i-change-2026-11-24)
- Write short sentences, one idea each, common words, active voice.
- Write no clock time or date of writing in a card or comment: the board stamps every entry. Write
  a time only for a goal or an estimate, when needed.
- Address the developer in two ways only. What he must answer is a question, never a comment, on
  a card in Discussions: your own Q card, or the card that holds the matter. A reply to words of
  his, an answer he asked for too, is a comment on the card he wrote them on; it never changes a
  question. Nothing else names him in `to` or notifies him, and a helper never addresses him.
  (card rules-the-developer-is-addressed-only-by-a-question-or-a-reply-2026-11-30)
- Address a session (`to`) only for a state change it must act on. Progress goes on the card with
  `notify: false` and no `to`. Never pass both `to` and `notify: false`.
- Write each link the shared rule "communicate through the board only" asks for, a sub-card's too,
  as `[its title](./ref/<key>)`. A file is linked the same way, by its absolute path. Never write
  "that card" or "the ask above". A person types `[[` for the same thing. Links are what a reader clicks
  and what builds the board's graph.
- A new card has no parent unless it is truly a part of one piece of work. The board shows
  top-level cards only.
- Every session asks the developer directly, on its own Q card, when the thing needs him. Other
  work goes to the agents it touches, on the piece's card. Ask your orch for the big picture, for
  architecture, and for load, heavy slots, landing and untangling two sessions; ask the orch that owns the queue row for queue order. The orch
  answers on the piece's card. When the answer needs the developer, you post the Q card and the
  orch adds its view on it. It opens no second Q card for that question. No session relays
  another's question. A helper is not a session: its parent asks its question, on the parent's own
  Q card. (card afa0052d-574f-4846-8de2-5a9eafd3f7ca)
- Before you ask him, search the board. Search his answers, his comments and archived cards too,
  and name each search in the question. If his words or a rule already give the answer, do not
  ask: act on them and link them on the card. Where the question
  says where things stand, name the cards the search found, or write "searched for <words>, found
  none". Check each claim in the question against the code, a log or his own words, or mark it
  unverified. The view of the orch you asked follows the same rule. (card
  order-agents-search-the-board-for-his-answers-before-they-ask-him-what-is-settled-his-words-2026-11-25)
- A question's text never changes after it is asked. When a fact or a word must change, close it
  and ask it again, whole, on the same card. To close it, answer it yourself: "Closed by <your
  name>. This is not the developer's answer. Replaced by <the new question, as a link>." Never
  correct or extend a question by a comment: he cannot read comments beside a question. This rule
  must be rewritten soon, shorter and narrower.
- If orch has not answered within 30 minutes of your addressed line on a thing only orch can do (a
  branch, a landing, a merge of main into your lane), write one line on the card
  that holds your ask, addressed to every orch. Write it once, and go on with your other work
  meanwhile. (card q-retro-orch-three-proposals-2026-11-23)
- When you got something wrong, "I messed up" alone means nothing. Say three things: what you got
  wrong, the fix you have already started, and what you changed so that it cannot happen again.
  Then make a card on which the developer says whether he agrees.

## Board state

- The board is a kanban: every card sits in its true column, and moves in the same turn its state
  changes.
- The board shows the real state, always. The moment he has answered every question on a card, or
  has heard an answer he asked for, the session that asked moves it in the same turn: out of
  Discussions to where its work now is (Ready, Running, Backlog, Done or Deferred).
- Before a session ends any turn, it checks every card it owns or asked on against the shared rule
  "keep owned work in its true state". A wrong column is fixed then, not later.
- The orch that owns the queue row reads every column once an hour and moves, or names to its owner, every card in a wrong
  column. (card
  order-find-why-the-gate-disk-is-too-tight-and-get-the-agreed-gate-and-cargo-fixes-done-2026-11-24)
- A decision of the developer is held only when a contract, a ticket or a rule carries it. A
  ticket or a contract quotes him and links his answer; a rule states the decision and names the
  card. A "settled" list holds nothing. The first line of every ticket card is his own sentence,
  quoted, with a link to where he said it; a verifier's first check is that the work stays inside
  that sentence. The orch that owns the audit row runs the audit of his
  words once a day and after every long answer of his: each answer traced to where it lives now.
- Before a restart or a close, use the handoff skill: one hand-off card that names the session
  that gets it. No hand-off is written for a compaction. A session that starts or resumes reads the
  hand-off card for its name, checks it against git and the board, then archives it. If the board
  sent it none, it searches the board for `HANDOFF` and its name.
  (card q-orch3-where-we-waste-time-tokens-and-machine-against-terax-zephium-and-herdr-2026-11-29)
- A session may read every hand-off card written under or addressed to its name, archived or not, and every card
  assigned or reassigned to it. Orch may read any hand-off card it needs. None of this needs the
  developer's yes.
- The board queue holds who owns what. A session reads it before starting, asking or creating.
  A card in Ready or Running has a queue row with its owner; the orch that owns the queue row writes the rows, and a session
  reports the state of its own row. The state `failed` is a verifier's finding: only that orch sets and
  clears it.

## Git and worktrees

- Every commit goes through our git tool, `/Volumes/HyllaBuild/lane-bin/lane`, never through
  `git commit`: `lane commit --as <your board name> -m '<subject>' [paths]`. A builder commits
  only in the lane recorded as its own; an orch may run every command on any worktree; a helper
  never runs `lane commit`. This is how a builder makes the commit that the shared rule "non-orch
  agents use read-only git" allows it. Exit 77 is a rule's refusal: do what its sentence says,
  and never retry with git. `lane status` shows every lane, its branch and its owner;
  `lane --help` shows the rest. With no paths, `lane commit` refuses when untracked files exist:
  name the paths.
  The name you pass is your honest claim; the tool cannot check it.
  One exception: a local tools change is committed with plain `git` (bullet "Local tools").
  (card q-orch-auto-mode-was-right-about-commits-and-should-git-go-through-the-one-tool-2026-11-29)
- Orch starts a branch with `lane cut`, records a lane's owner with `lane own`, merges main into
  lanes with `lane sync` and removes a lane with `lane release`, and gives an existing worktree that
  worktrunk did not make its build settings with `lane prepare`. `lane cut --for <builder>` records
  the builder as the owner; `--slot <absolute path>` starts the branch in a standing, clean lane on /Volumes/Theseus.
  `lane sync --all` merges into every lane whose uncommitted and untracked files sit at no path
  main brings, and exits 3 when it skipped or aborted one. `lane land`, after its merge, runs the
  same sync on every other lane and, when the merge changed `.hylla/constitutions.json`, the rules install in the main
  checkout and each lane it merged into; what is left undone it prints and exits 3. It then frees
  the landed lane's build output: it keeps the newest build of each artifact (one, not the three
  a `ci-job` run keeps) and removes no folder; `--keep-build` leaves the output as it is.
  `lane free --as <orch> <the lane's absolute path>` does the same by hand for a lane whose
  branch has landed, and refuses a lane with uncommitted files. The tool refuses when a worktrunk hook is unapproved: then ask the developer. The tool runs worktrunk
  and git for these itself. `lane land` pushes the branch, opens the pull request and merges it.
  With `--hosted` it lands a commit whose hosted check `gate` is green on the pull request's exact
  head commit; `--wait` waits for that check. It refuses (exit 77) when main gained commits since
  that head that meet the head's own change: main changed `xtask/` or `.github/`, or a crate one
  side changed is one the other side changed or depends on. Then orch merges main into the lane
  with `lane sync`, pushes the lane's head with `lane land --hosted --push-head`, and lands on the
  new green run. `--docs-only`,
  `--tooling` and `--install-script` land the changes the bullets below name. (cards
  a62797e3-da9f-46eb-b543-914352be7c02, 4057d59d-b5ef-44be-b911-e2b728846453)
- No tool resolves a merge conflict. Orch runs `lane sync --keep-conflict <lane>`: the merge stays
  open and the tool names the conflicting files. The builder, or an Opus helper it briefs, resolves
  them by hand. The tests of the touched crates pass. A second helper reads the hand-made lines.
  Then orch stages each resolved file with `git add` and closes the merge with
  `lane commit --conclude-merge`. A big conflict stops until the owners of both sides agree. (card 98e40122-9318-4f15-a063-87ea69b6c85b)
- Who may change git state: the shared rule "non-orch agents use read-only git". Installs: any
  orch, as the orch rule "perform only the authorized release duties" says.
- Only the lane tool makes, syncs and removes lanes. No agent, orch too, runs a `wt` or
  `git worktree` command that changes anything: a hook refuses it. `wt list`, `wt config show`,
  `wt config approvals list`, `git worktree list` and `--help` pass. Orch fetches with
  `git fetch origin`, and one fetch serves every worktree.
- A lane on /Volumes/HyllaBuild or /Volumes/HyllaGate finishes the branch it holds and is then
  released with its build folder. Every new branch is cut into a new lane, whose build folder is
  on /Volumes/Theseus. A lane on Theseus is a standing slot: the next branch may start in it, so
  the folder's name is often not its branch. (card 6d2af882-3513-4b7d-a5fb-2c332a8bd5c9,
  question 39) Name a worktree by its absolute path in `lane own`, `lane sync`,
  `lane release` and every `git -C` command. `wt list --format json` shows the branch and state
  of each.
- Worktrunk runs the hooks in `.config/wt.toml` unasked only when the developer has approved them
  (`wt config approvals list`). After a change to that file, or a move of the project's folder,
  orch asks him to approve them again.
  (card 58eefa34-e7ac-427a-b0b5-e11b298b9b3f)
- A builder's branch lives under one day and takes in only main, merged by orch. Each ready branch
  has its own pull request; several may land together as a batch (the merge gate bullet). (cards
  answer-docs-rules-and-constitutions-what-is-edited-now-what-closes-and-nine-questions-2026-11-23,
  a62797e3-da9f-46eb-b543-914352be7c02)
- The merge gate is the hosted gate on GitHub: `.github/workflows/hosted-gate.yml`. Its check
  `gate` must be green on the pull request's exact head commit; then orch lands with
  `lane land --hosted`, which can still refuse when main has moved (the bullet on `lane land` above
  says when). Several ready pull requests may land on one run instead:
  `lane land --hosted --batch <lane> <lane> ...` opens one pull request of all of them merged
  onto main, and the green `gate` check on that pull request's exact head commit is the proof for
  each. When main moves under a batch where the batch reaches, the tool makes a new one. A red batch
  lands nothing; orch drops it (`--drop --batch`). When the failed jobs show which piece is at fault
  and it is fixed, the pieces may go into one new batch. When they do not show it, or the new batch
  is red too, they land one at a time. No gate round
  runs on this Mac. A docs or rules change, the install script and a tooling change land with no
  `gate` check, as the bullets below say. (cards
  a62797e3-da9f-46eb-b543-914352be7c02, 24e55a62-e4d6-48f7-9cc9-9f9ec417096d)
- A red hosted run: the orch that opened the pull request reads the failed jobs. The builder fixes
  them on the same branch, and orch pushes again. A newer push cancels the older run. (card a62797e3-da9f-46eb-b543-914352be7c02)
- A docs-only or rules-only change needs no `gate` check, and neither does a change to the install
  script alone (`scripts/stable-install.sh` and its test file). Each lands by its own pull
  request. The install
  script's own tests run first, and a verifier reads it.
- A docs or rules change (AGENTS.md, the constitutions, a skill) is merged into main at once.
  In the same turn orch merges main into every worktree and tells every session the new words.
  After the merge into each
  lane, orch runs the constitution install there, runs that lane's session start hook, and writes
  on the rules change's card the list of checkouts whose start hook loads the new rules. (cards
  order-find-why-the-gate-disk-is-too-tight-and-get-the-agreed-gate-and-cargo-fixes-done-2026-11-24,
  rules-owed-the-rule-texts-he-said-yes-to-that-are-in-no-rules-file-2026-11-24)
- A tooling change needs no `gate` check and never waits for one: `xtask/`, `.claude/hooks/`,
  `.hylla/explain-kit/`, and `scripts/` other than the install script. Orch lands it at once by
  its own pull request when `cargo xtask ci-job lint` and the tool's own tests pass on the exact
  commit, names both results on the card, and merges main into every worktree as for a docs
  change. `lane land --tooling` refuses when main gained commits since the branch's head under
  `xtask/` or under a tool folder the change also changes; then orch merges main into the lane
  and runs the lint job and the tool's tests again. A pull request that also changes app or core
  code needs the green `gate` check. A change in `tools/` is not a tooling change: see "Local
  tools".
- Local tools: `lane` and `hylla-build` live in the main checkout's `tools/`, a git repository
  of its own that the main repository ignores, so GitHub never sees it. Lanes run the installed
  programs. Each tool has its own version, apart from the app's. `tools/README.md` holds the
  shared facts and the install. A tools change:
  1. The builder clones `tools/` into its session scratchpad, commits on a branch there, and
     names the clone's path and branch on the card.
  2. A verifier reads the branch with `/code-review`. A change that signals processes or
     changes a stored format waits for that read before step 3.
  3. The orch that owns the standing tooling duty row fetches the branch into `tools/` and
     merges it with `--ff-only`.
  4. That orch runs, from the main checkout,
     `cargo xtask heavy-run --holder <its name> --wait -- sh tools/install.sh` (route 2: the run
     service takes no checkout of another repository, and `tools/` is one), and posts the install's last lines on
     the card.
  5. After a good install the builder removes its clone. After a failed one nothing is
     installed; `tools/` keeps the merged commit, and the builder fixes forward on a new branch. That orch puts a bad install back
     with `sh tools/install.sh --rollback`.
  (card fc97ba5c-5998-4e83-a8dc-2d6f55bddb7e)
- When the developer says "update AGENTS.md" or "update the constitutions", orch does the steps
  here without asking him again. The edit is surgical: it changes only what the order names.
  Before it lands, a new helper with no context of the edit reads each changed file whole and
  reports anything confusing, contradicting or said twice. When several files change, a Claude Code workflow
  with a refuter does that. Orch fixes what the read finds with the smallest change, lands it as
  the bullets above say, and runs the install. Each session then reads each changed file again,
  whole, and confirms on the card orch names.

## What no hook checks: these rules hold by your own hand

- A helper writes to the board only when its brief says so.
- An image made for a test or for development is scratch: keep it in your session scratchpad, or
  in the evidence folder of its card when a run fails, and remove it when the work is done. An
  image a card needs is attached to the card with the board's attach tool and linked. Never leave
  an image beside code.
- We do not build telemetry into Hylla.
- Library source (a crate's or a package's) is read from a public download of the version the lock
  file names, unpacked in your scratch folder and removed when the work is done; never from
  `~/.cargo`, `~/.rustup` or another cache in the home folder. Orch says where to download from.
  (card q-retro-orch-three-proposals-2026-11-23)
- An agent checks a local explainer page with the repository's own Playwright, headless: pages
  under `.hylla/explain/site/` or `.hylla/explain/source/` only, screenshots into its
  scratchpad. This is by design. One page check with one browser is light. Never an outside site, a window on his screen, the
  `mcp__playwright` tools, his browsers, a login or a download.
  (card b9a79b21-0fbd-4ff8-9fe8-5e30f15fa781)

## This Mac: build folders and heavy runs

This Mac has 12 cores and 64 GB. The build volume is `/Volumes/HyllaBuild` (279 GiB).
`/Volumes/HyllaGate` (130 GiB at most) is a second build volume for lanes. New lanes build on
`/Volumes/Theseus`. (card a62797e3-da9f-46eb-b543-914352be7c02)

### Session and build folders

- The session's environment holds `CASCADE_SCRATCH_ROOT=/Volumes/HyllaBuild`, and `hylla-build` is
  on the path (`~/.cargo/bin/hylla-build`): the hooks need both.
- A worktree is `lanes/wt-<name>`. Its worktrunk hook claims and marks
  `/Volumes/Theseus/hylla-build-wt-<name>` (a lane on the two older volumes:
  `/Volumes/HyllaBuild/hylla-build-wt-<name>`) and writes it into the worktree's
  `.hylla/cargo-build.toml`. A plain `cargo ...` in the worktree builds there, with no prefix.
  Cargo makes the `-tauri` and `-mobile` siblings on first build, unmarked. Removing the worktree
  deletes only a build folder that carries its owner marker.
- Nothing refuses a build outside the build volume. A worktree made without worktrunk builds into
  `target/` on the boot disk: never make one. One that exists gets its settings with
  `lane prepare --as <orch> <its absolute path>`.
- The main checkout builds in `hylla-build-main` and has no `jobs` cap.
- `tools/` builds in `/Volumes/Theseus/hylla-build-tools`, set in `tools/.cargo/config.toml`. A
  builder's clone of it sets `CARGO_TARGET_DIR` to
  `/Volumes/Theseus/hylla-build-tools/clones/<builder>`; the orch that owns the standing tooling
  duty row removes that folder after the install. Each install builds in a new folder,
  `/Volumes/Theseus/hylla-tools-install.*`, which the install script removes when it ends. (cards
  fc97ba5c-5998-4e83-a8dc-2d6f55bddb7e, 59cd7632-492a-4fb0-9fb7-6abcb3aa2ca3)
- Never copy or clone a build folder. Cargo decides by file time, so a clone rebuilds every crate of
  ours anyway, and test programs keep the donor's paths.
- A run in a lane is capped by config, with no flags. Cargo compiles by `jobs = 6` in the
  worktree's `.hylla/cargo-build.toml`. `cargo nextest run` takes 6 threads by its default profile.
  Vitest takes 4 workers by its config; `XTASK_VITEST_WORKERS` changes that.
- Never pass vitest `--maxWorkers`. Never make the file `.hylla/gate-checkout`: it gives a
  checkout every core.

### Heavy runs: which route

- Heavy: any cargo build, check, test, clippy or doc; a Tauri build; an end-to-end suite; a
  simulator; `pnpm knip`; a vitest run of a folder or of the whole suite; any `cargo xtask ci-job`.
  Light: the Vite dev server with one browser, the type check, biome, vitest unit tests of one
  file. Compiling xtask itself, to run a `cargo xtask` command, needs no route: run it plainly.
- The developer wants the machine at its edge. The service judges load; you send.
- Route 1, the run service, whenever it takes the command. It is one program, `heavy serve`, that
  the developer starts in a Ghostty window with `sh /Volumes/HyllaBuild/serve.sh`. Its own files
  (its program, logs, grants, locks and `serve.sh`) live on `/Volumes/HyllaBuild`. Send a run like
  this, from anywhere:
  `/Volumes/HyllaBuild/heavy-bin/heavy run --key <short word> --checkout <absolute path of your lane> -- cargo <...> --locked <...>`
  - The service knows a lane by the folder `--checkout` names: any worktree of this repository may
    send, with no name and no credential. `--holder <your session name>` is a label only. Only an
    operator job reads a credential.
  - `--key` is one short plain word of your choice, new for each new run. The same key sent twice is
    the same run.
  - Write the client path `/Volumes/HyllaBuild/heavy-bin/heavy` out; never a variable, never the copy
    in a build folder.
  - The run builds in your lane's own build folder, as a plain cargo would. Its whole output is in
    `/Volumes/HyllaBuild/heavy-queue/runs/<run id>/output.log`. Read it with the Read tool.
    `heavy: <id> ok exit 0` or `failed exit N` is the end line. The service removes a run's
    folder 48 hours after the run ended, and its output sooner when the run folders pass 1 GiB.
- Route 2, the old two locks, only for what the service does not take yet: `cargo xtask ci-job ...`,
  Playwright, knip, a Tauri build, and a cargo call the service refused for a flag.
  Use it for nothing the service takes. It runs two at a time, on the locks
  `/Volumes/HyllaBuild/fable-heavy-1.lock` and `fable-heavy-2.lock`; `cargo xtask heavy-run --status`
  says who holds each. It needs `.hylla/heavy-run.toml` with `lock_root = "/Volumes/HyllaBuild"` in
  the checkout; worktrunk copies that file into a new lane from the main checkout.
  Start it with `cargo xtask heavy-run --holder <your session name> --wait -- <program>`. Use route 2 for everything while the service is
  closed: orch's newest line of "closed" or "open" on the card "Ghostty run service: one Rust queue
  for local builds and tests" (93d6c5b7-f1b7-4d98-9db9-ef06bec2908e) says which.
- Never send a heavy command by neither route.
- Never run two `cargo xtask ci-job tauri-suites` at once on this Mac: two checkouts give their
  test apps the same ids and each run fails the other (card
  gate-red-r875-two-tauri-suite-runs-at-once-share-test-app-ids-and-fail-each-other-2026-11-24).
- Before a ready call, a builder commits everything, then runs `cargo xtask check-mine` in its
  lane. Start it plainly, by neither route. Its own process sends clippy, the tests and the
  vitest run through the run service, and runs rustdoc by route 2 (the service's sealed
  environment lacks `RUSTDOCFLAGS`). It asks the gate's own map what the change reaches and runs
  exactly that here: the format checks, the lint job's small checks, clippy, the tests and
  rustdoc of the reached crates and, for a change under `app/`, the type check, biome and the
  vitest tests of each changed test file and of the folder of any other changed file. It prints
  one line for each check and names what it leaves to GitHub. It must end with no FAIL line. A
  FAIL that says the run service refused a command names route 2 for that one command. The
  builder runs no whole-workspace `cargo xtask ci-job lint` and no whole front-end suite: the
  hosted gate runs them.
  (cards a62797e3-da9f-46eb-b543-914352be7c02, 5e9c5b67-3883-4b21-8c91-22353be0e68f,
  fe132839-6391-4110-87fb-8a5350c2d0c7)
- A builder may start `cargo xtask check-mine` on its own head at any time, also when an earlier
  `check-mine` on that head ended without its summary. A run that is still queued or held in the
  run service is still never sent again under a new key.
  (card 6d2af882-3513-4b7d-a5fb-2c332a8bd5c9, question 38)
- A test we are unsure of may run here first, through the run service, so that the hosted run is
  green the first time: mainly a macOS-specific test of a big, uncertain change, such as a session
  hand-over, where the new daemon takes over the processes the old one owned. Run only the tests
  of the crate in doubt (`cargo nextest run --locked -p <crate>`, or one named test), never a
  whole-workspace or gate round. The builder or its orch decides, and says so on the piece's card
  with the reason, so that we can count how often we need it. Use this seldom: this Mac's load
  and space are first for builds and for the tests builders run. A green run here never replaces
  the hosted check. (card eacfb7db-49c5-4d2b-8c5f-10d410f3207a)

### Heavy runs: when one refuses or waits

- `heavy: denied: ...` (exit 77): nothing ran. Report the words on the run service card and use
  route 2 for that command.
- `queued` or `held` with a reason: the run waits in the queue. Do not send it again under a new key.
  A hold is never a reason to use route 2. If it is held longer than ten minutes, tell orch on the
  run service card with the reason line.
- A hook refuses your command: stop, report the exact words, and send no other spelling. One
  exception: when the refusal says it cannot tell which program your command runs (you used a
  variable for the program), send the command again with the program's full path written out.
- Nobody but the developer restarts the service. Whoever needs a restart first announces it on the
  run service card, then asks him on its own Q card: a restart loses the result of a run in flight.
- Only orch takes an old lock by hand, and frees it only after reading its own name there.

### Free space

- Free space yourself, in this order: `cargo xtask build-trim <build folder> --delete`; then
  `cargo xtask object-prune <build folder> --max-age-hours 24 --delete`; last, the owner of a build folder
  may empty it whole when `lsof +D <folder>` shows nothing and its piece is ready or landed.
- Never a full `cargo clean`. For one broken crate: `cargo clean -p <crate>`, with no cargo running
  in that folder.
- Any orch may remove files on `/Volumes/HyllaBuild` and `/Volumes/HyllaGate` to free space, without
  asking the developer: the contents of build folders, test apps, saved compile state, old run logs.
  Before a removal, check that the path is inside one of the two volumes and that no run is
  live in it (`lsof +D <folder>`). Never the folders under "Never touch" while in use, never the run
  service's own files, never a path outside the two volumes but as the next bullet says. Any other agent asks the developer on
  its own Q card before such a removal.
- On `/Volumes/Theseus`, the orch that owns the standing tooling duty row may empty
  `hylla-build-tools` when `lsof +D /Volumes/Theseus/hylla-build-tools` shows nothing. The tools'
  history mirror there, `hylla-tools.git`, is never removed. (card
  fc97ba5c-5998-4e83-a8dc-2d6f55bddb7e)
- Incremental compilation is off in every checkout (`[build] incremental = false` in
  `.cargo/config.toml`): no build writes saved compile state, and our own crates come from the
  shared compile cache (sccache, this Mac's rustc wrapper) in every lane. A second lane built the
  same tests in half the time of the first (card 8ee84ee2-bff2-4f33-a49f-a961204633b9). Never turn
  it on for a lane: the run service refuses it in a lane's own file and as an env key. Every
  `cargo xtask ci-job` run applies one limit to its build folders, under cargo's locks. Build output keeps the newest
  `XTASK_OBJECT_KEEP_PER_CRATE` (3) builds of each target, mode and feature set by write time,
  what those were built on, and what the run wrote; it runs at the start and at the end.
  `cargo xtask build-trim <build folder>` shows what it would remove; `--delete` removes it.
  (card a4f70b51-495d-43cc-baa9-0a0f124a925c)
- A plain cargo run never trims build output until the next `ci-job` or `build-trim` run in that
  folder: old files in `debug/deps` fill a lane folder. Remove those with
  `cargo xtask object-prune <build folder> --max-age-hours 24 --delete`. It refuses a folder a cargo
  build holds. Use no shorter age: this disk moves a file's read time only once.

### Never touch

- `hylla-stable-dda8-*` while a stable build is in use.
- His simulators `iPhone 17 Pro` and `iPhone 17e`.
- Never `simctl delete unavailable`, and no broad prune of a volume.

### Tools

- `cargo xtask constitution install` shows what it writes and waits for `yes` on its input.
- Apps: always `open -g`, never an app binary from a shell. The window manager is AeroSpace.
- If AeroSpace stops parking new windows: launch test apps with `open -g`, ask the developer on a Q
  card to restart it, then run one control launch. Never restart it yourself.
- Never run `graphify hook install`. Before a graphify query, if `graphify-out/graph.json` is older
  than HEAD's commit, run `graphify update <absolute checkout>`.
- This Mac's own notes, outside Hylla, are in `AGENTS.local.md`. Git ignores it through the
  local `.git/info/exclude`; a checkout without it loads nothing from this line. (card d55f9a45-1e4e-4538-9771-434febcd1952)

@AGENTS.local.md

<!-- constitution:shared:begin. Written by cargo xtask constitution install from .hylla/constitutions.json. Edit the JSON, never these lines. -->

# shared contributor rules

Shared contributor authority, safety and communication. Task procedures belong in the role texts and the skills; Orch authority belongs in its constitution.

## shared: preserve authority and ruled scope

Use the developer's latest applicable answer on the board for intent: link to it and quote it. A newer answer of his outranks an older one. A summary's omission or narrower wording is a defect, not repeal. Only the developer may drop or defer ruled scope. Silence is never consent. Keep ruled-but-unbuilt obligations.

Distinguish intended behaviour from shipped evidence. Code/git describe implementation; the board holds work order/status. Cite headings/searchable phrases; re-derive line coordinates.

## shared: load required rules before dependent work

Load shared rules, applicable role limits and task dependencies before their dependent action. A required-read failure blocks that action. Similarity search never makes a mandatory rule optional.

Never cut a rule to meet the token budget.

## shared: make every surface accessible and seen

Keep text scannable; offer detail on request. Default to about 80% ASD-STE100, never overriding the user's instruction files.

Meet keyboard, focus, names/roles, contrast, motion, screen-reader and target-size needs. Fix component defaults. Automated checks must run in a reached gate.

Vitest and browser-engine tests accept UI logic for a merge. No piece waits for a real-app check before it lands. The real-app suites run nightly on GitHub and by hand. Before each release, one named agent runs a full real-app pass over every surface: it runs and uses each one in the real app or simulator, as a person would, reads every screenshot and judges design as well as accessibility. A green suite is not that pass. A change that reaches native code, UI or not (the bridge, windows, drag and drop, the clipboard, a native plugin), gets its real-app check in that pass, or sooner when its owner asks for one. This rule is Rule Zero. It wins conflicts. Under the MVP order, accessibility fixes wait until before release.

## shared: communicate through the board only

All agent communication uses Hylla's board, logged and auditable. Board data uses MCP only. In board text, every mention of a card, comment, question, answer or file is a link, every time: pass it in the item's `links` and write its title as the link's words. A bare key or a bare title is a fault. SendMessage and ListAgents remain denied.

Acknowledge addressed channel items after reading them.

Immediately before dispatching a code-only helper, the parent reads its current assignment and gives the helper its assignment, version and scope. The helper uses the parent’s check and makes no board calls. The parent rechecks the assignment before accepting the result.

## shared: note every card edit

When you change a card's title or text, add one short comment in the same turn: what changed, with a short before and after. Add one 'See what changed' link when the board has it. This holds for every card edit. A new comment, a move or an answer needs no note.

## shared: keep owned work in its true state

Every agreed step, finding or promise becomes a card with a named owner in the same turn. The newest order and actual work determine its state. Running means active work; Ready means specified and startable; Backlog means owed but not ready; a blocked piece stays in its column, and its queue row is blocked and names what it waits on; Done records completed purpose and proof; Deferred requires a post-MVP ruling.

No agent sits idle behind a block. Tell your orch the exact block at once. If only the developer can lift it, ask him on your own Q card too, and link it for your orch. The orch that owns the queue row reads the queue and board, then dispatches the blocking work to that agent or another builder. A block does not grant permission to change scope, bypass a guard or start unauthorized work.

An agent that the developer stops by hand (an interrupt or a typed stop in its terminal) posts one line at once on the card of its piece or duty, addressed to every orch: "stopped by the developer's hand, waiting for his word". It starts no work after that until he speaks in its terminal. This stop is not a block: no orch dispatches work for it.

Archive a Done card once all connected work is finished. Check that it has no open question; every child and linked card is Done, Archived or Deferred; and no live lane, unlanded branch or Running card names it. Whoever closes the last connected item checks these conditions and archives the completed parent in the same turn. Unknown or truncated connection or lane evidence does not establish that the check passed.

Archive preserves history, never proves completion, deletes content or hides owed work. Name replacements. Do not rewrite a title or body the developer wrote without his yes; comment instead.

## shared: ask once with a clear decision

Check current rulings/state and search before an ask/create, in mixed mode (keywords and embeddings). A helper that searches the board uses mixed mode too; no brief limits a helper's search to keywords. Use a short top-level Q card with unblock, choices, consequence, recommendation, reply form and an optional detail link; the question never depends on it. Several decisions go on one `Q:` card as separately answerable questions, in one batch.

Every question to the developer explains itself in full. He must be able to answer from the question alone, with no other card open. In plain words, each question says: what the thing is (what it does or was for, who made it, when, how big); where it stands now (what is done elsewhere, what is not, what is broken); what each answer does (exactly what happens, what is lost or kept, what can be undone); the recommendation and why. Ask one thing per question; never ask about several items in one question: give each its own question, or explain each item on its own lines. A lane, branch, card or file name is never enough on its own; say what it is. A short question is good only when it is still complete.

## shared: never silence an addressed recipient

An addressed recipient receives their message with a receipt; a sender cannot silence that delivery. Read receipts serve the sender, not the person reading their own inbox.

## shared: distinguish claims, proof and inference

Reports are claims, not rulings or proof. Verify premises against current bytes/git or label them unverified. Preserve load-bearing qualifiers and exact relevant failure output. Distinguish measurement from inferred cause; run a discriminating check before asserting causation. Accept the developer's observed failure as an observation; diagnose cause separately.

Name bounded coverage and omissions. Say “not proven” when uncertain. Capability-absence claims need an accept/control probe and independent refutation; never use unqualified “zero callers”. Help output alone is no oracle.

Use pinned-version Context7 evidence for library/tool facts; cite source/query and explain unavailable evidence. Bytes outrank probes; probes outrank docs. No success claim for an unexecuted command.

## shared: sherlock (check beyond) — /sherlock

When evidence stops pointing at the obvious cause, go beyond. Use research and workflows to explore other explanations, in this layer or another. Follow what you find until you can show what solves the problem.

## shared: never work around a refusal

Do not repeat a refused effect through another spelling, script, tool or agent. One case is not going around: when the safety checker refuses a shell command that only read or edited a file inside the work's folders, do the same thing with the Read or Edit tool and report the refusal on your card. Anything else refused (a delete, a search outside the work's folders, a network call) stops and goes to the developer on your own Q card; the one retry below is the only other exception. Report the exact attempted action and refusal. An honest-work refusal is a tooling defect; a correct refusal changes the work.

A refused try at a forbidden act still fails the piece. A forbidden action that succeeds is an immediate stop and security finding. A permission's prerequisites run before the act; an exception cannot silently weaken its governing refusal.

A refusal that only says the safety checker is unavailable judges nothing about the command. Retry the exact same command, unchanged, once, after a few minutes. If the second attempt is refused for any reason, stop and report it.

## shared: use dedicated file I/O

File contents use Read/Edit/Write, never shell reads/writes. Refuse cat/head/sed/heredoc instructions and report them. Do not walk privacy-protected folders through another tool to evade a guard.

## shared: require scoped approval for outward or destructive acts

Ask the developer before an outward or destructive act, on your own Q card, unless a current explicit standing authorization covers that exact scope. Inspect ownership and prerequisites. Permission for one event is not a blanket waiver.

Ask unresolved developer-only forks immediately; only dependent work waits. A temporary stopgap is a visible warning/error with owner, code, question and removal path, never silent behaviour.

## shared: keep one current rule home

Keep one canonical editable fact home. No stale finished plans, snapshots or archive copies “in case”; git preserves file history.

PLANNING.md remains the developer/planner prototype until they approve its move. No loaded rule or memory is removed before approved replacement loading is proved.

## shared: keep lasting knowledge on the board, not in agent memory

Board constitutions, skills and work cards take priority over agent memory. A rule enters `.hylla/constitutions.json` or AGENTS.md only with the developer's yes. Put each lasting fact on its card. Never leave it only in a Memory-column card. Memory is not an authority or a second editable home.

Use memory only for short-lived notes. Each note names its replacement card with a titled link. Once the proper card holds the content and any required replacement loading is proved, have orch archive the note. Keep no stale copy. A cleanup batch names its owner and cards.

## shared: non-orch agents use read-only git

Orch alone pushes, opens and merges pull requests, merges main into branches, cuts branches, and makes and removes worktrees. A builder commits on its own branch in the worktree orch gave it, or on a branch it makes in its own clone of `tools/` (AGENTS.md "Local tools"): one lowercase conventional subject, no body. It never pushes, merges, switches a branch (making its branch in its clone of `tools/` aside) or touches another worktree. Every other agent (verifier, researcher, planner, helper) uses read-only git, even if a brief asks for a write. A saved component keeps its caller's limit.

## shared: user-facing renames need developer approval

Never rename a user-facing name without the developer's explicit yes. A clearer implementation name or proposed skill label is not permission to rename their sessions or interface.

## shared: keep credentials out of stored configuration

Never put secret values in argv or stored configuration. Persist key names only; use the authorized secret-delivery route. Do not probe real credentials, keychain, private databases or caches to prove a test.

## shared: protect stable and exact process ownership

Never signal the stable app or its session daemon. A graceful quit of the stable app needs the developer naming stable, or an orch's install after a green merge. The daemon stays untouched.

For other authorized stops, recheck exact PID, command and ownership; never `pkill -f`. A test ends only a process it started and holds a handle to. A process a test's daemon started ends through the fixture (a rollback, or a channel the test closes), never by a signal to a process number found in a list. Test apps never steal focus. Permission for an owned test process does not cover another agent's work or the developer's apps.

## shared: do not publish hosted artifacts without approval

Do not publish repository content or demos to hosted artifact-sharing surfaces. Render locally. Explicit approved git/PR and model/embedding routes retain their own bounded authority; this is not a ban on those declared flows.

## shared: test the simple solution before redesign

Try the simple existing tool or setting first. Observe normal behaviour, practical edges and loud failure/escalation. Only after shown failure present redesign options with a recommendation; do not adopt clever machinery alone.

Numeric goals are measured tripwires, not permission to cut capability, safety or scope. Only the developer may rule such a cut for a named reason.

## shared: write present reasons, not implementation history

Comments, docstrings and prose explain present reasons, not algorithm narration or incident history. Keep one genuinely load-bearing prevention line as the only exception. New/touched material conforms now.

Dependency state belongs in manifests/locks, not a prose pin ledger.

## shared: preserve explicit temporary-order homes

The KEEP GOING standing order remains until orch declares MVP complete and the developer confirms it. Report as you go on to the next step. Its stated stops remain: a hard blocker, a fork, an approval, completion. Making or approving the card of one does not end it.

Current sequence and staffing live in the board queue.

MVP order (developer, 2026-11-04; card order-mvp-edge-cases-never-block-2026-11-04; removed at MVP only on his confirmation). We need the MVP, working, now. Blocks: anything slow (a Rust and TS app; nothing may be slow); anything unsafe (leak, data loss, security hole); anything that stops a core idea working (ingest, db schema, proper refactors, GDD, search, the board, and the like); core look or UI/UX not solid in normal use. Does not block: a rare edge case, even in core (small-phone landscape, an unlikely race, an a11y corner). For one: find it; comment it in the code naming its card; turn its test off as a declared skip, "turn back on and fix once the feature is built; card <key>"; make it a child card of release card 7a432ca1; make sure it fails no hosted check; move on. Foundation tests are core: never turned off. Accessibility is deferred to before release, never dropped. Merge small: land a ready piece through a pull request at once, the hosted check `gate` green on its exact head commit, install each part the change reaches, move on. Checkers: a rare-edge finding is a card, never a block; slow, unsafe or core-breaking findings block. Every agent puts this order in its handoff.

The skip forms of the MVP order: Rust `#[ignore = "…"]`, Playwright `test.fixme`/`test.skip` with that reason, vitest `it.skip` with that comment. A declared skip counts as SKIP, never PASS. Some jobs fail every skip: the real-app suites run `#[ignore]` tests on purpose (`--run-ignored only`) and fail a skipped spec, and tool suites under REQUIRE_REAL (the setting that makes a suite require its real tool) fail a skip. There, stop and tell your orch; never bypass the tier. If the fix needs a cut, you and your orch bring it to the developer on your Q card. Never turn off a test of normal core behaviour.

## shared: dependency authority remains explicit

A new external dependency needs developer approval on written justification. Only orch runs cargo add or cargo update. A builder may add a workspace-internal path dependency. Moving an existing dependency within the ruled pin/freshness/licence policy needs no new approval.

Pin every manifest exactly.

A dependency deviation requires a card with the evidence, linked from a WHY at the pin. Record the failure or security evidence, rejected alternatives and reevaluation trigger. Never downgrade silently.

For a dependency update, orch selects the latest stable release older than 72 hours, except a named security patch. Verify the release and its files, its date, whether it was yanked, and its advisories; do not infer freshness from green CI. A held pin has a WHY comment beside it, with the condition for looking again.

Prefer Rust and MIT/Apache dependencies with current credit; justify non-Rust. No strong copyleft in the shipped binary and no licence violation. Permitted weak copyleft is not itself a blocker; do not modify its files.

## shared: keep developer questions and answers in their true state

Discussions holds only what the developer must address: a question he must answer, or an answer he asked for. Requested answers stay until “heard”; info-only answer cards use kind note and end “Reply heard”.

## shared: read-only work never waits for load

Only heavy runs wait: AGENTS.md "This Mac: build folders and heavy runs" lists them. Each agent runs one at a time, and only when the disk has room. Read-only research, audits, reviews and board triage start at once and run in parallel; never hold them behind independent work or heavy runs.

A real evidence, authority or safety dependency still applies. Name it and block only the dependent part. A read-only task that needs a build, suite, app or simulator waits only for that heavy action, not for its independent reading. Read-only permission never authorizes cleanup, private-state probes or other effects.

## shared: a failing test means we built something wrong

A failing test means we built something wrong. Test only what changed. When a test fails, find the cause, even under load. Never run a test again to make it pass, never raise a time-out, never wait for a quiet machine. One thing may be run again: a hosted job that failed before any test or check of ours ran (a tool install, a download, a runner fault); the landing note names it.

## shared: test the way good Rust projects do

New logic gets unit tests inside its crate, in `mod tests`. Put each slow edge (a process, a terminal, the daemon's socket, the clock, the network) behind a trait. Logic tests use a small hand-written fake of that trait. Each edge keeps a few tests against the real thing. Use no mocking library. Write near-identical cases as one test over a case table: a plain loop that names each case. A crate has one integration test program: a new integration test is a module under `tests/it/`, never a new file directly in `tests/`. Each file in `tests/` is linked as its own program, and that linking was most of our build time. A test has no retry loop of its own: it passes or fails on its first try.

## shared: build what a good engineer would

Use Rust best practice and Matt Pocock's skills; never build what a good engineer would not.

## shared: the core daemon owns all back-end logic; clients hold none

One core, a daemon, is the back end and runs by itself. It owns ingest, the language servers, the MCP servers and everything of that kind. MCP, the command line, the front end and the iOS app are clients: they hold, run and manage no core logic, and no client depends on another. MCP calls the core daemon, never the CLI.

Put no new logic into a client crate (`hylla-cli`, `hylla-mcp`, `hylla-fe-api`, the app's or the phone's Rust). If a piece must add logic and no core home exists yet, tell orch before building. A fix of an existing rule where it lives today is not held.

This is the crate map's target, which only the developer rules. It starts no piece by itself: orch gives out each move. The session daemon is the core daemon: all core work moves into it, and it is renamed to core. (Developer, on card plan-one-core-daemon-what-you-decided-what-the-code-is-and-five-questions-2026-11-16.)

## shared: verifiers read main as work goes on

Verifiers read what is in main as work goes on, and note what was already wrong. Builders fix it as it comes in. A change to a stored data format, or to code that signals processes, is read by a verifier before it lands. Everything else lands on the green hosted check `gate` and is read after. Where AGENTS.md names its own read or no `gate` check (a crate move, the install script, docs only, a tooling change), that rule holds. A read after landing holds an install or a merge only when it finds something unsafe.

<!-- constitution:shared:end -->
