# Org-scale backing store — primary-source research

Access date for every URL below: **2026-09-12**. All quotes retrieved this session.
Method: GitHub REST `/repos/{r}/license` + `raw.githubusercontent.com` LICENSE bytes for licences;
vendor/project docs for features. PRIMARY = project's own repo/docs/LICENSE. SECONDARY = anything else.
Vendor blogs/feature pages are labelled **VENDOR MARKETING** where used.

Hard requirements (all five, one system, no duplicated storage): native vector ANN · native
full-text · native multi-hop traversal · horizontal sharding · genuinely open source.
Licence bar: Apache-2.0/BSD/MIT/MPL-2.0 OK. GPL-2.0/3.0/AGPL, SSPL, BSL, Elastic, "source available" = DISQUALIFYING.

---

## 0. Bottom line

**Exactly ONE candidate satisfies all five hard requirements plus the licence bar: Dgraph (Apache-2.0).**
A Postgres composite (AGE + pgvector + tsvector) satisfies four of five and fails SHARDING today, on
Apache AGE's own FAQ. Everything else fails on licence, on graph, on FTS, or on sharding.

---

## 1. Dgraph — **VERIFIED, the only full pass**

**1. Licence — VERIFIED (PRIMARY).** `GET https://api.github.com/repos/hypermodeinc/dgraph/license`
redirects to `dgraph-io/dgraph`; `LICENSE.txt`, 11358 bytes. Raw head
(`https://raw.githubusercontent.com/dgraph-io/dgraph/main/LICENSE.txt`):
> "                                 Apache License
>                            Version 2.0, January 2004"

Apache-2.0. No Common Clause in the file head. **Feature gating: UNVERIFIED** — I did not retrieve an
editions/feature-matrix page; the historically enterprise-gated items were ACL/encryption/binary
backups, not vector/FTS/sharding. Treat "is anything we need enterprise-gated" as an open check.

**2. Vector ANN — VERIFIED, native HNSW.** `https://docs.dgraph.io/dql/predicate-indexing/`:
> "`hnsw` (**Hierarchical Navigable Small World**) index supports the following parameters"
with `metric` (cosine, euclidean, dotproduct), `exponent`, `maxLevels`, `efConstruction`, `efSearch`.
Schema form (from docs.dgraph.io, via search result text): `description_vector: float32vector @index(hnsw(metric:"euclidean"))`; query function `similar_to`.

**3. Full-text — VERIFIED, native, no external cluster.** Same page:
> "`alloftext`, `anyoftext`" require the "fulltext" tokenizer and enable "Matching with language specific stemming and stopwords."
No Elasticsearch/Solr dependency appears in the index documentation.

**4. Multi-hop traversal — VERIFIED, native; language = DQL.** `https://docs.dgraph.io/dql/`:
> "Dgraph Query Language (DQL) is Dgraph's proprietary language to add, modify, delete and fetch data."
> it enables users to "traverse relationships, filter nodes, and retrieve complex graph structures."
(`recurse` / k-shortest-path specifics: **UNVERIFIED** — the syntax page 404'd at
`/dql/dql-syntax/` and `/dql/dql-get-started/` this session.)

**5. Sharding — VERIFIED, predicate/tablet sharding, and traversal DOES cross the network.**
`https://docs.dgraph.io/design-concepts/group-concept/`:
> "Each group is responsible for serving a particular set of tablets (relations)."
> "In a sharded Dgraph cluster, tablets are automatically assigned to each group, and dynamically relocated as sizes change to keep the groups balanced."
> "In a future version, if a tablet gets too big, it will be split among two groups, but currently data is balanced by moving each tablet to one group only."
`https://docs.dgraph.io/installation/dgraph-architecture/`:
> "Each predicate is assigned to an Alpha group. All Alpha nodes in a group serve the same predicates."
> "Remote predicates are fetched from other Alphas via distributed joins"
> "N-hop queries require only N network hops, regardless of data size."
> "Start with 3 Alphas (group 1), add 3 more Alphas → Zero creates group 2 and rebalances predicates"

**Read this honestly:** the shard key is the PREDICATE, not the node. A traversal is NOT shard-local;
it is a distributed join per hop, bounded at N network round trips for N hops. The load-balance unit
is a whole tablet — a single hot predicate cannot currently be split across groups (quoted above).

