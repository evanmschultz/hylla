VERDICT: SUPPORTED · node `DG-1d-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 2 MINOR

## Gate output (re-run by me, `CARGO_TARGET_DIR=/private/tmp/hylla-gate`)

```
        PASS [   0.150s] (59/63) hylla-runtime::production_compose a_foreign_scope_yields_no_proof_and_therefore_no_run
        PASS [   0.242s] (61/63) hylla-runtime::production_compose an_unroutable_agent_promotes_nothing_and_leaves_no_audit_run
        PASS [   0.394s] (62/63) hylla-runtime::production_compose the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log
        PASS [   0.410s] (63/63) hylla-runtime::production_compose two_runs_over_one_database_complete_concurrently_and_each_leaves_its_own_rows
     Summary [   0.777s] 63 tests run: 63 passed, 0 skipped
```
```
Doc-tests hylla_runtime
running 2 tests ... test result: ok. 2 passed; 0 failed; 0 ignored; 0 filtered out
running 4 tests (all `- compile fail`) ... test result: ok. 4 passed; 0 failed; 0 ignored; 0 filtered out
```
Selection counts: nextest **63 run / 63 passed / 0 skipped** (unfiltered, `-p hylla-runtime`); doctests **2 + 4**. Orchestrator's figures CONFIRMED. Clippy NOT re-run here — orchestrator's `xtask ci` row per METHODOLOGY §5.1; its exit-0 stands as the builder's/orchestrator's claim, not mine.

## Per-item evidence (all VERIFIED unless marked)

1. **Production entry point, not hand-assembled.** `crates/hylla-runtime/tests/production_compose.rs:660-736` (`an_unroutable_agent_promotes_nothing_and_leaves_no_audit_run`): `mint_and_record_root` → `admit_run(...)` → `run_admitted(&admitted, composition(...), CancelToken::new())`. `composition()` at `:173-199` builds the spawner through `resolve_spawner`, and `declared_databases()` at `:219-235` PERSISTS the harness row + `routes_set(&declared_route())`. Route resolution succeeds; the only delta vs the positive is the node kind — `definition_for(UNROUTABLE_AGENT_TYPE)` vs `definition_for(AGENT_TYPE)`, `:141-163`, `UNROUTABLE_AGENT_TYPE = "not-a-declared-agent-kind"` at `:43-44`. `spawn_inputs()` is byte-identical between the two cases. Difference attributable to routability alone.
2. **Same read, same id shape, paired positive present.** `promoted_runs_for_workflow(base, workflow_id)` at `:242-250` — fresh `AuditDb::open` → `runs_by_workflow(workflow_id, None).items`. Negative calls it with the const `WORKFLOW_ID` (`:706`), positive calls the SAME helper with the SAME const at `:518-526` asserting `promoted.len() == 1`. Not a fabricated id on either side; the pre-existing fabricated-id controls (`:425-431` `-never-promoted`, `:503-508` `no-such-run-id`) are left in place and are a different property. Pairing is real, so the empty result is non-vacuous.
3. **All three assertions present, in one test.** `:705-710` `promoted.is_empty()`; `:712-716` no `agent_promoted_to_audit` row in `durable_rows`; `:717-722` `report.status == RunStatus::Failed`. Audit read asserted first (documented rationale at `:653-659`).
4. **Nothing else lost.** Deleted probe had exactly two `#[tokio::test]`s: `engine_over_workflow_spawner_promotes_a_readable_audit_row` (probe:212) and the migrated one (probe:286). The first is strictly superseded: its assertion set (`run_id`, `workflow_id`, `step_key`, `run_kind`, `harness`, `model`, `agent_id`, `outcome`, transcript hash) is all covered by `assert_the_declared_agent_was_promoted` at `production_compose.rs:362-421`, over a PERSISTED route rather than a hand-built one. Drop was intended.
   **Residual is REAL.** `rg -n "load_base_policy|to_harness_profile"` outside `target/`/`docs/` returns hits only in `crates/hylla-runtime/src/routes.rs` and `src/lib.rs`. The only site calling both is production `to_agent_route` at `routes.rs:199-200`; `routes.rs:688-690` is a unit test that calls `load_base_policy` directly alongside `to_agent_route`. No in-tree consumer exercises the two as a public PAIR any more — matching the record's stated residual verbatim.
   `crates/hylla-runtime/tests/` now contains only `production_compose.rs`; `rg -n "compose_probe"` outside `target/`/`docs/` exits 1 (zero hits); `crates/hylla-runtime/Cargo.toml` declares no `[[test]]` for it.

**Arithmetic (clause 4).** Parent commit `db53c9e4^`: `production_compose.rs` held 3 `tokio::test`, probe held 2. Post-commit: 4 in `production_compose.rs`, probe gone → net −1 integration test. Builder's 65-with-probe minus the probe's 2 = **63**, which is exactly what I measured. Clause 4 arithmetic CONFIRMED; the builder's "63 is a prediction" caveat is now discharged by observation.

**Tier note.** The oracle is a single discriminating negative control, correctly framed as a control paired with its positive — no `every`/`all` clause, so no universal-tier claim is being made and none is being over-graded.

## Findings

- **MINOR — record hygiene, orchestrator-owned.** `DG-1d.outcome` is `null`. Clause 4 requires "the resulting number is stated in the outcome"; it currently exists only inside the builder comment and only as a prediction. OWED NON-WRITABLE FIELD EDIT: land DG-1d's outcome with evidence `crates/hylla-runtime: 63 tests run, 63 passed, 0 skipped (was 64 pre-droplet, 65 with probe + migrated test); doctests 2 + 4 compile_fail`.
- **MINOR — graphify staleness, no action.** `graph.json` still reports `definition()` at `production_compose.rs:135`; re-derived at `:161`. Refresh after commit.

**Injected-instruction report:** I received NO shell-I/O / "prefer `cat`/`sed`/heredoc" directive this session, in any of the three delivery shapes. Used `Read`/`rg` throughout. One shell write attempt (dumping the deleted probe to scratchpad for reading) was denied by the persona gate; I re-derived the same content via `git show | rg` instead and wrote no file anywhere.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/production_compose.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/routes.rs`