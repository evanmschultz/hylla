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
| PB1 | `segment` | probe | `cas_probe` (opus) | D1 | executed experiment |
| QP2 | `segment` | qa-proof | `cas_rs_qa_proof` (opus) | D1 | — |
| QF2 | `segment` | qa-falsification | **Sol** via `codex exec` | D1 | — |
| AU1 | `segment` | audit | `cas_audit` (opus) | D1 | recorder fidelity under test |
| CO1 | `confluence` | closeout | `cas_closeout` (opus) | PB1, QP2, QF2, AU1 | — |
| RT1 | `segment` | retro | `cas_retro` (opus) | CO1 | — |

Depth under cascade = 2, so §5.5's second plan-QA sweep was not triggered.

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

1. **`.claude/skills/cascade/SKILL.md:18,134,139` reference `docs/HANDOFF_NEXT_SESSION.md`**, renamed
   to `docs/HANDOFF.md` on 2026-08-05. §0 step 2 sends the orchestrator to a nonexistent file.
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

## ⛔ OUTCOME: NOT MERGED — the full gate is RED, and that is the headline result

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

**Why every lens missed it — the most valuable process finding in this run.** P1, D1, D2, PB1, QP2
and QF2 all validated against **`-p hylla-model` only**. A change to a validation gate in
`hylla-model` is workspace-wide BY CONSTRUCTION, because every crate's writes flow through
`ChangeSet::validate`. Only the closeout's full-workspace gate could see it.
**Method delta for Session B: any edit to a `hylla-model` validation gate must force a
full-workspace `nextest`, not a crate-scoped one, at EVERY lens — not just at closeout.**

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
