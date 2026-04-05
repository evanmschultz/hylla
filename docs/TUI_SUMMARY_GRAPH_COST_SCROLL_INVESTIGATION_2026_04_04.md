# TUI_SUMMARY_GRAPH_COST_SCROLL_INVESTIGATION_2026_04_04

Date: 2026-04-04

Purpose:
- capture the current dogfood investigation for summary quality, graph/node surfacing, node cost visibility, and TUI scroll/lag
- ground the findings in live Dgraph state, Hylla MCP responses, local code, local logs, and Bubble Tea/Bubbles guidance
- define the next fix plan before more code changes

Related worklogs:
- [VERSION_SNAPSHOT_LINEAGE_WORKLOG_2026_04_02.md](/Users/evanschultz/Documents/Code/hylla/hylla/main/docs/VERSION_SNAPSHOT_LINEAGE_WORKLOG_2026_04_02.md)
- [PROJECT_SUMMARY_AND_LINEAGE_CONTEXT_WORKLOG_2026_04_03.md](/Users/evanschultz/Documents/Code/hylla/hylla/main/docs/PROJECT_SUMMARY_AND_LINEAGE_CONTEXT_WORKLOG_2026_04_03.md)
- [TUI_DOGFOOD_DB_CODE_VALIDATION_WORKLOG_2026_04_03.md](/Users/evanschultz/Documents/Code/hylla/hylla/main/docs/TUI_DOGFOOD_DB_CODE_VALIDATION_WORKLOG_2026_04_03.md)

## Scope

- inspect current summary prompt/template behavior for blocks, packages, and projects
- inspect why project summaries can still read like package summaries
- inspect why `Printer` in `laslig` is hard to find in the explorer even though it exists
- inspect why list rows still show `structure`
- inspect what node kinds/block kinds exist and whether they are enough
- inspect why node detail shows large embedding payloads and weak cost visibility
- inspect why repo nodes show cost while most code nodes do not
- inspect current scroll/lag evidence in the TUI
- collect official or upstream guidance from Context7 and public Bubble Tea/Bubbles resources

## Phase 1: Full Dogfood Validation Pass

This slice still needs one full collaborative validation pass after the next fixes land.

That pass must compare:
- DB truth
- MCP truth
- TUI truth
- local code truth

For one repo at a time, we need to confirm:
- which repo metadata node exists
- which project snapshot nodes exist
- which package nodes exist
- which block nodes exist
- which edges connect them
- what summaries exist at each level
- what fields are actually stored on each node
- what the TUI shows for the same nodes
- whether the TUI view matches what the code says it should show

The first full pass should use:
- `laslig`
- `autent`
- `tillsyn`
- `hylla`

## Confirmed Findings

### 1. Block/package/project summary prompts are still too weak for dogfood-quality summaries

Current prompt assembly:
- block prompts come from `resources/prompts/blocks/*.tmpl`
- package prompts are built inline in `internal/ingest/enrichment/service.go`
- project prompts are built inline in `internal/ingest/enrichment/service.go`

Current block prompt problems:
- the prompt explicitly requires mentioning at least one identifier
- it does not explicitly require describing:
  - intent
  - rationale
  - behavior in user-facing terms
  - algorithms or strategy
  - why the code exists
- this biases summaries toward identifier anchoring instead of retrieval-friendly natural language

Evidence:
- `resources/prompts/blocks/struct.tmpl`
- similar pattern in the other block templates

Current package/project prompt problems:
- shared prompt rules still emphasize:
  - mention at least one identifier
  - exact identifier spelling
- they do not explicitly require:
  - product framing for projects
  - package responsibility framing for packages
  - algorithmic or behavioral framing for code
  - “what/why/how” quality beyond a generic summary

Evidence:
- `internal/ingest/enrichment/service.go`
  - `buildPackagePrompt(...)`
  - `buildProjectPrompt(...)`
  - `appendSummaryFormat(...)`

### 2. Project summaries can still read like package summaries

This is not because project summaries ignore child summaries.

What they do use now:
- project docstring
- repo metadata
- repo docs
- child package summaries

What is still wrong:
- the project docstring is still prominent in the prompt even though it is labeled “supporting context only”
- the shared prompt rules are generic, not project-specific
- the prompt still does not explicitly forbid package-style framing
- the prompt still does not explicitly require product/system framing

