---
name: compress-docs
description: Compress the prose of a governance/instruction/memory markdown file (CLAUDE.md, MEMORY.md, persona defs, handoff docs) into telegraphic, information-dense register — cutting its per-session token load ~30-50% while preserving EVERY rule and all technical content byte-exact. Use whenever the user asks to compress, caveman, shrink, densify, or reduce token bloat of an instruction/memory/doc file, or when a governance doc has grown prose-heavy.
---

# compress-docs

Rewrite a markdown file's PROSE into maximum-density telegraphic register. The
file's meaning budget stays 100%; its token budget shrinks. These files are
loaded into context every session (often by the orchestrator AND every spawned
agent), so savings multiply across the whole fan-out.

## Why this works
Instruction files are read by models, not humans-at-leisure. Models don't need
articles, connective filler, or restated context — they need the rules, the
exact commands, and the why. Compress the packaging, never the payload.

## Procedure
1. Read the ENTIRE target file first. No partial passes.
2. Rollback path = git, not backup copies. If the target is git-tracked, note
   its state (`git status <file>`) so the user can `git diff`/`git checkout`
   the change. If NOT git-tracked (e.g. `~/.claude` memory files), say so and
   get an explicit OK before overwriting — there is no undo.
3. Rewrite prose sentences telegraphically: drop articles/copulas/filler
   ("in order to"→"to", "make sure that you"→delete), merge redundant
   sentences, convert narrative paragraphs to compact bullets. Keep the WHY of
   each rule when it's load-bearing (a rule without its reason gets violated).
4. BYTE-PRESERVE (never rewrite, never reflow): code blocks, inline code,
   commands, file paths, URLs, wire/tool names, version pins, identifiers,
   tables' data cells, YAML frontmatter, `[[wiki-links]]`, and anything inside
   backticks. If unsure whether a token is technical — preserve it.
5. PRESERVE STRUCTURE: keep every heading (they're anchors other docs cite),
   every rule, every list item's distinct content. Compression = shorter
   sentences, NOT fewer facts. Deleting a rule, example, or edge case is a
   failure, not a win.
6. Report: old/new word counts + % saved, the git-diff (or no-undo) note, and
   any passage intentionally left verbose (with reason).

## Register examples
- Before: "The orchestrator is the only actor that is allowed to run any
  history-mutating git command, and subagents must never do so."
  After: "Git mutation = orchestrator-only. Subagents: read-only git."
- Before: "Before dispatching any wave, you should first confirm that the
  graph is fresh, because agents must ground in the current tree."
  After: "Pre-wave: confirm graph fresh — agents ground in CURRENT tree."

## Hard limits
- Never compress: README/user-facing docs, specs under active external review
  (e.g. SPEC.md unless explicitly asked), source code, licenses.
- One file per invocation unless the user lists several.
- If the target is already telegraphic (<10% estimated savings), say so and
  stop — a no-op beats churn.
