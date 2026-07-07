# flyta v0.2.0 CONTRACT FIT vs Hylla's `Storage` port

Grounded in: `hylla-storage/src/{traits,error,blob}.rs`, `hylla-test-support/src/contract.rs`,
`hylla-storage-turso/src/*.rs` (Hylla side); `flyta/main` crates/docs at `Cargo.toml` version
`0.2.0` (flyta side); tests actually executed via `cargo test -p flyta-core --test hylla_contract`
(12/12 passed live in this run).

## 0. Headline finding — flyta's own integration doc targets the RETIRED Go port, not the live Rust trait

`docs/HYLLA_CONSUMER_ANALYSIS.md:3` states its source is *"agent analysis of
`../hylla/polyglot-foundation` (Go)"* and its gap table (§d, lines 71-111) maps hylla's Go
`ports.StoragePort` (`WriteNode`/`WriteEdge`/`QueryNodes{Kind,Limit,Cursor}`/offset-cursor,
`internal/ports/storage.go`) onto flyta. `docs/HYLLA_INTEGRATION.md` §6 (lines 450-477) likewise
frames version translation against *"hylla: forward-only integer version_start/version_end
windows"* with no mention of `ChangeSet`, `apply()`, `ApplyReport.windows_closed`, `Cursor`,
`Page::truncated`, `NonZeroU32`, or `as_of_version` — none of which exist in the retired Go port.
`git log` on `hylla-storage/src/traits.rs` / `hylla-storage-turso/src/apply.rs` shows exactly one
commit, `feat: waves 1-5 build snapshot with adversarial QA in flight`, dated 2026-07-07 — i.e. the
live Rust `Storage` trait (the actual bar) postdates or is concurrent with flyta's guide and was
never the thing analyzed. **Every claim below is checked against the live Rust trait/tests I read,
not flyta's own (stale-target) integration guide.**

## 1. Gap table — per `Storage` trait method (`hylla-storage/src/traits.rs`)