So the project summary can still collapse into:
- “Package X provides...”
- or a package-like identity even when the repo is a product/system

Evidence:
- `internal/ingest/enrichment/service.go`
  - `buildProjectPrompt(...)`
  - `appendSummaryFormat(...)`

Observed symptom:
- `autent` project summary reads like a package summary and can be less useful than the docstring itself

### 3. Package dependency summaries are included now, but project dependency context still is not

Package prompts now include:
- child block summaries
- direct package dependency summaries

Project prompts include:
- child package summaries
- repo metadata
- repo docs

Project prompts do not include an explicit section for:
- project dependency rollups
- runtime entrypoints
- CLI/product surface
- important top-level execution paths

That likely makes projects easier to summarize generically than packages.

Evidence:
- `internal/ingest/enrichment/service.go`
  - `buildPackagePrompt(...)`
  - `buildProjectPrompt(...)`

### 4. `Printer` is in the DB, but search/discovery in the explorer is weak

Live Hylla MCP / Dgraph result:
- `github.com/evanmschultz/laslig/Printer` exists as a real `code.Block`
- it exists in both snapshots for `laslig`
- it is typed correctly:
  - `block_kind = struct`
  - `code_unit_kind = struct`
- it has summaries and docstrings

This is not a structural-ingest absence bug.

Why it is hard to find:
- keyword search does not search identifiers or ids by default
- default keyword fields are:
  - `docstring`
  - `content`
- `summary` is off by default
- exact symbol-name search therefore tends to surface:
  - methods
  - tests
  - examples
  that mention `Printer`
- exact block rows can be absent or buried

Evidence:
- `internal/cli/tui/graph_explorer.go`
  - `defaultGraphExplorerKeywordFields()`
- `internal/cli/mcp_tools.go`
  - search field plumbing
- live Hylla MCP search for `Printer`
- exact Dgraph lookup for `github.com/evanmschultz/laslig/Printer`

### 5. The explorer row descriptions still foreground low-signal `structure` text

The screenshot complaint is valid.

Why it happens:
- node row descriptions prepend `sourceLabel`
- structural rows set that to `structure`
- description then prefers `nodeType` over `blockKind`
- search rows often carry `nodeType = block`

So the row ends up reading like:
- `structure • file printer.go • block`
instead of something like:
- `struct • file printer.go • package laslig`

Evidence:
- `internal/cli/tui/graph_explorer.go`
  - `graphExplorerNodeItem.Description()`
  - structural row builders
  - search row builders

### 6. Block types in the system

Current `BlockKind` values:
- `func`
- `method`
- `struct`
- `interface`
- `const`
- `var`
- `type_alias`
- `generic_func`
- `generic_type`
- `init`

Current normalized `CodeUnitKind` values:
- `project`
- `package`
- `module`
- `file`
- `function`
- `method`
- `struct`
- `interface`
- `constant`
- `variable`
- `type_alias`
- `generic_function`
- `generic_type`
- `initializer`

Source:
- `internal/core/types.go`

Assessment:
- for current Go support, this is broadly enough
- the main issue is not missing kinds
- the main issue is that the TUI is not consistently surfacing them

### 7. Node detail is too noisy and too expensive

The current `node.full` renderer dumps:
- scalar metadata
- code
- relation tables
- remaining complex metadata as JSON blocks
- node-attributed `llm_calls` aggregation if present

What this means in practice:
- if embeddings are present, they can appear in the raw metadata payload path
- the user sees huge low-signal vector data
- large payloads are then rendered to markdown and pushed into the viewport

Live log evidence:
- many explorer detail payloads are very large
- examples in the log:
  - `detail_chars=122456`
  - `detail_chars=180671`
  - `detail_chars=186448`
  - `detail_chars=189500`
  - `detail_chars=208418`

These payload sizes are large enough to explain real scroll lag even if the viewport itself is functioning correctly.

Evidence:
- `internal/cli/tui/graph_explorer.go`
  - `renderExplorerNodeFullSummary(...)`
  - `explorerNodeAdditionalMetadataMarkdown(...)`
  - `explorerNodeMetadataTableMarkdown(...)`
