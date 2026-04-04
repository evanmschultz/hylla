# TUI_DOGFOOD_DB_CODE_VALIDATION_WORKLOG

Date: 2026-04-03

Purpose:

- track the next dogfooding slice for the graph explorer and related runtime behavior
- keep one explicit shared checklist for DB truth, code truth, and TUI truth
- prevent another round of “tests passed but runtime is still wrong”

## Working Rules

- this file is the active worklog for the next dogfood validation slice
- do not mark issues fixed until they are checked in live TUI use against a clean DB
- compare DB data, code expectations, and TUI rendering directly instead of trusting one layer alone
- keep notes concrete enough that another engineer or agent can pick this up without re-deriving the context

## Confirmed Current Runtime Findings

- structural browsing is working on real stored nodes in the current local graph
- recent live logs show `node.full` loading correctly for structural selections such as:
  - `github.com/evanmschultz/laslig/examples/list`
  - `github.com/evanmschultz/laslig/examples/list/TestMain`
- the current log evidence does not point first to “DB has no nodes” or “DB is empty”
- the current log evidence does show graph-nav confusion at the project root:
  - project-root graph traversal is still using `edge=code.depends_on`
  - inbound/outbound graph nav on `project:github.com/evanmschultz/laslig` returns one raw row and zero filtered frontier rows
  - that leaves the explorer in graph mode with `item_count=0`
- process-log churn may still contribute to perceived slowness:
  - prior logs repeatedly showed `tui process log viewport resized`
  - this needs another live pass after a clean DB reset and ingest
- `graph directory missing` warnings are present in logs, but current evidence does not yet prove they are the user-visible TUI failure

## Current Investigation Findings

### Cost Accounting

- `summary budget exceeded` is not a USD-budget failure
  - it currently comes from `SummaryBudgetCalls`
  - the failure means the run hit the configured summary-call-count cap
- current cost estimation is not input-only
  - live logs show summary calls recording both `usage_input_tokens` and `usage_output_tokens`
  - the current estimator charges input plus output, and cached-token classes when present
- the current local pricing catalog for the investigated OpenAI models matches the expected rates in use:
  - `gpt-5-mini`: input `0.25`, cached input `0.025`, output `2.0` per 1M tokens
  - `text-embedding-3-small`: input `0.02` per 1M tokens
- the suspicious cost issue is therefore not explained by a simple “input-only” bug in the estimator
- there is still one real accounting gap:
  - failed runs can emit many `llm call completed` log lines without persisting durable `llm.Call` rows or updating `llm_cost_summary`
  - this makes failed-run cost postmortems incomplete

### DB Truth

- repo metadata -> project snapshot lineage edges do exist in the live Dgraph data
- `laslig` currently has both project snapshots in the DB:
  - `v0.2.3`
  - `v0.2.4`
- the missing or confusing explorer behavior around those rows is therefore not explained by missing lineage writes

### Graph Nav

- normal dependency traversal works on real code nodes
  - example: inbound `code.depends_on` on `github.com/evanmschultz/laslig/GlamourStyleDracula` returns a non-empty frontier
- the current bad `{` / `}` behavior is concentrated around root/package/project semantics
- the current package/root failure mode is:
  - the backend returns only the root row
  - the TUI removes the root from the frontier
  - the explorer lands in graph mode with `item_count=0`
- one concrete cause is row typing loss during structural re-entry:
  - structural rows rebuilt from `graph.nav` infer node type from `block_kind`
  - package rows often have empty `block_kind`
  - those rows then fall back to block semantics and use `code.depends_on` instead of `code.depends_on_package`
- project graph-nav semantics are still separate and not yet a clean first-class dependency mode

### Remaining Performance Risk

- current evidence still points first to local TUI churn rather than “DB is empty” or “all graph requests are failing”
- hidden or repeated graph/nav/layout work is still likely contributing to the lag the user feels during dogfooding

## Phase 1: Full Collaborative TUI Reality Check

This phase is mandatory and should happen early in the next live validation pass.

