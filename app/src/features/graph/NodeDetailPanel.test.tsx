// @vitest-environment jsdom

import type { HyllaClient } from "@/lib/hylla";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { NodeDetailPanel } from "./NodeDetailPanel";
import { useGraphStore } from "./store";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

/** A client whose detail never arrives: these tests read only the pin. */
const client = {
  nodeDetail: () => new Promise(() => {}),
} as unknown as HyllaClient;
const selectedFold = { canFold: false, isFolded: false, toggle: () => {} };

beforeEach(() => {
  useGraphStore.setState({
    scope: "Corpus",
    selection: "Z",
    pinned: false,
    list: null,
  });
});

afterEach(() => {
  cleanup();
  useGraphStore.setState({ selection: null, pinned: false, list: null });
  useGraphStore.getState().setPinReach(null);
});

describe("the Pin button", () => {
  it("refuses a node a filter hides, and says why", () => {
    useGraphStore.getState().setPinReach(() => "filtered");
    render(<NodeDetailPanel client={client} selectedFold={selectedFold} />);
    const pin = screen.getByTestId("node-detail-pin") as HTMLButtonElement;
    expect(pin.disabled).toBe(true);
    expect(screen.getByTestId("node-detail-pin-refused").textContent).toContain(
      "filtered out",
    );
    fireEvent.click(pin);
    expect(useGraphStore.getState().pinned).toBe(false);
  });

  it("pins a node a fold hides; the canvas then opens the fold", () => {
    useGraphStore.getState().setPinReach(() => "folded");
    render(<NodeDetailPanel client={client} selectedFold={selectedFold} />);
    expect(screen.queryByTestId("node-detail-pin-refused")).toBeNull();
    fireEvent.click(screen.getByTestId("node-detail-pin"));
    expect(useGraphStore.getState().pinned).toBe(true);
  });
});

describe("the info box at phone width", () => {
  it("is a bottom sheet of at most 45% of the screen, with no backdrop, while unpinned", () => {
    const { container } = render(
      <NodeDetailPanel client={client} selectedFold={selectedFold} />,
    );
    const panel = screen.getByRole("region", { name: "Node detail" });
    const classes = panel.className.split(/\s+/);
    expect(classes).toEqual(
      expect.arrayContaining(["fixed", "bottom-0", "w-full", "max-h-[45dvh]"]),
    );
    expect(classes).not.toContain("top-0");
    expect(classes).not.toContain("inset-0");
    // Nothing covers the canvas above the sheet: the graph keeps its taps.
    expect(container.querySelector("[aria-hidden='true'].fixed")).toBeNull();
    expect(container.children).toHaveLength(1);
  });

  it("keeps its buttons at least 44 px on the phone", () => {
    render(<NodeDetailPanel client={client} selectedFold={selectedFold} />);
    for (const name of ["Close node detail", "Pin"])
      expect(
        screen.getByRole("button", { name }).className.split(/\s+/),
      ).toEqual(expect.arrayContaining(["min-h-11", "min-w-11"]));
  });

  it("keeps the pinned box as it is: the lower half, the graph above", () => {
    useGraphStore.setState({ pinned: true });
    render(<NodeDetailPanel client={client} selectedFold={selectedFold} />);
    const classes = screen
      .getByRole("region", { name: "Node detail" })
      .className.split(/\s+/);
    expect(classes).toEqual(expect.arrayContaining(["top-1/2", "bottom-0"]));
    expect(classes).not.toContain("max-h-[45dvh]");
  });
});
