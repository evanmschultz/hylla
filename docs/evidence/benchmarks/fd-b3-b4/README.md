# FD-B3 / FD-B4 — Hylla vector retrieval on CoIR CodeTransOcean-DL and BEIR SciFact

Measured 2026-09-19 on one machine. Two public sets, one embedding model, the product's
own ingest and vector search. Every number below comes from a file under `raw/`.

## Scope and limits, read first

- **One run per configuration and one machine** (Apple M2 Max, 12 logical cores, 64 GiB;
  `raw/*/b3-exact-file.manifest.json` `hardware`). No variance across machines or reruns.
- **Code under test is the uncommitted lane tree** on top of `03affbfd`
  (`manifest.json` `git.dirty = true`). Commit `03affbfd` alone does not reproduce it.
- **Vector search only.** The keyword path, the rerank blend and summaries are not measured.
  Ingest ran `--mode embeddings`.
- **Corpora were ingested as plain `.txt` files**, code included. The CoIR corpus is
  Python, but it went through Hylla's text route, not a Python language server. This
  measures content-embedding retrieval, not LSP-built code structure.
- **Search is called in-process**, not over MCP. `hylla-bench-search` resolves the corpus,
  width, embedding route and `search.vector` declaration from the same `hylla.toml` through
  the same `hylla-config` resolvers `hylla serve` uses, then calls
  `hylla_search::vector_search`, the function `hylla_search`'s vector mode calls
  (`crates/hylla-mcp/src/tools/search.rs`). The MCP JSON layer and the per-call query
  embedding are outside the timed region.

## Data

| set | source | revision / hash | licence | size used |
|---|---|---|---|---|
| BEIR SciFact, test | `https://public.ukp.informatik.tu-darmstadt.de/thakur/BEIR/datasets/scifact.zip` | zip sha256 `536e1444…0165`; `corpus.jsonl` `dec31c81…1ac6`; `queries.jsonl` `8ff84a7c…0313`; `qrels/test.tsv` `0864bb98…284c` | HF card `BeIR/scifact` @ `b3b53356` tags `cc-by-sa-4.0` | 5,183 docs, 300 queries, 339 judgments |
| CoIR `codetrans-dl`, test (MTEB `CodeTransOceanDL`) | HF dataset-viewer `/rows` API, `CoIR-Retrieval/codetrans-dl`, configs `corpus`, `queries`, `default`/`test` | repo `cc89b055`; parquet LFS oids identical to MTEB's evaluated revision `281562cb` (corpus `5ef93561…40e9`, test `6d87e3b3…068c`, queries `efee40c6…6330`); page sha256s below | HF card declares none; upstream `WeixiangYAN/CodeTransOcean` and `CoIR-team/coir` are `Apache-2.0` (GitHub license API `spdx_id`) | 816 docs, 180 queries, 180 judgments |

No dataset bytes are committed. Downloads and every derived file live under
`/private/tmp/hylla-fd-b3-data/`, apart from the SciFact zip, which is in the lane's ignored
`target/fd-b3/raw/`.

The CoIR `/rows` page sha256s: corpus offsets 0..800 `af0f2c43`, `609f7825`, `7bc10cf7`,
`e2f9922c`, `833388fb`, `d83300e2`, `f8470722`, `1da6760b`, `428ca077`; queries `d1b6ad4d`,
`f1601c60`, `2dfe4483`, `0f056daa`, `44548b6b`, `def69500`, `dbbdbd02`, `ba87b655`,
`198593e7`; test qrels `f618889b`, `c10f160d`, `cdb7d2b8` (empty page). `hylla-bench-prep`
refuses a page with a truncated cell, a gap in row indices, or a row count other than
`num_rows_total`.

**Document text** is `(title + " " + text).strip()`, the string MTEB 1.18.0's
`RetrievalEvaluator.py` (lines 42-51 at tag `1.18.0`) encodes. Queries are embedded verbatim.

## Published baselines, same model

`openai/text-embedding-3-small`, 1536 dims, from `embeddings-benchmark/results` @ `748827c3`:

- `results/openai__text-embedding-3-small/1/SciFact.json`: nDCG@10 `0.73368`. The file
  records no dataset revision or MTEB version (`raw/published/`).
- `results/openai__text-embedding-3-small/2/CodeTransOceanDL.json`: MTEB `1.18.0`, dataset
  revision `281562cb`: nDCG@10 `0.27388`, recall@10 `0.66667`, recall@100 `0.96667`,
  MRR@10 `0.156989`.

