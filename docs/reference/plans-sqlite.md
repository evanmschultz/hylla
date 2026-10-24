# libsql → stock SQLite conversion plan (BIG-1, card 294f1475)

**Summary:**
- **The approval is in place.** DL-393 item 1 approves rusqlite `=0.40.2` with libsqlite3-sys `=0.38.2`, `bundled`. That settles the DL-382 requirement.
- **What is missing:** iOS is unproven, and one fork is his: the crate name.
- **Data on disk:** existing data dirs are plain SQLite files. Every corpus I checked has 0 embedding rows, so migration is DDL-only. One of those corpora carries a libsql ANN index that must be dropped.
- **Order:** the conversion has to wait for mvp-ingest, which holds 120 uncommitted changes in the storage adapter. It should then run as one integration lane on a quiet tree, merged to main once.

Two things I could not do. The board tool refuses 8-character ids, so I found the full ids with `list`. The hook blocked copying a database into the scratchpad, so the write probes listed below were not run.

## MEASURED (read in bytes, HEAD 84118bad9)

**Rulings**
- **DL-363** (`docs/MVP_DECISIONS_LOG.md:14132`): convert all four databases to stock SQLite. No libsql or Turso crate, type, name, SQL function or index kind may remain "in any manifest, lockfile, source file or doc, other than this log's history". The port contract suite must stay green, covering:
  - FTS5
  - exact and approximate vector search
  - temporal windows
  - CAS
  - validate-all-before-any-write
  - crash recovery
- **DL-393 item 1** (`:14930`): rusqlite `=0.40.2` + libsqlite3-sys `=0.38.2`, `bundled`, approved; building for iOS is still unproven. The approval question is card `d0926-approve-the-sqlite-binding-rusqlite-new-dependency` (done).
- **Card 0af29f14 item 4 / DL-403 item 4**: the phone's settings move to SQLite, and JSON stays until the SQLite move lands. This is a ruling, not a dependency approval.
- **DL-395 item 1** (`:14971`): until approximate search lands, asking for it fails loudly. **DL-396** (`:14988`) makes that DiskANN3 via the `diskann` crate, which lands after the SQLite move.
- **DL-217** (`:7430`) and **DL-321** (`:13065`): a per-version-range UUID on every node and edge, and a UUID on every row in every database. **DL-219** (`:7516`): `version_*` columns and fields become `snapshot_*`.

**Code**
- **The libsql pin:** `libsql =0.9.30` at `Cargo.toml:46` and `app/src-tauri/Cargo.toml:115`.
- **Direct libsql API use:** 276 `libsql::` hits across 84 Rust files. Crates that name it directly: `hylla-storage-libsql`, `hylla-settings`, `hylla-audit`, plus test or dev use in cli, foundation, prompt, enrich, checks and app/src-tauri.
- **SQL call sites:** storage 441, settings 440, audit 107.
- **Rename blast radius:** `LibsqlStorage`, `LibsqlError` and the crate name appear in 165 files, 2133 hits. Any mention of libsql or turso outside the log appears in 258 files, 2841 hits.
- **Connection model:** one `libsql::Connection` behind a tokio `Mutex` "write gate" (`crates/hylla-storage-libsql/src/lib.rs:1109-1260`). The `Storage` trait is `#[async_trait]` (`crates/hylla-storage/src/traits.rs:1495`).
- **FTS5:** `nodes_fts` is an external-content FTS5 table with triggers (`search.rs:91`). The bundled libsqlite3-sys compiles with `-DSQLITE_ENABLE_FTS5` (`libsqlite3-sys-0.38.2/build.rs:159`, confirmed in Context7 `/rusqlite/rusqlite`).
- **libsql-only vector SQL**, all in `vector.rs`:
  - `F32_BLOB({dim})` column type (`:132`)
  - `libsql_vector_idx` index (`:96`)
  - exact scan with `vector_distance_cos(n.embedding, vector(?1))` (`:1307`)
  - ANN through `vector_top_k` (`:1417`)
  - writes as `vector(?6)` (`:1819, 1834, 1853, 2114, 2132, 2166`)
