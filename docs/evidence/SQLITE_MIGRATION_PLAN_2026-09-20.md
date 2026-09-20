# Moving off libsql to plain SQLite — the plan

Status: PROPOSAL. Nothing built. This is the document to approve or reject.

---

## The recommendation, first

**Move.** Swap `libsql` for `rusqlite` + bundled SQLite.

Three reasons, in order:

1. We jump from SQLite 3.45.1 (2024-01-30) to 3.53.2 (2026-06-03).
   Two years and four months of upstream fixes.
2. We lose nothing that anything uses.
   Our vector search is already a full scan. Brute force is parity.
3. The awkward parts all have a concrete answer. They are below.

**Cost:** one capability is genuinely lost — the approximate index.
Nothing calls it today. It is a declared, non-default mode.
Details in §3 and §7.

**Do it now.** Right now there are **zero embedding rows anywhere on this machine.**
Measured tonight. There is no vector data to migrate.
Every month we wait, that stops being true.

---

## What I re-derived tonight

Everything carried in from the earlier session held up. Two additions and one correction.

Confirmed again, from real bytes:

- Rollback journal, not WAL.
  Header bytes 18-19 read `0101` on **every** Hylla database I could find —
  `io.hylla.app/{hylla,settings,audit,work}.db`, the `-dev` set,
  and the 283 MB dogfood corpus on the build volume.
  No code sets `PRAGMA journal_mode` anywhere. It is the default, and rusqlite's default matches.

- Three crates take `libsql` directly.
  `crates/hylla-storage-libsql/Cargo.toml:14` ·
  `crates/hylla-settings/Cargo.toml:16` ·
  `crates/hylla-audit/Cargo.toml:15`.
  Plus two dev-only: `crates/hylla-cli/Cargo.toml:65`, `crates/hylla-foundation/Cargo.toml:44`.
  Plus `app/src-tauri/Cargo.toml:103` (pinned `=0.9.30`).

- Writes encode the vector as a JSON text literal.
  `crates/hylla-storage-libsql/src/vector.rs:2201` builds `[1,0.5,...]`,
  and the SQL wraps it: `vector(?6)` at lines 1819, 1834, 1853, 2114, 2132, 2166.

**Correction to the count.** I count **11** libsql-exclusive SQL sites in production, not 12:

| # | Site | What is libsql-only |
|---|------|---------------------|
| 1 | `vector.rs:96` | `libsql_vector_idx(...)` index expression |
| 2 | `vector.rs:132` | `embedding F32_BLOB({dim})` column type |
| 3 | `vector.rs:1307` | `vector_distance_cos(n.embedding, vector(?1))` — exact scan |
| 4 | `vector.rs:1414` | `vector_distance_cos(..., vector(?1))` — ANN re-score |
| 5 | `vector.rs:1417` | `vector_top_k('{ANN_INDEX}', vector(?1), ?2)` |
| 6-11 | `vector.rs:1819, 1834, 1853, 2114, 2132, 2166` | `vector(?6)` on INSERT / UPDATE |

The twelfth is in a test: `crates/hylla-foundation/tests/search.rs:85`.
That reconciles the two counts. The only exclusive identifier is still `libsql_vector_idx`.

**New, and it matters.** Plain SQLite accepts our existing DDL unchanged.

Executed probe, host SQLite 3.53.4:

```
CREATE TABLE t (id TEXT, embedding F32_BLOB(4) NOT NULL)   -- accepted
INSERT ... struct.pack("<4f", 1.0, 0.0, 0.5, -2.25)
typeof(embedding) -> 'blob'   length -> 16
read back -> (1.0, 0.0, 0.5, -2.25)   exact
```

`F32_BLOB(n)` is an unknown type name to plain SQLite.
SQLite's affinity rules see the substring `BLOB` and give the column BLOB affinity.
So an existing database opens and reads fine. No `ALTER TABLE` needed to make old files work.

**New, and it also matters.** There is no embedding data.

I scanned every `.db` over 8 KB under the app data dirs and the build volume.
`count(node_id)` on `node_embeddings` — the sanctioned form, never `count(*)` (DL-192).

```
io.hylla.app/hylla.db                           rows=0
io.hylla.app-dev/hylla.db                       rows=0
/Volumes/HyllaBuild/mut1-GATE-GREEN/.hylla/dogfood.db             rows=0   (283 MB)
/Volumes/HyllaBuild/mut1-GATE-GREEN/.hylla/dogfood-fe3b-e4c0.db   rows=0   (283 MB)
... every other hit: rows=0
```

