# TUI Runtime Progress Bar And Compact Log Split

Date: 2026-04-11
Repo: `/Users/evanschultz/Documents/Code/hylla/hylla/main`
Status: active implementation slice
Purpose: add a runtime progress bar with count and ETA to the process/runtime view, and remove live count summaries from compact logs without changing raw logs or unrelated TUI behavior.

## Scope

This slice is intentionally narrow.

Allowed:
- add one progress-bar rendering path for ingest/runtime rows
- use Charm v2 components only for the new progress-bar rendering
- keep the displayed count in the progress bar/runtime row
- remove live count summaries from compact log rows
- update only the focused tests, goldens, and VHS coverage needed for this runtime UX change

Not allowed:
- do not change raw log fidelity
- do not change ingest semantics
- do not change graph/explorer behavior
- do not change unrelated process-log filters or layouts
- do not change schema or persisted run metadata
- do not silently redefine totals

## Current Truth

- runtime task progress already persists `progress`, `total`, `message`, and timestamps
- compact logs still render live counts such as `13/19` and `60/60`
- this duplicates progress information and makes the compact stream feel noisy
- the current Hylla TUI stack is still on Bubble Tea v1, so the new progress bar must be isolated carefully

## Implementation Direction

1. Add a process-row progress description that shows:
- a Charm v2 progress bar
- current count and total
- ETA derived from elapsed time and current progress

2. Keep the row title/status stable and human-readable:
- title remains the ingest/update title
- status can still include the coarse phase/message
- the count itself moves to the progress-bar line

3. Remove live count summaries from compact logs:
- no `13/19`
- no `60/60`
- no promoted `done/total/run/fail/...` count strip in compact mode

4. Keep raw logs unchanged.

## Display Contract

- displayed totals remain work-item based for now
- the progress bar is the primary live count surface
- compact logs remain event-focused
- raw logs remain forensic

## Verification

Required:
- focused unit tests for runtime progress formatting and compact-log count removal
- updated TUI goldens for the process/runtime view
- `mage checkPkg ./internal/cli`
- `mage checkPkg ./internal/cli/tui`
- `mage ui:golden`
- `mage ui:vhs`

Required human check:
- inspect the VHS output directly and confirm the progress bar is visible and the compact log view no longer front-loads jumping counts
