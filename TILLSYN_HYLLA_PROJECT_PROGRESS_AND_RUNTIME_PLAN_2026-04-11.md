# Tillsyn Hylla Project Progress And Runtime Plan

Date: 2026-04-11
Repo: `/Users/evanschultz/Documents/Code/hylla/hylla/main`
Status: planning note only; implementation and final runtime design still pending
Purpose: capture the near-term Tillsyn/MCP runtime UX direction for Hylla project ingest progress, specifically the planned progress-bar treatment and the decision to remove unstable counts from compact logs.

## Source Of Truth

This file is the active planning note for the next Tillsyn-side runtime UX discussion around Hylla ingest visibility.

Related work:
- [ENRICHMENT_DAG_PARALLEL_SCHEDULER_REFACTOR_2026-04-10.md](/Users/evanschultz/Documents/Code/hylla/hylla/main/worklogs/ENRICHMENT_DAG_PARALLEL_SCHEDULER_REFACTOR_2026-04-10.md)
- [ENRICHMENT_CONCURRENT_WRITES_CONFLICT_FIX_2026-04-10.md](/Users/evanschultz/Documents/Code/hylla/hylla/main/worklogs/ENRICHMENT_CONCURRENT_WRITES_CONFLICT_FIX_2026-04-10.md)
- [SNAPSHOT2_20_NODE_GRAPH_AUDIT_AND_REINGEST_COMPARE_2026-04-10.md](/Users/evanschultz/Documents/Code/hylla/hylla/main/worklogs/SNAPSHOT2_20_NODE_GRAPH_AUDIT_AND_REINGEST_COMPARE_2026-04-10.md)

## Current Problem

- Compact runtime logs currently show counts that are less intuitive now that enrichment scheduling is concurrent and work-item based.
- Those counts can feel jumpy or misleading in compact/TUI views, even when the underlying run is healthy.
- The raw logs are still useful for forensic detail and should keep their richer fields.
- The Tillsyn/MCP-facing Hylla project runtime surface needs a clearer, more human-readable progress display.

## Planned Direction

### 1. Add a real progress bar for ingest progress

The Tillsyn/MCP DB surface for the Hylla project should gain a progress-bar representation driven by:
- current completed item count
- total scheduled item count
- current phase
- elapsed time
- estimated remaining time

Preferred rendering/tooling direction:
- Charm `bubbles` progress component
- Lip Gloss v2 styling

The progress bar should be the primary compact status indicator instead of inline count-heavy log rows.

### 2. Remove counts from compact logs

Compact logs should stop repeating the `x/y` count data inline.

Reason:
- the progress bar should own count/progress visibility
- compact logs should stay readable and stable
- this avoids the perception that counts are “jumping around” in the log stream itself

Compact logs should still carry:
- phase/message
- concise event text
- warnings/errors when relevant

They should not carry the main progress counter once the progress bar exists.

### 3. Keep raw logs unchanged

The raw logs should continue to include:
- exact counts
- identifiers
- richer structured metadata
- any detailed completion/progress fields that are useful for debugging

This change is only about the compacted/runtime-facing presentation layer, not about discarding forensic data.

## Explicit Open Design Work

The full design is not settled yet and still needs a dedicated discussion/implementation slice.

Still unresolved:
- exact progress-bar placement in the Tillsyn/MCP Hylla project runtime view
- how ETA should be estimated:
  - simple elapsed-rate estimate
  - phase-aware estimate
  - smoothing/windowing rules
- whether totals should be work-item totals, logical-node totals, or both
- whether non-summary work such as activation/metadata should be shown as separate sub-phases
- how paused/retrying/degraded states should appear in the same runtime surface
- what compact-log fields remain once counts move to the progress bar
- whether the same progress component should be reused in TUI, MCP task progress, and future non-TUI runtime summaries

## Non-goals For This Note

This note does not yet decide:
- the final ETA algorithm
- the final schema/persistence model for runtime progress snapshots
- the final compact-log copy
- whether progress should expose work items, nodes, or both

It only records the direction that:
- the compact runtime view should use a progress bar with ETA and total count
- compact logs should stop carrying the count
- raw logs should keep the detailed count fields

## Implementation Guardrails

When this slice is implemented:
- do not change raw log fidelity
- do not silently redefine totals without discussion
- keep the compact/runtime view and raw forensic view clearly separated
- verify the visual behavior with TUI structural goldens and visual review where needed
- document whether the displayed total is work-item based, node based, or dual-reported
