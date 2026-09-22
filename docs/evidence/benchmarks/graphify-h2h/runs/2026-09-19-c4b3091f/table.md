| arm | status | recall@1 | recall@5 | recall@10 | mrr@10 | ndcg@10 |
|---|---|---|---|---|---|---|
| graphify | scored | 0.5000 | 0.6000 | 0.7000 | 0.5421 | 0.5788 |
| hylla-keyword | BLOCKED | — | — | — | — | — |
| hylla-vector | BLOCKED | — | — | — | — | — |

First relevant file rank per query (— = not ranked within depth):

| qid | query | graphify | hylla-keyword | hylla-vector |
|---|---|---|---|---|
| L01 | BoundedEmbedder | 1 | blocked | blocked |
| S01 | embedder type that proves a timeout was set so an embedding call cannot hang | — | blocked | blocked |
| L02 | NodeIdBuilder segment build | 1 | blocked | blocked |
| S02 | build a hierarchical node id from the artifact and path segments joined by slashes | 3 | blocked | blocked |
| L03 | resolve_content_embedding_runtime | 1 | blocked | blocked |
| S03 | turn the config cascade into the runtime that embeds ingested content | 5 | blocked | blocked |
| L04 | VectorRefusal | 1 | blocked | blocked |
| S04 | why vector search refuses a kind or language filter | — | blocked | blocked |
| L05 | EnrichmentUnavailable | 1 | blocked | blocked |
| S05 | ingest refuses full mode because no summaries can be produced | — | blocked | blocked |
| L06 | fts5_phrase | 1 | blocked | blocked |
| S06 | quote a user query so the full text search engine cannot interpret its syntax | — | blocked | blocked |
| L07 | parse_semver | 1 | blocked | blocked |
| S07 | pack major minor patch into one integer release version | 7 | blocked | blocked |
| L08 | signal_group killpg process group | 6 | blocked | blocked |
| S08 | kill every descendant of a spawned agent process on timeout | 1 | blocked | blocked |
| S09 | trusted path matching normalizes unicode so an NFD path cannot escape a denied directory | 1 | blocked | blocked |
| S10 | nDCG recall and MRR scoring of a ranked list for the benchmark | 16 | blocked | blocked |
| S11 | deny reading environment variables outside the config crate | — | blocked | blocked |
| L09 | shortest_path_bounded | 1 | blocked | blocked |

NOTE graphify: L02: printed 9 distinct files under --budget 2000, short of depth 10

NOTE graphify: L05: printed 1 distinct files under --budget 2000, short of depth 10

NOTE graphify: L06: printed 4 distinct files under --budget 2000, short of depth 10

NOTE graphify: L09: printed 9 distinct files under --budget 2000, short of depth 10

BLOCKED hylla-keyword: hylla ingest exited exit status: 1; stderr: error: ingest /Volumes/HyllaBuild/hylla-fd-b2-data/2026-09-19-c4b3091f/tree: ingest refused: language server(s) not ready at /Volumes/HyllaBuild/hylla-fd-b2-data/2026-09-19-c4b3091f/tree: `javascript` server `typescript-language-server` did not complete `initialize` (declared initialize_timeout_ms = 30000): lsp: initialize: Request initialize failed with message: Could not find a valid TypeScript installation. Please ensure that the "typescript" dependency is installed in the workspace or that a valid `tsserver.path` is specified. Exiting.; `tsx` server `typescript-language-server` did not complete `initialize` (declared initialize_timeout_ms = 30000): lsp: initialize: Request initialize failed with message: Could not find a valid TypeScript installation. Please ensure that the "typescript" dependency is installed in the workspace or that a valid `tsserver.path` is specified. Exiting.; `typescript` server `typescript-language-server` did not complete `initialize` (declared initialize_timeout_ms = 30000): lsp: initialize: Request initialize failed with message: Could not find a valid TypeScript installation. Please ensure that the "typescript" dependency is installed in the workspace or that a valid `tsserver.path` is specified. Exiting.

BLOCKED hylla-vector: hylla ingest exited exit status: 1; stderr: error: ingest /Volumes/HyllaBuild/hylla-fd-b2-data/2026-09-19-c4b3091f/tree: ingest refused: language server(s) not ready at /Volumes/HyllaBuild/hylla-fd-b2-data/2026-09-19-c4b3091f/tree: `javascript` server `typescript-language-server` did not complete `initialize` (declared initialize_timeout_ms = 30000): lsp: initialize: Request initialize failed with message: Could not find a valid TypeScript installation. Please ensure that the "typescript" dependency is installed in the workspace or that a valid `tsserver.path` is specified. Exiting.; `tsx` server `typescript-language-server` did not complete `initialize` (declared initialize_timeout_ms = 30000): lsp: initialize: Request initialize failed with message: Could not find a valid TypeScript installation. Please ensure that the "typescript" dependency is installed in the workspace or that a valid `tsserver.path` is specified. Exiting.; `typescript` server `typescript-language-server` did not complete `initialize` (declared initialize_timeout_ms = 30000): lsp: initialize: Request initialize failed with message: Could not find a valid TypeScript installation. Please ensure that the "typescript" dependency is installed in the workspace or that a valid `tsserver.path` is specified. Exiting.