- **Vector width** is parsed from the `F32_BLOB(n)` DDL text (`vector.rs:160-230`), so it needs another home.
- **Driver-typed errors:** `hylla-settings/src/retry.rs:43,69,296,403` and `hylla-storage-libsql/src/contention.rs:148` classify errors on `libsql::Error` codes. This includes the `LostCode` arm (`retry.rs:64,77`) and `respell` (`:258`). Public errors already wrap the driver opaquely (`BackendError(libsql::Error)`: `settings/error.rs:21`, `audit/error.rs:200`, `storage-libsql/lib.rs:135`).
- **Streaming reads:** `row_stream` uses `try_unfold` over owned rows (`reads.rs:470`). rusqlite's `Rows<'stmt>` borrows the statement, so these must become loops over the existing `nodes_page`/`edges_page` (`reads.rs:393,429`).
- **Corpus versioning:** `schema.rs` has zero `uuid` and zero `user_version` hits. `nodes` and `edges` use `version_start`/`version_end` (`schema.rs:93,146`); the corpus schema is detected by shape. `version_*` appears ~1,850 times across 17 crates, plus `app/src/lib/hylla/types.ts:62`.
- **Settings and audit UUIDs already exist:** settings migrate v31/v35 (`settings/migrate.rs:51,124`) and audit v6 (`audit/migrate.rs:13`). The `uuid =1.26.1` crate is already a workspace dependency (`Cargo.toml:52`).
- **Native-library conflict risk:** libsqlite3-sys declares `links = "sqlite3"`; libsql-ffi declares no `links` key. Cargo will therefore allow both in one build (inference below).
- **Mobile:** `mobile/src-tauri/Cargo.lock` has 0 libsql hits. Mobile does not depend on `hylla-settings`. The phone still stores its settings in `hylla-mobile.json` (card 095851a2 cites `phone_lock.rs:17`).
- **Lane wt-sqliteplan:** no commits beyond main. It holds only uncommitted `mobile/src-tauri/Cargo.toml` (+3 lines: `rusqlite =0.40.2 ["bundled","functions"]`, `libsqlite3-sys =0.38.2`) and its `Cargo.lock` (+89).
- **Prior plan:** `docs/evidence/SQLITE_MIGRATION_PLAN_2026-09-20.md` (at commit 54510fe6e) predates DL-363, 393, 395 and 396. Two of its choices are now wrong: it keeps the crate name, which DL-363 forbids, and its "sqlite-vec later" is replaced by DiskANN.

**Live data dirs** (read-only, host sqlite3 3.51.0, `mode=ro`)
- All four `io.hylla.app/*.db` files are "SQLite 3.x, written by 3045001", with settings at `user_version` 41 and audit at 7.
- Stable `hylla.db`: `nodes` has 0 rows. The FTS5 table and `libsql_vector_meta_shadow` exist; there is no ANN index.
- `io.hylla.app-dev/hylla.db` **has** the index `node_embeddings_vec_idx … libsql_vector_idx(embedding)` plus `_shadow`/`_shadow_idx` tables. The `embedding` column type is `F32_BLOB(1536)`, and `node_embeddings` has 0 rows (`count(node_id)`).
- Stock SQLite opened every schema and ran reads without error.
- work, settings and audit contain zero libsql DDL.

## INFERRED (not proven)
- **Two SQLite engines in one binary.** A build that links both libsql-ffi and bundled libsqlite3-sys likely clashes on `sqlite3_*` symbols, either as a duplicate-symbol link error or as silent mixed resolution. So no merged state should carry both drivers. **Probe owed.**
- **Writes to the dev corpus.** Stock SQLite will likely fail inserts into `node_embeddings` while the `libsql_vector_idx` expression index exists. Whether `DROP INDEX` works without the function is unproven. **Probe owed on a copy.**
- **Blob format.** libsql's FLOAT32 blob is probably raw little-endian f32. This only matters if a corpus with embeddings exists at swap time; proof-run 5's corpus location is unknown.
- **Async shape.** One `spawn_blocking` per storage operation over `Arc<Mutex<rusqlite::Connection>>` keeps the async trait and the current one-connection gate semantics. libsql's local backend is synchronous under an async facade.
- **The prior plan's "with_conn on libsql" prep unit (its Unit 2) does not work.** libsql calls are async, so the gate seam can only move together with the driver.

## ORDERED LANE PLAN

**Wave A — can run now**

**A1 `sqliteplan` (existing lane): prove iOS**
- Scope: rusqlite bundled builds for `aarch64-apple-ios` and `-ios-sim`, opens a file database, creates an FTS5 table and runs MATCH, registers a scalar function, and reports `sqlite_version()`.
- Files: `mobile/src-tauri/Cargo.toml`, its `Cargo.lock`, and a new `mobile/src-tauri/tests/sqlite_ios.rs` (stay out of `lib.rs`).
- Acceptance observables:
  - the device and simulator builds link
  - on a `cas-sim-sqliteplan-<pid>` simulator the test prints `3.53.2`, 1 FTS hit and the function's value
  - the simulator is deleted afterwards
- Collisions: none. phonepolish and appscale do not touch `mobile/src-tauri/Cargo.*`. The build disk is nearly full, so reclaim space first.

**Wave B — after mvp-ingest merges (it edits storage-libsql, storage traits, model and settings)**

**B1 legacy fixtures and baselines, still on libsql**
- Scope: generate committed fixture databases with today's code at the final pre-swap schema:
  - a corpus with nodes, edges, FTS, embeddings and the ANN index
  - a corpus without the index
  - settings.db at the latest version
  - audit.db v7
  - work.db with cards
- Also: probe the raw blob layout, and record exact-search results (ranked ids plus distances) on DL-380/e2e-seed fixtures with real OpenRouter `text-embedding-3-small` embeddings. Record FTS bm25 results too.
- Files: new files only (`crates/hylla-test-support/fixtures/legacy/…`, a generator test).

**B2 driver-neutral prep, still on libsql**
- Scope:
  - classify errors on (primary, extended) codes instead of `libsql::Error`
  - move `row_stream` onto chunked keyset pages
- Files: `storage-libsql/{lib,reads,contention}.rs`, `settings/{retry,error}.rs`, `audit/error.rs`.
- Tests: `reads.rs` `nodes_stream_never_sees_another_tasks_open_revision`; a stream-equals-page test at a chunk size smaller than the fixture; the busy/constraint retry tests.

**Wave C — THE SWAP**
- Quiet tree first: after sessions, attach, notices, mvp-small, aboutcli and hideai merge (they touch Cargo.lock, app/src-tauri, settings, work and fe-api).
- One integration lane with serial commits, merged to main once:
  - **C1a:** add the workspace deps with a `WHY` at each pin; rename the crate and types (name pending); introduce `with_conn`/`spawn_blocking`; port all storage SQL.
  - **C1b:** vectors as LE f32 BLOBs; a registered `hylla_vec_cos_distance` that returns NULL on zero magnitude (parity with `vector.rs:2228`); width enforced by `CHECK(length(embedding)=4*dim)`; approximate returns a typed refusal with zero mutation; delete the ANN code.
  - **C1c:** corpus migration in one transaction: drop `*_vec_idx`, `*_shadow*` and `libsql_vector_meta_shadow`; rebuild `node_embeddings` without `F32_BLOB`.
  - **C1d:** port `hylla-settings` (and prove whether `LostCode` is now unreachable) and `hylla-audit`.
  - **C1e:** port every dependent crate, `app/src-tauri` (its own lockfile), the `*_libsql.rs` test names, the `hylla-config` test strings, `deny-bans.toml` (remove the libsql holds, add a libsql ban) and the xtask strings.
- Acceptance observables:
  - `rg -i 'libsql|turso'` over manifests, all 3 lockfiles, `crates/`, `app/src-tauri`, `mobile/src-tauri`, `xtask` returns 0
  - `cargo tree -i libsql` reports "not found"
  - the contract suite (`hylla-test-support/src/contract.rs` `port()`) is green
  - B1 exact-search baseline: same ids in the same order, distances within 1e-6; FTS results identical
  - every B1 legacy fixture opens and migrates: settings/audit version ladders reach the latest; work cards equal by id; the index and shadow tables are absent from `sqlite_master`; embeddings decode equal
  - crash-recovery tests green
  - §2.1 gate `GATE_RESULT: PASS` + tauri-check/test + foundation + e2e
- Verify stage (a separate agent): remove the NULL-on-zero rule, the CHECK, the index-drop step, and the approximate refusal (make it silently fall back to exact); each guard must fire.

**Wave D — after C, serial (same files)**

**D1 `snapshot_*` rename (DL-219)**
- Scope: columns, `SnapshotWindow` fields, MCP JSON, FE `types.ts` and `client.test.ts`, generated tool docs.
- Migration: `ALTER TABLE … RENAME COLUMN` inside a transaction. First check that indexes and triggers follow the rename; nothing in the tree uses RENAME COLUMN today.
- Acceptance: `rg 'version_start|version_end'` = 0 outside the log and archive; legacy fixtures migrate; a Playwright run on the time and graph views is watched.

**D2 per-version UUIDs (DL-217/321)**
- Scope: `uuid TEXT NOT NULL UNIQUE` on nodes, edges, `node_embeddings` and every other corpus/work table. Mint a new UUID on every new window row (apply, apply_cas, promote, advance, `_N` splits). Backfill existing rows. Add the field to the model, and a get-by-uuid read.
- Acceptance:
  - per table, NULL uuids = 0 and distinct = total (use `count(node_id)` on `node_embeddings`, never `count(*)`)
  - reopening a window gives the same path id with a new uuid

**D3 dependant re-versioning (DL-217 worked example, DL-348 item 3)**
- Separate card, premise check first. It is ingest and graph-construction work and overlaps BIG-2 (GDD on a copy).

**Wave E — after C**

**E1 phone settings.db**
- Scope: mobile depends on `hylla-settings` (DL-390 item 6). Migrate the JSON store once, with values carried over (the DL-394 item 2 pattern). Drop the direct rusqlite and libsqlite3-sys lines if they become unused (DL-401).
- Runs after phonepolish, appscale and notices (notices edits `mobile/src-tauri/src/question_link.rs`).
- Acceptance: a simulator run, seen.

**E2 docs and governance (orchestrator)**
- HYLLA §1 storage bullet, `constitution/*`, SPEC, README, SECURITY, CONTRIBUTING, DEFERRED.
- Regenerate aboutcli's licence lists, which would otherwise still name libsql.

**E3 stable rollout**
- Build the CLI and the stable app from one commit and install them together (card `d0926-cli-app-schema-skew`).
- Rehearse the migration on a copy of the stable data dir via `lanes.py app`.
- Acceptance: board `list` and `get` both work afterwards.

**Then:** DiskANN (DL-396) and the benchmark reruns.

**Open lanes that must merge first:**

| Lane | What it touches | Blocks |
|---|---|---|
| mvp-ingest | storage-libsql src and tests, storage traits, model, settings | B, C, D |
| sessions | settings lib + new module, app/src-tauri, Cargo.lock | C |
| attach | settings, hylla-work, fe-api, app/src-tauri, Cargo.lock | C |
| notices | settings, app/src-tauri, mobile | C, E1 |
| mvp-small | hylla-work, fe-api, app/src-tauri | C |
| aboutcli | Cargo.lock, app/src-tauri Cargo.toml, licence lists | C, E2 |
| hideai | app/src-tauri `lib.rs` | C |
| phonepolish | mobile/src-tauri | E1 |
| appscale | mobile/src-tauri | E1 |
| a11y-gate, secretguard | no overlap | nothing |

## UNKNOWN
- Whether libsql and bundled rusqlite can be linked into one binary.
- Whether stock SQLite can write to, or drop the index in, a corpus that carries `libsql_vector_idx`.
- libsql's FLOAT32 blob layout.
- Whether any corpus with embeddings exists (proof-run 5's location).
- Whether `hylla-settings` builds for iOS.
- Behaviour changes between SQLite 3.45.1 and 3.53.2, including `PRAGMA writable_schema` at `settings/migrate.rs:1161`.
- Whether ingest already re-versions dependants.

Card 095851a2 is marked [done] while its body says it is blocked on BIG-1.

## UNCERTAIN - FOR THE DEVELOPER

1. **Crate and type names.**
   - What happened: DL-363 forbids any libsql name, so `hylla-storage-libsql`, `LibsqlStorage` and `LibsqlError` must be renamed (165 files).
   - Why it matters: names are yours to choose.
   - Question: what should they be called?
   - Options: (a) `hylla-storage-sqlite` / `SqliteStorage` / `SqliteError`; (b) `hylla-storage` merged into the trait crate; (c) another name.
   - Recommendation: (a).

2. **How far "no libsql in any doc" reaches.**
   - What happened: DL-363 exempts only the decisions log. `docs/evidence/*` records past measurements (67 hits in the 09-20 plan alone), and `docs/PLATFORM_VISION.md:199` says "libsql" in a bullet that runs on into the protected lines 200-204.
   - Question: do evidence records, the archive folder (deleted under DL-540), and line 199 need rewriting?
   - Options: (a) exempt evidence and archive as history, and leave line 199 alone; (b) rewrite everything; (c) exempt them, but edit line 199.
   - Recommendation: (a), because rewriting a record falsifies what was measured.

3. **A backup before your live data migrates.**
   - What happened: the first new build will migrate your stable `work.db` (the board), `settings.db` and `audit.db` in place. DDL runs inside a transaction, so a failure leaves the old file.
   - Question: should a one-time copy be kept as well?
   - Options: (a) transaction only; (b) also keep `*.pre-sqlite` copies until you delete them.
   - Recommendation: (b), for your data only. It is data safety, not a binary rollback.

4. **Which tables need a UUID under DL-321.**
   - What happened: "every row in every database" literally includes the FTS5 index's internal tables and `sqlite_sequence`.
   - Question: are those derived tables exempt?
   - Options: (a) exempt SQLite-internal and FTS index tables; (b) no exemption.
   - Recommendation: (a). They are index structures, not records, and cannot hold a UUID.

5. **When the stable app and CLI get swapped.**
   - What happened: a new CLI migrates the shared data dir, and the older app then refuses to start (card `d0926-cli-app-schema-skew`). Stable hosts the orchestrator's session and the board.
   - Question: when may stable and the CLI be replaced together?
   - Options: (a) a window you name; (b) whenever wave E3 passes on a copy.
   - Recommendation: (a). It interrupts your working app.