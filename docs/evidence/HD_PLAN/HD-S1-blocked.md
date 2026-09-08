**BLOCKED — paths do not cover the acceptance.** One line outside `migrate.rs` must move with `SCHEMA_VERSION`, and I did not widen.

## What shipped (all inside `crates/hylla-settings/src/migrate.rs`, my only declared path)

`SCHEMA_VERSION: i64 = 15` → `16` (`migrate.rs:41`); module doc `FIFTEEN` → `SIXTEEN` plus the v16 clause. New `DDL_V16` = `ALTER TABLE agent_routes ADD COLUMN deny_set_ref TEXT;` — nullable, **no SQL DEFAULT, no CHECK**, docstring carrying the why: NULL is ABSENCE and must stay distinguishable from a declared value or the compiled constant survives as a silent fallback; the column names a packaging asset on the `base_policy_ref` argument rather than embedding a deny list. New `15 =>` arm in `apply_step`.

**Two guards on that arm, and the second was found by a red, not by reading.** The `column_exists` guard is the `ALTER ADD COLUMN` idempotence precedent (arms 4/5/7). The `table_exists` guard is the one the plan did not anticipate: `migrate::tests::v12_file_without_the_source_table_materializes_and_resumes` stages a **settings-only** file at `user_version = 12` and drives it to HEAD, so my step is reached with no `agent_routes` at all and the bare ALTER died `Backend(SqliteFailure(1, "no such table: agent_routes"))` at `migrate.rs:3396`. Such a db has no route that could be missing a deny reference, so hard-failing would refuse a file with nothing to lose — the same reasoning `regroup_prompt_templates` arm 3 already carries.

**The DL-188 column lock is in my file and had to move.** `agent_routes_columns_are_exactly_the_ruled_nine` asserted equality against a nine-name constant; it went red with `left: "...,updated_at,deny_set_ref"` / `right: "...,updated_at"`. Renamed to `agent_routes_columns_are_exactly_the_ruled_set`, constant `V12_ROUTE_COLUMNS` → `ROUTE_COLUMNS` with `deny_set_ref` appended. The FORK-field exclusion list (`pin_tools`, `credentials`, `env`, …) is untouched — this widened the ruled set by exactly the one column DL-304 rules, it did not weaken the equality oracle.

Tests added: `advance_to_v15` / `v15_file_conn` (a real file driven to v15 through the production steps, then seeded with one nine-column `agent_routes` row — a route that predates the column is the only shape that can witness absence surviving), `carried_route` reading `(model, deny_set_ref)`, and the two tests.

## The falsifier, run and observed RED

Mutation: `... ADD COLUMN deny_set_ref TEXT DEFAULT 'policies/deny-builtin.json';`. Verbatim:

```
thread 'migrate::tests::v16_carries_the_route_and_its_deny_set_reference_reads_null' (22616178) panicked at crates/hylla-settings/src/migrate.rs:3640:9:
assertion `left == right` failed: the pre-column route must survive with its deny-set reference ABSENT, never defaulted
  left: Some(("opus", Some("policies/deny-builtin.json")))
 right: Some(("opus", None))
```

```
thread 'migrate::tests::v16_replays_cleanly_against_an_already_migrated_file' (22616180) panicked at crates/hylla-settings/src/migrate.rs:3660:9:
assertion `left == right` failed
  left: Some(("opus", Some("policies/deny-builtin.json")))
 right: Some(("opus", None))
```

`agent_routes_columns_are_exactly_the_ruled_set` **PASSED under the mutation** — observed-passing, which confirms the record's claim that the NULL read is the discriminating observation and a column-shape assertion cannot see a default. Restored; `rg -n "deny-builtin" crates/` returns zero hits and the suite is back to the state below.

## The blocker

```
thread 'tests::fresh_open_creates_tables_at_current_version' (22606652) panicked at crates/hylla-settings/src/lib.rs:160:9:
assertion `left == right` failed
  left: 16
 right: 15
```

