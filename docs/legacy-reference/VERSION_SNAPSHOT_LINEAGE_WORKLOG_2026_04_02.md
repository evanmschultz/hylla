# Version, Snapshot, And Explorer Lineage Worklog

Date: 2026-04-02

Scope:

- repair node-level version semantics so `version_*` means semver ordinal, not snapshot
- add explicit node-level snapshot interval fields
- add node-level commit-time filtering support
- preserve exact semver strings for display and selector round-trip
- keep repo metadata as the lineage root and surface project snapshots correctly in the explorer
- fix explorer snapshot browsing, metadata detail rendering, label cleanup, refresh-in-place, and remaining lag hot paths

## Working Rules

- this file is the active checklist and handoff log for this slice
- do not mark work complete just because a test can be made green
- preserve existing good behavior while repairing lineage semantics
- update this file whenever a meaningful implementation chunk lands, a review finds a real issue, or verification changes state

## Confirmed Current Problems

- `version_start` / `version_end` are still populated from ingest snapshot counters.
- repo metadata snapshot descriptors currently use snapshot counters as `VersionInt`.
- the schema already has `version_semver_str` and `version_timestamp`, but they are not driving node filtering.
- project snapshot lineage edges exist in the graph store, but the explorer/query layer still behaves as if only the current snapshot matters.
- repo metadata detail still uses a synthetic overview path instead of a deliberate full lineage detail view.
- explorer lag still has local UI churn in addition to DB work.

## Progress Snapshot

### Completed Or Partially Landed

- added explicit `snapshot_*` fields to core node metadata and graph-store schema
- split structural write/close paths so code now writes separate `version_*` and `snapshot_*` fields in several storage paths
- threaded snapshot selection through major explorer request types (`overview`, `node.full`, `refs.find`, `graph.nav`)
- added repo metadata -> project snapshot lineage edges in graph-store storage writes
- added repo/project lineage overview query support
- added initial explorer snapshot-aware cache identity and repo metadata rendering improvements
- added initial in-place explorer refresh after ingest/update
- fixed one live snapshot bug in `internal/cli/ingest_ids.go` where snapshot lookup still used `version_*` fallback incorrectly
- changed semver derivation so pseudo-versions are no longer treated as semver ordinals by default
- stopped new snapshot ledger writes from stuffing snapshot numbers into `SnapshotEntry.VersionInt`
- updated duplicate-ingest guardrails and update planning to read snapshot lineage from `SnapshotValue()`
- made source/global `refs.find` and `graph.nav` filters snapshot-aware instead of silently widening to latest
- expanded repo overview metadata selection to include additional stored lineage fields needed by explorer detail
- made overview reloads preserve the selected historical snapshot more reliably instead of always defaulting to latest
- added explicit root escapes for `project snapshots -> repo metadata -> artifacts`
- removed one remaining raw `github.com/` leak from graph empty-state detail
- replaced ad hoc prerelease string ordering with canonical semver comparison in tag selection
- stopped `{` / `}` from mutating stale graph traversal state when the selected row cannot traverse dependencies
- made graph refresh-in-place recompute dependency edges from the anchored graph root instead of replaying stale `navEdge`
- narrowed app-level same-screen size invalidation to the chat workspace so explorer/layout churn is reduced without breaking full-screen redraws elsewhere
- added targeted TUI regression tests for unsupported graph-nav rows, graph refresh edge recomputation, and same-screen invalidation rules
- changed structural `[` / `]` from graph mode to act on the selected frontier node instead of the anchored graph root
- changed structural parent re-entry to use real `code.contains` inbound traversal for package/block rows instead of overview reload hacks
- stopped process-log viewport resize work from rerunning when width and height are unchanged
- made local structural back restore the previously selected parent row instead of dropping to the first available item after pop
- added app-level coverage for same-instance process-log -> conversation transitions so explorer sizing stays alive when the workspace remains on the same chat screen instance
- made graph-mode snapshots capture and restore the real structural context instead of only the list mode plus row key
- cleared stale graph navigation payload state when graph mode exits and when empty graph frontiers rebuild the list
- made graph-mode structural `[` / `]` prefer the selected frontier row and fall back to the anchored root only when the frontier is empty
- switched graph-mode structural parent reloads from overview hacks to explicit inbound `code.contains` traversal for package/block rows
- captured and restored structural root/context/history/detail offset when entering and leaving graph mode so graph browsing no longer drops the explorer onto unrelated roots
- changed repo overview structure mode so the root frontier now keeps the repo lineage row and project snapshots together instead of forcing a second synthetic project-snapshot dataset
- changed structural `[` at the repo root so selecting a project snapshot returns to the repo metadata row locally before leaving overview
- taught repo metadata/project snapshot rendering to accept both `project_snapshots` and `repo_project_snapshots` payload shapes so the explorer cannot silently drop project snapshots when the raw response uses the stored field name
- added a stable-process-row fast path so log ticks stop rebuilding the process sidebar when nothing visible actually changed
- reran `mage checkPkg ./internal/cli/tui` on the current uncommitted diff after the latest graph-root fallback and viewport refresh changes; it still passes

