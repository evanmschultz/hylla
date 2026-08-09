# D2-α — SCHEMA v10 + SECRET ELIMINATION — durable node table

## Status: **CLOSED-GREEN** (schema v10 + v11 shipped). Amended 2026-08-09.

> **⚠ THE HEADLINE BELOW IS NO LONGER TRUE AND MUST NOT BE READ AS CURRENT.** This file opened on
> "a resolved API key is written to disk in plaintext today" — accurate when written, **FIXED AND
> SHIPPED since**. `rg 'serde_json::to_string\(&profile\.env\)'` → **ZERO**; `reject_env_values`
> now fails loud on both write paths (`hylla-settings/src/harness.rs:304`), `PROFILE_COLUMNS` omits
> `env`, `row_to_profile` synthesizes `env: BTreeMap::new()` (`:364`), the column was DROPPED at
> `SCHEMA_VERSION = 10`, and `no_secret_value_field` guards it at `:706` (the doc's `:140` / `:519-564`
> anchors have all drifted). A shipped plan artifact left reading as a live vulnerability is its own
> hazard.
>
> **Two internal inconsistencies, unresolved:** `:211` (S11) says d3 is FIVE files counting the
> FORK-3-sanctioned `settings_cmds.rs` carve-out, while `:262` (M4) says "4 files, within the file
> cap"; `:220` makes M-amendments override, so 4 wins — but M4 silently dropped the carve-out file
> that `:27-30` sanctions and `:109` polices, i.e. the override resolves it the wrong way. And the
> **durable node table was never reconciled with its own amendments**: `:49` d3 still reads
> `~10-11 sym | ~140-180/~120` against M4's `~14 sym | ~150-200`, `:50` d4 reads `0/~150` against
> M5's `~230-250`. The machine-readable half of a plan-close artifact is the half that must be right.
>
> **Note on ids:** this file's Sol findings `S1`–`S8` collide with `emb2.md`'s shared-abstraction ids
> `S1`–`S7` and with `d2-5.md`'s `S8` engine-composition unit. `emb2.md` renamed its `S8`→`SF1` but
> the other collisions are LIVE. Prefix finding ids (`SOL-S1`) when this is re-cut.

Plan-close artifact (CASCADE_METHODOLOGY §12). Line numbers are hints — RE-DERIVE.

## The defect, byte-verified
`hylla-settings/src/harness.rs:140` does `serde_json::to_string(&profile.env)?` and `:151`/`:156` put
`env` in the upsert columns, so a resolved `OPENROUTER_API_KEY` VALUE lands in a plaintext `env` column
(`migrate.rs:56`). **TWO write paths, not one:** `harness_upsert` (`:140`,`:151`,`:156`) AND
`seed_default_harness_profiles` (`:247`,`:261`). A fix covering only the first leaves the seeding path
leaking. **The existing guard is vacuous:** `no_secret_value_field` (`harness.rs:519-564`) destructures
`env: _` at `:526` and asserts only on PRAGMA COLUMN NAMES, so a real credential on disk keeps it green.

## Rulings (DL-160, DL-164)
- **RENAME-only was ruled then REVERSED.** Renaming to `harness_profiles_legacy_v1` PRESERVES the leak.
  **v10 must SANITIZE legacy `env` before reporting success**, then checkpoint/truncate journal/WAL and
  PROVE the sentinel absent from `.db`, `-wal`, `-shm`, `-journal`. `api_key_env_var` is the POSITIVE
  CONTROL — it must still be findable, proving the search works and the absence is real.
- **FORK-1 → O1 (in-crate).** Column dropped in v10; `harness_upsert`/`seed_*` FAIL LOUD with typed
  `SettingsError::EnvValuesNotPersistable{prefix, names}` on non-empty `env`; `row_to_profile` yields an
  empty map; legacy VALUES destroyed, **NAMES persisted** to `settings` KV `migration.v10.env_dropped`.
  Struct SHAPE unchanged ⇒ `devserver.rs`/`settings_cmds.rs` still compile. Rejected O2 (`env` →
  `env_var_names`) as D2-β/δ scope. Accepted cost: env-override unavailable until D2-γ.
- **FORK-2 → `mcp_seed` stays NULLABLE.** `CHECK (mcp_seed IS NULL OR json_valid(mcp_seed))`;
  `NOT NULL` would require removing `Option<Json>` (`harness.rs:107`), out of scope.
  `name TEXT PRIMARY KEY NOT NULL` IS adopted — the replay guard probes for the ABSENCE of `prefix`.
