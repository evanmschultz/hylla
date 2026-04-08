# Summaries Block External Context Leak Fix

Date: 2026-04-08
Checkout: `/Users/evanschultz/Documents/Code/hylla/hylla/main`
Status: implementation complete locally, QA in progress, awaiting push and live structural rerun
Purpose: fix the remaining structural summary-context leak where block-level selected external context (`summary_dep_stdlib_ids`, `summary_dep_third_party_ids`) is broader than the actual block body, and simplify package/project prompt policy so container summaries use child summaries only.

## Source Of Truth

This file is the active source-of-truth/worklog for the reopened block external-context leak follow-up.

It supersedes the previous context-selection fix only for:
- block-level selected external context precision
- package/project dependency-summary policy review
- structural logging/proof improvements needed for this follow-up

It does not reopen:
- package-level test/private child filtering that is already structurally validated
- method reparenting into receiver-owned containment
- project/package/version lineage semantics already validated earlier

## Current State

Validated wins from the latest Hylla structural ingest:
- package selected child context is persisted structurally
- package selected child context excludes known test blocks
- methods do not leak back into package direct children
- `internal/cli` and `internal/cli/tui` selected child sets are materially smaller than raw `contains_ids`

Previously validated remaining problems:
- `github.com/evanmschultz/hylla/internal/cli/Runner.Run` still has selected external context broader than its body-level needs
- `github.com/evanmschultz/hylla/internal/cli/tui/chatScreen.SetSize` still has selected external context broader than its body-level needs
- project still contains `command-line-arguments` as a direct child package

Current local implementation state:
- raw block external deps no longer merge stdlib/third-party imports from same-artifact dependency blocks
- block selected external summary context now comes only from the block/SCC body itself
- package selected summary context is child-only
- project selected summary context remains child-package-only
- package prompts now use:
  - package docstring
  - minimal version context
  - direct child summaries only
- project prompts now use:
  - project docstring
  - minimal version context
  - repo metadata/docs
  - direct child package summaries only
- local verification is green on:
  - `mage checkPkg ./internal/ingest/structural`
  - `mage checkPkg ./internal/ingest/enrichment`
  - `mage checkPkg ./internal/adapters/storage/dgraph`

## Key Design Decisions Under Review

Already confirmed from code:
- package/project prompts do not currently use stdlib or third-party external Go docs
- package prompts currently use:
  - package docstring
  - version context
  - child summaries
  - direct package dependency summaries
- project prompts currently use:
  - project docstring
  - version context
  - repo metadata/docs
  - child package summaries
  - direct package dependency summaries

Resolved policy decisions for this follow-up:
- package prompts should drop direct package dependency summaries
- project prompts should drop direct package dependency summaries
- package prompts should keep:
  - package docstring
  - minimal version context
  - direct child summaries only
- project prompts should keep:
  - project docstring
  - minimal version context
  - repo metadata/docs
  - direct child package summaries only
- block selected external context must come only from the block/SCC body itself, never from selected dependency blocks

Still open only if implementation reveals a hidden coupling:
- whether project repo metadata/docs should be trimmed further after the structural rerun proves the block/package fixes

## Working Hypothesis

Primary root cause for the remaining leak:
- raw block external deps in structural are inflated by merging external imports from same-artifact dependency blocks
- selected block external summary context then unions those already-inflated external deps again across selected dependency blocks

Expected correct outcome:
- internal summary context may still include selected child/dependency block IDs after SCC/ancestor/test filtering
- external stdlib/third-party context for block summaries must describe only the current block/SCC body itself
- dependency block summaries should carry the dependency meaning; their own external docs should not be re-expanded into the current block prompt

## Implementation Slices

### Slice 1: Structural Raw Block External Dependency Truth

Owner:
- Builder A

Write scope:
- `internal/ingest/structural/graph.go`
- related structural tests

Goal:
- make raw `DepsStdlib`, `DepsThirdParty`, version maps, and external dependency relation maps on blocks describe the block body itself, not the union of dependency block bodies

Expected change:
- stop merging `externalRelations[depID]` from same-artifact dependency blocks into the current block’s raw external dependency fields

Implementation result:
- done locally
- `assignDependencyMetadata(...)` no longer folds dependency-block external imports into the current block’s raw stdlib/third-party dependency fields

Verification:
- `mage checkPkg ./internal/ingest/structural`

QA:
- QA A1
- QA A2

### Slice 2: Structural Selected Block Summary External Context

Owner:
- Builder B

Write scope:
- `internal/ingest/structural/summary_context.go`
- related structural tests

Goal:
- make `SummaryDepStdlibIDs` and `SummaryDepThirdPartyIDs` for blocks derive only from the block group’s own body-level external deps
- do not union external docs from selected dependency blocks

Expected change:
- keep selected internal child/dependency IDs
- stop expanding selected dependency blocks into extra stdlib/third-party selected context

Implementation result:
- done locally
- `buildBlockExternalSummaryContext(...)` now only uses the block group’s own external deps
- package/project selected dependency-package context is now intentionally empty

Verification:
- `mage checkPkg ./internal/ingest/structural`

QA:
- QA B1
- QA B2

### Slice 3: Container Prompt Policy Cleanup

Owner:
- Builder C or orchestrator if small enough after discussion

Write scope:
- `internal/ingest/enrichment/service.go`
- prompt/enrichment tests
- this spec/worklog after decision is validated

Settled policy:
- package prompt uses child summaries only, not dependency summaries
- project prompt uses child package summaries plus repo docs/version, not dependency summaries

