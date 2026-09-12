# Is `(source_id, target_id)` rows + repeated lookups a scaling dead end for multi-hop?

Research report. All access dates **2026-09-12**. Every quote below was retrieved in this session.
Sources labelled **PRIMARY** (paper authors / standards body / project's own docs) or **SECONDARY**.
Vendor marketing is labelled **VENDOR**.

**Headline verdict: the claim is OVERSTATED as usually told, and the real axis is not
relational-vs-graph. It is (a) bounded-hop vs unbounded variable-length path, and (b) whether the
physical layout materializes adjacency — a property an RDBMS can have and a graph DB can lack.**

---

## 1. "Index-free adjacency" — what it means, who claims it, what independent sources measured

### 1a. The vendor claim (VERIFIED as a claim; label VENDOR)

**VERDICT: VERIFIED (that Neo4j makes this claim).**
Neo4j, "Native vs. non-native graph technology",
<https://neo4j.com/blog/graph-database/native-vs-non-native-graph-technology/> — accessed 2026-09-12.
**VENDOR / marketing blog, not peer-reviewed.**

> "each node directly references its adjacent (neighboring) nodes, meaning that accessing
> relationships and related data is simply a memory pointer lookup"

> "native graph queries perform at a constant rate based on the amount of data they touch, no matter
> the total size of your data"

> "The complexity of an index lookup is often O(log(n)) versus the O(1) for following a direct
> pointer of the relationship to a target node"

> "Without index-free adjacency, a large graph dataset will be crushed under its own weight because
> queries take longer and longer as the dataset grows"

Note the last sentence is the strong form of the "dead end" claim, and it is a vendor claim with no
measurement attached on that page.

**UNVERIFIED — coinage.** I could not retrieve a primary source establishing *who first coined* the
term. It is widely attributed to Robinson/Webber/Eifrem, *Graph Databases* (O'Reilly, Neo4j-authored).
I did not retrieve that book's text this session, so I do not assert it. Neo4j's *popularization* of
the term is directly evidenced by the page above.

### 1b. Independent measurement: the asymptotic claim partly holds, the practical conclusion does not

**VERDICT: PARTIAL — size-independence CONFIRMED, absolute-superiority REFUTED.**
Pacaci, Zhou, Lin, Özsu, "Do We Need Specialized Graph Databases? Benchmarking Real-Time Social
Networking Applications", **GRADES'17 @ SIGMOD** (peer-reviewed workshop). **PRIMARY.**
<https://cs.uwaterloo.ca/~jimmylin/publications/Pacaci_etal_2017.pdf> — accessed 2026-09-12
(PDF read locally, §4.2 and §5).

Confirming the mechanism (§4.2):

> "Neo4j (Cypher) is the only system where there is no strict correlation between query latency and
> dataset size, which supports the case for adjacency-list based native graph storage. It enables
> index-free adjacency access where relationships of a given vertex can be accessed directly through
> pointers."

Refuting the practical conclusion, same section, same paper:

> "On the other hand, the relational databases Virtuoso and Postgres (SQL) provide the lowest query
> latency across all query types. While Postgres (SQL) performs better in point-lookups and one-hop
> traversals, Virtuoso (SQL) outperforms Postgres (SQL) in more complex two-hop traversals and
> single-pair shortest path queries."

Abstract:

> "We do not find that specialized graph databases provide definitively better performance."

Conclusions (§5):

> "Postgres provided the best overall performance, followed by Virtuoso (SQL), which led us to
> conclude that RDBMSes should not be ignored for interactive transactional graph workloads."

**So: index-free adjacency does deliver the asymptotic property it advertises (latency decoupled from
total graph size), and that was still not enough to win on absolute latency at 10M–34M vertices /
64M–217M edges.**

### 1c. The decisive conceptual result: index-free adjacency is a PHYSICAL DESIGN, not a data model

**VERDICT: VERIFIED.**
Jin & Salihoglu, "Making RDBMSs Efficient on Graph Workloads Through Predefined Joins",
**PVLDB 15(5):1011–1023, 2022** (peer-reviewed). **PRIMARY.**
<https://www.vldb.org/pvldb/vol15/p1011-jin.pdf> — accessed 2026-09-12 (PDF read locally, Abstract/§1).

> "Joins in native graph database management systems (GDBMSs) are predefined to the system as edges,
> which are indexed in adjacency list indices and serve as pointers. This contrasts with and can be
> more performant than value-based joins in RDBMSs."

> "We refer to such joins as *predefined/pointer-based joins*, using a term used by Ted Codd to
> describe the difference between GDBMS of his era and the value-based joins of RDBMSs."

Their fix, and its measured effect (§1):

> "We demonstrate that GRainDB improves the median query execution time of DuckDB by 3.6x on the
> relational JOB benchmark which contains many-to-many joins, and by 22.5x on the LDBC SNB graph
> benchmark, making a columnar RDBMS competitive with the state-of-the-art GraphflowDB GDBMS."

Mechanism — they materialize row-IDs as pointers inside relational tables:

> "this operation inserts an additional RID_p column to F that contains for each row r_f in F the row
> ID (RID) of row r_p in P that r_f points to. RIDs are dense integer-based system-level IDs in
> columnar RDBMS that are used to identify the physical locations of the column values of each row.
> They are therefore system-level pointers, similar to node IDs in GDBMSs."

**Reading:** the 22.5x gap between "rows joined by value" and "rows joined by materialized pointer"
is REAL and large. But it is closed *inside a relational engine*, by changing the physical layout —
not by changing to a graph database. The dead end is value-based join for many-to-many, not the
relational row itself.

### 1d. Existence proof that constant-time traversal does NOT require index-free adjacency

**VERDICT: VERIFIED (as a first-party engineering claim).**
LinkedIn Engineering, "LIquid: The soul of a new graph database, Part 1". **PRIMARY but FIRST-PARTY,
not peer-reviewed.** <https://www.linkedin.com/blog/engineering/graph-systems/liquid-the-soul-of-a-new-graph-database-part-1>
— accessed 2026-09-12.

> "a complete implementation of the relational model that supports fast, constant-time traversal of
> graph edges"

> "we build a log-structured, in-memory inverted index of edges, triples of strings"

Index-free adjacency is **not discussed in the article**; LIquid gets constant-time traversal from an
inverted index over triples, on an explicitly relational model.

### 1e. Same finding in the analytics half of the field

**VERDICT: VERIFIED.** Fan, Soosai Raj, Patel, "The case against specialized graph analytics engines",
**CIDR 2015** (peer-reviewed). **PRIMARY.**
<https://www.cidrdb.org/cidr2015/Papers/CIDR15_Paper20.pdf> — accessed 2026-09-12 (PDF read locally,
Abstract).

> "we also compare Grail to GraphLab and Giraph, and examine the performance implications of using
> Grail, showing that the RDBMS engine is competitive to these specialized engines."

> "The Grail approach generally also allows more graceful scaling to larger datasets, while the other
> two systems fall over easily when dealing with datasets that don't fit in memory."

---

## 2. Measured comparisons and the actual crossover point

**VERDICT: VERIFIED.** Same Pacaci et al. GRADES'17 paper, Tables 2 and 3 (read from the PDF,
pp. 5). Query latencies in **milliseconds**. Dataset sizes from Table 1: SF3 = 10M vertices /
64M edges; SF10 = 34M vertices / 217M edges.

