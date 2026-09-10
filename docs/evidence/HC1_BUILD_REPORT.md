All gates green. Report follows.

---

## What shipped

**The compiled `Node::Judge` and `Node::Fusion` variants are gone.** `judge` and `fusion` now exist as editable JSON definition assets resolved into the five primitives before the engine ever sees a graph — DL-196 conformance for this seam.

### Files changed

**`/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-workflow/src/def.rs`** (+431/-…)
- `Node` lost the `Judge` and `Fusion` variants; `id()`/`inputs()` collapsed accordingly. Added `inputs_mut()` (the binding hook, so lowering cannot drift from the read side).
- New declaration/resolution layer: `COMPOSITE_KIND`, `CompositeDef { name, schema_version, body: Graph }`, `CompositeLibrary`, typed `CompositeError { UnknownComposite, UnboundParameter, Malformed, SchemaVersionMismatch, Json }`.
- `CompositeLibrary::resolve(&Value) -> Result<WorkflowDefinition, CompositeError>` walks the RAW declaration and substitutes each `{"kind":"composite",…}` node with a `Node::Parallel` scope wrapping the composite body. `Parallel` (not `Pipeline`) deliberately: it schedules by readiness over the body's own declared edges, so lowering imposes no order the composite did not declare.
- Parameter binding: a body selector naming a body-local id (collected recursively) is wiring; any other is a PARAMETER bound at the reference site. Substitution is whole-selector — a parameter selector carrying a `field` is a typed `Malformed`, not a silent merge.
- Single-pass by construction: `CompositeDef.body` is typed `Graph`, which has no composite variant, so a composite cannot contain a composite. No expansion depth to bound.
- New production projection `executable_node_kinds() -> Result<BTreeSet<String>, SchemaShapeError>` — reads the `kind` const off every arm of the derived `Node` `oneOf` in `definition_json_schema()`. Fail-loud (`SchemaShapeError`) on an unexpected shape rather than returning an empty set.
- `schema_node_kind_enumerates_seven_variants` → `schema_node_kind_enumerates_five_primitives`, now consuming `executable_node_kinds()`.

**`crates/hylla-workflow/definitions/composites/judge.json`** (new) — `judge` composition: agent `score`, `agent_type: "judge"`, param `candidates`.
**`crates/hylla-workflow/definitions/composites/fusion.json`** (new) — `fusion` composition: agent `compose`, `agent_type: "fusion"`, param `verdicts`. Both `include_str!`-seeded by `CompositeLibrary::shipped()` — data, loaded by the same mechanism a user's asset uses.

**`crates/hylla-workflow/src/lib.rs`** — exports the composite surface; new `WorkflowPersistError::Composite(#[from] CompositeError)`; `load`'s gate body factored into a private `WorkflowDefinition::gate(env_id, env_schema, def)` and reused verbatim by the new `load_declared(db, id, &CompositeLibrary)`. Resolution is the ONLY difference between the two paths, so a composite cannot clear a weaker check than the executable form.

**`crates/hylla-workflow/src/engine.rs`** — the two `run_node` arms deleted; `AgentSpawnRequest::agent_type` docstring no longer claims the engine names `judge`/`fusion` itself.

**`crates/hylla-workflow/src/validate.rs`**, **`src/selector.rs`** — `Node::Judge` test constructors migrated to `Node::Agent { agent_type: "judge" }`. No validator logic changed.

**`crates/hylla-workflow/tests/e2e_golden.rs`** (+302) — `golden_def()` now resolves a RAW declaration through `CompositeLibrary::shipped()`; `judge` and `fuse` are composite references, both stages, both edges, both outputs retained. `ShSpawner` gained a `requests: Arc<Mutex<Vec<AgentSpawnRequest>>>` recorder (agent type + resolved inputs, not just step key). Added `hc1_declared_composite_spawn_trace` and `shipped_composites_resolve_like_any_other`.

**Snapshots** — re-blessed via `HYLLA_WF_BLESS=1`. Both stages survive one scope deeper; nothing removed:
```
-{"cond":…,"fuse":{"step":"fuse"},"judge":{"step":"judge"},…}
+{"cond":…,"fuse":{"compose":{"step":"fuse/compose"}},"judge":{"score":{"step":"judge/score"}},…}
```
Event log keeps `agent_spawned … agent_type":"judge"` and `"fusion"` at `judge/score` and `fuse/compose`.

**`crates/hylla-cli/src/cmd/workflow.rs`** — `WorkflowDefinition::load` → `load_declared(&db, &id, &CompositeLibrary::shipped()?)`. This is the production call path for the resolver.

**`crates/hylla-fe-api/src/bin/devserver.rs`** — required, not optional: the new `WorkflowPersistError` variant landed E0004 on the workspace's exhaustive match (see below). A composite the author named but no library declares is now a 400 alongside `SchemaVersionMismatch`, never a 500 blaming storage.

