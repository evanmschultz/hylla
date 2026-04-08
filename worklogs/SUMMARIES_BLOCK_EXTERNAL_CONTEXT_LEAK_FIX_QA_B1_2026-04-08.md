# Slice 2 QA B1

Date: 2026-04-08
Checkout: `/Users/evanschultz/Documents/Code/hylla/hylla/main`
Scope:
- `internal/ingest/structural/summary_context.go`
- `internal/ingest/structural/summary_context_test.go`
- `internal/ingest/structural/materialize_test.go`
- `worklogs/SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_2026-04-08.md`

Result:
- no blockers

What I checked:
- block selected external context now comes only from the current block/SCC group body via `buildBlockExternalSummaryContext(group []core.Block)`
- package selected dependency package context is intentionally empty and package merged context is child-only
- project selected context remains child-package-only
- structural logging tests still match the new selected-vs-candidate policy
- lineage/materialization coverage still makes sense because persisted selected-context fields remain definition-relevant and the reopen test still exercises changed selected-context persistence

Notes:
- `internal/ingest/structural/summary_context.go` still has a stale comment mentioning `packageAllowsPackageSummaryContext`, but there is no remaining policy bug behind it
