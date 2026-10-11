// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { useTap } from "./useTap";

afterEach(cleanup);

/** A control that goes away when tapped, as a dismissed error's X does. */
function Goes() {
  const [shown, setShown] = useState(true);
  const tap = useTap(() => setShown(false));
  return shown ? (
    <button type="button" {...tap}>
      Dismiss
    </button>
  ) : (
    <p>Gone</p>
  );
}

/** A control that stays when tapped. */
function Stays() {
  const [n, setN] = useState(0);
  const tap = useTap(() => setN((was) => was + 1));
  return (
    <button type="button" {...tap}>
      {`Tapped ${n}`}
    </button>
  );
}

/**
 * A finger's tap as iOS WebKit delivers it: the press, then the lift as a
 * pointer event and then as a touch event. Returns whether the lift's
 * `touchend` went uncancelled, which lets WebKit move focus out of the field
 * being typed in, and the keyboard with it.
 */
function tap(el: HTMLElement): boolean {
  const touch = { pointerType: "touch", isPrimary: true, pointerId: 3 };
  const at = { clientX: 20, clientY: 20 };
  fireEvent.pointerDown(el, { ...touch, ...at });
  fireEvent.touchStart(el, { touches: [at], changedTouches: [at] });
  fireEvent.pointerUp(el, { ...touch, ...at });
  // Dispatched at the element the finger went down on, as WebKit does, even
  // where that element has left the page.
  return fireEvent.touchEnd(el, { touches: [], changedTouches: [at] });
}

describe("useTap", () => {
  it("cancels the lift's default on a control that stays", () => {
    render(<Stays />);
    const button = screen.getByRole("button");
    expect(tap(button)).toBe(false);
    expect(button.textContent).toBe("Tapped 1");
  });

  it("cancels the lift's default on a control the tap takes away", () => {
    render(<Goes />);
    const button = screen.getByRole("button");
    const uncancelled = tap(button);
    expect(screen.getByText("Gone")).toBeTruthy();
    expect(button.isConnected).toBe(false);
    expect(uncancelled).toBe(false);
  });
});
