VERDICT: **SUPPORTED** — node `PG-A4-build-qa-proof`, target `PG-A4` @ `1ef845b8`. 0 BLOCKING · 0 MAJOR · 3 MINOR · 2 record-drift observations. **No node record written** (per your constraint); report is text only.

Graphify: `graph_stats` (20079 nodes) + `query_graph` — graph has **no `prompt_groups` node**; stale vs `1ef845b8`. Located by bytes thereafter.

**PASTED SUITE OUTPUT (VERBATIM tail, `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings`, exit 0):**
```
     Summary [   1.664s] 207 tests run: 207 passed, 0 skipped
```
Filter-selects-zero guard — the two new tests confirmed present and firing:
```
    Starting 3 tests across 4 binaries (204 tests skipped)
        PASS [   0.021s] (1/3) hylla-settings tests::fresh_open_creates_tables_at_current_version
        PASS [   0.028s] (2/3) hylla-settings migrate::tests::v15_replays_cleanly_and_leaves_the_carried_template_rows_alone
        PASS [   0.028s] (3/3) hylla-settings migrate::tests::v15_registry_table_exists_with_its_declared_shape
     Summary [   0.028s] 3 tests run: 3 passed, 204 skipped
```

**1. Registry vs v13 key table — distinction is REAL in the schema. VERIFIED.**
`migrate.rs:555-559` `DDL_V15` → `prompt_groups(name TEXT PRIMARY KEY NOT NULL, updated_at TEXT NOT NULL)` — keyed on the NAME alone. `migrate.rs:438-444` v13 `prompt_templates_v13` → `PRIMARY KEY (prompt_group, node_type, action)`; `migrate.rs:526-531` v14 `summary_granularity` → `PRIMARY KEY (prompt_group, node_type)`. Three distinct tables, three distinct keys. Live shape locked by `table_key_ordinals` at `migrate.rs:3482-3486` asserting `[("name",1),("updated_at",0)]`.

**2. Replay-safe — MECHANISM (not the claim). VERIFIED, two layers.**
(a) **Version gate, not DDL idempotency:** `migrate.rs:1169-1184` `let mut v = current; while v < SCHEMA_VERSION`. On an already-current file `current == 15`, so the loop body never executes and replay is a structural no-op. Stamp and DDL commit in ONE transaction (`:1171-1174`), so no reader sees a migrated schema at the old version.
(b) **Rolled-back-step re-entry:** if the step tx drops before commit the version is unstamped and step 14 re-runs; `CREATE TABLE IF NOT EXISTS` (`migrate.rs:556`) makes that clean — unlike v5/v6/v8 `ALTER ADD COLUMN`, which need `column_exists`.
*Coverage limit (MINOR-1):* `v15_replays_cleanly…` (`migrate.rs:3495-3510`) calls `migrate` twice, which exercises **(a) only**. Layer (b) rests on the SQL keyword and is unexercised. Not a defect for this step (additive DDL), but the record should not read as if the test covers both.

**3. The three plan-QA specifics — RE-DERIVED.**
- **Live-connection read, not the DDL string: SUPPORTED, with a precision correction (MINOR-2).** Shape read is `PRAGMA table_info` on the live conn — `table_key_ordinals`, `migrate.rs:3076-3089`, called on `db.conn()` at `:3482`. **Existence** is *not* a PRAGMA: `table_present` (`migrate.rs:2589-2598`) queries `sqlite_master`. Both are live-catalog reads on the migrated connection, so the property holds; "runs a PRAGMA" is imprecise about the existence half.
- **Bare literal moved with the constant: VERIFIED.** `lib.rs:159-160` — `assert_eq!(v, SCHEMA_VERSION); assert_eq!(v, 15);`. It FIRES: bumping `SCHEMA_VERSION` without touching `lib.rs` fails `:160`. Note it is inside `mod tests` (`lib.rs:@@ -157 mod tests`), i.e. a test-side lock, not a production literal — clause 3's wording implies production.
- **`SCHEMA_VERSION` = 15: VERIFIED.** `migrate.rs:41` `pub const SCHEMA_VERSION: i64 = 15;`, arm `14 =>` at `migrate.rs:1100-1103`, gap comment updated to `== 15` at `:1104`, module doc "FIFTEEN" at `:10`, v15 clause at `:25-26`.

**4. `error.rs` `{prompt_group:?}` — STILL TRUE, and OUT OF SCOPE for PG-A4. MINOR-3, owned by PG-A4c.**
`crates/hylla-settings/src/error.rs:22-24` renders all three fields with `{:?}`. The asymmetry is the TYPE, not the format spec: `prompt_group: crate::ProfileName` (`error.rs:28`), a newtype with **derived** `Debug` (`profile_name.rs:59-60` `#[derive(Debug, …)] pub struct ProfileName(String);`), so it prints `ProfileName("x")` while the `String` siblings print `"x"`. Ownership: PG-A4 `paths` = `migrate.rs` + `lib.rs` only (`PG-A4.json:16-19`); `PG-A4c.json:16-19` `paths` = `error.rs` + `prompt.rs`. Route it to PG-A4c; it is not a PG-A4 finding.

