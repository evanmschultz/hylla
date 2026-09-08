VERDICT: SUPPORTED · node `HD-S2-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 3 MINOR

GRAPHIFY-FIRST: `graph_stats` (20079 nodes) + `query_graph "AgentRouteRow routes_set deny_set_ref settings agent routes"`. Graph is PRE-change (`AgentRouteRow` fields end at `routes.rs:L58`, no `deny_set_ref` node) — used to locate only; all facts below re-derived from bytes.

SHELL-I/O DIRECTIVE: **NOT received** this session. No instruction preferring `cat`/`sed`/heredoc reached me. All file I/O via `Read`; all search via `rg`. No writes anywhere, none under `docs/`.

## Gate output — pasted, both commands

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings \
  -E 'test(routes) + binary(routes_env_on_disk) + test(migrate::tests)'
...
        PASS [   0.017s] (45/63) hylla-settings routes::tests::deny_set_reference_is_never_normalized
        PASS [   0.020s] (48/63) hylla-settings routes::tests::deny_set_reference_round_trips_and_absent_stays_distinct_from_empty
        PASS [   0.058s] (49/63) hylla-settings migrate::tests::v16_carries_the_route_and_its_deny_set_reference_reads_null
        PASS [   0.056s] (50/63) hylla-settings migrate::tests::v16_replays_cleanly_against_an_already_migrated_file
        PASS [   0.020s] (51/63) hylla-settings routes::tests::route_columns_index_contract
        PASS [   0.027s] (63/63) hylla-settings::routes_env_on_disk refused_route_env_name_reaches_no_byte_while_an_accepted_name_does
     Summary [   0.186s] 63 tests run: 63 passed, 148 skipped
[exited with code 0]
```
**SELECTION COUNT: 63 selected / 63 passed / 148 skipped. Builder's 63/63 CONFIRMED.** Non-zero, and both new tests are in the selection by name.

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-settings --all-targets --all-features -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.17s
[exited with code 0]
```
VERIFIED exit 0, zero diagnostics. Caveat: 0.17s = fully cached replay of the builder's own run in the same standing dir; no source changed since (`git status --short` clean of these paths). Not re-derived from a cold build — lenses are live elsewhere and a `clean -p` would force their rebuilds.

Did NOT run: hylla-runtime / hylla-llm / hylla-mcp / app/src-tauri / workspace — per brief.

## Diff read myself — `git show a3aa22e5`
9 files, +224/−6. Code: `routes.rs` +112/−6; `devserver.rs` +6; `settings_cmds.rs` +3; `runtime/src/routes.rs`, `runtime/tests/production_compose.rs`, `settings/src/harness.rs`, `settings/src/migrate.rs`, `settings/tests/routes_env_on_disk.rs` +1 each. Plus `docs/evidence/DG_PLANQA/HD-S2-builder.md` +98.

### 1. Absent-vs-empty is real END TO END — VERIFIED
- WRITE, `crates/hylla-settings/src/routes.rs:104-108`: `match &route.deny_set_ref { Some(declared) => Value::Text(declared.clone()), None => Value::Null }`. `Some("")` → `Value::Text("")` = empty TEXT; `None` → SQL NULL. No coalesce at the bind.
- SQL, `:246-262`: `ROUTE_COLUMNS` gains `deny_set_ref` in position 9; `?10` bound; upsert arm sets `deny_set_ref = excluded.deny_set_ref`.
- READ, `:276`: `let deny_set_ref: Option<String> = row.get(9)?;` — driver-level NULL→`None`, no `unwrap_or_default`, no `.unwrap_or`. `rg 'unwrap_or_default|coalesce|COALESCE' routes.rs` → zero hits on this path.
- Both read paths use `row_to_route`: `routes_get` `:138`, `routes_list` `:187`. No second mapping.
- Column ordering locked against a REAL row's `column_name` by `route_columns_index_contract` (`:547-566`), which passed — so position 9 is `deny_set_ref` on the driver, not just in the string.
- EXECUTED discrimination: `deny_set_reference_round_trips_and_absent_stays_distinct_from_empty` (`:409-455`) writes three routes, asserts `Some("packaging/lagom/deny/enricher.toml")`, `None`, `Some("")`, plus an explicit `assert_ne!(read_absent, read_empty)`. Passed. Re-derived by me, not inherited.
- ON-DISK leg: `migrate::tests::v16_carries_the_route_and_its_deny_set_reference_reads_null` (`migrate.rs:3624-3647`) opens a real `tempfile` v15 `settings.db`, migrates, and asserts `(model, None)` — NULL reaching a file read, not defaulted. Column DDL `migrate.rs:589` `ALTER TABLE agent_routes ADD COLUMN deny_set_ref TEXT;` — nullable, no SQL DEFAULT, so `None` cannot be resurrected as `""`.

### 2. No-normalization guard is genuinely byte-level — VERIFIED
`deny_set_reference_is_never_normalized`, `routes.rs:462-486`. Literal is `"packaging/lagom/deny sets/u\u{308}nicode ref.toml"` — `u` + U+0308 COMBINING DIAERESIS, DECOMPOSED, so an NFC pass fuses to U+00FC and the byte length changes. Carries all three GUARD elements: separator `/`, interior space, non-ASCII. Assertion is `assert_eq!(read.as_bytes(), declared.as_bytes())` where `declared` is the SOURCE literal, not a re-normalized copy of the read — so a normalizing layer goes red. It FIRES against real state (value comes back out of libsql, not from the local variable). No screen is applied to this field in `routes_set` (`:86-109` calls only `check_route_key` and `reject_non_name_env_names`, neither touching `deny_set_ref`).
Note: for Rust `String`/`&str`, `==` IS byte equality, so `as_bytes()` is equivalent rather than strictly stronger — the load-bearing part is the DECOMPOSED literal, which is present.

### 3. Coverage limit stated AND TRUE — VERIFIED
Docstring `routes.rs:401-407`: "COVERAGE LIMIT: persistence round-trip fidelity only. It says nothing about whether any spawn path honours the reference." TRUE by exhaustive search: `rg 'deny_set_ref' crates app xtask` — every occurrence outside `crates/hylla-settings` is a literal `deny_set_ref: None` (`devserver.rs:1657,1916,2000,2099`; `runtime/src/routes.rs:611`; `production_compose.rs:137`; `settings_cmds.rs:774`). **Zero readers exist anywhere.** The limit understates nothing and overstates nothing.

### 4. Struct-literal set re-derived — CLAIM CONFIRMED, no eleventh site
`rg -n 'AgentRouteRow\s*\{' crates app xtask`, then discarding fn-signature false positives (`-> AgentRouteRow {`). Construction sites: `routes.rs:278` (`row_to_route`), `routes.rs:363` (`sample`) — inside the defining file — plus TEN outside it:
`settings/src/migrate.rs:2906` · `settings/src/harness.rs:955` · `settings/tests/routes_env_on_disk.rs:195` · `runtime/src/routes.rs:601` (inside `cfg(test)`) · `runtime/tests/production_compose.rs:127` · `fe-api/src/bin/devserver.rs:1645, 1906, 1990, 2089` · `app/src-tauri/src/settings_cmds.rs:762`.
All ten carry the new field in the diff. **No eleventh.** Every site falls inside HD-S2's declared `paths`. Closure argument: `#[derive(Debug, Clone, PartialEq, Eq)]` at `routes.rs:27` — **no `Deserialize`, no `Default`** — so there is no runtime construction path that could evade the compiler; a missed site is necessarily a compile break, and `--all-features` + the tauri manifest cover the two blind surfaces.

## Residual scoping — I AGREE it is out of scope here
Upsert `:262` writes `deny_set_ref` unconditionally while `devserver.rs into_row` (`:1657`) and `settings_cmds.rs from_wire_route` (`:774`) construct `None`, each with a why-comment. Correctly scoped OUT of HD-S2: (a) HD-S2's acceptance is persistence round-trip only and holds no observable a wire-field addition would satisfy; (b) neither `AgentRouteWire` has a deny-set field, so there is presently nothing to drop and nothing that CAN be cleared — no writer sets `Some` on any production path (item 3's exhaustive search); (c) the clearing becomes reachable only when HD-A mints a writer, which is where it is recorded. Scope is right.

