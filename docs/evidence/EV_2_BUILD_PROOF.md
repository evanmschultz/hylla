VERDICT: **SUPPORTED (pass)** · node `EV-2-CORRELATION-build-qa-proof` · target `EV-2-CORRELATION` @ `4badfb21` · 0 BLOCKING, 2 MAJOR (record shape), 2 MINOR
Not recorded by me — brief forbids writing under `docs/`; orchestrator lands the outcome.

**Graphify-first:** `graph_stats` (21271/54470) → `query_graph "promote_working orphan embedding sweep scope correlation"` → both new test symbols located at `promote_sweep_scope.rs:527` / `:678`, then byte-verified.

**Diff (read myself, not the summary).** `4badfb21` = 187/7, ONE file, `crates/hylla-storage-libsql/tests/promote_sweep_scope.rs`. Three hunks: `@@ -3,7 +3,7 @@` (module doc), `@@ -273,0 +274,30 @@` (helper `seed_embedding_close`), `@@ -633,0 +664,150 @@` (new test). Hunks 2-3 are pure insertions ⇒ every pre-existing test body byte-identical.

**Per clause**
1. *Correlation falsifiers redden* — mechanism VERIFIED deductively against real bytes; mutation runs are builder-executed (I hold no `Edit`; shell mutation refused per §12). Candidate correlation `vector.rs:799`; verification correlation `vector.rs:896`. Verification test: probe node+embedding closed in `sweep-verify-a@main`, same `node_id` open in `sweep-verify-b@main`; trigger reopens the probe embedding only on the retirement UPDATE, which `vector.rs:944-945` (candidates fully materialised) → `:981` (UPDATE) → `:1005` (verification read) places strictly after candidate classification. Dropping `n.artifact_id` at `:896` lets the `NOT EXISTS` bind the s2 twin (same kind/branch/id, `2000000 <= 2000000`) ⇒ empty survivor list ⇒ `promote` Ok ⇒ `is_err` fails. Candidate side: widened join at `:799` matches both s1's closed window and t2's open one under one `(node_id, version_start)` key ⇒ `CasDrift` at `:828-838`, matching the builder's pasted `"…lies inside more than one node window: [2000000,3000000) and [2000000,HEAD)"`.
2. *One `node_id` in two scopes* — VERIFIED, `promote_sweep_scope.rs:665-676` + `:712-734` (relocate + `seed_orphan_close` + `seed_embedding_close`). Candidate fixture uses one id in FOUR scopes (`:590-595`).
3. *Caller-scope axes still grade* — VERIFIED unchanged (insertion-only diff); assertions at `:492`, `:497`, `:502` intact and green.
4. *No production change* — VERIFIED. `git status --short` empty; `git diff 4badfb21 HEAD -- crates/hylla-storage-libsql/src` = 0 lines ⇒ the builder's `vector.rs` mutations are byte-restored. Probe blobs at anchors via `git ls-files -s`: `probe_deleted_node_vector_leak.rs = f1018ede99508abc98dee435b558fe92a3cbeee5`, `probe_control_evict_retires_embedding.rs = 98e6054362a0830adec18631e7acc7f867ae52f3` (matches `docs/HANDOFF.md:704`).

**Gate output I ran** (`PATH` rustup-first, `CARGO_TARGET_DIR=/private/tmp/hylla-gate`):
```
cargo nextest run -p hylla-storage-libsql --no-fail-fast
     Summary [   2.215s] 446 tests run: 446 passed, 0 skipped
        PASS  promote_sweep_scope promote_sweep_bounds_each_embedding_by_its_own_scope_node
        PASS  promote_sweep_scope promote_sweep_verification_uses_the_embeddings_own_scope_node
        PASS  promote_sweep_scope promote_sweep_retires_only_the_promoted_scope
```
**Green-for-the-right-reason check** (`--no-capture`, single test, 1 run / 445 skipped):
```
promote=Err(CasDrift { id: NodeId("github.com/hylla-io/sweep-verify-a@main/verification-probe"),
  detail: "1 open embedding rows still lack a live node after the sweep" }) target_embeddings=(1, 1) verification_embeddings=(1, 0)
```
That refusal is raised ONLY at `vector.rs:1006-1014`, i.e. only via `open_embeddings_without_live_node` — the verification correlation. The test does not pass against a stub.

**Findings**
- MAJOR (record shape, DL-316 → does not hold the seal): `EV-2-CORRELATION.sizing` = all zeros. Re-derived from the real diff: `prod_symbols 0 · prod_loc 0 · prod_files 0 · test_loc 187` (180 net new test lines + 7 doc lines rewritten). `test_loc` is wrong.
- MAJOR (record shape): `validation_plan[1]` baseline `"411 run / 411 passed"` is stale — actual selection is 446. Builder flagged it as MINOR; it is an owed record edit.
- MINOR: new test's primary oracle is bare `promote.is_err()`; the two rollback assertions `(1,1)`/`(1,0)` are satisfied by ANY rollback, so an unrelated failure would also pass. Today it is right for the right reason (observed above). Suggest pinning the `CasDrift` detail.
- MINOR: this QA node carries empty `paths`/`crates`/`unknowns` (normal for a qa node; noted, not owed).

**OWED NON-WRITABLE FIELD EDIT** (orchestrator applies, on `EV-2-CORRELATION`):
`sizing` → `{"prod_symbols": 0, "prod_loc": 0, "test_loc": 187, "prod_files": 0}`
`validation_plan[1]` → `BASELINE: 446 run / 446 passed / 0 failed. No red-by-design test remains in this crate.`

**Process notes.** No shell-I/O-preference instruction was received this session — reporting its ABSENCE as required. All file reads via `Read`, searches via `rg -n`; one accidental `rg -rn` (consumed `n` as a replacement, printing mangled output) was detected and its output discarded — the authoritative search was re-run with `rg -n`. No sockets bound. No git mutation attempted; `git hash-object` was DENIED by the subagent gate and I substituted the read-only `git ls-files -s` rather than working around it. Clippy/fmt deliberately not run (orchestrator's `cargo xtask ci` row).

Relevant paths: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/tests/promote_sweep_scope.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/src/vector.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/EV_2_CORRELATION_BUILD.md`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/29-2026-09-01-endpoint-validity/EV-2-CORRELATION.json`.