- clear the local Dgraph instance and reingest cleanly
- inspect the DB directly through Hylla MCP for the selected artifact lineage
- list exactly which repo metadata, project, package, and block nodes exist
- inspect the same lineage in the TUI and compare what is visible versus what exists in the DB
- inspect the corresponding local code paths to confirm what the explorer is supposed to show
- walk the relevant blocks and structural/graph edges in code so we understand whether the TUI behavior is wrong, the query behavior is wrong, or the data model is wrong
- confirm whether each visible TUI row has:
  - a real underlying node or metadata record
  - the expected edge relationships
  - the expected label and detail rendering
- explicitly verify whether project-root graph nav should work yet, and if so through which predicate

Acceptance for Phase 1:

- we can state for one chosen artifact exactly:
  - what nodes are in the DB
  - what should appear in the TUI
  - what the current code intends to render
  - what is actually wrong
  - whether the bug is primarily DB/model, query, or TUI state/rendering

## Current Suspected Issue Buckets

### 1. Project-Root Graph Nav Semantics

- project nodes are still being sent through dependency traversal paths that use `code.depends_on`
- logs show project-root graph nav returning empty filtered frontiers
- likely outcomes to verify:
  - project graph nav is not implemented yet and should be disabled clearly
  - or project nodes need their own dependency predicate and traversal behavior

### 2. DB Truth Versus Explorer Truth

- repo metadata and project lineage edges were added, but runtime behavior still needs direct verification against live DB contents
- we need to confirm whether any rows shown in the explorer are still synthetic convenience rows rather than first-class modeled lineage targets
- we need to confirm whether historical project snapshots are all present and selectable in the current live DB after reingest

### 3. Node Detail Completeness

- all node detail screens need to show the full stored metadata for the selected node or metadata record
- raw mode must expose the full backing payload
- markdown mode must be checked against real node fields, not just optimistic summary rendering

### 4. Runtime Performance And Churn

- live runtime still needs one more pass focused on:
  - process-log tick churn
  - explorer refresh-in-place churn
  - graph-mode empty-frontier transitions
  - any repeated artifact/overview bouncing

## Validation Plan

### DB Validation

- use Hylla MCP to inspect:
  - repo metadata record
  - project snapshot lineage
  - package/block nodes under one selected project snapshot
  - structural containment edges
  - dependency edges
- capture exactly which predicates and fields are present on:
  - repo metadata
  - project nodes
  - package nodes
  - block nodes

### TUI Validation

- validate startup explorer state
- validate structural `[` and `]`
- validate graph `{` and `}`
- validate `Esc` graph exit
- validate refresh-in-place after ingest/update
- validate scrolling in detail and logs
- validate repo/project/package/block detail screens for completeness

### Code Validation

- inspect the code that:
  - builds explorer rows
  - computes structural parents/children
  - computes graph traversal targets
  - renders detail markdown/raw panes
- verify whether current code behavior matches the intended product model

## Immediate Questions To Resolve In The Next Pass

- should project-root graph nav be enabled right now, and if so with which predicate
- which explorer rows are still synthetic convenience rows versus first-class modeled records
- whether any remaining TUI failures are actually query/model mismatches disguised as UI problems
- whether the remaining lag is mostly local render churn, backend latency, or both

## Concrete Fixes To Validate Next

- make graph-nav row typing stable across structural re-entry so package rows stay package rows
- stop package/root `{` / `}` from falling back to `code.depends_on` when the row is actually a package
- improve the empty-frontier detail state so it clearly says whether the root was filtered out versus there truly being no neighbors
- decide whether failed runs should persist `llm.Call` rows and partial `llm_cost_summary` so cost history survives budget failures
- change the user-facing budget error copy so `summary budget exceeded` explains that it is a summary-call-count cap

## Exit Criteria For This Slice

- we can explain every important explorer row in terms of real DB records and code paths
- we can identify each remaining bug as DB/model, query, or TUI
- we have a concrete fix list that is grounded in the live DB and code, not just tests or log speculation
- the user can run the TUI and trust that the next fixes are aimed at the real problems
