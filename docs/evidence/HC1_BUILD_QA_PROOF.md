VERDICT: SUPPORTED (acceptance clause) · 1 BLOCKING, 2 MAJOR, 2 MINOR · node `HC-1-build-qa-proof`, target `HC-1`

**Edits: none.** `git diff --exit-code` → exit 0; `git status --short` → empty. No `node.py` write, no `docs/` write. I received **no** instruction this session preferring shell I/O over the built-in tools; reporting its absence per the brief.

---

## THE REACHABILITY ANSWER (stated plainly)

**A user CANNOT add a composite today without a recompile. The letter of DL-196 is met; its purpose is not.**

Byte-verified:

- `crates/hylla-workflow/src/def.rs:373-376` — `const SHIPPED_COMPOSITES: [&str; 2] = [include_str!("../definitions/composites/judge.json"), include_str!("../definitions/composites/fusion.json")];` **compile-time bake.** Editing `judge.json` forces a rebuild; it is not a run-time read.
- `CompositeLibrary::shipped()` (`def.rs:406-412`) iterates exactly that constant. No disk walk, no config path, no `definitions/` directory scan.
- `insert_json` (`def.rs:389`) IS a run-time admission point and IS `pub` — but the **only** callers are in `crates/hylla-workflow/tests/e2e_golden.rs:629,668`. Zero production callers (`rg` over `crates` + `app/src-tauri`).
- **The only production consumer is the CLI:** `crates/hylla-cli/src/cmd/workflow.rs:198` `CompositeLibrary::shipped()` → `WorkflowDefinition::load_declared(&db, &id, &composites)` at `:199`. It offers no flag, no path, no override.
- **settings.db cannot carry a composite.** There is no composite table and no composite loader (`rg "definitions/composites|composite"` over `hylla-settings/src`, `hylla-config/src`, `hylla-mcp/src` → zero relevant hits).
- **No MCP tool and no Tauri command creates or admits one.**

## BLOCKING

`BLOCKING | crates/hylla-workflow/src/def.rs:106 | #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)] | Capability REGRESSION on both shipped transports. Removing Node::Judge/Node::Fusion made {"kind":"judge",…} an unknown variant, and {"kind":"composite",…} is likewise unknown — so BOTH product write paths now reject a judge/fusion declaration outright: devserver POST /workflow (crates/hylla-fe-api/src/bin/devserver.rs:1655 serde_json::from_value::<WorkflowDefinition>) and Tauri hylla_workflow_upsert (app/src-tauri/src/settings_cmds.rs:632, same typed deserialize). Neither read path resolves composites either — devserver.rs:1684 and settings_cmds.rs:685 both still call WorkflowDefinition::load, not load_declared. Before HEAD a judge stage was declarable and runnable over HTTP and IPC; at HEAD it is declarable over neither, and the composite spelling that replaced it is storable only by calling hylla-settings' raw db.workflow_upsert, which no product surface exposes. `paths` named devserver.rs and settings_cmds.rs; settings_cmds.rs is untouched in the diff.`

## MAJOR

`MAJOR | crates/hylla-workflow/src/def.rs:103 | /// the engine sees the graph, so a new composite needs an edit, never a recompile | FALSE-GUARANTEE DOCSTRING on the primary public type. For the shipped library the opposite is true: include_str! at def.rs:374-375 means editing judge.json REQUIRES a rebuild, and no surface admits a user asset at run time. A reader stops searching here.`

`MAJOR | crates/hylla-fe-api/src/bin/devserver.rs:1615-1616 | e @ (WorkflowPersistError::SchemaVersionMismatch { .. } | WorkflowPersistError::Composite(_)) => SettingsHttpError::Bad(e.to_string()), | INERT arm. WorkflowPersistError::Composite is produced only by load_declared (crates/hylla-workflow/src/lib.rs:226). No devserver route calls load_declared, so no HTTP request can reach this arm and the accompanying comment describes a 400 that cannot be emitted.`

## MINOR

`MINOR | crates/hylla-workflow/src/engine.rs:28 | //!   Every `agent`/`judge`/`fusion` leaf resolves to ONE [`AgentSpawner::spawn`] | Stale after the migration — judge/fusion are no longer leaf kinds. Same drift at engine.rs:172, engine.rs:394, engine.rs:1243. AgentSpawnRequest's docstring (engine.rs:326-327) WAS corrected; these four were not. HYLLA.md §8: a doc states what is true NOW.`