Verification:
- `mage checkPkg ./internal/ingest/enrichment`

QA:
- QA C1
- QA C2

### Slice 4: Logging And Structural Proof

Owner:
- can be folded into Slice 1 or Slice 2 depending on write overlap

Goal:
- make it easy to prove from logs and node metadata that selected block external context equals only the intended set

Desired surfaces:
- structural logs should keep candidate vs selected counts
- block nodes should remain directly inspectable via:
  - `deps_stdlib`
  - `deps_third_party`
  - `summary_dep_stdlib_ids`
  - `summary_dep_third_party_ids`
  - dependency relation maps

Verification:
- `mage checkPkg ./internal/ingest/structural`

Implementation result:
- existing structural selected-vs-candidate logging remains the cheap proof surface
- package/project selected dependency counts now intentionally log as zero under the new child-only container policy

## Mandatory QA Flow

Before signoff:
- each builder slice gets 2 independent QA passes
- each QA reviewer reads:
  - this file
  - orchestrator worklog
  - the relevant builder worklog
  - the changed code/tests
- after builders and per-slice QA are green, run 2 final independent QA passes over the whole follow-up

Current QA status:
- Slice 1 QA A1: no blockers
- Slice 1 QA A2: no blockers
- Slice 2 QA B1: no blockers
- Slice 2 QA B2: no blockers
- Slice 3 QA C1: no blockers
- Slice 3 QA C2: no blockers
- Final QA 1: no blockers
- Final QA 2: no blockers

## Verification Plan

Local package gates during implementation:
- `mage checkPkg ./internal/ingest/structural`
- `mage checkPkg ./internal/ingest/enrichment` only if container prompt policy changes land

Hosted gate before user rerun:
- push
- `gh run watch --exit-status`

User/live validation for this follow-up:
- clear DB
- rebuild
- rerun structural-only ingest
- validate the exact nodes below from MCP/DB/TUI

## Exact Nodes To Recheck

Primary known-bad nodes:
- `github.com/evanmschultz/hylla/internal/cli/Runner.Run`
- `github.com/evanmschultz/hylla/internal/cli/tui/chatScreen.SetSize`

Primary known-good comparison nodes:
- `github.com/evanmschultz/hylla/internal/cli/tui/repoDeleteScreen.Update`
- `github.com/evanmschultz/hylla/internal/cli/dgraphDockerOptionsForTarget`
- `github.com/evanmschultz/hylla/internal/ports/StoragePort`
- `github.com/evanmschultz/hylla/internal/cli/Runner`

Package/project checkpoints:
- `project:github.com/evanmschultz/hylla`
- `github.com/evanmschultz/hylla/internal/cli`
- `github.com/evanmschultz/hylla/internal/cli/tui`
- `github.com/evanmschultz/hylla/cmd/hylla`
- `github.com/evanmschultz/hylla/internal/ingest`
- `github.com/evanmschultz/hylla/internal/ingest/structural`
- `github.com/evanmschultz/hylla/internal/lang/go`
- `command-line-arguments`

Additional representative blocks to confirm no regression:
- `github.com/evanmschultz/hylla/internal/cli/Runner.executeCommand`
- `github.com/evanmschultz/hylla/internal/cli/configureLLMMetadataStore`
- `github.com/evanmschultz/hylla/internal/cli/NormalizeHelpArgs`
- `github.com/evanmschultz/hylla/internal/cli/preflightErrors`
- `github.com/evanmschultz/hylla/internal/cli/tui/chatScreen.ensureViewport`
- `github.com/evanmschultz/hylla/internal/cli/tui/chatScreen.resizeLogViewport`
- `github.com/evanmschultz/hylla/internal/cli/tui/chatScreen.resizeLists`
- `github.com/evanmschultz/hylla/internal/cli/tui/clampSidebarWidth`
- `github.com/evanmschultz/hylla/internal/cli/tui/repoDeleteScreen.SetSize`
- `github.com/evanmschultz/hylla/internal/cli/tui/repoDeleteScreen.updateConfirm`
- `github.com/evanmschultz/hylla/internal/cli/tui/repoDeleteScreen.updateListPhase`

Known exclusion checks:
- `github.com/evanmschultz/hylla/internal/cli/TestRunDgraphList_PrintsManagedInstances`
- `github.com/evanmschultz/hylla/internal/cli/tui/TestTUIVHS_FirstRunCoverage`
- `github.com/evanmschultz/hylla/cmd/hylla/TestRunDev_PrintsEnv`

## What Must Be True After The Fix

For block nodes:
- raw `deps_stdlib` and `deps_third_party` reflect only direct body-level external usage for the block/SCC
- selected `summary_dep_stdlib_ids` and `summary_dep_third_party_ids` do not include external deps that only belong to dependency blocks
- selected internal summary context may still include dependency block IDs after SCC normalization

For packages:
- selected child context stays filtered by test/private/internal policy
- package prompts use direct child summaries only
- package prompts do not use direct package dependency summaries
- no methods appear in direct package children

For projects:
- child package selection remains explicit and honest
- project prompts use child package summaries only for code-node summary context
- project prompts may still use repo metadata/docs and minimal version context
- project prompts do not use direct package dependency summaries
- `command-line-arguments` behavior is either accepted and documented or fixed separately

## Deferred / Out Of Scope

Not in this follow-up unless explicitly reopened:
- chunked summary-context pre-summarization
- full enrichment quality verification
- Dgraph version upgrade slice
- TUI/MCP approval UX in Codex itself