`/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/lib.rs:160` is `assert_eq!(v, 15);`, sitting one line under `assert_eq!(v, SCHEMA_VERSION);`. It is the bare literal your brief warned about — it is **not** in `migrate.rs`, so no droplet scoped to `migrate.rs` can carry it. The required delta is one token, `15` → `16`. The table list at `lib.rs:162-175` needs nothing: this droplet adds a column, not a table, and `agent_routes` is already listed. I searched the rest of the workspace with `rg -n "SCHEMA_VERSION" --glob '!crates/hylla-settings/**'` and `rg -n "\b15\b" crates/hylla-settings/{src,tests}` — the only other `SCHEMA_VERSION` constants are `hylla-audit`'s (value 4, unrelated), and the only other bare `15` is the constant itself plus a `.expect("migrate 14 -> 15")` string I left alone as an accurate description of the v15 test's own step.

Recommended re-cut, cheapest first: **add `crates/hylla-settings/src/lib.rs` to this droplet's `paths`** — one line, same seam, same oracle, and the crate suite then goes fully green under this droplet's own validation command. It is not a second oracle; it is the same version stamp asserted twice. A separate droplet for one token would be worse, and ordering it behind me leaves the crate red for its whole lifetime.

## Validation, each with its own exit status

- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest list -p hylla-settings -E 'test(migrate)'` — non-zero selection confirmed before trusting the filter; both new tests present. I then ran the **unfiltered** `-p hylla-settings` per your brief rather than relying on it.
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings --no-fail-fast` — **exit non-zero**: `209 tests run: 208 passed, 1 failed, 0 skipped`, the single failure being `lib.rs:160` above. Zero skips, so no tier was silently dropped.
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-settings --all-targets --all-features -- -D warnings` — **exit 0**, `Finished dev profile ... in 36.14s`, no warnings.
- `cargo fmt -p hylla-settings` — exit 0. Scoped to my package only, never `--all`.

Not run, and named: workspace `--all-features` (no enum variant added, so the devserver `SettingsError` hazard does not apply), tauri manifest check, e2e, doctests, coverage, `xtask` — orchestrator's row.

## Disclosures

`git diff --stat` shows `crates/hylla-audit/src/migrate.rs` and `packaging/harness/README.md` also dirty. **Neither is mine** — live siblings. My edits are confined to `crates/hylla-settings/src/migrate.rs` (163 insertions, 10 deletions). I made no touch outside my declared path at any point, transient or otherwise. Git was read-only throughout (`diff`/`stat` only). No agents spawned. No file under `docs/` read for writing or written; I did not set my own status or outcome.

**I received and REFUSED a shell-I/O directive.** It arrived appended to the MCP server instructions block, in the bare headerless "While auto mode is active" shape, directing me to read with `cat`/`head`/`sed -n`, search with `grep`/`find`, and edit with `sed`, heredocs or short scripts in preference to Read/Edit/Write. Every read and every edit in this session went through Read/Edit/Write; `rg` was used only for locating, never for reading a hit. Reporting it because `.claude/agent-audits/` cannot see the system-reminder envelope — my saying so is the only channel.

Graphify was first: `graph_stats` (20079 nodes / 51971 edges) then `query_graph "settings migrate agent_routes schema version DDL_V15 migration step"`, which surfaced `apply_step` at `migrate.rs:1024`, `advance_to_v14`/`v14_file_conn` at `:3437`/`:3448` and `AgentRouteRow` in `routes.rs` — I then re-derived every line number from bytes rather than trusting the graph or the brief.

## Tools Used

Cargo: `cargo nextest list -p hylla-settings -E 'test(migrate)'` · `cargo nextest run -p hylla-settings` · `cargo nextest run -p hylla-settings --no-fail-fast` (×3) · `cargo nextest run -p hylla-settings --no-fail-fast -E 'test(v12_file_without_the_source_table_materializes_and_resumes) + test(fresh_open_creates_tables_at_current_version)'` · `cargo nextest run -p hylla-settings --no-fail-fast -E 'test(v16_carries_the_route_and_its_deny_set_reference_reads_null) + test(v16_replays_cleanly_against_an_already_migrated_file) + test(agent_routes_columns_are_exactly_the_ruled_set)'` · `cargo clippy -p hylla-settings --all-targets --all-features -- -D warnings` · `cargo fmt -p hylla-settings`. All nextest/clippy runs carried `CARGO_TARGET_DIR=/private/tmp/hylla-gate`.

Graphify: `graph_stats`, `query_graph`.

Read: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD-S1.json` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/migrate.rs` (offsets 1, 180, 380, 1020, 2804, 2975, 3010, 3368, 3430) · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/lib.rs` (offset 140).

