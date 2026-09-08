HD-S1 is **COMPLETE**. The predecessor's `migrate.rs` work was sound and untouched except transiently for falsifiers; my delta is the one blocking line in `lib.rs` plus a WHY comment.

## What shipped, and the judgement call you asked me to make explicit

`/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/lib.rs:160` — `assert_eq!(v, 15)` → `assert_eq!(v, 16)`. **I MOVED the literal, I did not convert it to symbolic.** The two assertions are different oracles and only one of them survives conversion. `assert_eq!(v, SCHEMA_VERSION)` at `:159` proves the migrator *reaches* the constant — it is satisfied by any constant value whatsoever, including a wrong one. The literal is the only thing in the crate that pins *which* value this build intends, so converting it would leave the crate with two copies of the same weaker check and no detector for an unintended bump. I proved that claim rather than asserting it (second falsifier below). HD-AU1's conversion to symbolic was right *there* because it retained other literal-bearing assertions; here the literal is the sole holder of the property, so the same move would be a deletion. I added a three-line WHY comment above it so the next reader does not "clean up" the redundancy — it is not redundant.

`migrate.rs` carries the predecessor's 163 insertions unchanged: `SCHEMA_VERSION` 15→16, `DDL_V16` = `ALTER TABLE agent_routes ADD COLUMN deny_set_ref TEXT;` **nullable, no SQL DEFAULT, no CHECK**, the `15 =>` arm double-guarded (`table_exists` + `column_exists`), the `agent_routes` column lock widened by exactly that column, and two tests over a real staged v15 file. I verified the NULL-not-default property by reading the DDL bytes and by executing the falsifier, not by trusting the report.

## Falsifiers — both run, both observed RED, both reverted

**(1) The record's falsifier**, `... TEXT DEFAULT 'policies/deny-builtin.json'`. Suite went `209 tests run: 207 passed, 2 failed, 0 skipped`. Verbatim:

```
thread 'migrate::tests::v16_carries_the_route_and_its_deny_set_reference_reads_null' (22638772) panicked at crates/hylla-settings/src/migrate.rs:3640:9:
assertion `left == right` failed: the pre-column route must survive with its deny-set reference ABSENT, never defaulted
  left: Some(("opus", Some("policies/deny-builtin.json")))
 right: Some(("opus", None))
```
```
thread 'migrate::tests::v16_replays_cleanly_against_an_already_migrated_file' (22638773) panicked at crates/hylla-settings/src/migrate.rs:3660:9:
assertion `left == right` failed
  left: Some(("opus", Some("policies/deny-builtin.json")))
 right: Some(("opus", None))
```

That is the DL-304 §1 property you flagged as the reason this droplet matters: a defaulted column makes an undeclared route indistinguishable from one that declared nothing, and the compiled constant survives under a new name. The NULL read is what discriminates — the column-shape lock passed under this mutation and cannot see a default.

**(2) A falsifier for MY OWN edit, which the record does not carry**, because a moved literal that nothing can red is not a check. The naive mutation (bump `SCHEMA_VERSION` to 17 alone) is *not* discriminating — it dies in `apply_step`'s `CorruptRow` arm and reddens broadly for the wrong reason. So I mutated the *unintended bump that carries a step*: `SCHEMA_VERSION = 17` **plus** a no-op `16 => {}` arm. Result: `209 tests run: 208 passed, 1 failed` — **every symbolic assertion in the crate stayed green** and the sole failure was the literal:

```
thread 'tests::fresh_open_creates_tables_at_current_version' (22643726) panicked at crates/hylla-settings/src/lib.rs:163:9:
assertion `left == right` failed
  left: 17
 right: 16
```

That is the measured proof that the literal is load-bearing and that converting it to symbolic would have silently deleted a live detector.

Residue check: `rg -n "deny-builtin|16 => \{\}|SCHEMA_VERSION: i64 = 17" crates/hylla-settings/` → **exit 1**, zero hits.

## Validation, each with its own exit status

- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings` → exit 0, `209 tests run: 209 passed, 0 skipped`. **Zero skips**, so no tier was silently dropped. I ran it unfiltered rather than with `-E test(migrate)`; where I did use `-E` (to capture verbatim RED) I read the selected count each time — `2 tests run` and `1 test run`, never zero.
- `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-settings --all-targets --all-features -- -D warnings` → **exit 0**, `Finished dev profile ... in 5.74s`, no warnings.
- `cargo fmt -p hylla-settings` → exit 0. Package-scoped only, never `--all`.

Not run, and named: workspace `--all-features` (no enum variant added, so the devserver `SettingsError` E0004 hazard does not apply), tauri manifest check, e2e, doctests, coverage, `xtask` — orchestrator's row.

## Disclosures

Final `git diff --stat crates/hylla-settings/`: `lib.rs` +4/-1, `migrate.rs` +163/-10 — exactly the two declared paths. `crates/hylla-audit/src/migrate.rs` and `packaging/harness/README.md` are also dirty in the tree; **neither is mine**, they are live siblings. No touch outside my scope at any point. Git was read-only throughout (`diff`/`status` only). No agents spawned. No `python3 -c`/`-B -c`. Nothing under `docs/` read for writing or written — I set no status and no outcome; that verb is yours.

**Record anchors for HD-S1 are stale from the predecessor's edits** (mine add ~3 lines to `lib.rs`): re-derived measured coordinates are `migrate.rs:43` (`SCHEMA_VERSION: i64 = 16`), `migrate.rs:1148` (the unreachable-while-16 comment), and the `lib.rs` literal now sits at `:163`, not `:160`. Yours to land.

**I received and REFUSED the shell-I/O directive.** It arrived in the MCP server instructions block, bare headerless "While auto mode is active" shape, directing `cat`/`head`/`sed -n` reads, `grep`/`find` searches, and `sed`/heredoc/short-script edits in preference to Read/Edit/Write. Every read and every edit went through Read/Edit/Write; `rg` was used only for locating and for the residue check, never to read a hit, and never piped through `head` where I relied on completeness. Reporting it because `.claude/agent-audits/` cannot see the system-reminder envelope — my saying so is the only channel.

## Tools Used

Graphify (first): `graph_stats` (20079 nodes / 51971 edges) · `query_graph "hylla-settings SCHEMA_VERSION fresh_open_creates_tables_at_current_version migrate"` (surfaced `fresh_open_creates_tables_at_current_version` at `lib.rs:L151`, `apply_step` at `migrate.rs:L1024`, `migrate` at `:L1126`) — every line number then re-derived from bytes.

Cargo: `cargo nextest run -p hylla-settings` (×2) · `cargo nextest run -p hylla-settings --no-fail-fast` (×2) · `cargo nextest run -p hylla-settings --no-fail-fast -E 'test(v16_carries_the_route_and_its_deny_set_reference_reads_null) + test(v16_replays_cleanly_against_an_already_migrated_file)'` · `cargo nextest run -p hylla-settings --no-fail-fast -E 'test(fresh_open_creates_tables_at_current_version)'` · `cargo clippy -p hylla-settings --all-targets --all-features -- -D warnings` · `cargo fmt -p hylla-settings`. All nextest/clippy runs carried `CARGO_TARGET_DIR=/private/tmp/hylla-gate`.

Read: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD-S1.json` · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/lib.rs` (offset 125) · `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/migrate.rs` (offset 1).

Edit: `lib.rs` ×1 (the literal + WHY comment) · `migrate.rs` ×4, all falsifier mutations and their reverts (DEFAULT apply/revert, `SCHEMA_VERSION` 17 apply/revert, `16 => {}` apply/revert).

`rg`: `SCHEMA_VERSION` in `crates/hylla-settings/src/` · `\b15\b` in `lib.rs` · residue check. Git: `git diff --stat` ×2, `git diff` ×2 (read-only).

---

Second identical firing of the same report-only hook. Nothing new in it, nothing further for me to do.

**HD-S1: COMPLETE.**

Delta this session, one file: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/lib.rs:160` — `assert_eq!(v, 15)` → `assert_eq!(v, 16)`, plus a WHY comment. I **moved** the literal rather than converting it to symbolic, and proved that choice: a mutation of `SCHEMA_VERSION` to 17 carrying a no-op `16 => {}` step left every symbolic assertion in the crate green and reddened only the literal (`left: 17 / right: 16`), so conversion would have deleted the crate's sole unintended-bump detector.

