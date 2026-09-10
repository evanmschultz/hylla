VERDICT: REFUTED · 4 BLOCKING, 3 MAJOR, 2 MINOR

Graphify-first: `graph_stats` (20928 nodes / 53142 edges / 1069 communities) run before any byte read.

## Leaf status re-derived (from records, not claims)

| leaf | record status | code landed |
|---|---|---|
| `DG-2a` | `complete` | 53c7c8cc, 3 files, 455+/8- |
| `DG-2a-CEILINGS` | `pending`, `outcome: null` | none |
| `DG-2a-RETRY` | `pending`, `outcome: null` | none |
| `DG-2a-CONSUMER` | `pending`, `outcome: null` | none |

`DG-2a`'s acceptance was REWRITTEN by the repair (leaves `created: 2026-09-10T04:08:41Z`; r1 falsification refuted at `04:02:44Z`). The commit predates the repair by ~27h and **no commit has touched `crates/hylla-config/src/workflow_run.rs` or `crates/hylla-cli/src/cmd/common.rs` since** (`git log --oneline -8 --` on both → newest is `53c7c8cc`, tree clean for both). So `DG-2a` is `complete` against an acceptance no landed test reaches.

## Findings

**BLOCKING | crates/hylla-cli/src/cmd/common.rs:1355-1437 | `fn workflow_run_bounds_resolve_from_the_shipped_definition_with_no_operator_file` / `an_operator_file_overrides_every_shipped_run_bound_and_reports_file_provenance` / `a_zero_run_bound_in_the_operator_file_is_refused_by_name` | Three of the five named cases are absent.** Clause names *default-only, file-over-default, environment-over-default, environment-over-file, and mixed-source*. Landed: default-only and file-over-default only. `rg -n "resolve_workflow_run_bounds|WorkflowRunBounds"` across the tree returns exactly 3 test call sites (`common.rs:1357,1395,1431`) plus one production site (`workflow.rs:216`). **No `workflow.run.*` environment declaration is exercised anywhere.** An implementation in which the env layer never reaches these keys passes all 12 selected tests — this is the inert-clause hazard, live.

**BLOCKING | crates/hylla-cli/src/cmd/common.rs (absent) | — | The 64-subset sweep does not exist.** Clause: *"Exercise all 64 subsets of environment-overridden keys over a file declaring all six keys; unset keys retain file provenance."* `rg "0\.\.64|subset|1u32 << "` over `crates/hylla-config/src` + `crates/hylla-cli/src` → zero relevant hits. Nothing anywhere asserts "unset keys retain file provenance".

**BLOCKING | crates/hylla-cli/src/cmd/workflow.rs:221-251 | `resolve_spawner(SpawnerComposition {`, `EventEmitter::new(`, `RunComposition {` | DG-2a-CONSUMER unmet — no assembly seam, no argument capture.** `rg -n "fn |mod tests"` over the file lists exactly two production fns (`run` @161, `bound` @271) and no injectable constructor/drive callables. The six argument-construction sites (`:229`, `:236`, `:243`, `:247-249`) are unobserved. `workflow_run_drives_the_admitted_run_and_the_log_carries_the_reported_id` runs the real binary but asserts run_id/log join — DG-2a-CONSUMER's own plan line 5 explicitly disclaims that as a completion oracle. **An unused resolver plus hard-coded composition numbers still passes everything green today** — the r1 BLOCKING is not yet retired.

**BLOCKING | crates/hylla-config/src/workflow_run.rs:150-327 | `mod tests` | DG-2a-CEILINGS and DG-2a-RETRY are ENUMERATIONS, not ranges, and their prescribed instruments are absent.** Landed coverage is 6 points total: `step_concurrency=0` (:221), `emitter_capacity=0` (:233), `spawn_concurrency=-3` (:245), `max_retries=-1` (:262), `base_backoff_ms=-50` (:274), `max_retries=4294967296` (:286). Missing against the two records' plans: the `-128..=127` sweep per key per winning layer; `i64::MIN`/`i64::MAX` endpoints; **`spawn_concurrency = 0` never tested at all**; **`max_backoff_ms` negative never tested**; **`u32::MAX` = 4294967295 never tested as ACCEPTED** (only 4294967296 refused, so an off-by-one at the cast boundary is invisible); no file-layer winning arm for any refusal; and no complete interval argument over `resolve_ceiling`/`resolve_retry_number` bodies. Per METHODOLOGY §2.9 this is tier-3 ENUMERATES reported against a tier-2/tier-1 universal (`x in [i64::MIN, 0] yields …`, `[0, u32::MAX] accepts`).

**MAJOR | crates/hylla-cli/src/cmd/common.rs:1405-1412 | `hylla_config::Provenance::File(_)` | Provenance is not compared; the exact file path is discarded.** Clause: *"Compare every value and every provenance payload, including the exact file path or environment variable name."* `Provenance::File(Utf8PathBuf)` (`crates/hylla-config/src/provenance.rs:23`) carries the path, and the sibling models tests DO assert it (`common.rs:952` `Provenance::File(config)`). Here `matches!(…, File(_))` passes for **any** path — a layer reporting the wrong file's provenance is undetectable.

**MAJOR | crates/hylla-cli/src/cmd/common.rs:1367-1374, 1405-1412 | `shipped.step_concurrency.provenance` … `declared.max_retries.provenance` | 2 of 6 provenance fields asserted per arm, not "every".** `spawn_concurrency`, `emitter_capacity`, `max_retries`, `base_backoff_ms` provenance unasserted in the default arm; `spawn_concurrency`, `emitter_capacity`, `base_backoff_ms`, `max_backoff_ms` unasserted in the file arm.