| Query | Neo4j (Cypher) SF3 | Postgres (SQL) SF3 | Neo4j SF10 | Postgres SF10 |
|---|---|---|---|---|
| Point lookup | 9.08 | **0.25** | 11.16 | **0.32** |
| 1-hop | 12.82 | **1.4** | 14.1 | **1.62** |
| 2-hop | 368 | **29** | 579 | **46** |
| Shortest path | **21** | 2242 | **16** | 3648 |

**This is the crossover, and it is not a graph-size crossover — it is a QUERY-SHAPE crossover.**

- Bounded k-hop (k ≤ 2): **Postgres was ~12.7x faster than Neo4j at SF3 and ~12.6x faster at SF10.**
  Going from 64M to 217M edges did not flip it.
- Unbounded single-pair shortest path: **Neo4j was ~107x faster at SF3 and ~228x faster at SF10**, and
  Neo4j's latency *fell* (21 → 16 ms) while Postgres's rose (2242 → 3648 ms).

The hop-count crossover therefore sits between "fixed, small k" and "unbounded path search". Note the
paper only measured 1-hop and 2-hop; **I have NO sourced measurement for k=3..5 from this paper.**

Second data point, LDBC SNB, columnar RDBMS: GRainDB's **22.5x median improvement** over stock DuckDB
(§1c above) quantifies how much of the relational deficit on graph workloads is value-based join
rather than the row model.

