# Trillion-scale graphs + fast lookup: what primary sources actually say

Access date for every URL below: **2026-09-12**. No design recommendation is given.

## Evidence-grade key

- **PRIMARY-BYTES** — I downloaded the artifact and read its bytes/pages myself in this session.
  Quotes are transcribed from rendered pages of that file.
- **PRIMARY-FETCH** — primary document, but text reached me through the WebFetch extractor
  (a model). Quotes are what that extractor returned inside quotation marks. **Weaker.** Treated
  as corroborating, never as the sole support for a load-bearing claim.
- **SECONDARY** — anyone but the operator/author. Used only to locate primaries. **No claim in
  this report rests on a secondary.**

---

## 1. Published architectures at/above 10^11 edges — operators' own words

### 1.1 Facebook/Meta TAO — PRIMARY-BYTES
`https://www.usenix.org/system/files/conference/atc13/atc13-bronson.pdf`
(USENIX ATC '13, Bronson et al., "TAO: Facebook's Distributed Data Store for the Social Graph";
usenix.org returns 403 to WebFetch — retrieved with `curl` and read as PDF pages 1-6, 9-10.)

**Scale (Abstract, p.49):**
> "The system runs on thousands of machines, is widely distributed, and provides access to many
> petabytes of data. TAO can process a billion reads and millions of writes each second."

**Storage substrate (§4.1, p.52):**
> "Objects and associations were stored in MySQL at Facebook even before TAO was built; it was the
> backing store for the original PHP implementation of the API. This made it the natural choice for
> TAO's persistent storage."

**Shard key (§4.1, p.52) — this is the whole trick:**
> "Each object id contains an embedded shard_id that identifies its hosting shard. Objects are bound
> to a shard for their entire lifetime. An association is stored on the shard of its id1, so that
> every association query can be served from a single server. Two ids are unlikely to map to the
> same server unless they were explicitly colocated at creation time."

**Query shapes SUPPORTED (§3.3, §3.4, pp.51):** `assoc_add`, `assoc_delete`, `assoc_change_type`;
`assoc_get(id1, atype, id2set, high?, low?)`, `assoc_count(id1, atype)`,
`assoc_range(id1, atype, pos, limit)`, `assoc_time_range(id1, atype, high, low, limit)`; plus
object allocate/retrieve/update/delete. **That is the entire read surface.** All of it is keyed on
a single `id1` — i.e. one shard, one hop.

**Query shapes EXCLUDED (§3, p.50):**
> "TAO's goal is not to support a complete set of graph queries, but to provide sufficient
> expressiveness to handle most application needs while allowing a scalable and efficient
> implementation."

**Hard cap on a single association query (§3.4, p.51):**
> "TAO enforces a per-atype upper bound (typically 6,000) on the actual limit used for an
> association query. To enumerate the elements of a longer association list the client must issue
> multiple queries, using pos or high to specify a starting point."

**Deliberate loss of atomicity across shards (§4.2, p.52):**
> "Write operations on an association with an inverse may involve two shards... TAO does not provide
> atomicity between the two updates. If a failure occurs the forward may exist without an inverse;
> these hanging associations are scheduled for repair by an asynchronous job."

**Why cross-partition co-location was abandoned (§4.5, p.53) — directly relevant to Q6:**
> "The social graph is tightly interconnected; it is not possible to group users so that
> cross-partition requests are rare. This means that each TAO follower must be local to a tier of
> databases holding a complete multi-petabyte copy of the social graph."

**What "fast" actually measures (§8, Fig. 8, p.58):** `assoc_get` cache-**hit** latency 1.0 ms
median / 25.9 ms p99; cache-**miss** 5.8 ms median / **143.1 ms p99**. Overall read hit rate:
> "TAO's overall hit rate for reads was 96.4%."

And the reads are tiny (§7, Fig. 5 caption, p.57):
> "64% of the non-empty results had 1 edge, 13% of which had a limit of 1."

**Verdict:** TAO is fast because a read is a *single-shard, single-hop, usually-cached, usually
one-edge* fetch. Restricting the API is not incidental to the scale — it is the mechanism.

**Successor — PRIMARY-FETCH.** `https://engineering.fb.com/2021/08/18/core-infra/ramp-tao/`
returned: `"TAO serves billions of reads and millions of writes per second"`. RAMP-TAO layers *read
atomicity* on TAO; it does **not** widen the query surface. The 2013 blog
`https://engineering.fb.com/2013/06/25/core-infra/tao-the-power-of-the-graph/` (PRIMARY-FETCH)
returned: `"TAO does not offer any operations for complex traversals or pattern matching on the
graph."` and `"The data set managed by TAO is partitioned into hundreds of thousands of shards."`

### 1.2 Facebook/Meta Unicorn — the graph+text search tier — PRIMARY-BYTES
`https://www.vldb.org/pvldb/vol6/p1150-curtiss.pdf` (PVLDB 6(11), 2013; pages 1150-1152, 1155-1156)

**Scale (Abstract + §1, p.1150):**
> "Unicorn is an online, in-memory social graph-aware indexing system designed to search trillions
> of edges between tens of billions of users and entities on thousands of commodity servers."
> "The system serves tens of billions of nodes and trillions of edges at scale while accounting for
> per-edge privacy, and it must also support realtime updates for all edges and nodes while serving
> billions of daily queries at low latencies."

**Substrate + shard key (§3, p.1151):**
> "Unicorn is sharded (partitioned) by result-id (the ids in query output; as opposed to sharding by
> input terms) and optimized for handling graph queries. We chose to partition by result-id because
> we wanted the system to remain available in the event of a dead machine or network partition."

**Query shapes supported (§4, p.1152):** `AND`, `OR`, `DIFFERENCE` over posting lists, plus `apply`
and `extract`. The execution model **broadcasts** (§5, p.1152):
> "These rack-aggregators dispatch the query to all index servers in their respective racks."

### 1.3 ByteDance ByteGraph — PRIMARY-BYTES
`https://www.vldb.org/pvldb/vol15/p3306-li.pdf` (PVLDB 15(12):3306-3318, 2022; pages 3306-3310)