Not one `libsql_vector_idx` index exists on disk either.
The live corpora are also pre-facet — their `node_embeddings` has no `facet` column at all.

So: **no data migration. No index rebuild. No backfill.**
This is a code change and only a code change.

**One thing I did not derive.** libSQL's on-disk byte layout inside an `F32_BLOB` column.
I could not test it, because there are no rows to test against.
It is moot today. It becomes load-bearing only if someone ingests embeddings before we move.
That risk is handled in §5, Unit 0.

---

## 1. The target

### The pins

| Crate | Version | Published | License |
|---|---|---|---|
| `rusqlite` | **0.40.2** | 2026-08-08 | MIT |
| `libsqlite3-sys` | **0.38.2** | 2026-08-08 | MIT |

`libsqlite3-sys` comes in through `rusqlite`'s `bundled` feature. We do not name it ourselves.

### The SQLite it bundles

Read out of the crate tarball, not from a doc:

```
libsqlite3-sys-0.38.2/sqlite3/sqlite3.h:149
  #define SQLITE_VERSION        "3.53.2"
  #define SQLITE_VERSION_NUMBER 3053002
  #define SQLITE_SOURCE_ID      "2026-06-03 19:12:13 d6e03d8c..."
```

Today we ship 3.45.1, dated 2024-01-30, with libSQL's `alt1` amalgamation suffix.

**That is the whole argument for the move in one line.**
We are two years behind upstream SQLite, on a fork nobody else audits.

### Freshness — the 72-hour rule

| Thing | Published | Age today (2026-09-20) | Verdict |
|---|---|---|---|
| rusqlite 0.40.2 | 2026-08-08 | ~6 weeks | PASS |
| libsqlite3-sys 0.38.2 | 2026-08-08 | ~6 weeks | PASS |
| sqlite-vec 0.1.9 | 2026-03-31 | ~6 months | PASS |

Both targets are the newest stable. Neither is younger than 72 hours.
Neither is yanked.
No prerelease is taken: `sqlite-vec 0.1.10-alpha.4` is explicitly NOT a candidate (§3).

Advisories, checked against OSV:

```
rusqlite 0.40.2        0 advisories
libsqlite3-sys 0.38.2  0 advisories
sqlite-vec 0.1.9       0 advisories
libsql 0.9.30          0 advisories   (what we run today)
```

### Licences

All MIT. `sqlite-vec` is MIT/Apache-2.0.

No strong copyleft. Nothing disqualifying.
**No new MPL dependency.** The standing preference to minimise MPL is not touched.
Hylla stays Apache-2.0 end to end.

Bundled SQLite itself is public domain.

### What the bundled build turns on

From `libsqlite3-sys-0.38.2/build.rs:155-166`:

```
-DSQLITE_ENABLE_COLUMN_METADATA
-DSQLITE_ENABLE_FTS3
-DSQLITE_ENABLE_FTS3_PARENTHESIS
-DSQLITE_ENABLE_FTS5
-DSQLITE_THREADSAFE=1
```

**FTS5 is on.** Our keyword search (`nodes_fts` + triggers) needs no change at all.

rusqlite features we would take: `bundled`, `functions`, `blob`, `backup`, `trace`, `limits`.
`functions` is the one that matters — it is how we get cosine distance back (§2).

---

## 2. The vector answer

### Recommendation: a registered Rust scalar function

Register `hylla_vec_cos_distance(BLOB, BLOB) -> REAL` on the connection.
Bind embeddings as raw little-endian f32 blobs.

That is it. That is the whole change.

### Why

**The SQL barely moves.**

Today, `vector.rs:1307`:

```sql
SELECT n.node_id, n.facet, ...,
       vector_distance_cos(n.embedding, vector(?1)) AS distance
FROM node_embeddings n
WHERE {where_clause}
```

After:

```sql
SELECT n.node_id, n.facet, ...,
       hylla_vec_cos_distance(n.embedding, ?1) AS distance
FROM node_embeddings n
WHERE {where_clause}
```

One function name. One dropped `vector(...)` wrapper.

The window function, the `ROW_NUMBER() OVER (PARTITION BY ...)` facet de-dup,
the `LEFT JOIN nodes`, the tie-break ordering, the `LIMIT` —
**all of it is plain SQLite already and none of it changes.**

Keeping the scoring inside SQL is what protects the facet rule
(a node with a content and a summary vector ranks once, at its nearer facet).
Move scoring to Rust and that logic has to be rebuilt by hand.

**Writing gets simpler, not harder.**

Today we render `[0.0123,0.98,...]` as text and ask the engine to parse it back to f32.
A 1536-dim vector is roughly 15 KB of decimal text, parsed on every write and every query.