## Method

1. `hylla-bench-prep` (`crates/hylla-bench/src/prep.rs`) writes one `<id>.txt` per
   document, `queries.jsonl`, TREC qrels and a declaration template carrying every file's
   sha256.
2. `hylla ingest repo <corpus> --mode embeddings --artifact-id bench/<set> --branch main`
   with the `hylla.toml` in `raw/<set>/`. The embedding route is ours to declare (DL-161),
   and it is the dev route the decisions log names: OpenRouter-hosted
   `openai/text-embedding-3-small`, with the key read from `OPENROUTER_API_KEY`.
3. `hylla-bench-search` embeds each query once through the declared route and stores the
   vectors (`query_vectors.jsonl`, sha256 recorded in each `search.json`). Every later run
   reuses those vectors. It then runs one untimed pass, followed by `--repeats` timed passes
   of `vector_search` on a current-thread runtime. Node hits become document hits by
   pooling: `file` keeps only file nodes, `max` credits a file with its best-ranked node.
4. `hylla-bench` (the B1 harness, `trec-run` retriever) scores the run file, checking the
   run's hash and the hashes of every corpus file. Metrics follow trec_eval conventions
   (`crates/hylla-bench/src/metrics.rs`).
5. For B4, `raw/<set>/hylla.toml` (exact) and `hylla-ann-<N>.toml` differ only in
   `[search.vector]`. `run_b4.sh` records the sweep loop.

## B3 — retrieval quality, exact search (k = 5000 nodes, depth 100 documents)

| set | pool | nDCG@10 | recall@10 | recall@100 | MRR@10 | published nDCG@10 |
|---|---|---|---|---|---|---|
| SciFact | file | 0.730875 | 0.854222 | 0.973333 | 0.698771 | 0.73368 |
| SciFact | max | 0.730875 | 0.854222 | 0.973333 | 0.698771 | |
| CodeTransOcean-DL | file | 0.262628 | 0.655556 | 0.966667 | 0.149107 | 0.27388 (R@10 0.66667, R@100 0.96667, MRR@10 0.156989) |
| CodeTransOcean-DL | max | 0.262628 | 0.655556 | 0.955556 | 0.149107 | |

Hylla lands 0.0028 below the published SciFact score and 0.0113 below the published
CodeTransOcean-DL score. Recall@100 on CodeTransOcean-DL matches exactly. **The cause of
the gaps is not established.** Candidate causes, none measured: tie order (the CoIR hits
show byte-identical scores for distinct documents, e.g. `c667`/`c697` for query `637`, and
this harness breaks ties by rank order while pytrec_eval uses its own ordering); provider
drift between the published run and OpenRouter today; and the MRR definition, since
MTEB's `mrr_at_10` is not guaranteed identical to the one here.

## B4 — exact vs declared approximate (k = 100 nodes, depth 10, pool max, 5 timed repeats)

`overlap@100` is `|ANN top-100 ∩ exact top-100| / 100` over node ids, averaged over the
queries. This is libsql's own k-recall@k method (`libsql-sqlite3/benchmark/README.md`,
`anntest`). Latency is per `vector_search` call, in milliseconds, nearest-rank percentiles
over every timed call (`samples_us.json` holds each sample).

**SciFact**: 10,366 embedded nodes, 300 queries, 1,500 samples per row.

| mode | p50 | p95 | p99 | overlap@100 | nDCG@10 |
|---|---|---|---|---|---|
| exact | 68.25 | 70.77 | 72.76 | 1 | 0.730875 |
| approximate, candidates 100 | 20.09 | 21.79 | 22.34 | 0.9927 | 0.731021 |
| candidates 200 | 20.52 | 22.24 | 22.91 | 0.9928 | 0.731021 |
| candidates 400 | 20.53 | 22.27 | 22.83 | 0.9925 | 0.731021 |
| candidates 1600 | 20.53 | 22.18 | 22.72 | 0.9928 | 0.731021 |

**CodeTransOcean-DL**: 30,498 embedded nodes, 180 queries, 900 samples per row.

| mode | p50 | p95 | p99 | overlap@100 | nDCG@10 |
|---|---|---|---|---|---|
| exact | 200.34 | 205.84 | 207.81 | 1 | 0.262628 |
| approximate, candidates 100 | 15.08 | 16.51 | 16.95 | 0.9248 | 0.265256 |
| candidates 200 | 15.67 | 17.06 | 17.67 | 0.9141 | 0.261306 |
| candidates 400 | 15.78 | 17.17 | 18.14 | 0.9193 | 0.263363 |
| candidates 1600 | 15.76 | 17.28 | 18.29 | 0.9241 | 0.268583 |