### Not Done / Still Wrong

- `version_*` semantics are still overloaded in multiple readers and metadata paths
- snapshot descriptors still carry ambiguous `VersionInt` semantics
- repo/project lineage is persisted but not yet modeled cleanly end-to-end in the core metadata API
- explorer repo metadata is still too synthetic
- historical overview and graph traversal are improved but not yet fully snapshot-pinned
- full metadata detail is improved but not yet proven to include every stored field end to end
- hot-path TUI churn is reduced but not proven gone
- `{` / `}` dependency traversal still becomes unreliable after some refresh/root transitions
- explorer root/back behavior still bounces between artifacts and repo overview more often than intended
- repo metadata is still presented through a synthetic structural-root flow instead of a clean first-class lineage mode
- package-back from graph mode now exits graph mode cleanly, but the exact intermediate selected lineage root row still depends on the current synthetic repo-metadata/project-root modeling

## Verification Log

- `mage fix`: passed
- `mage checkPkg ./internal/cli`: passed after updating stale query expectations to match the intended snapshot-aware traversal model
- `mage checkPkg ./internal/ingest/structural`: passed
- `mage checkPkg ./internal/ingest/activation`: passed
- `mage checkPkg ./internal/adapters/storage/graphstore`: passed
- `mage checkPkg ./internal/cli/tui`: passed
- `mage checkPkg ./internal/cli/tui`: passed again after landing graph-nav stale-state and same-screen invalidation fixes
- `mage fix`: passed again after the latest graph-mode structural fallback and process-log churn changes
- `mage checkPkg ./internal/cli/tui`: passed again after adding app-level same-instance coverage plus graph-mode empty-frontier/backtracking regressions
- `mage checkPkg ./internal/cli/tui`: passed again after structural-back selection restore and graph-mode selected-frontier reanchor fixes
- `mage fix`: passed again after graph-state teardown and structural-snapshot restore changes
- `mage checkPkg ./internal/cli/tui`: passed again after graph-state teardown and structural-snapshot restore changes
- runtime log pass after the latest TUI fixes: completed; artifacts/overview root transitions and synthetic repo-root behavior are still the main live risks
- `mage fix`: passed again after repo-root structure frontier cleanup
- `mage checkPkg ./internal/cli/tui`: passed again after repo-root structure frontier cleanup
- `mage fix`: passed again after repo-project snapshot payload fallback plus stable process-row fast path
- `mage checkPkg ./internal/cli/tui`: passed again after repo-project snapshot payload fallback plus stable process-row fast path
- `mage check`: passed on the current tree
- `mage integration`: passed on the current tree
- `mage check`: passed again on the exact final tree after the last root-frontier fallback fix
- `mage integration`: passed again on the exact final tree after the last root-frontier fallback fix
- first QA pass completed with concrete follow-up findings; not all follow-ups are resolved yet
- broad repo gates are green on the current tree; final live dogfood validation is still pending

## Current Focus

- broad repo gates are green; the next step is live dogfood validation after DB reset/reingest
- during live validation, specifically re-check:
  - repo root/back behavior after ingest/update refresh-in-place
  - `{` / `}` stability after lineage-root transitions
  - remaining process-log churn while ingest logs are open
- after live validation, the remaining architectural work is still:
  - remove the remaining `version_*` / snapshot overloading in metadata and read paths
  - make repo metadata/project lineage a first-class modeled path, not a partially synthetic explorer special case
  - harden explorer root/back/snapshot pinning behavior and remaining lag hot paths

