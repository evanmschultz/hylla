# TUI Graph Explorer Consensus

Date: 2026-04-01

## Confirmed Problems

- Explorer slowdown and intermittent freezing came from avoidable UI churn, not graph traversal correctness.
- Explorer still has a remaining app-level resize loop that causes repeated full detail re-renders and visible lag/freezing.
- Structural `]` still records history on leaf nodes with no structural children.
- Structural `[` still behaves too much like a generic "back" action instead of a strict structural "up" action.
- The default right-pane inspector still falls back to `Selected node` summary markdown instead of loading full node detail by default.
- Full graph navigation exists in the service layer and action modal, but not as a first-class browser workflow.
- Explicit graph mode currently stacks every `{` or `}` toggle into history, so `Esc` behaves like repeated back presses instead of leaving graph mode immediately.
- Graph mode currently includes the root node in the rendered frontier, which makes inbound and outbound graph traversal look empty or misleading.
- Graph traversal currently hardcodes `code.depends_on`, which is wrong for package rows that need `code.depends_on_package`.
- The explorer does not surface the stored project root and repo metadata in a first-class way, even though both already exist in Dgraph.
- The explorer has no way to choose a historical snapshot/version/commit for graph browsing.
- The sidebar session title still says `Graph explorer (local)` instead of the simpler `Explorer`.

## Confirmed Root Causes

### UI Slowness

- The earlier major slowdown was caused by rebuilding the process list on every Bubble Tea message.
- Some idle churn still remains because the periodic log tick still rebuilds process list state and resizes the process-log viewport even while the user is focused on explorer view.
- This creates unnecessary layout work and contributes to the remaining "slow" feeling.
- There is also a separate app-level layout bug: `App.applyScreenSize()` currently calls `SetSize()` twice per pass, which makes the explorer alternate between two heights and re-render large markdown detail buffers repeatedly.
- The logs show the exact oscillation pattern: `chat_body_height=51` then `44`, repeatedly, with the same selected node and large `detail_chars` counts.

### Structural Nav Boundary Bug

- Structural descend currently pushes structure history before confirming that the next frontier contains child rows.
- As a result, repeated `]` presses on a leaf create bogus history entries.
- Then `[` has to walk back through those bogus entries.

### Wrong Inspector Default

- The right pane currently shows lightweight row summary markdown unless `node.full` was explicitly opened or already cached.
- That makes the resting explorer view feel incomplete and inconsistent.

### Graph Mode State Bug

- The current graph mode stores a stack of prior graph frontiers while toggling between `{` and `}`.
- That makes `Esc` unwind one synthetic direction toggle at a time instead of acting as a clean "leave graph mode" command.
- The current implementation also renders the root node as part of the frontier because the backend includes it in `graph.nav` results and the explorer does not filter it out.

### Graph Edge Selection Bug

- Graph traversal currently uses `code.depends_on` for every selected row.
- That works for block-level nodes, but not for package rows.
- Package graph traversal should use `code.depends_on_package`.

### Project And Repo Metadata Surfacing Gap

- The project node already exists in the graph as a versioned `code.Project` node.
- The repo metadata row already exists in the graph as `artifact.Metadata`, with snapshot ledgers, snapshot descriptors, enrichment state, and run-cost rollups.
- The explorer currently does not surface the metadata row as a first-class root entry, and its structural root selection currently comes only from overview `projects`, then `packages`, then `blocks`.
- The project node is structural today, not a dependency target. It currently uses `code.contains` to packages, and there are no inbound `code.depends_on` or `code.depends_on_package` edges into it.

### Version Semantics Clarification

- Current implementation treats `version_start` / `version_end` as snapshot interval bounds.
- That is not the intended design.
- Intended design decision:
  - `version_*` fields are for user-facing version semantics
  - `snapshot_*` fields are for ingest/activation snapshot lineage
- In other words, current code drifted into using the wrong names and the wrong filtering dimension.
- Node rows also already store additional node-level commit/version metadata:
  - `introduced_version`
  - `introduced_commit`
  - `definition_version_start`
  - `definition_version_end`
  - `definition_commit_start`
  - `definition_commit_end`
  - `latest_commit`
  - `commit_membership`
- Branch metadata separately stores snapshot descriptors with:
  - `commit`
  - `latest_tag`
  - `latest_release`
  - `module_version`
  - `git_describe`
