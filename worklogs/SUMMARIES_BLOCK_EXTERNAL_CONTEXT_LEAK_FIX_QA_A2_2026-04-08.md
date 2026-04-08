# Slice 1 QA A2

Date: 2026-04-08
Checkout: `/Users/evanschultz/Documents/Code/hylla/hylla/main`
Scope:
- `internal/ingest/structural/graph.go`
- `internal/ingest/structural/graph_test.go`
- related structural tests
- `worklogs/SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_2026-04-08.md`

Result:
- no blockers

What I checked:
- raw block external deps no longer expand through direct same-project dependency blocks
- the revised graph test name/intent now matches the actual behavior being locked down
- no regression found in how direct project deps themselves are preserved

Notes:
- additional direct graph-layer coverage for mixed own-body plus dependency-body external imports would be nice, but it is not blocking for this slice