## Review Findings To Carry Forward

### Review 1: Semantics And Storage

- `SnapshotEntry.VersionInt` and `SnapshotDescriptorEntry.VersionInt` still mean different things
- activation still writes snapshot numbers into descriptor/version-ish fields
- semver ordering currently uses ad hoc compare logic in places and should be unified around canonical semver rules
- query readers still blur `version_*` and `snapshot_*` through compatibility fallbacks
- repo metadata -> project snapshot edges are stored, but not round-tripped in the core metadata model
- commit-time lineage should use explicit `commit_timestamp_start` / `commit_timestamp_end`, not overloaded `version_timestamp`

### Review 2: Explorer And Snapshot Pinning

- overview reloads can still snap historical browsing back to latest
- source/global graph nav still leaks latest rows instead of the selected snapshot in some paths
- repo metadata remains a synthetic root row instead of a first-class lineage target
- full metadata detail is not actually full because the overview query omits stored metadata fields
- root/back structural behavior is still incomplete for repo metadata and project snapshot lists
- graph-to-structure re-anchor is still too weak for deep nodes
- user-facing labels still leak raw ids in some fallback/empty states
- remaining lag likely still includes local tick/render churn, not just DB latency

### Review 3: First QA Pass After Initial Fixes

- fixed since earlier reviews:
  - live snapshot-ledger writes no longer stuff snapshot numbers into `SnapshotEntry.VersionInt`
  - duplicate-ingest guardrails and update snapshot lookups now read `SnapshotValue()`
  - source/global refs/nav now honor the selected snapshot
  - repo overview metadata selection now includes more stored lineage fields
  - overview reloads now preserve an explorer-level lineage snapshot pin more reliably
  - `[` now has explicit root escapes for `project snapshots -> repo metadata -> artifacts`
  - one remaining raw `github.com/` leak in graph empty-state detail was removed
  - semver tag ordering now uses canonical semver comparison instead of lexical prerelease comparison
- still open after QA:
  - repo metadata is still a synthetic structural row instead of a first-class lineage detail target
  - full node detail still lands asynchronously with a loading placeholder first
  - descriptor compatibility still leaves `SnapshotDescriptorEntry.VersionInt` semantically muddy
  - repo metadata -> project snapshot lineage is still persisted more cleanly than it is modeled
  - remaining lag likely still includes periodic tick/process churn and render-path diagnostics

### Review 4: Second QA Pass

- fixed since review 3:
  - repo metadata -> project snapshot lineage is now exposed through the core metadata load path
  - repo project snapshots are now ordered by commit-time start (`version_timestamp`) instead of pure snapshot number in the overview query
  - activation tests no longer bless the old `SnapshotEntry.VersionInt == snapshot` contract
- still open after QA:
  - repo metadata is still rendered as a synthetic structural root row in the explorer
  - historical graph-to-structure re-anchor is still weaker than a true explicit parent-chain rebuild
  - `SnapshotDescriptorEntry.VersionInt` is still semantically muddy because descriptor compatibility and semver ordinal share the same field
  - live reader compatibility fallbacks from `snapshot_*` to `version_*` still exist in normal query/storage paths
  - commit-lineage start is still represented as `version_timestamp` instead of an explicit `commit_timestamp_start`
  - activation/enrichment task DTO naming still carries snapshot semantics under `VersionStart`

### Review 5: Live Runtime Log Pass After Reingest

- live Hylla MCP data confirms repo metadata -> project snapshot lineage edges exist and round-trip for `laslig` and `autent`
- `laslig` repo metadata contains two project snapshots ordered by commit timestamp:
  - `v0.2.4`: `snapshot_start=2`, `version_start=8408832`
  - `v0.2.3`: `snapshot_start=1`, `version_start=8404736`
- explorer auto-refresh after ingest/update is firing, but the root/back flow still bounces between `artifacts` and `overview` in some sessions
- `{` / `}` can still leave stale graph state behind:
  - unsupported rows mutate graph direction without issuing a valid traversal
  - refresh-in-place can reissue graph traversal from stale `navEdge` state instead of recomputing from the anchored root