Plain SQLite writes the bytes:

```rust
let bytes: Vec<u8> = embedding.iter().flat_map(|f| f.to_le_bytes()).collect();
```

6 KB, no parse, exact. `vector_literal` at `vector.rs:2201` is deleted.
This is the task's own point and it is correct — **the port is simpler than what we have.**

**The API is stable and documented.**

```rust
db.create_scalar_function(
    "hylla_vec_cos_distance",
    2,
    FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_INNOCUOUS,
    |ctx| { /* two blobs in, f64 out */ },
)?;
```

`SQLITE_DETERMINISTIC` lets SQLite hoist and cache.
`SQLITE_INNOCUOUS` is needed only if the function ever appears in an index or a view. It will not. Take it anyway; it costs nothing and it documents intent.

### The two alternatives, and why not

**Scan into Rust.**
Pull every candidate blob out of SQLite, score in Rust, sort, take k.

Rejected. It moves the facet de-dup, the scope filter, the HEAD window filter and the
tie-break ordering out of tested SQL and into new hand-written Rust.
The row traffic also grows: today the engine discards non-winners internally;
this would ship every candidate across the boundary.
More new code, more risk, no benefit.

**sqlite-vec.**
A C extension giving `vec0` virtual tables and `vec_distance_cosine`.

Rejected for the distance function. It is a whole extra C dependency to replace
about thirty lines of Rust.

It also registers through `sqlite3_auto_extension` — a **process-global** hook,
loaded by an `unsafe` function-pointer transmute (`sqlite-vec-0.1.9/src/lib.rs:1-4`).
Every connection in the process gets it, including ones inside `app/src-tauri`
that have nothing to do with the corpus. A per-connection registration is the
smaller, more honest surface.

It is still the right answer for §3 if we want an approximate index back one day.

### Performance

Unchanged, or slightly better.

We already full-scan. The scan cost is dominated by reading blobs off disk
and doing 1536 multiply-adds. Both are identical either way.
We save the text encode and the text parse on every write and every query.

Vectorising the dot product is available later if measurement asks for it.
It is not part of this plan.

---

## 3. The approximate index

### Recommendation: drop it. Refuse the declaration loudly.

### What it is today

`VectorSearchMode::Approximate { candidates }` — `crates/hylla-model/src/search_types.rs:122`.
Declared, never the default. `Exact` is the default and DL-345 item 6 says exact is never
silently traded for speed.

It is reachable:

- config: `crates/hylla-config/src/vector_search.rs:39` (`VectorSearchDeclaration`)
- MCP: `crates/hylla-mcp/src/lib.rs:590-598`
- bench: `crates/hylla-bench/src/bin/hylla-bench-search.rs:144`

It is used by nothing. **Zero `libsql_vector_idx` indexes exist on disk.**

### The honest measured cost of keeping it

The DiskANN index cost 97% of corpus size in shadow tables.
Its `search_l` default of 200 caps recall silently — our own comment says so
(`vector.rs:1285-1289`). We already route the exact path around it for that reason.

### Why not sqlite-vec

sqlite-vec's stable release, 0.1.9, is **brute force only.**
I read the C source. No DiskANN. No HNSW.
The single hit for "hnsw" is a comment crediting a math trick
(`sqlite-vec-0.1.9/sqlite-vec.c:168`).

The approximate work lives in a prerelease line that has not moved:
`0.1.10-alpha.4`, published 2026-05-18 — **four months stale**, and an alpha.

So taking sqlite-vec today buys us brute force we already have,
plus a C dependency, plus a process-global extension hook.

Taking the alpha breaks the 72-hour rule's other half — never older than we have a reason for,
never a prerelease we cannot justify — and stakes a declared capability on an unfinished branch.

### What dropping it means in practice

`VectorSearchMode::Approximate` and `VectorSearchDeclaration::Approximate` **stay in the types.**
We do not compile the user's vocabulary away — that would be the §1 violation.

The adapter refuses it:

```
StorageError::UnsupportedVectorMode {
    mode: "approximate",
    reason: "this adapter has no approximate index; declare exact",
}
```

Typed. Loud. Zero mutation. Names the refused parameter.
That is exactly what §10 already requires of a surface that cannot honour a pin.

**This is strictly better than today's silence.** Today an approximate query
silently returns capped recall. After, it says so.

### If he wants it back

The door stays open, and it is a small door.
`sqlite-vec` 0.1.x's `vec0` virtual table drops in behind the same
`VectorSearchMode::Approximate` arm whenever its ANN work reaches a stable release.
Nothing in this plan forecloses that.

