# flyta v0.2.0 vs Hylla — graph-algorithm surface comparison

Grounded entirely in files read in this session (paths + line numbers cited).
No claim below is from memory/training data.

## 1. flyta's algo surface (catalog)

All in `crates/flyta-core/src/`.

### 1.1 `algo/csr.rs` — CSR snapshot substrate
- `CsrSnapshot::from_edges`/`build_csr` (csr.rs:98, csr.rs:280): builds an
  **in-memory CSR adjacency** (`Vec<NodeId>` interned to `u32`, `out_off`/
  `out_adj`/`out_w` arrays) from `tg_node`/`tg_edge` by loading the *entire*
  live-edge (or `as_of`) graph into memory in one shot.
- Memory budget is enforced **before** loading: `build_csr` (csr.rs:280-304)
  counts `tg_node`/`tg_edge` rows first, estimates bytes
  (`n*184 + m*44 + 16`), and errors (`FlytaError::InvalidInput`) above
  `CsrOptions::max_graph_mem` (default 1 GiB) — never OOMs.
- Rebuild-on-demand, no incremental invalidation (csr.rs:355-362 doc comment
  admits "Foundation exposes no write counter").
- All §3.2 in-memory algorithms (pagerank, centrality, communities,
  components, PCST, path pruning) run over one shared `CsrSnapshot`.

### 1.2 `algo/pagerank.rs` — PageRank + Personalized PageRank
- Weighted power iteration (`power_iterate`, pagerank.rs:105-146), damping
  default 0.85, `max_iters` 100, L1 tolerance 1e-8, dangling-mass
  redistribution to the teleport vector.
- `personalized_pagerank` (pagerank.rs:67-103) is explicitly framed as "the
  HippoRAG core" (mod.rs:2) — seeded teleport vector normalized from
  `(node, weight)` seeds.
