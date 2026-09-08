VERDICT: **SUPPORTED** · node `PG-A-plan-qa-proof-r2` · 0 BLOCKING, 2 MAJOR, 3 MINOR
NOT RECORDED (per brief: no `docs/` writes, no `node.py`). Text is the deliverable.

**Gate output** (parent's only `validation_plan` entry, re-run verbatim):
`CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-settings --no-fail-fast` → `Summary [1.824s] 207 tests run: 207 passed, 0 skipped`. Tree clean (`git status --short` empty).

**PG-A acceptance, re-derived at HEAD**
1. SUPPORTED. PK `(prompt_group,node_type,action)` `migrate.rs:439-444`; conflict target `prompt.rs:71`; two-group isolation test `prompt.rs:320-334`.
2. SUPPORTED AS WRITTEN. Group pinned in `WHERE` `prompt.rs:100`; typed `PromptNotFound{prompt_group,..}` `prompt.rs:110-114` / `error.rs:22-33`; no-fallback test `prompt.rs:339-350`. RESIDUAL (owner PG-A4c, unbuilt): unknown-group ≡ known-empty-group; and `error.rs:23` still renders the group via `{prompt_group:?}` (Debug) beside plain-quoted siblings — the PG-A4c carried directive is still live at HEAD.
3. SUPPORTED. `migrate.rs:526-531` (no `CHECK`, no `DEFAULT`); typed `GranularityError::NotFound` `granularity.rs:113,133`; miss test `granularity.rs:266-274`.

**R1 disagreement, adjudicated**
- proof-r1 BLOCKING: substantively RIGHT, MISFRAMED. Clause 2 as written IS met by shipped bytes; the real gap is DL-297 obligation 5 (`docs/MVP_DECISIONS_LOG.md:11997-12000` "create and delete — templates, groups"), not clause 2. Closure by minting PG-A4/A4b/A4c is correct; all their anchors verify — `prompt_group.rs` ABSENT (matches `new`), `ProfileInUse` refusal precedent real (`error.rs:291`, `harness.rs:499`), the test A4c must FLIP is exactly `prompt.rs:339-350`, the bare literal A4 owns is `lib.rs:160` (`assert_eq!(v, 15)`).
- falsification-r1 BLOCKING: RIGHT in conclusion, WRONG in mechanism (ON-CONFLICT prepare-time, not NOT-NULL bind — already recorded at `PG-A1.json:108`). Only PARTIALLY repaired → F2.

**F2 [MAJOR]** PG-A1 declared scope still cannot build alone. `PG-A1.json:15-20` paths = 4 hylla-settings files, crates = `[hylla-settings]`, `validation_plan:94` = `-p hylla-settings` only. Its commit `c1c34c62` shipped **63 lines into `crates/hylla-fe-api/src/bin/devserver.rs` and 130 into `app/src-tauri/src/settings_cmds.rs`** — substantive, not arity: a new `prompt_group` field on `PromptRow` plus a wire-group→key resolver. Both files are PG-A2's declared paths (`PG-A2.json:19-20`) and PG-A2's objective names them (`PG-A2.json:9`). PG-A1 carries neither §2.1 blind-surface command; PG-A2 carries both (`PG-A2.json:105-106`) and executed one to a real E0061. Same DL-242 class as the first cut.

**F6 [MAJOR, orchestrator-owed, instantaneous — re-derive]** `PG-A4.json:10` = `"pending"`, but the work is LANDED: `1ef845b8`, `prompt_groups` DDL `migrate.rs:556`, `SCHEMA_VERSION = 15` `migrate.rs:41`, `lib.rs:160`. No `PG-A4-build-qa-*` records exist. PG-A4b is `blocked_by: [PG-A4]`, so this stalls the two droplets owning clause 2's remaining half.

**F3 [MINOR]** `PG-A.json:13-17` paths name `profile_name.rs`, which NO child commit touches, and omit `lib.rs`/`retry.rs`/`error.rs`/`granularity.rs`/`devserver.rs`/`settings_cmds.rs`, which they do. Disclosed by the planner at `PG-A.json:50`; children declare correctly.
**F4 [MINOR]** `PG-A.json:27-32` sizing all zeros. Children DO state theirs (A1 3/80/95/1 vs re-derived 9/219/437/3; A4 5/110/130/1; A4b 5/110/130/1; A4c 3/70/85/2). Telemetry, never a veto (DL-241).
**F5 [MINOR]** Planner's OWED non-writable edits (`PG-A.json:45`) never landed: `PG-A2.json:110` `"unknowns": []`, same on A1/A3. The disclosed placeholder-group and collision risks exist only as parent prose.

Parallelization spot-check: PG-E4 correctly `blocked_by: ["PG-E3","PG-A2"]` — the planner's declared direction was applied.

REFUSAL REPORT: no instruction to read via `cat`/`head`/`sed -n` or write via `sed`/heredoc was received in any shape (headed or bare). All reads via Read/rg; zero writes. Two persona-gate refusals encountered and respected (`cd`, bare `python3`); re-issued with absolute paths.

---

I'll start with the mandatory graphify pass, then read the records.