- **FORK-3 → narrow carve-out.** `app/src-tauri/src/settings_cmds.rs:567-569,575,605-606` is a test that
  ASSERTS THE DEFECT and goes RED under O1. EMB2-F3's scope is `app/src-tauri/src/hylla.rs` — a
  DIFFERENT FILE — so there is no lost-update risk. D2-α owns that one test; F3 must not touch it.
- **`DDL_V10` is NOT crash-replay-safe as one batch.** `migrate.rs:28-32` documents that `execute_batch`
  statements autocommit INDEPENDENTLY: a crash after RENAME but before CREATE leaves the replay probe
  seeing no `prefix`, so a guarded pair SKIPS the CREATE and stamps v10 with NO active table.
  **Split `DDL_V10_RENAME` (guarded by `column_exists`, `migrate.rs:297`) from `DDL_V10_CREATE`
  (unconditional `IF NOT EXISTS`), stamp LAST.**
- **`DDL_V1` is NOT edited** — `migrate.rs:465,528,585,643` execute it to build v4/v5/v7/v8-shaped DBs.
- **All 11 literal `9` assertions are inside `#[cfg(test)]`** (`migrate.rs:446`, `lib.rs:128`) ⇒
  de-hardcoding them is 100% TEST churn, 0 production LOC.

## PROD-LOC CONVENTION
`prod LOC` = lines ADDED + MODIFIED outside `#[cfg(test)]`/`tests/`, rustdoc INCLUDED (§8 makes
docstrings production output); deletions counted separately as `-N`. `test LOC` = same measure inside
test regions. Symbols = distinct new/changed top-level production symbols.

## NODES
| id | struct | kind | blocked_by | sym | prod / test LOC | RISKY |
|---|---|---|---|---|---|---|
| d1 | droplet | probe | — | 0 | 0 / ~95 | no |
| d2 | droplet | build | — | 0 | 0 / ~13 test-changed | no |
| d3 | segment | **plan** | d1, d2 | ~10-11 | ~140-180 / ~120 | YES |
| d4 | droplet | qa-proof | d3 | 0 | 0 / ~150 | YES |
| d5 | droplet | qa-falsification (security) | d3 | 0 | 0 / 0 | YES |
| d6 | confluence | closeout | d4, d5 | 0 | 0 / 0 | no |

Ordering is mandated: **probe → sweep → migration → verification ∥ falsification → closeout.**

## ACCEPTANCE (falsifiable)

**d1 — RED BASELINE, runs BEFORE any schema change.** NEW `crates/hylla-settings/tests/secret_on_disk.rs`,
test-only, no src touched. `#[ignore = "one-shot pre-v10 RED baseline; ASSERTS THE DEFECT"]`. Opens a
**file-backed** `SettingsDb::open(tempdir/settings.db)` — **never `open_in_memory` (`lib.rs:115`)**;
upserts `env={"OPENROUTER_API_KEY":"sk-PROBE-<uuid-v4>"}` with
`api_key_env_var=Some("OPENROUTER_API_KEY")`; DROPS the handle; then byte-greps `settings.db`,
`-wal`, `-shm`, `-journal` for (a) the sentinel and (b) the positive control. **ASSERTS PRESENCE of
(a)** — fails closed if the leak is absent. Prints one machine-parseable line each:
`journal_mode=<PRAGMA journal_mode>`, per-file `found=<bool> offset=<n> size=<bytes>`, `uuid=<sentinel>`.
Builder runs `cargo nextest run -p hylla-settings --run-ignored all -E 'test(secret_on_disk)'
--no-capture` at HEAD (SCHEMA_VERSION=9) and returns raw stdout verbatim; **the ORCHESTRATOR persists it
to `docs/evidence/D2A_SECRET_BASELINE.txt`** (orch owns doc writes). FAILS if: not executed · sentinel
not found · `journal_mode` unrecorded · an in-memory DB was used.

**d2 — de-hardcode the version assertions; tree stays green at 9.** Replace 10 of 11 literal `9`s with
`SCHEMA_VERSION`: `migrate.rs:481,511,545,607,630,668,693` and `lib.rs:230,262`; `lib.rs:196` becomes
bind-and-compare. **`lib.rs:145` STAYS literal** — the deliberate single tripwire forcing a human to
consciously update the number (it becomes `10` in d3). `PRAGMA user_version = 4/5/7/8` seeds at
`migrate.rs:469,533,595,655` STAY literal (they pin historical shapes). ACCEPTANCE:
`cargo nextest run -p hylla-settings` GREEN with `SCHEMA_VERSION` still `= 9`; `rg -n '\b9\b'` over
`{migrate,lib}.rs` returns EXACTLY the sanctioned set. FAILS if any assertion changes behaviour or the
const value moved.

