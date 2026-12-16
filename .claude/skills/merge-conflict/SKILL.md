---
name: merge-conflict
description: Use when merging main into a lane stops on a conflict.
---

# merge-conflict

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How a merge conflict is resolved.

## merge-conflict: resolve by hand

The limits (by hand only, the second read, a big conflict stops): AGENTS.md "Git and worktrees".

1. Orch runs `lane sync --keep-conflict <lane>`: the merge stays open and the tool names the conflicting files.
2. The builder, or an Opus helper it briefs, resolves them by hand.
3. The tests of the touched crates pass.
4. A second helper reads the hand-made lines.
5. Orch stages each resolved file with `git add` and closes the merge with `lane commit --conclude-merge`. (card 98e40122-9318-4f15-a063-87ea69b6c85b)
