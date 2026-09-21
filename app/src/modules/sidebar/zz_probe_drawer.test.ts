// @vitest-environment jsdom
//
// REVIEW PROBE — DELETE THIS FILE. Left behind only because the reviewer's
// shell cannot remove a repo file. Skipped so it cannot turn the suite red.
//
// Un-skip to see the defect: the phone drawer's `activeView` in App.tsx is
// `primary.activeView ?? secondary.activeView`, so while a primary panel is
// showing, tapping Graph or Board in the drawer rail changes nothing.
// Measured: `AssertionError: expected 'explorer' to be 'graph'`, with the
// primary-panel case passing as a positive control.

import { act, renderHook } from "@testing-library/react";
import { createRef } from "react";
import { beforeEach, describe, expect, it } from "vitest";
import { SIDEBAR_PANELS } from "./panels";
import { useSidebarLayout } from "./useSidebarPanel";

describe.skip("PROBE: the phone drawer's active panel", () => {
  beforeEach(() => window.localStorage?.clear());

  it("shows a secondary panel after the drawer's rail selects it", () => {
    const ref = createRef<{ focus: () => void; isFocused: () => boolean }>();
    const { result } = renderHook(() => useSidebarLayout(SIDEBAR_PANELS, ref));

    // What App.tsx hands the drawer's SidebarDock as activeView.
    const drawerActive = () =>
      result.current.groups.primary.activeView ??
      result.current.groups.secondary.activeView;

    expect(drawerActive()).toBe("explorer");

    // Tap "Graph" in the drawer rail. onSelectView={cycleSidebarView}.
    act(() => result.current.cycleView("graph"));
    expect(drawerActive()).toBe("graph");
  });

  it("POSITIVE CONTROL: a primary panel does switch", () => {
    const ref = createRef<{ focus: () => void; isFocused: () => boolean }>();
    const { result } = renderHook(() => useSidebarLayout(SIDEBAR_PANELS, ref));
    const drawerActive = () =>
      result.current.groups.primary.activeView ??
      result.current.groups.secondary.activeView;
    expect(drawerActive()).toBe("explorer");
    act(() => result.current.cycleView("source-control"));
    expect(drawerActive()).toBe("source-control");
  });
});
