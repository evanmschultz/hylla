# NebulaGraph — primary-source research

Access date for every claim below: **2026-09-12**.

**Version scope.** Every doc URL below is the `master` branch of the official manual
(`docs.nebula-graph.io/master/`, source repo `vesoft-inc/nebula-docs`, dir `docs-2.0-en`). The
manual's own landing page states: *"This manual is revised on 2025-8-4, with GitHub commit
e09b867979."* (PRIMARY, `https://docs.nebula-graph.io/master/search/search_index.json`, first `docs`
entry). Latest OSS release per the GitHub Releases API (PRIMARY,
`https://api.github.com/repos/vesoft-inc/nebula/releases/latest`): `"tag_name": "v3.8.0"`,
`"published_at": "2024-05-17T10:33:59Z"`. Tag listing (`/tags?per_page=15`) shows nothing above
`v3.8.0`. **No OSS release newer than v3.8.0 (2024-05-17) exists as of the access date** — the open
source line has been static for ~2.3 years. Nothing below is claimed about any enterprise-only
build; see UNKNOWNS.

---

## 1. Data model — what an edge IS

**VERDICT: VERIFIED.**

PRIMARY — *Data model*, NebulaGraph Database Manual (master),
`https://docs.nebula-graph.io/master/1.introduction/2.data-model/`, accessed 2026-09-12.
Verbatim (extracted from the rendered HTML `<p>`/`<li>` nodes):

> "NebulaGraph data model uses six data structures to store data. They are graph spaces, vertices,
> edges, tags, edge types and properties."

> "NebulaGraph stores data in directed property graphs. A directed property graph has a set of
> vertices connected by directed edges. Both vertices and edges can have properties."

> "NebulaGraph supports only directed edges."

> "There can be multiple edges between two vertices."

> "An edge is identified uniquely with `<a source vertex, an edge type, a rank value, and a
> destination vertex>`. Edges have no EID."

> "An edge must have one and only one edge type."

> "The rank value is an immutable user-assigned 64-bit signed integer. It identifies the edges with
> the same edge type between two vertices. Edges are sorted by their rank values. The edge with the
> greatest rank value is listed first. The default rank value is zero."

> "Tags and Edge types are similar to \"vertex tables\" and \"edge tables\" in the relational
> databases."

> "NebulaGraph master allows dangling edges. Therefore, when adding or deleting, you need to ensure
> the corresponding source vertex and destination vertex of an edge exist."

**Rank — answers, both parts.** Purpose: it is the *only* discriminator that makes the 4-tuple
unique, and the docs explicitly offer it as a user-chosen weight/time slot. Storage doc (see §7)
verbatim: `"Rank"` = *"Eight bytes, used to indicate multiple edges in one edge type. Users can set
the field based on needs and store weight, such as transaction time and transaction number."* So
**yes**: multiple edges of the same type between the same pair are supported, distinguished by rank.

**Is the edge TYPE closed schema / DDL-declared? VERIFIED — YES, DDL, and strongly typed.**
PRIMARY — *CREATE EDGE*, raw markdown
`https://raw.githubusercontent.com/vesoft-inc/nebula-docs/master/docs-2.0-en/3.ngql-guide/11.edge-type-statements/1.create-edge.md`
(rendered at `https://docs.nebula-graph.io/master/3.ngql-guide/11.edge-type-statements/1.create-edge/`),
accessed 2026-09-12:

> "`CREATE EDGE` creates an edge type with the given name in a graph space."

> "* In openCypher, relationship types are created together with vertices in `CREATE` statements.
> * In nGQL, edge types are created separately using `CREATE EDGE` statements. Edge types in nGQL
>   are more like tables in MySQL."

> "`<edge_type_name>`|1. The edge type name must be **unique** in a graph space.<br/> 2. Once the
> edge type name is set, it can not be altered."

Syntax (verbatim):

```ngql
CREATE EDGE [IF NOT EXISTS] <edge_type_name>
    (
      <prop_name> <data_type> [NULL | NOT NULL] [DEFAULT <default_value>] [COMMENT '<comment>']
      [{, <prop_name> <data_type> [NULL | NOT NULL] [DEFAULT <default_value>] [COMMENT '<comment>']} ...] 
    )
    [TTL_DURATION = <ttl_duration>]
    [TTL_COL = <prop_name>]
    [COMMENT = '<comment>'];
```

And from the storage architecture doc: **"NebulaGraph uses strong-typed Schema."**

