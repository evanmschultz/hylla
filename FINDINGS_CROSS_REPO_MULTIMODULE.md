# Hylla Cross-Repo and Multi-Module Findings

Start time: 2026-03-18T09:25:00-07:00
Updated: 2026-03-18T09:45:00-07:00
Graph: local
Scope: live fixture audit for source-vs-artifact correctness, cross-repo edges, and multi-module retrieval behavior

## Objective
- Verify that one source repo with multiple Go modules is stored as distinct artifacts.
- Verify that cross-repo dependency edges from `hylla-fixture-go` into `hylla-fixture-go-2` resolve to the correct target artifacts.
- Verify that MCP and graph query surfaces preserve artifact scope instead of flattening sibling modules under one source repo.
- Record current confirmed defects and open questions from the live fixture ingest.

## Audit Scope Matrix

| Source Repo | Artifact ID | Expected Artifact Ref | Branch | Audited Fixture SHA | Check Types |
| --- | --- | --- | --- | --- | --- |
| `github.com/evanmschultz/hylla-fixture-go` | `github.com/evanmschultz/hylla-fixture-go` | `github.com/evanmschultz/hylla-fixture-go@main` | `main` | `59b378f601b28b27f145f4fadb323a081546f5db` | expected source topology confirmed; cross-repo DB edges still open |
| `github.com/evanmschultz/hylla-fixture-go-2` | `github.com/evanmschultz/hylla-fixture-go-2` | `github.com/evanmschultz/hylla-fixture-go-2@main` | `main` | `3732561123fa806139bde2ac8361aac4544d9e53` | root storage confirmed; live vector failure captured |
| `github.com/evanmschultz/hylla-fixture-go-2` | `github.com/evanmschultz/hylla-fixture-go-2/codec` | `github.com/evanmschultz/hylla-fixture-go-2/codec@main` | `main` | `3732561123fa806139bde2ac8361aac4544d9e53` | expected source topology confirmed; storage flattening confirmed |
| `github.com/evanmschultz/hylla-fixture-go-2` | `github.com/evanmschultz/hylla-fixture-go-2/x/clock` | `github.com/evanmschultz/hylla-fixture-go-2/x/clock@main` | `main` | `3732561123fa806139bde2ac8361aac4544d9e53` | expected source topology confirmed; storage flattening confirmed |

## Fixture Provenance
- `hylla-fixture-go` clone head: `59b378f601b28b27f145f4fadb323a081546f5db`
- `hylla-fixture-go-2` clone head: `3732561123fa806139bde2ac8361aac4544d9e53`
- `hylla-fixture-go-2` is a single source repo with one workspace and three modules:
  - root module: [.test-fixtures/hylla-fixture-go-2/go.mod](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go-2/go.mod:1)
  - nested module: [.test-fixtures/hylla-fixture-go-2/codec/go.mod](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go-2/codec/go.mod:1)
  - multi-segment nested module: [.test-fixtures/hylla-fixture-go-2/x/clock/go.mod](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go-2/x/clock/go.mod:1)
  - workspace: [.test-fixtures/hylla-fixture-go-2/go.work](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go-2/go.work:1)
- `hylla-fixture-go` is the consumer artifact and imports all three provider packages in [remote.go](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go/pkg/remote/remote.go:7).

## Verified Automation Coverage
Already covered by tests and recipes:
- module-aware fixture discovery and path lookup in [fixture_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/testutil/fixture_test.go)
- deterministic cross-repo / multi-graph artifact verification in [mcp_multigraph_integration_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/cli/mcp_multigraph_integration_test.go)
- live MCP enrichment for root, nested, and multi-segment nested modules in [mcp_live_enrichment_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/cli/mcp_live_enrichment_test.go)
- fixture layout/test lanes in [magefile.go](/Users/evanschultz/Documents/Code/hylla/hylla/main/magefiles/magefile.go) and [TEST_FIXTURES.md](/Users/evanschultz/Documents/Code/hylla/hylla/docs/TEST_FIXTURES.md)

This findings document exists because green deterministic coverage is not enough by itself. Live DB and live MCP behavior still need direct audit.

Primary evidence artifact:
- [2026-03-18-cross-repo-audit-evidence.md](/Users/evanschultz/Documents/Code/hylla/hylla/worklogs/2026-03-18-cross-repo-audit-evidence.md)

