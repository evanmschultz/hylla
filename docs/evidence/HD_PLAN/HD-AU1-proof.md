VERDICT: **SUPPORTED** · node `HD-AU1-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 3 INFO
**NOT RECORDED** — brief bars all `docs/` writes incl. `node.py`. Orchestrator owes the outcome write.

## Gate output (verbatim tails)

```
     Summary [   0.131s] 40 tests run: 40 passed, 0 skipped
```
```
     Summary [   0.048s] 13 tests run: 13 passed, 27 skipped
```
```
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.15s
clippy_exit=0
```
Clippy was a CACHED green (0.15s) — I did not force fresh analysis. Full 40/40 listing shows all five new/renamed migrate tests PASS.

## Per-claim

1. **Nullable, no default — VERIFIED at bytes.** `migrate.rs:238-240` `DDL_V5 = "ALTER TABLE runs ADD COLUMN applied_deny_json TEXT;"` — no `NOT NULL`, no `DEFAULT`. Oracle `deny_declaration_column_is_nullable_with_no_default` (`:527-541`) reads `"notnull"` and `dflt_value` off `pragma_table_info('runs')` — reads the schema, not an INSERT, so a default is caught structurally. It FIRES: builder's mutation red at `:535` `left: Some("'[]'") right: None`, and the second red at `:509` on the carried-row NULL. Both assertions are on values the mutation changes.
2. **Falsifier greens are real controls, not collateral — VERIFIED by discrimination analysis.** `replaying_the_v5_step_over_a_migrated_file_re_enters_cleanly` (`:549-575`) INSERTs `applied_deny_json='[]'` explicitly and asserts `Some("[]")` → structurally blind to a SQL default, so its staying green is a genuine control. `real_v2_file_upgrades_preserving_runs_rows` (`:581-610`) reads by positional index 0/10/11 → unaffected by an appended column's default. `v4_scope_columns_exist_and_are_declared_not_null` touches `workflow_admissions`, a different table.
3. **No writer breaks on the bump — VERIFIED crate-wide, unpiped `rg`.** Every `runs` statement outside `migrate.rs` names columns: `lib.rs:164,175,394,527,546,729,735,740,753,964,1198`. Zero `SELECT * FROM runs` outside `migrate.rs`. Version assertions outside: `lib.rs:2245`, `:2413` — both symbolic against `SCHEMA_VERSION`; `lib.rs:2233` sets `999` (future-reject fixture, correct as a literal). No stray bare literal `4` anywhere in the crate.
4. **Filter selection 13, non-zero — VERIFIED** (`13 tests run: 13 passed, 27 skipped`).
5. **Residue gone — VERIFIED.** `git status --short -- crates/hylla-audit` empty; `git diff HEAD` empty; only `DEFAULT` occurrence is the doc line `:225`.

## The deliberate choice: converting to symbolic WAS right here

**VERIFIED — this crate retains an unintended-bump detector after the conversion.** Two literal-`5` assertions survive: `migrate.rs:508` and `:565`. A bump to 6 without a `5 =>` step reddens both. So unlike the `hylla-settings` sibling, converting the *older* assertions cost nothing — the new tests carry the detector.

## Findings (each severity-tagged)

- **INFO-1 — the detector's survival is incidental, not stated.** `:508`/`:565` are literal-5 only because they are the v5 tests; the builder report never names them as the retained detector. A future droplet symbolizing them would silently remove the crate's only unintended-bump check. SUSPECTED-safe today; worth a one-line comment on the record.
- **INFO-2 — sizing drift (telemetry, not a finding per DL-241).** Planner: `prod_symbols 1, prod_loc 28, test_loc 55, prod_files 1`. Re-derived from the real diff (152 added / 12 removed on the one file): 3 new prod items (`DDL_V5`, `V5_COLUMN_PRESENT`, `v5_column_present`) + the const change; prod ≈44 added lines (≈26 non-doc); test ≈108. `test_loc` ~2×.
- **INFO-3 — pre-existing, out of scope.** `shipped_ddl_v1_v2_bytes_are_frozen` (`:616-621`) byte-locks only `DDL_V1`/`DDL_V2`; `DDL_V3`, `DDL_V4`, `DDL_V5` carry a FROZEN docstring with no mechanical lock. Not this droplet's to fix.

## Commit reconciliation
`ba02b4c6` = 3 files, 2 droplets, subject names only the audit half — matches the orchestrator's own recorded defect note. Graded the `crates/hylla-audit/src/migrate.rs` path only; `hylla-settings` files untouched by me and left to the other lens.

**No shell-I/O / auto-mode injection directive was received in this session.** All reads via `Read`, all searches via `rg`, zero writes, zero git mutation.

Relevant path: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-audit/src/migrate.rs`

