# Benchmark research — how to compare Hylla against known-good systems (2026-09-17)

Research subagent report, landed from its hand-back. 45 claims, each backed by a tool call. Quotes
passed through a summarizer model (except the RRF paper, read as the PDF) — re-read the primary page
before publishing any quote. Accessed 2026-09-17.

## 1. Code retrieval and repo-context benchmarks

- **CoIR** (https://arxiv.org/abs/2407.02883; repo https://github.com/CoIR-team/coir, Apache-2.0):
  "ten meticulously curated code datasets, spanning eight distinctive retrieval tasks"; pip
  installable; MTEB/BEIR schema; datasets include codesearchnet, cosqa, stackoverflow-qa, apps,
  synthetic-text2sql. Custom-model interface: `encode_queries()` / `encode_corpus()`. Scoring a
  non-embedder (BM25, graph walk) means writing BEIR-format runs (inference).
- **CodeSearchNet** (https://arxiv.org/abs/1909.09436; repo MIT, archived 2023): 99 queries, ~4k
  expert annotations, ~6M functions in six languages, nDCG. Use the copy inside CoIR.
- **RepoEval** (https://arxiv.org/abs/2303.12570): line, API and function-body completion; a
  generation benchmark, retrieval only indirect. Licence/size UNVERIFIED.
- **CrossCodeEval** (https://arxiv.org/abs/2310.11248; Apache-2.0): Python, Java, TypeScript, C#;
  shipped data is pre-processed per retriever, raw data by email only — partial for local use.
- **SWE-bench** (https://arxiv.org/abs/2310.06770; MIT): 2,294 problems across 12 Python repos;
  Verified = 500; Lite = 300 test + 23 dev; harness needs ~120 GB, 16 GB RAM, 8 cores; ships BM25
  retrieval sets.
- **Loc-Bench / LocAgent** (https://arxiv.org/html/2503.09089v2): 560 localization instances; Acc@k
  at file/module/function level. SWE-bench-Lite file Acc@5: BM25 38.69%, E5-base-v2 49.64%,
  CodeRankEmbed 52.55%, SWE-Agent (Claude-3.5) 77.37%, LocAgent 77.74%.
- **RepoBench** (https://arxiv.org/abs/2306.03091; CC-BY-4.0): retrieval, completion, pipeline;
  Python and Java.
- **Long Code Arena** (https://arxiv.org/abs/2406.11612): includes bug localization (HF
  JetBrains-Research/lca-bug-localization, Apache-2.0).
- **CodeRAG-Bench** (https://arxiv.org/abs/2406.14497): "current retrievers still struggle to fetch
  useful contexts especially with limited lexical overlap".

## 2. Document retrieval benchmarks

- **BEIR** (https://arxiv.org/abs/2104.08663; Apache-2.0): 18 datasets; "BM25 is a robust baseline";
  small corpora SciFact 5K, NFCorpus 3.6K, ArguAna 8.67K, SCIDOCS 25K, FiQA 57K; metrics nDCG@k,
  MAP@k, Recall@k, Precision@k, MRR.
- **MTEB** (https://arxiv.org/abs/2210.07316; Apache-2.0): 58 datasets, 112 languages.
- **LongEmbed** (https://arxiv.org/abs/2404.12096): long-document retrieval, nDCG@1/@10, in MTEB.

## 3. Baselines a credible comparison needs

- BM25 via Pyserini (https://arxiv.org/abs/2102.10073), reproducing its published BEIR numbers first as
  a positive control (flat nDCG@10: NFCorpus 0.322, FiQA 0.236, ArguAna 0.397).
- Tantivy BM25 (Rust, MIT) as an in-process peer.
- FAISS IndexFlatIP: "Exact Search for Inner Product", 4·d bytes per vector — the exact dense ceiling.
- pgvector (exact by default; HNSW/IVFFlat "trade some recall for speed") or Qdrant as a vector DB.
- Hybrid BM25+dense with Reciprocal Rank Fusion, k = 60 (Cormack et al., SIGIR'09).
- ranx (MIT) for metrics tested against TREC Eval, fusion, and significance tests.
- Agentic grep (what coding agents do by default), aider repo-map (graph-ranked file map), SCIP
  (navigation correctness only), graphify (no embeddings; its own LOCOMO claim is secondary).

## 4. Performance benchmarks

- ann-benchmarks (single CPU, Docker per algorithm; unmaintained, points to VIBE).
- VIBE (https://arxiv.org/abs/2505.17810): 22 index implementations.
- VectorDBBench (MIT): QPS, latency, recall, index build time, load duration.
- Qdrant: "Two results must be compared only when you have similar precision" — compare latency only
  at matched recall.

## 5. Agent-level evaluation precedent

- SWE-bench: Claude 2 resolved 1.96% with BM25 retrieval vs 4.8% with oracle files; BM25 ~44% recall,
  about half the time retrieving none of the right files.
- LocAgent: downstream Pass@10 +12%. Agentless (https://arxiv.org/abs/2407.01489): 32.00% on
  SWE-bench Lite at ~$0.70 per fix, a cheap localization baseline.

## 6. Recommended first suite (one laptop) — RECOMMENDATION, not a sourced standard

- Code: CoIR subset (CodeSearchNet, CosQA, stackoverflow-qa), nDCG@10 and Recall@100; plus Loc-Bench
  or SWE-bench Lite localization, Acc@5/@10, retrieval only (no Docker). The 120 GB harness only for
  a later with/without-Hylla agent run.
- Documents: BEIR SciFact, NFCorpus, SCIDOCS, FiQA; LongEmbed for long documents.
- Baselines: Pyserini BM25 (positive control), Tantivy, FAISS flat with the same embedding model,
  pgvector or Qdrant, BM25+dense RRF k=60, rg-based grep, aider repo-map, and each Hylla mode alone
  and fused.
- Measures: nDCG@10, Recall@{10,100}, MRR@10 via ranx with paired randomization tests; p50/p95/p99
  latency over warm repeated queries at matched recall; index build time split into embedding and
  indexing; bytes per item on disk with vectors counted separately.
- Reproducibility: corpus SHA-256 per file, versioned qrels, raw TREC-format run files published,
  embedding model/provider ids and dimension, hardware, OS and commit SHA recorded.

## Open question raised

Whether embedding-API latency and cost count inside Hylla's index time; counting it makes Hylla
incomparable to local-embedder baselines unless both use the same provider.

UNVERIFIED items: RepoEval licence/size, RepoBench-R metric, LCA metric, BEIR per-dataset licences,
LongEmbed licence, MLDR, Pyserini SciFact/SCIDOCS numbers, Tantivy version, pgvector
date/licence/advisories, VectorDBBench percentile, any normative reproducibility standard, whether
Claude Code uses an index.