## Verification Requirements
For this fixture family to be considered correct, all of the following must hold:
1. `source_id` is shared across all three `hylla-fixture-go-2` artifacts.
2. `artifact_id` is distinct for root, `codec`, and `x/clock`.
3. `artifact_ref` is correctly branch-scoped for each artifact and is surfaced correctly by MCP/search payloads.
4. `hylla-fixture-go` packages that import `hylla-fixture-go-2` packages point at the correct target package/block IDs and not a root-flattened sibling artifact.
5. keyword/vector/summary retrieval for one artifact remains artifact-scoped and does not bleed across sibling artifacts from the same source repo.
6. graph navigation and refs preserve artifact identity on returned nodes.

## Expected Cross-Repo / Multi-Module Cases

### Consumer Artifact Expectations
Consumer module root:
- [go.mod](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go/go.mod:1)

Expected consumer package IDs:
- `github.com/evanmschultz/hylla-fixture-go/pkg`
- `github.com/evanmschultz/hylla-fixture-go/pkg/alpha`
- `github.com/evanmschultz/hylla-fixture-go/pkg/alpha/nested`
- `github.com/evanmschultz/hylla-fixture-go/pkg/beta`
- `github.com/evanmschultz/hylla-fixture-go/pkg/remote`

Expected cross-repo imports in the consumer:
- root provider package: `github.com/evanmschultz/hylla-fixture-go-2/pkg/ping`
- nested provider package: `github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label`
- multi-segment nested provider package: `github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen`
- source: [remote.go](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go/pkg/remote/remote.go:7)

Representative consumer blocks that should carry or imply those deps:
- `github.com/evanmschultz/hylla-fixture-go/pkg/remote/RemotePing`
- `github.com/evanmschultz/hylla-fixture-go/pkg/remote/RemoteCodecLabel`
- `github.com/evanmschultz/hylla-fixture-go/pkg/remote/RemoteClockLabel`
- `github.com/evanmschultz/hylla-fixture-go/pkg/remote/RemoteAllSignals`
- source: [remote.go](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go/pkg/remote/remote.go:12)

### Provider Artifact Expectations
Expected provider package IDs:
- `github.com/evanmschultz/hylla-fixture-go-2/pkg/ping`
- `github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label`
- `github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen`
- deterministic test reference: [mcp_multigraph_integration_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/cli/mcp_multigraph_integration_test.go:293)

Expected sentinel block IDs:
- `github.com/evanmschultz/hylla-fixture-go-2/pkg/ping/Sentinel`
- `github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label/Sentinel`
- `github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen/Sentinel`
- live test references:
  - root: [mcp_live_enrichment_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/cli/mcp_live_enrichment_test.go:46)
  - codec: [mcp_live_enrichment_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/cli/mcp_live_enrichment_test.go:107)
  - x/clock: [mcp_live_enrichment_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/cli/mcp_live_enrichment_test.go:150)

## Confirmed Evidence

Confirmed by cloned source:
- fixture topology and expected module identities from the cloned fixture repos
- consumer cross-repo imports from [remote.go](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go/pkg/remote/remote.go:7)

Confirmed by raw DQL evidence:
- root sentinel stored under the root artifact
- `codec` sentinel stored under the root artifact instead of the nested `codec` artifact
- `x/clock` sentinel stored under the root artifact instead of the nested `x/clock` artifact
- `project:.../codec` and `project:.../x/clock` stored under the root artifact

Confirmed by attached live test transcript:
- the root-module vector test returned sibling-module sentinels instead of the expected root sentinel

Open / not yet fully evidenced in this file:
- cross-repo dependency edges from consumer `pkg/remote`
- refs/nav artifact preservation
- duplicate-row and snapshot-ledger analysis

## Raw DB Evidence

Exact query text and raw result payloads are captured in:
- [2026-03-18-cross-repo-audit-evidence.md](/Users/evanschultz/Documents/Code/hylla/hylla/worklogs/2026-03-18-cross-repo-audit-evidence.md)

### Root provider sentinel is stored under the expected root artifact
DQL result for `github.com/evanmschultz/hylla-fixture-go-2/pkg/ping/Sentinel`:
- `source_id = github.com/evanmschultz/hylla-fixture-go-2`
- `artifact_id = github.com/evanmschultz/hylla-fixture-go-2`
- `artifact_ref = github.com/evanmschultz/hylla-fixture-go-2@main`
- `branch = main`
- note: the evidence appendix currently shows two rows for this same sentinel ID under the same artifact identity; uniqueness is not yet established

