# Vector index research — what a neighbour is, and whether we need an index (2026-09-17)

Research subagent report, landed from its hand-back. Measurements ran on libsql 0.9.30 (the pinned
crate), Apple M2 Max, synthetic uniform vectors; scratch benchmark code lives outside the repo. Some
quotes passed through a summarizer (Milvus, Turso blog) and are marked. Accessed 2026-09-17.

## Verdict

For 20k–200k vectors, run EXACT vector search (`vector_distance_cos` + ORDER BY + LIMIT over the
scope- and HEAD-filtered rows) as the default, and keep the ANN index as an opt-in declaration.

## F-A — repo defect, measured: vector search can silently under-return

- `crates/hylla-storage-libsql/src/vector.rs:1085-1091` and the query at `:1139-1146` pass
  `fetch_k = total` to `vector_top_k`, with a comment claiming this guarantees the filtered first-k is
  the TRUE result, "never a silent undercount".
- libsql 0.9.30 source (`libsql-sqlite3/src/vectordiskann.c`, tag `libsql-0.9.30`) refutes it: the
  search beam is capped at `search_l` (default 200); a candidate is dropped once the beam is full;
  output is `MIN(k, ctx.nTopCandidates)`; the search starts from a random row.
- Measured (20k x 512, default index, same call shape): `k_requested=20000 rows_returned=204`, then
  203, 203; true top-10 present 9/10. The count varies run to run, and the HEAD/scope filter only sees
  ~200 candidates — a silent cap, against NO SILENT CAPS.
- The fix is exact scan, not a larger k.

## 1. What a "neighbour" is — vector-space proximity, not code edges

- libsql chooses edges purely by vector distance with alpha-pruning (`vectordiskann.c:1174`), over
  the embedding column only (`libsql_vector_idx(embedding)`, `vector.rs:77-78`). Tree-sitter or LSP
  edges never enter it.
- Turso docs (https://docs.turso.tech/features/ai-and-embeddings): `max_neighbors` is "How many
  neighbors to store for every node in the DiskANN graph"; "The DiskANN algorithm trades search
  accuracy for speed, so LibSQL queries may return slightly suboptimal neighbors for tables with a
  large number of rows."
- HNSW (https://arxiv.org/abs/1603.09320) and DiskANN (NeurIPS 2019, billion-scale on one
  workstation) are the same family: proximity graphs for approximate search.
- **Why the index is so big:** libsql stores each neighbour's full vector, not just its id. Default
  `max_neighbors = MIN(3*(sqrt(dims)+1), 50*nodeOverhead/edgeOverhead + 1)` (`:530`, source comment:
  "50x of the disk size increase is the current upper bound"). At 1536 float32: node 6,160 bytes,
  M = 51, block = 6,160 + 51 x 6,160 = 320,320 bytes — exactly the measured ~320 KB. float8 with M=20
  gives ~37.5 KB, matching the measured 37 KB. FAISS HNSW, by contrast, stores ids only:
  "(d * 4 + M * 2 * 4) bytes per vector".

## 2. Is an ANN index best practice at our scale? Vendors prefer exact when small

- FAISS: "If you plan to perform only a few searches (say 1000-10000) ... direct computation is the
  most efficient option"; "The only index that can guarantee exact results is the IndexFlatL2 or
  IndexFlatIP."
- pgvector: "By default, pgvector performs exact nearest neighbor search, which provides perfect
  recall"; an approximate index "trades some recall for speed" and gives "different results".
- Qdrant `config.yaml`: full scan preferred below `full_scan_threshold_kb: 10000` (~1,600 vectors at
  1536 float32, per segment or filtered set).
- Weaviate: the flat index "is ideal for use cases with a small object count"; its dynamic index
  switches to HNSW above 10,000 objects by default.
- sqlite-vec (secondary, byte-checked): brute force over 100k vectors on an M1 mini took 105 ms at
  1536 dims and 214 ms at 3072.

**Measured here (exact ORDER BY ... LIMIT 10, median of 10 warm queries):**

| Vectors x dims | Exact scan |
|---|---|
| 20k x 512 | 26.5 ms |
| 20k x 1536 | 63.4 ms |
| 200k x 512 | 269.8 ms |
| 200k x 1536 | 633.8 ms |

ANN at 20k x 1536 (float8, M=20): 4.6 ms but recall@10 = 0.345, build 100.8 s, database 164 MB ->
913 MB. ANN at 20k x 512 (defaults): 11.3 ms, recall@10 = 0.764, build 263.9 s, database 2.23 GB.
Uniform random vectors are a worst case for ANN recall; recall on real embeddings is UNVERIFIED.
Exact-scan latency does not depend on the data.

## 3. Exact search in libsql

Supported and executed on 0.9.30. The index must be queried explicitly with
`vector_top_k(idx_name, q_vector, k)`, so skipping it needs no planner trick. Partial indexes are
supported. No libsql-stated row-count threshold for using the index was found (UNVERIFIED).

## 4. Hybrid retrieval

- RRF (Cormack et al., SIGIR'09): score = sum of 1/(k + rank), k = 60, "consistently yields better
  results than any individual system".
- pgvector: use with full-text search for hybrid search, combined by RRF or a cross-encoder.
- Anthropic contextual retrieval: combining contextual embeddings and BM25 cut top-20 retrieval
  failures by 49%, 67% with reranking.
- pgvector on filtering: with approximate indexes "filtering is applied after the index is scanned";
  exact search works well when a filter keeps a small share of rows.
- Takeaway: exact scan over a filtered candidate set is standard; ANN mainly pays for unfiltered,
  very large sets.

## 5. Recommendation

- **Default = exact**, filtered by HEAD and scope: correct (fixes F-A), deterministic, no index
  storage, no index build time. 26-63 ms at 20k is interactive; 200k x 1536 at ~630 ms is borderline,
  and a graph/FTS or scope pre-filter shrinks the scanned set.
- **ANN = opt-in declaration** for large or unfiltered corpora, surfaced as APPROXIMATE with
  truncation reported, declared fields mapping 1:1 to libsql settings (`metric`, `max_neighbors`,
  `compress_neighbors`, `alpha`, `search_l`, `insert_l`). Recall on real embeddings must be measured
  before any setting ships as a default.
- Declaration shape: `vector_search: {mode: exact | ann, ann: {...}}` in settings.db, global and per
  artifact, shipped as an editable default definition (mode = exact); switching modes creates or drops
  the index; undeclared or invalid keys fail loud. Today the DDL at `vector.rs:77-78` always creates
  the index with compiled defaults, against HARDCODES-NOTHING.
- Hybrid: FTS5 BM25 + exact vector over scope + graph expansion, fused with RRF (k = 60 baseline),
  optional rerank. No ANN index needed at our scale.
