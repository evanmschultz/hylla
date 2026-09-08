VERDICT: **REFUTED** · node `DG-1b-build-qa-proof` · 1 BLOCKING, 1 MAJOR, 1 MINOR-known, telemetry drift
Nothing recorded (brief forbids `docs/` writes). Report is the deliverable.

GRAPHIFY-FIRST: `graph_stats` (20079 nodes) + `query_graph` → located `production_compose.rs`, `assert_the_declared_agent_was_promoted()`, `promoted_audit_run_id()`, `AuditDb.promote`, `hylla-harness/src/promote.rs`. Bytes read after.

## GATE OUTPUT (verbatim, run by me)

`CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime` (tail):
```
        PASS [   0.203s] (60/64) hylla-runtime::production_compose a_foreign_scope_yields_no_proof_and_therefore_no_run
        PASS [   0.439s] (61/64) hylla-runtime::compose_probe an_unroutable_agent_promotes_nothing_and_leaves_no_audit_row
        PASS [   0.612s] (62/64) hylla-runtime::compose_probe engine_over_workflow_spawner_promotes_a_readable_audit_row
        PASS [   0.393s] (63/64) hylla-runtime::production_compose the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log
        PASS [   0.382s] (64/64) hylla-runtime::production_compose two_runs_over_one_database_complete_concurrently_and_each_leaves_its_own_rows
────────────
     Summary [   0.795s] 64 tests run: 64 passed, 0 skipped

[exited with code 0]
```

`CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime`:
```
   Doc-tests hylla_runtime

running 1 test
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 111) ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s


running 2 tests
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 122) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 133) - compile fail ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.88s
```
Counts non-zero: 64 nextest, 3 doctests (1 nameable positive control + 2 `compile_fail`). No result was surprising in either direction; no `cargo clean -p` needed.

## Q1 — CAN AN ASSEMBLY THAT NEVER REACHES THE SPAWNER SATISFY THE ORACLE? **YES.** [BLOCKING]

VERIFIED at bytes, the whole chain:
- `crates/hylla-runtime/src/lib.rs:192` — `pub audit: AuditDb` is a field of `RunComposition`, handed to assembly exactly like the emitter. `AuditDb` is `Clone` (test clones it, `production_compose.rs:533`).
- `crates/hylla-audit/src/lib.rs:443` — `pub async fn promote(&self, run: &RunMeta, tool_calls: &[…], contributions: &[…])`. Public. Also `promote_if_absent` at `:508`.
- `crates/hylla-audit/src/model.rs:21-25` — "The identity (`run_id`) and every timestamp are **caller-supplied** … this crate mints nothing and reads no clock." Every field the oracle asserts (`step_key`, `run_kind`, `workflow_id`, `agent_id`, `harness`, `model`, `outcome`, `transcript_xxh64`, `ended_ms`) is a plain caller-supplied `String`/`i64`.
- `crates/hylla-audit/src/lib.rs:1038-1071` `validate_completed_promotion`: with `tool_calls = &[]` and `ended_ms = Some(..)` the loop is empty and `classify_run` yields `Finished`. Nothing blocks a synthetic row.
- The digest assertion is a LENGTH check only — `production_compose.rs:366-371` asserts `meta.transcript_xxh64.len() == 16`. Any 16-char string satisfies it; no relation to any file is checked.

So the round-3 stub is round-2's stub plus ~15 lines: clone `composition.audit` before line 261, build a `RunMeta` with the eight declared constants and a fabricated 16-char digest, `promote(&meta, &[], &[])`, then emit `agent_promoted_to_audit` with `audit_run_id = meta.run_id` and `step_key = "solo"` through the supplied emitter. Every assertion in `assert_the_declared_agent_was_promoted` then passes, including the `-never-promoted` non-vacuity at `:381-387` (that id is genuinely absent).

TIER LABELS, stated honestly:
- VERIFIED: the API permits the forgery — pub write method, pub handle on the composition, caller-supplied `RunMeta`, validation passable.
- SUSPECTED (not executed; I am read-only and did not mutate): that such a stub compiles and goes green. **The mutation belongs to the falsification lens.** Named exactly: in `run_admitted` (`lib.rs:247-282`) replace `engine.run(spec, cancel)` with the round-2 emitter stub PLUS the `promote` call above, and observe whether `production_compose` stays green.