### Nested provider sentinel is stored under the wrong artifact
DQL result for `github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label/Sentinel`:
- `source_id = github.com/evanmschultz/hylla-fixture-go-2`
- actual `artifact_id = github.com/evanmschultz/hylla-fixture-go-2`
- expected `artifact_id = github.com/evanmschultz/hylla-fixture-go-2/codec`
- actual `artifact_ref = github.com/evanmschultz/hylla-fixture-go-2@main`
- expected `artifact_ref = github.com/evanmschultz/hylla-fixture-go-2/codec@main`

### Multi-segment nested provider sentinel is stored under the wrong artifact
DQL result for `github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen/Sentinel`:
- `source_id = github.com/evanmschultz/hylla-fixture-go-2`
- actual `artifact_id = github.com/evanmschultz/hylla-fixture-go-2`
- expected `artifact_id = github.com/evanmschultz/hylla-fixture-go-2/x/clock`
- actual `artifact_ref = github.com/evanmschultz/hylla-fixture-go-2@main`
- expected `artifact_ref = github.com/evanmschultz/hylla-fixture-go-2/x/clock@main`

### Project-level nodes confirm the same flattening defect
Direct project lookups:
- `project:github.com/evanmschultz/hylla-fixture-go-2/codec`
  - stored `artifact_id = github.com/evanmschultz/hylla-fixture-go-2`
  - stored `artifact_ref = github.com/evanmschultz/hylla-fixture-go-2@main`
- `project:github.com/evanmschultz/hylla-fixture-go-2/x/clock`
  - stored `artifact_id = github.com/evanmschultz/hylla-fixture-go-2`
  - stored `artifact_ref = github.com/evanmschultz/hylla-fixture-go-2@main`

This confirms the nested-module issue is a storage identity defect in the current live graph, not just an MCP presentation quirk.

## Current Findings

### 1. High: nested modules are being flattened into the root artifact in live storage
- Evidence:
  - raw DQL lookups for nested project and sentinel IDs show `codec` and `x/clock` nodes stored with:
    - `artifact_id = github.com/evanmschultz/hylla-fixture-go-2`
    - `artifact_ref = github.com/evanmschultz/hylla-fixture-go-2@main`
  - expected identities are the nested module artifact IDs declared in:
    - [.test-fixtures/hylla-fixture-go-2/codec/go.mod](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go-2/codec/go.mod:1)
    - [.test-fixtures/hylla-fixture-go-2/x/clock/go.mod](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go-2/x/clock/go.mod:1)
- Why this matters:
  - this breaks the new source-vs-artifact model at the storage layer
  - all later search/nav/ref behavior for sibling modules becomes ambiguous or wrong
- Impact:
  - any artifact-scoped query for `codec` or `x/clock` can miss or misclassify results
  - cross-repo dependency verification against the correct nested artifact becomes unreliable

### 2. High: live root-artifact vector retrieval is bleeding across sibling modules
- Evidence:
  - user reran live LLM verification on `2026-03-18`
  - `TestMCP_LiveEmbeddings_VectorSearch` failed in [mcp_live_enrichment_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/cli/mcp_live_enrichment_test.go)
  - expected root result: `github.com/evanmschultz/hylla-fixture-go-2/pkg/ping/Sentinel`
  - actual returned IDs were dominated by sibling-module sentinels:
    - `github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen/SentinelToken`
    - `github.com/evanmschultz/hylla-fixture-go-2/x/clock/pkg/frozen/Sentinel`
    - `github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label/Sentinel`
    - `github.com/evanmschultz/hylla-fixture-go-2/pkg/ping/SentinelToken`
    - `github.com/evanmschultz/hylla-fixture-go-2/codec/pkg/label/SentinelToken`
  - attached transcript: [2026-03-18-cross-repo-audit-evidence.md](/Users/evanschultz/Documents/Code/hylla/hylla/worklogs/2026-03-18-cross-repo-audit-evidence.md)
- Why this matters:
  - this is the exact live retrieval failure the new fixture set is supposed to catch
  - root-artifact vector retrieval is not reliably artifact-scoped in live behavior
- Impact:
  - a developer asking for the root module can receive sibling-module answers from the same source repo
  - this is a correctness issue for RAG/retrieval, not just ranking polish

