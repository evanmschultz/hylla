# Same-path collision findings: what actually drives the volume

Measured 2026-09-06 against `check_nodes.py` at HEAD. Every figure is a hint to RE-DERIVE, not a
fact to copy.

## Method, and TWO scoping rules that dominate the answer

A node counts as LIVE when its `status` is `pending`, `in_progress` or `blocked`. Terminal nodes
(`complete`, `failed`) cannot dispatch again and so cannot collide. QA twins (`qa_phase` set) and
cascade roots are excluded from the collision population.

**1. THE COLLISION UNIVERSE IS ONE CASCADE DIRECTORY, NOT THE CORPUS.** `check_nodes.py` takes
exactly one directory — the argv guard exits 2 on any other count — and globs `*.json` inside it
non-recursively. Two nodes in DIFFERENT cascades that name the same path are never compared and can
never produce a finding. Pooling `docs/cascades/*/*.json` into one namespace invents cross-cascade
pairs the tool cannot report, and it inflates the answer by roughly SEVENFOLD. The clearest case:
`crates/hylla-ingest/src/pipeline.rs` has 27 live owners corpus-wide, which looks like the worst
path in the tree — but they are spread across six cascades, and the real tool returns **zero**
collision lines for that file anywhere.

**2. ORDERING IS TRANSITIVE.** A pair is excluded when either node is reachable from the other
through `blocked_by`, not merely when one names the other directly. Blocker edges may cross cascade
boundaries even though collisions may not, so the closure is built over the whole corpus while the
comparison stays inside one directory.

## Result

| measure | value |
| --- | --- |
| (cascade, path) groups with an unordered live pair | 125 |
| pairwise findings those groups emit | 396 |
| mean pairs per group | 3.2 |

## What this means for the three droplets aimed at the noise

**The grouping amplifier is REAL but SMALL, and it is not a co-equal cause.** Reporting per pair
rather than per group turns 125 situations into 396 lines. That is a 3.2x multiplier, not the order
of magnitude a corpus-wide measurement suggests, because a single cascade rarely holds more than a
handful of live owners of one file. `CW-N50` is therefore a genuine but MARGINAL improvement — it
saves roughly 271 lines — and it must not be described as what makes the checker readable.

**The volume lives somewhere else entirely.** Against the real tool across all 32 directories the
`both build` family is on the order of 1,500 lines, while the total collision output is roughly
10,900 — meaning the large majority is the TWIN-PAIR family, which `CW-N46` deletes outright on the
ground that its warrant was never ratified. Any plan to make this checker readable is mostly a
`CW-N46` plan, secondarily a `CW-N45` plan, and only marginally a `CW-N50` plan.

## The largest groups the tool can actually see

| live | pairs | cascade | path |
| ---: | ---: | --- | --- |
| 11 | 22 | `14-temporal-proof` | `crates/hylla-storage/src/traits.rs` |
| 7 | 15 | `23-cascade-writes` | `.claude/hooks/subagent_gate_test.py` |
| 7 | 15 | `23-cascade-writes` | `.claude/hooks/subagent_gate.py` |
| 13 | 12 | `09-toolgate` | `.claude/hooks/subagent_gate_test.py` |
| 12 | 11 | `09-toolgate` | `.claude/hooks/subagent_gate.py` |
| 13 | 10 | `19-embed-split` | `crates/hylla-ingest/src/builder/chunk.rs` |
| 11 | 10 | `28-prompt-templates` | `crates/hylla-settings/src/profile_name.rs` |
| 7 | 10 | `20-temporal-range` | `crates/hylla-test-support/src/contract.rs` |

Note rows four and five: THIRTEEN live owners producing only twelve pairs, because most of that
group is already internally ordered. Group size alone is not the signal — the unordered pair count
is, and the two diverge sharply.

## Real ordering defects this surfaced

- `.claude/skills/cascade/check_nodes.py` — RESOLVED. Eleven live nodes now form one order:
  `CW-N14 -> CW-N17 -> CW-N27 -> CW-N30 -> CW-N45 -> CW-N46 -> CW-N47 -> CW-N49 -> CW-N50`, with
  `CW-N8` upstream of `CW-N27` and the head sealed behind `CW-SEAL`. Two chains existed, each
  internally ordered, with NO edge between them — the shape this check exists to catch and the shape
  a pairwise report buries.
- `.claude/hooks/subagent_gate.py` and its test file — the largest remaining live groups, and they
  appear in TWO cascades independently (`09-toolgate` and `23-cascade-writes`). The hook lane already
  has to run alone; the records do not say so, so the checker cannot know it.
- `app/src/settings/sections/AlgoModelsPanel.tsx` — the `EB-B1c12`..`EB-B1c16` chain plus `ES-FE` and
  `ES-FE-C`, which carry no edge to it. STILL OPEN.

## Reproduction

`python3 -B` the script kept with this session's scratchpad. It reads only `docs/cascades/*/*.json`,
writes nothing, groups per (cascade, path), and walks the blocker closure. **A reproduction that
pools cascades, or that checks only direct edges, will disagree — in that order of magnitude.**
