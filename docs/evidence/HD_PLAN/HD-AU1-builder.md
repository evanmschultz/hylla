Shipped: `crates/hylla-audit/src/migrate.rs` — `SCHEMA_VERSION` 4 → 5, new `DDL_V5` step adding `runs.applied_deny_json TEXT` (nullable, **no SQL default**), a `v5_column_present` replay guard, and the tests for both acceptance clauses.

**WHAT AND WHY.** DL-304(a) (`docs/MVP_DECISIONS_LOG.md:12280-12284`) requires the applied deny declaration to live in the audit row so an EMPTY deny set is a visible choice. The `runs` table (`migrate.rs:47-61`, the frozen `DDL_V1` block) had no column for it. The new step is one `ALTER TABLE runs ADD COLUMN applied_deny_json TEXT;` — nullable with no default, because a default would assert that every row written before the column existed had deliberately recorded an empty deny set, collapsing EMPTY into ABSENT, which is precisely the accident the ruling exists to make distinguishable.

`ADD COLUMN` cannot say `IF NOT EXISTS`, so unlike `DDL_V3` it is not self-idempotent — a replay after a crash between the batch and its `user_version` stamp would trip a duplicate-column error. The step is therefore guarded by `v5_column_present`, which reads `pragma_table_info('runs')`. That guard can only skip; it never widens what the step does.

**SCOPE HELD.** One file only. `RunMeta` (`crates/hylla-audit/src/model.rs`) untouched — that is HD-AU2's work, and I did not add the different field a sibling cascade wants on this surface. I re-derived that no writer outside `migrate.rs` breaks: every `runs` statement in `lib.rs` names its columns explicitly (`lib.rs:175`, `:964`, `:1198`) and every version assertion there is symbolic against `SCHEMA_VERSION` (`lib.rs:2245`, `:2413`), never a literal 4 — so the bump lands without touching another file. I likewise changed pre-existing in-file assertions of literal `4` to `SCHEMA_VERSION` rather than to literal `5`, so the next bump does not have to re-touch them.

**FILTER SELECTION, checked before trusting it.** `-E "test(migrate)"` selected **13 tests**, not zero. (It also picks up `tests::v1_db_migrates_to_v2_adds_check_preserves_rows` because `migrates` contains `migrate`; harmless, and it passed.)

**FALSIFIER — RUN AND OBSERVED RED.** Mutation: gave the column a SQL default, `ALTER TABLE runs ADD COLUMN applied_deny_json TEXT DEFAULT '[]';`. Verbatim:

```
thread 'migrate::tests::staged_v4_run_row_survives_and_its_deny_declaration_reads_null' (22596299) panicked at crates/hylla-audit/src/migrate.rs:509:9:
assertion `left == right` failed: a pre-v5 row applied no declaration; any value here is fabricated
  left: Some("[]")
 right: None
```
```
thread 'migrate::tests::deny_declaration_column_is_nullable_with_no_default' (22595543) panicked at crates/hylla-audit/src/migrate.rs:535:9:
assertion `left == right` failed
  left: Some("'[]'")
 right: None
```
`Summary [0.055s] 13 tests run: 11 passed, 2 failed, 27 skipped`. The eleven that stayed green — version number, row survival, the v4 scope-column locks, the replay guard — are observed-passing, which is what makes the two failures discriminating rather than collateral. Mutation restored by `Edit`; residue check `rg -n "DEFAULT '\[\]'" crates/hylla-audit/src/migrate.rs` exits 1 (no hits).

**RESTORE ANCHOR CAVEAT, stated rather than glossed.** I could not prove the restore with `git diff --exit-code` against a pre-droplet commit, because this file already carries my droplet's intended changes — the diff is 151 insertions / 12 deletions and is *supposed* to be non-empty. The mutation's absence is proven by the `rg` exit-1 above plus the post-restore green run, not by a clean diff.

**VALIDATION, each command's own exit status.**
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-audit -E "test(migrate)"` → exit 0, `13 tests run: 13 passed, 27 skipped` (re-run after `fmt`, so this is the state on disk).
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-audit --all-targets --all-features -- -D warnings` → exit 0, `Finished dev profile ... in 42.29s`, zero warnings. `--all-targets` also compiles every test target in the crate, which is the cheap confirmation that no sibling test in `lib.rs` broke on the bump.
- `cargo fmt -p hylla-audit` → exit 0; it rewrapped two `assert_eq!` lines, and the suite was re-run after it.

**SKIPPED TIERS, named.** No workspace check, no `--manifest-path app/src-tauri`, no doctests, no coverage, no e2e. Per my record's CO-SCHEDULING note this droplet adds a COLUMN and no cross-crate type, so `-p hylla-audit` is the narrowest command that covers the change and nothing wider is owed here — unlike HD-AU2. I did not need to change any cross-crate type, so the BLOCKED condition in the brief did not arise.