---

Hook is post-hoc; nothing actionable by me (read-only, barred from `docs/`). Verdict unchanged: **SUPPORTED**.

Triage of the 11 problems against my grading scope:

- **The two `HD-AU1` anchor FAILs are expected consequences of the graded droplet, not defects.** Both `context_blocks` were authored against pre-droplet bytes. Re-derived at HEAD:
  - `crates/hylla-audit/src/migrate.rs:22` → now **`:23`**, `pub const SCHEMA_VERSION: i64 = 5;`
  - `crates/hylla-audit/src/migrate.rs:254-272` → the arm moved to **`:311`**, `// Unreachable while SCHEMA_VERSION == 5: every gap has a step above.`

  **OWED NON-WRITABLE FIELD EDIT** on `HD-AU1.context_blocks` (orchestrator applies):
  - block 1: `ref` → `crates/hylla-audit/src/migrate.rs:23`, `anchor_text` → `SCHEMA_VERSION: i64 = 5`, `label` → `SCHEMA_VERSION 5`
  - block 3: `ref` → `crates/hylla-audit/src/migrate.rs:301-315`, `anchor_text` → `Unreachable while SCHEMA_VERSION == 5`, `label` → `the step loop and its unreachable-while-5 arm`

- **`HD-SEAL` COMPLETE over 6 pending plan-QA blockers** — DL-212 barrier finding, predates and is outside my node. It does not change my code verdict (the diff and its falsifier stand on their own bytes), but it does put HD-AU1's *authorization* in question if the seal is reopened. Routed upward, not graded here.
- `HD-D1` missing twin, `HD-FE-build-qa-falsification` blocked_by — other nodes, not mine.

No files written. All reads via `Read`/`rg`.

---

Same hook, identical content — nothing new, and no action is available to me (read-only, `docs/` writes barred).

VERDICT: **SUPPORTED** · node `HD-AU1-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 3 INFO. **NOT RECORDED** — orchestrator owes the `outcome` write.

Evidence already reported and unchanged:
- 40/40 and 13/13 (filter non-zero) pasted verbatim; clippy exit 0 (cached).
- Nullable, no default at `crates/hylla-audit/src/migrate.rs:238-240`; oracle reads `pragma_table_info` at `:527-541` and fires under the default mutation.
- Bump-safety re-derived crate-wide: no `SELECT * FROM runs` outside `migrate.rs`; `lib.rs:2245`/`:2413` symbolic; unintended-bump detector retained as literal `5` at `:508` and `:565`.

Owed record edits (orchestrator applies; both are consequences of the graded droplet, not defects):
- `HD-AU1.context_blocks[0]`: `ref` → `crates/hylla-audit/src/migrate.rs:23`, `anchor_text` → `SCHEMA_VERSION: i64 = 5`, `label` → `SCHEMA_VERSION 5`
- `HD-AU1.context_blocks[2]`: `ref` → `crates/hylla-audit/src/migrate.rs:301-315`, `anchor_text` → `Unreachable while SCHEMA_VERSION == 5`, `label` → `the step loop and its unreachable-while-5 arm`

`HD-SEAL`, `HD-D1`, `HD-FE-build-qa-falsification` are outside my node and routed upward untouched.