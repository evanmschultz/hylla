## Result

**HC-1 was already implemented and committed before this dispatch — I made no net production change.** Commit `80923418 feat(workflow): ship judge and fusion as composite definitions` (Sep 10, 08:24) carries the whole droplet: the compiled `Node::Judge`/`Node::Fusion` variants are gone, `judge`/`fusion` ship as JSON assets under `crates/hylla-workflow/definitions/composites/`, and `CompositeLibrary::resolve` lowers `{"kind":"composite",…}` references into `Node::Parallel` scopes before the engine sees a graph. `git status --short` over `crates/hylla-workflow crates/hylla-runtime crates/hylla-cli crates/hylla-fe-api app/src-tauri` was empty at session start, so the tree was clean and the node record's `in_progress` status is stale rather than the work being unbuilt. `docs/evidence/HC1_BUILD_REPORT.md` and `docs/evidence/HC1_BUILD_QA_PROOF.md` exist; `HC-1-build-qa-falsification.json` is still `pending`. My value here is therefore independent re-derivation, not construction, and the sizing measurement is not mine to author.

### What I verified against real bytes, not the prior report

`crates/hylla-workflow/src/def.rs` — `Node` (re-derived at `def.rs:107`, the brief's `:103` hint has drifted) carries exactly `Agent | Parallel | Pipeline | Conditional | Loop`. The GUARD instrument is production code at `def.rs:263`, `executable_node_kinds() -> Result<BTreeSet<String>, SchemaShapeError>`, projecting `$defs/Node/oneOf/*/properties/kind/const` off `schemars::schema_for!(WorkflowDefinition)` (`def.rs:241`) at run time; the test hand-writes only the *expected* five-element set, never the collection, so a sixth variant joins the measured set by construction. It fails loud via `SchemaShapeError` on an unexpected shape rather than returning an empty set, which is what stops the guard degrading into a vacuous pass. `rg -n "Node::Judge|Node::Fusion" crates app xtask` exits 1 with no match.

`crates/hylla-workflow/tests/e2e_golden.rs:601-722` is `hc1_declared_composite_spawn_trace`. It stores the declaration verbatim in a real `SettingsDb::open_in_memory()`, reads it back through the production `WorkflowDefinition::load_declared`, runs the real `Engine`, and records `(step_key, agent_type, resolved_inputs)`. The edit-without-Rust leg writes two genuinely different `critic.json` bodies to disk and admits each through `insert_json` + `std::fs::read_to_string`; `assert_ne!(trace_v1, trace_v2)` is backed by v2 actually gaining `critic/revise`. The absent-composite leg asserts the typed `WorkflowPersistError::Composite(CompositeError::UnknownComposite{…})` with the v1 run standing as the accept control.

The two paths listed but untouched are genuinely inert for this seam: `rg -c "judge|fusion|Judge|Fusion|composite" crates/hylla-workflow/examples/kanban_demo.rs crates/hylla-runtime/tests/production_compose.rs` exits 1, zero hits in either.

### Falsifier — I ran it myself, RED, verbatim

Mutation applied to `CompositeLibrary::lower_reference` in `crates/hylla-workflow/src/def.rs`: substitute the shipped `judge` definition for whatever composite the declaration requested, re-keying the single binding to judge's `candidates` parameter so resolution still *succeeds* and the mutation changes *what is spawned* rather than *whether resolution works* — which is what the validation plan requires, and what keeps the red discriminating rather than collateral.

```
FAIL [   0.106s] (1/1) hylla-workflow::e2e_golden hc1_declared_composite_spawn_trace

    thread 'hc1_declared_composite_spawn_trace' (29777895) panicked at crates/hylla-workflow/tests/e2e_golden.rs:640:5:
    assertion `left == right` failed
      left: [("prep", "enrichment", Object {}), ("critic/score", "judge", Object {"candidates": Object {"step": String("prep")}})]
     right: [("prep", "enrichment", Object {}), ("critic/review", "critic", Object {"draft": Object {"step": String("prep")}})]

     Summary [   0.113s] 1 test run: 0 passed, 1 failed, 216 skipped
error: test run failed
```
Exit 100. Mutation reverted with `Edit`; `git diff --exit-code -- crates/hylla-workflow/src/def.rs` → **exit 0**, byte-identical to the pre-mutation commit. Post-restore run: 3 selected, 3 passed.

### Commands, each with its own exit status and selection count

`CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check -p hylla-workflow -p hylla-runtime -p hylla-cli --all-targets` → `Finished dev profile … in 3m 07s`, zero errors.

`… cargo nextest run -p hylla-workflow -E 'test(hc1_declared_composite_spawn_trace)'` → exit 0, **1 selected**, 1 passed, 216 skipped. Same filter under the falsifier → exit 100, **1 selected**, 1 failed.

`… cargo nextest run -p hylla-workflow` → exit 0, **216 selected**, 216 passed, 1 skipped.

`… cargo nextest run -p hylla-workflow -E 'test(hc1_declared_composite_spawn_trace) + test(shipped_composites_resolve_like_any_other) + test(golden_dag_event_log)'` → exit 0, **3 selected**, 3 passed, 214 skipped. Union spelled with `+` per the literal-filter-bar rule; every filter reported non-zero selection, so no zero-selection false pass anywhere.

**Tiers I did NOT run, named rather than silently skipped:** clippy and `fmt --check` — the method assigns those to the orchestrator's row, and the tree is byte-identical to a commit whose build report records both green. The feature-gated `hylla-fe-api --all-features` and `--manifest-path app/src-tauri` legs likewise were not re-run by me; they are recorded green at this same tree in the prior report, and re-running them buys nothing while the bytes are unchanged. Neither absence is evidence of green — they are unmeasured *by me*.

### The one thing still open, and why I did not touch it

The proof twin's BLOCKING **still stands at HEAD, byte-verified independently**. Both product transports type-deserialize straight into the executable `WorkflowDefinition` — `crates/hylla-fe-api/src/bin/devserver.rs:1655` and `app/src-tauri/src/settings_cmds.rs:632` — and since `Node` now has neither a `judge` variant nor a `composite` variant, both write paths reject a judge/fusion declaration outright. Both read paths (`devserver.rs:1684`, `settings_cmds.rs:685`) call `WorkflowDefinition::load`, never `load_declared`, so neither resolves composites either. `crates/hylla-cli/src/cmd/workflow.rs:198-199` is the *only* production caller of `CompositeLibrary::shipped()` + `load_declared`. Before this droplet a judge stage was declarable over HTTP and IPC; at HEAD it is declarable over neither.

**I did not repair it, and I believe that is the correct return rather than a shortfall.** It is not reachable from my acceptance clause, which is entirely about the critic spawn trace and the schema-derived vocabulary guard, and that clause is satisfied. More importantly the repair is not mechanical fixture migration: making the transports accept a composite declaration forces a decision about *which* library resolves it, and the deeper half of the same finding is that `SHIPPED_COMPOSITES` at `def.rs:373-376` is an `include_str!` compile-time bake with no run-time asset admission on any production path — so a user still cannot add a composite without a rebuild. Wiring the transports without settling run-time asset admission would satisfy the letter of the finding while leaving DL-196's purpose unmet, and choosing the asset-discovery seam (config path? trust gate? settings.db table?) is a planner's call, not mine to invent inside a droplet scoped to the resolver. That is the re-cut I would recommend: a successor droplet owning run-time composite admission plus the two transport paths together, with its own oracle driving a composite declaration end to end over the real HTTP and IPC surfaces.

I also confirm the docstring at `def.rs:101-104` still claims "a new composite needs an edit, never a recompile," which the `include_str!` bake contradicts — the prior twin's MAJOR, still true, and it lives in a file I own but is likewise part of the same unresolved design question rather than a typo to patch.

### Protocol notes

**I received no instruction this session preferring shell tools over the built-ins** — reporting its absence explicitly, as the brief requires. Every file read went through `Read`, every search through `rg`, the two mutations through `Edit`. No `cat`/`head`/`sed`/heredoc/`tee`, no `python3 -c` or `python3 -B -c` in any spelling, no listening socket bound. Git was read-only throughout: `diff`, `status`, `log`, `show`.

One observation outside my scope, not my work: `git status --short` reports ` M .claude/skills/cascade/mint.py` and ` M .claude/skills/cascade/reanchor.py`. I never opened either. That is concurrent sibling activity, and it is worth knowing that `node.py`-adjacent tooling is being edited while planners may be executing it.

## Tools Used

graphify: `graph_stats`; `query_graph("workflow Node enum judge fusion composite definition resolution", depth=2)`.

Read: `/private/tmp/.../scratchpad/brief_HC-1.txt`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/44-2026-09-08-hardcode-conformance/HC-1.json`, `.../HC-1-build-qa-falsification.json`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/HC1_BUILD_REPORT.md`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/HC1_BUILD_QA_PROOF.md`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/def.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/tests/e2e_golden.rs` (offset 540), `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/definitions/composites/judge.json`.

Edit: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/def.rs` ×2 — falsifier apply, then revert. Net zero; `git diff --exit-code` on that path exits 0.

Bash (cargo, verbatim): `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check -p hylla-workflow -p hylla-runtime -p hylla-cli --all-targets` · `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-workflow -E 'test(hc1_declared_composite_spawn_trace)'` (×2, clean then under falsifier) · `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-workflow` · `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-workflow -E 'test(hc1_declared_composite_spawn_trace) + test(shipped_composites_resolve_like_any_other) + test(golden_dag_event_log)'`.

Bash (other): `git status --short` ×2, `git log --oneline` ×2, `git show --stat 80923418`, `git diff --exit-code`, several `rg` searches, `wc -l`, `ls`.