- `Graph::pagerank` (pagerank.rs:153-181) **persists** scores to
  `tg_node.pagerank` inside the same write-connection transaction as the CSR
  snapshot build (comment: "consistent with the graph they were computed on
  (invariant S5)").

### 1.3 `algo/centrality.rs` — Degree / Closeness / Betweenness / Eigenvector / Triangles
- `Centrality::Degree` exact (centrality.rs:102-111).
- `Closeness`/`Betweenness` support **sampled** estimation over a seeded
  deterministic `xorshift64` PRNG (centrality.rs:49-77, 138-214) — Brandes'
  algorithm for betweenness, BFS-mean-distance for closeness; `samples: None`
  runs exact over every source.
- `Eigenvector` via power iteration on the undirected weighted view
  (centrality.rs:216-245), L2-normalized, L∞ tolerance.
- `triangles`/`clustering_coeff` (centrality.rs:249-299): merge-sort-based
  common-neighbor counting on the undirected simple view.

### 1.4 `algo/communities.rs` — Louvain / Leiden / Label Propagation
- **Full hierarchical community detection** in-crate (no mature Rust crate
  exists per the module doc, communities.rs:1-2).
- Louvain local-moving (communities.rs:132-176), a Leiden refinement phase
  (singleton-constrained greedy merge that keeps refined communities
  connected by construction, communities.rs:178-230), and weighted async
  label propagation (communities.rs:242-282, single-level, seeded
  deterministic order).
- Multi-level aggregation (communities.rs:284-381) with a max-levels cap and
  a `modularity()` helper (communities.rs:386-413) exposed for tuning/tests.
- `Graph::communities` (communities.rs:421-477) **persists** the full
  hierarchy into `tg_community`/`tg_community_member` plus leaf
  `tg_node.community_id`, all inside one transaction, replacing prior runs of
  the same algo. `list_communities` (communities.rs:481-551) reads it back
  with members.

### 1.5 `algo/components.rs` — Weak/Strong components
- Weak via union-find with path-halving + union-by-rank (components.rs:22-60,
  89-102).
- Strong via **iterative** (non-recursive, explicit-stack) Tarjan
  (components.rs:106-164) — avoids stack-depth blowup on large graphs.

### 1.6 `algo/pcst.rs` — Prize-Collecting Steiner Tree + PathRAG path pruning
- `pcst_subgraph` (pcst.rs:49-231): greedy G-Retriever-style PCST
  approximation — prized nodes seed trees, components merged greedily by
  `min(prize_a,prize_b)/cost` ratio via direct edges or single-bridge nodes,
  under a budget, using the shared union-find.
- `prune_paths` (pcst.rs:240-294): PathRAG flow-based reliability scoring —
  resource decays multiplicatively along each hop by `decay * w/strength`,
  keeps the top `ceil(keep_ratio * paths)`.
- Both are explicitly framed as literature-algorithm ports (G-Retriever,
  PathRAG) for HippoRAG-style retrieval (pcst.rs:1-4).

### 1.7 `traverse.rs` — navigation operators (not in `algo/` but load-bearing)
- `neighbors`, `khop`, `shortest_path` (unweighted bidirectional BFS +
  weighted Dijkstra), `all_paths` (bounded DFS, per-path cycle check),
  `reachable`, `ego`, `induce` (traverse.rs:116-377).
- **No recursive CTEs** (turso 0.6.1 doesn't support them, traverse.rs:6-8):
  every multi-hop operator is **iterative Rust frontier expansion** with
  batched `WHERE src/dst IN (…)` SQL (`IN_CHUNK = 500`, traverse.rs:31,
  382-434) — graph structure is NOT materialized wholesale like the CSR path;
  it's paged off SQLite per BFS level.
- Hard `MAX_DEPTH = 8` (traverse.rs:25) and `node_budget` (default 10_000,
  traverse.rs:28) enforced on every operator, erroring
  (`is_budget_exceeded`, traverse.rs:40-46) rather than truncating silently
  or OOMing.
- `shortest_path` picks **bidirectional BFS** for the unweighted case
  (traverse.rs:468-506, alternates expansion by smaller frontier, early-exits
  once no undiscovered path can beat the best meeting point) or in-memory
  Dijkstra with a binary heap for the weighted case (traverse.rs:555-614) —
  both still page edges via `expand_frontier`, never loading the whole graph.

### 1.8 `search.rs` — hybrid BM25/vector search + RRF fusion
- Per-corpus (chunk/entity/edge/community) BM25 leg + dense leg (ANN via
  libsql `vector_top_k` when no predicate applies, else exact
  `vector_distance_cos` scan) + a stubbed sparse leg (search.rs:1-18,
  282-394).
- Fusion: RRF (default k=60), WeightedSum (per-leg-max normalized), or None
  (search.rs:96-115, 404-444) — deterministic tie-break by id.
- Explicit ANN-vs-predicate tradeoff documented and enforced: a predicate,
  scope, or `extra_where` (e.g. live-edges-only on `tg_edge`) **disables**
  the ANN plan entirely rather than filtering post-join and silently
  dropping true top-k hits (search.rs:500-514, `dense_leg` search.rs:515-563).

### 1.9 Test coverage — the petgraph-oracle suite
- `tests/oracle_differential.rs` (426 lines) is a **random-graph differential
  harness**: `petgraph` 0.8 (`DiGraph`/`UnGraph`/`dijkstra`/`UnionFind`) as
  the ground truth, run across 21 small + 6 medium + 1 large seeded random
  instances (self-loops, parallel-edge upsert dedup, disconnected blocks,
  alternate-rel edges), on **both storage backends**
  (`common::for_each_backend!`).
- Checks (oracle_differential.rs:189-372): `neighbors` set-equality per
  direction + endpoint pairing; `khop` frontier-set-per-depth vs BFS layers
  (single-seed and multi-seed union); `shortest_path` length + edge
  legitimacy + `reachable` agreement; weak-components partition vs
  `petgraph::unionfind`; triangle counts vs an independent brute-force
  (non-petgraph) counter on n≤30 graphs.
- Three sibling oracle files not opened in full but present:
  `oracle_pagerank.rs` (131 lines), `oracle_budget.rs` (91 lines, presumably
  the node_budget/MAX_DEPTH error-path suite), `oracle_temporal.rs` (174
  lines, the `as_of` bi-temporal filter suite).
- `dev-dependencies`: `petgraph`, `pretty_assertions`, `rand`, `tempfile`
  (flyta-core/Cargo.toml).

## 2. Hylla's equivalents (catalog)

### 2.1 `hylla-search/src/analytics/god_nodes.rs` — degree ranking
- **Exact in-degree/out-degree only** (god_nodes.rs:57-125): drains
  `storage.edges`/`storage.nodes` to completion (cursor-drained, SPEC
  §1.1.22), tallies degree in a `HashMap`, sorts descending with id-asc
  tie-break, truncates to an explicit `limit` reporting `Page::truncated`.
- No PageRank, no eigenvector/closeness/betweenness centrality, no sampling.

### 2.2 `hylla-search/src/analytics/shortest_path.rs`
- Streams **every edge in scope** into an in-memory `petgraph::DiGraph`
  (shortest_path.rs:41-57), then runs `petgraph::algo::astar` with unit cost
  and a zero heuristic (shortest_path.rs:64) — i.e. petgraph is a *runtime
  dependency* here, not just a test oracle.
- No node budget, no depth cap, no bidirectional search, no batched paging —
  the whole scope's edge set is materialized every call.

### 2.3 `hylla-search/src/analytics/stats.rs` — `graph_stats`
- Whole-scope node/edge/kind counts + edge confidence-tier breakdown
  (stats.rs:48-85), drains both streams to completion. No flyta equivalent
  (flyta has no plain aggregate-stats call in the read files).

### 2.4 `hylla-search/src/analytics/community.rs` — `get_community`
- **Not graph-algorithmic community detection.** This reads back
  human/LLM-curated `concept.Concept` nodes plus their `expresses` edges
  (community.rs:1-11, 20-26, 58-89) — a semantic/domain concept-group
  listing, not Louvain/Leiden/label-propagation over graph topology.
- Confirmed by the module doc itself: "This module only reads that shape
  back; it mints nothing" (community.rs:11).

### 2.5 `hylla-search/src/rank.rs` — reranking + token budget
- `tokenize_qualified` + `rerank` (rank.rs:47-100): tie-breaking score
  bonuses (exact match, qualified-segment match, behavior-kind bias) applied
  on top of the storage adapter's own bm25-like score.
- `apply_token_budget` (rank.rs:123-139): explicit-elision character-budget
  cutting (`Budgeted<T>` with an `elided` count) — the SPEC §1.1.22
  discipline applied to result *content size*.
- No RRF/WeightedSum multi-leg fusion; single ranked list in, reranked list
  out.

### 2.6 `hylla-search/src/imports.rs` — import reverse-lookup
- Structural graph-edge lookup (`imports` edge kind) rather than free-text
  match (imports.rs:57-104), with explicit dangling-edge tolerance
  (`StorageError::NodeNotFound` skipped per-edge, imports.rs:72-88) — no
  flyta equivalent found in the read files (flyta's `search.rs` has no
  edge-kind-scoped reverse lookup facet).

### 2.7 `hylla-search/src/vector.rs` / `keyword.rs`
- `vector_search` (vector.rs:27-36): thin wrapper over a **capability-probed**
  `Storage::vector()` — `Option<&dyn VectorIndex>` — failing loudly
  (`SearchError::VectorUnavailable`) rather than a silent no-op.
- `keyword::search` (keyword.rs:38-61): thin projection over
  `Storage::search` — imports-facet dispatch, qualified-identifier
  narrowing, then `rank::rerank`. Explicitly documented as NOT
  reimplementing bm25 ranking or its own paging (keyword.rs:6-10).
- No RRF/WeightedSum fusion across bm25+dense legs in one call — Hylla's
  vector and keyword paths are separate entry points, not fused.

### 2.8 `hylla-debrief/src/group.rs` — `build_graph_group` (bounded BFS)
- Breadth-first walk from seeds via a `GraphSource` trait
  (`outgoing_edges`), stopping at `bound.get()` distinct nodes
  (group.rs:71-118), `truncated: bool` reported explicitly on the boundary.
- Deterministic given a deterministic source; no depth cap, no `Dir`
  parameter (out-edges only), no rel-kind index — filters `edge_kinds` in
  Rust after fetching (group.rs:100-101), i.e. per-node full-outgoing-fetch
  rather than a pre-filtered SQL predicate like flyta's `rels` param
  (traverse.rs:63, 413-417).

### 2.9 `hylla-debrief/src/suggest.rs` — `suggest_next`
- Pure post-processing over a `GraphGroup`'s boundary edges
  (suggest.rs:40-59): `BTreeMap<NodeId, String>` keyed for determinism
  regardless of edge-collection order — no flyta equivalent (flyta has no
  "next-step candidate" surfacing primitive in the read files; PCST/PathRAG
  are the closest analogues but serve retrieval pruning, not
  boundary-suggestion).

### 2.10 `hylla-enrich/src/scc.rs` + `plan.rs` — Tarjan SCC dep-leveling
- `condense` (scc.rs:78-105) wraps `petgraph::algo::tarjan_scc` directly
  (petgraph as a **runtime** dependency again, not oracle-only).
- `compute_levels` (scc.rs:156-187): bottom-up dep-level computation with a
  **typed fail-loud** `LevelError::ResidualCycle` (scc.rs:36-49) rather than
  a panic/infinite loop if the (structurally-guaranteed-DAG) condensation
  were ever fed a non-DAG relation — directly unit-tested with a hand-built
  violation (scc.rs:248-264).
- `EnrichmentPlan::from_graph` (plan.rs:89-124) validates every dependency
  edge endpoint against the known node set up front, erroring
  `PlanError::UnknownDependencyNode` (plan.rs:92-99) rather than silently
  dropping unknown edges (which `condense` alone would do).
- This is a **scheduling/topology primitive**, not a retrieval/ranking
  algorithm — flyta has no direct equivalent (its `components.rs` computes
  strong components but does not level them into a dependency-batch plan).

## 3. Head-to-head table

| Capability | flyta | Hylla | Verdict |
|---|---|---|---|
| Degree/hub ranking | `Centrality::Degree` on CSR (exact, O(E)) | `god_nodes`: exact in/out-degree via full stream drain | **Equivalent** in result; flyta's is index-local (u32) so cheaper per-op once the CSR is built, Hylla's is a one-shot HashMap tally — same asymptotic cost, different memory shape |
| PageRank / PPR | Full weighted power-iteration PageRank + Personalized PageRank (HippoRAG seed), persisted to `tg_node.pagerank` | **None** | **flyta better — Hylla gap.** No PageRank/PPR anywhere in `hylla-search`. If HippoRAG-style seeded retrieval is on Hylla's roadmap this is a real capability hole, not just a nice-to-have |
| Closeness/Betweenness/Eigenvector centrality | Sampled (seeded xorshift64) Brandes/BFS + eigenvector power iteration | **None** | **flyta better — Hylla gap** |
| Community detection (topology) | Louvain + Leiden (with refinement) + label-prop, hierarchical, persisted with parent/child levels | **None** — Hylla's `community.rs` is a semantic concept-group *reader*, not a detector | **flyta better — Hylla gap.** This is the sharpest finding: Hylla has no algorithmic community/clustering detection at all; its "community" concept is unrelated (curated concept nodes) |
| Weak/strong components | Union-find (path-halving+rank) / iterative Tarjan | **None** as a standalone op (Tarjan SCC exists only inside `hylla-enrich` for dep-leveling, not exposed as a general components query) | **flyta better** for general-purpose component queries; Hylla's Tarjan usage is scoped narrowly to enrichment scheduling |
| PCST / PathRAG pruning | Both implemented, budget/decay-parameterized | **None** | **flyta better — Hylla gap** (relevant to retrieval-quality work if Hylla's debrief ever needs budget-constrained subgraph selection beyond bounded-BFS) |
| khop / shortest_path / all_paths / reachable / ego / induce | Full navigation-operator suite, **iterative frontier BFS over batched SQL** (never materializes the whole scope), hard `MAX_DEPTH=8` + `node_budget` (default 10k) enforced per-operator with a typed budget error, bidirectional BFS for unweighted shortest_path, Dijkstra for weighted | `shortest_path`: materializes **every edge in scope** into an in-memory `petgraph::DiGraph` per call, no budget, no depth cap, unidirectional A* with zero heuristic (≡ BFS but full-graph-loaded first). `build_graph_group`: bounded BFS with an explicit `bound`/`truncated`, but no depth cap and no direction param (out-edges only), edge-kind filtering done client-side after full per-node fetch rather than pushed into the query | **flyta clearly better on scale behavior + no-silent-caps discipline for navigation.** Hylla's `shortest_path` (analytics/shortest_path.rs:41-57) is the single worst-scaling primitive in this comparison: full-scope materialization defeats Hylla's own SPEC §1.1.22 "no silent caps" spirit by having *no cap at all* — a scope with 10M edges is loaded wholesale into a runtime `DiGraph` every single call, no batching, no bound. This is the #1 item to flag internally to the Hylla team (not flyta), and also the #1 item where **flyta's design (batched frontier + node_budget + typed budget-exceeded error) is the pattern Hylla should adopt**, even though flyta itself doesn't need to change |
| khop-equivalent (`build_graph_group`) | `khop`: batched multi-seed BFS, hard MAX_DEPTH, budget-checked at every insert | `build_graph_group`: budget-checked (`visited.len() >= bound_n`) but **no depth cap** — a bound of e.g. 100k with a shallow-but-wide seed set could still walk arbitrarily many hops before hitting the node bound; also single-direction (`outgoing_edges` only, no `Dir::Both`/`In`) | **flyta better** on the depth-cap dimension; Hylla's `bound`+`truncated` reporting contract (group.rs:56-62) is *equally rigorous* on the "report don't silently stop" dimension — this one is a genuine tie on discipline, flyta ahead on feature completeness (direction + depth) |
| Search fusion (BM25+dense+sparse, RRF/WeightedSum) | Full multi-corpus (chunk/entity/edge/community), 3-leg pluggable fusion, deterministic tie-break, ANN-vs-predicate correctness guard (search.rs:500-514) | Separate `keyword::search` (bm25-only, thin projection) and `vector::vector_search` (capability-probed dense-only) — **no fusion**, caller must combine legs itself | **flyta better — Hylla gap.** No RRF/WeightedSum equivalent found anywhere in `hylla-search` |
| SCC / dependency leveling | `components.rs::strong_components` — general iterative Tarjan, exposed as a `Graph::components(Strong)` query | `hylla-enrich/src/scc.rs` — Tarjan SCC **plus** a `compute_levels` bottom-up dep-level pass with a typed `LevelError::ResidualCycle` fail-loud path, purpose-built for enrichment scheduling | **Hylla better here — flyta should adopt.** flyta's `strong_components` returns raw SCC membership only; it has no dep-level/topological-batch primitive on top. Hylla's `scc.rs`+`plan.rs` (scc.rs:146-187, plan.rs:89-124) is a genuinely more complete SCC-condensation-to-DAG-levels pipeline with a defensive fail-loud invariant check that flyta's own `components.rs` doesn't have an analogue for. **Recommend flyta add a `Condensation`-with-levels helper on top of `strong_components`, reusing the SCC output it already computes** |
| No-silent-caps / explicit truncation discipline | `is_budget_exceeded` typed error + `MAX_DEPTH`/`node_budget` on every nav op; CSR snapshot memory-estimated *before* allocation and errors rather than OOMs (csr.rs:290-304) | `Page::truncated`+`next_cursor` (god_nodes.rs:117-124), `GraphGroup::truncated` (group.rs:112-117), `Budgeted<T>.elided` (rank.rs:106-113) — three independently-designed but philosophically identical "truncation is always reported" shapes | **Equivalent as a design principle**, though flyta's pre-allocation memory *estimate-then-error* on the CSR snapshot (csr.rs:296-304) is a technique Hylla's god_nodes/shortest_path do NOT have (Hylla's `shortest_path.rs` is the one place that violates its own house style — see above) — **worth flagging back to Hylla as a self-fix, not a flyta ask** |
| Correctness rigor | `petgraph`-oracle differential harness across 21+6+1 seeded random instances on **both backends**, covering neighbors/khop/shortest_path/reachable/weak-components/triangles, plus 3 more oracle files (pagerank/budget/temporal) — ~822 lines of oracle tests total | Per-module hand-built fixture tests (god_nodes, shortest_path, stats, community — each ~2-4 focused `#[tokio::test]`s with real `TursoStorage::open_in_memory()`, no mocks) — real-storage integration style but **no differential/property-based oracle** comparing against an independent reference implementation | **flyta clearly better on correctness rigor for the algorithms it has.** Hylla's tests are real-integration (matches the workspace's own no-mocks rule) but only assert specific hand-picked scenarios, not property-equivalence against ground truth across many random graph shapes. If/when Hylla adds real graph-algorithmic (not just stream-tally) analytics, **adopt flyta's random-seeded differential-vs-petgraph pattern** |
| Read/scale-safety pattern for graph reads | Two-tier: SQL-paged iterative frontier (traverse.rs) for exact/bounded nav ops vs full in-memory CSR (csr.rs) for iterative numerical algorithms that need repeated full-graph passes (pagerank/centrality/communities) — a deliberate split justified by algorithm shape | Single-tier: `hylla_storage::Storage::edges`/`nodes` **cursor-drained streams** (futures::Stream) for everything, including `shortest_path`'s full materialization | **flyta's two-tier split is the more mature architecture** — it reserves full materialization for algorithms that genuinely need repeated whole-graph passes (power iteration) and keeps single-shot nav queries paged. Hylla's `shortest_path` used the "materialize everything" pattern for a nav op that flyta deliberately keeps paged — this is the same root gap as the shortest_path row above, restated architecturally |

## 4. Concrete recommendation lists

### 4a. Hylla should adopt from flyta
1. **PageRank + Personalized PageRank** (pagerank.rs) — no equivalent exists;
   directly useful for `god_nodes`-style hub ranking beyond raw degree, and
   PPR is the natural seed-expansion primitive for `hylla-debrief`'s
   graph-pull if it ever wants relevance-weighted (not just BFS-bounded)
   expansion.
2. **Community/cluster detection over topology** (Louvain/Leiden/label-prop,
   communities.rs) — Hylla's `community.rs` only reads back
   already-curated concept groups; there is no automatic structural
   clustering. This is the single largest capability gap found.
3. **Bounded, batched frontier expansion with a hard depth cap AND node
   budget** for `hylla-search::analytics::shortest_path` — replace the
   "load every edge in scope into `petgraph::DiGraph`" approach
   (shortest_path.rs:41-57) with flyta's pattern (`traverse.rs`'s
   `expand_frontier` batched `IN`-query BFS levels, `MAX_DEPTH`,
   `node_budget`, typed `is_budget_exceeded`). This is the most concrete,
   scoped, low-risk-highest-value adoption on the list.
4. **Pre-allocation memory estimation before a full-graph load**, per
   `build_csr`'s row-count-then-byte-estimate-then-error pattern
   (csr.rs:280-304) — apply to any future Hylla path that materializes a
   whole scope in memory.
5. **RRF/WeightedSum multi-leg search fusion** (search.rs Fusion enum) — a
   single fused hybrid-search entry point across bm25+dense (+ future
   sparse) rather than two separate thin wrappers the caller must combine.
6. **Sampled centrality estimation** (seeded deterministic xorshift64,
   centrality.rs:49-77) as the pattern for scaling betweenness/closeness to
   large corpora if/when Hylla adds them, rather than an always-exact
   (and thus non-scaling) implementation.
7. **petgraph-oracle differential testing methodology** — for any Hylla
   graph-algorithm module doing more than a stream tally, adopt the
   seeded-random-graph-vs-independent-reference-implementation pattern
   (oracle_differential.rs) rather than relying solely on hand-picked
   fixture scenarios.

### 4b. flyta should adopt from Hylla (concrete, file+line, for the flyta team)
1. **SCC → dependency-level condensation on top of `strong_components`**
   (`hylla-enrich/src/scc.rs:107-187` `Condensation::compute_levels` +
   `hylla-enrich/src/plan.rs:89-124` `EnrichmentPlan::from_graph`). flyta's
   `components.rs::strong_components` (components.rs:106-164) returns raw
   SCC membership only — no bottom-up level numbering, no
   "which components does component X depend on" query. Hylla's version adds
   exactly that on top of the identical Tarjan primitive, with a defensive
   **typed fail-loud error** (`LevelError::ResidualCycle`, scc.rs:36-49) for
   the "should be structurally impossible but check anyway" case — a design
   pattern flyta's own error-handling style (typed `FlytaError` variants
   everywhere else) would be consistent with adding. Design reason: any
   consumer needing "process the graph bottom-up, batching cycles together"
   (dependency/build/task graphs, not just Hylla's enrichment scheduler) is a
   generically useful capability that belongs next to
   `strong_components`, not something every caller should re-derive.
2. **Explicit not-a-silent-noop budget-cut reporting shape**
   (`Budgeted<T>` in `hylla-search/src/rank.rs:106-113`, and
   `Page::truncated`+`next_cursor` used throughout) as a reusable pattern for
   flyta's own `top_k`/`fetch` truncations in `search.rs` — flyta's
   `SearchRequest::top_k` (search.rs:139) already caps results
   (`hits.truncate(req.top_k)`, search.rs:392) but the returned `ScoredHit`
   list carries no truncation-occurred signal analogous to Hylla's
   `Page::truncated`/`Budgeted::elided` — a caller cannot tell "there were
   more than top_k hits" from "top_k happened to be exactly the total hit
   count." This is a one-field addition (`total_candidates: Option<usize>`
   or similar) consistent with flyta's own `is_budget_exceeded` /
   `BUDGET_EXCEEDED_PREFIX` discipline elsewhere.
3. (Minor, structural not algorithmic) Hylla's `imports.rs` reverse-lookup
   facet — a first-class "find every node with an edge of kind K pointing at
   a named target" query distinct from free-text search — has no
   `search.rs` analogue in flyta; flyta's `SearchTargets`/`filter` (raw SQL
   predicate string, search.rs:129-130) could express the same query but
   only via caller-trusted raw SQL, not a typed helper. Lower priority than
   items 1-2 since it's a convenience wrapper, not a missing capability.