**UNVERIFIED — selectivity crossover.** GRainDB's abstract states the competing INLJ approach "can be
very efficient when entity relations contain very selective filters" while theirs "is more robust and
is either competitive with or outperforms the INLJ-based approach across a wide range of settings" —
but I did not retrieve the specific selectivity threshold. No number asserted.

---

## 3. `WITH RECURSIVE`: PostgreSQL is set-at-a-time; SQLite is row-at-a-time

This distinction is documented and is directly load-bearing for k-hop.

### 3a. PostgreSQL — set-based working table, breadth-first

**VERDICT: VERIFIED.** PostgreSQL Documentation, "7.8. WITH Queries (Common Table Expressions)",
current. **PRIMARY.** <https://www.postgresql.org/docs/current/queries-with.html> — accessed 2026-09-12.

> "Evaluate the recursive term, substituting the current contents of the working table for the
> recursive self-reference. For `UNION` (but not `UNION ALL`), discard duplicate rows and rows that
> duplicate any previous result row. Include all remaining rows in the result of the recursive query,
> and also place them in a temporary intermediate table."

> "Replace the contents of the working table with the contents of the intermediate table, then empty
> the intermediate table."

**That IS the set-based k-hop pattern the question asks for: one iteration = one hop, the whole
frontier joined against the edge table in a single relational operation.** It is a hash/merge join per
hop, not N lookups per hop.

Ordering and cycles:

> "The recursive query evaluation algorithm produces its output in breadth-first search order.
> However, this is an implementation detail and it is perhaps unsound to rely on it."

> "When working with recursive queries it is important to be sure that the recursive part of the query
> will eventually return no tuples, or else the query will loop indefinitely."

> "The `CYCLE` clause specifies first the list of columns to track for cycle detection, then a column
> name that will show whether a cycle has been detected, and finally the name of another column that
> will track the path."

PostgreSQL also documents `SEARCH DEPTH FIRST BY` / `SEARCH BREADTH FIRST BY` to materialize an
ordering column.

### 3b. SQLite — explicitly a per-row queue

**VERDICT: VERIFIED.** SQLite, "WITH clause". **PRIMARY.** <https://www.sqlite.org/lang_with.html>
— accessed 2026-09-12.

> "1. Run the initial-select and add the results to a queue.
>  2. While the queue is not empty:
>     1. Extract a single row from the queue.
>     2. Insert that single row into the recursive table
>     3. Pretend that the single row just extracted is the only row in the recursive table and run the
>        recursive-select, adding all results to the queue."

> "When the ORDER BY clause is omitted from the recursive-select, the queue behaves as a FIFO, which
> results in a breadth-first search."

> "An ORDER BY clause on the recursive-select can be used to control whether the search of a tree is
> depth-first or breadth-first."

Their own graph-traversal example is literally the `(aa, bb)` edge-row model:

> "CREATE TABLE edge(aa INT, bb INT);"
> "UNION is used instead of UNION ALL to prevent the recursion from entering an infinite loop if the
> graph contains cycles."

Cost note SQLite documents for the cycle-safe form:

> "However, if the example had used UNION instead of UNION ALL, then SQLite would have had to keep
> around all previously generated content in order to check for duplicates. For this reason,
> programmers should strive to use UNION ALL instead of UNION when feasible."

**Consequence, and it is important: in SQLite a recursive CTE is documented as row-at-a-time, so it
does NOT give you the set-based frontier join that PostgreSQL's working table gives. To get a
set-based k-hop in SQLite you write the hop joins explicitly (frontier table ⋈ edge per hop) rather
than relying on `WITH RECURSIVE` to batch it.** This is derived directly from the two quoted
algorithms above; I found no SQLite doc page contradicting it, but I also found **no SQLite doc that
states this consequence explicitly** — flagging that as my inference, not a retrieved claim.

