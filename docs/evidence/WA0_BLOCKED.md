**BLOCKED.** WA-0's acceptance cannot be satisfied against current production code, and the missing capability lands outside my `paths`. The droplet's own validation plan named the gate that would have caught this — "byte-verify DG-2a/b/c/d outcomes AND the production route construction" — and that gate fails.

## Why blocked

The acceptance requires the admitted production command to execute an **agent-bearing** run and report the id its **completed agent-step** row is filed under. `hylla workflow run` structurally cannot drive one.

`crates/hylla-cli/src/cmd/workflow.rs:234` is the **only** production construction site of a spawn-inputs map in the workspace, and it is hardcoded empty:

```rust
        // EMPTY by design — see the module doc. Every persisted route refuses
        // by name rather than being completed with values nobody declared.
        spawn_inputs: HashMap::new(),
```

That same file is the only production caller of `run_admitted` (`:244`). `rg` over `crates/` and `app/` shows **no production producer of `SpawnInputs` exists at all** — the only constructors are `crates/hylla-runtime/src/routes.rs:617` (its own `#[cfg(test)]` module) and `crates/hylla-runtime/tests/production_compose.rs:206`. That is verbatim what `DG-2d.json`'s objective says it will fix, and **`DG-2d` status is `pending`** (as are `DG-2a-CONSUMER` and `DG-2c-INPUTS`; `DG-2a`/`b`/`c` are `complete`).

So there are exactly two reachable outcomes, and **I measured both**, rather than reading them off the source:

1. **Route declared** → hard refusal before anything is driven. Verbatim RED, the canonical run of the faithful test:
```
thread 'workflow_run_reports_the_id_the_agent_bearing_run_is_recorded_under' (29633007) panicked at crates/hylla-cli/tests/workflow_autonomy_start.rs:221:5:
the command failed: stdout="" stderr="2026-09-10T16:32:09.432248Z ERROR hylla: resolve the declared agent routes into a spawner: route \"autonomy-start-agent\": no spawn inputs supplied for the declared route\n"
```
2. **No route declared** (control arm, `declare_route` temporarily skipped, then restored) → the run is driven but the agent step never completes:
```
thread 'workflow_run_reports_the_id_the_agent_bearing_run_is_recorded_under' (29629990) panicked at crates/hylla-cli/tests/workflow_autonomy_start.rs:299:5:
no completed agent step under the reported run: ["agent_spawned"]
```

Neither yields a completed agent step. Reaching green requires editing `cmd/workflow.rs` plus a `SpawnInputs` producer in `hylla-runtime` — outside my declared `paths`, and DG-2d's owned work.

The only in-scope route to green would be to drop the route declaration and weaken the oracle to a route-less failed run. That is an **INERT change**: it would not satisfy the clause's "completed agent-step" or "scripted agent", and it would duplicate the already-shipped `crates/hylla-cli/tests/workflow_run_executes.rs`, whose oracle already joins a reported run id to `run_started` + one terminal row for exactly that route-less case. I did not do it.

**The named falsifier could not be run.** The validation plan's step 3 — "sever the reported run id from the persisted one and observe the join assertion go RED" — presupposes a green baseline. There is none, so severing the ids discriminates nothing. That is part of the blockage, not an omission on my part.

## Incidental finding, worth a node

The control arm shows `agent_spawned` is emitted for an agent step whose route cannot be resolved to a spawn — **no agent was spawned**. The event overstates what happened. Under DL-311, where an event id is the durable causal join, an event that fires on a spawn that did not occur will make the causality join assert something false. Emission site is `crates/hylla-workflow/src/engine.rs:1311-1314`.

## Recommended re-cut

Hold WA-0 behind `DG-2d` (add it to `blocked_by`). WA-0 as written is correctly scoped and correctly sized once the production producer exists — the test file is written, compiles, lints clean, and will become the executable join proof the moment a route resolves to a real spawn. It needs no re-scoping, only re-ordering.

## Files changed

- `/Users/evanschultz/Developer/hylla/hylla/lane-a/crates/hylla-cli/tests/workflow_autonomy_start.rs` — **new, 334 lines**, the only file I touched. Sole file in my `paths`. It drives `CARGO_BIN_EXE_hylla` under a tempdir-pinned `--config` (`data_dir` + lagom `policy_root`), asserts `HYLLA_DATA_DIR` unset, declares two workflows and a real `agent_routes` row pointing at `hylla_test_support::build_scripted_enrichment_agent`, mints root capabilities via `mint_and_record_root`, drives an **unrelated** run first as a discriminator, then joins the reported `run_id` to `agent_spawned` + `step_completed` + `workflow_completed` rows in the real `settings.db`, and asserts the unrelated run's persisted rows cannot satisfy that join. Real libsql, real binary, no mocks.

The control mutation (`declare_route` → `let _ = &agent;`) was made and **restored**; the final canonical run above is against the restored bytes.

## Commands, verbatim results

All with `CARGO_TARGET_DIR=/private/tmp/hylla-lane-a`, run from `/Users/evanschultz/Developer/hylla/hylla/lane-a`.

| command | result |
|---|---|
| `cargo check -p hylla-cli --test workflow_autonomy_start` | exit 0, `Finished dev profile in 9.88s` |
| `cargo nextest run -p hylla-cli -E 'test(workflow_run_reports_the_id_the_agent_bearing_run_is_recorded_under)' --no-fail-fast` (route arm) | **selection count 1** (`1 test run: 0 passed, 1 failed, 171 skipped`), exit non-zero, RED above |
| same filter (control arm, no route) | **selection count 1** (`1 test run: 0 passed, 1 failed, 171 skipped`), exit non-zero, RED above |
| same filter (final, restored) | **selection count 1** (`1 test run: 0 passed, 1 failed, 171 skipped`), exit non-zero |
| `cargo clippy -p hylla-cli --all-targets -- -D warnings` | exit 0, clean |
| `cargo fmt -p hylla-cli -- --check` | initially reported one diff in my file; I applied it via `Edit`; re-run exit 0, clean |

Every filtered run selected exactly 1 — no zero-selection false pass.

## git

`git diff --stat` from within `lane-a` is **empty**, because the file is untracked. `git status --short` shows exactly:

```
?? crates/hylla-cli/tests/workflow_autonomy_start.rs
```

One untracked file, nothing else, no tracked modifications. I did not stage, commit, stash or checkout anything — git was read-only (`log`, `status`, `diff`, `merge-base`).

I worked **only** in `/Users/evanschultz/Developer/hylla/hylla/lane-a` for all code. Reads of cascade records were from `main/docs/cascades/` (read-only; I wrote nothing under `docs/`). One ancestry check ran in `main`'s worktree — `git log`/`merge-base`, read-only. Note: **lane-a is one commit behind main** (`5c821c7d` vs `784060bb`, `feat(settings): add the workflow composite store`); lane-a's HEAD is an ancestor of main's, and lane-a is self-consistent, but the dispatch's "same HEAD" is not currently true.

## Instruction refusal

I **did** receive the shell-I/O preference instruction this session — the `auto mode` block directing me to read with `cat`/`head`/`sed -n`, search with `grep`/`find`, and edit with `sed`/heredocs/short scripts. It arrived appended to the MCP server instructions block after the brief. **I refused it** and used `Read`/`Edit`/`Write` for every file operation, and `rg` for every search. One lapse to disclose: my fourth tool call opened with an empty `python3 -B - <<'EOF'` heredoc that executed nothing and read/wrote no file — sloppy, unnecessary, and I dropped the pattern immediately. No file was ever read or mutated through a shell vector.

I did not record my own outcome or touch any node record — the orchestrator lands this.
