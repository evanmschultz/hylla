# TUI Graph Explorer Consensus

Date: 2026-04-01

## Confirmed Problems

- Explorer slowdown and intermittent freezing came from avoidable UI churn, not graph traversal correctness.
- Structural `]` still records history on leaf nodes with no structural children.
- Structural `[` still behaves too much like a generic "back" action instead of a strict structural "up" action.
- The default right-pane inspector still falls back to `Selected node` summary markdown instead of loading full node detail by default.
- Full graph navigation exists in the service layer and action modal, but not as a first-class browser workflow.
- Explicit graph mode currently stacks every `{` or `}` toggle into history, so `Esc` behaves like repeated back presses instead of leaving graph mode immediately.
- Graph mode currently includes the root node in the rendered frontier, which makes inbound and outbound graph traversal look empty or misleading.
- Graph traversal currently hardcodes `code.depends_on`, which is wrong for package rows that need `code.depends_on_package`.

## Confirmed Root Causes

### UI Slowness

- The earlier major slowdown was caused by rebuilding the process list on every Bubble Tea message.
- Some idle churn still remains because the periodic log tick still rebuilds process list state and resizes the process-log viewport even while the user is focused on explorer view.
- This creates unnecessary layout work and contributes to the remaining "slow" feeling.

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

### 5. Expose Full Graph Traversal As A Real Browser Workflow

- Inbound and outbound dependency traversal should be explorable from the selected node.
- This should support:
  - dependents of a node
  - dependencies of a node
  - references/callers where appropriate
- This must be browserable with history, not hidden only behind the actions modal.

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