## Findings

**MINOR-1 — record/report says "real libsql file" for the oracle; it is in-memory.** `open_seeded()` (`routes.rs:331-337`) is `SettingsDb::open_in_memory()`. HD-S2 `validation_plan[3]` states "the test writes both rows to a real libsql file", and the builder's comment says "written to a real seeded libsql db". Same engine, same SQL, so the NULL/`""` distinction is unaffected, and the on-disk leg is separately covered by `v16_carries_the_route_and_its_deny_set_reference_reads_null` on a `tempfile`. Accuracy of the record's prose only; no code consequence.

**MINOR-2 — sizing drift (telemetry, not a finding per DL-241).** Planner: `prod_symbols 1 · prod_loc 25 · test_loc 55 · prod_files 1`. Re-derived from the diff: `prod_symbols 1` (the field) ✓; `prod_files 3` (`routes.rs`, `devserver.rs into_row`, `settings_cmds.rs from_wire_route`) vs 1; `prod_loc ≈36` (field+docstring 16, bind 5, SQL/columns 6, read 3, two consumer `None` blocks 6) vs 25; `test_loc ≈93` (two new tests ~85 + 8 one-line literals) vs 55. Direction and magnitude are within reviewability; reported for the drift signal.

**MINOR-3 — commit carries a file outside HD-S2's `paths`.** `a3aa22e5` includes `docs/evidence/DG_PLANQA/HD-S2-builder.md` (+98). The builder's comment states it did not write to `docs/`, so this is presumably the orchestrator's own evidence promotion folded into the same commit. Flagged only so the effect-level compare does not attribute it to the builder; no shipped code outside scope.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/routes.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/migrate.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-fe-api/src/bin/devserver.rs` · `/Users/evanschultz/Developer/hylla/hylla/main/app/src-tauri/src/settings_cmds.rs`

I did not write, create or modify any file under `docs/`, did not run `node.py`, and did not set my own status or outcome.