- This means the data model is currently split:
  - snapshot interval filtering lives on node `version_*` fields today
  - semver/tag/module-version descriptors live on branch metadata
  - commit membership lives on nodes

### Version/Commit Filtering Design Mismatch

- This split does **not** match the original design goal for node-level one-query filtering by user-facing version or git selector.
- The intended design is:
  - user chooses semver/tag/module-version or git hash
  - the system converts that selector into queryable node-level interval/filter state
  - Dgraph can answer "show me nodes relevant to autent v0.1.1" or a git commit using field filters alone
- Current implementation only fully supports snapshot-based interval filtering at query time.
- Git filtering is only partially represented through `commit_membership` and definition/introduced commit fields.
- Semver/tag/module-version are **not** currently stored on nodes in a way that supports one-call node filtering across search/nav/node-full.
- The Dgraph schema already reserves `version_semver_str` and `version_timestamp`, which suggests this direction was started in schema but never completed in ingest/storage/query code.
- `commit_membership` is already indexed and queryable for exact hash membership, but there is no populated node-level semver field and no populated node-level commit-order/timestamp field today.
- Historical git ordering should be based on commit timestamp, not lineage ordinal, because older commits or versions can be ingested after newer ones.
- Version-tagged ingests still resolve and persist the concrete commit hash, so commit-level node filtering should remain available even when the ingest was initiated from a version selector.

## Consensus Fixes

### 1. Keep Structural Browsing First-Class

- Structural browsing remains the default explorer mode.
- `]` means structural down.
- `[` means structural up.
- `/` keeps focusing search/input, not row filtering.

### 2. Make Structural Nav Strict At Boundaries

- If the selected structural node has no structural children, `]` does nothing.
- If the current structural position is already at the top-most structural level, `[` should not fabricate history.
- Structural nav must be based on real parent/child movement, not generic dataset backtracking.

### 3. Replace "Selected Node" As The Resting Default

- Selecting a node should automatically load and show full node detail in the right pane.
- The lightweight summary can exist only as a temporary loading state while `node.full` is in flight.
- The default inspector should show full metadata, relations, markdown sections, and raw view toggle support.

### 4. Reduce Remaining Idle Churn

- Stop refreshing process/sidebar state when nothing relevant changed for the current view.
- Avoid resizing process-log viewports while the user is sitting in explorer mode.
- Keep explorer rendering and inspector updates focused on real state transitions only.
- Fix the app-level size loop so the active screen is sized once per frame with the final available height, not twice.
- Add caching for rendered node detail so large markdown panes are not rebuilt on every harmless resize/layout tick.

### 5. Expose Full Graph Traversal As A Real Browser Workflow

- Inbound and outbound dependency traversal should be explorable from the selected node.
- This should support:
  - dependents of a node
  - dependencies of a node
  - references/callers where appropriate
- This must be browserable with history, not hidden only behind the actions modal.

### 6. Surface Root-Level Repo Entities Explicitly

- The structural browser root should show the real `code.Project` node first when it exists.
- The explorer should also expose one first-class repo metadata entry backed by `artifact.Metadata`.
- The metadata entry should open rich detail showing:
  - current snapshot
  - ingest snapshot
  - snapshot ledger
  - snapshot descriptors
  - enrichment mode/status/error
  - run/cost rollups
  - processed-at and ingest progress state

### 7. Add Explorer Version Selection

- The explorer should let the user choose a browsing snapshot/version from stored branch metadata.
- User-facing selectors should be based on commit/tag/module-version/git-describe descriptors, not raw snapshot integers alone.
- User-facing selectors should still come from branch metadata and snapshot descriptors.
- But explorer filtering should execute against node-level version/commit fields in one query, not through a project-metadata lookup followed by separate node queries.

### 8. Restore Node-Level Version/Git Filtering

- The graph should support one-query node filtering by user-facing version or git selector.
- Exact commit filtering should keep using indexed `commit_membership`.
- Range-style historical filtering should not depend only on branch metadata lookups.
- Node rows should carry enough populated fields to answer:
  - "show me nodes relevant to v0.1.1"
  - "show me nodes relevant to commit X"
  - "show me nodes introduced after Y"
  - "show me nodes whose current definition predates Z"

Recommended repair:

