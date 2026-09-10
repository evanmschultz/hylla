VERDICT: SUPPORTED

BLOCKING: none.  
MAJOR: none.  
MINOR: none.

Implemented the missing verification twins in [promote_sweep_scope.rs](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/tests/promote_sweep_scope.rs:668):

- One `verification-probe` identity now exists under the promoted triple plus artifact-, branch-, and scope-kind-only twins.
- The branch twin is `sweep-verify-a@draft`.
- The corpus twin is relocated onto `(sweep-verify-a, main)`.
- Losing any correlation column now finds an open wrong-scope node with the same `node_id`; a distinct ID could never create that match.
- The existing three caller-scope assertions and fixture are untouched.

Executed proof:

- Pre-fix branch mutation: 1 selected / 1 passed / 445 skipped.
- Pre-fix `scope_kind` mutation: 1 selected / 1 passed / 445 skipped.
- Repaired fixture, unmutated: 1 selected / 1 passed / 445 skipped.
- Post-fix branch mutation: 1 selected / 1 failed / 445 skipped.
- Post-fix `scope_kind` mutation: 1 selected / 1 failed / 445 skipped.
- Full suite: 446 selected / 446 passed / 0 skipped.
- `cargo fmt -p hylla-storage-libsql`: passed.
- Clippy, all targets/features with `-D warnings`: passed.

Branch falsifier red output:

```text
────────────
 Nextest run ID 120621bb-3ece-4a19-96ae-cc069bfeb5b9 with nextest profile: default
    Starting 1 test across 14 binaries (445 tests skipped)
        FAIL [   0.054s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_verification_uses_the_embeddings_own_scope_node
  stdout ───

    running 1 test
    test promote_sweep_verification_uses_the_embeddings_own_scope_node ... FAILED

    failures:

    failures:
        promote_sweep_verification_uses_the_embeddings_own_scope_node

    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.04s

  stderr ───
    promote=Ok(PromoteReport { committed_snapshot: Snapshot(3000000), rows_promoted: 0, residue_deleted: 0, other_working_bands: [], restamped_closes: 2 }) target_embeddings=(1, 0) verification_embeddings=(1, 1)

    thread 'promote_sweep_verification_uses_the_embeddings_own_scope_node' (30289446) panicked at crates/hylla-storage-libsql/tests/promote_sweep_scope.rs:855:5:
    VERIFICATION CORRELATION: an embedding reopened after candidate classification must be refused even when the same node_id has an open node in another scope
    note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

────────────
     Summary [   0.055s] 1 test run: 0 passed, 1 failed, 445 skipped
        FAIL [   0.054s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_verification_uses_the_embeddings_own_scope_node
error: test run failed
```

`scope_kind` falsifier red output:

```text
────────────
 Nextest run ID 747c8002-c8da-44f2-beb0-584f45725ad3 with nextest profile: default
    Starting 1 test across 14 binaries (445 tests skipped)
        FAIL [   0.050s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_verification_uses_the_embeddings_own_scope_node
  stdout ───

    running 1 test
    test promote_sweep_verification_uses_the_embeddings_own_scope_node ... FAILED

    failures:

    failures:
        promote_sweep_verification_uses_the_embeddings_own_scope_node

    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.03s

  stderr ───
    promote=Ok(PromoteReport { committed_snapshot: Snapshot(3000000), rows_promoted: 0, residue_deleted: 0, other_working_bands: [], restamped_closes: 2 }) target_embeddings=(1, 0) verification_embeddings=(1, 1)

    thread 'promote_sweep_verification_uses_the_embeddings_own_scope_node' (30293556) panicked at crates/hylla-storage-libsql/tests/promote_sweep_scope.rs:855:5:
    VERIFICATION CORRELATION: an embedding reopened after candidate classification must be refused even when the same node_id has an open node in another scope
    note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

────────────
     Summary [   0.051s] 1 test run: 0 passed, 1 failed, 445 skipped
        FAIL [   0.050s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_verification_uses_the_embeddings_own_scope_node
error: test run failed
```

Final guards:

- Production source diff: empty.
- Probe hashes: `f1018ede99508abc98dee435b558fe92a3cbeee5`, `98e6054362a0830adec18631e7acc7f867ae52f3`.
- No cascade record was modified.
- Final `git status --short`:

```text
 M app/tests/e2e/settled-summary.spec.ts
 M crates/hylla-storage-libsql/tests/promote_sweep_scope.rs
```

The app test modification appeared concurrently and was not touched; the only retained change from this work is the declared fixture file.