**Consequence for the caller's edge model (stated as fact, not design advice):** an OPEN string
relation verb has no schema-level home. Each distinct verb would either become its own declared edge
TYPE via DDL (closed set, requiring a `CREATE EDGE` per verb and a 20-second propagation wait — §2),
or be carried as a *property value* on one generic edge type, in which case `OVER <edge_type_list>`
cannot select on it and selection falls to `WHERE` filtering after traversal (see the GO note in §3,
verbatim: *"The GO statement is executed by traversing all the vertices and then filtering according
to the filter condition."*).

---

## 2. Edge properties, arbitrary types, and online vs disruptive schema change

**VERDICT: PARTIAL — properties yes, but from a FIXED type list; schema change is online-but-async,
with a hard blocker on indexed properties and severe alteration restrictions.**

Properties are typed from NebulaGraph's own data-type list, not arbitrary user types. PRIMARY —
CREATE EDGE (URL above), verbatim: *"`<data_type>`|Shows the data type of each property. For a full
description of the property data types, see [Data types] and [Boolean]."* There is no user-defined
composite type in that grammar. An edge type with **zero** properties is legal: *"# The following
example creates an edge type with no properties. nebula> CREATE EDGE IF NOT EXISTS
no_property();"*.

PRIMARY — *ALTER EDGE*, raw markdown
`https://raw.githubusercontent.com/vesoft-inc/nebula-docs/master/docs-2.0-en/3.ngql-guide/11.edge-type-statements/3.alter-edge.md`,
accessed 2026-09-12:

> "`ALTER EDGE` alters the structure of an edge type with the given name in a graph space. You can
> add or drop properties, and change the data type of an existing property."

> "Before you alter properties for an edge type, make sure that the properties are not indexed. If
> the properties contain any indexes, the conflict error `[ERROR (-1005)]: Conflict!` will occur
> when you `ALTER EDGE`."

> "The property name must be unique in an edge type. If you add a property with the same name as an
> existing property or a dropped property, the operation fails."

> "Only the length of a `FIXED_STRING` or an `INT` can be increased."

> "Only the data type conversions from FIXED_STRING to STRING and from FLOAT to DOUBLE are allowed."

**Online?** PRIMARY — rendered ALTER EDGE page,
`https://docs.nebula-graph.io/master/3.ngql-guide/11.edge-type-statements/3.alter-edge/`, accessed
2026-09-12, verbatim:

> "Trying to use a newly altered edge type may fail because the alteration of the edge type is
> implemented asynchronously. To make sure the follow-up operations work as expected, Wait for two
> heartbeat cycles, i.e., 20 seconds."

The same "two heartbeat cycles, i.e., 20 seconds" note recurs across tag/edge/index DDL pages in the
search index. Heartbeat is configurable: *"The default heartbeat interval is 10 seconds. To change
the heartbeat interval, modify the `heartbeat_interval_secs` parameter in the configuration files
for all services."*

The mechanism that makes it non-disruptive is documented in the storage doc (§7), verbatim:
*"in addition, when encoding properties, NebulaGraph will add the corresponding schema version to
support online schema change."*

Reading: DDL is **online** (versioned property encoding, no stop-the-world rewrite) but **not
immediately visible** (~20 s), and **blocked outright** if the property carries an index — the index
must be dropped first.

---

## 3. Traversal primitives and documented limits

**VERDICT: VERIFIED for the primitives and the FIND PATH default; PARTIAL on "limits" — see below.**

### GO
PRIMARY —
`https://raw.githubusercontent.com/vesoft-inc/nebula-docs/master/docs-2.0-en/3.ngql-guide/7.general-query-statements/3.go.md`
(rendered `https://docs.nebula-graph.io/master/3.ngql-guide/7.general-query-statements/3.go/`),
accessed 2026-09-12:

> "The `GO` statement is used in the NebulaGraph database to traverse the graph starting from a
> given starting vertex with specified filters and return results."

```ngql
GO [[<M> TO] <N> {STEP|STEPS}] FROM <vertex_list>
OVER <edge_type_list> [{REVERSELY | BIDIRECT}]
[ WHERE <conditions> ]
YIELD [DISTINCT] <return_list>
[{SAMPLE <sample_list> | <limit_by_list_clause>}]
```

> "`<N> {STEP|STEPS}`: specifies the hop number. If not specified, the default value for `N` is
> `one`. When `N` is `zero`, NebulaGraph does not traverse any edges and returns nothing."

> "The path type of the `GO` statement is `walk`, which means both vertices and edges can be
> repeatedly visited in graph traversal."

> "The GO statement is executed by traversing all the vertices and then filtering according to the
> filter condition."

> "There are some restrictions for the `WHERE` clause when you traverse along with multiple edge
> types. For example, `WHERE edge1.prop1 > edge2.prop2` is not supported."

**No documented maximum for `N` in GO.** (Absence, not refutation — see UNKNOWNS.)

### FIND PATH
PRIMARY —
`https://raw.githubusercontent.com/vesoft-inc/nebula-docs/master/docs-2.0-en/3.ngql-guide/7.general-query-statements/6.find-path.md`,
accessed 2026-09-12:

> "The `FIND PATH` statement finds the paths between the selected source vertices and destination
> vertices."

```ngql
FIND { SHORTEST | SINGLE SHORTEST | ALL | NOLOOP } PATH [WITH PROP] FROM <vertex_id_list> TO <vertex_id_list>
OVER <edge_type_list> [REVERSELY | BIDIRECT] 
[<WHERE clause>] [UPTO <N> {STEP|STEPS}] 
YIELD path as <alias>
[| ORDER BY $-.path] [| LIMIT <M>];
```

> "`SHORTEST` finds all shortest paths and returns all of them."
> "`SINGLE SHORTEST` finds all shortest paths and returns only one of them randomly."
> "`ALL` finds all the paths."
> "`NOLOOP` finds the paths without circles."
> "`UPTO <N> {STEP|STEPS}` is the maximum hop number of the path. **The default value is `5`.**"

Documented tuning knob, verbatim:

> "To improve the query performance with the `FIND PATH` statement, you can add the
> `num_operator_threads` parameter in the `nebula-graphd.conf` configuration file. The value range
> of the `num_operator_threads` parameter is [2, 10] and make sure that the value is not greater
> than the number of CPU cores of the machine where the `graphd` service is deployed."

### GET SUBGRAPH
PRIMARY —
`https://raw.githubusercontent.com/vesoft-inc/nebula-docs/master/docs-2.0-en/3.ngql-guide/7.general-query-statements/7.get-subgraph.md`,
accessed 2026-09-12:

> "The `GET SUBGRAPH` statement returns a subgraph that is generated by traversing a graph starting
> from a specified vertex."

> "`step_count` specifies the number of hops from the source vertices and returns the subgraph from
> 0 to `step_count` hops. It must be a non-negative integer. Its default value is 1."

> "The path type of `GET SUBGRAPH` is `trail`. Only vertices can be repeatedly visited in graph
> traversal."

### MATCH variable-length
PRIMARY — search index entry for
`https://docs.nebula-graph.io/master/3.ngql-guide/7.general-query-statements/2.match/`, accessed
2026-09-12, verbatim fragment:

> "`minHop` and `maxHop` are optional and the default value is 1 and infinity respectively."

### Documented resource limits
PRIMARY — graph service configuration, retrieved from the master search index
(`https://docs.nebula-graph.io/master/search/search_index.json`), accessed 2026-09-12:

> "`max_allowed_query_size` `4194304` Specifies the maximum length of queries. Unit: bytes. The
> default value is `4194304`, namely 4MB."

> "`session_idle_timeout_secs` `28800` Specifies the time to expire an idle session. The value
> ranges from 1 to 604800. The default is 8 hours."

> "`system_memory_high_watermark_ratio`, which defaults to `0.8`. When the threshold is exceeded, an
> alarm is triggered and NebulaGraph stops processing queries."
> — and, in the same corpus: "However, the `system_memory_high_watermark_ratio` parameter is
> deprecated. It is recommend[ed] …" (the sentence is truncated in the index; the replacement named
> elsewhere is the Memory Tracker: "`memory_tracker_limit_ratio` (memory limit ratio), and
> `memory_purge_enabled` (whether memory purge is enabled)").

### "Index-free adjacency"?
**VERDICT: REFUTED as a documented phrase.** The string `index-free` occurs **0 times** in the entire
master manual search index (1,913,448 bytes). Positive control on the same corpus in the same
command: `Elasticsearch` = 55 hits, `rank` = 214, `edge` = 2183. So the zero is a real zero, not a
broken query. NebulaGraph *does* call itself "a native graph database" and says *"NebulaGraph, as a
typical native graph database, allows you to store the rich relationships as edges with edge types
and properties directly attached to them"*
(`https://docs.nebula-graph.io/master/1.introduction/1.what-is-nebula-graph/`, accessed 2026-09-12),
but the *mechanism* is documented as a KV prefix scan over co-located keys (§7), not with the phrase
"index-free adjacency". **The repo doc must not attribute that phrase to NebulaGraph's
documentation.** What can be said with citation: edges are stored as RocksDB keys prefixed by
`Type|PartID|VertexID|EdgeType|Rank|VertexID`, so out-edges of a vertex are a contiguous prefix range
in the same partition — no secondary index is consulted to expand a vertex.

---

## 4. Native temporal validity on an edge

**VERDICT: REFUTED — no native valid-from/valid-to. It must be modelled as properties and filtered.**

Evidence, in order of strength:

1. **Corpus absence with positive control.** `temporal` occurs exactly **1** time in the master
   manual search index (1,913,448 bytes), and that single hit is a footnote URL in a modeling-tools
   page — verbatim:
   *"`https://blog.twitter.com/engineering/en_us/topics/insights/2021/temporal-graph-networks`"*
   under `8.service-tuning/2.graph-modeling/#free_graph_data_modeling_tools`. `valid_from` = 0 hits.
   Same command's positive controls: `Elasticsearch` = 55, `edge` = 2183.
2. **The edge key has no time component.** The storage-layer edge key fields are exactly
   `Type`, `PartID`, `VertexID`, `Edge Type`, `Rank`, `VertexID`, `PlaceHolder`, `SerializedValue`
   (§7, verbatim table). There is no validity interval.
3. **The only native time facility is TTL, which DELETES rather than closes a window.** PRIMARY —
   CREATE EDGE (URL in §1), verbatim: *"`TTL_DURATION`|Specifies the life cycle for the property.
   The property that exceeds the specified TTL expires. The expiration threshold is the `TTL_COL`
   value plus the `TTL_DURATION`. The default value of `TTL_DURATION` is `0`. It means the data
   never expires."* and *"`TTL_COL`|Specifies the property to set a timeout on. The data type of the
   property must be `int` or `timestamp`. An edge type can only specify one field as `TTL_COL`."*
   TTL is an expiry mechanism, not a bitemporal window; it cannot express `snapshot_end = NULL`
   meaning "open at HEAD" while retaining closed rows.
4. **Rank is offered as a time carrier but is not interpreted.** Storage doc, verbatim: *"Users can
   set the field based on needs and store weight, such as transaction time and transaction number."*
   It participates in edge IDENTITY and in sort order only; there is no documented temporal
   predicate over it.

**Consequence for the caller's model (fact, not recommendation):** half-open
`snapshot_start`/`snapshot_end` windows would be ordinary `int` properties, and every temporal query
becomes a `WHERE` filter — which, per the GO doc's own note, runs *after* traversal
(*"The GO statement is executed by traversing all the vertices and then filtering according to the
filter condition."*). A closed window therefore costs expansion work before it is discarded.

---

## 5. Vector / embedding support

**VERDICT: REFUTED for the open-source `master` manual — no native vector index, no ANN, documented
nowhere in the manual.**

Method (corpus-wide, with positive control, single command, accessed 2026-09-12 against
`https://docs.nebula-graph.io/master/search/search_index.json`, HTTP 200, 1,913,448 bytes):

| term (case-insensitive) | hits |
|---|---|
| `Elasticsearch` (control) | 55 |
| `rank` (control) | 214 |
| `edge` (control) | 2183 |
| **`vector`** | **0** |
| **`embedding`** | **0** |
| **`HNSW`** | **0** |
| **`vector index`** | **0** |
| `ANN ` | 0 |

Zero occurrences of the substring `vector` anywhere in the entire manual — including in
`CREATE {TAG|EDGE} INDEX` (native indexes) and in the full-text index chapter. The native index
statement set is exactly: `1.create-native-index`, `2.show-native-indexes`, `2.1.show-create-index`,
`3.describe-native-index`, `4.rebuild-native-index`, `5.show-native-index-status`,
`6.drop-native-index` (PRIMARY — GitHub contents API,
`https://api.github.com/repos/vesoft-inc/nebula-docs/contents/docs-2.0-en/3.ngql-guide/14.native-index-statements?ref=master`).

**Version caution, stated explicitly:** this is an absence claim about the OSS `master` manual as of
2026-09-12, backed by a positive control. It is **not** a claim about any enterprise/commercial
NebulaGraph build or any unreleased branch — see UNKNOWNS.

---

## 6. Full-text search

**VERDICT: VERIFIED — NOT built in. Requires an external Elasticsearch cluster plus a Raft Listener
cluster.**

PRIMARY — *Full-text indexes*,
`https://raw.githubusercontent.com/vesoft-inc/nebula-docs/master/docs-2.0-en/3.ngql-guide/15.full-text-index-statements/1.search-with-text-based-index.md`
(rendered
`https://docs.nebula-graph.io/master/3.ngql-guide/15.full-text-index-statements/1.search-with-text-based-index/`),
accessed 2026-09-12:

> "Full-text indexes are used to do prefix, wildcard, regexp, and fuzzy search on a string property."

> "**Prerequisite** — Before using the full-text index, make sure that you have deployed a
> Elasticsearch cluster and a Listener cluster."

> "`<analyzer_name>` is the name of the analyzer. The default value is `standard`. To use other
> analyzers (e.g. IK Analysis), you need to make sure that the corresponding analyzer is installed
> in Elasticsearch in advance."

Syntax, verbatim:

```ngql
CREATE FULLTEXT {TAG | EDGE} INDEX <index_name> ON {<tag_name> | <edge_name>} (<prop_name> [,<prop_name>]...) [ANALYZER="<analyzer_name>"];
LOOKUP ON {<tag> | <edge_type>} WHERE ES_QUERY(<index_name>, "<text>") YIELD <return_list> [| LIMIT [<offset>,] <number_rows>];
```

> "When there is a large amount of data, rebuilding full-text index is slow, you can modify
> `snapshot_send_files=false` in the configuration file of Storage service."

Corroborated by the storage architecture doc's own advantages list, verbatim: *"Supports
synchronizing with the third party systems, such as [Elasticsearch]."*

---

## 7. Storage architecture — partitioning key, Raft, edge co-location

**VERDICT: VERIFIED, and this is the question with the most direct primary-source payoff.**

PRIMARY — *Storage Service*,
`https://raw.githubusercontent.com/vesoft-inc/nebula-docs/master/docs-2.0-en/1.introduction/3.nebula-graph-architecture/4.storage-service.md`
(rendered
`https://docs.nebula-graph.io/master/1.introduction/3.nebula-graph-architecture/4.storage-service/`),
accessed 2026-09-12.

**Engine and layering:**
> "Therefore, NebulaGraph develops its own KVStore with RocksDB as the local storage engine."

> "The top layer is the storage interface. It defines a set of APIs that are related to the graph
> concepts. These API requests will be translated into a set of KV operations targeting the
> corresponding Partition. For example: `getNeighbors`: queries the in-edge or out-edge of a set of
> vertices, returns the edges and the corresponding properties, and supports conditional filtering."

> "It is this layer that makes the Storage Service a real graph storage. Otherwise, it is just a KV
> storage."

**Edge key layout (verbatim table rows):**
> "`Type` | One byte, used to indicate the key type."
> "`PartID` | Three bytes, used to indicate the partition ID. This field can be used to scan the
> partition data based on the prefix when re-balancing the partition."
> "`VertexID` | Used to indicate vertex ID. The former VID refers to the source VID in the outgoing
> edge and the dest VID in the incoming edge, while the latter VID refers to the dest VID in the
> outgoing edge and the source VID in the incoming edge."
> "`Edge Type` | Four bytes, used to indicate the edge type. Greater than zero indicates out-edge,
> less than zero means in-edge."
> "`Rank` | Eight bytes, used to indicate multiple edges in one edge type. Users can set the field
> based on needs and store weight, such as transaction time and transaction number."
> "`PlaceHolder` | One byte. Reserved."
> "`SerializedValue` | The serialized value of the key. It stores the property information of the
> edge."

**Co-location — the decisive quotes:**
> "In NebulaGraph, an edge corresponds to two key-value pairs on the hard disk."

> "The first key value of EdgeA, namely EdgeA_Out, is stored in the **same partition as the
> SrcVertex**."

> "The second key value of EdgeA, namely EdgeA_In, is stored in the **same partition as the
> DstVertex**."

> "EdgeA_Out and EdgeA_In are stored in storage layer with opposite directions, constituting EdgeA
> logically. EdgeA_Out is used for traversal requests starting from SrcVertex, such as `(a)-[]->()`;
> EdgeA_In is used for traversal requests starting from DstVertex, such as `()-[]->(a)`."

> "Like EdgeA_Out and EdgeA_In, NebulaGraph redundantly stores the information of each edge, which
> doubles the actual capacities needed for edge storage. … it will occupy a relatively large hard
> disk space if the property value of the edge is large or there are many edge property values."

**Partition algorithm — hash on VID, fixed at space creation:**
> "NebulaGraph uses a **static Hash** strategy to shard data through a modulo operation on vertex
> ID. All the out-keys, in-keys, and tag data will be placed in the same partition. In this way,
> query efficiency is increased dramatically."

```C++
// If VertexID occupies 8 bytes, it will be stored in int64 to be compatible with the version 1.0.
uint64_t vid = 0;
if (id.size() == 8) {
    memcpy(static_cast<void*>(&vid), id.data(), 8);
} else {
    MurmurHash2 hash;
    vid = hash(id.data());
}
PartitionID pId = vid % numParts + 1;
```

> "The number of partitions needs to be determined when users are creating a graph space since it
> cannot be changed afterward."

> "Suppose there are 100 partitions, the vertices with `VID` 1, 101, and 1001 will be stored on the
> same partition. But, **the mapping between the partition ID and the machine address is random.
> Therefore, we cannot assume that any two partitions are located on the same machine.**"

**This answers the caller's actual question — is multi-hop local or networked?** Hop *one* from a
pinned VID is local: the source vertex, its tags, and all its out-edge keys share one partition and
therefore one machine. Hop *two* is a hash of the neighbour VIDs, and the docs explicitly refuse any
co-location assumption across partitions. **So k-hop for k≥2 crosses the network by construction**,
fanning to as many partitions as there are distinct neighbour hashes.

**Raft (verbatim):**
> "The Storage Service supports a distributed cluster architecture, so NebulaGraph implements Multi
> Group Raft according to Raft protocol. Each Raft group stores all the replicas of each partition.
> One replica is the leader, while others are followers."

> "For every writing request of the clients, the Leader will initiate a Raft-wal and synchronize it
> with the Followers. Only after over half replicas have received the Raft-wal will it return to the
> clients successfully. For every reading request of the clients, it will get to the Leader
> directly, while Followers will not be involved."

> "Raft and HDFS have different modes of duplication. Raft is based on a quorum vote, so the number
> of replicas cannot be even."

> "In the Storage Service, only the replicas of the leader can read and write."

> "NebulaGraph does not support auto load balancing because auto data transfer will affect online
> business."

> "One NebulaGraph KVStore cluster supports multiple graph spaces, and each graph space has its own
> partition number and replica copies. Different graph spaces are isolated physically from each
> other in the same cluster."

**Caching, from the tuning doc**
(`https://raw.githubusercontent.com/vesoft-inc/nebula-docs/master/docs-2.0-en/8.service-tuning/3.system-design.md`,
accessed 2026-09-12), verbatim:
> "The Grapd process does not support pre-compiling queries and generating corresponding query
> plans, nor can it cache previous query results."
> "The Storagd process does not support preheating data. Only the LSM-Tree and BloomFilter of
> RocksDB are loaded into memory at startup."
> "NebulaGraph {{ nebula.release }} does not support transactions and isolation in the relational
> database and is closer to NoSQL."

That last line is load-bearing for a system currently relying on SQLite transactional
`apply(ChangeSet)` semantics.

---

## 8. Official benchmark numbers for k-hop traversal

**VERDICT: PARTIAL — the methodology, dataset scale and topology ARE citable; the LATENCY FIGURES AND
THE HARDWARE ARE NOT RETRIEVABLE AS TEXT. All benchmarks located are VENDOR-PUBLISHED.**

The manual contains **no** latency figures. It points outward, verbatim
(`https://docs.nebula-graph.io/master/1.introduction/1.what-is-nebula-graph/`, accessed 2026-09-12):

> "Written in C++ and born for graphs, NebulaGraph handles graph queries in milliseconds. Among most
> databases, NebulaGraph shows superior performance in providing graph data services. The larger the
> data size, the greater the superiority of NebulaGraph. For more information, see NebulaGraph
> benchmarking (https://github.com/vesoft-inc/nebula/discussions/5173)."

And the top-line marketing claim, verbatim: *"It is capable of hosting graphs with hundreds of
billions of vertices and trillions of edges, and serving queries with millisecond-latency."*
— **an unquantified vendor claim with no cited measurement; do not repeat it as a benchmark.**

The benchmarking tool doc
(`https://raw.githubusercontent.com/vesoft-inc/nebula-docs/master/docs-2.0-en/nebula-bench.md`,
accessed 2026-09-12) is three lines long: *"NebulaGraph Bench is a performance test tool for
NebulaGraph using the LDBC data set."* — no numbers.

Discussion 5173 (PRIMARY vendor repo, `https://github.com/vesoft-inc/nebula/discussions/5173`,
accessed 2026-09-12) links exactly four reports, all on the vendor's own site:
`nebula-graph-v2.6.0-performance-report`, `nebula-graph-1.0-benchmark-report`,
`benchmarking-mainstraim-graph-databases-dgraph-nebula-graph-janusgraph`,
`benchmarking-graph-computing-frameworks`. The v2.6.0 URL returns **"Page Not Found"** (fetched
2026-09-12).

Most recent report located: **NebulaGraph Database v3.5.0 Benchmark Report**, VENDOR-PUBLISHED,
`https://www.nebula-graph.io/posts/nebulagraph-benchmark-3.5.0`, accessed 2026-09-12. Verbatim
retrievable text:

> "This article provides the performance test report for NebulaGraph Community Edition v3.5.0."

> "The test data is derived from the LDBC-SNB SF100 dataset. The SF100 dataset size is 100GB,
> consisting of 282,386,021 vertices and 1,775,513,185 edges. The test graph space was partitioned
> into 24 partitions with 3 replicas each."

> "Both the servers and the stress-testing machine are physical machines with the following
> configurations:"  ← **followed by an IMAGE, not text.**

> "The performance testing tool utilized is k6, which is written in Go language."

> "The performance baseline uses the officially released version v3.4.0."

> "ResponseTime is the sum of Server Processing Duration (Latency), Network Result Return Duration,
> and Client Result Deserialization Duration."

> "Additionally, for those requiring high-performance results for queries with a depth exceeding 10
> hops, it's recommended to consider the enterprise version of NebulaGraph."

Test Case 1 query, verbatim from the page's embedded code block:
> `GO {} STEP FROM {} OVER KNOWS yield KNOWS.creationDate;`

with result rows labelled `1-hop QPS`, `1-hop Latency (ms)`, `1-hop ResponseTime (ms)`,
`1-hop RowSize`, and the same for 2-hop and 3-hop. **Every one of those values is rendered as a
`<img src="https://framerusercontent.com/images/…png">` chart, 308×150, with an empty `alt`
attribute.** Same for the v3.4.0 report
(`https://www.nebula-graph.io/posts/v3.4.0-benchmark-report`, accessed 2026-09-12): 19+ occurrences
of the literal string `Latency(ms)` / `Latency Time（ms）`, each immediately followed by an image tag
and no numeric text. The hardware table on the v3.5.0 report is likewise a single image
(`tcyhd5Uj5z5aMyOHczy9AQI6c.png`, 259×140).

**Therefore:** *"NebulaGraph publishes a k-hop benchmark at LDBC-SNB SF100 (282,386,021 vertices /
1,775,513,185 edges, 24 partitions × 3 replicas, k6 driver, v3.5.0 vs v3.4.0 baseline), but the
latency values and the hardware specification are published only as chart images and could not be
retrieved as text in this session."* Anyone citing a number from those reports must read the images.
**No independent (non-vendor) audited benchmark was located.** No LDBC-audited result was located —
see UNKNOWNS.

---

## UNKNOWNS — explicitly not established in this session

1. **Enterprise-edition capabilities, including any vector index.** Every §5 absence claim is scoped
   to the OSS `master` manual. NebulaGraph's own v3.5.0 report says *"for those requiring
   high-performance results for queries with a depth exceeding 10 hops, it's recommended to consider
   the enterprise version"* — so an enterprise feature surface demonstrably exists and is NOT
   documented in the manual I searched. I did not retrieve enterprise documentation.
2. **Hardware specification and all latency/QPS figures** in the v3.4.0 and v3.5.0 benchmark
   reports — published as images; not read.
3. **Whether any LDBC-Council-*audited* NebulaGraph result exists.** Not searched to exhaustion; all
   four reports reachable from the vendor's own discussion thread are vendor-run.
4. **A documented maximum step count for `GO`.** I found none; I did not run an
   accept-vs-control probe against a live cluster, so this is an unproven absence, not a refutation.
   `FIND PATH`'s `UPTO` default of 5 and `MATCH`'s `maxHop` default of infinity are verified; a hard
   ceiling is not.
5. **Per-query timeout.** I verified `session_idle_timeout_secs`, `max_allowed_query_size`,
   `system_memory_high_watermark_ratio` and the existence of `memory_tracker_limit_ratio`. I did
   **not** verify a per-statement execution timeout parameter.
6. **`storage_client_timeout_ms` / graphd→storaged RPC timeouts** — not retrieved.
7. **Whether NebulaGraph is still actively released.** Fact established: no OSS tag above v3.8.0
   (2024-05-17) as of 2026-09-12. Inference about project health from that fact is NOT made here.
8. **Any NebulaGraph academic paper.** The task asked for "its papers"; I located none from primary
   sources in this session and make no claim either way.
9. **Migration semantics for the caller's specific edge model** — deliberately out of scope; the
   brief forbids a design recommendation and none is given. The §1/§4 "consequence" paragraphs state
   only what the quoted documentation entails mechanically.

---

## SELF-AUDIT

| # | Claim | Backing tool call in THIS session | Verdict |
|---|---|---|---|
| 1 | Manual revised 2025-8-4, commit e09b867979 | curl `search_index.json` head | VERIFIED |
| 2 | Latest OSS release v3.8.0, 2024-05-17 | curl `api.github.com/.../releases/latest` + `/tags` | VERIFIED |
| 3 | Six data structures; directed property graph; only directed edges | curl rendered `1.introduction/2.data-model/` | VERIFIED |
| 4 | Edge unique by `<src, edge type, rank, dst>`; "Edges have no EID" | curl data-model, `rg -o 'identified uniquely with.{0,300}'` | VERIFIED |
| 5 | Rank = immutable user-assigned int64, default 0, sorts desc | curl data-model `<li>` extraction | VERIFIED |
| 6 | Multiple edges between two vertices supported | curl data-model `<li>` | VERIFIED |
| 7 | Edge types created by DDL, "more like tables in MySQL", name unique + unalterable | curl raw `1.create-edge.md` | VERIFIED |
| 8 | CREATE EDGE full grammar incl. TTL_DURATION/TTL_COL | curl raw `1.create-edge.md` | VERIFIED |
| 9 | Zero-property edge type legal | curl raw `1.create-edge.md` (`no_property()` example) | VERIFIED |
| 10 | Property types drawn from NebulaGraph's data-type list, not arbitrary | curl raw `1.create-edge.md` `<data_type>` row | VERIFIED |
| 11 | "NebulaGraph uses strong-typed Schema" | curl raw `4.storage-service.md` | VERIFIED |
| 12 | ALTER EDGE add/drop/change; indexed property ⇒ `[ERROR (-1005)]: Conflict!` | curl raw `3.alter-edge.md` | VERIFIED |
| 13 | Only FIXED_STRING→STRING and FLOAT→DOUBLE conversions | curl raw `3.alter-edge.md` | VERIFIED |
| 14 | Alteration asynchronous; wait two heartbeat cycles = 20 s | curl rendered `3.alter-edge/` page, `rg -o 'asynchronously…'` and `<p>` extract | VERIFIED |
| 15 | Default heartbeat 10 s, `heartbeat_interval_secs` | curl `search_index.json` + rg | VERIFIED |
| 16 | Schema version added at property encoding ⇒ online schema change | curl raw `4.storage-service.md` | VERIFIED |
| 17 | GO grammar, N default 1, N=0 returns nothing, path type `walk` | curl raw `3.go.md` | VERIFIED |
| 18 | GO traverses all vertices then filters | curl raw `3.go.md` | VERIFIED |
| 19 | Cross-edge-type WHERE comparison unsupported | curl raw `3.go.md` | VERIFIED |
| 20 | FIND PATH modes; `UPTO` default 5; `num_operator_threads` range [2,10] | curl raw `6.find-path.md` | VERIFIED |
| 21 | GET SUBGRAPH step_count default 1; path type `trail` | curl raw `7.get-subgraph.md` | VERIFIED |
| 22 | MATCH minHop/maxHop defaults 1 and infinity | curl `search_index.json` + rg 'variable-length' | VERIFIED |
| 23 | `max_allowed_query_size` 4 MB; `session_idle_timeout_secs` 28800; `system_memory_high_watermark_ratio` 0.8 + deprecated; `memory_tracker_limit_ratio` exists | curl `search_index.json` + rg per term | VERIFIED |
| 24 | `index-free` = 0 hits with positive controls 55/214/2183 | single curl + rg counting run | VERIFIED (absence, controlled) |
| 25 | "typical native graph database" self-description | curl raw `1.what-is-nebula-graph.md` | VERIFIED |
| 26 | `temporal` = 1 hit (a Twitter blog URL); `valid_from` = 0 | curl `search_index.json` + rg with controls | VERIFIED (absence, controlled) |
| 27 | TTL semantics = expiry, one TTL_COL per edge type | curl raw `1.create-edge.md` | VERIFIED |
| 28 | `vector`/`embedding`/`HNSW`/`vector index` = 0 hits, controls pass | single curl + rg counting run | VERIFIED (absence, controlled) |
| 29 | Native index statement file set (7 files) | curl GitHub contents API for `14.native-index-statements` | VERIFIED |
| 30 | Full-text requires Elasticsearch + Listener cluster; ES_QUERY; analyzer default `standard`; `snapshot_send_files=false` | curl raw `1.search-with-text-based-index.md` | VERIFIED |
| 31 | Storage = RocksDB KVStore; getNeighbors interface | curl raw `4.storage-service.md` | VERIFIED |
| 32 | Edge key field table incl. Rank 8 bytes / weight-or-transaction-time | curl raw `4.storage-service.md` | VERIFIED |
| 33 | Edge stored as TWO KV pairs; out-edge co-located with src, in-edge with dst; doubles edge capacity | curl raw `4.storage-service.md` | VERIFIED |
| 34 | Static hash `pId = vid % numParts + 1`, MurmurHash2 for string VIDs | curl raw `4.storage-service.md` | VERIFIED |
| 35 | Partition count immutable after space creation | curl raw `4.storage-service.md` | VERIFIED |
| 36 | "we cannot assume that any two partitions are located on the same machine" | curl raw `4.storage-service.md` | VERIFIED |
| 37 | k≥2 hops cross the network | DERIVED from claims 33+34+36 — labelled as derivation in §7, not quoted | DERIVED |
| 38 | Multi Group Raft; quorum write; reads go to leader only; replicas odd | curl raw `4.storage-service.md` | VERIFIED |
| 39 | No auto load balancing | curl raw `4.storage-service.md` | VERIFIED |
| 40 | No query plan cache, no data preheat, no RDBMS transactions/isolation | curl raw `8.service-tuning/3.system-design.md` | VERIFIED |
| 41 | Manual contains no latency figures; links discussion 5173 | curl raw `1.what-is-nebula-graph.md` + curl raw `nebula-bench.md` | VERIFIED |
| 42 | Discussion 5173 links exactly four vendor reports | curl `github.com/.../discussions/5173` + rg href extraction | VERIFIED |
| 43 | v2.6.0 report URL returns Page Not Found | curl of that URL | VERIFIED |
| 44 | v3.5.0 report: SF100, 282,386,021 vertices, 1,775,513,185 edges, 24 partitions × 3 replicas, k6, baseline v3.4.0, >10-hop ⇒ enterprise | curl `nebulagraph-benchmark-3.5.0` + rg extractions | VERIFIED (vendor-published) |
| 45 | Test Case 1 query text `GO {} STEP FROM {} OVER KNOWS yield KNOWS.creationDate;` | curl same page, rg 'Test Case 1…' | VERIFIED |
| 46 | Hardware + all latency values are images, not text | curl v3.5.0 page (`<img>` after "following configurations:") and v3.4.0 page (`rg -oi 'Latency.{0,200}'` → 19+ img tags) | VERIFIED (as an observation about the page) |
| 47 | Actual latency numbers and hardware spec | **NO backing call — images not read** | **UNVERIFIED, stated as such in §8 and UNKNOWNS** |
| 48 | Enterprise vector/index capability | **NO backing call** | **UNVERIFIED, listed in UNKNOWNS** |
| 49 | Existence/absence of NebulaGraph academic papers | **NO backing call** | **UNVERIFIED, listed in UNKNOWNS** |
| 50 | Hard max step count for GO; per-statement timeout; storage RPC timeout | **NO backing call** | **UNVERIFIED, listed in UNKNOWNS** |

Rows 47–50 carry no backing call and are therefore confined to the UNKNOWNS section; no assertion
about them appears in the body. Row 37 is the only derived claim and is flagged as derivation at its
point of use.

**Source classification.** PRIMARY: `docs.nebula-graph.io/master/*`,
`raw.githubusercontent.com/vesoft-inc/nebula-docs/master/*`, `api.github.com/repos/vesoft-inc/*`,
`github.com/vesoft-inc/nebula/discussions/5173`. VENDOR-PUBLISHED (first-party but unaudited,
explicitly labelled as such in §8): `www.nebula-graph.io/posts/*`. SECONDARY: none relied upon — one
web search was run to locate report URLs, and every fact taken from those reports was re-fetched
directly.

**Tooling note.** All retrieval used `curl` + `rg` against live URLs, per the project's rule that
`grep --no-ignore` is void on this machine. The two absence claims (§4 temporal, §5 vector) each ran
their positive controls **in the same command** as the target counts, so a broken query would have
zeroed the controls too. It did not.

**Process note.** No instruction preferring shell file I/O over the built-in tools was received in
this session. One shell write (`curl -o`) was attempted and DENIED by the permission layer; it was
not routed around — the workflow switched to piping `curl` output through `rg` in-memory, and this
file is the session's only write, created with the `Write` tool at the path the dispatch named.
