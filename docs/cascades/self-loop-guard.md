# Cascade — self-loop guard in `Edge::validate`

> Session A3 (2026-08-05). Run as a **machinery test** of the cascade, not primarily as a feature.
> `docs/HANDOFF.md` START HERE A3 defines the six questions this run exists to answer.
> Durable node table per `docs/CASCADE_METHODOLOGY.md` §12 — retro compares audit rows against this.

## Outcome

`Edge::validate` (`crates/hylla-model/src/edge.rs`) rejects `from == to`:

| family | relation_kind | result |
|---|---|---|
| `Contains` | `None` | REJECT |
| `DefinesValueOf` | `None` | REJECT |
| `DependsOn` | `"calls"` (exact, case-sensitive) | **ALLOW** — direct recursion stays representable |
| `DependsOn` | any other verb | REJECT — this arm closes F1's `analogous-to` case |

**Developer ruling 2026-08-05** (recorded here; see also `docs/MVP_DECISIONS_LOG.md`). The carve-out is
VERB-scoped, not family-scoped. Scoping the guard to `expresses` alone would NOT have closed F1,
whose bad edge is `analogous-to`.

**Scope honesty.** Closes the self-loop class ONLY. F1's slug-collapse arm
(`crates/hylla-concept/src/handlers/link.rs:117` last-wins `HashMap`) and its dangling-endpoint arm
remain Session-C droplets B and C. Session C must check `Edge::validate` for this guard before
planning that branch and NOT re-plan droplet A.

## Node table

| id | structural_type | kind | agent | blocked_by | outcome |
|---|---|---|---|---|---|
| C1 | `cascade` | plan | orchestrator | — | root |
| P1 | `drop` | plan | `cas_rs_plan` (opus) | — | spec emitted; sizing re-derived as 2 symbols / 1 file |
| QP1 | `segment` | qa-proof | `cas_rs_qa_proof` (opus) | P1 | PASS-WITH-FINDINGS |
| QF1 | `segment` | qa-falsification | **Sol** `gpt-5.6-sol` HIGH via `codex exec` | P1 | PASS-WITH-FINDINGS |
| D1 | `droplet` | build | `cas_rs_build` (**sonnet**) | QP1, QF1 | +149/−0, 8 tests, 178 pass |
| D2 | `droplet` | build | `cas_rs_build` (**sonnet**) | D1 · `re_work_of: D1`, cause `bad-build` | test-only, +4 precedence tests, 182 pass |
| D3 | `droplet` | build | `cas_rs_build` (**opus**, DL-152) | CO1 · `re_work_of: D1`, cause `ruling-consequence` | test-only, fixes `alias-of` seed, gate green |
| PB1 | `segment` | probe | `cas_probe` (opus) | D1 | executed experiment |
| QP2 | `segment` | qa-proof | `cas_rs_qa_proof` (opus) | D1 | — |
| QF2 | `segment` | qa-falsification | **Sol** via `codex exec` | D1 | — |
| AU1 | `segment` | audit | `cas_audit` (opus) | D1 | recorder fidelity under test |
| CO1 | `confluence` | closeout | `cas_closeout` (opus) | PB1, QP2, QF2, AU1 | — |
| RT1 | `segment` | retro | `cas_retro` (opus) | CO1 | — |

Depth under cascade = 2, so §5.5's second plan-QA sweep was not triggered.

> **⚠ `blocked_by` above conflates TWO relations, and that is a defect the retro named (F9).**
> Methodology §7 defines `blocked_by` as a REAL CODE DEPENDENCY — and the planner's own spec
> correctly set D1 `blocked_by: []`. What this table records for D1 (`QP1, QF1`) is the §5.3
> DESCENT GATE, not a code dependency. Two meanings in one field, in the same run.
> **Consequence:** §7 calls `blocked_by` "the fan-out enabler", so a tool computing parallelism
> from this graph would serialize work that is genuinely parallel. **Delta: `blocked_by` = code
> dependency ONLY; gate edges are implicit from `kind` + parent and are never written into the
> field.** Left visible here rather than silently corrected, because the conflation is the finding.

## What the independent lens caught that the same-family lens did not

QP1 (opus, same family as the opus planner) marked the planner's placement rationale **SUPPORTED**.
Sol (`gpt-5.6-sol`, cross-family) **REFUTED it**: `validate_relation_kind` produces no refined type
the guard depends on, so placement is a PRECEDENCE choice, not a type-level necessity. The builder
was briefed with Sol's correction and the shipped comment
(`crates/hylla-model/src/edge.rs:264-268`) states the honest version.

This is DL-140's proven blind spot reproducing inside a single unit, and is the strongest evidence
in this run for keeping both lenses.

