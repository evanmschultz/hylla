# TUI Graph Explorer Consensus

Date: 2026-04-02

## Current State

The explorer is now much closer to the intended model.

- The chats-panel session title is `Explorer`.
- `/` focuses the explorer footer input instead of hijacking list filtering.
- `[` and `]` are structural-only keys.
- `{` and `}` are explicit graph traversal keys.
- Graph traversal chrome now says `Dependents` and `Dependencies`.
- The right pane defaults to full `node.full` detail instead of resting on the old `Selected node` summary.
- Explorer detail scroll is preserved across layout-only refreshes.
- The split explorer render no longer overruns the chat pane width and corrupts borders.
- Repo metadata is now surfaced as a first-class explorer root row.
- Repo metadata now has stored project-snapshot lineage edges to versioned project nodes.
- Repo overview queries now load nested `project_snapshots` under repo metadata without the duplicate-field graph-store failure.
- Nested `project_snapshots` now honor the requested snapshot filter instead of leaking newer project rows into historical explorer views.
- Project snapshot rows already use richer labels from snapshot descriptors when available.
- Artifact list rows and artifact detail now strip the redundant `github.com/` host prefix.
- Explorer refresh is now wired to inspect/update terminal-state transitions and reloads the matching explorer dataset in place.
- Explorer refresh now queues behind pending explorer work instead of dropping terminal-state updates.
- Explorer refresh now preserves list mode, structural history, selection, and inspector scroll position for the active frontier.
- Explorer hot-path churn was reduced by avoiding unconditional explorer detail rebuilds on every list update and by cheap-gating the heavy layout diagnostics.
- Repository metadata detail now uses humanized enrichment-mode labels.
- Node detail cost chrome is explicitly labeled as lineage-wide until snapshot-scoped node cost exists.

## Reality Check

The remaining work is now mostly the next data-model and multi-instance slice, not the already-fixed runtime regressions above.

Important caveat:

- node-attributed LLM cost is still lineage-wide, not snapshot-scoped; the UI now says so explicitly instead of implying per-snapshot precision

## Confirmed Working Model

### Structural Browse

- Root structural browse starts at the repo lineage row when repo metadata exists.
- `]` on the repo lineage row descends into project snapshot rows.
- `]` on a project snapshot descends into packages.
- `]` on a package descends into blocks.
- `]` on a leaf block is a no-op.
- `[` pops structural history and climbs back up the structural path.
- `[` at the top-most structural root is a no-op.

### Graph Browse

- `{` opens inbound dependency traversal for the selected node.
- `}` opens outbound dependency traversal for the selected node.
- Graph mode is anchored on one root node.
- `Esc` exits graph mode and restores the prior structural dataset.
- The graph root row is filtered out of the rendered frontier.
- Empty graph frontiers render an explicit empty state instead of echoing the root node.
- Package rows use `code.depends_on_package`.
- Block rows use `code.depends_on`.

### Repo / Project Lineage

- `artifact.Metadata` remains the lineage/root record for one artifact branch.
- `code.Project` nodes remain the snapshot/version-specific structural roots.
- Repo metadata now stores project-snapshot lineage edges to matching project nodes.
- Repo overview already returns those nested project snapshot rows.
- The explorer can therefore treat repo lineage and project snapshots as separate concepts instead of faking everything from flat project lists.

## Confirmed Design Gaps Still Open

### 1. Project Dependency Graph

Project rows still do not have meaningful dependency traversal.

- Project graph nav is intentionally disabled today.
- This is correct for now because project nodes do not yet have a dedicated project-scoped dependency predicate.
- We should not overload project dependency traversal onto `code.depends_on`.

Agreed fix:

- Add a separate project-scoped dependency predicate for the project root and future non-code/document nodes.
- Use that predicate for project `{` / `}` navigation.
- Populate it from direct `go.mod` dependencies plus internal rolled-up project dependency structure.

### 2. Explorer Version / Commit Selection

The explorer still lacks a first-class version/commit picker.

- Snapshot descriptors are already stored on repo metadata.
- Project snapshot rows are already available under repo metadata.
- But the explorer does not yet let the user pick a historical version/tag/commit explicitly.