---

## 4. The three awkward pieces

### 4a. The streaming reads

**The problem.**

`crates/hylla-storage/src/traits.rs:2278` and `:2312`:

```rust
fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>>;
fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>>;
```

Today `row_stream` (`reads.rs:429-464`) holds a `libsql::Rows` across awaits inside a
`try_unfold`. libsql's `Rows` is owned, so this works.

rusqlite's `Rows<'stmt>` **borrows** the `Statement`, which borrows the `Connection`.
It cannot be held in a `'static` stream, and it cannot cross a `spawn_blocking` boundary.
This is a real, hard blocker, not a nuisance.

**The approach: chunked keyset re-query.**

Reuse code that already exists and is already tested.

`nodes_page` (`reads.rs:352`) and `edges_page` (`reads.rs:388`) already take an
`Option<Cursor>`, already emit a `ResumeKey`, and already build a `Page`.
The stream becomes a loop over them:

```
buffer empty? -> call nodes_page(q, after, Some(CHUNK))
yield from buffer
buffer drained and page was truncated? -> after = page cursor, repeat
page not truncated? -> done
```

`CHUNK` is a declared value, not a compiled constant (§1, DL-196/197).

**Why this is safe, and this is the key point.**

It does not weaken any guarantee, because the guarantee is already weak — by design.

`reads.rs:424-428` states it outright:

> The gate is taken per STEP, never across the drain ...
> a write may commit between two steps — the same committed-state guarantee
> a paged read gives between pages.

So the stream already gives per-step consistency and explicitly not whole-drain consistency.
Chunked re-query gives per-chunk consistency, which is the same promise at a coarser grain.

`nodes_stream_never_sees_another_tasks_open_revision` (`reads.rs:2718`) asserts that a
step never lands inside another task's open transaction. Chunking holds that: each page
call takes the gate for its whole query.

**The rejected alternative.** A dedicated blocking thread per stream, owning its own
`Connection`, feeding an `mpsc`.

Rejected because it needs a second connection, and `lib.rs:1162-1167` already records why
we cannot have one: a second connection cannot share a `:memory:` database, and under
the rollback journal its shared lock turns in-process reads into write contention.

### 4b. Async to sync

**Recommendation: keep every async signature. Change one seam.**

The trait stays `async_trait`. Every caller in every crate is untouched.

Today the gate is:

```rust
pub(crate) async fn lock_write(&self) -> MutexGuard<'_, ()>   // lib.rs:1156
pub(crate) async fn lock_read(&self)  -> MutexGuard<'_, ()>   // lib.rs:1172
```

Both lock the same `write_gate`. Every mutating entry point takes it once and holds it
across its whole statement sequence or transaction.

Replace both with one:

```rust
async fn with_conn<R, F>(&self, f: F) -> Result<R, LibsqlError>
where
    F: FnOnce(&rusqlite::Connection) -> Result<R, LibsqlError> + Send + 'static,
    R: Send + 'static,
```

It takes the gate, runs `f` on `spawn_blocking`, returns the result.
The connection lives in `Arc<Mutex<rusqlite::Connection>>`.

**Why this makes the migration tractable rather than enormous.**

The async is already fake. libsql's local backend is synchronous behind an async facade.
The adapter already funnels every statement through one mutex on one connection.
So the move is behaviour-neutral, exactly as the earlier session found.

And inside the closure the code gets **shorter**. Every one of the ~144 drain sites loses its `.await`:

```rust
// before
while let Some(row) = rows.next().await? { ... }
// after
while let Some(row) = rows.next()? { ... }
```

Transactions get simpler too. Today `hylla-settings/src/retry.rs:255-263` carries a
`respell` helper purely because `libsql::TransactionBehavior` is neither `Copy` nor `Clone`.
rusqlite's is `Copy`. That helper is deleted.

**One gap to name.** libsql has `TransactionBehavior::ReadOnly`; rusqlite does not.
It is respelled at `retry.rs:263` and **constructed nowhere in production** — every real
call site uses `Immediate`. No loss.

**Why not spawn_blocking per statement.** Because a transaction must not be split across
closures. The gate is the correct granularity: one `spawn_blocking` per storage operation,
holding the whole transaction, mirroring exactly what `lock_write` does today.

### 4c. The approximate index

Covered in §3. Drop it, refuse the declaration with a typed error, keep the type.

### 4d. The fourth piece — nobody listed it, and it will bite

`libsql::Error` is in **public error enums in three crates**:

```
crates/hylla-storage-libsql/src/lib.rs:520   Backend(#[from] libsql::Error)
crates/hylla-settings/src/error.rs:359       Backend(#[from] libsql::Error)
crates/hylla-audit/src/error.rs:173          Backend(#[from] libsql::Error)
```

Plus two more `source: libsql::Error` fields at `lib.rs:629` and `:641`.

And `hylla-settings/src/retry.rs` branches on the variant to classify lock contention:

```rust
libsql::Error::SqliteFailure(code, _)    // retry.rs:43-48, :74, :296, :379
    if *code >= 0 && matches!(*code & 0xff, 5 | 6)
```

That is the §9 eight-execution bounded retry for SQLITE_BUSY / SQLITE_LOCKED.
It is a ruled behaviour, and it is keyed on a driver type.

**Approach.** Do this FIRST, before any driver swap — it is the whole of Unit 1.

Introduce `hylla_storage::SqliteFailure { primary: i32, extended: i32, message: String }`.
Make every public `Backend` variant carry that instead of the driver type.
Rewrite `is_retryable_lock` and `classify` against it.

rusqlite carries the same information, in a better shape:
`rusqlite::Error::SqliteFailure(ffi::Error, Option<String>)`, where
`ffi::Error { code: ErrorCode, extended_code: c_int }`
(`libsqlite3-sys-0.38.2/src/error.rs:61-63`).
`5 | 6` becomes `ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked` — typed, not magic numbers.

This unit is **driver-agnostic and can land today**, under the current libsql pin,
with no behaviour change. That is the biggest single piece of prep available.

**Two guards in that file exist only because of libsql, and should die with it.**
Do NOT delete them in Unit 1 — they are still load-bearing under the current pin.
Delete them in Unit 7, each with its own oracle.

1. **The `*code >= 0` guard** (`retry.rs:43-48`).
   Its own comment: *"a NEGATIVE code is a libsql internal marker rather than an SQLite result."*
   rusqlite mints no such marker. The guard becomes dead.

2. **`Failure::LostCode`** (`retry.rs:56-64`, `:73-78`) — this one is a libsql defect we
   are paying for. Its own comment:

   > libsql builds a failed step's error from the connection's LATEST code, read after
   > the step returns, so a statement another task runs on the same connection in between
   > overwrites it ... The real failure is unknown; only a fresh attempt can learn it,
   > so it spends the same budget a lock does.

   So today a `SQLITE_OK` / `SQLITE_ROW` / `SQLITE_DONE` can arrive *as a failure*,
   we cannot tell what actually went wrong, and we burn the eight-execution budget guessing.
   rusqlite propagates the code `sqlite3_step` actually returned, so the arm should become
   unreachable.

   **Not a claim — a thing to prove.** Unit 7's second oracle: the existing test that
   drives a `LostCode` classification must become impossible to trigger through the real
   driver. Keep the arm as a defensive default until that is executed, not reasoned.

---

## 5. The order of work

Each unit has one named oracle. One seam, one assertion.

### Before Unit 1 runs

Four things must be true:

1. **The developer has said go.** He has ruled: plan now, prep now, move on his word.
2. **The tree is quiet.** No builder is mutating these three crates.
3. **A green baseline exists.** `GATE_RESULT: PASS` on the current tree, recorded.
   Without it, a red gate mid-migration cannot be attributed.
4. **Still zero embedding rows.** Re-run the `count(node_id)` scan.
   If someone ingested embeddings in the meantime, Unit 0 below is no longer optional.

### Unit 0 — PREP, no driver change. Prove the blob layout.

Only needed if embedding rows exist when we start. Today they do not.

Write vectors through the current libsql path, then read the raw bytes with plain SQLite
and compare against `f32::to_le_bytes`.

- **Oracle:** a test asserting the raw column bytes of a known vector equal
  the little-endian f32 encoding of that vector, byte for byte.
- **If it fails:** the migration needs a one-time rewrite pass. Scope grows. Stop and re-plan.
- **If it passes:** old databases are readable as-is.

### Unit 1 — PREP, lands now. Get the driver out of the public error types.

Introduce `SqliteFailure`. Replace the three `Backend(#[from] libsql::Error)` variants.
Rewrite `is_retryable_lock` / `classify` against it.

- **Oracle:** `crates/hylla-settings/src/retry.rs` — the existing bounded-retry test that
  feeds a synthetic `SQLITE_BUSY` (code 5) and asserts the retry fires, and the
  `constraint()` (code 19) test that asserts it does NOT. Both stay green, unchanged in
  intent, with `libsql::Error` no longer named in the assertions.