**6. Official scale figures — ABSENT.** I retrieved no vendor-published node/edge/latency numbers and
found **no Dgraph entry in any LDBC audited result** this session. `https://ldbcouncil.org/benchmarks/snb/`
states only:
> "Audits can only be commissioned by LDBC member companies by contracting any of the GDC-certified auditors"
The results table did not load (`/benchmarks/snb/results/` → 404). **UNVERIFIED / no audited numbers found.**

**7. Recency — VERIFIED.** GitHub releases API: `v25.4.1`, published `2026-08-24T19:28:23Z`.

---

## 2. Postgres composite: Apache AGE + pgvector + tsvector — **FAILS SHARDING**

**1. Licences — VERIFIED (PRIMARY).**
- Apache AGE `LICENSE` (`raw.githubusercontent.com/apache/age/master/LICENSE`, 12570 B) begins "Apache License / Version 2.0".
- pgvector `LICENSE`: > "Portions Copyright (c) 1996-2026, PostgreSQL Global Development Group … Permission to use, copy, modify, and distribute this software and its documentation for any purpose, without fee, and without a written agreement is hereby granted" — PostgreSQL Licence (permissive).
- PostgreSQL core: PostgreSQL Licence (not re-verified from file this session — **UNVERIFIED**, uncontroversial).
- **Citus (the usual sharding answer) is AGPL-3.0 — DISQUALIFYING.** `raw.githubusercontent.com/citusdata/citus/main/LICENSE`:
  > "GNU AFFERO GENERAL PUBLIC LICENSE / Version 3, 19 November 2007"

**2. Vector ANN — VERIFIED, but an EXTENSION, not the engine.** pgvector README:
> "open-source vector similarity search for Postgres" · HNSW "Creates a multilayer graph" · IVFFlat "Divides vectors into lists, and then searches a subset of those lists".

**3. Full-text — VERIFIED, native.** `https://www.postgresql.org/docs/current/textsearch-intro.html`:
> "A data type `tsvector` is provided for storing preprocessed documents, along with a type `tsquery` for representing processed queries … the most important of which is the match operator `@@` … Full text searches can be accelerated using indexes".

**4. Multi-hop — VERIFIED, openCypher via AGE.** `https://age.apache.org/age-manual/master/intro/overview.html`:
> "Apache AGE is a PostgreSQL extension that provides graph database functionality."
Language = openCypher alongside ANSI SQL.