- Rename the model so it matches intended semantics:
  - `version_start` / `version_end` should represent user-facing version interval semantics
  - snapshot lineage should use explicit `snapshot_*` fields instead
- Add or finish node-level selector fields for user-facing filtering:
  - semver/tag/module-version string
  - semver ordinal start/end for interval filtering
  - commit timestamp start/end for historical commit filtering
  - exact commit membership for hash membership queries
- Keep concrete commit hash metadata on nodes and descriptors even when ingest was initiated by version/tag.

Implication:

- This is not just a TUI fix.
- It is a schema + ingest + activation + query-plumbing correction.

### 9. Simplify Chrome

- Graph mode should say `Dependents` for inbound dependency traversal.
- Graph mode should say `Dependencies` for outbound dependency traversal.
- The singleton chats-panel title should be `Explorer`, without `(local)`.

## Recommended Navigation Model

### Structural Mode

- Structural mode should behave like a tree browser, not a generic back stack.
- `]` descends into structural children.
- `[` moves to the structural parent.
- At the top structural frontier, `[` should move to the artifact overview scope if that overview is the true structural parent context.
- At the artifact overview/root scope itself, `[` becomes a no-op.

### Graph Mode

- Full graph traversal should be a separate explicit mode anchored on the currently selected node.
- Once graph mode is entered, the left pane becomes a graph frontier browser rather than a structural frontier browser.
- Graph mode should be anchored on one root node, not driven by a toggle history stack.
- The chrome must clearly show:
  - current mode
  - root node
  - edge type
  - direction
  - scope
  - depth
- `Esc` should leave graph mode immediately in one keypress and restore the structural position that was active before graph mode was entered.
- The root node must be filtered out of the graph frontier rows shown in the list pane.
- If there are no neighbors after filtering, the explorer should show an explicit empty-state message rather than re-listing the root node.

## Recommendation On Keys

Recommendation: keep `[` and `]` structural-only at all times.

Reasoning:

- Those keys were already established as structural up/down and now have strong user expectation.
- Reusing them for graph inbound/outbound based on hidden mode would make the mental model much less predictable.
- Structural browsing and graph traversal are related, but they are not the same operation.
- Structural `[` should mean "parent" rather than "history back".

Recommended graph-nav entry:

- Use an explicit key to enter graph mode from the selected node.
- After entering graph mode, use dedicated graph controls rather than overloading structural brackets.

Suggested graph keys:

- `}`: open outbound graph frontier from the selected node
- `{`: open inbound graph frontier from the selected node

## Next Slice: Dgraph Instance-Aware Explorer

### Problem

- The local operator CLI already manages named Docker-backed Dgraph instances.
- The TUI does not yet make those instances explicit enough.
- The current CLI examples use `fantasy`, which sounds like project content, not a local database instance.
- The explorer currently behaves like one singleton browser attached to one graph scope, rather than a live set of explorer sessions attached to the available local Dgraph instances.

### Current Capability

- The CLI can already create, list, stop, destroy, and tail named local Docker-backed Dgraph instances.
- The TUI already has Dgraph start/create flows and graph-scope cycling support.
- The explorer does not yet auto-open one session per local Dgraph instance.
- The explorer does not yet automatically add or remove sessions when local Dgraph instances appear or disappear.

### Agreed UX Direction

- Help text and examples must make it explicit that these names refer to local Docker-backed Dgraph database instances.
- Example names should be neutral and obviously infrastructural, such as `example_db` or `ex_db`, not project-flavored names.
- The TUI should clearly expose which Dgraph instance each explorer session is attached to.
- The TUI should open one explorer session per available Dgraph instance on startup.
- If a new Dgraph instance is created from CLI, TUI, or MCP while the app is running, the explorer list should auto-add a session for it.
- If a Dgraph instance is destroyed or disappears, the corresponding explorer session should auto-remove cleanly.
- Switching the active explorer between databases should be cheap and explicit, not hidden behind generic graph-scope cycling.

### Implementation Notes

- Keep explorer sessions keyed by stable Dgraph instance identity, not by ephemeral render order.
- Treat Dgraph instance inventory changes as data updates, not as reasons to rebuild every explorer pane.
- Session creation and removal must preserve focus predictably and avoid synthetic history entries.
- The explorer header and sidebar title should clearly show the instance name and avoid ambiguous "graph local" wording where the database instance is the more important identity.