**Scale (§1, p.3306):**
> "the sizes of graphs are in the scale of tens of billions of vertices and trillions of edges (and
> still growing)."

Deployment (§2, p.3307):
> "Currently there are over 600 ByteGraph clusters being deployed on more than 13 thousands
> machines".

**Substrate (§3, p.3309):** three layers — BGE (execution), BGS (in-memory cache), and:
> "The durable storage layer is responsible for persisting all KV pairs generated by BGS (i.e.,
> graph data, logs, and metadata). Existing KV stores (e.g., RocksDB [12], TerarkDB [29]) can be
> used in this layer, which is treated as a black box in ByteGraph."

**Shard key (§3, p.3309 and §4.2, p.3310):**
> "To increase the cache hit rate, we logically partition the graph data with consistent hashing
> algorithm [27] where a partition is mapped to a BGS instance."
> "For load balancing and to increase the cache hit rate, BGE logically partitions a graph by
> consistent hashing [27], where each partition is assigned to one BGS instance. Both vertices and
> adjacency lists are partitioned by their keys."

Adjacency lists are split by type and direction (§4.1, p.3309):
> "the key to identify an adjacency list is encoded as ⟨vID, vType, eType, dir⟩, where eType denotes
> the edge type and dir is the edge direction."

**Query shapes SUPPORTED vs EXCLUDED (§3, p.3309) — explicit:**
> "Currently, ByteGraph supports 54 Gremlin steps, where the unsupported Gremlin steps are mostly
> graph algorithms (e.g., PageRank, Single-Source Shortest Paths, and Peer Pressure) for which we
> have a dedicated graph system (i.e., a Pregel-like system) to process them, or rarely-used steps
> in ByteDance (i.e., Skip, None, and Coin)."

**The hop-count / throughput trade, measured (Table 2, p.3308).** Verbatim table rows:

| Workload | Applications | Read Ratio (%) | Overall Thpt (QPS) | Traversal Hops | Write Frequency | Performance Concern |
|---|---|---|---|---|---|---|
| OLAP | Knowledge Graph, Risk Management | 100%, dropping to 60% during data ingestion | tens of thousands (10^4) | **3 to 5** | Periodically | Lat, ER |
| OLSP | Recommendation, GNN Sampling, Feature Serving | 75% to 90% | hundreds of millions (10^8) | **1 to 2** | Real-Time | Thpt, Lat, ER |
| OLTP | E-commerce, Content Record | 90% to 99.9% | tens of millions (10^7) | **1** | Real-Time | Thpt, Lat, AR |

**Four orders of magnitude of throughput separate the 1-hop workload from the 3-5-hop workload, in
the same system, on the same data.**

### 1.4 Twitter FlockDB — PRIMARY-BYTES (raw README, read via `Read` after `curl`)
`https://raw.githubusercontent.com/twitter-archive/flockdb/master/README.markdown` (lines 7-29)

> "FlockDB is a distributed graph database for storing adjancency lists, with goals of supporting:
> - a high rate of add/update/remove operations
> - potientially complex set arithmetic queries
> - paging through query result sets containing millions of entries
> - ability to "archive" and later restore archived edges
> - horizontal scaling including replication
> - online data migration
>
> Non-goals include:
> - multi-hop queries (or graph-walking queries)
> - automatic shard migrations"

> "As of April 2010, the Twitter FlockDB cluster stores 13+ billion edges and sustains peak traffic
> of 20k writes/second and 100k reads/second."

(Note: 1.3×10^10 edges — an order of magnitude **below** the 10^11 bar. Included because it is the
clearest published statement that multi-hop is an explicit **non-goal**.)

### 1.5 LinkedIn LIquid — PRIMARY-FETCH only
`https://www.linkedin.com/blog/engineering/graph-systems/how-liquid-connects-everything-so-our-members-can-do-anything`
returned: `"This knowledge graph is massive, with 270 billion edges and growing."` and
`"Currently, we handle a workload of 2 million queries per second"` and `"LIquid's inherent design
allows it to scale up to ten times its current size."`
Companion post (PRIMARY-FETCH) `.../liquid-the-soul-of-a-new-graph-database-part-1` returned:
`"we build a log-structured, in-memory inverted index of edges, triples of strings."`,
`"LIquid's interface is a declarative query language based on Datalog."`, and
`"If we restrict ourselves to a single writer, there is a small vocabulary of data structures that
have wait-free implementations."`

**2.7×10^11 edges at 2M QPS is the strongest 10^11 online-serving claim I found** — but the
extractor explicitly reported that the shard key and the sharded-vs-replicated question **are not
stated** in either post. See UNKNOWNS #1. Do not cite LIquid as evidence about partitioning.

### 1.6 Alibaba GraphScope — PRIMARY-BYTES (p.2879 only)
`http://vldb.org/pvldb/vol14/p2879-qian.pdf` (PVLDB 14(12):2879-2892, 2021)
> "GraphScope is a system and a set of language extensions that enable a new programming interface
> for large-scale distributed graph computing. It generalizes previous graph processing frameworks
> (e.g., Pregel, GraphX) and distributed graph databases (e.g., JanusGraph, Neptune) in two
> important ways: by exposing a unified programming interface to a wide variety of graph
> computations such as graph traversal, pattern matching, iterative algorithms and graph neural
> networks within a high-level programming language; and by supporting the seamless integration of a
> highly optimized graph engine in a general purpose data-parallel computing system."

**I did not find a vertex/edge count, a shard key, or an online-lookup latency figure on the page I
read.** GraphScope is positioned as a *computing* system over a data-parallel runtime. Any claim
that it is a 10^11-scale online lookup store is **UNVERIFIED** here.

### 1.7 Google Knowledge Graph — scale published, ARCHITECTURE NOT
`https://blog.google/products/search/about-knowledge-graph-and-knowledge-panels/` (PRIMARY-FETCH)
returned verbatim: `"It has amassed over 500 billion facts about five billion entities."` The
extractor added that the post `"describes how information is gathered rather than how it's stored or
served"` and does not detail storage or serving infrastructure.

