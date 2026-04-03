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
- project snapshot lineage edges exist in Dgraph, but the explorer/query layer still behaves as if only the current snapshot matters.
- repo metadata detail still uses a synthetic overview path instead of a deliberate full lineage detail view.
- explorer lag still has local UI churn in addition to DB work.

## Progress Snapshot

### Completed Or Partially Landed

- added explicit `snapshot_*` fields to core node metadata and Dgraph schema
- split structural write/close paths so code now writes separate `version_*` and `snapshot_*` fields in several storage paths
- threaded snapshot selection through major explorer request types (`overview`, `node.full`, `refs.find`, `graph.nav`)
- added repo metadata -> project snapshot lineage edges in Dgraph storage writes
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

### Not Done / Still Wrong

- `version_*` semantics are still overloaded in multiple readers and metadata paths
- snapshot descriptors still carry ambiguous `VersionInt` semantics
- repo/project lineage is persisted but not yet modeled cleanly end-to-end in the core metadata API
- explorer repo metadata is still too synthetic
- historical overview and graph traversal are improved but not yet fully snapshot-pinned
- full metadata detail is improved but not yet proven to include every stored field end to end
- hot-path TUI churn is reduced but not proven gone

## Verification Log

- `mage fix`: passed
- `mage checkPkg ./internal/cli`: passed after updating stale query expectations to match the intended snapshot-aware traversal model
- `mage checkPkg ./internal/ingest/structural`: passed
- `mage checkPkg ./internal/ingest/activation`: passed
- `mage checkPkg ./internal/adapters/storage/dgraph`: passed
- `mage checkPkg ./internal/cli/tui`: passed
- first QA pass completed with concrete follow-up findings; not all follow-ups are resolved yet
- full `mage check` / `mage integration`: not run yet for the current state

## Current Focus

- finish the remaining live semantic gaps before broad repo gates:
  - remove remaining `version_*` / snapshot overloading in metadata and read paths
  - make repo metadata/project lineage a first-class modeled path, not a partially synthetic explorer special case
  - harden explorer root/back/snapshot pinning behavior and remaining lag hot paths
- complete QA review passes against the current code and update this file with findings before broad repo gates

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

### Performance And Regression Protection

- [ ] remove remaining local resize/tick/render churn
- [ ] keep hidden process/log work from perturbing explorer
- [ ] avoid unnecessary full-detail rerenders on harmless cursor/layout changes
- [ ] re-check old-good explorer flows after every major lineage change
- [ ] re-check old-good non-explorer ingest/update flows after every major lineage change

## Handoff Notes

- focused package checks are green for `./internal/cli`, `./internal/ingest/structural`, `./internal/adapters/storage/dgraph`, and `./internal/cli/tui`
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