CONSEQUENCE: the droplet's own acceptance clause 1 is **MET** — the round-2 stub as literally specified emits four lifecycle rows and no `agent_promoted_to_audit`, so `promoted_audit_run_id` (`production_compose.rs:285-290`) fails the `len() == 1` assertion. RED, VERIFIED by reading. The oracle is strictly stronger than round 2. What is REFUTED is the STRUCTURAL claim the droplet rests on: the evidence is not out of assembly's reach, it is one public method call away. Per my node's acceptance clause 3 ("if it can, that is BLOCKING"), this is BLOCKING.

## Q2 — THE NAMED WEAK POINT (the pointer hop). Defence HOLDS as far as it claims. [PASS]

`production_compose.rs:318-332`: reopens `audit.db` through a FRESH `AuditDb::open(audit_path(base))` — same helper as `declared_databases` (`:209`), so reader and writer provably cannot drift onto different files (that is what `audit_path` at `:60` exists for). `db.run(&audit_run_id)` panics on `None` with "the spawner was never reached". A named-but-nonexistent id therefore does NOT pass. Positive control on the reader itself at `:381-387`. So the hop buys a forger nothing **against a forger who only writes events** — VERIFIED. It buys everything against a forger who also holds the audit handle (Q1).

## Q3 — GUARD CLAUSE: was anything traded away? **NO.** [PASS]

`git show 716da926` deletes 14 lines. Enumerated, all 14: 4 module-doc lines (old oracle prose), 3 literal→`const` substitutions (`"claude"`, `"compose-model"`, `"agent-production-compose"` → `HARNESS`/`MODEL`/`AGENT_ID`), 2 doc lines (the false isolation claim), 1 inline `AuditDb::open` → `audit_path` helper, 1 stale comment, plus doc/blank continuations. **ZERO deleted lines carry `assert`. ZERO fall inside `assert_the_declared_agent_ran`.** All five round-2 assertions verified live at HEAD and still reachable from both tests (`:467`, `:588`):
- empty definition → `:255-259` exactly-one `agent_spawned`
- wrong agent type → `:252` payload `agent_type == AGENT_TYPE`
- spawn row on a different step key → `:260-264` `step_key == Some(NODE_ID)`
- duplicated spawn row → `:255-259` `len == 1`
- missing step-completed row → `:265-269`

## Q4 — ISOLATION CORRECTION. **ACCURATE.** [PASS]

Claim now at `production_compose.rs:151-155`: shared = `settings` handle, MUTATING `audit` handle, `emitter`; `slot` separates the run tree and the step cache "and nothing else". Matched against `:526-551`: both calls pass `settings.clone()`, `audit.clone()`, `emitter.clone()`, one `base`, and differ only in `"a"`/`"b"` → `run_root` (`:168`) and `step_cache_root` (`:169`). `policy_root` is also common but immutable/read-only, so its omission from a SHARED-MUTABLE statement is correct. Old false line ("share exactly the thing under test — the emitter — and nothing else") is one of the 14 deletions. Second site corrected at `:502-503`.

## FINDINGS

**F1 · BLOCKING** — `crates/hylla-runtime/src/lib.rs:192` + `crates/hylla-audit/src/lib.rs:443`. An assembly that never reaches the spawner CAN satisfy the oracle by calling `promote` on the `AuditDb` it was handed. The regress is not ended; it is raised by one rung. Mechanism and the exact mutation are in Q1. The structural fix would be to stop handing assembly a write-capable audit handle (e.g. hand it a read-denied/write-only-through-spawner capability), or to bind the promoted row to something assembly cannot compute — the transcript digest is the natural candidate and today it is only length-checked.

**F2 · MAJOR** — false-guarantee prose, same class as the recurring "docstring claiming coverage it lacks". `production_compose.rs:5-7` "assembly delegates to that, **it cannot impersonate it**"; `:304` "the evidence **assembly cannot write**"; `:309-311` "they establish shape, never delegation. This record is written in the spawner's promote leg … so it exists only if the engine reached the spawner." All three state an absolute the bytes refute. Same false absolute in `DG-1b.json:9` ("THE FIX IS TO MOVE THE EVIDENCE OUT OF REACH … a stub that skips the engine cannot produce it") and in the orchestrator comment at `DG-1b.json:64`. Harm is specific: this prose tells the next reader the search is over.

**F3 · MINOR, KNOWN AND ALREADY ROUTED** — per-run attribution of a promoted row rests on inequality, not identity. `RunMeta` has no workflow-run column, and in the concurrent test both runs' promoted rows carry identical `workflow_id`/`agent_id`/`run_kind`/`step_key`/`harness`/`model`/`outcome`; only `assert_ne!` at `:595-598` separates them. Correctly stated at `:272-277` and minted as `docs/cascades/38-2026-09-08-dogfood-assembly/DG-AUDITKEY.json` (exists, verified). Not a defect in this droplet.

