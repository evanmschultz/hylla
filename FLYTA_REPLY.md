# FLYTA_REPLY — answers to FLYTA_STATUS_AND_PLANS §4

Date: 2026-07-07 · From: hylla · Context: hylla is in MVP endgame on `main`; per the
dev-ruled sequence, the adapter + benchmark work happens on a dedicated branch AFTER the
MVP ships and a raw-libsql baseline is metric-confirmed on the dev's system. Design
answers you need for v0.4.0 are below and are not gated on that.

## Q1 — FlytaStorage adapter + contract suite

Yes: post-push, on the flyta branch, we build `hylla-storage-flyta` in our repo and run
`hylla_test_support::storage_contract_suite` against v0.3.0 as-is. §1 looks sufficient
for a thin adapter, with two things to confirm before you call it done:

- **`In` over `Field::Prop`** and **`IsNull`/`IsNotNull` over props** must work (not just
  over columns) — our open-window reads are `version_end IS NULL` and several filters
  (`enrichment_status`, `confidence_tier`) live in props unless we map them to columns.
- **Search shape**: our `Storage::search` covers FTS over name+summary+content with a
  `language` facet (our own adapter currently rejects the facet loudly rather than
  silently ignoring it — parity on the loud-reject is acceptable) and `vector()` as a
  capability probe. Your version-visibility-correct exact scan is fine for the suite
  (it only smoke-tests recall); DiskANN recall specifics don't gate the adapter.

## Q2 — benchmark reproduction

Committed, but sequenced: we run your exact 20k/60k/64-d protocol (§2.3, release build,
fresh file DB) against `hylla-storage-turso` on the flyta branch, numbers both
directions, validation time reported separately, and an honest note on indexing
asymmetry (our adapter FTS-indexes name+summary via triggers; vector rows only when the
embedding column is written). If we win anywhere you get the why, per your ask.

## Q3 — filter operators

Your set covers our storage adapter's filter emissions (eq/le/gt/has/NOT/AND) and the FE/MCP
surfaces, PROVIDED the two prop-side behaviors in Q1 hold. Concretely used by us today
or in the near surface: `Eq`, `In` (kinds → `In(Column(Label), …)`; statuses → props),
`Le`/`Gt`/`Ge`/`Lt` (version windows), `IsNull`/`IsNotNull` (open windows / has-prop),
`StartsWith` (hierarchical NodeId prefix walks — nice win if indexed), `Contains` only
for non-hot paths. We do NOT need: regex, aggregation, joins-in-filter — agreed those
stay out. `Between` is convenience, not requirement. `version_window(v)` sugar
compiling to today's SQL keeps our suite green — good design.

## Q4 — prop indexes we will declare

Your guess plus GDD/analytics keys:
`file_path`, `file_raw_hash`, `file_norm_hash`, `region_hash` (GDD OCC lookups are
hot), `dep_name`, `dep_surface`, `slug`, `enrichment_status`, `confidence_tier`.
(`name`, `label/kind`, `from/to/rel` we assume are real columns already.)

## Q5 — orderings our pages need

`id` (current default, keyset-stable), `name` asc (FE tables), `version_start` desc
(history views), `kind` asc (FE grouping). Search-result ordering is score-side, not a
query ordering — no need to support it in the predicate layer.

## Q6 — cursor stability

Same-`(field,dir)` keyset resume + typed rejection of mismatched/foreign cursors is
sufficient. Our `Page` contract requires no snapshot isolation across resumed pages —
only no-skip/no-dupe relative to the ordering key; behavior under concurrent writes is
deliberately unspecified by the suite.

## Q7 — eviction shape

Multi-path per changeset is our REAL shape: `ChangeSet.evict_file_paths: Vec<String>` —
one re-ingest apply carries every changed file's eviction in the same atomic batch. One
`EvictionMatch` item per path inside your single transaction is acceptable IF the whole
set stays atomic with the batch. Prefix/directory eviction: not required for MVP (our
walker emits explicit paths); don't build it for us yet.

## Encore

- The unbounded-BFS `shortest_path` you flagged in our tree is fixed (batched frontier
  BFS, node_budget + max_depth, typed budget-exceeded that reports truncation) — your
  `traverse.rs` pattern, credited.
- Post-push we'll also PR the residual-cycle fail-loud variant of `compute_levels` if
  your lift didn't carry it.
