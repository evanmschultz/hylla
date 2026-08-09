# docs/archive — HISTORICAL, NOT AUTHORITATIVE

Everything in this directory is retained for **provenance only**. It records what was
planned, measured, or believed at a past date. **None of it is current state, and none of
it may be cited as evidence for one.**

Archived 2026-08-09 under **DL-203**. Nothing was deleted; `git log --follow` retains the
full history of every file, and `git log --diff-filter=R` shows the moves.

## Why these were archived rather than corrected

Three whole-corpus correction rounds ran on 2026-08-09. Each returned zero confirmations,
and round 3 found fourteen defects that round 2's corrections had introduced. The cause is
structural: a fact restated in ten files needs ten edits and reliably gets six. Every file
below produced findings in those rounds **purely by being stale** — none of them was load
bearing for any current decision.

**An archived document cannot be wrong. A corrected one can.**

## Contents

| file | lines | what it was |
|---|---|---|
| `RUST_REWRITE_EVALUATION.md` | 1826 | subsystem-by-subsystem KEEP/CHANGE/DROP verdicts and trait sketches for the Go→Rust rewrite decision |
| `LLM_PARALLELISM_AUDIT.md` | 274 | one-off audit of LLM call parallelism |
| `WAVE2_PLAN.md` | 240 | wave-2 planning deck; its ratifications are DL-10 in the decision log |
| `ANALOGY_OPENAI_RUN.md` | 225 | dated record of one analogy-judge run |
| `RUST_REWRITE_LESSONS.md` | 210 | experience report from the Go build |
| `BAKEOFF.md` | 184 | dated measurement record; frozen deliberately — rewriting it would falsify its provenance |
| `REMEDIATION_AND_ENRICHMENT_PLAN.md` | 166 | origin of the track A/B/N/C unit framing |
| `GROUP_D_PLAN.md` | 100 | GDD group-D planning |
| `GDD_GAP_INVENTORY.md` | 52 | GDD gap inventory, G0-era |
| `REWRITE_KICKOFF.md` | 29 | rewrite kickoff note (was at the repository root) |

3,306 lines total.

## Where current truth lives

`SPEC.md` normative · `docs/MVP_DECISIONS_LOG.md` ratified intent (append-only, resolve by
DL number) · `docs/HANDOFF.md` current state · `docs/CASCADE_METHODOLOGY.md` process.
`HYLLA.md` is the harness-loaded entry point and points at those four.