**Matched recall was not reached.** Raising `candidates` from 100 to 1600 moved neither
overlap nor latency, on either set. Node-level overlap plateaus at about 0.99 on SciFact
and 0.92 on CodeTransOcean-DL. This fits the storage docstring: a DiskANN search visits at
most `search_l` candidates (`crates/hylla-storage-libsql/src/vector.rs`,
`approximate_top_k`). That fit is inference. The index's `search_l` setting was not read.
At the operating points measured, approximate search is 3.4× (SciFact) and 13.3×
(CodeTransOcean-DL) faster at p50. Document-level nDCG@10 moved by no more than +0.006
against exact.

### Index size

`dbstat`, bytes (`raw/<set>/dbstat.txt`):

| set | embedded nodes | `node_embeddings` (vectors) | `node_embeddings_vec_idx_shadow` (DiskANN) | ratio | corpus db file |
|---|---|---|---|---|---|
| SciFact | 10,366 | 85,016,576 | 3,326,005,248 | 39.1× | 3,467,350,016 |
| CodeTransOcean-DL | 30,498 | 250,138,624 | 9,785,487,360 | 39.1× | 10,133,598,208 |

That is about 320 KB of ANN index per 1536-dim vector, against 8.2 KB of stored vector.
Exact mode reads no index at all, yet the index is built and paid for on every corpus,
whichever mode is declared.

## Findings for the orchestrator (measured, not fixed here)

1. **Statement-level nodes are embedded on the text route.** CodeTransOcean-DL: 29,682
   `code.line` embeddings against 816 `code.File` embeddings (a join of `node_embeddings`
   and `nodes` by kind). HYLLA §1 item (5) makes statement-level nodes graph-only by
   declared rule. Here they are 97% of vectors, and therefore of the 9.8 GB index.
2. **The ANN index is always built and costs about 39× the vectors** (table above). This
   bears on U19/U19b: the approximate mode's storage cost is paid by exact-mode users too.
3. **The `candidates` declaration has no measurable effect between 100 and 1600.** The
   declared knob cannot buy recall past the index's own cap, so "matched recall" is
   unreachable by declaration today.
4. **Batch budget vs provider count.** With `max_batch_tokens` unset, the shipped 300,000
   default refused the SciFact ingest loudly and wrote zero rows. Hylla's cl100k count was
   299,830 for a request the provider counted at 351,516 tokens
   (`raw/beir-scifact/ingest-attempt1-refused.stderr`). Declaring
   `max_batch_tokens = 200000` passed. The fail-loud path worked. The undercount is the
   defect.
5. **Vector hits carry an empty `kind`**. The first pooling rule keyed on
   `kind == "code.File"` and pooled zero documents. The run was caught and discarded. The
   driver now keys on the node id and refuses any query whose hits pool to nothing.

## Reproduce

Binaries: `CARGO_TARGET_DIR=/private/tmp/hylla-gate-lane-fd-b3 cargo build --locked --release -p hylla-bench --bins`,
then `cargo build --locked -p hylla-cli --bin hylla`. Per set:

```
hylla-bench-prep --source beir --name beir-scifact-test --beir-dir <scifact> --split test --out <prep>
hylla-bench-prep --source hf-rows --name coir-codetrans-dl-test --corpus-pages <9 pages> --query-pages <9 pages> --qrels-pages <3 pages> --out <prep>
hylla --config <run>/hylla.toml ingest repo <prep>/corpus --mode embeddings --artifact-id bench/<set> --branch main --json
hylla-bench-search --config <run>/hylla.toml --artifact-id bench/<set> --branch main --queries <prep>/queries.jsonl --k 5000 --depth 100 --pool file --repeats 1 --template <prep>/bench.template.json --metrics ndcg@10 recall@10 recall@100 mrr@10 --out <run>/b3-exact-file
hylla-bench --declaration <run>/b3-exact-file/bench.json --run-dir <run>/b3-exact-file/scored --repo <lane>
run_b4.sh <run> bench/<set> <prep> <run>/b3-exact-file/query_vectors.jsonl
```

For CodeTransOcean-DL, the query vectors used throughout came from an earlier exact run
(`q-exact-file/`) whose run file was empty under the discarded pooling rule (finding 5).
Its vectors were still valid, and every CodeTransOcean-DL row above ranks those vectors.
