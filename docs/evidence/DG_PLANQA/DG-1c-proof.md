VERDICT: **SUPPORTED** · node `DG-1c-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 3 MINOR · **not recorded** (brief forbids any `docs/` write, incl. `node.py`) — this text is the deliverable.

Graphify: `graph_stats` (20079 n / 51971 e), `query_graph` → `RunComposition` lib.rs:188 (pre-edit), `AuditDb` hylla-audit/src/lib.rs:88, `.promote()` :443. Bytes re-derived after; every line below re-derived at worktree, not from the brief.

## Gates — verbatim

```
$ CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime
        PASS [   0.117s] (59/64) hylla-runtime::production_compose a_foreign_scope_yields_no_proof_and_therefore_no_run
        PASS [   0.126s] (60/64) hylla-runtime::compose_probe an_unroutable_agent_promotes_nothing_and_leaves_no_audit_row
        PASS [   0.222s] (61/64) hylla-runtime upstream::tests::upstream_probe_bounds_a_server_that_never_answers
        PASS [   0.325s] (62/64) hylla-runtime::compose_probe engine_over_workflow_spawner_promotes_a_readable_audit_row
        PASS [   0.327s] (63/64) hylla-runtime::production_compose the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log
        PASS [   0.337s] (64/64) hylla-runtime::production_compose two_runs_over_one_database_complete_concurrently_and_each_leaves_its_own_rows
────────────
     Summary [   0.704s] 64 tests run: 64 passed, 0 skipped
```
```
$ CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime
running 2 tests
test crates/hylla-runtime/src/lib.rs - run::RunComposition (line 251) ... ok
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 111) ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

