---
name: retro
description: Use before every hand-off card (bounded mode), or when the developer asks for a retrospective of a session or of all sessions (full mode).
---

# retro

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**retro: what it is for.** A retro proposes changes to the agent's environment so future sessions run better: steering files, verifier rules, checks, tools, access. It never changes the code under work. It changes nothing at all without the developer's yes. Write proposals with the writing-for-agents skill.

**retro: two modes.** Bounded mode runs before every hand-off card. Full mode runs when the developer asks for a retro of a session, or of all sessions. A retro of all sessions runs in a helper the asking session starts, with a brief that allows its board writes, so running work never slows.

**retro: bounded mode budget.** At most 5 tool calls and about 6,000 tokens. Read no logs and no files: the evidence is what this session already holds. If the budget runs out, write the card with what you have and say what you skipped.

**retro: bounded mode steps.**
1. From this session's own context, note at most three findings, one line each: category, what happened, what it cost. One of them is always tool economy (a tool call that was slow, costly in tokens or awkward), or "tool economy: none".
2. Read the tokeneconomizer status: what it learned, which tools it leaves out. Run its program with the full path written out, never through a variable, then `--cwd <checkout> status`; `.hylla/MACHINE.md` holds this Mac's path. Read any waiting tool-prune proposal. Apply nothing.
3. Search the board once for an open retro `Q:` card with the same proposal. If one exists, do not ask again: link it and say "seen again".
4. Write one card:
   - With any proposal, or a waiting tokeneconomizer proposal: a `Q:` card in Discussions titled `Q: retro <session>: <n> proposals`. One question per proposal, worst first. Each says what the change is, the evidence, what a yes changes, what a no keeps, and your recommendation. Then the tokeneconomizer status in three lines at most.
   - With none: a card in Done titled `RETRO: <session>: nothing to propose`, holding the tokeneconomizer status, sent to nobody.
5. Link the card from the hand-off card. A session whose board tools cannot create or search cards puts the same text on its hand-off card, addressed to orch2, who files it.

**retro: full mode steps.**
1. Read the sources for the session named, or this one: its context, its cards and hand-off cards, and its transcript if needed. For all sessions: first make the retro's own card, titled `RETRO: all sessions`. Then read each session's cards and hand-off cards, and ask each live session, in one short line addressed to it on the retro's card, what failed, what wasted tokens and which tool was awkward. A session answers in a comment on that card; the retro never waits for an answer. This is an exception to the notify rule in AGENTS.md: a full retro, which only the developer starts, may address each live session once on the retro's own card.
2. Look for findings in each category below.
3. Read the tokeneconomizer status and any waiting proposal.
4. Write one `Q:` card as in bounded mode, worst first, one question per proposal. If there is nothing to propose, say so on a Done card. For all sessions, the helper gives the `Q:` card's text to the session that started it, and that session posts the `Q:` card. That session also reads the sessions' replies that come later, as comments on the retro's card, and gives each defect they name its own card as in step 5.
5. Give each defect that is not already a proposal on the `Q:` card its own card, routed as AGENTS.md "Bad code found on the way" says, and ask orch2 for its queue row.

**retro: memories, in both modes.** Read every built-in memory note of this session and every card in the Memory column that carries this session's type. For each, propose one of: delete, its card holds it; move to AGENTS.md or a constitution, which needs the developer's yes; keep, still short-term, naming the card that will replace it. Memory holds short-term notes only. In bounded mode this is one of the three findings at most, and it costs no extra tool call beyond one listing.

**retro: categories.**
- Navigation: was the right file or card slow to find? Is there a hidden link between files? Would a navigation pointer help? Use when finding something took long.
- Automated checks: could a check have caught the agent's mistake: lint, types, tests, a file-layout check? Read our own checks first: the gate (`cargo xtask ci-job changed`), the xtask jobs, lint configs, hooks. A check that exists but is unwired or silently broken is the finding. A repo path no check reaches is itself a finding. Use when a check could have caught a mistake, or nothing guards the path.
- Coding standards: should the verifier get a new rule, or lose or clarify one? Classify first. A mechanical violation (a fixed pattern, a banned API, an import shape, a file-location rule) gets a deterministic check: a lint rule, an xtask job, or a hook, whichever is cheapest. Default to the check. Keep verifier rules in the verifier constitution or the `review` skill for judgement calls only. Use when the verifier missed a mistake.
- Global steering files: should anything in AGENTS.md (or the shared constitution every session loads) move to verifier rules or a check? Use when AGENTS.md is large.
- Tool economy: was a tool call expensive? Is a tool or MCP server wasteful with tokens? Does the tokeneconomizer status show tools never used? Use when the agent made an expensive call.
- No-ops: is there an instruction in a steering file that changes no behaviour? Use when the steering files are large.
- Information access: was a key fact out of reach? Could the agent get it: a dev-server log, read-only access to a service? Never propose access to real credentials or the developer's private data. Use when a crucial fact was missing.

**retro: where things belong.** Implementation carries the most context pressure: it explores, writes and debugs. The verifier carries the least: it reads a diff. So the verifier enforces standards, not the builder.
- AGENTS.md and the shared constitution load into every session. Use them very sparingly, mostly for navigation pointers.
- Verifier rules in the `review` skill are read during review, not implementation. Past about 1,000 lines, point to cards instead.
- Reference knowledge lives on cards that rules point to. Look for an existing card before proposing a new one.
- Skills hold procedures; only the skill's description is always in context.
- Every change runs through orch after the developer's yes: a rule in `constitutions/hylla.json`, then the install; a skill in its own file under `.claude/skills`. Never edit a file the install writes.

Source for the tool-economy finding and the all-sessions retro: developer, on card progress-where-we-are-and-how-we-move-again-2026-11-19, comment a7375a4c: "We need our minor /retro to include reports on those. And we likely need a full /retro with a separate agent that goes through all sessions and briefly polls all existing agents"; "We just can’t slow current running work."

Adapted from "retro" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