`MINOR | crates/hylla-workflow/src/def.rs:263 | pub fn executable_node_kinds() -> Result<BTreeSet<String>, SchemaShapeError> { | Stated-coverage residual not listed. The clause claims it ranges over "serde-tagged Node variants reachable through the derived schema"; a variant carrying #[schemars(skip)] is a serde-tagged variant that serde WOULD accept from a declaration while the schemars-derived oneOf omits it, so the guard would not see it. The "reachable through the derived schema" qualifier keeps the claim honest, but the evasion is worth naming beside the #[serde(skip)] case.`

## Acceptance — re-derived, clause supported

- `hc1_declared_composite_spawn_trace` exists at `crates/hylla-workflow/tests/e2e_golden.rs:601-722`. It stores the declaration **verbatim** in a real `SettingsDb::open_in_memory()` (`:561-564`), reads it back through the production `WorkflowDefinition::load_declared` (`:565`), runs the real `Engine` (`:572-582`), and returns `(step_key, agent_type, resolved_inputs)`.
- Declared types / order / inputs compared against independently written literals (`:640-650`, `:678-693`).
- **Edit-without-Rust:** v1 and v2 differ only in the JSON written to disk at `:620-627` / `:654-665`, both admitted via `std::fs::read_to_string` + `insert_json`; `assert_ne!(trace_v1, trace_v2)` at `:694`. The test **fires** — the v2 trace gains `critic/revise`.
- **Absent composite:** `:700-721` asserts `WorkflowPersistError::Composite(CompositeError::UnknownComposite{reference:"critic", composite:"nope", declared:["critic"]})`, with the v1 run as the accept control, and `load_declared` is verified as the only stored-declaration→`RunSpec` route.
- **GUARD, RANGES tier — genuine.** `executable_node_kinds()` (`def.rs:263-279`) reads `$defs/Node/oneOf` off `schemars::schema_for!(WorkflowDefinition)` (`def.rs:241`) at run time and projects each arm's `kind` const. The test (`:607-615`) hand-writes only the *expected* five-element set, never the collection. A sixth variant enters the measured set by construction. Not a source-text scan.
- **Golden not silently absorbed.** `e2e_golden.rs:489-503` hand-asserts the composed step-key vector (`"judge/score"`, `"fuse/compose"`) *in source*, independently of `assert_golden("golden_dag_events.txt")` at `:505`. The snapshot delta (`judge` → `judge/score`, `agent_type` still `judge`/`fusion`, chain order preserved, root output nested one level) is corroborated by that in-source assertion.
- Zero `Node::Judge` / `Node::Fusion` remain anywhere: `rg "Node::Judge|Node::Fusion" crates app xtask` → exit 1, no match.

## Gates I ran (not repeating yours)

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-workflow
  running 1 test  … engine::RunSpec (line 451) ... ok
  test result: ok. 1 passed; 0 failed
  running 2 tests … RunSpec (line 477) - compile fail ... ok / (line 462) - compile fail ... ok
  test result: ok. 2 passed; 0 failed
  all doctests ran in 2.88s
```
```
CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.43s
```
Tauri leg clean — `app/src-tauri/src/settings_cmds.rs:618` `other => other.to_string(),` is a wildcard, so the new `WorkflowPersistError::Composite` variant does not break the excluded crate. No filtered `-E` run was needed, so no selection count to report.

## Sizing (re-derived from `git diff HEAD~1 --numstat`; planner's in parens)

`prod_loc ≈ 457` (520) — def.rs +363 prod / ~+10 test, lib.rs +43, cli +10, devserver +5, assets +34
`test_loc ≈ 308` (360) — e2e_golden +283, validate +13, selector +2, def.rs tests ~+10
`prod_files = 7` (10) — planner counted `kanban_demo.rs`, `production_compose.rs`, `settings_cmds.rs`, all untouched
`prod_symbols ≈ 20` (18)
Drift is modest and directional (planner over-estimated); a count alone is not a finding (DL-241).

## What would have made me say REFUTED and did not appear

I looked for the guard being a disguised enumeration — a hand-written variant list inside the *collection* rather than the assertion, or a `rg`/source-text scan for the words `Judge`/`Fusion`. Neither is present; the vocabulary genuinely comes from `schemars::schema_for!` at run time. I also looked for the spawn-trace test being satisfiable by a wrong implementation — a resolver that simply passed the declaration through, or one whose "editing changes the trace" leg re-used the same asset bytes twice. `assert_ne!` at `:694` plus the two distinct on-disk writes rule that out, and a pass-through resolver would fail `serde_json::from_value::<WorkflowDefinition>` at `def.rs:435` on the `composite` kind. And I looked for the snapshot update standing alone as the only evidence of composition; it does not — the in-source step-key vector at `:489-503` carries it.

Evidence paths: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/def.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/lib.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/tests/e2e_golden.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/src/bin/devserver.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/app/src-tauri/src/settings_cmds.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/workflow.rs`.