running 4 tests
test crates/hylla-runtime/src/lib.rs - run::RunComposition (line 265) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 122) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::RunComposition (line 257) - compile fail ... ok
test crates/hylla-runtime/src/lib.rs - run::AdmittedRun (line 133) - compile fail ... ok
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.17s
```
**nextest 64 = baseline ✓ · doctests 6 = 2 plain + 4 compile_fail = baseline 3 + exactly the 3 new examples ✓.**

## Per criterion

**A1 paths/symbols/lines resolve; diff matches report — SUPPORTED (VERIFIED).** `SpawnerComposition` lib.rs:191 · `pub audit: AuditDb` :195 · `resolve_spawner` :220 · `WorkflowAgentSpawner::new(` :229 · `RunComposition` :270 · `pub spawner:` :273 · control :251 · locks :257, :265 · `run_admitted` :317, body `Engine::new(composition.spawner,…)` :322-323, no `AuditDb` in signature. Test: `async fn composition(` :163, `agent_spawned` :263, `-never-promoted` :396. `git diff --stat`: lib.rs +88/-30, production_compose.rs +50/-36 — hunk totals reconcile to the stat, so the diff I read is complete.

**A2 counts — SUPPORTED (VERIFIED).** Above. Doctest tier ran separately; nextest is blind to all four `compile_fail` locks, as the plan states.

**A3 positive control discriminates — SUPPORTED, with a bounded residual (VERIFIED for lock 1, SUSPECTED for lock 2).**
Control lib.rs:251-253: `fn nameable(_: &hylla_runtime::run::RunComposition, _: &hylla_audit::AuditDb) {}` — a plain doctest, compiled as an external crate. It **does** catch the dominant vacuity class for both locks: a wrong crate name, a wrong `run` module path, a renamed/removed `RunComposition`, an unavailable `hylla_audit`, or a renamed `AuditDb` turns the control RED while both locks would sit silently "ok". It does **not** reach the two field spellings.
- **Lock 1 (`composition.audit`, :257) is VERIFIED non-vacuous** — the builder's executed mutation (re-add `pub audit: AuditDb`) made exactly that doctest compile and FAIL, control green. That pins it to that field's presence.
- **Lock 2 (`composition.spawner.audit`, :265): the two field names are outside the control.** Both are byte-verified: `pub spawner: WorkflowAgentSpawner` lib.rs:273 (and exercised as a real field by the compiling literal at production_compose.rs:168-176), and `audit: AuditDb` **private** at `crates/hylla-harness/src/workflow.rs:227`, no accessor, public surface `new` :235 and `recover` :252 only. So today it fails E0616, which is the property.

**A4 no assertion weakened/removed/renamed — SUPPORTED (VERIFIED).** `git diff -U0` over the test file yields **zero** `+`/`-` lines containing an assert statement (the single hit is the word "unasserted" inside a doc comment). Count 37→38 is that doc word. No `#[tokio::test]` added or removed; the three `production_compose` test names in the run output are unchanged. Only the module doc, the import line, `composition()` (now `async`, calls `resolve_spawner`), three `.await` call sites, and the helper-doc prose changed.

**Clause 3 prose — SUPPORTED (VERIFIED).** `rg` over both files for `cannot impersonate|evidence assembly cannot write|exists only if the engine|corrected|was X|round [0-9]|previously|formerly|no longer` → exit 1, zero hits. Deleted, not softened; replacements state the mechanism and name the in-crate `AuditDb::open` residual. No dates, no round numbers, no was-X-now-Y.

## Findings

1. **MINOR — lock 2's residual is real and narrow; I AGREE with the builder's SUSPECTED grading.** Making `workflow.rs:227` `pub` while keeping the name `audit` IS caught (lock 2 would compile → RED). The evading shape is **rename + publicize** (`pub audit_db: AuditDb`): lock 2 then fails E0609 and passes vacuously while a live route exists. Control + privacy fact are **sufficient in the meantime** — the evading mutation is a two-part cross-crate change, and the one-part version is caught. **Cheap close, offered not required:** annotate ```compile_fail,E0616``` on :265 and ```compile_fail,E0609``` on :257, pinning the reason rather than the fact of failure. *UNVERIFIED by me: whether rustdoc hard-fails vs warns on an error-code mismatch — check before relying on it.*
2. **MINOR — the clause's UNIVERSAL is graded one tier below its two locks.** The locks are UNCONSTRUCTIBLE for the two named reaches; "the drive leg has NO route to an `AuditDb`" ranges over all reaches and is supported by ENUMERATION plus my manual field inventory of `RunComposition` (`spawner`, `step_cache_root: PathBuf`, `step_concurrency: usize`, `emitter: Arc<EventEmitter>`, `hook_seed: u64`, `retry: RetryPolicy` — none can yield one). Nothing machine-checks exhaustiveness: **a seventh field bearing an audit handle would break the universal with both locks still green.** The acceptance states the in-crate `AuditDb::open` limit but not this one.
3. **MINOR — the concurrency case's covered surface shrank, though no assertion was lost.** Pre-edit, route resolution ran inside `run_admitted`, so `tokio::join!` overlapped **resolution + drive** against one `settings.db`. Post-edit both `composition(...).await` calls are hoisted ahead of the join (production_compose.rs:541-559), so only the drive leg overlaps. **Concurrent route resolution over one settings.db is now exercised nowhere.** Not forced by the split — the two awaits could have gone inside the join. The builder documented the WHY in-line and the clause's stated subject is emitter ownership, so this is an observation, not a regression in the assertion set.

## Mutations I hold no authority for — named for the falsification twin
- `crates/hylla-harness/src/workflow.rs:227` → `pub audit: AuditDb`. Expect lib.rs:265 RED, control :251 green. Settles finding 1's *caught* half.
- Same line → `pub audit_db: AuditDb` (rename + publicize), fix `:244`/`:253`/`:266`. Expect :265 **stays green** while a route exists — the discriminating mutation for the residual.
- Add a 7th field `pub audit_db: AuditDb` to `RunComposition` lib.rs:270. Expect both locks green — settles finding 2.

## Process
Read-only throughout: `Read`, `rg`, `git status/diff/show/log`, two cargo runs. No file created or modified anywhere, none under `docs/`. No git mutation. No `cat`/`head`/`sed -n` read, no heredoc, no `sed -i`, no `python3 -c`. **No sibling file is red:** `crates/hylla-mcp/src/tools/ingest.rs` is dirty (live builder) but is not in any command I ran; `crates/hylla-audit/src/migrate.rs`, dirty in the builder's report, is now clean.
**Refusal report: I received NO shell-I/O directive this session** — none in any tool result, in either headed shape or the bare shape. Consistent with `HYLLA.md` §11: this persona holds neither `Edit` nor `Write`, so the gate cannot fire. Nothing to refuse; reporting its absence as required.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/production_compose.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/workflow.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-1c.json`