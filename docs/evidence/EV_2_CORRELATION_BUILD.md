VERDICT: SUPPORTED

Implemented the verification-correlation guard in [promote_sweep_scope.rs](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage-libsql/tests/promote_sweep_scope.rs:678).

The construction uses one `node_id` in two scopes: closed in the embedding’s promoted scope and open in another artifact. A trigger reopens its embedding after candidate materialization. Correct verification detects the orphan and rolls back; broken correlation binds it to the wrong scope’s open twin and commits. A distinct ID could not expose this.

BLOCKING: none.

MAJOR: none.

MINOR: the recorded 411-test baseline is stale. The required full run selected 446 tests:

```text
Starting 446 tests across 14 binaries
Summary [   1.611s] 446 tests run: 446 passed, 0 skipped
```

All five falsifiers selected exactly 1 test, with 445 skipped.

Candidate correlation red:

```text
promote=Err(CasDrift { id: NodeId("github.com/hylla-io/sweep-correlate-a@main/twin"), detail: "open embedding row at 2000000 lies inside more than one node window: [2000000,3000000) and [2000000,HEAD)" }) target_node_close=Some(2000001) target_embeddings=(1, 1)

assertion `left == right` failed: the identity's embedding must be bounded by the node window in ITS OWN scope and retire with it, however many other scopes carry that identity
  left: (1, 1)
 right: (1, 0)

Summary [   0.029s] 1 test run: 0 passed, 1 failed, 445 skipped
```

Verification correlation red:

```text
promote=Ok(PromoteReport { committed_snapshot: Snapshot(3000000), rows_promoted: 0, residue_deleted: 0, other_working_bands: [], restamped_closes: 2 }) target_embeddings=(1, 0) verification_embeddings=(1, 1)

VERIFICATION CORRELATION: an embedding reopened after candidate classification must be refused even when the same node_id has an open node in another scope

Summary [   0.036s] 1 test run: 0 passed, 1 failed, 445 skipped
```

Caller-scope axes remained independently red:

```text
ARTIFACT AXIS: the orphan in another artifact must be untouched
  left: (1, 0)
 right: (1, 1)

BRANCH AXIS: the orphan on another branch of the SAME artifact must be untouched
  left: (1, 0)
 right: (1, 1)

SCOPE_KIND AXIS: the orphan at another scope_kind on the SAME coordinates must be untouched
  left: (1, 0)
 right: (1, 1)
```

Validation:

- Clean targeted fixture: 3 selected / 3 passed.
- `cargo fmt -p hylla-storage-libsql`: clean.
- Clippy with all targets/features and `-D warnings`: clean.
- Production source diff: empty.
- Probe blobs unchanged: `f1018ede…` and `98e60543…`.
- Every production mutation was restored; `vector.rs` is absent from final `git status --short`.

The shared worktree has unrelated concurrent changes outside this node’s scope; I preserved them. My only retained modification is the scoped test file.

Tools Used: `graphify` — located the fixture and production correlation relationships before verifying them directly in source.