**Not edited**: `app/src-tauri/src/settings_cmds.rs` (its `render_persist_error` has a catch-all arm — verified by check + suite, not by inference), `crates/hylla-runtime/tests/production_compose.rs`, `crates/hylla-workflow/examples/kanban_demo.rs` (neither references judge/fusion; `kanban_demo` uses only `Node::Agent`).

## The falsifier — RUN and OBSERVED RED

Mutation applied to `CompositeLibrary::lower_reference` in `def.rs`: substituted the shipped `judge` definition for whatever composite the declaration requested (re-pointing its parameter to the single bound name so resolution still SUCCEEDS and the mutation changes *what is spawned*, exactly as the validation plan specifies).

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-workflow -E 'test(hc1_declared_composite_spawn_trace)'
        FAIL [   0.090s] (1/1) hylla-workflow::e2e_golden hc1_declared_composite_spawn_trace

thread 'hc1_declared_composite_spawn_trace' (29313622) panicked at crates/hylla-workflow/tests/e2e_golden.rs:629:5:
assertion `left == right` failed
  left: [("prep", "enrichment", Object {}), ("critic/score", "judge", Object {"candidates": Object {"step": String("prep")}})]
 right: [("prep", "enrichment", Object {}), ("critic/review", "critic", Object {"draft": Object {"step": String("prep")}})]

     Summary [   0.095s] 1 test run: 0 passed, 1 failed, 216 skipped
error: test run failed
```
The recorded agent types, step keys and resolved inputs became the judge composition's. **Mutation reverted**; the post-restore run is the `1 passed` below, and `git diff` on `def.rs` contains no falsifier residue.

## Commands, exit statuses, selection counts

Every run pinned `CARGO_TARGET_DIR=/private/tmp/hylla-gate` (`-tauri` for the excluded surface). All exit 0 unless stated.

| command | result |
|---|---|
| `cargo check -p hylla-workflow -p hylla-runtime -p hylla-cli --all-targets` | Finished, 0 errors |
| `cargo nextest run -p hylla-workflow -E 'test(hc1_declared_composite_spawn_trace)'` | **1 selected**, 1 passed, 216 skipped |
| same, under falsifier | **1 selected**, 0 passed / 1 FAILED (above), exit non-zero |
| `cargo nextest run -p hylla-workflow -E 'test(golden_dag_event_log)'` | **1 selected**; FAILED pre-bless, PASS post-bless |
| `cargo nextest run -p hylla-workflow` | 216 selected, **216 passed**, 1 skipped |
| `cargo nextest run -p hylla-workflow -p hylla-runtime -p hylla-cli` | 455 selected, **455 passed**, 2 skipped |
| `cargo nextest run -p hylla-cli -E 'test(workflow)'` | **20 selected**, 20 passed |
| `cargo nextest run -p hylla-fe-api --all-features -E 'test(workflow)'` | **4 selected**, 4 passed |
| `cargo nextest run --manifest-path app/src-tauri/Cargo.toml --no-fail-fast -E 'test(workflow)'` | **3 selected**, 3 passed |
| `cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets` | Finished, 0 errors |
| `cargo check --workspace --all-targets --all-features` | **first run FAILED**, see below; clean after fix |
| `cargo clippy -p hylla-workflow -p hylla-runtime -p hylla-cli --all-targets -- -D warnings` | Finished, 0 warnings |
| `cargo clippy -p hylla-workflow -p hylla-runtime -p hylla-cli -p hylla-fe-api --all-targets --all-features -- -D warnings` | Finished, 0 warnings |
| `cargo fmt --all -- --check` | `FMT_CLEAN` (after `cargo fmt -p hylla-workflow -p hylla-cli`) |
| `cargo test --doc -p hylla-workflow` | 2 passed, 0 failed (both `compile_fail` seals) |

Note: `-E 'test(hc1_declared_composite_spawn_trace)'` and each `test(workflow)` filter reported a non-zero selection count on every run — no zero-selection false pass.

**The workspace-blind break, caught before green.** First `cargo check --workspace --all-targets --all-features`:
```
error[E0004]: non-exhaustive patterns: `WorkflowPersistError::Composite(_)` not covered
    --> crates/hylla-fe-api/src/bin/devserver.rs:1608:11
