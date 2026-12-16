---
name: writing-for-agents
description: Use when writing or editing text an agent loads: a rule in `.hylla/constitutions.json`, a skill file, `AGENTS.md` or `CLAUDE.md`.
---

# writing-for-agents

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

**writing-for-agents: one way of writing.**
This applies to any text an agent loads: a rule or skill, `AGENTS.md`, `CLAUDE.md`,
or a card a rule points to. Each one should make the agent take the same
process every run. Edit a rule in `.hylla/constitutions.json`, then run
`cargo xtask constitution install`, which writes the shared rules and the role files from it;
never edit a file the install writes. A skill is edited in its own SKILL.md.

**writing-for-agents: follow our prose rules.**
Short sentences, one idea each, common words, active voice. Write present reasons, not history.
Keep each rule's `source` field; write no `Source:` line in its body. On the board, every card or file named is a titled link.

**writing-for-agents: word each pointer to fire.**
A pointer names material outside the agent's context and the case that should reach it: a skill's
description, an `AGENTS.md` line naming a card. Its wording, not its target, decides when the
agent reaches it. Put the trigger word first. Give one trigger per branch; synonyms of one branch
are one trigger. Cut what the body already says. If a must-have target is missed, sharpen the
pointer first; inline the material only if that fails.

**writing-for-agents: spend both loads with care.**
Always-loaded text costs tokens and attention every turn; prune it hardest. Cold start stays
within the shared budget, never by dropping a rule. Material with no pointer costs the developer
memory instead. Spend his memory only where his judgement matters.

**writing-for-agents: place each piece on the ladder.**
Text is steps (what the agent does, in order) or reference (rules and facts used on demand). Rank
each piece: a step in the file; reference in the file; reference in another rule or card behind a
pointer. Inline what every branch needs. Put behind a pointer what only some branches reach. Keep
a concept's definition, rules and limits together under one title. Too long, even when every line
is live, thins attention: disclose, or split by branch.

**writing-for-agents: end each step on a clear, demanding test.**
Each step ends on a test that tells done from not done. A vague end ("understanding reached")
invites stopping early. Sharpen the test first. Split later steps out only if the end stays vague
and you see the rush, and only across a real context boundary (a hand-off or a subagent). Make
the test demand the full job: "every changed model accounted for", not "a change list".

**writing-for-agents: split only when it earns it.**
Split a run of steps when the later steps tempt the agent to rush the current one. Merging steps
shows later steps early and invites the rush.

**writing-for-agents: use leading words.**
A leading word is one compact, known word that carries a whole behaviour ("tight loop", "red").
Repeat the word, never the sentence. Prefer a common word; define a rarer one where it first
appears. Hunt restatements a single word can replace.

**writing-for-agents: state the positive.**
A ban brings the banned act to mind. Say the behaviour you want. Keep a "never" only as a hard
guardrail, and pair it with what to do.

**writing-for-agents: prune.**
Each meaning has one home; a second copy is a defect. The environment is a home too: do not
restate a config, script or help text the agent can read in one step. Write what it cannot find:
an unwritten convention, a reason, a trap. Delete a line that no longer bears on the job. Delete a
whole sentence that does not change the agent's behaviour from its default; test that by running
the text, not by debate. If a word is too weak to change behaviour, use a stronger one.

Adapted from "writing-for-agents" in github.com/mattpocock/skills, MIT licence, copyright 2026 Matt Pocock.