- live `.hylla/logs/hylla.log`

### 8. Per-node cost is not materialized on project/package/block nodes

What exists today:
- artifact metadata stores `llm_cost_summary`
- durable `llm.Call` rows exist with:
  - `target_node_type`
  - `target_ids`
  - per-call estimated/provider cost

What does not exist today:
- `llm_cost_summary` on project/package/block rows
- a materialized per-node rollup field on code nodes

So:
- repo metadata can show lineage/latest-run cost directly
- project/package/block detail can only show cost if the UI derives it from `llm.Call`
- current node detail already has a `llm_calls` section in the `node.full` query path, but not a materialized node rollup field

Evidence:
- live Hylla MCP Dgraph queries against `laslig`
- `internal/core/cost_accounting.go`
- `internal/core/llm_calls.go`
- `internal/adapters/storage/dgraph/llm_calls.go`
- `internal/cli/mcp_queries.go`
  - `buildNodeFullQuery(...)`

### 9. Embeddings should not be rendered as raw arrays in node detail

This is primarily a presentation bug.

The system is correctly storing embeddings when enabled.
The problem is:
- the renderer treats them like normal additional metadata
- that is not useful for dogfooding
- it is expensive to render

Desired behavior:
- show presence/absence
- maybe show dimensions/count
- do not dump raw vectors into normal markdown detail
- keep raw payload access available only in explicit raw mode if needed

Evidence:
- live project Dgraph rows include `summary_embedding`
- `internal/cli/tui/graph_explorer.go`
- `internal/cli/mcp_tools.go`
  - node-full redaction already strips embeddings only when metadata says they are unavailable, not when they are available but low-signal for display

### 10. Current log output already contains run-level cost totals, but the operator UX is weak

The ingest/enrichment run-complete logs already emit:
- `summary_calls`
- `embedding_calls`
- `estimated_cost_usd`
- `provider_reported_cost_usd`
- usage token totals

Evidence:
- `internal/ingest/enrichment/service.go`
- `internal/ingest/embeddings/service.go`

So the issue is not “run totals are absent from the logging code.”

The issue is more likely:
- hard to spot in the raw process log stream
- not promoted clearly enough in compact/TUI UX
- not surfaced as cost on normal code-node detail

### 11. TUI lag is now mostly large-detail churn, not the old width corruption bug

The older width corruption issue appears fixed.

What the logs show now:
- repeated `ensure-viewport` snapshots with huge `detail_chars`
- rapid `response-node-full` follow-ups while browsing
- list/detail selection changes causing full-body refreshes

What the code shows:
- detail rendering is cached by key, which is good
- but the body still changes often because selection changes or a fresh `node.full` arrives
- large markdown bodies are still expensive to build and hand to the viewport

Evidence:
- `internal/cli/tui/graph_explorer.go`
  - render cache fields
  - `refreshDetailFromSelection()`
  - `detailRenderKey`
  - `detailRenderValue`
- `internal/cli/tui/chat.go`
  - explorer update path
  - automatic `node.full` loading on selection changes
- live `.hylla/logs/hylla.log`

### 12. Bubble Tea / Bubbles guidance supports simplifying the rendered viewport payload

Context7 / upstream findings:
- Bubble Tea view rendering is declarative; expensive view generation still matters because the entire UI is described each render
- Bubbles viewport supports:
  - `SetContentLines(...)`
  - width/height setters
  - soft wrap
  - gutter features
- public Bubble Tea issue #1017 shows that large wrapped viewport content can behave poorly or unexpectedly when content size and wrapping interact badly

Interpretation for Hylla:
- the main fix is not likely “find a magic Bubble Tea flag”
- the main fix is to stop feeding the viewport enormous low-signal markdown blobs and rebuilding them unnecessarily

Sources:
- Context7:
  - `/charmbracelet/bubbletea`
  - `/charmbracelet/bubbles`
- web:
  - Bubble Tea GitHub issue `#1017`
  - Bubbles upgrade guide / viewport docs

## Proposed Fix Plan

### A. Rewrite the summary requirements, not just the data flow

For blocks:
- remove the hard requirement to mention an identifier unless it is naturally useful
- explicitly require:
  - what the code does
  - why it exists
  - major behavior or algorithmic strategy
  - key invariants or formatting/coordination behavior when relevant
