# Same-path collision findings: groups vs pairs

Measured 2026-09-06 over `docs/cascades/*/*.json`. Reproduce with the script recorded at the bottom.
Every number here is a hint to RE-DERIVE, not a fact to copy.

## Method

A node counts as LIVE when its `status` is `pending`, `in_progress` or `blocked` — terminal nodes
(`complete`, `failed`) are EXCLUDED, because a node that will never dispatch again cannot collide
with anything. QA twins (`qa_phase` set) and cascade roots are excluded. Two live nodes sharing an
entry in `paths` are an UNORDERED PAIR when NEITHER is reachable from the other through
`blocked_by`.

**ORDERING IS TRANSITIVE AND THE MEASUREMENT MUST WALK THE CLOSURE.** `check_nodes.py` excludes a
pair when either node is reachable from the other, not merely when one names the other directly. A
first pass here used direct edges only and OVER-REPORTED by roughly a quarter — 176 groups / 3,434
pairs against the correct 145 / 2,686. Every edge in the corpus feeds the closure, including edges
through terminal nodes, since a chain routed through a completed node still orders its endpoints.

## Result

| measure | value |
| --- | --- |
| paths with at least one unordered live pair | 145 |
| pairwise findings those paths emit | 2,686 |
| mean pairs per path | 18.5 |

## What this changes

`CW-N45`'s objective attributes the checker's unreadability to one cause: the collision check
ignores `status`, so terminal pairs are still reported. That cause is real and independently
confirmed. **It is not the whole cause, and the record currently implies it is.**

The table above is measured with the status filter ALREADY APPLIED — terminal nodes are excluded by
construction. A perfect implementation of `CW-N45` therefore still emits **2,686 lines** describing
**145 situations**. The second amplifier is that the finding is reported PAIRWISE over a set: a path
held by *n* live nodes yields up to *n(n-1)/2* lines, so the report grows QUADRATICALLY in the size
of a group while the thing a reader must act on grows LINEARLY. The worst single path,
`crates/hylla-ingest/src/pipeline.rs`, holds 27 live nodes and alone accounts for 287 lines.

**The actionable unit is the GROUP, not the pair.** "These 27 live nodes write `pipeline.rs` and are
not ordered" is one decision for a human. Its 322 pairwise restatements are the same decision
repeated, and they are what buries the 176 real groups.

The two causes are independent and multiply: status noise was measured separately at roughly 89% of
pairwise findings naming a pair that cannot dispatch, and this grouping amplifier is ~19.5x on what
survives that filter. Fixing either alone leaves the tool unreadable.

## The ten largest groups

| live | pairs | path |
| ---: | ---: | --- |
| 27 | 287 | `crates/hylla-ingest/src/pipeline.rs` |
| 20 | 179 | `crates/hylla-mcp/src/tools/ingest.rs` |
| 20 | 163 | `crates/hylla-fe-api/src/bin/devserver.rs` |
| 20 | 118 | `.claude/hooks/subagent_gate_test.py` |
| 16 | 111 | `crates/hylla-cli/src/cmd/ingest.rs` |
| 19 | 110 | `.claude/hooks/subagent_gate.py` |
| 18 | 105 | `crates/hylla-storage-libsql/src/reads.rs` |
| 15 | 98 | `app/src-tauri/src/hylla.rs` |
| 15 | 94 | `crates/hylla-mcp/src/lib.rs` |
| 14 | 82 | `crates/hylla-config/src/lib.rs` |

## Real ordering defects this surfaced, distinct from the reporting question

These are genuine unordered live groups on files under active work, not reporting noise:

- `.claude/skills/cascade/check_nodes.py` — RESOLVED. Eleven live nodes now form ONE order:
  `CW-N14 -> CW-N17 -> CW-N27 -> CW-N30 -> CW-N45 -> CW-N46 -> CW-N47 -> CW-N49 -> CW-N50 ->
  CW-N48`, with `CW-N8` upstream of `CW-N27`. The file has left the top twelve. Two existing
  chains were each internally ordered and carried NO edge between them, which is the shape this
  check exists to catch and the shape a pairwise report buries.
- `app/src/settings/sections/AlgoModelsPanel.tsx` — 7 live: the `EB-B1c12`..`EB-B1c16` chain plus
  `ES-FE` and `ES-FE-C`, which sit OUTSIDE that chain with no edge to it. STILL OPEN.
- `.claude/hooks/subagent_gate.py` and its test file — 19 and 20 live nodes with essentially no
  ordering, spanning the `TG-F*`, `CW-GATE-*` and `CW-N29*` families. This is the hook lane, which
  is already required to run alone; the records do not say so.

## Reproduction

`python3 -B` the script kept with this session's scratchpad. It reads only `docs/cascades/*/*.json`,
writes nothing, and prints group counts rather than the pairwise expansion — printing the pairs
produced 154 KB of output, which is the finding demonstrating itself.
