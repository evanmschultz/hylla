# flyta — status digest (verified 2026-07-07): DOCS-ONLY, do not depend yet

`github.com/hylla-io/flyta` (working name "tursograph") is at **1 commit**. The entire Rust tree
is **3 lines of executable code** (`flyta-cli/src/main.rs`: `fn main(){ println!("flyta — pre-alpha"); }`);
`flyta-core`, `flyta-query`, `flyta-rag` are **empty `lib.rs` (0 LOC)** with empty `[dependencies]`.
`Cargo.lock` has zero third-party crates. There is NO engine, NO API, nothing to call.

**Decision (per docs/DEPENDENCIES.md ruling #1):** the embedded storage adapter (`hylla-storage-turso`)
targets **libsql 0.9.30** behind the `Storage` trait NOW (verified, in-process, no Docker, FTS5 +
native vector). flyta slots in later as another `Storage` impl once `flyta-core` actually lands
`Graph::open`/`add_node`/`add_edge`/`find_nodes`/`search`.

## The one reusable asset — flyta's ENGINE_MATRIX.md (verified turso 0.6.1 ground truth)
If we later target the pure-Rust `turso` engine instead of libsql, these verified constraints apply:
- Open: `turso::Builder::new_local("graph.db").experimental_index_method(true).build().await?` (the flag is REQUIRED for FTS + vector indexes); `.connect()` sync, multi-conn OK; `:memory:` supported.
- Recursive CTEs ❌ NOT shipped in 0.6.1 → khop/paths/reachability must be iterative Rust frontier expansion.
- BM25 FTS ✅ (Tantivy): `fts_match`/`fts_score`, `WITH (tokenizer=…, weights=…)`; `fts_highlight` ⚠ single-column.
- Dense ANN/DiskANN ❌ → brute-force `vector_distance_cos` scan only. Sparse: `vector32_sparse('[...]')` BLOB + `vector_distance_jaccard` + `USING toy_vector_sparse_ivf`.
- MVCC/`BEGIN CONCURRENT` ❌ panics with indexes → single-writer WAL only. Beta: wrong feature combos PANIC not error.

## flyta's designed port (target shape, for when it lands) — SPEC §9 `GraphRagStore`
async trait with `capabilities/health/upsert_nodes/upsert_edges/expire_edges/get_nodes/find_nodes/
neighbors/khop/shortest_path/subgraph/search/retrieve/ingest`, pagination+budget on every list method,
errors carry a `Retryable` flag. flyta's `docs/HYLLA_CONSUMER_ANALYSIS.md` already lists 9 gaps vs
Hylla's needs (per-node byte-range locator + xxHash64 drift gate, (artifact_id,branch) tenancy, typed
node-kind families, edge provenance/confidence tiers, forward-only integer versions vs flyta's
bi-temporal model, content-addressed blobs, enrichment lifecycle, dep-surface vuln JOIN). So even the
flyta design is not yet a full fit — Hylla's own `hylla-storage` trait is the source of truth.
