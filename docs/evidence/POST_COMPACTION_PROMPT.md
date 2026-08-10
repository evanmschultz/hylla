# POST-COMPACTION BRIEF — 2026-08-09

Run `/cascade`. **Do NOT start by reading docs to fix them.** Two prior sessions did that; both
needed a follow-up round. Prose-fixing prose cannot converge. Start at STEP 1 below.

## THE ONE IDEA

**A fact must live where it can be mechanically checked, or it must not be written down.**

Measured this session (n=387 sampled prose lines, plus a full 884-citation sweep):

| bucket | share | meaning |
|---|---|---|
| DERIVABLE from code/graphify | **43%** | should never have been prose — DELETE, don't correct |
| TESTABLE | **24%** | should be a failing/`#[ignore]`d test that SELF-DELETES when fixed |
| DURABLE (decisions, rationale) | 14% | the only category that stays prose |
| DEAD | **20%** | delete outright |

`docs/HANDOFF.md` alone: **89% not durable.** Corpus = 46 files / 20,214 lines; three files are 59%
of it. Measured citation drift: **8% hard-false, 12% incl. unverifiable** (n=25 semantic sample over
668 in-tree citations). 45 of 884 citations use a bare basename and are **structurally unauditable**.

Success is measurable: **how many prose lines must a human read to trust the state.** Target a few
hundred. Today it is thousands, which is why the developer does not trust the docs — correctly.

## STEP 1 — MECHANIZE FIRST. Three checks, tests before rules.

Two rules landed this session and both went RED on real defects within a minute of existing. That is
the only instrument that has worked here. Extend it:

1. **`xtask` doc-guard: resolve every `file:line` in tracked `.md`.** RED on unresolvable path,
   out-of-range line, or a bare basename matching >1 tracked file. Kills the 8% drift and the 45
   unauditable citations permanently. Precedent: `xtask env-guard`; the same rule already exists for
   cascade JSON at `.claude/skills/cascade/check_nodes.py`.
2. **`xtask` doc-guard: every distinctive number appears in exactly ONE tracked `.md`.** This makes
   DL-203 mechanical instead of aspirational. It catches the five measured contradictions below.
3. **`#[ignore]`d failing tests for known defects**, starting with `docs/HANDOFF.md` §4b — all 14
   rows are the same shape ("declared value X never reaches production"). One `xtask` check that
   every config key resolves to a production consumer collapses 16 lines of table into a gate.

Then DELETE what those checks made redundant. **Deletion is the deliverable, not correction.**

## MEASURED CONTRADICTIONS — fix by mechanizing, not by editing