- keep docstrings and dependency context as supporting truth, not the whole summary

For packages:
- explicitly require package responsibility and role in the repo
- use child summaries plus direct package dependency summaries
- require product-facing or subsystem-facing framing when appropriate

For projects:
- explicitly require summarizing the repo/product/system, not a Go package
- prioritize:
  - README
  - top-level docs
  - repo metadata
  - child package summaries
- demote project docstring further or omit it when better repo docs exist

### B. Fix symbol discovery in the explorer

- add id/tail-symbol search support
- allow exact identifier queries to search:
  - `id`
  - possibly derived symbol/tail label
  - summary
- consider score boosting for exact tail matches like `Printer`
- keep default result limits higher or adaptive for identifier-style queries

### C. Fix row labeling

- stop foregrounding `sourceLabel=structure`
- render actual block kind or code-unit kind first
- use structural context like:
  - package
  - file
  - node kind
instead of generic `structure`

### D. Clean up node detail

- hide raw embedding arrays in normal markdown mode
- show embedding presence instead:
  - summary embedding present
  - content embedding present
  - docstring embedding present
- optionally show vector dimensions
- keep raw vectors only in explicit raw mode

### E. Improve node cost display

Short term:
- derive per-node cost from `llm.Call.target_ids`
- show that in node detail

Long term:
- materialize node-level cost summaries on:
  - project
  - package
  - block

### F. Fix scroll lag by shrinking the rendered payload

- stop rendering raw embedding vectors into normal detail
- reduce repeated full-body rebuilds when selection identity is unchanged
- preserve detail offset across refresh when node identity and content hash are stable
- consider more compact default sections in normal mode and richer sections in raw mode
- only rebuild the expensive markdown body when the semantic payload actually changes

## Concrete Questions This Investigation Answers

### Why can’t I find `Printer`?

Because:
- the node exists
- but explorer search is weak for exact symbol discovery
- default keyword search does not search ids by default
- row descriptions also hide the real node kind

### Why am I seeing `structure` in the list?

Because the explorer row description is prepending `sourceLabel`, and structural rows are currently labeled with `structure` instead of surfacing the actual kind as the primary descriptor.

### Why do I only see repo cost clearly?

Because repo metadata has a stored `llm_cost_summary`, while project/package/block rows do not currently have a materialized node-level cost rollup.

### Why is scroll laggy?

Because the explorer is rendering and scrolling very large markdown bodies, often 120k to 200k characters, and those bodies still include low-value payload like embedding vectors.

## Validation Checklist For The Next Implementation Pass

- confirm updated prompt text for:
  - blocks
  - packages
  - projects
- confirm `Printer` can be found by exact identifier search in the explorer
- confirm row descriptions show:
  - real kind
  - file/package context
  - not `structure`
- confirm node detail hides raw embeddings in normal mode
- confirm node detail still exposes all useful fields
- confirm per-node cost is visible in some useful form
- confirm run-complete cost is easy to spot in logs/TUI
- confirm scrolling large nodes is materially smoother than current behavior

## Notes / Investigation Log

- 2026-04-04: confirmed from live Hylla MCP that `github.com/evanmschultz/laslig/Printer` exists as a real `struct` block in both stored snapshots for `laslig`
- 2026-04-04: confirmed explorer keyword search defaults do not search ids or symbol names; default fields are `docstring` and `content`, with `summary` off
- 2026-04-04: confirmed explorer row descriptions still prepend `sourceLabel`, which is why `structure` leaks into the list UI
- 2026-04-04: confirmed current `node.full` rendering path can produce 120k–200k character markdown payloads during normal browsing
- 2026-04-04: confirmed repo metadata has stored `llm_cost_summary`, but project/package/block rows do not currently expose a stored node-level rollup field
- 2026-04-04: confirmed `node.full` already queries `llm_calls`, so derived node-cost UI is possible even before materializing per-node rollups
- 2026-04-04: confirmed block prompts still hard-require identifier mention and do not strongly require “what/why/how/algorithm” style summaries
- 2026-04-04: confirmed project prompts use richer repo context now, but still rely on shared generic summary rules and still leave too much room for package-like framing
