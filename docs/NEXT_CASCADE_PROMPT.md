# The prompt for the next session

Paste the block below after compacting. Everything above it is context for why it says what it says.

## What was just established, and where the evidence lives

`docs/consolidation/` holds eight research slices plus `PLAN.md`. **`R1_CODE_REALITY.md` is the
anchor** — a verified map of what is WIRED, ORPHANED, or NOT BUILT: 22 / 14 / 2, with six shipped
behaviours that contradict `HYLLA.md` §1 or `SPEC.md`.

The headline is that **the differentiator does not work end to end.** MCP ingest publishes a
vector-less graph, and `vector_search` has zero production callers. Those are one story: nothing
embeds, so nothing can be searched.

## Why THIS work first

`HYLLA.md` §1 states the invariant plainly — an ingest containing eligible content **MUST HARD-FAIL
rather than publish a wholly vector-less result** — and MCP ingest violates it today. The CLI path
does it correctly, so a working reference exists in-repo. Small, falsifiable, and it makes the
capability the project is FOR actually reachable.

## The two units, and why they are SERIAL

Both land in `hylla-mcp`. Under METHODOLOGY §2.3 their narrowest test command is the same
(`-p hylla-mcp`), so **they may not run concurrently** — the second carries a `blocked_by` on the
first. This is the new rule's first real application; do not fan them out.

---

```
/cascade

GOAL: make embeddings and vector search work END TO END through MCP. Today MCP ingest publishes a
vector-less graph and `vector_search` has zero production callers, so the capability Hylla exists for
is unreachable. Acceptance for the whole cascade is ONE executed probe: ingest a real fixture through
the MCP tool, then vector-search it and get hits. That probe fails today; it must pass at close.

READ FIRST, in this order:
  docs/consolidation/R1_CODE_REALITY.md   -- the anchor. Findings 1 and 2 are this cascade's subject.
  docs/consolidation/PLAN.md              -- Part 2 for the wider orphan map.
  docs/HANDOFF.md  section 0-START        -- live state. Re-derive every count; several were stale
                                             as of 2026-08-26 and are named in R4_STATE_AND_PLAN.md.
  HYLLA.md section 1                      -- EMBEDDINGS REQUIRED is the invariant being violated.

THE TWO UNITS, and they are SERIAL not parallel:
  1. Wire `.with_content_embedding(...)` into the MCP ingest path. `crates/hylla-mcp/src/tools/
     ingest.rs` builds `IngestPipeline::new(...)` and never calls it; the only production caller
     repo-wide is `crates/hylla-cli/src/cmd/ingest.rs`. Re-derive both line numbers. Vectorless is
     currently an accepted branch (`pipeline.rs` `EmbeddingRequest::Vectorless`) and per HYLLA.md
     section 1 it must HARD-FAIL when eligible content is present -- with the persisted, REPORTED
     rejection that section 6.3.2 permits, never a silent pass.
  2. Give `hylla_search::vector_search` a production caller -- an MCP tool. Today it is referenced
     only inside its own crate.
  BOTH land in hylla-mcp, so their narrowest test command is `-p hylla-mcp` and METHODOLOGY section
  2.3 forbids running them concurrently. Unit 2 is blocked_by unit 1.

RUN THESE CASCADES IN PARALLEL with the above -- none blocks it, and idle cascades are wasted wall
clock:
  - seal-enforce: CLOSEOUT ONLY. All droplets shipped, 44 nodes GREEN, suite 76/76. Needs the parked
    falsification twins re-run (their findings became SE-B10/SE-B11, both shipped), the SE-B10/B11
    twins, SE-C1, and the two cascade-root twins. Bookkeeping, but it is what closes the cascade.
  - toolgate: RESTRUCTURE then build. The re-plan exists in this session's history but was never
    minted. The live defect: `2>&1`, `>/dev/null` and `>&2` are DENIED for every write-confined
    persona because `_redirect_target` hands `&1` to a path check. Four separate agents hit it today.
    DL-238 rules that the OS sandbox supersedes the interpreter ban -- read it before planning.
  - sandbox probe (DL-238): staged and NOT run. Script at scratchpad `sandbox_probe.sh`, layered
    settings at `docs/evidence/SANDBOX_CANDIDATE.json`. PROBE FIRST, then enable -- dev-ruled. The
    two decisive checks are whether `allowWrite` ADDS to or REPLACES the default, and whether a shell
    write into `.claude/` is actually refused.

DO NOT START, and say so if asked: seal-migrate, tooling, emb-batch, t0-eviction, pdfcaps. All have
open work; none blocks the product goal; all have consumed disproportionate session time already.

STANDING CONSTRAINTS:
  - VERIFY, DON'T INFER. Every line number in this prompt is a hint to RE-DERIVE. Several citations
    written earlier today had already drifted by the time a lens read them.
  - TEST SCOPE IS A SCHEDULING CONSTRAINT (METHODOLOGY section 2.3, new). Each agent runs ONLY the
    narrowest command covering its own change. Two droplets may run concurrently ONLY if those
    commands are disjoint -- same crate, same suite file, same port, same fixture DB all collide.
    Concurrent Cargo on one target dir blocks on `.cargo-lock`, so an unordered pair does not run
    faster, it waits where nobody is looking. The orchestrator alone runs the full suite and the
    pre-push gate.
  - USE SOL FOR FALSIFICATION per the skill's exact invocation. Opus-vs-Opus is not an independent
    lens. Measured this session: the same adversarial prompt on Opus recovered the headline finding
    that Opus-proof missed, so prompt structure carries more of the value than previously credited --
    but Sol still found three that Opus did not, partly because our own gate denies our personas the
    fixture-building Sol can do.
  - Audit every delegate: `python3 -B .claude/hooks/agent_audit.py --agent <agentId>`. Exit 1 = no
    transcript = FAILS CLOSED.
  - Stage explicit paths, never `git add -A`. Ask before pushing.
  - The five reporter personas now hold `Write` and can produce their own findings files. Do NOT ask
    a persona to write a file without checking its frontmatter first -- eight dispatches were
    misrouted that way today.
```
