# Open threads — 2026-09-12

State that lives in the conversation rather than in a record. Records, `docs/evidence/RESEARCH_*.md`,
`DEFERRED.md` and git hold the rest. This file exists so a supervisor rebuild does not lose the
discussion; it is NOT a status index and goes stale the moment work resumes — re-derive from
`advance.py` and `check_nodes.py`.

## Rulings the developer made this session, all recorded

1. **DEV-RULING-CONCEPT-SUMMARY** — the always-embedded-summary clause COVERS concept nodes BY
   PROVENANCE, not by struct field. `crates/hylla-concept/src/mint.rs:147` stores the summary in
   `content` with `enrichment: None`; those bytes are still a summary.
2. **DEV-RULING-CODE-NO-SUMMARY** — THREE declared ingest modes: structural; enrichment (embeddings,
   no summaries); full. The embedding target follows WHAT THE INGESTION CALL DEMANDS. A broken
   invariant fails loudly; a capability mismatch under an explicit declaration is the declaration
   working. **OWED: DL-319's "CODE embeds its SUMMARY, never its raw content" must be scoped to FULL
   mode or it contradicts this ruling.**
3. **DEV-RULING-SURFACE-KIND** — the skiplist becomes a USER DECLARATION (it is three compiled
   `const &[&str]` at `crates/hylla-ingest/src/skiplist.rs:17,37,53` with no override — a DL-196/197
   violation). For the Hylla repo and contributors: **SKIP LOCKFILES**, re-evaluation triggered if a
   vulnerability scanner lands in `.github/`.
4. **Cascade 45 cross-cascade seam** — MERGE ORDER: 45 waits for cascade 38's `DG-2d`.
5. **Cascade 45 `acceptance[1]`** — re-scope the clause to bind FORWARD and record the historical
   breach, plus fix the process so it cannot recur (this supervisor).

All three DEV-RULINGs were pushed into all 77 nodes carrying them, not just filed once.

## Developer positions that are not yet ratified rulings

- **Graph logic is MEANT to be baked into Hylla, not user-declared.** HYLLA §1 scopes
  HARDCODES-NOTHING to workflow/fusion/review/hook/isolation/taxonomy — it never says edge semantics.
  An open `relation_kind` verb vocabulary lets two ingests mint different verbs for the same relation
  with nothing reconciling them. **OWED: a proposal to close the edge vocabulary.**
- **Nebula is not settled.** Requirements stated: trillions of nodes, concept mapping, sharding,
  fast lookup, and vector + keyword + graph nav ALL non-negotiable. A multi-system answer is
  acceptable if it does not duplicate storage.

## Research landed, all committed under `docs/evidence/`

- `RESEARCH_ORG_DB.md` — **Dgraph is the only candidate clearing all five hard requirements plus the
  licence bar** (Apache-2.0 verified from LICENSE.txt; native HNSW; native fulltext; DQL multi-hop;
  predicate sharding). Caveat from its own docs: shard key is the PREDICATE, so each hop is a
  distributed join. Licence rejects, all from repo bytes: ArangoDB BSL, Memgraph BSL+proprietary,
  FalkorDB SSPL, SurrealDB BSL, Neo4j GPL-3.0, TigerGraph proprietary, Weaviate dual. KuzuDB was the
  closest feature match and was ARCHIVED 2025-10-10. Postgres+AGE+pgvector fails sharding (AGE's own
  FAQ) and Citus is AGPL.
- `RESEARCH_TRILLION_SCALE.md` — every published 10^11 system buys scale by RESTRICTING the query
  surface, and the operators say so. ByteGraph: 1-hop 10^8 QPS vs 3-5 hop 10^4 QPS. Unicorn truncates
  at ~5000, losing correct answers. Precomputing hop 2 cost 484GB → 178TB. **No primary claims fast
  arbitrary k-hop at trillion-edge scale, and none does vector+FTS+graph in ONE store** — Meta runs
  TAO, Unicorn and Giraph over one graph.
- `RESEARCH_GRAPH_SCALING.md` — the axis is QUERY SHAPE, not data model. 2-hop at 217M edges:
  Postgres 46ms vs Neo4j 579ms. Shortest path: Neo4j 16ms vs Postgres 3648ms. SQLite's own docs kill
  the N+1 premise for embedded. GRainDB shows index-free adjacency is a PHYSICAL LAYOUT (22.5×
  median inside DuckDB). All published hybrids keep the row store as truth.
