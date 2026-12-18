---
name: rules-change
description: Use when the developer says "update AGENTS.md" or "update the constitutions", or a docs or rules change has merged into main.
---

# rules-change

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How a change to AGENTS.md, the constitutions or a skill is made and spread. Orch runs it.

## rules-change: make the edit

When the developer says "update AGENTS.md" or "update the constitutions", orch does these steps without asking him again. The edit is surgical: it changes only what the order names. Follow skill `writing-for-agents`. Edit `.hylla/constitutions.json`, never a file the install writes; then run `cargo xtask constitution seal`, `cargo xtask constitution install` (it waits for `yes`) and `cargo xtask constitution check`. Before it lands, a new helper with no context of the edit reads each changed file whole and reports anything confusing, contradicting or said twice. When several files change, a Claude Code workflow with a refuter does that. Orch fixes what the read finds with the smallest change, lands it as skill `orch-landing` says, and runs the install.

## rules-change: spread it

A docs or rules change is merged into main at once. In the same turn orch merges main into every lane and runs the constitution install there.
