VERDICT: REFUTED

- BLOCKING — The required ordering mutation survived. Moving the mode match below `next_committed_snapshot` yielded:
  `Summary [ 25.441s] 518 tests run: 518 passed, 0 skipped`
  
  The oracle only checks node rows. `next_committed_snapshot` performs `get_artifact`, so the mutation violates “before every storage touch” while leaving the corpus empty. Current production ordering is correct, but the test does not prove it.

Other clauses held:

- Baseline: `Starting 518 tests across 1 binary`; `Summary [ 27.919s] 518 tests run: 518 passed, 0 skipped`.
- Fourth-mode mutation: selection count 0; compilation failed with `error[E0004]: non-exhaustive patterns: IngestMode::FalsifierFourth not covered`.
- Wire default is proven through JSON deserialization with `mode` omitted.
- The shared `published_nodes` helper returns nonempty rows in the Embeddings arm, so the empty assertion is non-vacuous.
- Over-refusing mutation: `Starting 1 test across 1 binary (517 tests skipped)`; `Summary [ 0.070s] 1 test run: 0 passed, 1 failed, 517 skipped`.
- Structural reaches the pipeline and fails distinctly with `MissingEmbeddingDeclaration`; Embeddings completes and publishes.

All mutations were restored. `git diff --exit-code -- crates/hylla-mcp/src/tools/ingest.rs` exited 0. Final `git status --short`:

```text
 M app/src-tauri/src/settings_cmds.rs
 M crates/hylla-fe-api/src/bin/devserver.rs
 M crates/hylla-llm/src/prompts/mod.rs
 M crates/hylla-runtime/src/routes.rs
 M crates/hylla-runtime/tests/production_compose.rs
 M crates/hylla-settings/src/harness.rs
 M crates/hylla-settings/src/migrate.rs
 M crates/hylla-settings/src/routes.rs
 M crates/hylla-settings/tests/routes_env_on_disk.rs
```

These are unrelated live-builder changes; the scoped file is clean. No instruction to prefer shell I/O over dedicated tools was received: ABSENT.