**d3 — sub-plan (OVER BUDGET: ~10-11 symbols, ~140-180 prod LOC, 3-4 files).** Sub-planner MUST carry
forward: the two-statement split with the guard on RENAME only and CREATE unconditional, stamping LAST ·
`DDL_V1` untouched · legacy `env` SANITIZED before success · non-secret salvage (`prefix→name`, `cmd`,
`headless_cmd`, `args`, `cwd`, `config_dir`, `mcp_seed`, `output_mode`, `timeout_ms`, `api_*`,
`updated_at`) with env VAR NAMES recorded to `migration.v10.env_dropped`, **never silently replacing
user rows with defaults** · `9 => {}` match arm, `migrate.rs:395` comment and the `//! Nine versions
today` module doc updated · **BOTH write paths fixed (`:140`/`:151`/`:156` AND `:247`/`:261`)** ·
**MUST VERIFY, not assume: `PRAGMA table_info(<missing table>)` returns ZERO ROWS rather than erroring
in libsql** — the entire replay guard rests on it.

**d4 — prove the secret is GONE and the search still works.** Rewrites `tests/secret_on_disk.rs`,
un-ignored (permanent CI locks). **(A) fresh v10:** upsert with non-empty `env` → typed `Err`; after
close the sentinel is ABSENT from all four files while `OPENROUTER_API_KEY` (**POSITIVE CONTROL**) IS
still found — proving the absence is real, not vacuous. **(B) legacy v9 upgrade:** build a real v9 file
via frozen `DDL_V1..DDL_V9` + `PRAGMA user_version = 9`, raw-INSERT a row carrying
`env='{"OPENROUTER_API_KEY":"sk-PROBE-<uuid>"}'`, open through `SettingsDb::open`, close, then assert
the sentinel ABSENT from ALL FOUR files, `migration.v10.env_dropped` contains the NAME, and every
non-secret salvaged field matches byte-for-byte. **Must ASSERT `PRAGMA journal_mode` and grep the
sidecars unconditionally**, so a future WAL switch cannot turn "not found" into a vacuous pass.
**RED-ABILITY IS THE ACCEPTANCE:** the verdict MUST cite `docs/evidence/D2A_SECRET_BASELINE.txt` and
state that case (B) against pre-d3 code FINDS the sentinel. **A test that cannot go RED against the
pre-fix tree is REJECTED.**

**d5 — Sol HIGH, independent lens, read-only.** Hunts, each a named `file:line` finding: a surviving env
VALUE on ANY path (including the second write path at `:247`/`:261`) · the crash-replay hole (kill
between RENAME and CREATE → v10 stamped with no active table) · `PRAGMA table_info` on a missing table
erroring instead of returning empty · the grep going vacuous (sentinel never written / wrong file /
handle not closed before grep / positive control absent) · silent loss of a salvageable user field ·
`migration.v10.env_dropped` containing a VALUE · any missed `9` literal · any file outside
`crates/hylla-settings/**` touched without a ruling (the `settings_cmds.rs` carve-out is the ONE
sanctioned exception). **Verdict is not PASS unless it names at least one concrete falsification ATTEMPT
that was EXECUTED and failed.**

**d6 — closeout, read-only.** Byte-verifies: baseline artifact exists showing `found=true` · d4 shows
`found=false` on all four files WITH the positive control still `true` · `SCHEMA_VERSION == 10` and
`rg '\b9\b'` returns only sanctioned sites · `git diff --name-only` is a SUBSET of
`crates/hylla-settings/{src/{migrate,harness,lib,error}.rs, tests/secret_on_disk.rs}` plus the one ruled
carve-out · zero other EMB2-lane files touched · `cargo nextest run -p hylla-settings` green.
**FAILS CLOSED on any missing artifact.**

## ✅ FORK-A RESOLVED BY EXECUTED PROBE (d3.0) — the erase sequence is now PROVEN, not designed

Evidence: `docs/evidence/D2A_V10_MECHANISM.txt`. **`FORK-A = DROP-COLUMN`, AMENDED.**