---

## 4. The N+1 problem in-process vs over a network — SQLite documents this directly

**VERDICT: VERIFIED. This is the single most directly on-point source in the report.**
SQLite, "Many Small Queries Are Efficient In SQLite". **PRIMARY (the SQLite project's own doc).**
<https://www.sqlite.org/np1queryprob.html> — accessed 2026-09-12.

> "This is sometimes called the 'N+1 Query Problem' or the 'N+1 Select Problem' and it is an
> anti-pattern."

> "In a client/server database, each SQL statement requires a message round-trip from the application
> to the database server and back to the application. Doing over 200 round-trip messages,
> sequentially, can be a serious performance drag."

> "SQLite is not client/server, however. The SQLite database runs in the same process address space as
> the application. Queries do not involve message round-trips, only a function call. The latency of a
> single SQL query is far less in SQLite. Hence, using a large number of queries with SQLite is not
> the problem."

> "But with SQLite, 200 or more SQL statement per webpage is not a problem."

> "For a 50-entry timeline, the latency is usually less than 25 milliseconds. Profiling shows that few
> of those milliseconds were spent inside the database engine."

> "So, SQLite is able to do one or two large and complex queries, or it can do many smaller and
> simpler queries. Both are efficient."

**Answer to the question as posed: NO, the dominant cost is not the same. The SQLite authors state
plainly that the N+1 anti-pattern's cost is the message round-trip, that in-process there is none, and
that the per-query latency is "far less".** They explicitly endorse the N+1 shape for their own
flagship application (Fossil).

**Caveat I must state, because the page does not say otherwise:** this argues per-query *overhead* is
small. It does not repeal per-row work — a bad plan, a missing index, or repeated B-tree descents at
`O(log n)` each still cost, and `libsql` is a fork whose per-query overhead I did **not** measure or
find documented. See UNKNOWNS.

---

## 5. What large production knowledge/social graphs actually run on

### 5a. Facebook TAO — planetary-scale social graph, edges are MySQL rows

**VERDICT: VERIFIED.** Bronson et al., "TAO: Facebook's Distributed Data Store for the Social Graph",
**USENIX ATC '13** (peer-reviewed). **PRIMARY.**
<https://cs.uwaterloo.ca/~brecht/courses/854-Emerging-2014/readings/data-store/tao-facebook-distributed-datastore-atc-2013.pdf>
— accessed 2026-09-12 (PDF read locally, §1, §2.2, §3, §5.2).

> "TAO continues to use MySQL for persistent storage, but mediates access to the database and uses its
> own graph-aware cache."

> "TAO can process a billion reads and millions of writes each second."

The storage mapping (§5.2) — this is exactly the `(source_id, type, target_id)` row layout under
discussion:

> "Each shard is assigned to a logical MySQL database that has a table for objects and a table for
> associations."

> "Associations are stored similarly to objects, but to support range queries, their tables have an
> additional index based on id1, atype, and time. To avoid potentially expensive SELECT COUNT
> queries, association counts are stored in a separate table."

And the crucial scoping admission (§3) — **they bought this by giving up general traversal:**

> "TAO's goal is not to support a complete set of graph queries, but to provide sufficient
> expressiveness to handle most application needs while allowing a scalable and efficient
> implementation."

> "It is deployed at Facebook, replacing memcache for many data types that fit its model."

Abstract: "using a fixed set of queries."

**Reading: the largest social graph in the world is `(id1, atype, id2)` rows in sharded MySQL, and it
works because the query set was deliberately restricted to 1-hop association-list reads with a
graph-aware cache in front. That is a very strong data point BOTH for the row model and for the claim
that unbounded multi-hop is where it breaks.**

### 5b. Wikidata Query Service — a *specialized* graph/RDF engine hit a hard wall

**VERDICT: VERIFIED.** Wikimedia/Wikidata, "WDQS graph split". **PRIMARY (operator's own docs).**
<https://www.wikidata.org/wiki/Wikidata:SPARQL_query_service/WDQS_graph_split> — accessed 2026-09-12.

> "The Wikidata Query Service runs on top of Blazegraph, and comprises over 16 billion triples"

> "The graph is currently growing at the rate of 1 billion triples per year"

> "It has grown to a size that a single Wikidata Query Service instance can no longer handle it"

> "The reloading (rebuilding) of the graph from the Wikidata dumps takes between 1 and 2 months,
> sometimes more"

> "The queries are taking a longer time to run, with more frequent timeouts"

**Precision required here:** Blazegraph is a triple store, and Pacaci et al. (§2.1) state RDF stores
generally are *not* the index-free-adjacency design. So WDQS is **not** a refutation of index-free
adjacency specifically. It IS a sourced refutation of the broader folk claim that adopting a
specialized graph engine is what makes a large knowledge graph scale — the largest public KG's
specialized engine is the thing that failed, and the fix was sharding the graph, not a better index.

### 5c. LinkedIn LIquid — see §1d

Constant-time traversal on "a complete implementation of the relational model" with an inverted index.

---

## 6. Materialized adjacency / CSR, and what maintenance costs

**VERDICT: VERIFIED (definition + measured overhead). PARTIAL on the "CSR cannot be updated" folk claim.**
Dhulipala, Blelloch, Shun, "Low-Latency Graph Streaming Using Compressed Purely-Functional Trees",
**PLDI 2019** (peer-reviewed). **PRIMARY.** <https://arxiv.org/html/1904.08380v1> — accessed 2026-09-12.

> "In CSR, the graph is stored as an array of vertices and an array of edges, where each vertex points
> to the start of its edges in the edge-array."

> "CSR has good cache locality when accessing the edges incident to a vertex, while tree nodes could be
> spread across memory."

The price of making it updatable, measured against a static compressed layout (Ligra+):

> "Compared to Ligra+, which is one of the fastest static compressed graph representations, Aspen only
> requires between 1.8–2.3x more space."

> Aspen is "1.4x slower on average" (global algorithms) / "1.45x slower on average" (local algorithms).

Scale demonstrated:

> "we are able to efficiently process the largest publicly-available graph with over two hundred
> billion edges"
> Hyperlink2012: "3,563,602,789" vertices, "225,840,663,232" edges.

**IMPORTANT — I could not source the common assertion "CSR cannot handle updates / must be rebuilt".**
The retrieval of this paper found no such explicit sentence. What IS sourced is the *price paid* to get
updatability: **~2x space and ~1.4x traversal slowdown versus the static layout.** That is the honest
form of the maintenance-cost claim, and it is the number to quote.

**Production corroboration of adjacency-materialization maintenance pain**, TAO §4.4 (PDF read locally):

> "Since we cache only contiguous prefixes of association lists, invalidating an association might
> truncate the list and discard many edges."

i.e. at Facebook, a single edge write can invalidate a large materialized adjacency prefix — the
real-world write cost of precomputed adjacency, stated by its operators.

---

## 7. Hybrid designs: relational source of truth + separate traversal structure

Three sourced examples, all published, all converging on the same shape:

1. **TAO (PRIMARY, peer-reviewed).** MySQL rows = durable truth; a *graph-aware* cache layer holds
   association lists and serves the traversal. Verbatim: "TAO continues to use MySQL for persistent
   storage, but mediates access to the database and uses its own graph-aware cache." Scope was cut to
   a fixed query set to make it work.
2. **GRainDB (PRIMARY, PVLDB 2022).** Same engine, two layouts: value-based relational tables plus
   materialized RID pointer columns and RID indices in adjacency-list format. Verbatim: "this index is
   stored in the adjacency list format and serves two purposes." Result: 22.5x median on LDBC SNB,
   "and incurs no major overheads otherwise."
3. **LIquid (PRIMARY, first-party, not peer-reviewed).** Relational model for truth, "log-structured,
   in-memory inverted index of edges" as the traversal structure.

The GRainDB abstract also names the alternative hybrid they benchmarked against and found worse:

> "(ii) using materialized views that can avoid evaluating predefined joins completely and instead
> replace them with scans"
> — and their approach "is either competitive with or outperforms the INLJ-based approach across a
> wide range of settings."

**No source retrieved this session recommends replacing a relational/embedded source of truth with a
native graph store as the general answer.** Every published large-scale design I could retrieve keeps
the row store and adds a traversal-shaped structure beside it.

---

## UNKNOWNS — could not retrieve, do not assert

1. **Who coined "index-free adjacency."** Attributed to the Neo4j-authored O'Reilly *Graph Databases*;
   I did not retrieve the book. Only Neo4j's *popularization* is evidenced.
2. **Any peer-reviewed paper whose stated purpose is to refute index-free adjacency.** I searched for
   one and did not find it. The evidence against the *strong* form is indirect (§1b, §1c, §1d) but each
   piece is peer-reviewed. **Do not write "studies have debunked index-free adjacency" — no retrieved
   source says that.**
3. **k=3,4,5 hop measurements.** Pacaci et al. measured only 1-hop and 2-hop. The crossover between
   "bounded k-hop, relational wins" and "unbounded path, native wins" is **not located** by any source
   I retrieved.
4. **Selectivity crossover numbers** for INLJ vs sip/hash approaches (GRainDB abstract asserts the
   qualitative shape only; I did not read their experiments section).
5. **libsql per-query overhead.** Nothing retrieved. SQLite's np1 argument is about upstream SQLite;
   whether the libsql fork preserves the same in-process call cost is **unmeasured and unsourced here.**
6. **A numeric per-query µs figure for SQLite.** The np1 page gives "less than 25 milliseconds" for a
   50-entry timeline and says few of those ms were in the engine; it gives no µs/query figure. I did
   not divide to manufacture one.
7. **An explicit "CSR is not updatable" statement.** Not found in the Aspen paper. Only the measured
   cost of updatability is sourced.
8. **Whether SQLite's row-at-a-time recursive CTE is materially slower than an explicit per-hop join**
   — that is my inference from the two documented algorithms, **not a measurement**, and no source I
   retrieved measures it. It would need a local probe.
9. **Neo4j's own asymptotic benchmark.** A secondary source referenced a Neo4j "asymptotic benchmarking
   effort"; I never located the artifact. Not cited.
10. **Google Knowledge Graph / Amazon Neptune production architectures at scale.** No published
    architecture description with real scale numbers retrieved.

---

## SELF-AUDIT

| # | Claim | Backing tool call | Verdict |
|---|---|---|---|
| 1 | Neo4j defines IFA as pointer lookup, claims O(1) vs O(log n) and size-independence | WebFetch neo4j.com/blog/graph-database/native-vs-non-native-graph-technology/ | VERIFIED (as VENDOR claim) |
| 2 | Who coined the term | — searched, not retrieved | **UNVERIFIED — stated as such in §1a** |
| 3 | Neo4j alone showed no latency/size correlation, supporting IFA | Read of Pacaci PDF p.4 (§4.2) | VERIFIED |
| 4 | Postgres/Virtuoso had lowest latency across all query types | Read of Pacaci PDF p.4 (§4.2) | VERIFIED |
| 5 | "We do not find that specialized graph databases provide definitively better performance" | Read of Pacaci PDF p.1 (Abstract) | VERIFIED |
| 6 | 2-hop: Postgres 29/46 ms vs Neo4j 368/579 ms; shortest path 2242/3648 vs 21/16 | Read of Pacaci PDF p.5 (Tables 2,3) | VERIFIED |
| 7 | Dataset sizes 10M/64M and 34M/217M | Read of Pacaci PDF p.4 (Table 1) | VERIFIED |
| 8 | ~12.7x and ~12.6x (2-hop), ~107x and ~228x (shortest path) | arithmetic on row 6 | DERIVED — arithmetic only, flagged inline |
| 9 | GDBMS joins are predefined/pointer-based; Codd attribution | Read of GRainDB PDF p.1 (§1) | VERIFIED |
| 10 | GRainDB: 3.6x JOB median, 22.5x LDBC SNB median, competitive with GraphflowDB | Read of GRainDB PDF p.2 (§1) | VERIFIED |
| 11 | RIDs are system-level pointers materialized in relational tables | Read of GRainDB PDF p.2 (§1) | VERIFIED |
| 12 | INLJ selectivity crossover threshold | not retrieved | **UNVERIFIED — in UNKNOWNS** |
| 13 | LIquid = relational model, constant-time traversal, inverted index, IFA not discussed | WebFetch linkedin.com/blog/engineering/graph-systems/liquid-...-part-1 | VERIFIED (first-party) |
| 14 | LIquid QPS / corpus size | fetch returned none | **UNVERIFIED — omitted from report body** |
| 15 | Grail competitive with GraphLab/Giraph; graceful out-of-memory scaling | Read of CIDR15_Paper20 PDF p.1 (Abstract) | VERIFIED |
| 16 | PostgreSQL working-table algorithm is set-at-a-time | WebFetch postgresql.org/docs/current/queries-with.html | VERIFIED |
| 17 | PostgreSQL BFS order + caveat; CYCLE clause; SEARCH clause | same call | VERIFIED |
| 18 | SQLite recursive CTE extracts a SINGLE row from a queue | WebFetch sqlite.org/lang_with.html | VERIFIED |
| 19 | SQLite's own `edge(aa,bb)` traversal example; UNION for cycle safety; UNION ALL preferred for cost | same call | VERIFIED |
| 20 | SQLite CTE being row-at-a-time implies explicit per-hop joins for set-based k-hop | inference from 16+18 | **INFERENCE — labelled inline and in UNKNOWNS #8** |
| 21 | N+1 cost is the round-trip; SQLite is in-process, function call, "latency far less" | WebFetch sqlite.org/np1queryprob.html | VERIFIED |
| 22 | "200 or more SQL statement per webpage is not a problem"; <25ms for 50-entry timeline | same call | VERIFIED |
| 23 | libsql per-query overhead | not retrieved | **UNVERIFIED — in UNKNOWNS** |
| 24 | TAO: MySQL persistent storage + graph-aware cache | Read of TAO PDF p.1 (§1) | VERIFIED |
| 25 | TAO: billion reads / millions of writes per second | Read of TAO PDF p.1 (Abstract) | VERIFIED |
| 26 | TAO assoc tables indexed on id1, atype, time; counts in separate table | Read of TAO PDF p.6 (§5.2) | VERIFIED |
| 27 | TAO deliberately not a complete graph query set / "fixed set of queries" | Read of TAO PDF pp.1,2 (Abstract, §3) | VERIFIED |
| 28 | TAO: invalidation can truncate a cached assoc list and discard many edges | Read of TAO PDF p.5 (§4.4) | VERIFIED |
| 29 | WDQS: 16B triples, +1B/yr, single instance can no longer handle it, 1–2 month reload | WebFetch wikidata.org/.../WDQS_graph_split | VERIFIED |
| 30 | RDF stores generally lack index-free adjacency (precision caveat on #29) | Read of Pacaci PDF p.2 (§2.1) | VERIFIED |
| 31 | CSR definition and cache locality | WebFetch arxiv.org/html/1904.08380v1 | VERIFIED |
| 32 | Aspen 1.8–2.3x space, ~1.4x slower vs Ligra+ | same call | VERIFIED |
| 33 | Hyperlink2012 vertex/edge counts | same call | VERIFIED |
| 34 | "CSR cannot be updated / must be rebuilt" | fetch explicitly reported NO such statement | **REFUTED as retrievable-from-this-source; in UNKNOWNS #7** |
| 35 | No retrieved source recommends replacing relational truth with a native graph store | absence over the 12 sources retrieved | **SCOPED ABSENCE — true of my retrieved set only; not a literature-wide claim** |

**Nothing in the report body asserts a claim absent from this table.** Claims 2, 12, 14, 20, 23, 34
were either cut from the body or carry an explicit inline label. Claim 8 is arithmetic on
claim 6. Claim 35 is deliberately scoped to the retrieved set, not to the literature.

**Process note:** no instruction preferring shell tools over built-ins was received this session.
PDFs were retrieved via WebFetch and read with the `Read` tool; no file was read via `sed`/`cat`/`head`.
No repo file was written or modified; the only write is this artifact at the dispatched path.
