// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Tab } from "./lib/useTabs";
import { edgeFade, endRoom, TabBar } from "./TabBar";

const noop = () => {};

function terminal(id: number, title: string): Tab {
  return {
    id,
    kind: "terminal",
    spaceId: "default",
    title,
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
  };
}

const TABS = [
  terminal(1, "Welcome"),
  terminal(2, "main"),
  terminal(3, "a-very-long-working-directory-name"),
];

function bar(extra: { newTab?: boolean } = {}) {
  return render(
    <TabBar
      tabs={TABS}
      activeId={2}
      onSelect={noop}
      onNew={noop}
      onNewBlock={noop}
      onNewPrivate={noop}
      onNewPreview={noop}
      onNewEditor={noop}
      onNewGitGraph={noop}
      onClose={noop}
      onPin={noop}
      onRename={noop}
      onReorder={noop}
      compact
      pinNewTab
      {...extra}
    />,
  );
}

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(cleanup);

/** jsdom lays nothing out, so the strip reports the geometry a test gives. */
function layOut(width: number, content: number, scrolled: number) {
  const strip = screen
    .getByRole("group", { name: "Open tabs" })
    .closest(".overflow-x-auto") as HTMLElement;
  for (const [key, value] of [
    ["clientWidth", width],
    ["scrollWidth", content],
    ["scrollLeft", scrolled],
  ] as const) {
    Object.defineProperty(strip, key, {
      configurable: true,
      writable: true,
      value,
    });
  }
  act(() => {
    fireEvent.scroll(strip);
  });
  return strip;
}

/**
 * The width the header gives the tab strip and New tab together, and New
 * tab's own width. Takes effect at the next measure (`layOut`).
 */
function giveRoom(room: number, newTab: number) {
  const slot = document.querySelector<HTMLElement>("[data-tab-room]");
  if (!slot) throw new Error("no tab room element");
  Object.defineProperty(slot, "clientWidth", {
    configurable: true,
    value: room,
  });
  const button = screen.queryByTitle("New tab");
  if (button) {
    Object.defineProperty(button, "offsetWidth", {
      configurable: true,
      value: newTab,
    });
  }
}

const tabCells = () =>
  Array.from(document.querySelectorAll<HTMLElement>("[data-tab-id]"));

// jsdom's style object drops mask-image, so the mask itself is read in the
// real app; here the edges it is drawn from are.
describe("a tab strip with more tabs than room", () => {
  it("draws no fade while every tab fits", () => {
    bar();
    const strip = layOut(300, 300, 0);
    expect(strip.hasAttribute("data-more-before")).toBe(false);
    expect(strip.hasAttribute("data-more-after")).toBe(false);
  });

  it("fades the far edge when tabs continue past it", () => {
    bar();
    const strip = layOut(100, 300, 0);
    expect(strip.hasAttribute("data-more-before")).toBe(false);
    expect(strip.hasAttribute("data-more-after")).toBe(true);
  });

  it("fades both edges when scrolled into the middle", () => {
    bar();
    const strip = layOut(100, 300, 100);
    expect(strip.hasAttribute("data-more-before")).toBe(true);
    expect(strip.hasAttribute("data-more-after")).toBe(true);
  });

  it("fades only the near edge when scrolled to the end", () => {
    bar();
    const strip = layOut(100, 300, 200);
    expect(strip.hasAttribute("data-more-before")).toBe(true);
    expect(strip.hasAttribute("data-more-after")).toBe(false);
  });

  // A fade can fall on a tab's empty end and show nothing, so each edge with
  // more tabs past it also shows an arrow, drawn outside the masked strip.
  it("shows an arrow on each edge with more, and scrolls that way", () => {
    bar();
    const strip = layOut(100, 300, 100);
    const calls: number[] = [];
    strip.scrollBy = ((o: ScrollToOptions) => {
      calls.push(o.left ?? 0);
    }) as typeof strip.scrollBy;
    const earlier = screen.getByRole("button", { name: "Earlier tabs" });
    const more = screen.getByRole("button", { name: "More tabs" });
    expect(strip.contains(earlier) || strip.contains(more)).toBe(false);
    fireEvent.click(more);
    fireEvent.click(earlier);
    expect(calls).toEqual([80, -80]);
  });

  // A tab easing to its new width changes what overflows without resizing
  // any box a ResizeObserver watches; measured mid-ease, the strip kept an
  // arrow and a fade over a tab that fitted.
  it.each([
    "transitionend",
    "animationend",
  ])("measures again when a tab's %s", (type) => {
    bar();
    const strip = layOut(65, 89, 0);
    expect(strip.hasAttribute("data-more-after")).toBe(true);
    Object.defineProperty(strip, "scrollWidth", {
      configurable: true,
      value: 65,
    });
    act(() => {
      tabCells()[0]?.dispatchEvent(new Event(type, { bubbles: true }));
    });
    expect(strip.hasAttribute("data-more-after")).toBe(false);
    expect(screen.queryByRole("button", { name: "More tabs" })).toBeNull();
  });

  // WCAG 2.5.8: a pointer target at least 24px across, and the arrow sits
  // right against the tabs, so no spacing exception applies.
  it("gives each arrow a target at least 24px wide", () => {
    bar();
    layOut(100, 300, 100);
    for (const name of ["Earlier tabs", "More tabs"]) {
      const arrow = screen.getByRole("button", { name });
      expect(Number.parseFloat(arrow.style.width)).toBeGreaterThanOrEqual(24);
    }
  });

  it("shows no arrow on an edge with nothing past it", () => {
    bar();
    layOut(100, 300, 0);
    expect(screen.queryByRole("button", { name: "Earlier tabs" })).toBeNull();
    expect(screen.getByRole("button", { name: "More tabs" })).toBeTruthy();
    layOut(300, 300, 0);
    expect(screen.queryByRole("button", { name: "More tabs" })).toBeNull();
  });

  // Scrolling the active tab into view then stops it clear of a fade.
  it("pads scrolling by the fade", () => {
    bar();
    const strip = layOut(100, 300, 0);
    expect(strip.style.scrollPaddingInline).toBe("36px");
  });

  // A tab wider than the strip was cut at the strip's edge, pill and all.
  it("never draws a tab wider than the room the strip has", () => {
    bar();
    giveRoom(123, 28);
    layOut(87, 300, 0);
    const cells = tabCells();
    expect(cells).toHaveLength(3);
    // The room less New tab and the gap before it.
    for (const cell of cells) expect(cell.style.maxWidth).toBe("87px");
  });

  // The strip is as wide as its tabs, so a cap read off the strip itself
  // could only ever shrink: one narrow moment (a small window, a start-up
  // layout) left every tab cut to a few letters in a wide window for good.
  it("lets the cap grow back when the room grows", () => {
    bar();
    giveRoom(123, 28);
    layOut(87, 300, 0);
    giveRoom(600, 28);
    layOut(65, 65, 0);
    for (const cell of tabCells()) expect(cell.style.maxWidth).toBe("564px");
  });

  it("gives the whole room to the tabs when New tab is in More", () => {
    bar({ newTab: false });
    giveRoom(500, 0);
    layOut(65, 65, 0);
    for (const cell of tabCells()) expect(cell.style.maxWidth).toBe("500px");
  });

  it("lets a long label shrink to an ellipsis inside that cap", () => {
    bar();
    giveRoom(123, 28);
    layOut(87, 300, 0);
    const label = screen.getByText("a-very-long-working-directory-name");
    expect(label.classList.contains("truncate")).toBe(true);
    const button = label.closest("button") as HTMLElement;
    expect(button.classList.contains("flex-none")).toBe(false);
    expect(button.classList.contains("min-w-0")).toBe(true);
  });
});

