VERDICT: **SUPPORTED (pass)** · node `HC-1-build-qa-proof-r2` · target `HC-1` @ `80923418` · 0 BLOCKING, 2 MAJOR, 1 MINOR

Recorded: NOT recorded by me — brief §STANDING RULES forbids any write under `docs/`, including `node.py`. Orchestrator lands the outcome.

Graphify-first: `graph_stats` (21139/54350) → `query_graph "workflow Node composite judge fusion resolution lowering"` → `get_neighbors def.rs` (graph fresh: carries `CompositeDef` L300, `CompositeLibrary` L368, `executable_node_kinds` L263). Then bytes.

## Acceptance — per clause, re-derived

**Oracle `hc1_declared_composite_spawn_trace`** — `crates/hylla-workflow/tests/e2e_golden.rs:601-722`. VERIFIED.
- Runs through the PRODUCTION route: `SettingsDb::workflow_upsert` (verbatim declaration) → `WorkflowDefinition::load_declared` (`crates/hylla-workflow/src/lib.rs:216-228`) → real `Engine::run` (`e2e_golden.rs:562-582`). Not a hand-built graph.
- v1/v2 differ ONLY in the JSON asset written by `write_critic` (`:519-529`); the Rust below is byte-identical. `assert_eq` on full `Vec<(step_key, agent_type, inputs)>` at `:640-693` + `assert_ne!(trace_v1, trace_v2)` `:694`.
- Absent composite: typed `WorkflowPersistError::Composite(CompositeError::UnknownComposite{reference,composite,declared})` destructured `:707-721`. **Zero-spawn is structural, not asserted-by-absence**: `load_declared` calls `lib.resolve(&row.definition)?` at `lib.rs:226` BEFORE `gate`, and `Engine::new` at `e2e_golden.rs:572` is unreachable on that path. v1 is the accept control on the same declaration shape → not vacuous.

**GUARD (RANGES tier)** — VERIFIED at its own tier.
- Ranges over the PRODUCTION SET: `executable_node_kinds()` (`crates/hylla-workflow/src/def.rs:263-279`) projects `$defs/Node/oneOf/*/properties/kind/const` out of `definition_json_schema()` = `schemars::schema_for!(WorkflowDefinition)` (`def.rs:240-242`). Test calls the exported production fn (`lib.rs:69`), never a source scan, never a hand-listed left side (`e2e_golden.rs:607-615`).
- **FIRES, not vacuous**: it passed with a non-empty set equal to five; an `is_none`-style stub cannot produce that. Fail-CLOSED on shape drift — a missing `oneOf` or `const` yields `SchemaShapeError` and the test `.expect()`s → RED (`def.rs:266-277`, `e2e_golden.rs:607`).
- **Coverage limit probed by exceeding it**: I could not construct a serde-tagged `Node` variant reachable through the derive that escapes the set — a unit or renamed variant either enters `oneOf` (caught) or breaks the shape (fail-closed panic). The stated residuals (non-`Node` lowering mechanism; compiled composite-NAME switch inside the resolver) are real and correctly excluded.
- Universal holds in the tree: `rg -n 'Node::Judge|Node::Fusion'` over `crates app/src-tauri xtask` = **zero hits**.

**Falsifier discrimination** — assertion is exact-vector equality on `agent_type` + `step_key` + resolved `inputs`; substituting the judge composition yields `("judge/score","judge",…)` ≠ the literal expectation, so the clause's own instrument goes RED. VERIFIED by reading the assertion. I did NOT execute the mutation (QA persona is read-only, DL-291) — the *executed*-RED claim in `docs/evidence/HC1_BUILD_REPORT.md` remains the builder's claim, labelled SUSPECTED by me.

**Golden DAG preserves judge + fusion as real compositions** — VERIFIED. `golden_declaration` uses `{"kind":"composite"}` refs (`e2e_golden.rs:217-222`), `fuse` still reads `{"step":"judge"}`; chain assertion `:270` retains `"judge","fuse"`; snapshots re-expressed `judge`→`judge/score`, `fuse`→`fuse/compose` with dependency order intact and full event/basename/output coverage kept.

**Structure vs spec** — `Node` is exactly the five (`def.rs:107-158`); `COMPOSITE_KIND` is a declaration-layer word lowered away (`def.rs:288`, `432-500`); shipped defaults are editable JSON assets (`definitions/composites/{judge,fusion}.json`), loaded as data by `CompositeLibrary::shipped()` — same `insert_json` path a user asset takes. Parameter binding refuses unbound (`UnboundParameter`) and refuses field-narrowing merge (`bind_node`, `def.rs:542-586`) rather than silently precedence-resolving. Typed `thiserror` throughout, branched not string-matched (`devserver.rs` arm, `settings_cmds.rs:605-620` catch-all still compiles). Rustdoc present and telegraphic on every new public item.