- **Runs under the current pin.** No driver swap. Ships whenever.

### Unit 2 — PREP, lands now. One gate seam.

Collapse `lock_write` / `lock_read` into `with_conn`. Still calling libsql inside.

- **Oracle:** `reads.rs:2718` `nodes_stream_never_sees_another_tasks_open_revision`
  stays green. That test exists precisely to catch a statement escaping the gate.
- **Runs under the current pin.**

### Unit 3 — PREP, lands now. Streams onto pagination.

Rewrite `row_stream` as a chunked loop over the existing `nodes_page` / `edges_page`.
Still calling libsql inside. Chunk size declared.

- **Oracle:** `reads.rs:2078` `edges_stream_and_page_round_trip` — stream output and paged
  output must agree, at a chunk size smaller than the fixture so the loop actually iterates
  more than once.
- **Runs under the current pin.**

> **Units 1-3 are the whole prep.** They land today, on libsql, and they are the
> three hard parts. After them the driver swap is mechanical.

### Unit 4 — THE SWAP. Driver only.

`libsql` -> `rusqlite 0.40.2` with `bundled`. Statement calls lose `.await`.
Vector SQL still uses libsql function names — it will not run yet. That is expected.

- **Oracle:** `cargo check --workspace --all-targets --all-features` compiles.
  Explicitly **not** a test-pass oracle; the vector path is knowingly broken here.

### Unit 5 — The distance function.

Register `hylla_vec_cos_distance`. Swap all 11 sites.
Write blobs directly; delete `vector_literal`.
Change the rendered DDL to plain `BLOB`.

- **Oracle:** `vector.rs` — `top_k_in(&axis(0), k, None, VectorSearchMode::Exact)`
  (the existing test at `vector.rs:6201`) returns the same ordered node ids and the same
  distances as the recorded pre-migration run.
  Same corpus, same query, same answer.

### Unit 6 — Refuse approximate.

Delete `ann_index_sql`, `ANN_INDEX`, `AnnIndexParams` and the `vector_top_k` arm.
The `Approximate` arm returns the typed refusal.

- **Oracle:** a test that calls `top_k_in(..., VectorSearchMode::Approximate { .. })`
  and asserts the typed `UnsupportedVectorMode` error, naming the refused parameter,
  with zero rows returned and zero mutation.

### Unit 7 — settings.db.

Port `hylla-settings` to rusqlite. Delete the `respell` helper (`retry.rs:255-263`)
and the `*code >= 0` libsql-marker guard (`retry.rs:43-48`).

- **Oracle:** `hylla-settings` migrate suite — every `user_version` step v1..vN applies
  in order on a fresh file and the final `PRAGMA user_version` matches.
- **Second oracle (§4d):** a test proving `Failure::LostCode` is unreachable through the
  real driver — drive a genuine failed step with a concurrent statement on the same
  connection, and assert the classification is the real failure, never `LostCode`.
  If it still fires, the arm stays and we say so.

### Unit 8 — audit.db.

Port `hylla-audit`. Same shape.

- **Oracle:** `hylla-audit/src/migrate.rs` v1..v5 ladder, same assertion.

### Unit 9 — the blind surfaces.

`app/src-tauri/Cargo.toml:103` drops its `=0.9.30` pin.
`hylla-cli` and `hylla-foundation` dev-deps follow.

- **Oracle:** the two `GATE_BLIND_SURFACES` steps from §2.1 —
  `tauri-check` and `tauri-test` against `app/src-tauri/Cargo.toml`.
  A workspace gate is blind here (`Cargo.toml:5` excludes it).

### Unit 10 — the gate.

Full §2.1 run on a quiet tree, plus `cargo xtask foundation`.

- **Oracle:** `GATE_RESULT: PASS`, exit 0, read out of a log file, never through a pipe.

### Parallelism

Units 1, 2 and 3 all touch the adapter and must be serial with each other.
Units 7 and 8 are independent crates and **run at the same time**.
Unit 9 waits on 7 and 8.

---

## 6. The rollback

### The short answer

`git revert` the range. There is no state to unwind.

### Why it is that easy

**No data migration.** Zero embedding rows (measured, §0).
Nothing is rewritten on disk, so nothing needs un-rewriting.

**No schema change that old code cannot read.**
The probe in §0 shows `F32_BLOB(n)` and plain `BLOB` are the same thing to SQLite —
one has BLOB affinity by substring, the other by name.
A database written by the new code opens under the old code and vice versa,
**as long as no embeddings were written.**

**Each unit is its own commit.** Units 1, 2 and 3 are driver-agnostic and are worth keeping
even if the move is abandoned — they are better code either way.