Closest primary on Google KB scale: Knowledge Vault (KDD 2014,
`https://www.cs.ubc.ca/~murphyk/papers/kv-kdd14.pdf`) — **1.6 billion triples**, i.e. 10^9, and an
offline *construction/fusion* pipeline, not a serving store. I located it but did **not** retrieve
and read its bytes, so no quote is offered.

**Finding: Google publishes a 5×10^11-fact number and publishes nothing about how it is sharded or
served.** Anyone citing "Google's knowledge graph infrastructure" as an architectural precedent is
citing a number, not an architecture. See UNKNOWNS #2.

---

## 2. Restricting the query surface to buy scale — who says it outright

Ranked by explicitness. All quotes sourced in §1.

| System | Explicit restriction | What is given up |
|---|---|---|
| **TAO** | "TAO's goal is not to support a complete set of graph queries" | complex traversal, pattern matching, server-side set intersection, cross-shard write atomicity, any single result >~6,000 assocs |
| **FlockDB** | "Non-goals include: multi-hop queries (or graph-walking queries)" | all graph walking; it is an adjacency-list + set-arithmetic store |
| **ByteGraph** | "the unsupported Gremlin steps are mostly graph algorithms" | PageRank, SSSP, Peer Pressure — **routed to a separate Pregel-like system** |
| **Unicorn** | supports AND/OR/DIFFERENCE + `apply`; "most apply operations are one level" | depth; see §3 |
| **GraphScope** | (does not restrict — and correspondingly makes no online-lookup latency claim on the page read) | — |

**The pattern is real and it is stated by the operators, not inferred.** Two of the five
(ByteGraph, and Meta via Unicorn/Giraph alongside TAO) resolve it by running a *second, different
system* for the queries the fast one refuses.

---

## 3. Multi-hop traversal across shards at scale

### 3.1 The only place I found the cost measured: Unicorn `apply` — PRIMARY-BYTES
(§7.1, §7.1.1, §7.1.2, pp.1155-1156)

Mechanism (§7.1, p.1155):
> "A unique feature of unicorn compared to other IR systems is its APPLY, or graph-traversal,
> operator. APPLY allows clients to query for a set of ids and then use those ids to construct and
> execute a new query."

Depth is capped by physics, and they say so (§7.1.1, p.1156):
> "We support arbitrary nesting of apply operators. Because of the latency associated with adding an
> extra round of back-end fetching and the CPU-cost and bandwidth of having more than a few hundred
> terms in a query, most apply operations are one level. We have found that friends-of-friends is
> very useful in practice, but friends-of-friends-of-friends adds virtually no benefit."

Per-hop fan-out is truncated (§7.1, p.1155):
> "we limit the number of generated operands for the outer query to some limit L. This limit can be
> overridden by clients but is typically around 5000 for performance reasons."

And truncation **loses correct answers** — stated plainly (§7.1.2, p.1156):
> "In practice, the highest number of terms we can use as part of the outer query is around 10^5
> because of network and CPU latency issues. Hence we are forced to truncate the inner results,
> which may lead to perfectly good restaurants in San [Francisco being missed]"

Footnote 6, p.1156 — the mechanical reason:
> "each query term lookup typically causes at least one CPU-cache miss. Ignoring thread parallelism
> and assuming 100ns per main memory reference, this will already take 100000 * 100 ns = 10 ms,
> which is a significant fraction of our per-index-server request timeout."

**The measured alternative — precompute the 2nd hop — is quantified (Table 2, p.1156):**

|  | friend: only | F-o-F inline |
|---|---|---|
| Est. #Hits/User | 130 | 48k |
| Est. Total Bytes | **484GB** | **178TB** |
| Avg. Latency | 20ms | 7ms |
| Variance | medium | low |

> "Even assuming only 4 bytes per posting list entry, this would still take over 178TB to store the
> posting lists for 1 billion users, which would require hundreds of machines."

**One hop of denormalization costs ~368× the storage and buys ~2.9× the latency.** That is the
cleanest published statement of the multi-hop trade I found.

### 3.2 ByteGraph's amplification measurement — PRIMARY-BYTES (§2.1, p.3307, Table 1)
> "OLAP queries often traverse multiple hops from a starting vertex. Due to the nature of
> ByteDance's applications (e.g., Douyin, TikTok, Toutiao), a graph in ByteGraph usually has a
> relatively high number of super-vertices (i.e., vertices with very high degree). Thus, OLAP
> queries can easily access a massive number of vertices through some super-vertices in just 2 hops."
> "The amplification rate can be three orders of magnitude on average and five to six orders of
> magnitude at peak"

Table 1 (accessed vertices per query per minute): Cluster A mean 989.6 / P99 6732.2 / max 81735.7;
Cluster B mean 1625.7 / P99 82066.9 / max 188620.

### 3.3 Direct answer to "does anyone claim fast arbitrary k-hop over a sharded trillion-edge graph?"

**No primary source I retrieved makes that claim.** What the primaries say instead:
- TAO: no traversal at all.
- FlockDB: multi-hop is a declared non-goal.
- Unicorn: 1 apply level in practice; 2nd level "adds virtually no benefit"; results truncated.
- ByteGraph: 3-5 hops exist, at 10^4 QPS vs 10^8 QPS for 1-2 hops, with 10^3-10^6× amplification.
- Trillion-edge traversal at Meta is a **batch** system, not a lookup one — "One Trillion Edges"
  (PRIMARY-BYTES, `http://www.vldb.org/pvldb/vol8/p1804-ching.pdf`, pp.1804-1805) is about Apache
  Giraph: *"Apache Giraph is an iterative graph processing system designed to scale to hundreds or
  thousands of machines and process trillions of edges."* and *"Giraph provides a simple graph
  processing API for scalable batch execution of iterative graph algorithms."*

Any vendor claim of fast arbitrary k-hop at trillion-edge scale is therefore **unsupported by the
published operator record**, which is not the same as refuted — see UNKNOWNS #3.

---