### 4c. Roughly equivalent (no action either direction)
- Basic degree ranking (god_nodes vs `Centrality::Degree`) — same
  correctness, different but equally valid memory shape (stream-tally vs
  CSR array).
- The "truncation/budget must always be reported explicitly, never a silent
  cap" *principle* — both codebases independently converged on it
  (`Page::truncated`/`GraphGroup::truncated`/`Budgeted::elided` in Hylla vs
  `is_budget_exceeded`/`CsrOptions::max_graph_mem` in flyta); only the
  concrete search-result-truncation *gap* noted in 4b.2 is asymmetric.
- `hylla-debrief::build_graph_group`'s bound+truncated contract vs
  flyta's `khop`'s node_budget+depth-cap contract — same discipline, flyta
  ahead only on the depth-cap feature specifically (noted in the table).

## 5. Explicit UNKNOWNs

- `tests/oracle_pagerank.rs`, `oracle_budget.rs`, `oracle_temporal.rs`
  contents were **not opened in full** (only line-counted via `wc -l`); their
  precise oracle-check methodology beyond what the differential-test doc
  comment (traverse.rs / oracle_differential.rs headers) describes is
  UNKNOWN. Do not attribute specific claims to their bodies beyond "each is
  ~90-175 lines and named for pagerank/budget/temporal coverage per the SPEC
  §6.1 differential-harness framing in oracle_differential.rs's own header."
- Did not run `cargo test`/`cargo build` in either tree in this session (task
  scope was read-only comparison); all behavior claims are from source
  reading, not execution.
- Hylla's `hylla-search/src/lib.rs` and `hylla-storage`'s own search/vector
  adapter internals (e.g. whether `Storage::search` itself does any fusion
  server-side) were not read — the "no fusion" claim for Hylla is scoped to
  what `hylla-search`'s crate-level code does, not necessarily every storage
  adapter's internal SQL.
