# Same-path collision findings: groups vs pairs

Measured 2026-09-06 over `docs/cascades/*/*.json`. Reproduce with the script recorded at the bottom.
Every number here is a hint to RE-DERIVE, not a fact to copy.

## Method

A node counts as LIVE when its `status` is `pending`, `in_progress` or `blocked` — terminal nodes
(`complete`, `failed`) are EXCLUDED, because a node that will never dispatch again cannot collide
with anything. QA twins (`qa_phase` set) and cascade roots are excluded. Two live nodes sharing an
entry in `paths` with no `blocked_by` edge in either direction are an UNORDERED PAIR.

## Result

| measure | value |
| --- | --- |
| paths with at least one unordered live pair | 176 |
| pairwise findings those paths emit | 3,434 |
| mean pairs per path | 19.5 |

## What this changes

`CW-N45`'s objective attributes the checker's unreadability to one cause: the collision check
ignores `status`, so terminal pairs are still reported. That cause is real and independently
confirmed. **It is not the whole cause, and the record currently implies it is.**

The table above is measured with the status filter ALREADY APPLIED — terminal nodes are excluded by
construction. A perfect implementation of `CW-N45` therefore still emits **3,434 lines** describing
**176 situations**. The second amplifier is that the finding is reported PAIRWISE over a set: a path
held by *n* live nodes yields up to *n(n-1)/2* lines, so the report grows QUADRATICALLY in the size
of a group while the thing a reader must act on grows LINEARLY. The worst single path,
`crates/hylla-ingest/src/pipeline.rs`, holds 27 live nodes and alone accounts for 322 lines.

**The actionable unit is the GROUP, not the pair.** "These 27 live nodes write `pipeline.rs` and are
not ordered" is one decision for a human. Its 322 pairwise restatements are the same decision
repeated, and they are what buries the 176 real groups.

The two causes are independent and multiply: status noise was measured separately at roughly 89% of
pairwise findings naming a pair that cannot dispatch, and this grouping amplifier is ~19.5x on what
survives that filter. Fixing either alone leaves the tool unreadable.

## The ten largest groups

| live | pairs | path |
| ---: | ---: | --- |
| 27 | 322 | `crates/hylla-ingest/src/pipeline.rs` |
| 20 | 185 | `crates/hylla-mcp/src/tools/ingest.rs` |
| 20 | 176 | `crates/hylla-fe-api/src/bin/devserver.rs` |
| 20 | 174 | `.claude/hooks/subagent_gate_test.py` |
| 19 | 157 | `.claude/hooks/subagent_gate.py` |
| 18 | 138 | `crates/hylla-storage-libsql/src/reads.rs` |
| 16 | 115 | `crates/hylla-cli/src/cmd/ingest.rs` |
| 15 | 101 | `app/src-tauri/src/hylla.rs` |
| 15 | 96 | `crates/hylla-mcp/src/lib.rs` |
| 15 | 92 | `crates/hylla-storage-libsql/src/schema.rs` |

## Real ordering defects this surfaced, distinct from the reporting question

These are genuine unordered live groups on files under active work, not reporting noise:

- `.claude/skills/cascade/check_nodes.py` — 8 live: `CW-N14`, `CW-N17`, `CW-N27`, `CW-N30`,
  `CW-N45`, `CW-N46`, `CW-N47`, `CW-N8`. `CW-N45 -> CW-N46 -> CW-N47` is now chained; the other
  five carry no edge to that chain or to each other.
- `app/src/settings/sections/AlgoModelsPanel.tsx` — 7 live: the `EB-B1c12`..`EB-B1c16` chain plus
  `ES-FE` and `ES-FE-C`, which sit OUTSIDE that chain with no edge to it.
- `.claude/hooks/subagent_gate.py` and its test file — 19 and 20 live nodes with essentially no
  ordering, spanning the `TG-F*`, `CW-GATE-*` and `CW-N29*` families. This is the hook lane, which
  is already required to run alone; the records do not say so.

## Reproduction

`python3 -B` the script kept with this session's scratchpad. It reads only `docs/cascades/*/*.json`,
writes nothing, and prints group counts rather than the pairwise expansion — printing the pairs
produced 154 KB of output, which is the finding demonstrating itself.
