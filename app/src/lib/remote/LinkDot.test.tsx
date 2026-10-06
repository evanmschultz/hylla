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

/** The rem a Tailwind text class asks for, on the element or above it. */
function drawnRem(el: Element | null): number | null {
  for (let at = el; at !== null; at = at.parentElement) {
    for (const c of (at.getAttribute("class") ?? "").split(/\s+/)) {
      if (c === "text-xs") return 0.75;
      if (c === "text-sm") return 0.875;
      const m = /^text-\[([\d.]+)rem\]$/.exec(c);
      if (m) return Number(m[1]);
    }
  }
  return null;
}

/** The phone's body size: what a line meant to be read is drawn at. */
const BODY_REM = 0.8125;

function openDot(touch: boolean): Record<string, number | null> {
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
    label: drawnRem(screen.getByText("Connected")),
    detail: drawnRem(screen.getByText("Encrypted link to mac")),
    action: drawnRem(screen.getByRole("button", { name: "Pause" })),
  };
}

describe("the link indicator's words", () => {
  it("read at body size where a finger opens it", () => {
    expect(openDot(true)).toEqual({
      label: BODY_REM,
      detail: BODY_REM,
      action: BODY_REM,
    });
  });

  it("keep the status bar's size on the desktop", () => {
    expect(openDot(false)).toEqual({
      label: 0.625,
      detail: 0.6875,
      action: 0.6875,
    });
  });
});
