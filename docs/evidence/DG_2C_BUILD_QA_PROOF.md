## VERDICT: REFUTED · node `DG-2c-build-qa-proof` · 3 BLOCKING, 3 MAJOR, 2 MINOR

Graphify-first: `graph_stats` (20928 nodes / 53142 edges / 1069 communities). Read-only throughout. **I edited nothing** — `git status --short` = 1 line, `?? docs/evidence/ANCHOR_SWEEP.md`, untracked and not mine; `crates/` clean, tree == HEAD.
**No shell-I/O-preference instruction was received this session.** All file reads via Read; searches via `rg`.

### Commands, with real selection counts

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-cli
  Summary [16.564s] 170 tests run: 170 passed, 1 skipped        ← UNFILTERED, selection 170
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --workspace --all-targets --all-features
  Finished `dev` profile ... in 0.47s   (devserver bin present: /private/tmp/hylla-gate/debug/devserver)
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime
  4 passed (AdmittedRun line 123 compile-fail, line 134 compile-fail, RunComposition 297/305) + 2 passed
```
Baseline is GREEN. Green is not the question — the repaired contracts are.

### The structural fact that decides this

`DG-2c` outcome `ts=2026-09-09T16:19:00Z` (landed `a906b459`). The five prerequisite droplets were `created: 2026-09-10T04:08:40Z` — **after** the build. All five are `"status": "pending"`, `"outcome": null`. Last code commit is `a906b459`; nothing has landed since. So five of six owners have **zero build, zero test count, zero mutation evidence**, and `DG-2c`'s own acceptance was repaired to a contract its code never targeted. My acceptance requires all six SUPPORTED.

**Defect location: CODE (work not performed), not the clauses.** The six clauses are well-formed, testable, and each names a real observable. Do not soften them.

### Findings

`BLOCKING | docs/cascades/38-2026-09-08-dogfood-assembly/DG-2c-ADMISSION.json:11 | "status": "pending" | Same at DG-2c-INPUTS.json:11, DG-2c-SEED.json:11, DG-2c-SECRET-ERROR.json:11, DG-2c-SECRET-OUTPUT.json:11, all outcome:null. Five of the six owners have no build, so "actual selected test count, passing baseline, reachable discriminating mutation" cannot exist for them. Overall support is unreachable.`

`BLOCKING | crates/hylla-cli/tests/workflow_run_executes.rs:250 | assert!(names.contains(&"run_started"), | DG-2c's repaired ORACLE requires "exactly one run_started whose payload.content_hash equals the hash computed from the fixture definition before invocation" and "agent_spawned events to name the fixture step and exact agent_type". rg over the whole file for content_hash|agent_spawned|payload returns ZERO hits (exit 1). Neither clause has any instrumentation; the test reads only row NAMES. hylla-workflow does emit content_hash (2337 bytes of hits under crates/hylla-workflow/src), so the field exists and is simply unasserted.`

`BLOCKING | crates/hylla-cli/tests/workflow_run_executes.rs:244 | let expected_terminal = terminal_event_for(status); | status comes from the report at :241-243. The clause says "require exactly one terminal event, specifically run_failed, and report status failed. Derive expected identity and payload values from the fixture and grant, NEVER from the report or observed events." The assertion at :259 compares the log against a value read out of the report, so a handler reporting status:"completed" while writing workflow_completed passes. A WRONG implementation satisfies this test — exactly the inert-clause shape.`

`MAJOR | crates/hylla-cli/tests/workflow_run_executes.rs:185 | fn terminal_event_for(status: &str) -> &'static str { | Its docstring at :182-184 claims "Exhaustive and wildcard-free: a disposition added upstream must fail to compile here". FALSE. It matches on &str, not RunStatus, and carries a catch-all `other => panic!` at :190. A new RunStatus variant compiles clean and is caught only at runtime, only if that arm executes. False-guarantee docstring stops the search.`

`MAJOR | crates/hylla-cli/tests/workflow_run_executes.rs:338 | assert!(stderr.contains(UNSUPPLIED_ROUTE), | DG-2c-INPUTS requires "RuntimeError::MissingSpawnInputs with agent_type exactly equal to the persisted key" via an in-module downcast. rg 'MissingSpawnInputs|RuntimeError' over crates/hylla-cli returns the string ONLY at src/cmd/workflow.rs:127, inside a docstring — never in an assertion. Coverage is substring-on-stderr, which a longer neighbouring key also satisfies, and which cannot see the agent_type FIELD at all. No in-module handler fixture exists.`

`MAJOR | crates/hylla-cli/tests/workflow_run_executes.rs:116 | "--json", | DG-2c-SECRET-OUTPUT requires four real-binary fixtures "each in JSON and human report mode", with the transcript covering "every workflow-event row in the sandbox after exit, without run-id filtering or a row limit", scanned recursively over JSON payload keys and values. Landed: three arms, JSON-only (this is the sole --json site, so no human-mode arm exists); the token scan at :277 and :350 and :399 covers STREAMS ONLY, no event row is ever scanned; and events_for filters by run_id at :175 (`Some(run_id)`), which the clause forbids by name. Two of four fixtures absent.`

`MINOR | crates/hylla-cli/src/cmd/workflow.rs:456 | fn rendered_chain(err: &anyhow::Error) -> String { | The RENDERING half of DG-2c-SECRET-ERROR is met (Display, alt-Display, Debug, alt-Debug, then Error::chain exhausted at :459-461). The FIXTURE half is not: the clause names three — unminted capability, minted capability with NO stored definition, minted capability with one route lacking spawn inputs. Only the first is scanned (:542-553). The envelope-mismatch test at :578 is a different fixture and never calls rendered_chain. 1 of 3.`

`MINOR | crates/hylla-cli/src/cmd/mod.rs:330 | assert_eq!(args.hook_seed, 42); | DG-2c-SEED conjunct 1 IS met (Cli::try_parse_from without --hook-seed -> MissingRequiredArgument, mod.rs:386-403). Conjunct 2 is not: "argv explicitly supplying 0 and u64::MAX parses with the supplied seed unchanged". Only 42 is asserted unchanged; `0` appears only as filler in argv whose tests expect_err; `rg 'u64::MAX' crates/hylla-cli/` returns zero hits. The seed is a u64 with no value_parser range, so the upper boundary is untested.`

### Per-owner results (the acceptance's six)

| owner | result | selected tests | mutation evidence |
|---|---|---|---|
| DG-2c | **refuted** | 170 (unfiltered, green) | none run; content_hash/agent_spawned mutations unreachable — no assertion to break |
| DG-2c-ADMISSION | **unproven** (oracle text appears satisfied by landed bytes: ordering observable at tests:375/391, typed `AdmissionError::NotAdmitted` at workflow.rs:534-540, missing/empty capability parser refusals at workflow.rs:368/390, minted control at tests:403-414) — **SUSPECTED, not VERIFIED**: no build node ran, no mutation executed, and DL-291 forbids me mutating. Route the two declared mutations to Sol. |
| DG-2c-INPUTS | **refuted** | — | typed downcast absent |
| DG-2c-SEED | **refuted** (1 of 2 conjuncts) | — | — |
| DG-2c-SECRET-ERROR | **refuted** (1 of 3 fixtures) | — | — |
| DG-2c-SECRET-OUTPUT | **refuted** | — | — |

### What I confirmed GOOD (so it is not re-litigated)

- **DL-283 holds at the UNCONSTRUCTIBLE tier**, and the doctests prove it: `AdmittedRun` (`crates/hylla-runtime/src/lib.rs:142-149`) has private fields, `admit_run` at `:200-209` is its only mint, and both forging routes are `compile_fail` doctests that PASS under `cargo test --doc` — invisible to nextest, so I ran it. `run_admitted` at `:357` takes `&AdmittedRun`.
- **DL-286 holds**: `rg 'hylla-mcp' crates/hylla-runtime/Cargo.toml` → rc=1, no edge.
- Admission genuinely precedes the settings open in production: `workflow.rs:176` `admit(...)` then `:192` `common::open_settings_db`.
- Validation-plan item 4 satisfied: `--all-features` does build the feature-gated devserver (`crates/hylla-fe-api/Cargo.toml:53-54` `required-features = ["devserver"]`; artifact `/private/tmp/hylla-gate/debug/devserver` present).

### Sizing re-derived from the real diff (`git show --numstat a906b459`) — telemetry, not a finding

| | planner/canonical | measured |
|---|---|---|
| prod_files | 3 | **4** (capability.rs, mod.rs, workflow.rs, report.rs) |
| src-file added LOC | 95 | **327** (7+38+213+69), a substantial share inside `#[cfg(test)] mod tests` |
| test_loc | 130 | **415** (new integration file) + inline additions |
| prod_symbols | 3 | 3 (`WorkflowArgs`, `WorkflowRunReport`, `run` — plus helper `bound`) |

### For the record — the observation that would have made me say SUPPORTED and did not appear

A `content_hash` comparison computed from `declared()` **before** `run_workflow`, joined to a `run_started` row's parsed `payload`, plus an `agent_spawned` row asserted against `"only"`/`AGENT_TYPE`, plus a terminal assertion pinned to the literal `"run_failed"` rather than `terminal_event_for(status)`. `rg content_hash|agent_spawned|payload` over `crates/hylla-cli/tests/workflow_run_executes.rs` exits 1 — zero hits.

### Owed non-writable field edits (orchestrator applies)

1. `DG-2c-build-qa-proof` → `--verdict refuted --status failed`.
2. `DG-2c` status is `complete` with `verdict: supported` against a contract repaired afterwards. It is terminal and unrepairable — per DL-292 that is audit-then-supersede, not an edit. A successor droplet owning the content_hash / agent_spawned / literal-`run_failed` instrumentation is needed; the five pending prerequisites do **not** cover it (each names a different observable).
3. `DG-2c-ADMISSION` carries the only executable mutation pair I could not run. Its clause 2 ("move `common::open_settings_db` immediately before the first admit call") requires a code mutation — **route it to Sol**, not to an Opus twin.

**Spine consequence:** `DG-7` and `DG-2d` stay held. Five prerequisite builds must run first, and `DG-2c`'s repaired oracle needs a successor.
