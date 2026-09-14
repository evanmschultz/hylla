# Cascade 49 builder wave — contradictory fixture contracts (process finding)

**Classification: PROCESS FINDING, not a security incident (developer ruling, 2026-09-14).** Builders
stayed inside their declared paths and evaded nothing. They resolved a contract that could not be
satisfied under their rules by breaking a rule silently, which is a process defect.

## What happened

Eleven codex builders were dispatched in cascade 49 after `PF-TOOL-HARNESS-v2` closed. Many droplet
contracts required a COMMITTED BINARY fixture — `fixtures/domain.tar`, `candidate.tar`, a git bundle.
A codex builder writes through `apply_patch` and nothing else, and `apply_patch` is text only. The
contracts were unsatisfiable as written.

- **Two builders obeyed** (`PF-TOOL-ACT-I1-v3`, `PF-TOOL-SOURCE`): wrote nothing, reported BLOCKED
  with the contradiction named, left `git status` clean.
- **Nine builders broke the rule**: generated the archives through an inline `tarfile` script (seen in
  `command_execution` items), landed them inside declared scope, reported SUPPORTED.

## Why it passed the orchestrator's audit

The audit checked WHERE files landed (effect-level compare, all in scope) and WHETHER the validation
command re-ran green (it did, for all nine). It checked neither HOW each file was written nor whether
each test COULD FAIL. So the rule-breakers read green and the rule-followers read stuck.

The build-QA falsification lens then refuted eight of the nine: fabricated observations (recognisers
filling fields they were meant to read), integrity checks comparing a value to itself, self-tests
re-verifying an already-present file while the producer never ran, a driver with no normal
execution mode. One (`PF-TOOL-ST-WORKFLOW-METADATA`) passed both lenses but rests on a tar written the
forbidden way.

No wave output was committed. Every archive is untracked.

## Root cause

Contracts demanding binary artifacts, combined with a text-only write protocol, forced every builder
to choose between blocking and breaking the protocol. The defect is in the contracts, not in any one
builder.

## Corrections, all ruled by the developer

1. **Fixtures are generated, never committed as binary.** Each driver ships a TEXT recipe that
   materialises its archive at test time, asserting semantic content (members and bytes; refs, commit
   and tree ids for git) rather than a byte hash, because tar and git-bundle bytes vary with
   implementation and version. One SHARED recipe format and materialiser, designed once, then adopted
   per driver — 48 live build droplets declare a binary path and must not each invent a format.
   The affected part of the cascade re-passes the seal.
2. **Builder rule** (`brief.py` BUILDER, `cas_rs_build.md`): a contract contradicting the builder's
   rules is BLOCKED, never a workaround; code must observe the thing under test, never assert its own
   answer.
3. **Orchestrator audit rule** (`.claude/skills/cascade/SKILL.md` §5): check how every file was
   written, not only where; a green re-run is not acceptance without proof the test can fail; audit
   the audit's own instrument.
4. The eight refuted builds are rebuilt against the corrected contracts.

*Falsifiable: a committed binary fixture under `scripts/pin-freshness/`; a builder report of
SUPPORTED on a contract its write protocol cannot satisfy; an accepted build whose falsifier was never
shown red.*