- repo metadata is still the only root-row item in overview mode; project snapshots only appear after explicit `]`
- repeated `ensure-viewport` logs show the explorer body oscillating between heights `44` and `51` on the same session, which points to remaining local layout churn in addition to backend latency
- the remaining churn likely includes app-level same-screen resize passes, not just DB or MCP work

### Review 6: Post-Reingest TUI Follow-Up

- package-scoped TUI verification is still green after the latest graph/root fixes, but the remaining live risk is structural re-entry after graph browsing rather than the dependency query itself
- the prior graph-mode implementation still used the anchored graph root for structural `[` / `]` transitions in some paths; this explains the user-visible “works sometimes” behavior after selecting a frontier node
- the prior graph-mode parent restore also still used overview reload hacks for package/block parents, which was weaker than a real `code.contains` inbound query and lost the actual parent chain
- process-log churn in live logs still included repeated same-size viewport resizes while ingest logs were open; that is local UI work, not DB latency

### Review 6: Live Runtime Log Pass After Latest TUI Fixes

- focused TUI package verification is green on the current diff, but runtime logs still show a few live behavior gaps that are not fully covered by the current tests
- graph mode is materially better on package/block nodes:
  - live logs show inbound graph traversal on `laslig/examples/all/runArgs` returning a non-empty frontier and loading `node.full` correctly for the selected frontier row
- graph/root transitions are still brittle in some sessions:
  - after leaving graph mode, the explorer can bounce `artifacts -> overview -> artifacts -> overview` instead of settling cleanly on the intended structural root
  - repo overview still lands on a single repo-lineage row by default, so project snapshots remain hidden behind explicit `]`
- the remaining `{` / `}` risk is now mostly stale anchored-root behavior across root transitions rather than generic graph-nav failure:
  - unsupported roots must not poison the next traversal direction/edge
  - refresh-in-place must keep recomputing dependency edges from the live anchored root or selected frontier row
- remaining local churn is still visible in the logs:
  - repeated `tui process log viewport resized` entries continue while the process logs view is active
  - app-level repaint coverage still needs to prove same-instance workspace transitions preserve chat/explorer sizing without starving redraws elsewhere

### Review 7: Focused Explorer Hot-Path Follow-Up

- fixed since review 6:
  - structural `[` / `]` in graph mode now prefer the selected frontier row and only fall back to the anchored root when the frontier is empty
  - structural back from graph-selected package/block nodes now rebuilds the intended parent frontier instead of replaying stale graph-root state
  - process-log sync no longer resizes the viewport on every tick when the log pane dimensions are unchanged
  - the TUI tests now cover one real same-instance `App.Update(...)` workspace transition, graph refresh fallback from unsupported roots, and graph backtracking from empty frontiers
- still open after review 7:
  - repo metadata is still too synthetic in the explorer and still needs a cleaner first-class lineage presentation
  - root/back behavior still needs one more fresh runtime log pass after reingest to prove the `artifacts <-> overview` bounce is actually gone
  - broader repo gates (`mage check`, `mage integration`) and final QA passes are still outstanding

### Review 8: Graph-State Cleanup QA

- fixed since review 7:
  - empty graph frontiers now reset the list selection instead of keeping a stale cursor index
  - graph-mode teardown now drops stale navigation payload state when leaving graph mode
  - the pre-graph snapshot now restores the structural root, context, history, lineage snapshot, and detail offset instead of only the list mode plus selection key
- still open after review 8:
  - repo metadata is still presented as a synthetic structural root row instead of a first-class lineage mode
  - root/back still needs one more live validation pass after reingest to prove the artifacts/overview bounce is gone
  - the broad repo gates and final live dogfood pass are still pending

### Review 9: Latest Runtime Log Pass Before Broad Gates

- the latest focused runtime log read still shows the explorer root path bouncing between `Loading artifacts...` and `Loading artifact overview...` in sessions that pass through the synthetic repo-metadata root
- the remaining `{` / `}` reliability risk now looks concentrated in root-transition and re-anchor behavior, not generic dependency-query failure on normal package/block rows
- process-log resize spam is still visible while ingest logs are open; some of it is expected because the log body is still growing, but the explorer fixes must continue to avoid letting hidden log work perturb explorer layout
- the next broad gates must run on the tree that includes:
  - graph-state teardown clearing stale navigation payloads
  - empty-frontier cursor reset
  - selected-frontier structural re-entry
  - structural parent reload via inbound `code.contains`

