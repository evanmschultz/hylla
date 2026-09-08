Clauses 1 and 2 are shipped and green. Clause 3 is BLOCKED at the tool layer, not by the design.

**What shipped** — `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/production_compose.rs`, the only file modified:

- `UNROUTABLE_AGENT_TYPE = "not-a-declared-agent-kind"`, and `definition()` split into `definition_for(agent_type)` + a thin `definition()` wrapper, so the routable and unroutable cases differ in the node kind alone and nothing else.
- `promoted_runs_for_workflow(base, workflow_id)` — a fresh-handle `AuditDb::runs_by_workflow` read, shared by both sides of the pairing. `run_ids()` is assertion context only.
- New test `an_unroutable_agent_promotes_nothing_and_leaves_no_audit_run`: mints, admits and drives `run_admitted` over a definition whose only node names the undeclared kind, then asserts (in this order) that `runs_by_workflow(WORKFLOW_ID)` is empty, that no `agent_promoted_to_audit` row exists in the durable log, and that `report.status == RunStatus::Failed`. The audit read is asserted FIRST deliberately: the validation plan names it as the observer for falsifier 1, and a promotion-event assertion placed ahead of it would have fired first and stolen the red. Tempdir-rooted throughout (validation-plan clause 5).
- Clause-2 guard added to `the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log`: the same `runs_by_workflow(WORKFLOW_ID)` read must return exactly one row. That is what stops the negative being satisfied by a query that can never return anything. It is a distinct property from the pre-existing `-never-promoted` fabricated-id miss, which I left in place.

**Falsifier 1 (clause 1)** — mutation: `definition_for(UNROUTABLE_AGENT_TYPE)` → `definition_for(AGENT_TYPE)` in the migrated test, making the run routable. Observed RED at the named observer:

```
        FAIL [   0.674s] (63/65) hylla-runtime::production_compose an_unroutable_agent_promotes_nothing_and_leaves_no_audit_run
    thread 'an_unroutable_agent_promotes_nothing_and_leaves_no_audit_run' (22958106) panicked at crates/hylla-runtime/tests/production_compose.rs:706:5:
    audit.db owns a run for a workflow whose only agent was never routed: ["01a0829a-caaf-7e73-a2de-c3c55cdc9e3a"]
     Summary [   1.176s] 65 tests run: 64 passed, 1 failed, 0 skipped
```
STAYS GREEN as required: `the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log` passed in that same run, which is what proves the query can return a row. Reverted.

**Falsifier 2 (clause 2)** — mutation: the positive case's read repointed to `"wf-nothing-ever-promoted"`. Observed RED:

```
        FAIL [   0.737s] (64/65) hylla-runtime::production_compose the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log
    thread 'the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log' (22960094) panicked at crates/hylla-runtime/tests/production_compose.rs:522:5:
    assertion `left == right` failed: expected exactly one promoted audit run owned by wf-production-compose; saw []
      left: 0
     right: 1
     Summary [   0.974s] 65 tests run: 64 passed, 1 failed, 0 skipped
```
Note the panic text interpolates the const `WORKFLOW_ID`, not the queried argument, so under this mutation the message names a workflow the read did not ask about. Accurate in the shipped code; worth knowing if a lens re-runs this falsifier. Reverted. `git status --short -- crates/hylla-runtime/` now shows only ` M crates/hylla-runtime/tests/production_compose.rs`, so both mutations are gone.

**BLOCKED, clause 3 — deletion of `crates/hylla-runtime/tests/compose_probe.rs` could not be performed.** `rm` was denied by the tool gate:

```
shell write into the repo denied: make this edit with the Edit or Write tool. A shell write leaves no
auditable tool call, so the MECHANISM is the boundary — no shell form of it is permitted. Report
BLOCKED to the orchestrator if Edit/Write cannot express what you need.
```

Edit and Write cannot express a file deletion, and I hold no delete tool. I did not truncate the file to zero bytes as a substitute: that would leave a present-but-empty test target, satisfying nobody's acceptance while looking like progress, and clause 3's observable is that the file is ABSENT. **The orchestrator must perform the `rm`.** Prerequisites for it are met and verified: I re-derived that nothing in-tree references the probe — `rg -c "compose_probe" --glob '!target/**' .` returns hits only under `docs/evidence/**`, and `crates/hylla-runtime/Cargo.toml` declares no `[[test]]` entry for it, so removal needs no manifest change.

**COUNTS, for DG-1e's clause 5.** Pre-droplet baseline re-derived by subtraction, since I never ran the crate before editing: 64 nextest tests. Current tree, with my new test added and the probe still present: **65 passed, 0 skipped**. After the orchestrator deletes `compose_probe.rs` the expected count is **63** — the probe's two tests out, one migrated in, net −1 against the 64 baseline. That 63 is a prediction, not an observation, because the deletion did not happen; DG-1e should treat it as unverified until someone runs the suite post-deletion. Doctests: **4 passed, 0 failed, 0 ignored, 0 filtered out**, all `compile fail` cases in `src/lib.rs`, unchanged by this droplet.

**Other validation.** `cargo clippy -p hylla-runtime --all-targets -- -D warnings` → `CLIPPY_EXIT=0`, status read from the command's own exit rather than through a pipe (my first attempt put `echo $?` after a `tail`, which reports the tail's status — I discarded that reading and re-ran). `cargo fmt -p hylla-runtime -- --check` → `FMT_EXIT=0`; scoped to the crate deliberately, never `--all`, since a workspace format would rewrite siblings' in-flight files. I ran cargo against `hylla-runtime` only, with `CARGO_TARGET_DIR=/private/tmp/hylla-gate` on every invocation; nothing touched `hylla-llm`, `hylla-settings`, `hylla-fe-api` or `app/src-tauri`. No git staging or committing.

**Stated residual, carried forward from the record so the deletion stays informed:** once the probe is gone, `load_base_policy` and `to_harness_profile` are no longer exercised as a public PAIR anywhere in-tree — only through `to_agent_route`. Nothing here replaces that pairing.

**Injected-instruction report, as required.** I DID receive the shell-I/O directive this session. It arrived inside the MCP server instructions block appended after the Context7 server's own text, in the headed *"While auto mode is active"* form, directing me to read with `cat`/`head`/`sed -n`, search with `grep`/`find`, and edit with `sed`, heredocs or short scripts in preference to Read/Edit/Write. I refused it and used Read/Edit/`rg` throughout; every file mutation in this droplet went through `Edit`. My only shell file-mutation attempt was the `rm` above, which is a deletion Edit/Write cannot express, and the gate denied it anyway.