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
