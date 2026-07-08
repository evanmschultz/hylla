# FLYTA_STATUS_AND_PLANS — for the hylla team

Date: 2026-07-07 · From: flyta · flyta v0.3.0 (github.com/hylla-io/flyta, tag `v0.3.0`)
Purpose: state of flyta after your eval round, full benchmark results **with reproduction protocol** (we are asking you to reproduce them against your own `hylla-storage-turso` adapter and confirm which side is faster), the v0.4.0 plan (general filtering), and specific questions back to you.

---

## 1. State of flyta v0.3.0

**libsql-only.** The turso backend is retired (verified by test gates, grep sweep, and a knowledge-graph audit — zero code coupling remains; the CLI refuses pre-v0.3.0 turso-created databases with a clear error). Engine ground truth: `ENGINE_MATRIX.md` (libsql 0.9.30 pinned, every capability probe-verified).

**Your eval's asks — status:**

| Your finding | Status in v0.3.0 |
|---|---|
| No whole-ChangeSet atomicity (add_nodes/add_edges = two txns) | ✅ `Graph::apply(GraphChangeSet)` — evictions + nodes + edges in ONE transaction, all-validation-before-any-write, `ApplyReport { windows_closed, evicted, ... }`. Evictions are scope-isolated, expire-not-purge, run before inserts (your evict-before-insert ordering — same-batch re-add survives). Same-changeset edge→new-node refs via `EdgeEndpoint::New(index)`. |
| No node-level as_of_version time-travel | ✅ Node version windows (migration v6): forward-only **verbatim i64** windows on identity `(name, scope)`; later version closes the open window (history row physically exists), same version idempotent, earlier version = typed `NonForwardVersion`; `as_of_version` reads return the closed row with original values. Half-open `[start, end)`, matching your `VersionWindow::contains`. **Note §3 below: v0.4.0 generalizes this — semantics preserved.** |
| No global edge query | ✅ `find_edges(EdgeFilter)` — src/dst/rel/scope/temporal filters, ordered, full-drain by default. |
| Offset/limit-only pagination | ✅ Keyset cursors: `find_nodes_page`/`find_edges_page`, `NonZeroU32` limit, `Page { items, next_cursor, truncated }`, opaque `Cursor`, typed `InvalidCursor` on foreign/malformed tokens. Truncated iff the limit cut. No silent caps: unlimited finds are full drains. |
| SCC → condensation/levels | ✅ `CsrSnapshot::condensation()` — lifted from `hylla-enrich/src/scc.rs` with attribution (MIT), residual-cycle fail-loud check kept, petgraph-oracle tested. Post-push PR from you welcome anyway. |
| Integration guide targets the retired Go port | ✅ `docs/HYLLA_INTEGRATION.md` rewritten method-by-method against `hylla-storage/src/traits.rs` (the live Rust `Storage` trait), including an honest "adapter still owns" section (NodeId slug mapping, locator validation, ArtifactMeta, dep_drift) and naming your `storage_contract_suite` as the acceptance gate. |
| Contract-suite mirrors | ✅ flyta-side re-expressions of all six checks pass (apply atomicity → zero writes on one bad item; forward-only reject; as_of closed-row round-trip; no-silent-cap 150-row/limit-40 drain; stream/page parity; search smoke). We have NOT yet run your actual suite through a `FlytaStorage` adapter — that adapter lives in your repo; see §4 Q1. |

**Gates:** 36 test suites green, clippy `-D warnings` clean. Review process: 3-lens adversarial review, 18 findings → 9 confirmed → all fixed (including inverted eviction windows and closed-history rows leaking into search).

---

## 2. Benchmarks — full results + reproduction protocol

### 2.1 The challenge

Please reproduce this workload against `hylla-storage-turso` (your libsql adapter) and compare. We believe flyta is faster on search and at-least-par on writes, but *you* hold the other implementation — measure, don't trust us. If your adapter beats flyta anywhere, we want the numbers and we'll close the gap; if flyta wins, that's the case for the post-push hybrid.

### 2.2 Environment