### Review 10: Final Pre-Gate Runtime Log Read

- live logs still show one remaining synthetic-root weakness:
  - refresh and root transitions can still alternate `Loading artifacts...` and `Loading artifact overview...` while the explorer is sitting on the repo-metadata root path
- the current runtime evidence points to the repo-metadata/project-snapshot root flow, not package/block dependency queries, as the main remaining `{` / `}` reliability risk
- normal package/block dependency traversals are materially healthier now:
  - recent logs show non-empty dependency frontiers and successful `node.full` loads for selected frontier rows
- process-log churn is still measurable while ingest logs are active:
  - repeated `tui process log viewport resized` lines continue in the live log
  - some resize work is legitimate because the log body is growing, but the chat/process tick path still needs one more guard so it does not perturb explorer responsiveness more than necessary
- before broad repo gates, the next implementation pass must:
  - harden the repo-metadata/root refresh path so refresh-in-place cannot bounce between artifacts and overview
  - keep graph-mode structural re-entry stable when the current root is repo metadata or one project snapshot row
  - trim any remaining process/log tick work that does not change visible dimensions or visible process selection

### Review 11: Repo-Root Frontier Cleanup

- landed after review 10:
  - repo overview structure mode now renders the repo lineage row and project snapshots in one frontier
  - structural `]` on the repo row now advances selection into the first project snapshot locally instead of swapping datasets
  - structural `[` on a root project snapshot now restores the repo metadata row locally before leaving overview
- still open after review 11:
  - live runtime validation still needs to confirm the artifacts/overview bounce is actually gone after reingest
  - the remaining process-log tick churn still needs one more live check after the next broad gates

### Review 12: Broad Gate Verification

- `mage check` passed on the current tree
- `mage integration` passed on the current tree
- the remaining acceptance risk is now live runtime behavior after DB reset/reingest, not deterministic or live Mage coverage

### Review 13: Final QA After Broad Gates

- one final reviewer confirmed the worklog is still honest that the broader semver/snapshot/commit migration is incomplete even though the current TUI/runtime slice is green
- one final reviewer found a real gap in the latest repo-root fix:
  - root-level `[` restore originally only handled `project` rows
  - overview can still fall back to `metadata + package` or `metadata + block`
  - that gap is now fixed and covered with a dedicated regression test
- the remaining acceptance risk is still live runtime behavior after DB reset/reingest, not the current deterministic or live Mage gates

## Implementation Checklist

### Data Model And Storage

- [ ] make `version_*` semver-only everywhere
- [ ] make `snapshot_*` snapshot-only everywhere
- [ ] remove live reader fallbacks that treat `version_*` as snapshot lineage
- [ ] add explicit `commit_timestamp_start`
- [ ] keep `commit_timestamp_end`
- [ ] keep `commit_membership` for exact hash membership
- [ ] round-trip repo metadata -> project snapshot lineage through a real core DTO/model
- [ ] ensure repo metadata and project nodes expose all intended lineage/version fields

### Semver And Commit Semantics

- [ ] replace ad hoc semver compare/order logic with one canonical rule set
- [ ] implement deterministic semver ordinal encoding for normalized canonical semver
- [ ] keep `version_semver_str` as exact canonical display/selector value
- [ ] ensure unchanged older nodes remain visible for later semver selectors
- [ ] confirm untagged commits do not incorrectly open semver intervals
- [ ] separate commit-time filtering from semver filtering

### Explorer And TUI

- [ ] make repo metadata a first-class lineage detail target, not a fake code node
- [ ] show all repo metadata fields in markdown and raw JSON
- [ ] surface all project snapshots for a repo lineage, not just latest
- [ ] give project snapshot rows stable identities that include snapshot/version context
- [ ] keep explorer overview/node/refs/graph requests pinned to the selected snapshot/version/commit
- [ ] make structural parent transitions explicit:
  - [ ] project snapshot list -> repo metadata
  - [ ] repo metadata -> artifacts
  - [ ] package -> project snapshot
  - [ ] block -> package
