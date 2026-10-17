---
name: compress-docs
description: Shorten the prose of a governance, instruction or memory markdown file (CLAUDE.md, HYLLA.md, docs/constitution/*.md, MEMORY.md) into our writing style — about 80% ASD-STE100 (DL-623 item 3, DL-672) — without losing any rule or technical content. Use when the user asks to shorten, tighten or reduce the token load of an instruction or doc file, or when a governance doc has grown long.
---

# compress-docs

Rewrite a markdown file's prose in our style: about 80% ASD-STE100 (DL-623 item 3, DL-672). The
file keeps all of its meaning. It gets shorter and easier to act on.

## Why

These files load into every session, often for the orchestrator and every spawned agent. Shorter
text saves tokens across the whole fan-out. Plain text is also what Rule Zero asks for: a dyslexic
reader must be able to act on it (HYLLA.md Rule Zero item 1).

## Style

- Short sentences. One idea in each sentence.
- Common words. Use the same word for the same thing every time.
- Active voice. Say who does the action.
- Plain verbs: "check", not "perform a check of".
- Keep articles and verbs. Telegraphic shorthand is NOT our style: it is harder to read.
- Keep the WHY of each rule when it is load-bearing. A rule without its reason gets broken.
- Say WHY, never history: no dates, rounds or "previously" narrative (HYLLA.md §8).

## Procedure

1. Read the WHOLE target file first.
2. Rollback is git, not a backup copy. If the file is tracked, note `git status <file>` so the user
   can diff or restore it. If it is not tracked (for example a `~/.claude` memory file), say so and
   get an explicit OK first: there is no undo.
3. Rewrite the prose in the style above. Merge sentences that repeat. Turn long paragraphs into
   short bullets.
4. Never change these bytes: code blocks, inline code, commands, file paths, URLs, tool and wire
   names, version pins, identifiers, table data cells, YAML frontmatter, DL numbers and anything in
   backticks. If you are not sure a token is technical, keep it.
5. Keep the structure: every heading (other docs cite headings), every rule, every distinct list
   item. Shorter sentences, never fewer facts. A dropped rule, example or edge case is a failure.
6. Report: old and new word counts, the git-diff (or no-undo) note, and any passage you left long,
   with the reason.

## Examples

- Before: "The orchestrator is the only actor that is allowed to run any history-mutating git
  command, and subagents must never do so."
  After: "Only the orchestrator changes git history. Subagents run read-only git."
- Before: "Before dispatching any wave, you should first confirm that the graph is fresh, because
  agents must ground in the current tree."
  After: "Before a dispatch, check that the graph is fresh. Agents must read the current tree."

## Limits

- Do not use this skill on source code, licences, or the decisions log (it is append-only).
- One file per use, unless the user lists several.
- If the file is already short and plain, say so and stop. No change is better than churn.