Sol also found a **third** caller of `validate_relation_kind`
(`crates/hylla-mcp/src/tools/gdd.rs:3099`) that the planner's inventory missed. It carries raw
identities rather than an `Edge`, so the planner's YAGNI conclusion (no helper method) still stands
— only its inventory was incomplete.

## Findings routed OUT of this unit, deliberately not absorbed

- **Sol MAJOR — the model-unit tests do not regression-lock F1's real write path**
  (`crates/hylla-concept/src/handlers/link.rs:117`, `:162-174`, `:187-195`). Sol independently
  rediscovered the necessity of Session-C **droplet C** ("regression test using two opaque
  `{mode:"new"}` homonym senses"). Absorbing it would have added a second crate and pushed D1 over
  DL-143 budget. Left as droplet C.
- **QP1 F-B — `docs/DEFERRED.md:124` HK6 "graph has 2 self-loop edges"**, routed upward as an
  UNKNOWN rather than guessed. **REFUTED empirically by the orchestrator:** a real corpus
  (`main/.hylla/dogfood-fe3b-e4c0.db`) has **0 self-loops across 74,656 edges**, so HK6 refers to
  graphify's graph, not a Hylla corpus. No production emitter is affected; the guard carries no
  regression risk on real data. HK6's row should be reworded to say which graph it means.

## Machinery findings (the actual A3 deliverable)

1. **`.claude/skills/cascade/SKILL.md:18` and `:134` reference `docs/HANDOFF_NEXT_SESSION.md`**,
   renamed to `docs/HANDOFF.md` on 2026-08-05. §0 step 2 sends the orchestrator to a nonexistent
   file. (This entry originally also cited `:139`; the retro byte-checked it — `rg -n
   HANDOFF_NEXT_SESSION` returns exactly two hits, 18 and 134. Corrected 2026-08-07.)
2. **A denied tool call is recorded as `PreToolUse` with no `PostToolUse`, and nothing marks it
   denied.** `ok` exists only on `PostToolUse`, so denial is indistinguishable from a still-running
   call or a genuine recording gap — precisely the distinction HYLLA.md §5 makes load-bearing.
3. **Commands are rewritten between Pre and Post** (RTK: `rg …` at Pre, `rtk rg …` at Post). An
   auditor reconciling claimed-vs-actual commands against Pre records is reading pre-rewrite text.
4. **`agent_audit.py` reports `graphify_first: N/A_NON_PERSONA` for `cas_*` agents** even when call 1
   IS graphify — its persona detection does not recognise the `cas_` prefix, so the process check
   silently reports nothing.
5. **Builder self-measured ~30 prod LOC; independent count is ~36** (~18 variant + ~18 guard). Inside
   the 60 budget, but "measured, not labelled" should cut both ways.
6. **Graphify rebuild moved edges 43,905 → 42,761 while nodes grew 15,808 → 16,116**, plus a
   fail-closed warning about 140 nodes from 2 files that left the scan corpus. The known
   under-report-deletions gotcha; the handoff's counts should not be treated as a stable baseline.

## Status: SUPERSEDED-BY DL-150a — closed green, merged at `8cb2a9a3`

> **Mandatory status line** (retro F3 delta). Values: `OPEN | CLOSED-GREEN | CLOSED-RED-STOP |
> SUPERSEDED-BY <sha|DL-id>`. Updated by the same commit that resolves the stop. **A retro node MUST
> reconcile this line against `git log` before trusting any other line in this file** — this file
> previously asserted NOT MERGED for nine seconds *after* the merge commit, and the retro would have
> reported a false cascade outcome from it had it not checked git.

## The gate WAS red — that was the headline finding, and it is now resolved

`cas_closeout` ran the REAL `cargo xtask ci` instead of trusting reported numbers, and it went red.
**One regression workspace-wide**, byte-verified and independently reproduced:

```
FAIL hylla-concept::handlers_libsql resolve_alias_rejects_zero_multiple_dangling_self_and_alias_targets
  panicked at crates/hylla-concept/tests/handlers_libsql.rs:122:10:
  seed concept registry: Validation(Edge(SelfLoop {
      family: DependsOn, relation_kind: Some("alias-of"), node: ... }))
```

**Cause.** `crates/hylla-concept/tests/handlers_libsql.rs:256` seeds `alias_edge(&alias, &alias)` — a
DELIBERATE `depends_on`/`alias-of` self-loop — so that `resolve_exact` can be driven into
`ResolveSenseError::AliasCycle` (asserted at `:275`). DL-150 makes `alias-of` a `DependsOn`
non-`calls` verb, so the guard now rejects that seed at `apply` and `seed_registry` (`:113-123`)
panics before `resolve_exact` is ever reached — killing all five cases in the loop, not just `self`.

**The ruling is doing exactly what it says.** This is not an implementation defect. It is an
unbudgeted CONSEQUENCE of the ruling that nobody in the cascade saw, and it needs a developer call
(see "Open ruling" below).

**Why every lens missed it — CORRECTED 2026-08-07 by the retro, which byte-refuted the original
diagnosis written here.**

The original text claimed "P1, D1, D2, PB1, QP2 and QF2 all validated against `-p hylla-model`
only." **That is FALSE for QP2**, and the retro proved it from QP2's own tool stream:

```
CARGO_TARGET_DIR=/private/tmp/hylla-qp2-target cargo nextest run \
  -p hylla-ingest -p hylla-storage-libsql -p hylla-gdd
  -> Summary [1.601s] 756 tests run: 756 passed, 3 skipped
```

QP2 DID leave the crate. It hand-picked three dependent crates — and did not pick `hylla-concept`,
the one that broke. **So the real failure mode is not "the lens stayed in-crate." It is "the lens
picked a plausible dependent subset by INTUITION instead of DERIVING it."**

That correction matters because the rule originally proposed here was wrong in both directions:
too NARROW in trigger (it named `hylla-model` + "validation gate", but the real hazard class is any
domain-NARROWING diff anywhere — a tightened parse in `hylla-config`, a stricter assert in the
contract suite; meanwhile purely ADDITIVE `hylla-model` changes break nobody), and too BROAD in
cost (7 lenses x a 2604-test workspace run for a 36-LOC droplet, when CO1's single run sufficed).
It also named the wrong command: under the real full run, coverage floor / storage contract suite /
size tripwire never executed, so "full-workspace nextest" is NOT `cargo xtask ci`.

**Method delta, as corrected:** a droplet whose diff makes a previously-VALID input INVALID (new
reject arm, tightened parse/assert, removed carve-out) in a crate other crates depend on is
automatically RISKY. Acceptance = ONE `cargo nextest run --workspace --all-features --no-fail-fast`
run by the BUILDER before it reports, re-run by `cas_closeout`. Crate-scoped runs are not acceptance
evidence for narrowing diffs. Plan-QA must DERIVE the dependent set (`cargo tree -i -p <crate>` or
graphify reverse edges) and paste it into the spec; a hand-listed subset is not evidence.

**Mechanical root cause, also from the retro.** The planner DID run workspace-wide ban-greps for
constructions the new rule would reject — but one used a hand-typed helper-name alternation
`(edge|mk_edge|make_edge|dep_edge|contains_edge)`. The offending fixture calls `alias_edge(&alias,
&alias)`, and `alias_edge` was not in that guessed list. The struct-literal pattern missed it too,
because the literal lives inside the helper, not at the call site. **Delta: a ban-grep for a
narrowing droplet must not use a hand-typed helper alternation — derive the set of functions
returning the affected type, then search each derived name for identical-argument call sites. Test
fixtures are in scope and are the most likely hit.**

This also directly answers A3's question "did `cas_closeout` run the real gate rather than trusting
the builder?" — YES, and it was the only node that caught the defect. It was additionally honest
that its own wrapper's exit code `0` was `tail`'s status through a pipe, not the gate's.

## Open ruling required — `alias-of` self-edges

DL-150 outlaws them as a side effect. Two defensible readings, materially different shipped
behaviour, no existing ruling — a genuine STOP under the handoff's RULE 2:

- **(a) Fix the test; keep the guard as ruled.** An `alias-of` self-edge becomes unwritable through
  `apply`. Prevention at write time is strictly stronger than detection at resolve time, and the
  `alias-target` case (`:257-260`) still exercises `AliasCycle`. Note the resolve-time self-arm does
  NOT become dead code: Sol proved maintenance paths (`promote.rs:381`, `reconcile.rs:167`,
  `ingest_checkpoint.rs:542`) can reopen pre-existing rows without validation, so it retains value
  as defence in depth.
- **(b) Add `alias-of` to the carve-out.** Preserves resolve-time `AliasCycle` as the single
  enforcement point, at the cost of deliberately permitting a known-corrupt shape at write time.

Orchestrator recommends **(a)**.

## Verification

- Independent orchestrator re-run: `cargo nextest run -p hylla-model` → **182 passed, 0 skipped**
  (178 after D1, 182 after D2's 4 precedence tests); `cargo clippy -p hylla-model --all-targets
  -- -D warnings` clean; `cargo fmt` clean.
- **Full workspace (`--no-fail-fast`): 2604 run, 2603 passed, 1 failed, 17 skipped.** Coverage floor,
  storage contract suite, and size tripwire did NOT RUN — the gate aborted first. Not a pass.
- Sol reached via a real `codex exec` process (verified at process level, `-m gpt-5.6-sol`,
  `model_reasoning_effort=high`, `hylla_researcher` disabled), read-only compliant — its 8
  regex-flagged "mutations" were all false positives (`>` inside `rg` patterns, `sed -n`).
