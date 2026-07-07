# flyta v0.2.0 soundness evaluation

Repo: `/Users/evanschultz/Developer/hylla/flyta/main`
Verified HEAD: `d7695e8bf1b178adee379dd477338c9ce6d80346` == tag `v0.2.0` (`git log -1 --format='%H %D'`).
Toolchain used: `rustc 1.96.1 (31fca3adb 2026-06-26)` / `cargo 1.96.1`.

## 1. Public API map (from source, not docs)

Workspace (`Cargo.toml`): `crates/flyta-core`, `crates/flyta-rag`, `crates/flyta-query`, `crates/flyta-cli`.

### flyta-core (`crates/flyta-core/src/lib.rs:11-24`)
Modules: `algo`, `db`, `error`, `graph`, `schema`, `search`, `traverse`, `types`.
Re-exports: `Backend, Capabilities, Graph, Options, RawConnection, RawRow` (db.rs), `FlytaError, Result` (error.rs), `Chunk, Dir, Document, DocumentId, Edge, EdgeId, EdgeInput, Node, NodeFilter, NodeId, NodeInput` (types.rs).

**Backend / open (`db.rs:22-34`, `:101-185`):**
- `enum Backend { Libsql (#[default]), Turso }` — dual backend confirmed live, not aspirational. Default is libsql (`db.rs:27`).
- `Graph::open(path, Options)` / `Graph::open_memory(Options)` → `Self::init`. `Options { dim, backend, busy_timeout }`, `Options::new(dim)` defaults to `Backend::Libsql` (`db.rs:64-73`).
- `init` (`db.rs:113-185`): rejects `dim == 0`; opens per-backend (`libsql::Builder::new_local` / `turso::Builder::new_local().experimental_index_method(true)`); sets `busy_timeout`; forces `PRAGMA journal_mode=WAL` on libsql (default is `delete`, ~330µs/row); `PRAGMA foreign_keys=ON` both; creates/reads `tg_meta.dim`, hard-errors `FlytaError::DimMismatch` on reopen with a different dim; runs `schema::migrate`; on libsql runs `schema::heal_libsql_fts` to detect/repair a crash between `drop_fts_indexes`/`rebuild_fts_indexes` leaving FTS5 sync triggers missing (self-heal, not just documented — code path exists at `db.rs:175-177`).
- `Graph::backend()`, `Graph::capabilities()` → `Capabilities { ann: bool, fts_write_pathology: bool }` (`db.rs:36-49`, `192-200`) — callers branch on capability flags, not engine name strings; this is a real seam, not string-matching.
- Connection discipline: single `Mutex<Conn>` write connection (`db.rs:87`, `233-235`), `Conn` enum dispatches `execute/query/execute_batch` to `libsql::Connection` or `turso::Connection` with `turso::Value` as the shared interchange type (`to_libsql`/`from_libsql` converters at `db.rs:394-412`). `RawConnection`/`RawRow` (`db.rs:423-489`) is the one shared low-level seam used by flyta-rag ingestion writes and the CLI's raw reads — no second ad hoc raw-SQL path exists per the module doc comment (`db.rs:414-422`).
- Row materialization: `Rows::next_values` (`db.rs:350-375`) explicitly materializes libsql rows because "libsql rows are views into the live cursor... observed as spurious NULLs" — a documented, worked-around footgun, not silently ignored.

### Types (`types.rs`)
- ID newtypes (`NodeId/EdgeId/ChunkId/DocumentId`) are `String`-wrapped, `Display`/`From<String>`/`From<&str>` via a macro (`types.rs:6-38`).
- `Scope { artifact, branch }` first-class `(artifact, branch)` scoping (`types.rs:61-77`), threaded through `Node/Edge/Document/NodeFilter/NodeInput/EdgeInput`.
- `Node`/`Edge`/`Document`/`Chunk` structs match SPEC §2.1/§2.2 field-for-field (bi-temporal edge: `valid_from/valid_to` fact validity vs `created_at/expired_at` record lifetime, `types.rs:139-172`).
- `name_key()` (`types.rs:298-303`): Unicode-lowercase + whitespace-collapse, used because "the SQL `lower()` of both engines is ASCII-only" — has a real unit test proving non-ASCII correctness (`École`→`école`, `Łukasz`→`łukasz`, `types.rs:322-330`), not just an assertion.

