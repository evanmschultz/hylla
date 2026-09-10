Verification complete. Re-derived everything against real bytes and ran the named suite.

**VERDICT: SUPPORTED** · node `HC-R3-2-build-qa-proof` · target `HC-R3-2` · 0 BLOCKING, 1 MAJOR, 2 MINOR

Per the brief's standing rules I did **not** write/modify anything under `docs/` and did not record my own outcome — the orchestrator lands it. No shell-I/O-preferring directive was received this session (reporting its absence as required).

**Graphify-first:** `graph_stats` (21130 nodes / 54358 edges), `query_graph` on the settings workflow-repo topic, `get_neighbors migrate()` (returned an ambiguity across 3 `migrate.rs` files — resolved by reading bytes).

**Diff read myself** — `git show 784060bb`, exactly the 3 declared `paths`, no out-of-scope code:
- `crates/hylla-settings/src/composite.rs` (new, 331 lines)
- `crates/hylla-settings/src/migrate.rs` (+45/-4)
- `crates/hylla-settings/src/lib.rs` (+4/-1)

**Per-criterion evidence (all line numbers re-derived):**

1. *composite_row_survives_the_real_migration_chain* — SUPPORTED. `composite.rs:200-220` opens via `SettingsDb::open_in_memory` (`lib.rs:134-139`, which calls `migrate::migrate`); `migrate` is a step loop `while v < SCHEMA_VERSION` at `migrate.rs:1255` with **no fresh-install shortcut**, so the table only exists because the chain ran. Asserts `got.body == body` and `user_version == SCHEMA_VERSION`. Fires: a stub returning `None` dies at `.expect("some")`.
2. *GUARD composite_list drains / reports truncation* — SUPPORTED at GUARD tier. `composite.rs:140-152` delegates to `util::list_drained` (`util.rs:72`), identical shape to `workflow_list`. **Cited `crates/hylla-settings/src/workflow.rs:127` resolves exactly** — `pub async fn workflow_list(` is at line 127. Test `composite.rs:266-282` asserts both directions (`!all.truncated` and `capped.truncated`), so an always-false stub reddens.
3. *GUARD no CHECK over name, no SQL DEFAULT* — SUPPORTED at GUARD tier, correctly labelled a guard with a stated coverage limit. DDL at `migrate.rs:620-626`: `name TEXT PRIMARY KEY NOT NULL` — no `CHECK`, no `DEFAULT`. Step arm `16 => tx.execute_batch(DDL_V17)` at `migrate.rs:1185-1187`; `SCHEMA_VERSION: i64 = 17` at `migrate.rs:46`. Test `composite.rs:229-259` inserts `UNANTICIPATED_NAME = "ᚦorbjörn's tri-fold review ⚙ 2"` and asserts every `PRAGMA table_info` `dflt_value` is `Null`, with `saw_name` proving the probe reached the column (a positive control on itself).

**Falsifier discrimination (SUSPECTED — static, I am read-only and hold no `Edit`):** F1 (`DDL_V17` → `Ok(())`) reddens clause 1 at `composite_upsert` with no-such-table, and cannot red at setup instead, since `open_in_memory` succeeds without the table. F2 (`CHECK (name IN ('judge','fusion'))`) reddens clause 3's opaque-name insert while leaving clause 1 green — the builder deliberately held `UNANTICIPATED_NAME` apart from the oracle's `"judge"` (`composite.rs:175-178`), which is exactly what makes the two falsifiers distinct.

**Gate output (pasted, `CARGO_TARGET_DIR=/private/tmp/hylla-gate`):**

```
$ cargo nextest run -p hylla-settings
     Summary [   2.489s] 221 tests run: 221 passed, 0 skipped

$ cargo nextest run -p hylla-settings -E 'test(composite)'
    Starting 6 tests across 4 binaries (215 tests skipped)
        PASS [   0.019s] (1/6) hylla-settings composite::tests::invalid_json_body_rejected_by_check
        PASS [   0.026s] (2/6) hylla-settings composite::tests::composite_row_survives_the_real_migration_chain
        PASS [   0.025s] (3/6) hylla-settings composite::tests::upsert_preserves_created_at
        PASS [   0.027s] (4/6) hylla-settings composite::tests::opaque_name_stores_and_the_column_defaults_to_nothing
        PASS [   0.027s] (5/6) hylla-settings composite::tests::list_drains_and_reports_truncation
        PASS [   0.030s] (6/6) hylla-settings composite::tests::delete_reports_whether_a_row_went
     Summary [   0.032s] 6 tests run: 6 passed, 215 skipped
```

Clippy/fmt/coverage deliberately NOT run here — orchestrator's `cargo xtask ci` row per METHODOLOGY §5.1.

**Findings:**

- **MAJOR — sizing is all zeros on both records.** `HC-R3-2.json:28-33` and `HC-R3-2-build-qa-proof.json:24-29` both carry `prod_symbols/prod_loc/test_loc/prod_files = 0`, while `HC-R3-2.json` `validation_plan[1]` states the basis and names 7 symbols. Re-derived from the real diff: **prod_symbols 7** (`CompositeRow`, `composite_upsert`, `composite_get`, `composite_delete`, `composite_list`, `row_to_composite`, `DDL_V17`), **prod_loc ≈ 216** (composite.rs 1-168 non-test + migrate.rs 45 + lib.rs 3), **test_loc ≈ 164** (composite.rs 169-331 + the `16→17` literal at lib.rs:167), **prod_files 3**. Record-shape gap, does not hold the seal (DL-316). *OWED NON-WRITABLE FIELD EDIT* — orchestrator to set on `HC-R3-2`: `--prod-symbols 7 --prod-loc 216 --test-loc 164 --prod-files 3`.
- **MINOR — acceptance clause 3's stated instrument understates what shipped.** The clause says "an inspection of the shipped DDL string"; the actual instrument is a live `PRAGMA table_info` over the migrated connection plus a real insert (`composite.rs:232-258`), which reaches strictly more (it would also catch a CHECK added outside the `DDL_V17` literal). Wording drift only; the guard is stronger than claimed, never weaker.
- **MINOR — a docstring claims a precedence no shipped code implements.** `composite.rs:8-10` and `migrate.rs:598-600` state the resolvable library is `shipped ∪ stored` with "STORED WINS ON NAME". `rg` over the tree finds **zero consumers** of `composite_upsert`/`composite_get`/`composite_list`/`composite_delete` outside `composite.rs`; the only other hits are `lib.rs:49` (the re-export) and `lib.rs:182` (the table-name list in the migration test). Enabling language, not a false guarantee, but the precedence itself is unbuilt.

**UNKNOWN routed upward (not guessed):** which sibling droplet owns the resolver that makes `shipped ∪ stored` real. Until it lands, this store is a mechanism, not a shipped capability — do not let the two MINOR docstrings be read as evidence that override-by-name works.

Relevant files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/composite.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/migrate.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/lib.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/workflow.rs`
