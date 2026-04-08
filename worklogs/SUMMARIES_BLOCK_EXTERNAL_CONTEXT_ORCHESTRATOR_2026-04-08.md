# Summaries Block External Context Orchestrator

Date: 2026-04-08
Checkout: `/Users/evanschultz/Documents/Code/hylla/hylla/main`
Source of truth: `worklogs/SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_2026-04-08.md`

## Scope

Reopened follow-up to:
- stop block-level stdlib/third-party summary context from expanding through dependency blocks
- drop package/project dependency summaries from container prompts
- keep the exact node checklist for the next structural-only user validation pass

## Changed Files

- `internal/ingest/structural/graph.go`
- `internal/ingest/structural/graph_test.go`
- `internal/ingest/structural/summary_context.go`
- `internal/ingest/structural/summary_context_test.go`
- `internal/ingest/structural/materialize_test.go`
- `internal/ingest/enrichment/service.go`
- `internal/ingest/enrichment/prompt_test.go`
- `internal/ingest/enrichment/service_unit_test.go`
- `internal/adapters/storage/dgraph/roundtrip_edges_integration_test.go`
- `internal/adapters/storage/dgraph/roundtrip_integration_test.go`
- `internal/adapters/storage/dgraph/roundtrip_test.go`

## Local Verification

Passed locally:
- `mage checkPkg ./internal/ingest/structural`
- `mage checkPkg ./internal/ingest/enrichment`
- `mage checkPkg ./internal/adapters/storage/dgraph`

## QA Plan

Slice QA:
- A1 / A2: raw block external dependency truth
- B1 / B2: structural selected summary context policy
- C1 / C2: container prompt policy cleanup

Final QA:
- FINAL1
- FINAL2

## QA Outcome

All planned QA passes completed with no blocking findings:
- `SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_QA_A1_2026-04-08.md`
- `SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_QA_A2_2026-04-08.md`
- `SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_QA_B1_2026-04-08.md`
- `SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_QA_B2_2026-04-08.md`
- `SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_QA_C1_2026-04-08.md`
- `SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_QA_C2_2026-04-08.md`
- `SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_QA_FINAL1_2026-04-08.md`
- `SUMMARIES_BLOCK_EXTERNAL_CONTEXT_LEAK_FIX_QA_FINAL2_2026-04-08.md`

## Pending Before Push

- commit
- push
- hand off to user for DB clear + structural rerun + live node checklist