Agreed fix:

- Add explorer controls for version/tag/commit selection.
- Use node-level version/commit filters for query execution.
- Keep repo metadata descriptors as the user-facing selector source.

### 3. Version Semantics Need Repair

Current stored field naming still does not match intended semantics.

Intended semantics:

- `version_*` means user-facing version semantics.
- `snapshot_*` means ingestion/activation snapshot lineage semantics.
- historical git ordering should use commit timestamp
- exact commit membership should remain directly queryable on nodes

Current reality:

- the codebase still uses `version_start` / `version_end` for snapshot-style interval filtering
- node-level semver and commit-time filtering are not fully realized yet

Agreed fix:

- migrate snapshot lineage to explicit `snapshot_*` node fields
- reserve `version_*` for user-facing version semantics
- add node-level semver and commit-time selector fields so the graph store can answer one-call historical node queries

### 4. Node-Level Cost Rollups

Cost tracking is still split between artifact-level rollups and per-call records.

What exists now:

- artifact lineage aggregate cost is stored on `artifact.Metadata.llm_cost_summary`
- per-call cost is stored on durable `llm.Call` records with `target_ids`

What does not exist yet:

- materialized node-local cost summaries on `code.Project`, `code.Package`, or `code.Block`

Agreed direction:

- keep `llm.Call` as source of truth
- add node-level LLM cost rollups later
- do not invent fake structural parse/storage cost allocation in this slice

### 5. Graph-Store Instance-Aware Explorer

This is the next TUI slice after the current explorer/runtime stabilization is confirmed live.

Desired behavior:

- the TUI should make local graph-store instances explicit
- each available graph-store instance should have its own always-open explorer session
- explorer sessions should appear and disappear automatically as named local graph-store instances are created or destroyed
- the user should be able to switch the attached graph-store instance cleanly from the TUI

Terminology decision:

- use `instance`
- use `instance name` consistently across CLI, TUI, MCP, and docs
- stop using example names like `fantasy` in help text because they sound like project content instead of database instances

Preferred example names:

- `example-db`
- `example_db`
- `local-dev-db`

## Anti-Regression Notes

We already paid for several avoidable mistakes. The next slices must not repeat them.

### Avoid Repeat TUI Churn Bugs

- do not reintroduce double-sizing loops
- do not rebuild viewports during harmless layout passes
- do not resize hidden process-log panes while the user is browsing explorer
- do not let mode toggles fabricate synthetic back-stack history
- do not assume logs prove scroll correctness unless local UI state is also inspected

### Avoid Repeat Explorer Model Lies

- do not present synthetic rows as if they were real graph nodes unless the UI is explicit about that
- do not overload dependency semantics onto containment semantics
- do not leak raw `project:` or `github.com/` prefixes into user-facing labels
- do not claim graph-nav support for node kinds that still lack real backing predicates

### Verification Rules

- validate explorer behavior live, not only through goldens
- use Mage targets for verification
- inspect VHS output when the visible terminal experience changes
- do not claim fixes from logs alone when the bug is in focus or rendering behavior

## Remaining Slice Checklist

Before the DB reset and fresh reingest walkthrough, the implementation should be considered good when:

- explorer remains stable while browsing repo root, project snapshots, packages, and blocks
- repo lineage row detail shows full metadata and project snapshot lineage information
- project snapshot labels are understandable and do not leak raw `project:` ids
- `[` / `]` behave predictably from structural mode
- `{` / `}` behave predictably for package/block dependency traversal
- project dependency traversal is either implemented with its own predicate or clearly withheld until that predicate exists
- version/commit selection work is either implemented or explicitly deferred without misleading UI

## Live Testing After DB Reset

After the next clean DB reset and reingest, validate:

- repo lineage row exists and shows lineage metadata
- project snapshot rows exist under the repo lineage row
- project snapshots show the expected version/tag/commit labeling
- structural nav from repo -> project -> package -> block is stable
- dependency nav on package/block rows returns real neighbors
- graph exit returns to the correct structural position
- explorer remains responsive while sitting on large node-detail payloads
