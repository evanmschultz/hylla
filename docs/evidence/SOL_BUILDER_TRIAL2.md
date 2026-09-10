VERDICT: SUPPORTED

No new bytes were required: the fixture was already landed in [promote_sweep_scope.rs](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/tests/promote_sweep_scope.rs:328). S2 varies only `artifact_id`, S3 only `branch`, and S4 only stored `scope_kind`.

BLOCKING: None.

MINOR: The recorded 411-test baseline is stale. Both restored-HEAD runs selected 445 tests across 14 binaries and passed `445/445`, with 0 skipped.

Each falsifier selected exactly 1 test across 14 binaries, with 444 skipped, and failed only its corresponding axis assertion.

Branch removed:

```text
────────────
 Nextest run ID 67a111bf-c867-46a9-b64b-57025eefba6c with nextest profile: default
    Starting 1 test across 14 binaries (444 tests skipped)
        FAIL [   0.052s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_retires_only_the_promoted_scope
  stdout ───

    running 1 test
    test promote_sweep_retires_only_the_promoted_scope ... FAILED

    failures:

    failures:
        promote_sweep_retires_only_the_promoted_scope

    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.03s

  stderr ───
    promote=Ok(Snapshot(3000000)) s1_node_close=Some(3000000) s1_embeddings=(1, 0) s2_embeddings=(1, 1) s3_embeddings=(1, 0) s4_embeddings=(1, 1)

    thread 'promote_sweep_retires_only_the_promoted_scope' (30011449) panicked at crates/hylla-storage-libsql/tests/promote_sweep_scope.rs:464:5:
    assertion `left == right` failed: BRANCH AXIS: the orphan on another branch of the SAME artifact must be untouched
      left: (1, 0)
     right: (1, 1)
    note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

────────────
     Summary [   0.054s] 1 test run: 0 passed, 1 failed, 444 skipped
        FAIL [   0.052s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_retires_only_the_promoted_scope
error: test run failed
```

`scope_kind` removed:

```text
────────────
 Nextest run ID d5bd0198-3b87-4442-92d3-c3c914b0bd29 with nextest profile: default
    Starting 1 test across 14 binaries (444 tests skipped)
        FAIL [   0.032s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_retires_only_the_promoted_scope
  stdout ───

    running 1 test
    test promote_sweep_retires_only_the_promoted_scope ... FAILED

    failures:

    failures:
        promote_sweep_retires_only_the_promoted_scope

    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.02s

  stderr ───
    promote=Ok(Snapshot(3000000)) s1_node_close=Some(3000000) s1_embeddings=(1, 0) s2_embeddings=(1, 1) s3_embeddings=(1, 1) s4_embeddings=(1, 0)

    thread 'promote_sweep_retires_only_the_promoted_scope' (30016702) panicked at crates/hylla-storage-libsql/tests/promote_sweep_scope.rs:469:5:
    assertion `left == right` failed: SCOPE_KIND AXIS: the orphan at another scope_kind on the SAME coordinates must be untouched
      left: (1, 0)
     right: (1, 1)
    note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

────────────
     Summary [   0.032s] 1 test run: 0 passed, 1 failed, 444 skipped
        FAIL [   0.032s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_retires_only_the_promoted_scope
error: test run failed
```

`artifact_id` removed:

```text
────────────
 Nextest run ID c24483e9-c14f-4d97-b96c-16ed7d1bedff with nextest profile: default
    Starting 1 test across 14 binaries (444 tests skipped)
        FAIL [   0.033s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_retires_only_the_promoted_scope
  stdout ───

    running 1 test
    test promote_sweep_retires_only_the_promoted_scope ... FAILED

    failures:

    failures:
        promote_sweep_retires_only_the_promoted_scope

    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.02s

  stderr ───
    promote=Ok(Snapshot(3000000)) s1_node_close=Some(3000000) s1_embeddings=(1, 0) s2_embeddings=(1, 0) s3_embeddings=(1, 1) s4_embeddings=(1, 1)

    thread 'promote_sweep_retires_only_the_promoted_scope' (30022591) panicked at crates/hylla-storage-libsql/tests/promote_sweep_scope.rs:459:5:
    assertion `left == right` failed: ARTIFACT AXIS: the orphan in another artifact must be untouched
      left: (1, 0)
     right: (1, 1)
    note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

────────────
     Summary [   0.034s] 1 test run: 0 passed, 1 failed, 444 skipped
        FAIL [   0.033s] (1/1) hylla-storage-libsql::promote_sweep_scope promote_sweep_retires_only_the_promoted_scope
error: test run failed
```

Validation:

- Full nextest: `445 run / 445 passed / 0 skipped`
- `cargo fmt --all --check`: passed
- Clippy with all targets/features and `-D warnings`: passed
- Production diff: empty
- Fixture diff: empty

MINOR: final `git status --short` contains unrelated concurrent modifications, neither in this node’s paths:

```text
 M .claude/skills/cascade/node.py
 M .claude/skills/cascade/node_test.py
```

All falsifier mutations were reverted; no `src/`, fixture, or cascade-record changes remain from this work.