### 3. Medium: automated coverage was strong enough to prove expectations, but not strong enough to prevent this live storage defect
- Evidence:
  - deterministic tests encode the correct provider package IDs and live module-specific sentinel expectations in:
    - [mcp_multigraph_integration_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/cli/mcp_multigraph_integration_test.go)
    - [mcp_live_enrichment_test.go](/Users/evanschultz/Documents/Code/hylla/hylla/internal/cli/mcp_live_enrichment_test.go)
  - yet the current local graph still stores nested-module rows under the root artifact identity
- Interpretation:
  - the current suite proves many query-path expectations, but a fresh live graph audit is still necessary to catch real storage drift
- Impact:
  - future languages will need the same pattern: deterministic fixtures plus explicit live findings audits

### 4. Medium: the live graph currently shows duplicate root-sentinel rows under the same artifact identity
- Evidence:
  - the evidence appendix shows two rows for `github.com/evanmschultz/hylla-fixture-go-2/pkg/ping/Sentinel`
  - both rows carry:
    - `artifact_id = github.com/evanmschultz/hylla-fixture-go-2`
    - `artifact_ref = github.com/evanmschultz/hylla-fixture-go-2@main`
    - `branch = main`
  - source: [2026-03-18-cross-repo-audit-evidence.md](/Users/evanschultz/Documents/Code/hylla/hylla/worklogs/2026-03-18-cross-repo-audit-evidence.md)
- Why this matters:
  - it means duplicate-row analysis is no longer purely hypothetical in this audit
  - any future debugging of search/ranking behavior needs to consider row duplication alongside artifact flattening
- Impact:
  - result quality and ranking may be affected by repeated identical nodes
  - snapshot/reingest cleanup questions remain open

## Open Questions
- Are cross-repo dependency edges from `github.com/evanmschultz/hylla-fixture-go/pkg/remote` being attached to the correct target nested artifacts, or are they also flattened to the root provider artifact?
- Is the vector-search failure entirely downstream of storage flattening, or is there an additional MCP/vector-scope bug even after storage is fixed?
- Are refs/nav surfaces preserving or flattening artifact identity for the nested modules in the same way as storage/search?
- What is creating the duplicate root-sentinel rows and is the duplication limited to repeated ingests or broader row classes?

## Validation Ledger
- Read existing baseline in [FINDINGS.md](/Users/evanschultz/Documents/Code/hylla/hylla/FINDINGS.md)
- Read current fixture strategy docs in:
  - [TEST_FIXTURES.md](/Users/evanschultz/Documents/Code/hylla/hylla/docs/TEST_FIXTURES.md)
  - [README_NOTES.md](/Users/evanschultz/Documents/Code/hylla/hylla/docs/README_NOTES.md)
  - [2026-03-17-fixture-go2-multimodule.md](/Users/evanschultz/Documents/Code/hylla/hylla/worklogs/2026-03-17-fixture-go2-multimodule.md)
- Ran four parallel research reviews over:
  - findings-document structure
  - consumer-repo expectations
  - provider multi-module expectations
  - DB/query-surface expectations
- Refreshed local fixture clones through the tracked verification flow
- Inspected cloned fixture source files directly:
  - consumer imports in [remote.go](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go/pkg/remote/remote.go:7)
  - provider sentinel declarations in:
    - [ping/sentinel.go](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go-2/pkg/ping/sentinel.go:5)
    - [codec/pkg/label/sentinel.go](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go-2/codec/pkg/label/sentinel.go:5)
    - [x/clock/pkg/frozen/sentinel.go](/Users/evanschultz/Documents/Code/hylla/hylla/.test-fixtures/hylla-fixture-go-2/x/clock/pkg/frozen/sentinel.go:5)
- Queried live Dgraph rows directly for:
  - root provider sentinel
  - nested provider sentinel
  - multi-segment nested provider sentinel
  - nested provider project nodes
- Saved the exact DQL queries/results and the live LLM failure excerpt in:
  - [2026-03-18-cross-repo-audit-evidence.md](/Users/evanschultz/Documents/Code/hylla/hylla/worklogs/2026-03-18-cross-repo-audit-evidence.md)

## Next Audit Actions
1. Query the cross-repo dependency edges from `github.com/evanmschultz/hylla-fixture-go/pkg/remote` and confirm whether they target nested artifacts correctly or are already flattened.
2. Trace the artifact-selection path from ingest/module-root resolution into the stored `artifact_id` for nested modules.
3. Fix the storage identity defect first, then rerun live vector search to see whether retrieval scope resolves automatically or needs a second fix.
4. Append the post-fix verdict to this file instead of replacing the pre-fix findings.