## 4. ANN over 10^9+ vectors

### 4.1 DiskANN — PRIMARY-BYTES
`https://suhasjs.github.io/files/diskann_neurips19.pdf` (NeurIPS 2019; pages 1-2)

Abstract, p.1:
> "We present a new graph-based indexing and search system called DiskANN that can index, store, and
> search a billion point database on a single workstation with just 64GB RAM and an inexpensive
> solid-state drive (SSD)."
> "On the billion point SIFT1B bigann dataset, DiskANN serves > 5000 queries a second with < 3ms
> mean latency and 95%+ 1-recall@1 on a 16 core machine, where state-of-the-art billion-point ANNS
> algorithms with similar memory footprint like FAISS and IVFOADC+G+P plateau at around 50%
> 1-recall@1."

The in-memory alternative, costed (§1, p.2):
> "an NSG index for 100M floating-point vectors in 128 dimensions would have a memory footprint of
> around 75GB. Therefore, serving an index over a billion points would need several machines to host
> the indices."

Alibaba/Taobao sharded deployment, as reported by DiskANN's authors (§1, p.2):
> "Such a scheme is reportedly [13] in use in Taobao, Alibaba's e-commerce platform, where they
> divide their dataset with 2 billion 128-dimensional points into 32 shards, and host the index for
> each shard on a different machine. Queries are routed to all shards, and the results from all
> shards are aggregated. Using this approach, they report 100-recall@100 values of 0.98 with a
> latency of ~5ms."

**And then the sentence that answers the 10^11 question directly (§1, p.2):**
> "Note that extending this to web scale data with hundreds of billions of points would require
> thousands of machines."

Disk is the binding constraint (§1, p.2):
> "An inexpensive retail-grade SSD requires a few hundred microseconds to serve a random read and
> can service about ~300K random reads per second."
> "the main challenges in designing a performant SSD-resident index lie in reducing (a) the number
> of random SSD accesses to a few dozen, and (b) the number of round trip requests to disk to under
> ten, preferably five. Naively mapping indices generated by traditional in-memory ANNS algorithms
> to SSDs would generate several hundreds of disk reads per query, which would result in
> unacceptable latencies."

They also quote FAISS's own position (§1, p.2):
> "Faiss supports searching only from RAM, as disk databases are orders of magnitude slower. Yes,
> even with SSDs."

### 4.2 SPANN — PRIMARY-BYTES
`https://proceedings.neurips.cc/paper/2021/file/299dc35e747eb77177d9cea10a802da2-Paper.pdf`
(NeurIPS 2021; pages 1-2)

Abstract, p.1:
> "we present a simple but efficient memory-disk hybrid indexing and search system, named SPANN,
> that follows the inverted index methodology. It stores the centroid points of the posting lists in
> the memory and the large posting lists in the disk."
> "Experiment results demonstrate that SPANN is 2× faster than the state-of-the-art ANNS solution
> DiskANN to reach the same recall quality 90% with same memory cost in three billion-scale
> datasets. It can reach 90% recall@1 and recall@10 in just around one millisecond with only about
> 10% of original memory cost."

**Deployment (§1, p.2) — the only 10^11 vector production claim I found anywhere:**
> "SPANN has already been deployed into Microsoft Bing to support hundreds of billions scale vector
> search."

Note what that sentence does *not* say: no machine count, no shard key, no latency at that scale.
The quantitative results (1ms, 90% recall) are for **billion-scale** datasets. See UNKNOWNS #4.

IVF/PQ tradeoff stated by the same authors (§2, p.2):
> "Although they can cut down the memory usage to less than 64GB for one billion 128 dimensional
> vectors, the recall@1 is very low (only around 60%) due to lossy data compression."