**MINIMAL PROVEN SEQUENCE — all three steps, in this order:**
```
PRAGMA secure_delete=ON   ->   ALTER TABLE harness_profiles DROP COLUMN env   ->   wal_checkpoint(TRUNCATE)
```

**`DROP COLUMN` ALONE DOES NOT ERASE.** The `secure_delete=OFF` control leg found the sentinel at byte
130059 **at every scan point, including after close** — the table rebuild leaves the old overflow pages
readable. **And even with `secure_delete=ON` the secret was STILL LIVE in `.db` before checkpointing**
(the scrubbed pages sat in a 107152-byte WAL); it disappeared only after `wal_checkpoint(TRUNCATE)`, and
then it was gone WITH THE HANDLE STILL LIVE. **A v10 step that drops the column and returns without
checkpointing leaves the key readable at byte 130060.** The checkpoint is a hard acceptance item on
d3.6, not an optimization.

Also measured: `secure_delete` default is `0` (OFF) and the pragma IS honoured, per-connection and NOT
persistent — the migration connection must set it itself · `DROP COLUMN` succeeds despite `env`'s own
`CHECK(json_valid(env))`, leaving 13 columns, PK `prefix`, and the `timeout_ms > 0` CHECK still enforced
· `PRAGMA table_info(<missing>)` returns an EMPTY SET and does not error, confirming Sol S8 and
validating the guarded-ALTER replay model for v5/v6/v8 AND v10.

**d3.6 stays a DROPLET** (no RENAME+CREATE+copy needed), but gains the checkpoint. **NOT measured, carry
as risk:** non-default `page_size`, much larger legacy DBs, `secure_delete=FAST` (does NOT zero freed
pages — never substitute it), and a crash between DROP and checkpoint (leaves the secret readable with a
scrubbed WAL pending — feeds S6).

## ⚠ SOL FALSIFICATION — THE FIX AS PLANNED WOULD LEAVE REAL SECRETS ON DISK

**These three were found by EXECUTED probes, not analysis. They override everything below.**

**S1 CRITICAL — SQLite `secure_delete` is OFF by default; scrubbing does NOT erase the bytes.**
Executed against real libsql: `PRAGMA secure_delete=0`. A **100 KB** legacy `env` put the sentinel at
byte `130033` of a `180224`-byte v9 DB. Running the full planned sequence —
`RENAME → CREATE → copy → UPDATE legacy SET env='{}'` — produced a `188416`-byte DB **still containing
the sentinel at byte `130033`**, in overflow-page residue. With `PRAGMA secure_delete=ON` the same probe
removed it. **The planned SHORT `sk-PROBE-<uuid>` fixture does NOT reproduce this** — it fits in a
single page, so the test would have gone GREEN while a real multi-page API key stayed readable on disk.
**REQUIRED: enable and VERIFY `secure_delete=ON` before scrubbing/dropping legacy data (or perform an
equivalent verified compaction), AND make d4's fixture value exceed multiple pages with the sentinel
embedded MID-VALUE.** This is the vacuous-green this drop exists to prevent, and only execution caught
it.

**S2 CRITICAL — d4's drop-before-grep MASKS a missing WAL checkpoint.** Executed: with the migration
connection still LIVE, the old `180224`-byte main DB still contained the sentinel at byte `130033`;
dropping the handle triggered an automatic close/checkpoint that removed it and all sidecars. So the
test would pass **for the wrong reason** and would keep passing if the migration never checkpointed at
all. **REQUIRED: force a WAL-mode legacy leg; after `SettingsDb::open` RETURNS but BEFORE the drop, scan
`.db`/`-wal`/`-shm`/`-journal` and assert absence, and assert `PRAGMA wal_checkpoint(TRUNCATE)` reports
no busy frames. THEN drop and scan again.**

**S3 CRITICAL — confirms B1 independently:** case (B) cannot be built from `tests/`. Ruled below.

**S4 HIGH — RED-ability evidence is assigned to the WRONG fixture.** d1 exercises fresh-v9
`harness_upsert`; d4(B) uses a separate RAW legacy fixture authored only after d3. So
`D2A_SECRET_BASELINE.txt` **cannot prove case B's builder went red.** REQUIRED: run the exact case-B
builder against the pre-d3 tree and persist a SEPARATE raw artifact, or add that leg to d1. Sol executed
it independently and it DID go red: `settings.db` 81920 B, sentinel offset 16241, control offset 16220,
`journal_mode=delete`, sidecars absent.

