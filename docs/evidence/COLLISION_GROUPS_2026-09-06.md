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

**3. TWO FURTHER EXCLUSIONS THE RULE APPLIES AND A NAIVE SCRIPT WILL NOT.** The collision rule admits
a node to the ownership map only when its `kind` is in the writer set, and it skips a pair that its
kinship test relates. A script that models scope and transitivity but omits these two still
over-reports by roughly 5x.

## Result — MEASURED BY RUNNING THE TOOL, not by reconstructing it

| measure | value |
| --- | --- |
| `both write` — the TWIN-PAIR family | **9,373** (85.9%) |
| `both build` — the file-owner family | **1,543** (14.1%) |
| total collision lines, all 32 cascade dirs | **10,916** |
| of which the LIVE unordered population | ~79 lines over ~12 situations |

The three totals are the orchestrator's own execution of `check_nodes.py` over every cascade
directory, one invocation per directory. The live figure is a lens's, cross-checked against a second
lens's independent run.

**THE SPLIT IS THE WHOLE FINDING.** Nearly six in seven collision lines belong to the twin-pair
family, which exists only because of a rule holding that a build-QA twin inherits its target's file
scope and is therefore a writer — a doctrine the developer has confirmed never designing, and which
`CW-N46` deletes. Everything else in this document is a rounding error beside that one number.

**A RECONSTRUCTION OF THIS NUMBER WENT WRONG FOUR TIMES IN ONE SESSION** — 3,477 then 1,220 then 396
then 144 before reaching 79, each rung one of the modelling errors above, and every error in the
direction of making the problem look larger. **Run the tool. Do not reconstruct it.**

## What this means for the three droplets aimed at the noise

**The grouping amplifier does not justify a droplet, and the droplet aimed at it is FAILED.** Against
the live population the per-pair-versus-per-group difference is 79 lines becoming roughly 12. A
change worth ~67 lines does not earn a place in a queue of droplets already serialized on this file,
none of which may be co-scheduled with an agent mid-run against it. `CW-N50` was minted on the
inflated reconstruction and is `failed` with that reasoning recorded.

**It was also wrong independently of scale, which a re-scoping alone would not have caught.** The
clause assumed a collision group is a CLIQUE — every member unordered against every other — so that
one line naming the group is a true statement about it. Measured, 19 of 29 live situations are NOT
cliques: the members are PARTLY ordered. A single line asserting the group is unordered would state a
falsehood in the majority case, and a correct version would have to report the unordered SUBGRAPH,
which is different and larger work than the record described.

**The volume lives somewhere else entirely, and that is the actionable finding.** The large majority
of the 10,916 lines is the TWIN-PAIR family, which `CW-N46` deletes outright on the ground that its
warrant was never ratified — a developer has confirmed never designing it. `CW-N45` then removes
about 95% of what remains live. **Any plan to make this checker readable is mostly a `CW-N46` plan
and secondarily a `CW-N45` plan.**

## Group size is not the signal

Across live situations, THIRTEEN owners of one file can produce as few as twelve unordered pairs
while ELEVEN owners of another produce twenty-two, because most of the first group is already
internally ordered. **The count that matters is unordered PAIRS, not group MEMBERSHIP, and the two
diverge sharply.** Any ranking built on how many nodes name a file will mis-order the real work.

For a current per-cascade ranking, run the tool on the directory in question and read its own
output; a reconstruction is what this document exists to warn against.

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

**Run `check_nodes.py` once per cascade directory and count its own output lines.** That is the whole
method, and it is the only one that cannot drift from the tool: one directory per invocation, because
the argument guard accepts exactly one, summing across `docs/cascades/*/`.

Do NOT reconstruct the rule in a script. Reproducing it faithfully requires modelling the
single-directory scope, transitive reachability through `blocked_by`, the kinship exclusion and the
writer-kind filter — and omitting any one of the four inflates the answer, silently, by between 5x
and an order of magnitude. Every figure in the earlier revisions of this file came from such a
reconstruction and every one was wrong.