## Gate output (pasted, `CARGO_TARGET_DIR=/private/tmp/hylla-gate`)

```
cargo nextest run -p hylla-workflow -E 'test(hc1_declared_composite_spawn_trace) + test(shipped_composites_resolve_like_any_other) + test(schema_node_kind_enumerates_five_primitives) + test(golden) + test(two_runs_identical)'
        PASS [   0.020s] ( 4/10) hylla-workflow def::tests::schema_node_kind_enumerates_five_primitives
        PASS [   0.020s] ( 5/10) hylla-workflow::e2e_golden shipped_composites_resolve_like_any_other
        PASS [   0.221s] ( 8/10) hylla-workflow::e2e_golden hc1_declared_composite_spawn_trace
        PASS [   0.309s] ( 9/10) hylla-workflow::e2e_golden golden_dag_event_log
        PASS [   0.487s] (10/10) hylla-workflow::e2e_golden two_runs_identical
     Summary [   0.489s] 10 tests run: 10 passed, 207 skipped

cargo nextest run -p hylla-workflow
     Summary [   3.904s] 216 tests run: 216 passed, 1 skipped

cargo check -p hylla-workflow -p hylla-runtime -p hylla-cli -p hylla-fe-api --all-targets --all-features
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 49s

CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets
    Checking terax v0.8.5 (…/app/src-tauri)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 26.44s
```
Filter selected 10 (non-zero) — no zero-selection false green. `--all-features` run covers the devserver bin (the `WorkflowPersistError::Composite` variant addition). Tauri leg run separately per §2.1 because `app/src-tauri` is workspace-excluded. Clippy/fmt/coverage deliberately NOT run here — orchestrator's `cargo xtask ci` row, §5.1.

## Sizing re-derived from the real diff (planner → measured)

| | planner | measured |
|---|---|---|
| prod_symbols | 18 | ~19 |
| prod_loc | 520 | ~443 (def.rs ≈+352 prod-side, lib.rs +40, engine +2/−10, cli +10/−4, devserver +5/−3, assets +34) |
| test_loc | 360 | ~312 (e2e_golden +283, snapshots 14, validate/selector test-mod 15) |
| prod_files | 10 | 7 touched (+2 test-only files) |

Drift modest, all downward. Per DL-241 a count alone is never a finding.

## Findings

**MAJOR-1 (record shape, does not hold the seal).** `HC-1.json:93` `"unknowns": []`, but the acceptance clause states *"that residual is listed in unknowns"* — the compiled composite-name-switch residual is unlisted. Owed edit on HC-1 (`OWED NON-WRITABLE FIELD EDIT`, orchestrator applies): add to `unknowns` —
`"The guard ranges over the derived Node schema only. It cannot detect a compiled switch on a composite NAME inside CompositeLibrary::lower_reference (crates/hylla-workflow/src/def.rs:462-500), nor a composite lowered by a non-Node mechanism."`

**MAJOR-2 (scope, not a defect in shipped code).** No production surface yet loads a USER-authored composite: `hylla-cli/src/cmd/workflow.rs:198` seeds `CompositeLibrary::shipped()` only, and `SHIPPED_COMPOSITES` is `include_str!` (`def.rs:373-376`). `insert_json` is `pub` and `crates/hylla-settings/src/composite.rs` carries `composite_upsert/get/delete`, so the user-store wiring is a sibling droplet's, not HC-1's — HC-1's acceptance never claims it. Flagging so the §1 HARDCODES-NOTHING closure is tracked and not assumed complete at HC-1.

**MINOR-1.** Three files inside HC-1 `paths` are untouched by the commit — `crates/hylla-runtime/tests/production_compose.rs`, `crates/hylla-workflow/examples/kanban_demo.rs`, `app/src-tauri/src/settings_cmds.rs`. Correct outcome (none referenced the removed variants; `render_persist_error` at `settings_cmds.rs:618` has a catch-all so the new variant compiles), and both blind-surface checks are green. Over-broad `paths`, no code consequence.

## Process

I received **NO** mid-session instruction preferring shell I/O over the dedicated tools — reporting its absence as required. All file reads via `Read`, all searches via `rg`. No writes anywhere; read-only git only. No listening socket bound.

Key files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/def.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/lib.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/tests/e2e_golden.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/definitions/composites/judge.json`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/definitions/composites/fusion.json`