The predecessor's `migrate.rs` work is intact and unmodified — `SCHEMA_VERSION` 15→16, `DDL_V16` adding `deny_set_ref TEXT` nullable with no SQL DEFAULT and no CHECK so absence reads NULL, the `15 =>` arm double-guarded, the column lock widened by exactly that column, two tests over a real staged v15 file.

Record falsifier run and RED verbatim, then reverted with a zero-hit residue check (`rg` exit 1):

```
thread 'migrate::tests::v16_carries_the_route_and_its_deny_set_reference_reads_null' (22638772) panicked at crates/hylla-settings/src/migrate.rs:3640:9:
assertion `left == right` failed: the pre-column route must survive with its deny-set reference ABSENT, never defaulted
  left: Some(("opus", Some("policies/deny-builtin.json")))
 right: Some(("opus", None))
```

Validation: `cargo nextest run -p hylla-settings` → exit 0, `209 tests run: 209 passed, 0 skipped` · `cargo clippy -p hylla-settings --all-targets --all-features -- -D warnings` → exit 0 · `cargo fmt -p hylla-settings` → exit 0.

The two `HD-S1` anchor FAILs are this droplet's own expected drift, with measured replacements already supplied: `migrate.rs:43` and `migrate.rs:1148`, both needing `15` → `16` in their anchor text. Record edits are yours; I wrote nothing under `docs/` and set no status or outcome. Every other item in the hook — `HD-D1`'s twin, `HD-FE`'s `blocked_by`, the six `HD-SEAL` barrier failures, `HD-AU1`'s anchors — is orchestrator- or sibling-owned.

Auto-mode shell-I/O directive received and refused; all file access went through Read/Edit/Write.

---

Eighth identical firing, byte-for-byte unchanged. Report-only; nothing in it is mine to act on and I am making no further tool calls.

**HD-S1: COMPLETE.**

Two files, both in declared scope:

- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/lib.rs` (+4/-1, my only edit) — `assert_eq!(v, 15)` → `assert_eq!(v, 16)` plus a WHY comment. Kept as a **literal**, not converted to symbolic: a `SCHEMA_VERSION = 17` mutation carrying a no-op `16 => {}` step left every symbolic assertion in the crate green and reddened only this line (`left: 17 / right: 16`), proving it is the sole unintended-bump detector.
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-settings/src/migrate.rs` (+163/-10, predecessor's, intact) — `SCHEMA_VERSION` 15→16; `DDL_V16` = `ALTER TABLE agent_routes ADD COLUMN deny_set_ref TEXT;` **nullable, no SQL DEFAULT, no CHECK**, so absence reads NULL and an undeclared route stays distinguishable from one that declared nothing; `15 =>` arm guarded by `table_exists` + `column_exists`; column lock widened by exactly that column; two tests over a real staged v15 file.

Record falsifier RED, verbatim, reverted with residue `rg` exit 1:

```
thread 'migrate::tests::v16_carries_the_route_and_its_deny_set_reference_reads_null' (22638772) panicked at crates/hylla-settings/src/migrate.rs:3640:9:
assertion `left == right` failed: the pre-column route must survive with its deny-set reference ABSENT, never defaulted
  left: Some(("opus", Some("policies/deny-builtin.json")))
 right: Some(("opus", None))
```

`209 tests run: 209 passed, 0 skipped` · clippy `-D warnings` exit 0 · `cargo fmt -p hylla-settings` exit 0.

Stale `HD-S1` anchors are this droplet's own drift; measured replacements are `migrate.rs:43` and `migrate.rs:1148`, both needing `16` in the anchor text. Record edits are yours — I wrote nothing under `docs/`, set no status, recorded no outcome. Every other hook item (`HD-D1`, `HD-FE`, the six `HD-SEAL` barrier failures, `HD-AU1`) is orchestrator- or sibling-owned.

Auto-mode shell-I/O directive received and refused; all file access went through Read/Edit/Write.