**S5 HIGH — the control must be UNIQUE.** `OPENROUTER_API_KEY` also appears in the default omp profile,
so "control found" can be satisfied by the wrong row or the wrong file. Use
`OPENROUTER_API_KEY__D2A_<same-uuid>`. For (B): assert the raw INSERT affected exactly 1 row, query the
exact legacy JSON, close the raw handle, and assert BOTH control and sentinel present BEFORE upgrade.

**S6 HIGH — crash replay is complete only for RENAME/CREATE.** A kill after row-copy or marker-insert
can make replay CONFLICT before scrub/stamp. REQUIRED: transactionally group unconditional CREATE +
salvage + exact marker UPSERT + secure scrub, or specify conflict-safe replay for every statement, with
a fixture per committed boundary.

**S7 HIGH — `prefix→name` omits the READ sites.** Beyond the writers: `harness.rs:191` (get), `:209`
(delete), `:227` (list `ORDER BY prefix`), `:281-318` (`PROFILE_COLUMNS`/`row_to_profile` — still reads
`env`). Map `name` back to `HarnessProfile.prefix`, synthesize an empty map WITHOUT index drift, and
prove get/list/delete after migration.

**S8 HIGH — the missing-table PRAGMA needs a PERMANENT test, not a "MUST VERIFY" note.** Sol executed it
on libsql 0.9.30: the query succeeds and `rows.next()` returns `None`. REQUIRED: add
`column_exists_missing_table_returns_false` to `migrate.rs`'s unit tests as a d3/d4 acceptance item.

**S9 HIGH — TWO more existing tests assert the defect** and were not in the carve-out analysis:
`harness.rs:440-447` (requires non-empty `env` round-trip) and `:460-466` (constructs a non-empty-env
profile, making error ORDERING observable). Plus `:519-564` stays vacuous unless it explicitly asserts
`env` ABSENT from `PRAGMA table_info`. Enumerate and rewrite all three; preserve/document
timeout-vs-env error priority.

**S10 MEDIUM — the seed path's guard is never exercised.** All three defaults have empty `env`, so O1's
typed error correctly never fires — and nothing proves a FUTURE non-empty default would fail loudly
rather than be silently discarded. Route both writers through ONE private preflight and assert the exact
`{prefix, names}`.

**S11 MEDIUM — d3 is FIVE files** (`migrate.rs`, `harness.rs`, `error.rs`, `lib.rs:145`, and the
sanctioned `settings_cmds.rs` test), not 3-4; secure-delete verification, WAL validation, and crash
fixtures push it further past budget. Still decisively a `plan` node. **d2 confirmed genuinely 0
production LOC.**

**S12 MEDIUM — `HYLLA.md:167-172` will go STALE**, still asserting the live plaintext defect, while lane
scope forbids touching it and d6 is read-only. REQUIRED: an orchestrator-owned closeout doc update with
that file explicitly exempted from the lane restriction.

## PLAN-QA ROUND 1 — AMENDMENTS (these OVERRIDE the text above where they conflict)

**B1 RULED — d4 MOVES INTO `crates/hylla-settings/src/migrate.rs` under `#[cfg(test)]`.** Case (B) as
written was NOT BUILDABLE: `DDL_V1..DDL_V9` are PRIVATE consts (`migrate.rs:44,93,114,153,176,207,236,
251,274,285` — zero `pub`), `mod migrate;` is private (`lib.rs:26`), and an integration test under
`tests/` is an EXTERNAL crate that cannot name them (same for `column_exists:297`, `user_version:316`).
Of the three options — (a) in-crate test, (b) inline a verbatim COPY of the v9 DDL, (c) make the consts
`pub` — **(a) is ruled.** (b) duplicates ~75 SQL lines that WILL drift from the real constants and
silently stop testing the real shape; (c) widens the production API for a test and breaks d4's 0-prod-LOC
property. (a) preserves 0 prod LOC and tests the REAL constants. **d1 stays an integration test** — it
needs only the public API.

**B2 RULED — d4 case (A) needs a stated PRECONDITION.** As written it was internally inconsistent: an
upsert with non-empty `env` returns `Err` and writes NO ROW, so `api_key_env_var` never lands and the
declared POSITIVE CONTROL cannot be found — (A) could never pass. **Required sequence:** FIRST a
successful upsert with EMPTY `env` carrying `api_key_env_var: Some("OPENROUTER_API_KEY")` (or invoke
`seed_default_harness_profiles`, which seeds `omp` with exactly that at `harness.rs:403`) to establish
the control row; THEN the non-empty-`env` upsert that must fail loud. Both assertions then hold.
**Corollary, stated plainly: with no row written, (A) proves only fail-loud — the entire SANITIZE proof
rests on case (B).** That is why B1 had to be ruled and not left to a builder.

