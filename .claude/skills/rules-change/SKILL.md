---
name: rules-change
description: Use when the developer says "update AGENTS.md" or "update the constitutions", or a docs or rules change has merged into main.
---

# rules-change

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How a change to AGENTS.md, the constitutions or a skill is made and spread. Orch runs it.

## rules-change: make the edit

When the developer says "update AGENTS.md" or "update the constitutions", orch does these steps without asking him again. The edit is surgical: it changes only what the order names. Follow skill `writing-for-agents`. Before it lands, a new helper with no context of the edit reads each changed file whole and reports anything confusing, contradicting or said twice. When several files change, a Claude Code workflow with a refuter does that. Orch fixes what the read finds with the smallest change, lands it as skill `orch-landing` says, and runs the install.

## rules-change: spread it

A docs or rules change is merged into main at once. In the same turn orch merges main into every worktree and tells every session the new words. After the merge into each lane, orch runs the constitution install there, runs that lane's session start hook, and writes on the rules change's card the list of checkouts whose start hook loads the new rules. (cards order-find-why-the-gate-disk-is-too-tight-and-get-the-agreed-gate-and-cargo-fixes-done-2026-11-24, rules-owed-the-rule-texts-he-said-yes-to-that-are-in-no-rules-file-2026-11-24) Each session then confirms as AGENTS.md "Where things live" says, on the card you name.