- `RESEARCH_GRAPHRAG_EDGES.md` — **no surveyed system anchors an extracted edge to a verifiable
  source span.** Only sourceable quality numbers: Text2KGBench P 0.32-0.38, R 0.23-0.34,
  hallucination 0.07-0.38.
- `RESEARCH_INFRA_EDGES.md` / `RESEARCH_DOC_EDGES.md` — Dockerfile stage edges, Actions `needs:`/
  `uses: ./`, Markdown reference links, EPUB spine/toc and Crossref DOI are all DETERMINISTIC.
  GROBID is statistical (.87/.90 F1), so PDF citation extraction is inferred, not structural.
  CommonMark headings are leaf blocks — section containment is convention, not spec.

## Measured defects found this session, none yet fixed in code

- **Traversal shape.** `EdgeQuery.from` is a single `Option<NodeId>`, so a frontier expansion is
  INEXPRESSIBLE and every caller loops. `shortest_path` issues one query per frontier node,
  sequentially, plus a full-scope `node_ids` drain per call. Zero `WITH RECURSIVE` in the repo. The
  storage trait has no traversal concept — grep for `traversal` in the port returns nothing.
- **`graph_nav` has no visited set.** `crates/hylla-mcp/src/tools/link.rs:199-235` pushes
  `edge.to` unconditionally; the dedup `HashSet` is applied to the FINISHED walk. Combinatorial
  re-expansion on cyclic graphs, today.
- **Three ranking paths bypass the blend**: MCP `hylla_search` vector mode, `hylla_search::vector_search`,
  and `analytics::god_nodes`. The trust/confidence term of the §14.4 formula is implemented NOWHERE
  (`rank.rs:207-212` documents the omission). No test enumerates ranking entry points.
- **`graph_head`'s "Cheap O(1)"** contract is false — two `COUNT(*)` index scans proportional to open
  rows.
- **The "Nebula seam guard" is prose only** — zero occurrences of `nebula` in `crates/hylla-storage/src/`.
  `hylla-cli/src/cmd/common.rs:420` calls concrete-adapter `configure_embedding_dim` in production
  because the port has no equivalent.
- **Admission preflight** — `crates/hylla-ingest/src/pipeline.rs:841-851` validates vector
  availability/dimension BEFORE the admission boundary at `:1135-1159`, so an explicitly declared
  StructuralOnly ingest fails because an inactive runtime is attached. Being superseded as
  `CE-M-RUNTIME-ADMISSION-v2-v3`.

Good news from the same survey: vector search PRE-filters correctly (widens ANN `k` to all rows, with
a regression test at `vector.rs:2158`); FTS pre-filters, escapes safely, and has full temporal
support; embedding retirement is correctly ordered after node legs on every committed-band path.

## Cascade state

- **45 workflow-autonomy** — 0 problems. Seal PROOF lens passed round 2 (0 BLOCKING, 0 MAJOR).
  Seal FALSIFICATION refuted on two: the historical DL-212 breach (`WA-0` dispatched 2026-09-10,
  plan-QA landed 2026-09-12) and the active seam deferral owned by cascade 38's pending `DG-2d`.
- **49 pin-freshness** — 0 problems. PF-S closure at **15/17**; `WHY-JSON-LOCK` and
  `INDEPENDENT-REVIEW` fail closed.
- **50 chunk-embed** — 542 records, 4 problems. Root cause of the 43 stuck plans: **the decomposition
  cut observables BEFORE their producers** (`VectorPurpose`, `RequestedIngestMode`, `Node.coverage`
  do not exist in source). B1/B2/B3 producer contracts release ~35 of 43; B1 landed as
  `CE-V-REP-STORAGE-PERSIST-DISK`. A ~53-deep serial build spine is a live parallelism defect;
  cutting false edges must not land three builders on `vector.rs` at once.

## Owed

- Close the edge vocabulary (proposal).
- Scope DL-319's code-embeds-summary clause to FULL mode.
- Re-scope cascade 45 `acceptance[1]` forward + record the breach.
- Edge-construction cascade: Tier 1 deterministic parsers first, Tier 3 span-anchored inferred edges.
  Not minted — deliberately held.
