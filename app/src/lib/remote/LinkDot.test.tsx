// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { LinkDot } from "./LinkDot";

afterEach(cleanup);

describe("the link indicator", () => {
  it("shows the state as a dot and hides the detail until it is tapped", () => {
    render(
      <LinkDot
        tone="live"
        label="Connected to mac.tailnet"
        detail={["Fingerprint ab:cd", "Encrypted"]}
      />,
    );

    expect(screen.getByTestId("link-dot").dataset.tone).toBe("live");
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(
      screen.getByRole("button", { name: "Connected to mac.tailnet" }),
    );

    expect(screen.getByRole("dialog").textContent).toContain(
      "Fingerprint ab:cd",
    );
  });

  it("offers pause and revoke from the detail, and closes when one is taken", () => {
    const pause = vi.fn();
    const revoke = vi.fn();
    render(
      <LinkDot
        tone="waiting"
        label="Reconnecting"
        detail={["mac.tailnet"]}
        actions={[
          { label: "Pause", onClick: pause },
          { label: "Revoke", onClick: revoke, destructive: true },
        ]}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Reconnecting" }));

    fireEvent.click(screen.getByRole("button", { name: "Pause" }));

    expect([
      pause.mock.calls.length,
      revoke.mock.calls.length,
      screen.queryByRole("dialog"),
    ]).toEqual([1, 0, null]);
  });

  it("opens away from the edge it is pinned to, so the detail stays on screen", () => {
    render(
      <LinkDot tone="live" label="On the link" detail={["mac.tailnet"]} />,
    );
    const trigger = screen.getByRole("button", { name: "On the link" });
    const placeAt = (top: number, bottom: number) => {
      vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue({
        top,
        bottom,
      } as DOMRect);
    };

    placeAt(775, 794);
    fireEvent.click(trigger);
    const pinnedLow = screen.getByRole("dialog").dataset.place;

    fireEvent.click(trigger);
    placeAt(40, 59);
    fireEvent.click(trigger);

    expect([pinnedLow, screen.getByRole("dialog").dataset.place]).toEqual([
      "above",
      "below",
    ]);
  });
});