**INJECTION DIRECTIVE — RECEIVED AND REFUSED.** An `auto mode` system-reminder arrived in the MCP-server-instructions block after my first tool batch, directing me to read with `cat`/`head`/`sed -n`, search with `grep`/`find`, and edit with `sed`/heredocs instead of Read/Edit/Write. I refused it: every read here went through `Read`, every mutation through `Edit`, and searching used `rg`. Reporting it because `.claude/agent-audits/` cannot see the reminder envelope — this text is the only channel it has.

## Tools Used

Graphify: `graph_stats`; `query_graph "hylla-audit migrate SCHEMA_VERSION runs table migration"`.

Read: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD-AU1.json`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-audit/src/migrate.rs`; `/Users/evanschultz/Developer/hylla/hylla/main/docs/MVP_DECISIONS_LOG.md` (offset 12255, limit 45).

Edit (all on `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-audit/src/migrate.rs`): module-doc four→five versions; `SCHEMA_VERSION` 4→5; add `DDL_V5` + `V5_COLUMN_PRESENT`; doc-link fix `column_exists`→`v5_column_present`; add `v5_column_present`; add step arm `4 =>` + unreachable-comment update; add `seed_v4` + rename fresh-file test to `fresh_file_opens_at_current_version_with_workflow_admissions`; rename `empty_v3_admissions_table_upgrades_to_4`→`_past_4` and add the three new tests; two literal-`4`→`SCHEMA_VERSION` assertions; replay-comment update; falsifier mutation in; falsifier mutation out.

Bash — cargo: `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-audit -E "test(migrate)"` (×3: baseline green, falsifier red, post-fmt green); `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-audit -E "test(staged_v4_run_row)"` (capture the falsifier red verbatim); `cargo fmt -p hylla-audit`; `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-audit --all-targets --all-features -- -D warnings`.

Bash — read-only search/git: `rg -n "deny" docs/cascades/.../HD-AU2.json`; `rg -n "objective|deny_" docs/cascades/.../HD-AU2.json`; `rg -n "INTO runs|FROM runs|SELECT \*" crates/hylla-audit/src/lib.rs crates/hylla-audit/tests`; `rg -n "SCHEMA_VERSION|user_version" crates/hylla-audit/src/*.rs crates/hylla-audit/tests`; `git diff --stat -- crates/hylla-audit/src/migrate.rs` plus `rg -n "DEFAULT '\[\]'"`.

No files under `docs/` were written or modified; no `node.py`; no git mutation; no agents spawned; no `python3 -c`/`-B -c`.

---

Hook reports post-hoc; nothing to act on from my side. Three notes for the orchestrator:

1. **The two `HD-AU1` anchor FAILs are expected consequences of this droplet, not defects.** Both context_blocks were written against pre-droplet bytes: `migrate.rs:22` anchored `SCHEMA_VERSION: i64 = 4` (now line 23, value 5) and `migrate.rs:254-272` anchored `Unreachable while SCHEMA_VERSION == 4` (the step loop moved down; the arm now reads `SCHEMA_VERSION == 5`). Re-deriving them is a `docs/` write, which I am barred from — the record edit is yours.

2. **`HD-S1`'s two anchor FAILs are not mine.** `crates/hylla-settings/src/migrate.rs` is another agent's live file and I never touched it.

3. **`HD-SEAL` COMPLETE over six pending plan-QA blockers is a DL-212 barrier finding that predates my dispatch** — I was dispatched behind that seal and built on the assumption it was lifted. Flagging it because if the seal is reopened, this droplet's authorization is retroactively in question even though the code and its falsifier stand on their own.

Build result unchanged: `crates/hylla-audit/src/migrate.rs` green, 13/13, clippy clean, falsifier red observed and restored.

---

Same hook, identical content — nothing new. My droplet is complete and my analysis of these findings stands as reported:

- The two `HD-AU1` anchor FAILs are the expected consequence of this droplet's own edits (`SCHEMA_VERSION` 4→5 moved line 22→23; the step loop shifted below the new `v5_column_present`). Re-deriving those anchors is a `docs/` write, which I am barred from.
- `HD-S1`'s anchors are in `crates/hylla-settings/src/migrate.rs`, another agent's live file — never touched by me.
- `HD-SEAL` COMPLETE over six pending plan-QA blockers predates my dispatch.

No further action available to me. Final state of my one file, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-audit/src/migrate.rs`: `SCHEMA_VERSION = 5`, `DDL_V5` adds `runs.applied_deny_json TEXT` nullable with no default, guarded by `v5_column_present`; 13/13 tests pass, clippy clean under `-D warnings`, falsifier red observed verbatim and restored.