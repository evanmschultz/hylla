// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { roleOf } from "@/styles/textRole.test-support";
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

  it("moves focus into the detail, and Escape closes it and returns focus to the dot", () => {
    render(<LinkDot tone="fault" label="Pairing error" detail={["why"]} />);
    const trigger = screen.getByRole("button", { name: "Pairing error" });
    trigger.focus();

    fireEvent.click(trigger);
    const focusedOnOpen = document.activeElement === screen.getByRole("dialog");
    fireEvent.keyDown(document.activeElement ?? document, { key: "Escape" });

    expect({
      focusedOnOpen,
      closed: screen.queryByRole("dialog"),
      focusBack: document.activeElement === trigger,
    }).toEqual({ focusedOnOpen: true, closed: null, focusBack: true });
  });

  it("closes on a click outside it, and not on a click inside it", () => {
    render(
      <div>
        <button type="button">elsewhere</button>
        <LinkDot tone="live" label="On the link" detail={["mac.tailnet"]} />
      </div>,
    );
    fireEvent.click(screen.getByRole("button", { name: "On the link" }));

    fireEvent.pointerDown(screen.getByRole("dialog"));
    const afterInside = screen.queryByRole("dialog") !== null;
    fireEvent.pointerDown(screen.getByRole("button", { name: "elsewhere" }));

    expect({ afterInside, afterOutside: screen.queryByRole("dialog") }).toEqual(
      { afterInside: true, afterOutside: null },
    );
  });

  it("returns focus to the dot after an action is taken", () => {
    render(
      <LinkDot
        tone="live"
        label="On the link"
        detail={["mac.tailnet"]}
        actions={[{ label: "Pause", onClick: () => {} }]}
      />,
    );
    const trigger = screen.getByRole("button", { name: "On the link" });
    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));

    expect(document.activeElement === trigger).toBe(true);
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

function openDot(touch: boolean): Record<string, string | null> {
  render(
    <LinkDot
      tone="live"
      label="Connected"
      detail={["Encrypted link to mac"]}
      actions={[{ label: "Pause", onClick: () => {} }]}
      touch={touch}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "Connected" }));
  return {
    label: roleOf(screen.getByText("Connected")),
    detail: roleOf(screen.getByText("Encrypted link to mac")),
    action: roleOf(screen.getByRole("button", { name: "Pause" })),
  };
}

describe("the link indicator's words", () => {
  it("read as body text where a finger opens it", () => {
    expect(openDot(true)).toEqual({
      label: "body",
      detail: "body",
      action: "body",
    });
  });

  it("are the status bar's small text on the desktop", () => {
    expect(openDot(false)).toEqual({
      label: "small",
      detail: "small",
      action: "small",
    });
  });
});
