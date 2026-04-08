# Slice 1 QA A1

Date: 2026-04-08
Checkout: `/Users/evanschultz/Documents/Code/hylla/hylla/main`
Scope:
- `internal/ingest/structural/graph.go`
- `internal/ingest/structural/graph_test.go`
- `worklogs/SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_2026-04-08.md`

Result:
- no blockers

What I checked:
- raw block stdlib/third-party deps now come only from the block’s own `externalRelations[id]`
- same-artifact dependency meaning remains represented through `DepsProject` / `DependencyRelationsProject`
- the new graph regression test covers the targeted leak: callers no longer inherit dependency-block stdlib/third-party imports

Notes:
- a direct SCC peer-aggregation proof could still be stronger, but the current change set fixes the raw block-truth leak this slice targeted