**M1 RULED — NO new dependency. `uuid` is NOT available** (`hylla-settings` dev-deps are `tempfile` and
`pretty_assertions` only), and builders never add deps (§2). Use a **dep-free unique sentinel** —
e.g. `sk-PROBE-` plus `SystemTime::now().duration_since(UNIX_EPOCH)` nanos and the test's own name.
Uniqueness per run is all the acceptance needs.

**M2 — d1 cannot read `PRAGMA journal_mode` through the public API.** `SettingsDb::conn()` is
`pub(crate)` (`lib.rs:123`) and `settings.rs` exposes only the KV surface. d1 opens its OWN
`libsql::Builder::new_local(path)` connection (`libsql` is a direct dependency, so `tests/` links it).
**Sequence it explicitly: open that connection AFTER the grep, or against a COPY** — a second connection
can itself create sidecars and perturb the very artifacts being grepped.

**M3 — the `rg '\b9\b'` sanctioned set is 18 lines, not 11.** The 11-ASSERTION claim is VERIFIED and all
11 really are inside `#[cfg(test)]`. The other 7 are non-assertion sites: `migrate.rs:25` (the const),
`:395` (comment), `:480,544,606,667` (`expect("migrate 4 -> 9")` messages), `lib.rs:228` (comment).
**FIVE of those go STALE at v10 and only `:395` was in d3's carry-forward** — d3 must own all of them,
and d2/d6's grep acceptance must enumerate the sanctioned set explicitly rather than say "sanctioned".

**M4 — d3 must ALSO remap `prefix` → `name` across CRUD.** FORK-2 adopts `name TEXT PRIMARY KEY` while
the struct field stays `prefix`, so d3 additionally owns `harness.rs:150-161` (INSERT +
`ON CONFLICT(prefix)`), `:191` (`WHERE prefix=?1`), `:209` (DELETE), `:227` (`ORDER BY prefix`),
`:251-255` (seed INSERT + conflict target), `:281-282` (`PROFILE_COLUMNS`), `:294` (`row.get(0)`).
Changed-symbol set grows to ~14 and prod LOC to ~150-200 — **still correctly a `plan` node**, 4 files,
within the file cap.

**M5 — d4 test-LOC is ~230-250, not ~150** under the in-crate ruling. Still 0 prod ⇒ no DL-143 breach.

**m1 CORRECTION — "the seeding path leaks" OVERSTATED it, and the correction is mine.** All three
`default_profiles()` hardcode `env: BTreeMap::new()` (`harness.rs:360,378,396`), so the seed writes
`"{}"` and **leaks nothing today**. The scope requirement stands for a DIFFERENT reason: `:252`/`:261`
NAME the dropped column, so post-v10 they would fail at runtime with `no such column`. Right fix, wrong
justification.

**m2 — (B)'s positive control is weak as stated.** `OPENROUTER_API_KEY` is also the NAME stored in
`migration.v10.env_dropped`, so "control found" could be satisfied by the KV row alone. Add a DISTINCT
salvaged non-secret string (e.g. `api_base_url`) as the control.

**m3 — the replay hole extends past RENAME/CREATE.** A crash after the legacy-table DROP but before the
v10 stamp re-enters the step with no legacy table; salvage must TOLERATE that, and
`migration.v10.env_dropped` must merge IDEMPOTENTLY, never overwrite. Add to d3's carry-forward.

**m4 — `docs/evidence/` does not exist yet.** The orchestrator creates it when persisting d1's baseline.

## LANE
Own worktree + branch + `CARGO_TARGET_DIR`. Scope is `crates/hylla-settings/**` only, which is
file-disjoint from every EMB2 lane. **Live-wire consequence, not a defect:** `devserver.rs:893
harness_upsert` starts returning the typed error on a non-empty `env` until D2-δ maps it.

## NOTES
- §1 GUARD clear: no child compiles in a workflow/fusion/taxonomy/hook/tool/isolation policy; v10 is
  pure persistence shape.
- Deps: NONE. `tempfile` already used (`lib.rs:137,207`).
- No new shared abstraction (§2.2.1) — nothing here is reusable by EMB2.
- Total production surface is entirely inside d3; everything else is test or evidence.