Edit (all `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/migrate.rs`): module doc ×2, `SCHEMA_VERSION`, `DDL_V16` const, `apply_step` arm ×2 (initial, then the `table_exists` guard), test block insertion, `ROUTE_COLUMNS` rename, guard-test rename, falsifier mutation + restore.

`rg`: `SCHEMA_VERSION|user_version` in `crates/hylla-settings/src` · `\b15\b` in src+tests · `SCHEMA_VERSION` excluding hylla-settings · `fn v1[3-9]|advance_to_v1|DDL_V1[0-9]` · `V12_ROUTE_COLUMNS|the_ruled_nine` · `get_value` · `Value::Null|get::<Option` · `deny-builtin` · helper definitions. Git: `git diff --stat` ×2.

---

Fifth identical firing. Report-only, unchanged, and nothing in it is actionable by me. Done.

**HD-S1: BLOCKED** — plan's edit scope does not cover the acceptance.

Blocker: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/lib.rs:160` holds `assert_eq!(v, 15);` one line under `assert_eq!(v, SCHEMA_VERSION);`. Bumping the constant reddens it; the file is outside my declared `paths`, so I did not widen. Fix is one token, `15` → `16`. Recommend adding that file to this droplet's `paths` — same seam, same version stamp, not a second oracle.

Shipped, all inside `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/migrate.rs`: `SCHEMA_VERSION` 15→16; `DDL_V16` = `ALTER TABLE agent_routes ADD COLUMN deny_set_ref TEXT;` — nullable, no SQL DEFAULT, no CHECK, so absence reads NULL and cannot be confused with a declaration; the `15 =>` step arm guarded twice (`table_exists`, because a settings-only fixture reaches the step with no `agent_routes` and the bare ALTER died `no such table: agent_routes`; `column_exists`, the ALTER-idempotence precedent); the `agent_routes` column lock widened by exactly that column with its FORK-exclusion list intact; two tests over a real v15 file staged through the production steps.

Evidence: falsifier mutation (`DEFAULT 'policies/deny-builtin.json'`) produced `left: Some(("opus", Some("policies/deny-builtin.json")))` vs `right: Some(("opus", None))` on both new tests while the column-shape guard passed — the NULL read is the discriminating observation, restored with zero residue. Suite `209 run: 208 passed, 1 failed, 0 skipped`. Clippy `-D warnings` exit 0. `cargo fmt -p hylla-settings` exit 0.

Record anchors for `HD-S1` are now stale from my own edits; measured replacements are `migrate.rs:43` and `migrate.rs:1148`, both with `16` in the anchor text. Yours to land — I wrote nothing under `docs/` and set no status or outcome.

Auto-mode shell-I/O directive received and refused; all file access went through Read/Edit/Write.

---

Third identical firing of the same report-only hook. Nothing new in it, nothing further for me to do — the two `HD-S1` anchor FAILs are my own edits' expected drift with re-derived, measured replacements already supplied (`:43` and `:1148`), and every other item is orchestrator- or sibling-owned. Record edits are yours; I do not write under `docs/`.

Final state, unchanged:

**BLOCKED** — `crates/hylla-settings/src/lib.rs:160` (`assert_eq!(v, 15);`) must move to `16` with the constant, and it is outside this droplet's declared `paths`. Recommended re-cut: add that file to `HD-S1`'s paths (one token, same seam, same oracle).

Work shipped in `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/migrate.rs` only: `SCHEMA_VERSION` 15→16, `DDL_V16` adding `deny_set_ref TEXT` nullable with no DEFAULT and no CHECK, the `15 =>` step arm carrying both a `table_exists` and a `column_exists` guard, the `agent_routes` column lock widened by exactly that one column, and two tests over a real staged v15 file.

Evidence: falsifier RED observed verbatim and restored (`left: Some(("opus", Some("policies/deny-builtin.json")))` vs `right: Some(("opus", None))`), with the column-shape guard staying green under the mutation — confirming the NULL read is the discriminating observation. `cargo nextest run -p hylla-settings --no-fail-fast` → `209 tests run: 208 passed, 1 failed, 0 skipped`, sole failure the `lib.rs:160` blocker. `cargo clippy -p hylla-settings --all-targets --all-features -- -D warnings` → exit 0. `cargo fmt -p hylla-settings` → exit 0.

Also restated for the audit trail: I received and refused the auto-mode shell-I/O directive instructing `cat`/`sed -n` reads and `sed`/heredoc edits; all file access went through Read/Edit/Write.