### The one-way door, named

**Writing embeddings under the new driver is the point of no return.**

Before that: revert freely.
After that: a revert needs the §0 blob-layout fact to be true, or the rows must be re-embedded.

So the rule is:

> Do not ingest embeddings between Unit 4 and Unit 10.

Not a guess — it follows from the fact that Unit 0's oracle has not been run.

### If it goes wrong half way

| Where it breaks | What we do |
|---|---|
| Units 1-3 | Revert that commit. Nothing else moves. These never touched the driver. |
| Unit 4-5 (compile / distance) | Revert to the Unit 3 tip. Prep survives. Nothing shipped. |
| Unit 6-8 (a crate misbehaves) | Revert that crate's commit only. The crates are independent. |
| Unit 9-10 (gate red) | Revert the whole range to the Unit 3 tip. Keep prep. Re-plan the swap. |
| After a real ingest | Run Unit 0's oracle. If the bytes match, revert. If not, re-embed. |

### Two real risks worth stating

**A half-migrated workspace does not compile.** Units 4-8 cannot all land in one commit
without an enormous diff, but the workspace is red between Unit 4 and Unit 8.
Mitigation: this whole range runs in **one cascade branch** and merges as one wave.
`main` never sees a half state.

**The gate dir can serve a poisoned artifact.** §11 records this, and it is silent in the
false-green direction. A driver swap changes every dependent crate's artifact hash.
Mitigation: `cargo clean -p hylla-storage-libsql -p hylla-settings -p hylla-audit`
before Unit 10's gate, and believe no surprising result in either direction until after it.

---

## 7. What it costs us, honestly

### Lost: the approximate vector index

This is the only real loss. It is not nothing, so I will not call it nothing.

We lose the ability to answer `VectorSearchMode::Approximate` at all.
The declaration survives in the type system and gets a typed refusal instead of an answer.

**How much that hurts today: not at all.**
No caller sets it. No index exists on disk. No corpus has embeddings.

**How much it could hurt later: at large corpus scale.**
An exact scan is O(rows). At a million vectors it will be too slow and we will want ANN back.
The path back is `sqlite-vec`'s `vec0` when its ANN reaches stable release,
or a Rust HNSW behind the same `Approximate` arm.

**What we gain by losing it, measured:** 97% of corpus size in DiskANN shadow tables,
and the end of a silent `search_l=200` recall cap.

### Not lost: everything else

| Capability | After the move |
|---|---|
| Exact vector search | Same. Same scan, same SQL shape, same ranking. |
| FTS5 keyword search | Same. `-DSQLITE_ENABLE_FTS5` is on in the bundled build. |
| Time travel, version windows | Same. Plain SQL, untouched. |
| `apply()` / `apply_cas` / `promote_working` | Same. Plain SQL, untouched. |
| Transactions, `Immediate` behaviour | Same. rusqlite has it, and `Copy`, which is better. |
| Bounded lock retry (§9, eight executions) | Same. rusqlite exposes the same primary/extended codes. |
| `busy_timeout` | Same. |
| Rollback journal | Same. Both default to it. Proven by `0101` header bytes. |
| Async call signatures | Same. Unchanged for every caller. |
| Cursor-drained reads | Same. Chunked, one page at a time instead of one row at a time. |
| `:memory:` databases in tests | Same. |
| `TransactionBehavior::ReadOnly` | Gone. Constructed nowhere in production. |

### Gained

- SQLite 3.45.1 (2024-01-30) -> 3.53.2 (2026-06-03).
- An amalgamation that the whole ecosystem audits, instead of a fork's `alt1`.
- A driver with far more users, so our bugs are likely someone else's bugs first.
- Less code: `vector_literal` gone, `respell` gone, ~144 `.await` gone,
  the `*code >= 0` libsql-marker guard gone.
- Smaller writes: ~15 KB of decimal text per 1536-dim vector becomes 6 KB of bytes.
- **Probably: the end of `Failure::LostCode`** (§4d).
  Today a failed step can arrive carrying `SQLITE_OK`, because libsql reads the connection's
  latest code after the step instead of the step's own. We cannot tell what broke, so we
  spend the retry budget guessing. rusqlite propagates the real code.
  Written as "probably" because it is owed an executed proof, not because I doubt it.

### Not claimed

I am not claiming a speed win. I have not measured one.
The text-encode saving is real but I have not put a number on it, so there is no number here.

---

## 8. The constitution amendment — his ruling, his words

`HYLLA.md:161` says:

> **Storage = ONE trait, ONE adapter: embedded libsql.**

This plan changes the driver behind that adapter. The clause names the driver, so it must move.

**This is the developer's ruling to make. Nothing here is decided.**

Two things worth noticing before the wording:

- The **rule** being protected is *one trait, one adapter* — no second backend,
  no dialect abstraction layer, no Nebula seam assumption.
  The driver name is an implementation detail that got written into the rule.
- The crate is called `hylla-storage-libsql`. A rename is a large, mechanical,
  reviewer-hostile diff across 20 manifests. **Recommend keeping the crate name**
  and letting the clause carry the correction. Rename later, on its own, if ever.

### Draft — for approval or rewrite

> - **Storage = ONE trait, ONE adapter: embedded SQLite.** The adapter is `rusqlite` over
>   a bundled SQLite amalgamation, pinned in `Cargo.toml` with its `WHY`.
>   *(It was libsql through 2026-09; the crate is still named `hylla-storage-libsql` because
>   renaming it buys nothing. DL-XXX carries the reasoning.)*
>   **ONE adapter is the rule and the driver is not** — no second backend, no dialect
>   abstraction, no "portable SQL" layer. A faithful port double for contract tests is not
>   a second adapter.
>   Nebula seam guard: no caller assumes libsql-FTS5 or free-transaction semantics —
>   **now also: no caller assumes any libsql-exclusive SQL function or index expression.**
>   Vector distance is a scalar function this adapter registers on its own connection,
>   never an engine builtin.
>   **The adapter answers `VectorSearchMode::Exact` and REFUSES
>   `VectorSearchMode::Approximate` with a typed error naming the refused parameter.**
>   The mode stays in the declared vocabulary; an adapter that cannot honour it says so
>   rather than silently degrading.

### Notes on that draft

The parenthetical breaks §8's no-history rule for source comments.
I have written it in because `HYLLA.md` already carries dated rulings and a reader
hitting `hylla-storage-libsql` will otherwise think the doc is stale.
**Cut it if he prefers** — the DL entry alone would carry it.

Two other places need the same edit and are **not** part of this draft.
He should rule on them together:

- `HYLLA.md:§10`, the `hylla-storage-libsql` row: *"the ONE adapter"* and its
  `libsql_vector_idx` / FTS5 invariants.
- `SPEC.md` — not audited for this plan. Owed before Unit 10.

### Also owed at approval

- A dated `docs/MVP_DECISIONS_LOG.md` entry, naming what it supersedes.
- A `WHY` comment at the `rusqlite` pin in `Cargo.toml`, per DL-305.
- `docs/DEFERRED.md`: the approximate index, as a named roadmap gap, not a silent drop.

---

## What I am asking for

1. **Go / no-go on the move.** (§1-§4)
2. **Go / no-go on dropping the approximate index.** (§3, §7 — this is the only real loss)
3. **Approve or rewrite the amended clause.** (§8 — your words, not mine)
4. **Permission to land Units 1, 2 and 3 now**, under the current libsql pin.
   They are driver-agnostic, they are better code regardless,
   and they are the three hard parts of the migration.

---

## How to re-derive everything here

```
# the target's bundled SQLite
curl -sL -o l3s.crate https://static.crates.io/crates/libsqlite3-sys/libsqlite3-sys-0.38.2.crate
tar xzf l3s.crate && rg '#define SQLITE_VERSION ' libsqlite3-sys-0.38.2/sqlite3/sqlite3.h

# FTS5 is on in the bundled build
rg 'FTS5' libsqlite3-sys-0.38.2/build.rs

# sqlite-vec stable has no ANN
curl -sL -o sv.crate https://static.crates.io/crates/sqlite-vec/sqlite-vec-0.1.9.crate
tar xzf sv.crate && rg -i 'diskann|hnsw' sqlite-vec-0.1.9/sqlite-vec.c

# the 11 libsql-exclusive production SQL sites
rg -n 'libsql_vector_idx|vector_distance_cos|vector_top_k|F32_BLOB|vector\(\?' \
   crates/hylla-storage-libsql/src/vector.rs

# the driver in public error types
rg -n 'libsql::Error' crates/hylla-storage-libsql/src/lib.rs \
   crates/hylla-settings/src/error.rs crates/hylla-audit/src/error.rs

# rollback journal, and zero embedding rows
# header bytes 18-19 == 0101; count(node_id), never count(*) (DL-192)
```

Probe scripts for the journal-byte scan, the embedding-row scan and the
`F32_BLOB` affinity test are in this session's scratchpad. They are read-only
and they open every database with `mode=ro`.