### Anti-Regression Notes

- Do not reintroduce app-level double `SetSize()` loops.
- Do not resize or rebuild explorer detail during harmless render passes.
- Do not let hidden process-log maintenance resize viewports while explorer view is active.
- Do not treat mode toggles as navigational history when the intended behavior is a one-shot mode switch.
- Do not derive layout or session identity from transient list ordering.
- `Esc`: leave graph mode and return to the current structural location

Confirmed final key choice:

- `[` and `]` stay structural-only
- `{` and `}` are graph inbound and outbound
- `Esc` always exits graph mode immediately

Why this is the best tradeoff:

- It preserves the strong structural browser contract.
- It makes inbound vs outbound graph traversal explicit.
- It avoids the ambiguity of "what does `[` mean right now?"
- It lets the header/help text cleanly explain the current mode.

## Alternative Model Considered

- Use `[` and `]` differently depending on whether the explorer is in structural mode or graph mode.

Why this is weaker:

- It is harder to discover.
- It makes mistakes more likely at mode boundaries.
- It overloads the same keys with incompatible meanings: parent/child vs inbound/outbound.

## Concrete Next Implementation Steps

1. Change structural state so it represents a parent chain, not a generic list-mode back stack.
2. Do not push structural history when `code.contains` returns no children.
3. Make structural `[` climb to parent scope, then artifact overview, then stop.
4. Auto-request `node.full` on selection change and make full detail the default right-pane content.
5. Replace stacked graph history with one anchored graph root plus one stored structural return snapshot.
6. Filter the root node out of graph frontiers and show explicit empty-state text when no neighbors remain.
7. Infer graph edge type from the selected row, including `code.depends_on_package` for package nodes.
8. Add explicit graph entry keys and graph-mode chrome/help text.
9. Remove the remaining periodic process-log resize churn while explorer is active.
10. Fix `App.applyScreenSize()` so the active screen is sized once with the final available height.
11. Let structural `[` and `]` re-anchor structure from the selected graph-frontier node instead of refusing to operate in graph mode.
12. Surface the stored `code.Project` root and one repo-metadata entry at the explorer root.
13. Add explorer version/commit selection backed by branch metadata and snapshot descriptors.
14. Restore node-level user-facing version/git filter fields and teach ingest/storage to populate them.
15. Introduce explicit node-level snapshot lineage fields so snapshot bookkeeping no longer overloads `version_*`.
16. Extend search/nav/node-full/overview request plumbing to accept optional version/commit selector filters.
17. Rename dependency chrome to `Dependents` and `Dependencies`, and rename the session title to `Explorer`.

## Data-Model Recommendation

- Align field names with intended semantics.
- `version_*` should mean user-facing version lineage, not ingest snapshot lineage.
- Snapshot lineage should move to explicit `snapshot_*` fields on nodes.
- Keep semver/tag/release/module-version descriptors in branch metadata too, because they remain the canonical lineage lookup source and picker source.
- Add separate project-level dependency predicates if we want first-class non-code dependency traversal from the project root.

Recommended direction:

- `code.depends_on` stays for code blocks.
- `code.depends_on_package` stays for package/package dependencies.
- Add a project-scoped dependency relation rather than forcing the project node into `code.depends_on`.
- That relation should cover:
  - internal package dependencies rolled up to the project level
  - third-party module dependencies from `go.mod`
  - future non-code/document-level project dependencies without pretending they are code-block edges
- Add node-level user-facing selector fields:
  - semver/tag/module-version selector string
  - semver ordinal interval
  - commit-timestamp interval
  - exact commit membership
- Add explicit node-level snapshot lineage fields:
  - snapshot start/end
  - definition snapshot start/end where needed

Why:

- The project root is not itself a code block.
- Future document nodes and non-code project entities would make a pure `code.*` dependency story increasingly awkward.
- A project-level dependency predicate lets graph mode show meaningful inbound/outbound project relationships without overloading code-block semantics.
- Developers expect `version` to mean version, not ingest snapshot.
- Snapshot lineage is still important, but it should be named as snapshot lineage.
- Commit timestamp ordering handles backfills and out-of-order ingests better than lineage ordinal.

Open design question for implementation:

- whether this should be one generic non-code/project dependency predicate now, or a smaller first step limited to project-level module/package dependency rollups