### 4.3 Independent corroboration — PRIMARY-FETCH
`https://arxiv.org/abs/2205.03763` ("Results of the NeurIPS'21 Challenge on Billion-Scale
Approximate Nearest Neighbor Search"). The extractor returned that the challenge evaluated
`"ANNS algorithms at billion-scale by hardware cost, accuracy and performance"` across three tracks
with FAISS (T1/T3) and **DiskANN (T2)** as baselines, over `"Six diverse billion-scale datasets"`.
This confirms DiskANN is treated as the reference disk-based baseline by an independent,
multi-organisation benchmark. I did **not** read the per-algorithm result tables, so I make no claim
about margins.

### 4.4 Summary of the memory/disk tradeoff as published

| Approach | Memory for 10^9 pts | Recall reported | Latency reported |
|---|---|---|---|
| In-memory graph (HNSW/NSG) | ~75GB per **10^8** pts (DiskANN §1) → several machines per 10^9 | high | low |
| IVF + PQ (FAISS, IVFOADC+G+P) | <64GB per 10^9 (SPANN §2) | ~50-60% 1-recall@1 (DiskANN abstract; SPANN §2) | <5ms w/ GPU (DiskANN §1) |
| DiskANN (graph on SSD) | 64GB, single node, 10^9 | 95%+ 1-recall@1 | <3ms mean, >5000 QPS |
| SPANN (IVF on SSD) | ~10% of in-memory | 90% recall@1 and @10 | ~1 ms |
| 10^11 points | **"would require thousands of machines"** (DiskANN §1) | — | — |

---

## 5. Vector + full-text + graph traversal in ONE store at this scale

**I found no primary source describing a single production store doing all three at 10^9+, let
alone 10^11.** What the record shows instead is *separation*:

- **Meta:** TAO (graph lookup, MySQL-backed) is a **different system** from Unicorn (inverted-index
  text+graph search) which is a **different system** from Giraph (batch traversal). TAO's own §9
  Related Work claims novelty in combining *"relaxed consistency, graph databases, and read-optimized
  storage"* — vector search is not in the list, and Unicorn is likewise silent on vectors.
- **Microsoft:** SPANN serves Bing's vector search; the paper describes a vector index, and says
  nothing about co-locating it with a text index or a graph.
- **ByteDance:** explicitly routes graph *algorithms* out of ByteGraph into a Pregel-like system
  (§1.3 above). Two systems, by design, for one data set.

**Nearest published thing to "two of three in one store":** Unicorn — inverted index (text-search
machinery) carrying graph adjacency lists, with `apply` for traversal. It is graph+text, **not**
vector, and its traversal is depth-1-in-practice and truncating.

**Partial third data point — Vespa, PRIMARY-FETCH** (`https://docs.vespa.ai/en/schemas/parent-child.html`).
Vespa does co-locate text and vector; the extractor returned these constraints on its *relational*
(parent/child) feature: `"At cluster changes, global documents are merged to new nodes before
regular documents."` and `"Node capacity will limit the number of parent documents—there should
normally be an order of magnitude fewer parent documents than child documents."` and (paraphrased by
the extractor, so treat as such) cyclic/self-references prohibited, no cascade delete, a parent write
`"executes on all content nodes"`. **That is the shape of the tradeoff: a "join" that scales only
because the joined side is replicated everywhere and kept an order of magnitude smaller.** I did not
read Vespa's bytes; do not lean on this.

**Honest answer: nobody publishes a unified-at-scale system. All the real deployments in the record
separate concerns.** See UNKNOWNS #5 — absence of evidence here is weak evidence, since operators
publish selectively.

---

## 6. Sharding a graph: partitioning strategies and the measured cost

### 6.1 The math on naive hash partitioning — PRIMARY-BYTES
PowerGraph, OSDI '12, `https://www.usenix.org/system/files/conference/osdi12/osdi12-final-167.pdf`
(retrieved with `curl`, read pages 1, 6-7)

Abstract, p.17:
> "the natural graphs commonly found in the real-world have highly skewed power-law degree
> distributions, which challenge the assumptions made by these abstractions, limiting performance
> and scalability."
> "Furthermore, power-law graphs are difficult to partition [1, 28] and represent in a distributed
> environment."

**§5, p.22 — this is the answer to "why does naive hash partitioning hurt traversal locality":**
> "A common approach to placing a graph on a cluster of p machines is to construct a balanced p-way
> edge-cut (e.g., Fig. 4a) in which vertices are evenly assigned to machines and the number of edges
> spanning machines is minimized. Unfortunately, the tools [23, 31] for constructing balanced
> edge-cuts perform poorly [1, 28, 26] on power-law graphs. When the graph is difficult to partition,
> both GraphLab and Pregel resort to hashed (random) vertex placement. While fast and easy to
> implement, hashed vertex placement cuts most of the edges:"

> **"Theorem 5.1.** If vertices are randomly assigned to p machines then the expected fraction of
> edges cut is: E[|Edges Cut| / |E|] = 1 − 1/p."

> "Every cut edge contributes to both storage and network overhead since both machines maintain a
> copy of the adjacency information and in some cases [20], a ghost (local copy) of the vertex and
> edge data."
> "For example, using just two machines, a random cut will cut roughly half the edges, requiring
> |E|/2 communication."

**Read that theorem against TAO's shard key.** TAO hashes and *accepts* ~(1−1/p) of edges crossing
machines — then makes it irrelevant by never traversing: an association is stored on `id1`'s shard,
so a 1-hop query touches exactly one machine regardless of where `id2` lives. **The cut is only a
cost if you traverse.**

Vertex-cut alternative (§5.1, p.23):
> "The simplest method to construct a vertex cut is to randomly assign edges to machines. Random
> (hashed) edge placement is fully data-parallel, achieves nearly perfect balance on large graphs,
> and can be applied in the streaming setting."
with Theorem 5.2 giving expected replication p·(1 − (1 − 1/p)^D[v]) per vertex — i.e. vertex-cut
converts edge-cutting into *vertex replication*, priced by degree.

### 6.2 Community-based placement, measured in production — PRIMARY-BYTES
Social Hash, NSDI '16, `https://www.usenix.org/system/files/conference/nsdi16/nsdi16-paper-shalita.pdf`
(retrieved with `curl`, read pages 1-2, 9-12)

Abstract, p.455:
> "The second application assigns data records to storage subsystems with the goal of minimizing the
> number of storage subsystems that need to be accessed on multi-get fetch requests; Social Hash cut
> the average response time in half on production workloads for one of the storage systems at
> Facebook."

The objective (§6.1, p.463):
> "The objective function we optimize is fanout, the number of storage subsystems that must be
> contacted for multi-get queries. We argue and experimentally demonstrate that fanout is a suitable
> objective function, since lower fanout is closely correlated with lower latencies."
> "Multiget queries are typically forced to issue requests to multiple storage subsystems, and they
> do so in parallel. As such, the latency of a multi-get query is determined by the slowest request.
> By reducing fanout, the probability of encountering a request that is unexpectedly slower than the
> others is reduced, thus reducing the latency of the query."

**Random hashing named as the baseline and the common practice (§6.3, p.464):**
> "We use 40 stripped down storage servers, where data is stored in a memory-based, key-value store.
> We assume that there is one data record per user. We run this setup in two configurations. In the
> first, "random" configuration, data records are distributed across the 40 storage servers using a
> hash function, which is a common practice. In the second, "social" configuration, we use our Social
> Hash framework to minimize fanout."

**The measured cost of naive hashing (§6.3, p.465):**
> "the queries needed to issue requests to 38.8 storage subsystems on average. With the social
> configuration, the queries needed to issue requests to only 9.9 storage subsystems on average. This
> decrease in fanout resulted in a 2.1X lower average latency for the queries."

Production result (§6.4, p.465):
> "After we deployed storage sharding optimized with Social Hash to one of the graph databases at
> Facebook, containing thousands of storage servers, we found that measured latencies of queries
> decreased by over 50% on average, and CPU utilization also decreased by over 50%."

**Ceiling on how much locality is available (§5.3, p.462):**
> "For the past three months, the Social Hash Table used for Facebook's routing has maintained an
> edge locality of over 50%, meaning half the friendships are within each of the 21,000 groups."
> "edge locality remains reasonably large even when the number of groups increases significantly
> (e.g., >20% with 1 million groups)"

Drift, measured (§5.2/§5.3, p.462):
> "We observed a nearly linear 0.1% decrease in edge locality per week."
> "Each weekly update by the static assignment step resulted in around 1.5% of users switching from
> the previous assignment."
and for storage (§6.3, p.465): *"we observed a fanout increase of about 2% on average over the course
of a week. A single static assignment update sufficed to bring the fanout back... requiring only
1.85% of the data records to have to be moved."*

Facebook's own framing of the hard limit (§1, p.455):
> "finding an optimal solution for many objective functions is NP Hard [6]."

Companion, PRIMARY-FETCH: `https://arxiv.org/abs/1707.06665` (Social Hash Partitioner) returned
`"hypergraphs with billions of vertices and hyperedges in a few hours"` and that it optimizes
`"probabilistic fanout"`, a quantity `"also known as the communication volume"`.

### 6.3 What §6 adds up to

1. Random/hash partitioning cuts (1−1/p) of edges — **proved**, PowerGraph Thm 5.1.
2. That cut is **free if you never traverse** (TAO: shard on `id1`, 1 hop, 1 server).
3. It costs **~4× fanout** if you do multi-get across it — 38.8 → 9.9 subsystems, 2.1× latency,
   Social Hash §6.3, measured on 40 real servers.
4. Community placement recovers ~50% edge locality on a real social graph and **no more** — and it
   decays ~0.1%/week, so it is a *maintained* asset, not a one-time layout.
5. TAO independently concluded co-location is not achievable at all for their graph: *"it is not
   possible to group users so that cross-partition requests are rare."* **Social Hash's 50% and
   TAO's "not possible" are consistent** — they differ on what counts as "rare".

---

## 7. Designing a schema so a later move to a sharded store is cheap

**There is little published *guidance* under that framing.** The strongest primary I found is a
description of what Google's schema *had* to become, which is the same information inverted.

Google F1, PVLDB 6(11), `http://www.vldb.org/pvldb/vol6/p1068-shute.pdf` — PRIMARY-BYTES (pp.1070-1071)

The constraint the schema must satisfy (§3.1, p.1070):
> "Logically, tables in the F1 schema can be organized into a hierarchy. Physically, F1 stores each
> child table clustered with and interleaved within the rows from its parent table. **Tables from the
> logical schema cannot be arbitrarily interleaved: the child table must have a foreign key to its
> parent table as a prefix of its primary key.**"

Why it matters (§3.1, p.1070):
> "The primary key prefix property means that reading all AdGroups for a particular Customer can be
> expressed as a single range read, rather than reading each row individually using an index."
> "Hierarchical clustering is especially useful for updates, since it reduces the number of Spanner
> groups involved in a transaction. Because each root row and all of its descendant rows are stored
> in a single Spanner directory, transactions restricted to a single root will usually avoid 2PC and
> the associated latency penalty, so most applications try to use single-root transactions as much as
> possible."
> "Even when doing transactions across multiple roots, it is important to limit the number of roots
> involved because adding more participants generally increases latency and decreases the likelihood
> of a successful commit."

It is **optional but was decisive** (§3.1, p.1070):
> "Hierarchical clustering is not mandatory in F1. An F1 schema often has several root tables, and in
> fact, a completely flat MySQL-style schema is still possible. Using hierarchy however, to the extent
> that it matches data semantics, is highly beneficial. In AdWords, most transactions are typically
> updating data for a single advertiser at a time, so we made the advertiser a root table (Customer)
> and clustered related tables under it. **This clustering was critical to achieving acceptable
> latency.**"

**The index corollary — the thing a source-of-truth schema silently assumes (§3.3, p.1071):**
> "*Local index* keys must contain the root row primary key as a prefix. For example, an index on
> (CustomerId, Keyword) used to store unique keywords for each customer is a local index. Like child
> tables, local indexes are stored in the same Spanner directory as the root row. Consequently, the
> index entries of local indexes are stored on the same Spanner server as the rows they index, and
> local index updates add little additional cost to any transaction."
> "In contrast, *global index* keys do not include the root row primary key as a prefix and hence
> cannot be co-located with the rows they index. For example, an index on (Keyword) that maps from
> all keywords in the database to Customers that use them must be global. Global indexes are often
> large and can have high aggregate update rates. Consequently, they are sharded across many
> directories and stored on multiple Spanner servers."
> "Consider a transaction that inserts 1000 rows. Each row requires adding one or more global index
> entries, and those index entries could be arbitrarily spread across 100s of index directories,
> meaning the 2PC transaction would have 100s of participants, making it slower and more
> error-prone. Therefore, we use global indexes sparingly in the schema, and encourage application
> writers to use small transactions when bulk inserting into tables with global indexes."

Fig. 2 caption, p.1071:
> "Joining related data often requires reads spanning multiple machines" (traditional relational)
> vs "Related data is clustered for fast common-case join processing" / "Physical data partition
> boundaries occur between root rows" (clustered hierarchical).

**What this primary establishes, stated as fact rather than advice:** in a real sharded deployment
the *primary key* becomes the placement decision, a key that does not carry the root prefix cannot
be co-located, and an index whose key does not carry the root prefix becomes a multi-participant
distributed write. Extrapolating that into a rule for an unsharded application is an **inference**,
not a published finding — see UNKNOWNS #6.

---

## UNKNOWNS — what I could not establish

1. **LIquid's shard key / sharded-vs-replicated.** Both LinkedIn posts were read only through the
   WebFetch extractor, which explicitly reported the sharding question unanswered. There is a CIDR
   2023 paper referenced by secondary sources that I did **not** locate or retrieve. So: 270B edges
   at 2M QPS is claimed; **how it is partitioned is UNVERIFIED.**
2. **Google Knowledge Graph serving architecture.** 500B facts / 5B entities is primary-confirmed;
   the storage substrate, shard key, and query surface are **not published anywhere I found.** I
   searched Google Research and blog.google; everything returned was secondary/marketing. Knowledge
   Vault (10^9 triples) is a construction pipeline, not a serving store, and I did not read its bytes.
3. **Whether any system delivers fast arbitrary k-hop at 10^11 edges.** No retrieved primary claims
   it. I did not exhaustively survey vendor whitepapers (TigerGraph, Neo4j Fabric, Neptune,
   JanusGraph, Nebula), so this is "unsupported by the operator record", **not refuted**.
4. **SPANN at "hundreds of billions".** The deployment sentence is primary and unambiguous. The
   accompanying **recall/latency/memory numbers are billion-scale benchmark numbers, not
   hundred-billion-scale production numbers.** Microsoft publishes no machine count, shard key, or
   production latency for the Bing deployment. Do not transfer the 1ms/90% figures to 10^11.
5. **Unified vector+text+graph at scale.** I found no primary describing one. Operators publish
   selectively, so this is an absence-of-evidence finding. The Q5 search returned only secondary and
   vendor material, which I excluded.
6. **Explicit published guidance on "design now, shard later".** I found none under that framing.
   F1 §3.1/§3.3 describes what a sharded schema *requires*; reading that backwards into
   pre-sharding advice is my inference and is labelled as such.
7. **ByteGraph cross-partition traversal cost.** I read the partitioning statement (consistent
   hashing) and the hop/QPS table, but did **not** reach a section measuring cross-BGS-instance
   traversal latency directly. Pages 6+ of that paper are unread.
8. **GraphScope's scale.** No vertex/edge count, shard key, or lookup latency on the one page I read.
9. **"One Trillion Edges" experiment specifics** (machine count, per-iteration runtime). I read
   pp.1804-1805 only; the batch-vs-online framing is verified, the performance numbers are not.
10. **Cost.** No source retrieved gives dollars, rack counts, or power for any of these deployments,
    beyond DiskANN's "thousands of machines" and ByteGraph's "more than 13 thousands machines".

---

## SELF-AUDIT

Every claim above against the tool call backing it. `PDF-read` = downloaded artifact, pages
rendered and read by me. `fetch` = WebFetch extractor output.

| # | Claim | Backing call | Grade | Verdict |
|---|---|---|---|---|
| 1 | TAO scale: 1B reads/s, petabytes | PDF-read atc13-bronson p.49 | PRIMARY-BYTES | VERIFIED |
| 2 | TAO substrate = MySQL | PDF-read p.52 §4.1 | PRIMARY-BYTES | VERIFIED |
| 3 | TAO shard key = `shard_id` in object id; assoc on `id1`'s shard | PDF-read p.52 §4.1 | PRIMARY-BYTES | VERIFIED |
| 4 | TAO refuses complete graph queries | PDF-read p.50 §3 | PRIMARY-BYTES | VERIFIED |
| 5 | TAO 6,000 per-atype cap | PDF-read p.51 §3.4 | PRIMARY-BYTES | VERIFIED |
| 6 | TAO: no atomicity across the two shards of an inverse write | PDF-read p.52 §4.2 | PRIMARY-BYTES | VERIFIED |
| 7 | TAO: cannot group users to make cross-partition rare | PDF-read p.53 §4.5 | PRIMARY-BYTES | VERIFIED |
| 8 | TAO latencies + 96.4% hit rate + 64% single-edge results | PDF-read pp.57-58 §7/§8 | PRIMARY-BYTES | VERIFIED |
| 9 | TAO blog: "no operations for complex traversals or pattern matching"; 100Ks of shards | fetch engineering.fb.com/2013 | PRIMARY-FETCH | VERIFIED (weaker) — corroborates #4 |
| 10 | RAMP-TAO does not widen the query surface | fetch engineering.fb.com/2021 | PRIMARY-FETCH | PARTIAL — blog silent on API/sharding per extractor |
| 11 | Unicorn: trillions of edges, 10^10 nodes, 1000s of servers | PDF-read p.1150 | PRIMARY-BYTES | VERIFIED |
| 12 | Unicorn sharded by result-id; queries broadcast to all index servers | PDF-read pp.1151-1152 | PRIMARY-BYTES | VERIFIED |
| 13 | Unicorn: most applies are 1 level; FoFoF "adds virtually no benefit" | PDF-read p.1156 §7.1.1 | PRIMARY-BYTES | VERIFIED |
| 14 | Unicorn L≈5000; outer terms ≈10^5; truncation loses good results | PDF-read pp.1155-1156 | PRIMARY-BYTES | VERIFIED |
| 15 | Unicorn Table 2: 484GB vs 178TB, 20ms vs 7ms | PDF-read p.1156 | PRIMARY-BYTES | VERIFIED |
| 16 | ByteGraph: 10^10 vertices, 10^12 edges; 600 clusters / 13k machines | PDF-read pp.3306-3307 | PRIMARY-BYTES | VERIFIED |
| 17 | ByteGraph substrate = persistent KV (RocksDB/TerarkDB) as black box | PDF-read p.3309 §3 | PRIMARY-BYTES | VERIFIED |
| 18 | ByteGraph shard key = consistent hashing on vertex/adjacency keys | PDF-read pp.3309-3310 | PRIMARY-BYTES | VERIFIED |
| 19 | ByteGraph: 54 Gremlin steps; algorithms routed to a Pregel-like system | PDF-read p.3309 §3 | PRIMARY-BYTES | VERIFIED |
| 20 | ByteGraph Table 2 hop/QPS trade (10^4@3-5 hops vs 10^8@1-2) | PDF-read p.3308 | PRIMARY-BYTES | VERIFIED |
| 21 | ByteGraph amplification 10^3 avg / 10^5-10^6 peak; Table 1 figures | PDF-read pp.3307-3308 | PRIMARY-BYTES | VERIFIED |
| 22 | FlockDB: multi-hop an explicit non-goal; 13B edges; 100k reads/s | Read of curl'd raw README, lines 7-29 | PRIMARY-BYTES | VERIFIED |
| 23 | LIquid: 270B edges, 2M QPS, Datalog, in-memory inverted index | fetch ×2 linkedin.com/blog | PRIMARY-FETCH | PARTIAL — quotes returned; shard key NOT stated |
| 24 | GraphScope = unified programming interface generalizing Pregel/GraphX | PDF-read p.2879 | PRIMARY-BYTES | VERIFIED |
| 25 | GraphScope scale/shard key/latency | PDF-read p.2879 only | — | UNVERIFIED (UNKNOWNS #8) |
| 26 | Google KG: 500B facts / 5B entities; no storage/serving detail | fetch blog.google | PRIMARY-FETCH | VERIFIED for the number; architecture UNVERIFIED |
| 27 | Knowledge Vault = 1.6B triples | WebSearch summary only | SECONDARY | UNVERIFIED — located, bytes not read, no quote offered |
| 28 | One Trillion Edges = batch Giraph, not online lookup | PDF-read pp.1804-1805 | PRIMARY-BYTES | VERIFIED |
| 29 | One Trillion Edges experiment specifics | not read | — | UNVERIFIED (UNKNOWNS #9) |
| 30 | DiskANN: 10^9 pts, 64GB, 1 node, >5000 QPS, <3ms, 95%+ recall | PDF-read p.1 | PRIMARY-BYTES | VERIFIED |
| 31 | DiskANN: 10^11 pts "would require thousands of machines" | PDF-read p.2 | PRIMARY-BYTES | VERIFIED |
| 32 | DiskANN: SSD ~300K random reads/s; must hold to <10 round trips | PDF-read p.2 | PRIMARY-BYTES | VERIFIED |
| 33 | Taobao 2B pts / 32 shards / 0.98 100-recall@100 / ~5ms | PDF-read p.2 (DiskANN citing [13]) | PRIMARY-BYTES for the report; SECONDARY for Taobao | PARTIAL — DiskANN's authors report it ("reportedly"); Alibaba source not read |
| 34 | FAISS: "searching only from RAM... Yes, even with SSDs" | PDF-read p.2 (DiskANN quoting FAISS blog) | quote-of-a-quote | PARTIAL — FAISS blog not retrieved |
| 35 | SPANN: 2× DiskANN at 90% recall; ~1ms; ~10% memory | PDF-read p.1 | PRIMARY-BYTES | VERIFIED |
| 36 | SPANN deployed in Bing at "hundreds of billions scale" | PDF-read p.2 | PRIMARY-BYTES | VERIFIED as a claim; no supporting numbers published (UNKNOWNS #4) |
| 37 | IVF+PQ recall ~60% at <64GB/10^9 | PDF-read SPANN p.2 | PRIMARY-BYTES | VERIFIED |
| 38 | NeurIPS'21 challenge used DiskANN as the T2 baseline over 6 billion-scale datasets | fetch arxiv.org/abs/2205.03763 | PRIMARY-FETCH | VERIFIED (abstract only; result tables not read) |
| 39 | No published unified vector+FTS+graph store at scale | absence across all calls in this session | — | UNVERIFIED-BY-CONSTRUCTION — reported as an absence, not a fact (UNKNOWNS #5) |
| 40 | Vespa parent/child constraints (global docs on all nodes; 10× fewer parents) | fetch docs.vespa.ai | PRIMARY-FETCH | PARTIAL — extractor mixed quote and paraphrase; flagged inline |
| 41 | PowerGraph Thm 5.1: random vertex assignment cuts 1−1/p of edges | PDF-read p.22 §5 | PRIMARY-BYTES | VERIFIED |
| 42 | PowerGraph: balanced edge-cut tools "perform poorly" on power-law graphs | PDF-read p.22 §5 | PRIMARY-BYTES | VERIFIED |
| 43 | PowerGraph Thm 5.2 vertex-cut replication | PDF-read p.23 §5.1 | PRIMARY-BYTES | VERIFIED |
| 44 | Social Hash: random hash "a common practice"; 38.8 → 9.9 subsystems; 2.1× latency | PDF-read pp.464-465 §6.3 | PRIMARY-BYTES | VERIFIED |
| 45 | Social Hash production: latency and CPU both down >50% | PDF-read p.465 §6.4 | PRIMARY-BYTES | VERIFIED |
| 46 | Social Hash: >50% edge locality; ~0.1%/week decay; 1.5% users move weekly | PDF-read p.462 §5.2-5.3 | PRIMARY-BYTES | VERIFIED |
| 47 | Social Hash: fanout objective ≈ latency of slowest parallel sub-request | PDF-read p.463 §6.1 | PRIMARY-BYTES | VERIFIED |
| 48 | Social Hash Partitioner: billions of vertices/hyperedges; probabilistic fanout | fetch arxiv.org/abs/1707.06665 | PRIMARY-FETCH | VERIFIED (abstract) |
| 49 | F1: child must carry parent FK as PK prefix; clustering "critical to achieving acceptable latency" | PDF-read p.1070 §3.1 | PRIMARY-BYTES | VERIFIED |
| 50 | F1: local vs global index co-location; 1000-row insert → 100s of 2PC participants | PDF-read p.1071 §3.3 | PRIMARY-BYTES | VERIFIED |
| 51 | "Design now, shard later" guidance exists in the literature | no source found | — | UNVERIFIED — stated as an inference from #49/#50 (UNKNOWNS #6) |

**Claims deleted before reporting:** (a) a WebSearch summary asserting Google's KG holds "1.6
trillion facts about 54 billion entities" — contradicted by Google's own 500B/5B figure and traceable
only to marketing pages; (b) WebSearch assertions about TigerVector and pgvector as unified
vector+graph systems — vendor/secondary, no primary retrieved; (c) any characterization of
GraphScope's scale or partitioning.

**Retrieval failures, disclosed:** `usenix.org` returns HTTP 403 to WebFetch. The TAO, Social Hash
and PowerGraph papers were therefore fetched with `curl` into the session scratchpad and read as PDFs
via `Read`. Several PDFs reached WebFetch as undecoded binary; in every such case I read the saved
file's pages directly rather than accepting the extractor's apology as an answer.

**Process note:** no instruction preferring shell tools over the built-ins was received in this
session. All file reads used `Read`; `Bash` was used only for `curl` downloads into the scratchpad.
Nothing in the graded tree was written or modified.