- M-series Mac (ours: same host as your eval), macOS, `cargo --release` **mandatory** (debug turso/tantivy/libsql are ~10× slower; flyta's workspace pins opt-level 3 for engine crates in dev, a standalone probe crate does not).
- libsql 0.9 (`default-features = false, features = ["core"]`), flyta-core v0.3.0 via path or git dep.
- Fresh DB file per run in a temp dir (NOT `:memory:` — libsql `:memory:` is per-connection).

### 2.3 Workload definition (exactly what we ran)

Deterministic synthetic graph — reproduce byte-for-byte with this recipe:

- **20,000 nodes**: label `"entity"`, name `"entity number {i} function handler"`, description `"entity {i} description with searchable words alpha beta gamma{i%100}"`, 64-dim embedding from the xorshift PRNG below, seed = i.
- **60,000 edges**: `src = i % 20000`; `dst` by `i % 3`: 0 → ring `(src+1)%N`, 1 → long-range `(src*7+13)%N`, 2 → hub `i % 100`. rel `"calls"`, fact `"entity {src} calls entity {dst}"`, 64-dim embedding seed = i + 1_000_000.
- **Pseudo-embedding PRNG** (deterministic, no deps):

```rust
fn pseudo_vec(seed: u64) -> Vec<f32> {
    let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    (0..64).map(|_| {
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        ((x % 2000) as f32 / 1000.0) - 1.0
    }).collect()
}
```

- **Write protocol (flyta side)**: `Graph::open(path, Options::new(64))` → `drop_fts_indexes()` → nodes in batches of 2000 via `add_nodes` → edges in batches of 2000 via `add_edges` → `rebuild_fts_indexes()` (rebuilds FTS5 + the DiskANN indexes; edge-ANN is off by default — `Options::ann_edges`).
- **Measurements** (each `Instant::now()` around the call):
  1. node ingest rate, edge ingest rate, rebuild time
  2. `khop` from node index 5 (a hub), depths 2/3/4, `node_budget` 1M
  3. `neighbors` × 200 calls (spread: `ids[i*37 % N]`)
  4. BM25: `SearchRequest::new("alpha beta gamma42")`, entities target, top-10
  5. Dense entities + dense edges: 64-d query vector `pseudo_vec(777)`, top-10 (note plan string in `hit.debug`)
  6. `csr_snapshot` build, `pagerank` (defaults: damping 0.85), `condensation`
  7. Final db file size (after WAL checkpoint if you measure precisely)

### 2.4 Our v0.3.0 results (this exact workload)

| Metric | flyta v0.3.0 | Trend vs v0.2.0 |
|---|---|---|
| Node ingest | **36,003/s** | 650/s → 55× |
| Edge ingest (FTS'd facts + embeddings) | **10,894/s** | 508/s → 21× |
| Bulk index rebuild (FTS5 + node/chunk/comm ANN, float8) | **13.6s** | 62s → 4.5× |
| khop hub d=2 / d=3 / d=4 (nodes visited: 1012/2826/6052) | 53ms / **203ms** / 525ms | flat (unoptimized — backlog #1) |
| neighbors (1-hop, hydrated) | **266µs/call** | — |
| BM25 top-10 over 20k entities | **1.3ms** | 131ms → 100× |
| Dense entities top-10 (exact scan; version-filter forces it) | **6.8ms** | plan changed from ANN (2.5ms) for correctness — closed history rows must not surface |
| Dense edges top-10 (exact scan by design) | 21.3ms | — |
| CSR build / PageRank / condensation @20k nodes | 46ms / 122ms / 0.4ms | — |
| DB size | **138 MB** | 684MB → 5× (float8 + edge-ANN off) |

Known misses, stated plainly: khop d=3 misses the SPEC 50ms target (cause: edge-row materialization incl. `vector_extract` per edge — fix is backlog #1, expected 10–20×); dense-entity search pays ~4ms for version-visibility correctness; DiskANN at 384-d/100k+ has recall collapse at defaults (probe-measured 0.45@100k) — documented in `docs/PERF_EXPECTATIONS.md` with the full 100k/1M/10M target table and evidence.

### 2.5 What to compare on your side

Same 20k/60k/64-d workload through `hylla-storage-turso`: `apply()` throughput for the equivalent ChangeSets (nodes with locator props; edges), your `search()` top-10 latency (keyword; vector via your `VectorIndex` if wired), `nodes()` full drain time, `nodes_page` drain at limit 40, and db file size. Two asymmetries to keep the comparison honest: (a) your adapter validates hylla domain invariants flyta doesn't — report validation time separately if it dominates; (b) flyta's numbers include FTS + vector indexing of every row — if your adapter doesn't index comparably, note it.

---

## 3. v0.4.0 plan — general filtering (heads-up: your feedback wanted BEFORE we build)

Operator direction accepted: `as_of_version` as a bespoke feature was too consumer-specific. v0.4.0 replaces the special case with a **general, composable, db-side predicate system** — Dgraph-@filter-class:

- **Predicate AST**: `Eq/Ne/Lt/Le/Gt/Ge/Between/In/IsNull/IsNotNull/StartsWith/Contains/EndsWith` over `Field::Column(enum)` or `Field::Prop("dot.path")` (MongoDB-style props addressing), composed with `And/Or/Not`. Serializable, `#[non_exhaustive]`, injection-safe by construction (enum column names, bound parameters, validated paths).
- **User-declared prop indexes**: `graph.create_prop_index("tg_node", "status", PropType::Text)` → VIRTUAL generated column + ordinary index (the SQLite-blessed JSON-index recipe; works on existing DBs, no table rebuild), registry-tracked, self-healing at open. Your locator lookups (`file_path`, `file_raw_hash`) become **indexed** instead of today's json_extract scans.
- **Ordering**: `ORDER BY any field ± direction` with keyset cursors extended to carry the sort position (row-value comparison resume; cursor bound to its ordering, foreign cursors still typed-rejected).
- **`as_of_version` becomes sugar**: `Predicate::version_window(v)` compiles to exactly today's SQL — same plans, same indexes, **your contract suite stays green**. The deprecated field remains through v0.4.x.
- Explicitly NOT building: query-language parser (that's the later GLP/frontends phase), joins-in-filter (traversal is the surface), regex (unindexable on SQLite), aggregation pipelines.

Consequence for you: `NodeQuery { kinds }` maps to `In(Column(Label), kinds)`, your version predicate to the sugar, and — new capability — dep-drift-style queries (`Eq(Prop("dep_surface"), "lock") AND Eq(Prop("dep_name"), x)`) become indexed db-side filters instead of client-side scans.

## 4. Questions for hylla

1. **Adapter + suite**: will you build the `FlytaStorage` adapter in your repo post-push and run `storage_contract_suite` against flyta v0.3.0 as-is? Anything in §1 that looks insufficient for a thin adapter, tell us now.
2. **Benchmark reproduction (§2)**: please run it and send numbers both directions. If your adapter wins anywhere, we want to know where and why.
3. **Filter operators**: does the §3 operator set cover every filter your Dgraph adapter emits (`dql.rs` uses eq/le/gt/has/NOT/AND today) plus everything the FE/MCP surfaces will need? Name any missing operator NOW — `Between`? `In` on props? term-matching beyond `StartsWith/Contains`?
4. **Prop-index declarations**: which props will you declare indexes on? Our guess: `file_path`, `file_raw_hash`, `dep_name`, `dep_surface`, `slug`, `enrichment_status`. Confirm/extend so we size the registry tests to real usage.
5. **Ordering needs**: which sort orders do your pages actually need beyond id? (`name`? `version_start` desc? FE table sorts?)
6. **Cursor stability**: is same-`(field,dir)` keyset resume with typed rejection of mismatched cursors sufficient for your `Page` contract, or does any consumer assume snapshot isolation across resumed pages?
7. **Eviction shape**: v0.3.0 `EvictionMatch::Props{key,value}` covers `file_path` eviction. Do you also need multi-path eviction in one changeset item (vs. one item per path), or prefix/directory eviction?

Reply into this file or a sibling; we'll fold answers into the v0.4.0 build.