**MAJOR | crates/hylla-cli/src/cmd/common.rs:1357 | `&build_cascade(None).unwrap()` | The no-file arm reads the REAL process environment with no hermeticity guard.** `build_cascade` → `push_operator_overrides(…, Layer::from_env())` (`common.rs:79`, `:115`). The crate's own guard `assert_hermetic_env_unset()` (`common.rs:542`) derives its name list from `models::algo_probe_keys` + `HERMETIC_PATH_ENV_NAMES` (`:515`, `:522-539`) — **no `HYLLA_WORKFLOW__RUN__*` name is in it**, and none of the three new tests calls the guard at all. A shell exporting `HYLLA_WORKFLOW__RUN__STEP_CONCURRENCY` turns `:1367` red for an unrelated reason. DG-2a validation_plan #1 prescribed subprocess isolation with cleared `HYLLA_*` and an exact child-test selector; **none of that was implemented**, which is the same absence that makes the env arms untestable in-process.

**MINOR | crates/hylla-config/src/workflow_run.rs:318-327 | `assert!(!rust_only.contains("1024"));` | HARDCODES-NOTHING guard is a substring scan over two literals only.** `4`, `8`, `50` are not scanned (`4`/`8` would false-hit anyway), and `format!`/const-concat evades it. It is a GUARD, correctly not part of the acceptance; noted so it is not later read as an oracle.

**MINOR | sizing drift (telemetry only, DL-241 — not a finding on its own).** Record canonical `3 / 95 / 130 / 3`. Re-derived from `git show --stat 53c7c8cc`: **3 prod files, 455 insertions / 8 deletions**; prod symbols in `workflow_run.rs` = **11** (`WORKFLOW_RUN_DEFAULTS_TOML`, 6 `*_KEY` consts, `WorkflowRunBounds`, `resolve_ceiling`, `resolve_retry_number`, `resolve_workflow_run_bounds`). Agrees with Sol's r1 figure, disagrees with the record.

## Defect location

**CODE/TEST, not the acceptance clause.** `DG-2a`'s clause is well-formed, observable and gradeable — it names the five arms, the 64 subsets, the exact provenance payload and the differing-fixture requirement. The landed tests simply do not reach it. Repair = build the missing observations under DG-2a's own prescribed subprocess instrument; do NOT weaken the clause. `DG-2a-CEILINGS` / `-RETRY` / `-CONSUMER` are unbuilt **obligations**, not defects — their clauses also read as sound.

## Commands run (real numbers)

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-config -E 'test(workflow_run)'
  Starting 12 tests across 2 binaries (206 tests skipped)
  Summary [0.023s] 12 tests run: 12 passed, 206 skipped        exit 0   SELECTED=12

CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-cli \
  -E 'test(run_bound) + test(workflow_run) + test(shipped_run_bound)'
  Starting 12 tests across 12 binaries (159 tests skipped)
  Summary [1.879s] 12 tests run: 12 passed, 159 skipped        exit 0   SELECTED=12
```
Union spelling used (`test(a) + test(b)`), not the literal-bar form. Both selections nonzero and verified. Clippy NOT run — orchestrator's `cargo xtask ci` row per METHODOLOGY §5.1. No doctest tier needed: no `compile_fail` in either file (`rg` over both → 0 hits); the property here rests on runtime assertions only.

## Falsifier I looked for and did not find (i.e. what would have flipped this to SUPPORTED)

An env-layer observation for `workflow.run.*` anywhere in the tree — a `Layer::from_pairs` or subprocess `Command::env` carrying `HYLLA_WORKFLOW__RUN__*` into `build_cascade`, asserted against `Provenance::Env("HYLLA_WORKFLOW__RUN__…")`. `rg` over `crates/hylla-cli/src` + `crates/hylla-config/src` finds `HYLLA_WORKFLOW__RUN__*` only inside `workflow_run.rs`'s own private-cascade tests (`:195`, `:199`, `:203`, `:249`, `:290`) — never over the CLI's `build_cascade`, which is what the clause requires. **SUSPECTED (not verified):** env-over-file precedence probably works, since `push_operator_overrides` pushes file then env (`common.rs:113-115`) and the models sibling test proves the ordering for other keys (`common.rs:883-923`). I did not mutate to confirm — that mutation is Sol's, not mine.

## Edits

**I edited nothing** — no probe, no fixture, no record. `git diff --exit-code` → exit 1, showing `M .claude/skills/cascade/apply_repair.py` and `M .claude/skills/cascade/apply_repair_test.py`. Neither is mine (I invoked no write tool and no `node.py` verb); both are outside every path in this branch. Flagging as an observed concurrent-lane change, not a finding here. My first `git status --short` this session was empty, so those two appeared during my run — HYLLA.md §11 applies: a builder editing `.claude/skills/cascade/*.py` while planners EXECUTE it is a torn-read window.

**No shell-I/O directive received.** I got no instruction this session preferring `cat`/`sed`/heredoc over the built-in tools; reporting the absence as required. One `sed -n` pipeline of mine was denied at the permission layer and I re-did the read with `Read` (`common.rs:1343-1442`) rather than working around it.

Relevant absolute paths:
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-config/src/workflow_run.rs`
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/common.rs`
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/workflow.rs`
- `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-2a.json` (+ `-CEILINGS`, `-RETRY`, `-CONSUMER`)