**Universal-clause tiering (METHODOLOGY §2.9).** Acceptance clause 2 reads universal — "every pre-existing `prompt_templates` row". Its instrument **ENUMERATES**: `raw_prompt_rows` (`migrate.rs:3156-3162`, all five columns) compared against a `before` snapshot over `V12_SEED`, three rows (`migrate.rs:3034-3038`), with `assert_eq!(before.len(), V12_SEED.len())` at `:3501`. That is a GUARD, not an oracle for arbitrary row content. **Adequate here** — a DDL step is row-agnostic, so a table-rebuilding mutation disturbs all rows uniformly and three rows discriminate it — but the clause should be read as scoped to the seeded fixture, not to any corpus.

**Record drift (for the orchestrator, not written by me):**
- `PG-A4.json:10` `"status": "in_progress"`, `outcome: null` — work landed `1ef845b8` 9h ago. Record still disagrees with bytes.
- **Sizing, re-derived from the real diff** vs planner (`PG-A4.json:29-34`): planner `prod_symbols 5 / prod_loc 110 / test_loc 130 / prod_files 1`. Actual added lines: `migrate.rs` +116 total, split **prod ≈ 35** (27 in the DDL hunk, of which 21 are rustdoc; 4 in the `apply_step` arm; 1 `SCHEMA_VERSION`; 3 module-doc) and **test ≈ 81** (79 in the `mod tests` hunk + 2 in `lib.rs`, both inside `mod tests`). New prod symbols: **1** (`DDL_V15`) plus one modified constant and one new match arm. `prod_files` **1** — matches. Drift is downward on every count; reported as telemetry, not a finding (DL-241).

**Rustdoc register:** `DDL_V15`'s doc (`migrate.rs:535-554`) is dense/telegraphic, states WHY (no `CHECK`, no `DEFAULT`, no FK, and the reason for each), carries no date/round/DL narrative. Conforms to HYLLA §8.

**Refusal report:** I received **no** instruction to read with `cat`/`head`/`sed -n` or write with `sed`/heredocs — the shell-I/O attachment did not appear in this session (expected: this persona holds neither `Edit` nor `Write`, so the gate cannot deliver it). Nothing refused. No file mutated, no git mutation, no `docs/` write.

**Mutation that would settle a question (not performed, read-only lane):** deleting the `IF NOT EXISTS` from `DDL_V15:556` and forcing a step rollback would discriminate replay layer (b); no current test does.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/migrate.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/lib.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/error.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/profile_name.rs`

---

Hook context noted — report-only, and none of it changes my verdict.

Scope check: the 121 problems reported are cascade-record integrity failures on `PG-SEAL` and the `*-plan-qa-*-r2` nodes — **not** on `PG-A4` or `PG-A4-build-qa-proof`, and not on any byte I graded. My verdict rests on `1ef845b8`'s diff and the executed suite, neither of which the record graph affects.

Two items to route upward, unwritten by me (I hold no `docs/` write and `complete` is terminal):

1. **`PG-SEAL` is COMPLETE over 18 unsatisfied blockers**, six of which (`PG-{A,B,C,D}-plan-qa-falsification-r2`, `PG-{C,D}-plan-qa-proof-r2`, `PG-plan-qa-falsification-r2`) are still `pending` with no outcome. That is the DL-212 barrier lifted without the lens — **it is the same class of defect as the one that put me here**: `PG-A4.json:10` read `pending`/`in_progress` while its work was already committed. A seal that reads COMPLETE releases every builder behind it, so this is BLOCKING at the cascade level even though PG-A4's own bytes are clean.
2. **`PG-A4.json:10` still `"status": "in_progress"`, `outcome: null`** at HEAD, nine hours after `1ef845b8` landed. Orchestrator owns the transition.

VERDICT unchanged: **SUPPORTED** · `PG-A4-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 3 MINOR on the droplet (replay layer (b) untested; "PRAGMA" imprecise for the `sqlite_master` existence read; `{prompt_group:?}` asymmetry owned by `PG-A4c`, not PG-A4). Suite: `207 tests run: 207 passed, 0 skipped`, with the two v15 tests confirmed firing under a 3-selection filter.

---

Same hook context, unchanged. Nothing further to add — verdict stands.

VERDICT: **SUPPORTED** · node `PG-A4-build-qa-proof` · target `PG-A4` @ `1ef845b8` · 0 BLOCKING, 0 MAJOR, 3 MINOR.

Suite: `207 tests run: 207 passed, 0 skipped`; the two v15 tests confirmed firing under a 3-selection filter (not a zero-select).

Findings and evidence are in my previous two messages. No node record written (per your constraint), no file mutated, no git mutation. Two items owed to the orchestrator: reopen `PG-SEAL` (COMPLETE over 18 unsatisfied blockers), and transition `PG-A4.json:10` off `in_progress`.