- **The locator-less kind set: SIX homes, THREE values** (seven / eight / "six in-mechanism, eight
  inventory"). `docs/MVP_DECISIONS_LOG.md:7340-7342` states the derivation as a STANDING RULE and
  then hardcodes the list anyway. Ground truth is `rg 'locator: None' crates/` + prod/test
  classification. Make it a test; delete all six prose homes.
- **`xtask` coverage line range**: `HYLLA.md:260-261` correct (`:138-145`); `docs/HANDOFF.md:225`
  wrong (`:135-140`); `CONTRIBUTING.md:43` advertises the floor with no degradation caveat.
- **Grammar count**: 21 (HANDOFF:1252) vs 20 (HYLLA.md:627, DEPENDENCIES:53, SPEC:1895). HANDOFF is
  the outlier.
- **Crate count**: HANDOFF:1251 says 24; actual `ls -d crates/*/` = 25.
- **Intra-file, 10 lines apart**: HANDOFF:1251 "16 GB" vs :1261 "17.7 GiB".

## DELETE — 988 lines, no information loss

`docs/MVP_BUILD_PLAN.md` (342, self-declared superseded) · `docs/evidence/POST_COMPACTION_PROMPT.md`
(this file, once consumed) · `SPEC.md` mage/Docker/DROP_1/Wails lines (~128, prior Go/Wails system) ·
`DISCUSSIONS.md` (102, zero inbound) · `HANDOFF.md:266-308` + `:231-265` (78 lines of doc changelog
inside a file titled "current state") · `DEV.md` (0 bytes, tracked since 07-09).

**`MVP_BUILD_PLAN.md` is undeletable only because 14 source files cite it as provenance** — exactly
the comment class `HYLLA.md` §8 now bans. Strip those (RM24), then delete. This is the mechanism of
doc rot, caught in the act.

**`HYLLA.md` §10's crate table (34 rows, `:552-585`) is ~100% DERIVABLE** and carries 13 of the
corpus's 22 correction markers. It is a graphify query rendered as prose and re-verified by hand
every sweep. §7 already makes graphify the mandatory first stop. Kill it at the source.

**`HYLLA.md` violates its own §8 in prose at 13 sites** (`:251, :261, :467×2, :553×2, :554, :559,
:560, :563, :567, :569, :577`).

## OWED: PROMOTE THREE RULINGS OUT OF CASCADE JSON

`docs/cascades/t0-eviction/cascade.json` `comments[]` carries ratified-grade rulings that exist
nowhere else. **A JSON plan record reversing a ratified DL is a governance breach** — `HYLLA.md:11-12`
requires a new dated ruling naming what it supersedes. Promote to dated DLs:
1. `:148` — "SIX not EIGHT": the in-mechanism target set.
2. `:105` — DL-214's "probe-coverage impact REAL" is BACKWARDS (deps.Package is out of mechanism).
3. `:153` — the twin-site pattern: *a fix applied at one site with its twin left standing elsewhere*,
   four rounds running. Highest-value process lesson in the corpus.

Then **forbid it recurring**: `check_nodes.py` should reject `file:line` and ruling language in
cascade `comments[]`. Cascade records are plan state, never facts about the codebase.

## T0 STATE — probes done, both hypotheses confirmed, NOT SEALED

`docs/cascades/t0-eviction/` 22 nodes, checker GREEN. Evidence in `docs/evidence/`:
`T0_EVICTION_BASELINE.txt`, `T0_PARTIAL_INGEST_BASELINE.txt`, `T0_P1_RANGE_PREDICATE.txt`,
`FULL_{nodes,edges}_final.tsv`, four Sol JSONL rounds.

- **P0**: all four legs CONTROL=RED. Leg B stranded **171 nodes + 87 edges — byte-exact to DL-199**.
  Leg A stronger than documented: even rows with `file_path` SET survive a delete, so item 1 is
  independent of item 0.
- **P1**: the range predicate selects exactly the six and nothing foreign, is branch-scoped by
  construction — but **plans as `SCAN nodes`** as a single-statement `OR`. A **UNION-of-arms** form
  returns the identical rows with four indexed SEARCHes. ORCHESTRATOR RULED: UNION satisfies the
  OR-EXTEND constraint (semantic, not syntactic). **Both prefix arms are required** — primary-only
  selects 5 of 6.
- **P2**: **FK-1(d) whole-artifact restatement is INADMISSIBLE** — 17 nodes + 6 edges + 7 embedding
  rows of a non-walked subdir survive. Removes the confound in P0's E3 control.
- Remaining: `T0-R1`/`T0-R2` research → **FK-1/FK-2 ruling to the DEV** → re-plan `D1`/`D2` FROM the
  ruling (both carry mandatory re-plan triggers; they were pre-scoped to one arm) → build.

## ONE FORK THE DEV OWES

**FK-1/FK-2** for T0, after R1/R2 report.

**There is NO ToS fork.** An earlier draft of this brief invented one. Hylla is a LOCAL TOOL — a
harness of harnesses — that spawns the user's OWN installed CLI, on their OWN machine, under their
OWN login, and never holds, sees, routes or processes a credential. Anthropic's clause governs
third-party developers *offering Claude.ai login* or *routing requests on behalf of their users*;
Hylla performs neither act. Same category as a Makefile shelling out. **Do not reopen this.**
Task #49 (the defaults conversation) is a PRODUCT discussion, not a legal one.

**Note the failure mode, because mechanization does not catch it:** that fake fork came from
relaying a researcher's deliberate non-resolution instead of applying judgment. Doc-guards verify
citations; they cannot verify that a paragraph is *the right frame*. Only the developer's intent
does that — so surface framing decisions to them rather than writing them into durable artifacts.

## ORDERED WORK — dev-confirmed 2026-08-09

Dogfooding does NOT need MVP-feature-complete. It needs ingest → correct graph → search → GDD → MCP.
1. **T0** (in flight) · 2. **#46 embeddings batching** — one ingest issues ONE request, 330,808
tokens vs a 300,000 cap, HTTP 400, corpus publishes vector-less; `rg 'embed_batch|batch_size'` = zero
hits · 3. **#47 doc.Section identity drift** — a node id says `section-beta` while carrying Gamma's
content · 4. **#27 vector read leg**.
Then **RM24 (comment purge) is the FIRST dogfood target** — run it through Hylla itself. D2.5 (#37,
27k LOC in no binary) and the rest of MVP after.

## STANDING — do not re-litigate

- `HYLLA.md` §8: comments say WHY, never HOW, **never HISTORY**. Hylla ingests this repo; a
  history-laden comment poisons the summary it feeds. Sweep = RM24; new/touched code conforms NOW.
- Cascade is how WE build Hylla. **It never ships.** Hylla enforces the user's declarations.
- `docs/MVP_DECISIONS_LOG.md` is APPEND-ONLY and deliberately retains superseded false claims.
- `docs/PLATFORM_VISION.md:200-204` PROTECTED. `docs/archive/` historical, never current state.
- Gate dirs: exactly TWO standing (`/private/tmp/hylla-gate`, `-tauri`). **Never `mktemp -d`.**
  A third (`hylla-gate-t0reader`) is in use by probe readers — reap only when no probe is running.
- Sol: `codex exec` recipe in `.claude/skills/cascade/SKILL.md` §5. A 0-exit EMPTY jsonl is a FAILED
  run, never a pass.
- **Never pipe a validator through `tail` in an `&&` chain** — the pipe masks its exit code. Done
  this session; it let a RED commit through.

## AUDIT GAP — task #48, CLOSE BEFORE THE FIRST BUILDER

The orchestrator has been doing **artifact verification**, not the full chronological tool-call
stream audit `HYLLA.md` §5 requires. Every delegate so far was read-only. Builders write Rust. Close
it first, with a coverage canary so stream silence is distinguishable from a delegate that made no
calls.

## SECURITY — fixed this session, note the class

`subagent_gate.py` took `cmd` after skipping only `VAR=val`, so **twelve wrapper forms laundered a
denied git subcommand** (`command git commit`, `env`, `nohup`, `sudo`, `timeout`, `xargs`, …) —
straight through the §6 orchestrator-only-git HARD RULE. The write-confinement path had the same
hole. Both fixed, 60/60. **It had been sitting in `HANDOFF.md` as prose for at least a day.** That is
the whole argument for STEP 1: a defect described in a doc is a defect nobody is fixing.