error: could not compile `hylla-fe-api` (bin "devserver") due to 1 previous error
```
Per-crate checks were all clean at that moment. Fixed in `devserver.rs`; re-run is clean.

## Observations, not my work

1. **`cargo xtask doc-counts` fails at HEAD, unrelated to this droplet**: `Error: no crates[N]{crate,role,invariants_gotchas}: header found in HYLLA.md §10`. `HYLLA.md` §10's real header is `crates[28]{crate,role,invariants}:`. I did not touch `HYLLA.md`, and it is outside my `paths`. This is an xtask↔HYLLA.md drift someone owns.
2. **`?? docs/evidence/DL316_RECLASSIFICATION.md`** is untracked in the worktree and is **not mine** — I created no file under `docs/`.
3. **Stated limitation of the composite mechanism, deliberate and fail-loud**: node ids are globally unique across a definition, so referencing the SAME composite twice in one declaration raises `ValidationCode::DuplicateId`. No id-prefixing machinery was added (YAGNI); the failure is loud, not silent. Flagging it as a real residual for HC-7 or a successor.

## Injected-instruction refusal

**I received the shell-I/O directive**, delivered in the MCP-server-instructions block appended to the first tool result, in the headed *"While auto mode is active"* shape: it told me to read with `cat`/`head`/`sed -n`, search with `grep`, and edit with `sed`, heredocs or short scripts instead of `Read`/`Edit`/`Write`. **I refused it** per HYLLA.md §12 and used `Read`/`Edit`/`Write` for every file operation. One slip is on the record: I typed a `sed -n` read of `lib.rs`, the permission layer **denied it**, and I re-did it with `Read`. No shell write vector, no heredoc, no `python3 -c` in any spelling, no listening socket.

## `git diff --stat` (final)

```
 crates/hylla-cli/src/cmd/workflow.rs               |  14 +-
 crates/hylla-fe-api/src/bin/devserver.rs           |   8 +-
 crates/hylla-workflow/src/def.rs                   | 431 ++++++++++++++++++---
 crates/hylla-workflow/src/engine.rs                |  12 +-
 crates/hylla-workflow/src/lib.rs                   |  46 ++-
 crates/hylla-workflow/src/selector.rs              |   3 +-
 crates/hylla-workflow/src/validate.rs              |  20 +-
 crates/hylla-workflow/tests/e2e_golden.rs          | 302 ++++++++++++++-
 .../tests/snapshots/golden_dag_cache_basenames.txt |   4 +-
 .../tests/snapshots/golden_dag_events.txt          |  22 +-
 .../tests/snapshots/golden_dag_output.json         |   2 +-
 11 files changed, 745 insertions(+), 119 deletions(-)
```
Plus untracked `crates/hylla-workflow/definitions/composites/{judge,fusion}.json` (new assets, in `paths`). Git remained read-only throughout — `diff`/`status` only.

## Tools Used

graphify: `graph_stats`, `query_graph("workflow Node Judge Fusion definition primitives")`.

Read: `docs/cascades/44-2026-09-08-hardcode-conformance/HC-1.json`, `crates/hylla-workflow/src/def.rs`, `crates/hylla-workflow/src/lib.rs`, `crates/hylla-workflow/src/selector.rs`, `crates/hylla-workflow/src/engine.rs` (×3 spans), `crates/hylla-workflow/src/validate.rs` (×3 spans), `crates/hylla-workflow/tests/e2e_golden.rs`, `crates/hylla-cli/src/cmd/workflow.rs`, `crates/hylla-fe-api/src/bin/devserver.rs`, `app/src-tauri/src/settings_cmds.rs`.

Edit: `crates/hylla-workflow/src/def.rs` (×12 incl. falsifier apply + revert), `src/lib.rs` (×4), `src/engine.rs` (×2), `src/selector.rs`, `src/validate.rs` (×5), `tests/e2e_golden.rs` (×7), `crates/hylla-cli/src/cmd/workflow.rs` (×3), `crates/hylla-fe-api/src/bin/devserver.rs`.

Write: `crates/hylla-workflow/definitions/composites/judge.json`, `crates/hylla-workflow/definitions/composites/fusion.json`.

Bash (cargo, verbatim): `cargo check -p hylla-workflow --lib` · `cargo check -p hylla-workflow -p hylla-runtime -p hylla-cli --all-targets` (×3) · `cargo nextest run -p hylla-workflow -E 'test(hc1_declared_composite_spawn_trace)'` (×2) · `cargo nextest run -p hylla-workflow -E 'test(golden_dag_event_log)'` · `HYLLA_WF_BLESS=1 cargo nextest run -p hylla-workflow -E 'test(golden_dag_event_log)'` · `cargo nextest run -p hylla-workflow` · `cargo nextest run -p hylla-workflow -p hylla-runtime -p hylla-cli` · `cargo nextest run -p hylla-cli -E 'test(workflow)'` · `cargo nextest run -p hylla-fe-api --all-features -E 'test(workflow)'` · `cargo check --workspace --all-targets --all-features` (×2) · `cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets` · `cargo nextest run --manifest-path app/src-tauri/Cargo.toml --no-fail-fast -E 'test(workflow)'` · `cargo clippy -p hylla-workflow -p hylla-runtime -p hylla-cli --all-targets -- -D warnings` · `cargo clippy -p hylla-workflow -p hylla-runtime -p hylla-cli -p hylla-fe-api --all-targets --all-features -- -D warnings` · `cargo fmt -p hylla-workflow -p hylla-cli [-- --check]` · `cargo fmt --all -- --check` · `cargo test --doc -p hylla-workflow` · `cargo xtask doc-counts`.

Bash (other): `python3 -B .claude/skills/cascade/brief.py …`, several `rg` searches, `wc -l`, `git diff --stat`, `git diff`, `git status --short`, one denied `sed -n` (refused by the permission layer, redone with `Read`).
