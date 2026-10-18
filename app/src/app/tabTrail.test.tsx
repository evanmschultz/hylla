// @vitest-environment jsdom

import { goBack, nextBackOrder, pushBack } from "@/lib/back";
import { act, cleanup, renderHook } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { useTabTrail } from "./tabTrail";

afterEach(cleanup);

/** Tabs 1..n open, tab 1 shown; `close` shuts one. */
function tabs(n = 3) {
  return renderHook(() => {
    const [open, setOpen] = useState(
      () => new Set(Array.from({ length: n }, (_, i) => i + 1)),
    );
    const [active, setActive] = useState(1);
    const trail = useTabTrail(active, setActive, (id) => open.has(id));
    return {
      active,
      show: setActive,
      close: (id: number) =>
        setOpen((o) => {
          const next = new Set(o);
          next.delete(id);
          return next;
        }),
      trail,
    };
  });
}

describe("back across tabs", () => {
  it("returns to the tab shown a moment before, one step at a time", () => {
    const { result } = tabs();
    act(() => result.current.show(2));
    act(() => result.current.show(3));
    act(() => void goBack());
    expect(result.current.active).toBe(2);
    act(() => void goBack());
    expect(result.current.active).toBe(1);
    // Nothing further back: back is not offered.
    let went = true;
    act(() => {
      went = goBack();
    });
    expect(went).toBe(false);
    expect(result.current.active).toBe(1);
  });

  it("passes over a tab closed since it was shown", () => {
    const { result } = tabs();
    act(() => result.current.show(2));
    act(() => result.current.show(3));
    act(() => result.current.close(2));
    act(() => void goBack());
    expect(result.current.active).toBe(1);
  });

  it("closes a screen drawn over the tabs first", () => {
    const { result } = tabs();
    act(() => result.current.show(2));
    let closed = 0;
    const remove = pushBack(nextBackOrder(), () => {
      closed += 1;
    });
    act(() => void goBack());
    remove();
    expect(closed).toBe(1);
    expect(result.current.active).toBe(2);
  });
});

describe("a tab that takes the place of the one on show (DL-662)", () => {
  it("is no step of its own: back from it goes where back from the one before went", () => {
    const { result } = tabs(4);
    // From the card's tab (1) to its first file (2), then turned to the
    // next two files (3, 4) in place.
    act(() => result.current.show(2));
    act(() => result.current.trail.inPlace((id) => id === 3));
    act(() => result.current.show(3));
    act(() => result.current.trail.inPlace((id) => id === 4));
    act(() => result.current.show(4));
    act(() => void goBack());
    expect(result.current.active).toBe(1);
  });

  it("asks only for the tab it names: any other tab shown next is a step", () => {
    const { result } = tabs(4);
    act(() => result.current.show(2));
    act(() => result.current.trail.inPlace((id) => id === 3));
    act(() => result.current.show(4));
    act(() => result.current.show(3));
    act(() => void goBack());
    expect(result.current.active).toBe(4);
    act(() => void goBack());
    expect(result.current.active).toBe(2);
  });
});

describe("returning to the tab a tapped push left", () => {
  it("shows that tab again as a step back, so back does not bounce to the board", () => {
    const { result } = tabs();
    // The person is on tab 2 when the push is tapped; the board is tab 3.
    act(() => result.current.show(2));
    let returnThere: () => void = () => {};
    act(() => {
      returnThere = result.current.trail.returnHere();
      result.current.show(3);
    });
    act(() => returnThere());
    expect(result.current.active).toBe(2);
    // The next back goes where the person was before tab 2, not to the board.
    act(() => void goBack());
    expect(result.current.active).toBe(1);
  });

  it("does nothing when that tab has closed", () => {
    const { result } = tabs();
    act(() => result.current.show(2));
    let returnThere: () => void = () => {};
    act(() => {
      returnThere = result.current.trail.returnHere();
      result.current.show(3);
    });
    act(() => result.current.close(2));
    act(() => returnThere());
    expect(result.current.active).toBe(3);
  });
});