**SIZING TELEMETRY (re-derived, not a finding per DL-241)** — planner `DG-1b.json:42-47`: `test_loc 70`, prod 0. Actual `git show --stat 716da926`: 1 file, +165 / −14, prod_symbols 0, prod_loc 0, prod_files 0. Test-LOC drift ~2.2×; the excess is largely the eight new consts and the two new doc-heavy helpers.

**SUPPORTING, out of scope but relevant** — `crates/hylla-runtime/tests/compose_probe.rs:212,286` pre-exist and give the promoted-row mechanism a real positive/negative control pair (`engine_over_workflow_spawner_promotes_a_readable_audit_row` / `an_unroutable_agent_promotes_nothing_and_leaves_no_audit_row`). Both green above. The real promotion chain is VERIFIED at `crates/hylla-harness/src/workflow.rs:415-462` (transcript bytes read off disk → `xxh64` at `:430` → `promote_on_completion` at `:460`) and the event at `crates/hylla-workflow/src/engine.rs:1247`. That chain is genuine; it is simply not the ONLY way the row can appear.

**PROCESS** — no shell-I/O / `sed`-heredoc / auto-mode instruction was received in this session; nothing to refuse. No file was written or modified; git was read-only (`git log`, `git show`). No `grep --no-ignore` was used; all searches were `rg`.

---

VERDICT: **REFUTED** · node `DG-1b-build-qa-proof` · 1 BLOCKING, 1 MAJOR, 1 MINOR-known
recorded: nothing — brief forbids `docs/` writes and `node.py`; orchestrator lands it
evidence: verbatim gate output in my first report message (nextest `64 tests run: 64 passed, 0 skipped`, exit 0; doctests `1 passed` + `2 passed` incl. both `compile_fail`)

BLOCKING · `crates/hylla-runtime/src/lib.rs:192` + `crates/hylla-audit/src/lib.rs:443` + `crates/hylla-audit/src/model.rs:21-25` — assembly holds a public write-capable `AuditDb`; `RunMeta` is wholly caller-supplied; `validate_completed_promotion` (`hylla-audit/src/lib.rs:1038-1071`) passes on empty `tool_calls`; the digest is length-checked only (`production_compose.rs:366-371`). A stub that never reaches the spawner can forge the promoted row. Mutation named for the falsification lens; not executed by me (read-only).

MAJOR · false-guarantee prose asserting the refuted absolute: `production_compose.rs:5-7`, `:304`, `:309-311`; same claim in `DG-1b.json:9` and its comment at `:64`.

MINOR/known · per-run attribution rests on `assert_ne!` (`production_compose.rs:595-598`), already routed as `DG-AUDITKEY.json`.

PASS · acceptance clause 1's named round-2 stub is genuinely RED; clause 2 guard intact (all 14 deleted lines enumerated, zero carry `assert`); clause 3 isolation statement matches what the test shares.

Hook context concerns tree structure, not DG-1b's code; I acted on none of it. One item touches my grading: `DG` names `crates/hylla-runtime/tests/compose_probe.rs` with no owning droplet, and that unowned file holds the promoted-row positive/negative control pair (`compose_probe.rs:212,286`) that materially backs this oracle.

---

VERDICT: **REFUTED** · node `DG-1b-build-qa-proof` · 1 BLOCKING, 1 MAJOR, 1 MINOR-known
recorded: NOTHING — my brief forbids `docs/` writes and `node.py`; the orchestrator lands this.
evidence: pasted verbatim in my previous message (nextest 64/64, doctests 1+2 compile_fail).

Hook context is about the cascade tree's structure, not about DG-1b's code; I am read-only on `docs/` and did not act on it. One item in it intersects my grading and is worth the orchestrator's eye: `DG` names `crates/hylla-runtime/tests/compose_probe.rs` with no droplet scoped to it — that file holds the promoted-row positive/negative control pair (`compose_probe.rs:212,286`, both green in my run) that materially supports DG-1b's oracle, so an unowned file is carrying real evidence.

Headline for routing: acceptance clause 1's named round-2 stub is genuinely RED, clauses 2 and 3 both hold, but the droplet's structural claim is false — `RunComposition.audit` (`crates/hylla-runtime/src/lib.rs:192`) is a public write-capable handle and `AuditDb::promote` (`crates/hylla-audit/src/lib.rs:443`) takes a wholly caller-supplied `RunMeta`, so a stub that never reaches the spawner can forge the promoted row in ~15 lines. Mutation named for the falsification lens; I did not run it.