- [ ] keep `{` / `}` dependency-only
- [ ] strip `github.com/` and namespace prefixes from all user-facing labels
- [ ] preserve selection, history, and scroll on ingest/update refresh
- [ ] keep full node detail visible by default instead of dropping to placeholder summaries
- [ ] make `{` / `}` stable across refreshes, root transitions, and unsupported row types
- [ ] stop same-screen layout updates from forcing unnecessary explorer resize churn

### Performance And Regression Protection

- [ ] remove remaining local resize/tick/render churn
- [ ] keep hidden process/log work from perturbing explorer
- [ ] avoid unnecessary full-detail rerenders on harmless cursor/layout changes
- [ ] re-check old-good explorer flows after every major lineage change
- [ ] re-check old-good non-explorer ingest/update flows after every major lineage change

## Handoff Notes

- focused package checks are green for `./internal/cli`, `./internal/ingest/structural`, `./internal/adapters/storage/graphstore`, and `./internal/cli/tui`
- the current source already contains partial semver/snapshot split work across storage, ingest, MCP, and TUI paths; do not revert it blindly
- do not claim the repo/project lineage work is done until live browsing can show multiple project snapshots for one artifact branch without snapping back to latest
- do not claim semver work is done until `version_*` is no longer carrying snapshot numbers anywhere in live paths

## Intended Semantics

- `version_*` means user-facing version semantics.
- `snapshot_*` means ingest/activation snapshot lineage semantics.
- git historical ordering uses commit timestamp.
- exact commit hash membership remains directly queryable on nodes.

## Agreed Filtering Model

For one selected semver `V`:

- include nodes where `version_start <= ord(V)` and `version_end >= ord(V)`
- this includes older still-valid nodes that were not changed in `V`
- use `definition_version_start/end` for content-change-specific queries

For one selected snapshot `S`:

- include nodes where `snapshot_start <= S` and `snapshot_end >= S`

For one selected commit hash `C`:

- exact lookup uses `commit_membership`
- ordered historical filtering uses commit timestamp intervals

## Proposed Node-Level Fields

Shared code-node fields:

- `version_start`
- `version_end`
- `version_semver_str`
- `snapshot_start`
- `snapshot_end`
- `snapshot_introduced`
- `introduced_commit`
- `commit_timestamp_start`
- `commit_timestamp_end`
- `definition_version_start`
- `definition_version_end`
- `definition_commit_start`
- `definition_commit_end`
- `latest_commit`
- `commit_membership`

Repo metadata lineage fields:

- keep `snapshot_ledger`
- keep `ingest_snapshot_ledger`
- keep `snapshot_descriptors`
- keep `repo_project_snapshots`
- store version descriptor tuples for user-facing selectors

## Semver Ordinal Plan

Current tracked docs preserve the semantics but not the old encoding formula.
If the original formula is gone, implement a deterministic reversible ordinal
for normalized versions plus the canonical semver string.

Recommended encoding:

- normalize to canonical semver string
- encode `major`, `minor`, `patch`, and normalized prerelease family into one sortable int64
- retain `version_semver_str` for exact round-trip and display

Filtering uses the int ordinal.
Display and exact selection use the canonical semver string.

## Explorer Behavior To Finish

- repo metadata is a lineage detail view, not a fake code node
- repo metadata should show all lineage metadata in markdown and raw JSON
- repo metadata should descend into all project snapshots for the artifact branch
- project snapshot rows must have stable identities that include snapshot/version context
- explorer requests must stay pinned to the selected snapshot/version/commit
- `[` from a project snapshot list returns to repo metadata
- `[` from repo metadata returns to artifacts
- `{` / `}` remain dependency navigation, not lineage navigation
- all labels strip `github.com/`
- artifact panel title stays `Explorer`
- ingest/update refreshes explorer data in place without moving the page

## Remaining Performance Fixes

- do not reintroduce double sizing loops
- do not rebuild viewport content during harmless layout passes
- do not resize hidden process-log viewports while explorer is active
- do not force expensive detail rerenders when content and width are unchanged

## Verification And QA

- [x] run focused package verification where useful
- [ ] perform multiple QA reviews before finalizing
- [ ] run `mage check`
- [ ] run `mage integration`
- [ ] inspect TUI behavior live after DB reset/reingest
- [ ] update this worklog with outcomes before final commit