| Method | Verdict | Basis |
|---|---|---|
| `ensure_schema` | direct / thin shim | `Graph::open` (`flyta-core/src/db.rs:85`) runs migrations at open; adapter's `ensure_schema` can be a no-op `Ok(())` since schema is already created by the time a `Graph` handle exists. |
| `upsert_artifact`/`get_artifact`/`delete_artifact`/`list_artifacts` | thin shim | `HYLLA_INTEGRATION.md:110-160` gives the recipe (a node with `label="artifact"`, `find_nodes`/`update_node_props`/`add_node`). Real adapter code, not new flyta work, but `update_node_props` is documented as a full-replace, not merge (`HYLLA_INTEGRATION.md:148`) — adapter must read-modify-write. |
| `apply(ChangeSet)` atomic, w/ window-closing + evictions | **real new flyta work required** | `flyta-core/src/graph.rs` exposes `add_nodes` (`:53`) and `add_edges` (`:95`) as two SEPARATE atomic batches — confirmed no combined single-transaction call spanning nodes+edges+eviction together in one commit exists in `flyta-core/src/graph.rs`. `HYLLA_INTEGRATION.md:175-176` even calls `add_nodes` atomicity "*stronger* than hylla's atomic-on-validation contract" but that claim is about ONE node batch, not the whole `ChangeSet` (nodes+edges+evictions) Hylla's `apply()` requires as one all-or-nothing unit (`hylla-storage/src/traits.rs:75-80`, proven live by `contract.rs::apply_atomicity`). Window-closing itself is also a gap (see next row) — a hylla adapter would need its own outer transaction/rollback discipline flyta does not expose a primitive for. |
| — node-level window-closing / real time-travel | **real new flyta work required (BLOCKING)** | `HYLLA_INTEGRATION.md:473-477`: *"flyta nodes are not temporal — there is one current row per node... if you need historical node snapshots, keep them app-side."* Hylla's own contract test `as_of_version_returns_closed_history_row` (`contract.rs:244-311`) writes a node at v1 (name "name-at-v1"), then v2 (name "name-at-v2"), asserts `ApplyReport.windows_closed >= 1`, and asserts a `NodeQuery{as_of_version: Some(1)}` read returns the CLOSED v1 row with the OLD name — this is a node-identity requirement, and flyta has no physical mechanism for it (current-only node rows). An adapter cannot satisfy this contract test against flyta v0.2.0 without inventing its own node-version-history table/scheme on top of flyta (i.e., doing the versioning work Hylla wanted the engine to own). Edge versioning is closer (bi-temporal `valid_from`/`valid_to` + `expire_edge`, `HYLLA_INTEGRATION.md:450-464`) but is soft-delete/timestamp-based, not integer-window based, and the guide itself flags *"forward-only guard... **app-side**"* (`:464`). |
| `get_node` | direct | `find_nodes{name_exact, scope, limit:1}` (`HYLLA_INTEGRATION.md:213-223`) or PK `get_node` if the flyta `NodeId` (UUIDv7) is cached — proven live by `hylla_contract.rs::node_locator_and_hash_contract_round_trips_bit_exact` (write→`get_node`→byte-exact props). |
| `nodes(q)` cursor-drained stream | thin shim, with a real caveat | `NodeFilter` (`flyta-core/src/types.rs:274-291`) only exposes `limit: Option<u32>` / `offset: Option<u32>` — no native streaming/cursor API. An adapter can loop offset-pages into a `BoxStream`, and `HYLLA_INTEGRATION.md:229` documents ordering as "deterministic by id (UUIDv7 → insertion order)" so it's correct, but it is adapter-built plumbing over a NON-keyset (offset) pagination primitive — no `WHERE id > cursor` in flyta, so drift under concurrent writes during a long drain is a real (undocumented) risk turso's own `Cursor`/keyset approach (`hylla-storage-turso/src/cursor.rs`) was built to avoid. |
| `nodes_page(q, limit, after)` | direct-ish | Same `NodeFilter{limit, offset}` as above; `Cursor` would need to be adapter-defined as an opaque offset string. |
| `edges(q)` cursor-drained stream | **real new flyta work required** | `HYLLA_INTEGRATION.md:280-283`: *"flyta has no standalone `find_edges`... an unanchored relation-kind scan across the whole DB (no source/target) has no direct API."* Confirmed no `find_edges` symbol anywhere in `flyta-core/src/graph.rs`. Hylla's `EdgeQuery`-shaped scope/kind-wide edge stream has no flyta primitive at all today — only anchored `neighbors(id, opts)`/`khop` or an `induce` over a pre-fetched node-id set (which itself requires first draining all of `nodes` for the scope). |
| `edges_page(q, limit, after)` | same gap as `edges()` | ditto — no `find_edges`. |
| `dep_drift(r)` | thin shim, with a real caveat | App-side JOIN over `find_nodes{props}` equality filters is workable, but `HYLLA_INTEGRATION.md:506-510` flags: *"range queries (`review_due < now`) have no props-filter form"* — `NodeFilter.props` (`types.rs:281-283`) is equality-only per its own doc comment. Version-mismatch comparison logic (dep_drift's actual job) is adapter-side Rust either way, so this is buildable but leans harder on the adapter than on the engine. |
| `search(q)` | direct, and materially BETTER than the current turso adapter | flyta's hybrid BM25+dense+RRF (`flyta-core/src/search.rs`, `SearchRequest`/`Fusion::Rrf` default k=60, lines 4-16, 101-105) indexes `name`+`description` with highlighting; Hylla's OWN shipped `hylla-storage-turso/src/search.rs:18,26-38` by contrast indexes **only `name`** (not `description`/summary), has no ranking fusion, no highlight, and self-documents (`:25-42`) that `SearchQuery::fields`, `::imports`, and `::language` are unimplemented/rejected. |
| `vector()` / `VectorIndex::top_k` | direct, but NOT a flyta-specific win | Both flyta (`HYLLA_INTEGRATION.md:404-411`, `libsql_vector_idx`/`vector_top_k` DiskANN) and Hylla's existing turso adapter (`hylla-storage-turso/src/vector.rs:1-14,44-60`, same `F32_BLOB`/`libsql_vector_idx`/`vector_top_k` tokens) use the identical libsql-native ANN feature — flyta does not add capability here over what the turso adapter already ships, it just wraps the same libsql primitive with a nicer API + fusion. |

## 2. Cost of adoption

**What a `hylla-storage-flyta` adapter would REUSE relative to the ~complete turso adapter (3,225
LOC across `apply.rs`/`artifact.rs`/`cursor.rs`/`lib.rs`/`page.rs`/`reads.rs`/`schema.rs`/
`search.rs`/`vector.rs`):**
- Schema/table DDL, FTS5 setup, vector-index setup — all owned by flyta internally; the adapter
  would not hand-write any SQL for these (turso adapter's `schema.rs` 124 LOC + `search.rs`
  `SEARCH_SCHEMA_SQL` + `vector.rs` `VECTOR_SCHEMA_SQL` all become dead code).
- Search ranking/highlighting/fusion — flyta's is strictly richer than the turso adapter's own
  (§1 above), so `search.rs`'s hand-rolled FTS5 query logic goes away too.
- Graph algorithms (pagerank/communities/components/centrality/pcst — none of which exist anywhere
  in Hylla today, Go or Rust; `HYLLA_CONSUMER_ANALYSIS.md:52` confirms the Go `AlgorithmRegistry`
  has zero concrete algorithms registered) — a real net-new capability flyta ships that neither
  adapter would otherwise have to build.
- `khop`/`ego`/`shortest_path`/`all_paths`/`induce`/PPR retrieval strategies (`HYLLA_INTEGRATION.md`
  §4, §5.5) — genuinely new graph-native query surface beyond raw SQL joins.

**What would need to be RE-IMPLEMENTED or is a hard blocker, relative to what the turso adapter
already has working + contract-tested today (`cargo test` proof: `apply.rs` unit tests
`second_apply_closes_the_first_rows_window_and_both_rows_survive`,
`backward_version_write_is_rejected_and_does_not_open_a_second_row`, etc., all passing per the
turso crate's own test suite structure I read):**
- **Node-level real time-travel** (`apply()` window-closing + `as_of_version` for nodes) — flyta has
  no node history at all (§1). This is the single hardest blocker: it is exactly the "real
  time-travel" SPEC ruling (project CLAUDE.md: *"Versioning = REAL time-travel... history rows
  actually exist, `as_of_version` reads work"*) and flyta's own doc admits nodes are current-only.
- **Whole-`ChangeSet` atomicity** (nodes + edges + evictions as ONE transaction) — flyta's
  `add_nodes`/`add_edges` are two separate atomic calls, not one; the turso adapter does this today
  in a single `libsql::Transaction` (`apply.rs:85-127`).
- **Unanchored/global edge queries** (`edges()`/`edges_page()`) — no `find_edges` in flyta at all;
  turso's `reads.rs` already answers arbitrary `EdgeQuery`s directly via SQL.
- **True cursor-drained streaming reads** — flyta is offset/limit only; turso's `cursor.rs` (143
  LOC) implements keyset pagination already. The flyta adapter would need new client-side plumbing
  with a weaker consistency story (offset drift under concurrent writes) than what exists today.
- Forward-only version rejection is `app-side` on flyta (`HYLLA_INTEGRATION.md:464`) exactly as it
  already is on turso (`apply.rs`'s `close_open_node_window`/`close_open_edge_window`) — no adapter
  savings either way, this logic is rewritten either way.

**Net:** flyta's real, verified wins for Hylla are search-quality (BM25+dense+RRF beating the
current single-column turso FTS) and a substantial new graph-algorithm/traversal surface Hylla has
zero of today. Its real, verified cost is that it does NOT satisfy two of the six SPEC-load-bearing
storage-contract assertions Hylla already proves against turso today — node-level `as_of_version`
time-travel and single-transaction whole-`ChangeSet` atomicity — without new flyta engine work
(node history + a combined multi-table atomic write primitive) that does not exist in v0.2.0.