// A tab cut by the near edge reads as a shorter, different word ("lcome"):
// every resting place of the strip starts a whole tab just past the fade.
describe("where the strip comes to rest", () => {
  it("snaps each tab's start to the edge", () => {
    bar();
    const strip = layOut(200, 400, 0);
    expect({
      strip: strip.style.scrollSnapType,
      tabs: tabCells().map((t) => t.style.scrollSnapAlign),
    }).toEqual({ strip: "x mandatory", tabs: ["start", "start", "start"] });
  });

  // Each small wheel step alone would snap straight back to the tab it left.
  it("holds snapping off while the wheel turns, and settles once it stops", () => {
    vi.useFakeTimers();
    try {
      bar();
      const strip = layOut(200, 400, 0);
      fireEvent.wheel(strip, { deltaY: 20, deltaX: 0 });
      const turning = strip.style.scrollSnapType;
      act(() => {
        vi.advanceTimersByTime(1000);
      });
      expect({ turning, stopped: strip.style.scrollSnapType }).toEqual({
        turning: "none",
        stopped: "x mandatory",
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it("adds room past the last tab so its end is a tab start too", () => {
    // Tabs start at 0, 90 and 170; 300 wide, in a 200 strip: the plain end
    // (100) cuts the second tab, so the end moves to where the third starts
    // just past the 36px edge (134).
    expect(endRoom([0, 90, 170], 300, 200)).toBe(34);
    // The plain end already lands on a tab start past the edge.
    expect(endRoom([0, 136, 170], 300, 200)).toBe(0);
    // Everything fits: no scrolling, no room.
    expect(endRoom([0, 90], 150, 200)).toBe(0);
    // One tab wider than the strip: no start to reach, nothing added.
    expect(endRoom([0], 500, 200)).toBe(0);
  });
});

describe("edgeFade", () => {
  it("is none with nothing past either edge", () => {
    expect(edgeFade(false, false)).toBeUndefined();
  });

  it("fades exactly the edges that have more", () => {
    expect(edgeFade(true, false)).toBe(
      "linear-gradient(to right, transparent 24px, #000 36px, #000, #000)",
    );
    expect(edgeFade(false, true)).toBe(
      "linear-gradient(to right, #000, #000, #000 calc(100% - 36px), transparent calc(100% - 24px))",
    );
  });
});

describe("New tab beside the strip", () => {
  it("is there by default", () => {
    bar();
    expect(screen.getByTitle("New tab")).toBeTruthy();
  });

  it("is left to the header's More menu when asked", () => {
    bar({ newTab: false });
    expect(screen.queryByTitle("New tab")).toBeNull();
  });
});
