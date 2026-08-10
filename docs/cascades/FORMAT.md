# Cascade node records — the format

> Authority: `docs/CASCADE_METHODOLOGY.md` §4.5 (fields), §4.6 (QA authoring), §12 (state).
> This file says only HOW the records are stored. It adds no rules.

## Layout

```
docs/cascades/<cascade-id>/
  cascade.json          the root node
  <node-id>.json        one file per node — planners, droplets, QA, probes, confluences
```

**ONE FILE PER NODE. There is NO shared index file.** Two reasons, both measured:
a single global index is merge-hostile under §2.1 worktree lanes (every node touch conflicts), and
in the prior-art system we surveyed the global index was the fatal defect — its only rebuild path
was lossy and its most recent commit is a hand-restore of records that rebuild destroyed.
**The directory listing IS the index.** `ls` enumerates; `jq` reads; nothing to corrupt.

## Node record

One JSON object per file. Unknown keys are a validation error, not a warning — fail loud.

```json
{
  "id": "T0-D1",
  "cascade": "t0-eviction",
  "parent": "T0",
  "structural_type": "drop",
  "kind": "plan",
  "lens": null,
  "title": "Eviction reaches locator-less rows",
  "objective": "One line: what changes and why.",
  "status": "pending",
  "risky": true,
  "blocked_by": ["T0-FORK", "T0-B0"],
  "paths": ["crates/hylla-storage-libsql/src/apply.rs"],
  "crates": ["hylla-storage-libsql"],
  "acceptance": [
    "Falsifiable clause. A clause with no failing case is not acceptance."
  ],
  "context_blocks": [
    { "kind": "code", "ref": "crates/hylla-storage-libsql/src/apply.rs:1613-1616",
      "importance": "primary", "label": "the eviction predicate" }
  ],
  "sizing": { "prod_symbols": 1, "prod_loc": 40, "test_loc": 55, "prod_files": 1 },
  "validation_plan": ["CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-storage-libsql -E 'test(evict)'"],
  "unknowns": [],
  "require_children_complete": true,
  "target_id": null,
  "comments": [],
  "outcome": null
}
```

### Field notes

- **`id`** — prefixed per cascade, unique across the WHOLE `docs/cascades/` tree. Filename is
  `<id>.json`, so the filesystem enforces uniqueness within a cascade and the prefix enforces it
  across cascades.
- **`status`** — `pending | in_progress | complete | failed | blocked`. `failed` is first-class and
  stays visible in position (§8).
- **`blocked_by`** — the ONLY ordering primitive (§7). Every id must resolve to a node file in this
  cascade. Nesting expresses containment, NEVER order.
- **`context_blocks[].ref`** — `path:line` or `path:line-line`. Symbols the node will CREATE are
  marked `new — not in tree` in the label (§11.1b).
- **`sizing`** — planner-authored, plan-QA and build-QA re-derive. The builder never writes it
  (DL-152).
- **`unknowns`** — empty array legal; **key absent is a validation error** (§12).
- **`target_id`** — QA and probe nodes only: the id of the node they verify. Null elsewhere.
- **`comments[]`** — append-only `{ts, author, body}`. Where failure reasons, blocked reports and
  `BLOCKED-by-sibling-WIP` land. **Append; never rewrite a prior entry.**
- **`outcome`** — set at close: `{verdict, evidence[], ts}`. Null while open.

## Who writes what

| actor | may write |
|---|---|
| planner | its CHILDREN's records (§4.5 fields). **Never its own QA nodes** (§4.6) |
| orchestrator / QA-authoring pass | QA node records, independently, from the target's own record |
| builder | `comments[]` and `outcome` on ITS OWN node. Never `sizing`, never another node |
| QA lanes | `comments[]` and `outcome` on the node they verify |
| orchestrator | anything; owns the tree |

**⚠ "Nobody writes outside `docs/cascades/`" IS A RULE, NOT A BOUNDARY — measured 2026-08-09.**
Planner and QA personas hold **no `Write`/`Edit` tool, but they DO hold `Bash`**, and
`.claude/hooks/subagent_gate.py` inspects Bash for **git operations only** — every non-git command
returns allow. The `pdfcaps` planner wrote all 11 node records through the shell. **So the absent
`Write` tool is not a write boundary; a planner or QA lane can write anywhere in the tree, including
production code.**
Do not restate this as enforced. It is prompt-only today, and prompt-only restrictions are exactly
what HYLLA.md §1 refuses to call a boundary (the same measured lesson as deny-by-name tool lists).
**OWED:** extend `subagent_gate.py` to deny shell writes outside `docs/cascades/` for planner and QA
personas — that is the tool-layer enforcement this paragraph currently only claims.

## Checking

```
python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/<cascade-id>
```

Checks: valid JSON · filename matches `id` · no duplicate id · required keys present (including
`unknowns` — empty array legal, key absent is a FAIL) · droplets carry the planner field set ·
QA nodes carry `target_id` · every `blocked_by` resolves · **acyclic**, by Kahn.

**Not a CI gate, deliberately.** Coupling the product merge gate to dev-tooling format is a
dependency we do not want. The orchestrator runs it at plan-close; plan-QA-falsification re-runs it.

First run: `docs/cascades/pdfcaps`, 11 nodes, **GREEN** — and it caught nothing, which is the point.
The shape survived a real planner writing to it cold. Broaden the checker only when a real defect
gets past it.