**5. Sharding — REFUTED for AGE graphs (PRIMARY, the project's own FAQ).** `https://age.apache.org/faq/`:
> "Due to inherited tables not being supported by Citus, Apache AGE tables cannot be distributed with Citus yet. However, it may be supported in future."
Also from the same FAQ: > "Apache AGE is compatible with PostgreSQL versions up to 16." and
> "The capacity for both vertices and edges is 281474976710655."
So: single-node only for the graph layer, AND the only mainstream sharder is AGPL anyway.

**6. Scale figures — ABSENT** beyond the vertex/edge capacity constant quoted above (vendor/project-published, not audited).

**7. Recency — VERIFIED.** AGE latest release `PG18/v1.8.0-rc0`, `2026-07-09T00:21:23Z` (a release CANDIDATE).
pgvector newest tag `v0.8.6` (GitHub tags API; **date UNVERIFIED** — the releases page returned "There aren't any releases here").

---

## 3. Licence-disqualified

### ArangoDB — **BSL 1.1. REJECTED.**
`raw.githubusercontent.com/arangodb/arangodb/devel/LICENSE`:
> "Business Source License 1.1 … Licensor: ArangoDB, Inc. … Licensed Work: ArangoDB Self Managed (Release Date: March 2024) … Change Date: 4 year anniversary of the Release Date … Change License: Apache License, Version 2.0"
> "The Business Source License (this document, or the "License") is not an Open Source license."
Self-declared not open source. Newest tag `v3.12.11` (tags API; **date UNVERIFIED**, repo `pushed_at` `2026-09-11T23:17:15Z`). Vector-index docs 403'd/redirected to `docs.arango.ai` — features **UNVERIFIED**, moot.

### Memgraph — **BSL 1.1 + proprietary MEL. REJECTED.**
`raw.githubusercontent.com/memgraph/memgraph/master/LICENSE`:
> "Source code in this repository is variously licensed under the Business Source License 1.1 (BSL), the Memgraph Enterprise License (MEL)."
`licenses/BSL.txt`:
> "MEMGRAPH BUSINESS SOURCE LICENSE (BSL) 1.1, AS AMENDED BY THE ADDITIONAL USE GRANT ("LICENSE"), January 1, 2026 … LICENSED WORK: MEMGRAPH COMMUNITY EDITION (MCE) version 2.0 … provided always that you do not a) embed or otherwise distribute the Licensed Work to third parties"
Features (VENDOR MARKETING, `memgraph.com/vector-search` via search): native vector index
`CREATE VECTOR INDEX … {'dimension':384,'metric':'cos'}` + `CALL vector_search.search(...)`, Cypher traversal.
Technically attractive; licence is fatal regardless. Latest release `v3.13.0`, `2026-09-09T09:45:18Z`.

### FalkorDB — **SSPL v1. REJECTED.**
`raw.githubusercontent.com/FalkorDB/FalkorDB/main/LICENSE`:
> "Server Side Public License / VERSION 1, OCTOBER 16, 2018 / Copyright © 2018 MongoDB, Inc."
Features (PRIMARY, `docs.falkordb.com`): > "Full-text, vector, and range indexes" · "Combine full-text search, vector similarity, and range indexing in one engine" · "OpenCypher with proprietary extensions" · built "as a Redis module".
Sharding/clustering: **UNVERIFIED** (docs page did not address it). Latest release `v4.20.4`, `2026-08-20T19:55:55Z`.

### SurrealDB — **BSL 1.1. REJECTED.**
`raw.githubusercontent.com/surrealdb/surrealdb/main/LICENSE`:
> "Business Source License 1.1 … Licensor: SurrealDB Ltd. … Licensed Work: SurrealDB 3.0 … Additional Use Grant: You may make use of the Licensed Work, provided that you may not use the Licensed Work as a Database Service. … Change Date: 2030-01-01 / Change License: Apache License, Version 2.0"
Features not evaluated — licence is dispositive. Latest release `v3.2.4`, `2026-08-17T13:28:19Z`.

### Neo4j — **GPL-3.0 community; the needed features are Enterprise. REJECTED twice over.**
`raw.githubusercontent.com/neo4j/neo4j/2026.07/LICENSE.txt`:
> "GNU GENERAL PUBLIC LICENSE / Version 3, 29 June 2007"
`https://neo4j.com/docs/operations-manual/current/introduction/` (PRIMARY vendor docs) — Community is
> "Open source under GPLv3"
with **no clustering**, single-instance only; Enterprise (commercial) holds "Autonomous clustering",
"Composite databases", "Sharded property databases" ("New in 2025.12"), and Infinigraph offers
> "unlimited horizontal scaling with automatic sharding"
under a separate subscription. Latest repo `releases/latest` is stale (`3.2.0-alpha08`, 2017) — version
line is `2026.07` per the default branch; **exact release date UNVERIFIED**.

### TigerGraph — **proprietary. REJECTED.**
`tigergraph/ecosys` LICENSE is Apache-2.0 (11353 B) but **that repo is the ecosystem tooling, not the DB**.
The engine ships under a Software Subscription Agreement (`https://www.tigergraph.com/license-agreement/`).
Docs site 301'd/404'd for me this session, so licence terms and the Community Edition limits are
**SECONDARY-sourced only (search summary) and therefore UNVERIFIED here** — reported as: proprietary,
Community Edition capped (~300 GB, single server, no distributed graphs), benchmark publication
prohibited. Do not quote those numbers without fetching the agreement.

---

## 4. Fails on GRAPH (no native multi-hop traversal)

### Vespa — Apache-2.0, superb on vector + FTS + sharding, **no graph traversal language. REJECTED.**
Licence: `LICENSE` 11354 B, Apache-2.0 head (PRIMARY). ANN (PRIMARY,
`docs.vespa.ai/en/querying/approximate-nn-hnsw.html`): > "a modified version of the Hierarchical
Navigable Small World (HNSW) graph algorithm"; > "In Vespa, there is one graph per tensor field per content node."
Relationships (PRIMARY, `docs.vespa.ai/en/parent-child.html`): > "Using a _reference_, attribute fields
can be imported from parent types into the child's schema and used for matching, ranking, grouping and sorting."
> "Important: Cyclic or self references are not allowed."
And the killer for sharded graph work (PRIMARY, `reference/services-content.html`): global documents are
> "Set to _true_ to distribute all documents of this type to all nodes in the content cluster it is defined."
i.e. joins work only because the parent side is **fully replicated to every node**. That is a
denormalised star join, not multi-hop traversal over a sharded graph. Latest release `v8.751.13`,
`2026-09-07T02:23:38Z`.

### OpenSearch — Apache-2.0, **no native multi-hop traversal. REJECTED.**
Licence: `LICENSE.txt` 11357 B, Apache-2.0 (PRIMARY). Vector: **PARTIAL** — every direct fetch of
`.../knn-methods-engines/` returned a redirect stub this session; the engine list (faiss default,
lucene; nmslib deprecated 2.16 / removed 3.0) is **SECONDARY (search summary) — UNVERIFIED.**
FTS is native (Lucene) — not separately quoted this session, **UNVERIFIED**.
Graph traversal: no graph query language retrieved; **absence is UNVERIFIED-by-probe** but nothing in
the docs index named a traversal surface. Latest release `3.8.0`, `2026-08-05T17:20:33Z`.

### Weaviate — **dual-licensed BSD-3 + proprietary "Weaviate License"; also no multi-hop. REJECTED.**
`raw.githubusercontent.com/weaviate/weaviate/main/LICENSE` (PRIMARY):
> "Source code in this repository is variously licensed under the BSD-3-Clause License, or the Weaviate License."
> "Within the "wl" directory and all its sub-directories, source code in a given file is licensed under the Weaviate license"
> "Weaviate-licensed features are toggled using an environment variable. Setting WEAVIATE_LICENSE to true, on, enabled or 1 … enables the Weaviate-licensed functionality"
So part of the tree is source-available, not OSS — **which features live in `wl/` is UNVERIFIED**; flag it.
Relationships (PRIMARY, `docs.weaviate.io/weaviate/concepts/data`): > "Cross-references in Weaviate are like
links that help you retrieve related information." > "Cross-reference relationships are directional."
No traversal language; no multi-hop statement found. Sharding exists — > "Sharding divides data across
nodes, it is useful when your dataset is too large for just a single node" (`deploy/configuration/horizontal-scaling`)
— but the **shard key was not stated on the pages I retrieved (UNVERIFIED)**; the multi-tenancy docs say
> "Weaviate partitions the cluster into shards. Each shard holds data for a single tenant."
Latest release `v1.39.4`, `2026-09-11T17:51:37Z` (**inside the 72h freshness window as of today**).

### Milvus — Apache-2.0, **no graph. REJECTED.**
Licence: `LICENSE` 11357 B Apache-2.0 (PRIMARY). `https://milvus.io/docs/overview.md` (PRIMARY):
> "Milvus is a high-performance, highly scalable vector database"; indexes "HNSW, IVF, FLAT (brute-force),
SCANN, and DiskANN"; > "natively supports full text search with BM25 as well as learned sparse embedding
such as SPLADE and BGE-M3". Graph: > the documentation "does not mention graph traversal or relationship support".
Sharding: **UNVERIFIED** (`replica.md` gave only "The number of shard replicas in a replica group is
determined by the number of shards in a specified collection"). Latest `v3.0.1`, `2026-09-09T07:32:57Z`.

### Qdrant — Apache-2.0, **no graph. REJECTED.**
Licence: `LICENSE` 11351 B Apache-2.0 (PRIMARY). `qdrant.tech/documentation/concepts/indexing/` (PRIMARY):
> "Qdrant currently only uses HNSW as a dense vector index." > "Qdrant supports full-text search for string
payload. Full-text index allows you to filter points by the presence of a word or a phrase in the payload field."
Note the FTS is a **filter index, not a ranked retrieval engine**. The only "traversal" in the docs is HNSW
graph walking, not data-model traversal. Latest `v1.19.1`, `2026-09-04T07:59:14Z`.

---

## 5. Fails on FULL-TEXT (external cluster required)

### JanusGraph — Apache-2.0, **FTS needs an external index backend. REJECTED.**
`LICENSE.txt` (PRIMARY): > "The code of JanusGraph is under the APACHE-2.0 license." (docs partly CC-BY-4.0.)
`docs.janusgraph.org/schema/index-management/index-performance/` (PRIMARY):
> "Composite indexes do not require configuration of an external indexing backend"
> "Unlike composite indexes, mixed indexes require the configuration of an indexing backend"
> "mixed indexes require the configuration of an indexing backend and use that indexing backend to execute lookup operations"
Full-text lives only in mixed indexes ⇒ Elasticsearch/Solr/Lucene cluster ⇒ **duplicated storage across
systems, which the brief forbids.** Vector: > "The provided documentation contains no mention of vector
search capabilities in JanusGraph." (absence on ONE page — **UNVERIFIED as a global absence**).
Graph: Gremlin/TinkerPop, native multi-hop. Sharding: inherited from the storage backend
(Cassandra/HBase/ScyllaDB) — **not verified this session**. Latest release `v1.1.0`, **2024-11-09** — nearly two years old.

### NebulaGraph — Apache-2.0 repo, but **FTS needs Elasticsearch and the v5 features are ENTERPRISE. REJECTED.**
`LICENSE` 11357 B Apache-2.0; README (PRIMARY): > "**NebulaGraph** is under [Apache 2.0] license".
FTS (PRIMARY, `docs.nebula-graph.io/master/…/deploy-es/`):
> "Nebula Graph full-text indexes are powered by Elasticsearch."
> full-text indexes "can be created only for variable STRING and FIXED_STRING properties when the listener cluster and the Elasticsearch cluster are deployed."
Vector + native full-text DO exist — **but in NebulaGraph ENTERPRISE v5.1 / v5.2 only** (VENDOR MARKETING,
`nebula-graph.io/posts/nebulagraph-enterprise-v5-1-embeds-vector-search…` and the v5.2 post, via search;
**I did not fetch these pages directly — SECONDARY, UNVERIFIED**). The open-source repo's newest release is
**`v3.8.0`, 2024-05-17** — over two years stale. Open-source Nebula fails FTS and vector; Enterprise fails the licence bar.

---

## 6. Fails on SHARDING / project status

### KuzuDB — **MIT, but the repository is ARCHIVED and it is embedded. REJECTED.**
`LICENSE` (PRIMARY): > "MIT License / Copyright (c) 2022-2025 Kùzu Inc."
`https://github.com/kuzudb/kuzu` (PRIMARY): description > "Embedded property graph database built for speed.
Vector search and full-text search built in. Implements Cypher." — and the repo banner states it
**"was archived on October 10, 2025, and is now read-only."**
Latest release `v0.11.3`, `2025-10-10T14:32:42Z`. Embedded ⇒ **no horizontal sharding by construction**;
archived ⇒ no maintenance. Technically it was the closest feature match to the requirement list; it is dead.

### TypeDB — **MPL-2.0 (licence PASSES), but no vector search and no sharding. REJECTED.**
`LICENSE` (PRIMARY): > "Mozilla Public License Version 2.0".
Vector (PRIMARY but VENDOR FEATURE PAGE, `typedb.com/features`): the two vector entries —
> "Store embedding vectors as attribute values, directly alongside the data they describe, and retrieve them in your queries."
> "Index stored vectors for fast approximate nearest-neighbor search, and find the records most similar to a given embedding using TypeQL queries."
— are listed as **in development / not currently available**. Full-text search is not mentioned at all.
Scaling (PRIMARY, `typedb.com/docs/core-concepts/typedb/horizontal-scaling/`):
> "TypeDB's strategy for horizontal scaling is based on data replication using the Raft consensus algorithm."
> "Clustering is available via TypeDB Cloud and TypeDB Enterprise. TypeDB CE only support single-node deployments."
Replication ≠ sharding; CE is single-node. Query language TypeQL, native multi-hop. Latest `3.13.0`, `2026-09-08T12:44:13Z`.

---

## 7. Ranked shortlist (satisfies ALL five + licence)

1. **Dgraph 25.4.1 — Apache-2.0.** The only candidate that passes every hard requirement from its own
   primary docs. Caveats to carry forward, not hidden: predicate-level shard key (hot-predicate skew is
   not splittable today, per its own docs); each hop is a distributed join across the network; **no
   audited or vendor scale numbers retrieved**; enterprise feature-gating not yet verified; single-vendor
   project that changed stewardship (dgraph-io ↔ hypermodeinc redirect observed in the API).
2. *(no second)* — nothing else clears the bar. The nearest miss is the **Postgres composite
   (AGE + pgvector + tsvector)**, 4/5, failing sharding on AGE's own FAQ, with the usual sharder (Citus) AGPL.

### Rejection ledger — one failed requirement each
| Candidate | Failed on |
|---|---|
| ArangoDB | LICENCE (BSL 1.1, self-declared "not an Open Source license") |
| Memgraph | LICENCE (BSL 1.1 + proprietary MEL) |
| FalkorDB | LICENCE (SSPL v1) |
| SurrealDB | LICENCE (BSL 1.1, change date 2030-01-01) |
| Neo4j | LICENCE (GPL-3.0 community) **and** SHARDING (Enterprise/Infinigraph only) |
| TigerGraph | LICENCE (proprietary subscription agreement) |
| Vespa | GRAPH (no multi-hop traversal; joins require fully-replicated "global" parents) |
| OpenSearch | GRAPH (no native traversal surface found) |
| Weaviate | GRAPH (cross-references only, no traversal language) + partial source-available `wl/` tree |
| Milvus | GRAPH (vector DB; docs describe no traversal) |
| Qdrant | GRAPH (HNSW only; FTS is a payload filter, not retrieval) |
| JanusGraph | FULL-TEXT (mixed index requires external ES/Solr backend) + no vector + release stale since 2024-11-09 |
| NebulaGraph | FULL-TEXT (OSS requires external Elasticsearch); vector/native-FTS are Enterprise-only; OSS release stale since 2024-05-17 |
| KuzuDB | SHARDING (embedded) + project ARCHIVED 2025-10-10 |
| TypeDB | VECTOR (not available) + SHARDING (Raft replication; CE single-node) |
| Apache AGE / Postgres combo | SHARDING (AGE tables cannot be distributed with Citus; Citus is AGPL anyway) |

---

## 8. SELF-AUDIT — claim vs backing tool call

| # | Claim | Backing call | Verdict |
|---|---|---|---|
| 1 | ArangoDB = BSL 1.1, "not an Open Source license" | curl raw LICENSE (devel) | VERIFIED |
| 2 | Dgraph = Apache-2.0 | GitHub license API + curl raw LICENSE.txt head | VERIFIED |
| 3 | JanusGraph = Apache-2.0 code, CC-BY-4.0 docs | curl raw LICENSE.txt | VERIFIED |
| 4 | Memgraph = BSL 1.1 + MEL | curl raw LICENSE + licenses/BSL.txt | VERIFIED |
| 5 | FalkorDB = SSPL v1 | curl raw LICENSE | VERIFIED |
| 6 | Kuzu = MIT | curl raw LICENSE | VERIFIED |
| 7 | Kuzu archived 2025-10-10 | WebFetch github.com/kuzudb/kuzu | VERIFIED |
| 8 | SurrealDB = BSL 1.1, change 2030-01-01 | curl raw LICENSE | VERIFIED |
| 9 | TypeDB = MPL-2.0 | curl raw LICENSE | VERIFIED |
| 10 | AGE / Vespa / OpenSearch / Milvus / Qdrant / Nebula / tigergraph-ecosys = Apache-2.0 | GitHub license API (size+name) + curl heads for AGE/Vespa/Nebula | VERIFIED (Milvus, Qdrant, OpenSearch, ecosys by API metadata + byte size only — head not separately printed) |
| 11 | Neo4j = GPL-3.0 | curl raw LICENSE.txt (branch 2026.07) | VERIFIED |
| 12 | Neo4j sharding/clustering = Enterprise only | WebFetch neo4j.com ops-manual introduction | VERIFIED |
| 13 | Citus = AGPL-3.0 | WebFetch raw citus LICENSE | VERIFIED |
| 14 | Weaviate dual BSD-3 + Weaviate License, env-toggled | curl raw LICENSE | VERIFIED |
| 15 | Dgraph HNSW vector index + fulltext tokenizer | WebFetch docs.dgraph.io/dql/predicate-indexing/ | VERIFIED |
| 16 | Dgraph predicate sharding, distributed joins, N hops = N network hops | WebFetch docs.dgraph.io group-concept + installation/dgraph-architecture | VERIFIED |
| 17 | Nebula FTS requires Elasticsearch | WebFetch docs.nebula-graph.io deploy-es | VERIFIED |
| 18 | Nebula v5.x vector/native-FTS are Enterprise | WebSearch summaries of nebula-graph.io posts | UNVERIFIED (SECONDARY, vendor marketing, pages not fetched) |
| 19 | JanusGraph mixed index needs external backend | WebFetch docs.janusgraph.org index-performance | VERIFIED |
| 20 | Vespa HNSW native per content node | WebFetch docs.vespa.ai approximate-nn-hnsw | VERIFIED |
| 21 | Vespa joins require global (fully replicated) parents | WebFetch docs.vespa.ai parent-child + reference/services-content | VERIFIED |
| 22 | TypeDB vector features not yet available | WebFetch typedb.com/features (vendor page) | PARTIAL — vendor page, "in development" reading is the fetcher's characterization |
| 23 | TypeDB scales by Raft replication; CE single-node | WebFetch typedb.com/docs/core-concepts/typedb/horizontal-scaling/ | VERIFIED |
| 24 | Milvus: BM25 FTS native, no graph | WebFetch milvus.io/docs/overview.md | VERIFIED (graph = absence on one page) |
| 25 | Milvus sharding model | WebFetch milvus.io/docs/replica.md | UNVERIFIED |
| 26 | Qdrant HNSW-only + full-text payload filter | WebFetch qdrant.tech concepts/indexing | VERIFIED |
| 27 | OpenSearch engine list (faiss default, nmslib removed 3.0) | WebSearch summary; 4 direct fetches returned redirect stubs | UNVERIFIED |
| 28 | Postgres tsvector/tsquery native FTS | WebFetch postgresql.org textsearch-intro | VERIFIED |
| 29 | pgvector HNSW + IVFFlat | WebFetch raw pgvector README | VERIFIED |
| 30 | AGE cannot be distributed with Citus | WebFetch age.apache.org/faq/ | VERIFIED |
| 31 | Release tags + dates (dgraph, janusgraph, memgraph, falkordb, kuzu, surreal, typedb, age, vespa, opensearch, weaviate, milvus, qdrant, nebula) | GitHub releases/latest API, one call per repo | VERIFIED |
| 32 | ArangoDB v3.12.11 / pgvector v0.8.6 dates | GitHub tags API only; releases pages empty | PARTIAL — tag names verified, DATES UNVERIFIED |
| 33 | TigerGraph proprietary + CE limits | WebSearch only; docs.tigergraph.com 301→404 | UNVERIFIED (SECONDARY) |
| 34 | No LDBC audited result for any shortlisted system | WebFetch ldbcouncil.org/benchmarks/snb/ (results page 404) | UNVERIFIED — results table not retrieved; treat all scale figures as ABSENT |
| 35 | Dgraph enterprise feature gating | no call | UNVERIFIED — open check |

**Gaps I am not papering over:** OpenSearch vector engine list, Milvus sharding, TigerGraph licence
text, Nebula Enterprise v5 claims, the LDBC audited-results table, Weaviate's shard key and the
contents of its `wl/` tree, Dgraph's enterprise gating and its `recurse`/shortest-path syntax, and the
ArangoDB/pgvector release dates. Each is listed above as UNVERIFIED with what I tried.

**Instruction-integrity note:** I received no mid-session instruction preferring shell tools over the
built-ins. All file reads/writes in this session used Write/Read; `curl` was used only to RUN network
probes, and one `sed`/`python3 -c`-free shell pipeline was refused by the permission gate (reported, not routed around).
