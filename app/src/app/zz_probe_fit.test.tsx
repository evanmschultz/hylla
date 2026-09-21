// REVIEW PROBE — DELETE THIS FILE. Left behind only because the reviewer's
// shell cannot remove a repo file.
//
// UNSETTLED, needs a real browser: crossing BOTH_SIDEBARS_QUERY upward.
// App.tsx's `startFolded = !bothSidebarsFit` only changes the render props
// (`defaultSize`, `folded`). Nothing calls `expand()` on the fit change, and
// react-resizable-panels applies `defaultSize` to an already-laid-out panel
// only conditionally. A jsdom probe cannot decide it: WorkspaceLayout.test.tsx
// stubs ResizeObserver to a no-op, so the group never measures.

import { describe, it } from "vitest";

describe.skip("PROBE: crossing 1024 upward", () => {
  it("needs a Playwright run that resizes the viewport past 1024", () => {});
});