### Error taxonomy (`error.rs`)
`FlytaError` via `thiserror`: `Libsql(#[from] libsql::Error)`, `Turso(#[from] turso::Error)`, `NotFound{kind,id}`, `InvalidInput(String)`, `DimMismatch{db_dim,requested}`, `Json(#[from] serde_json::Error)`. Typed, not stringly-matched; engine errors propagate through `#[from]` rather than being swallowed.

### Traversal (`traverse.rs`)
- `MAX_DEPTH: u8 = 8` hard cap (`traverse.rs:25`), `DEFAULT_NODE_BUDGET` (`:27`), `BUDGET_EXCEEDED_PREFIX` + `is_budget_exceeded()` typed-error helper (`:33-45`) — budget violations return a typed `InvalidInput` the caller can detect, not a silent cap. `neighbors` truncates to `opts.limit` but that's caller-specified and documented at the call site (`traverse.rs:119,146`), consistent with CLAUDE.md's "no silent caps" as long as callers set explicit limits — this crate has no *implicit* corpus-wide truncation found.
- Iterative batched-SQL BFS frontier expansion (per ENGINE_MATRIX.md's rationale: turso 0.6.1 has no recursive CTEs; libsql does but flyta keeps iterative expansion uniformly for budget enforcement — `ENGINE_MATRIX.md:101`).
- One `.expect()` in `traverse.rs:262` (`"path stack in sync"`) — an internal invariant on a Rust-side stack the function itself maintains, not a foreign-input panic path.

### Search (`search.rs`)
- Hybrid BM25 (FTS) + dense cosine legs, fusion by RRF/weighted-sum/none (per CHANGELOG). Two `.expect()`s are internal precondition assertions gated by earlier branches in the same function (`search.rs:475,524,547`: "scoped leg on unscopeable corpus" / "dense_leg called without emb_col") — these are reachable only via a caller-code bug (wrong internal dispatch), not untrusted input; a live test (`query_with_quotes_is_escaped_not_injected`, `search_facade.rs:603-621`) proves an apostrophe in a search string produces a clean typed engine error (`FlytaError::Libsql`/`FlytaError::Turso`), not a panic or SQL injection — confirming params are bound, not string-concatenated.
- ANN plan correctness: CHANGELOG documents a **fixed bug** where the libsql ANN leg applied `expired_at IS NULL` after `vector_top_k`, silently dropping live edges when expired edges occupied the top-k (CHANGELOG.md:102-104); fix verified live by `libsql_ann_plan_falls_back_on_filter_and_scope` test (passed in this run).

### CLI (`flyta-cli`)
`init, ingest, search, graph khop|path, stats, check (invariants S1/S2), migrate`, `--json`, per-command `--backend libsql|turso` with mismatch refusal recorded in `tg_meta` (CHANGELOG.md:88-90). One `.unwrap()` in `main.rs` is inside a `#[cfg(test)]` fn (`main.rs:976`, verified via grep — not in a live command path).

## 2. Gates run in this session (real, not claimed)

```
cargo clean -p flyta-core -p flyta-rag -p flyta-cli -p flyta-query
cargo build --workspace --all-targets   → Finished, 11.20s wall, 0 errors/warnings
cargo test  --workspace                  → 259 tests total, 0 failed, 0 ignored
cargo clippy --workspace --all-targets -- -D warnings  → "No issues found"
```
Full per-suite breakdown (grep of `test result:` lines, 34 suites total incl. 3 empty doctest suites and flyta-query's 0-test unittest suite): sums to **259 passed / 0 failed**. Slowest single suite ~30s (a differential/property suite — `oracle_differential.rs` module doc self-reports "~27s debug-build total... within the SPEC §6.1 <60s budget", consistent with the observed timing). Total `cargo test --workspace` wall time: 50.38s.

No `#[ignore]`d tests were seen skipping silently as PASS (raw `test result:` lines all show `0 ignored`).

## 3. Test depth — verified by reading, not assumed

- **`oracle_differential.rs`** (crates/flyta-core/tests/, 427 lines): a genuine petgraph 0.8 differential harness. Builds seeded random directed graphs (varying n/degree, self-loops at configurable probability, forced parallel-edge upsert attempts, disconnected blocks), mirrors them into `petgraph::DiGraph`/`UnGraph` oracles, and cross-checks flyta's `neighbors` (set equality per `Dir::{In,Out,Both}`), `khop` (frontier sets vs BFS/dijkstra distance layers, incl. multi-seed union), `shortest_path`/`reachable` (length + edge-existence-along-path vs oracle), weak components (vs `petgraph::unionfind::UnionFind`), and triangle counts (vs an independent brute-force adjacency-set counter, not petgraph — avoids oracle-testing-itself for that metric). 21 small instances + 6 medium + 1 large-graph instance (n=300), run **on both backends** via a `for_each_backend!` macro. This is a real, rigorous oracle suite, not a token gesture.
- **`hylla_contract.rs`** (crates/flyta-core/tests/, 364 lines): asserts hylla's exact node/edge props shape (locator byte/line/col fields, `%016x` xxHash64 strings incl. one exceeding `i64::MAX` as an integer, enrichment-lifecycle fields) round-trips **bit-exactly** through `add_node`→`get_node`, `find_nodes` (by `file_path` and by zero-padded hash string — proving string, not numeric, comparison), and through `neighbors`/`khop` traversal results equaling direct `get_node`/`get_edge` reads. Edge-provenance test checks `algo_confidence` f64 **bit-exactness** via `.to_bits()` comparison for 0.1 (not exactly representable) and 0.9375 (exactly representable) — a genuinely careful check, not a loose `assert_eq!` on a float. Also documents/tests a real limitation: `delete_nodes_by_file_path_recipe` notes each `purge_node` is its own transaction, so multi-file eviction is not atomic (an honest disclosed gap, not hidden).
- Cross-referenced against `docs/HYLLA_INTEGRATION.md:1-78`, which explicitly states every round-trip claim it makes is "enforced by `crates/flyta-core/tests/hylla_contract.rs`" — checked and the test file does cover what the doc claims (locator fields, hash strings, enrichment lifecycle, edge provenance).
- Backend-parity testing: nearly every test file uses a `common::for_each_backend!` macro to run against both `Backend::Libsql` and `Backend::Turso`, so the dual-backend claim in ENGINE_MATRIX.md is exercised, not just declared.

## 4. Unsafe / panics / silent-cap audit

- `grep -rn "unsafe" crates --include='*.rs' | grep -v '/tests/'` → **zero matches**. No `unsafe` in non-test code.
- `.unwrap()` in non-test files: 8 hits total (`main.rs` x1, `extract.rs` x4, `adapters.rs` x3) — **all 8 are inside `#[cfg(test)] mod tests` blocks** co-located in those files (verified by reading the surrounding lines); none are on a live request/ingest path.
- `.expect()` in non-test code: 11 hits (`rag.rs` x4, `traverse.rs` x1, `types.rs` x1, `algo/communities.rs` x1, `algo/components.rs` x1, `search.rs` x3). Read each: all are internal Rust-side invariants the function itself just established a few lines earlier (e.g. "props filtered to object above", "docs coerced to array above", "path stack in sync", "system clock before unix epoch", "nonempty candidate set", "tarjan stack underflow", "scoped leg on unscopeable corpus", "dense_leg called without emb_col") — none are on raw user/DB input without a preceding guard. This is defensible defensive-programming `expect`, not swallowed-error risk.
- Silent caps: `traverse.rs` budgets (`MAX_DEPTH`, `node_budget`) surface as typed `FlytaError::InvalidInput` detectable via `is_budget_exceeded()`, not silent truncation; `neighbors`' `.truncate(limit)` is caller-opted (`opts.limit`), matching an explicit-limit-is-fine reading of "no silent caps." No corpus-wide implicit truncation was found in `search.rs`/`traverse.rs` by inspection.
- CHANGELOG documents multiple **real, previously-shipped correctness bugs now fixed with regression tests** (cross-scope edge merge collapse, expired-edge revival losing weight/visibility, ANN post-filter dropping live edges, FTS-string injection of raw NL queries, ASCII-only entity-resolution dedup miss, re-ingest deleting manually-added edges, wrong-dim embeddings persisting on turso) — this is a credible maturity signal: real bugs were found (likely via the oracle/contract suites) and fixed with the CHANGELOG explicitly naming the mechanism, not just "misc fixes."

## 5. flyta-query — literally empty

`crates/flyta-query/src/lib.rs` is **1 byte** (a single `\n`), confirmed via `Read` tool (shows a lone blank line) and `xxd` (`00000000: 0a`, i.e. one newline byte). `Cargo.toml` exists for the crate (workspace member) but there is no code. CHANGELOG (0.1.0 entry) calls it explicitly a "placeholder crate; the GLP planner and query language frontends land in a later phase" (CHANGELOG.md:175-176). **Consequence: flyta v0.2.0 has no query-language/planner surface at all** — every read path a consumer (hylla) would use must go through the `Graph`/`RawConnection` Rust API (CRUD, `find_nodes`, `search`, traversal, `RawConnection` raw SQL) documented in flyta-core; there is no GLP/query-language capability to build on yet, contradicting nothing in the docs (it's disclosed) but meaning any hylla design assuming a flyta query DSL is unfounded — that surface doesn't exist.

## 6. Overall verdict

flyta v0.2.0 is a genuinely mature, well-tested embedded graph-storage crate for its claimed scope (CRUD, hybrid FTS+ANN search, traversal, graph algorithms, RAG ingestion/retrieval strategies, dual libsql/turso backend). Evidence for this: 259/259 tests green across a clean rebuild, clippy `-D warnings` clean, zero `unsafe`, zero prod-path `unwrap`, defensible `expect` usage, a real petgraph-differential oracle suite (not a token one), a real hylla-contract bit-exactness suite matching the integration doc's claims, and a CHANGELOG that names real fixed correctness bugs with the mechanism (evidence the oracle suites are doing genuine work, not rubber-stamping). The one clear gap is `flyta-query`, which is completely unimplemented (1-byte file) — any consumer expectation of a query-language/planner surface in v0.2.0 is unfounded; everything must go through the Rust `Graph` API today.

## Sources (every claim above traced to a tool call in this run)
- `git log -1 --format='%H %D'`, `git tag -l` (HEAD/tag identity)
- `Read`: CHANGELOG.md, ENGINE_MATRIX.md, docs/HYLLA_INTEGRATION.md (1-80), crates/flyta-core/src/{lib,db,error,types}.rs (full), crates/flyta-core/tests/{hylla_contract,oracle_differential}.rs (full)
- `Bash`/`grep`: unwrap/unsafe/expect audits, flyta-query file listing + `xxd`, test-file inventory (`find`), `grep -n` for budget/truncate constants and the injection test
- `Bash`: `cargo clean` + `cargo build --workspace --all-targets`, `cargo test --workspace` (full output captured), `cargo clippy --workspace --all-targets -- -D warnings`
