// @vitest-environment jsdom

import { loadAppDesign } from "@/styles/tailwindDesign";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { InfoTip, readingAreaPlacement } from "./info-tip";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

let design: Awaited<ReturnType<typeof loadAppDesign>>;

beforeAll(async () => {
  design = await loadAppDesign();
}, 60_000);

const NOTE = "Every part uses the same font and size.";

function draw() {
  render(<InfoTip label="About fonts">{NOTE}</InfoTip>);
  return screen.getByRole("button", { name: "About fonts" });
}

// DL-609 item 4: a circled "i" whose note shows on hover or tap, and from the
// keyboard and a screen reader too (Rule Zero 2).
describe("the info button", () => {
  it("is a named button that says whether its note is open", () => {
    const button = draw();
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("a tap or click shows the note, and another hides it", () => {
    const button = draw();
    fireEvent.click(button);
    expect(screen.getByRole("dialog").textContent).toContain(NOTE);
    // The note is named as its button is, so a screen reader says what it is.
    expect(screen.getByRole("dialog", { name: "About fonts" })).toBeTruthy();
    expect(button.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(button);
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  // A native button: Enter and Space press it, as a click.
  it("is a native button in the tab order, and Escape closes it back on the button", async () => {
    const button = draw();
    expect(button.tagName).toBe("BUTTON");
    expect(button.getAttribute("type")).toBe("button");
    expect(button.tabIndex).toBe(0);
    button.focus();
    fireEvent.click(button);
    const note = screen.getByRole("dialog");
    // Opened on purpose, the note takes focus so a screen reader reads it.
    expect(note.contains(document.activeElement)).toBe(true);
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    expect(screen.queryByText(NOTE)).toBeNull();
    // Radix hands focus back a task after the note unmounts.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(document.activeElement).toBe(button);
  });

  it("a mouse over it shows the note without taking focus; leaving hides it", () => {
    vi.useFakeTimers();
    const button = draw();
    fireEvent.pointerEnter(button, { pointerType: "mouse" });
    expect(screen.getByRole("dialog").textContent).toContain(NOTE);
    expect(document.activeElement).not.toBe(screen.getByRole("dialog"));
    fireEvent.pointerLeave(button, { pointerType: "mouse" });
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("a mouse may move onto the note without it closing", () => {
    vi.useFakeTimers();
    const button = draw();
    fireEvent.pointerEnter(button, { pointerType: "mouse" });
    fireEvent.pointerLeave(button, { pointerType: "mouse" });
    fireEvent.pointerEnter(screen.getByRole("dialog"), {
      pointerType: "mouse",
    });
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(screen.getByRole("dialog").textContent).toContain(NOTE);
  });

  it("a click on a note the mouse opened keeps it open", () => {
    vi.useFakeTimers();
    const button = draw();
    fireEvent.pointerEnter(button, { pointerType: "mouse" });
    fireEvent.click(button);
    fireEvent.pointerLeave(button, { pointerType: "mouse" });
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(screen.getByRole("dialog").textContent).toContain(NOTE);
  });

  it("a finger touching it is a tap, never a hover", () => {
    const button = draw();
    fireEvent.pointerEnter(button, { pointerType: "touch" });
    expect(screen.queryByText(NOTE)).toBeNull();
  });
});

// jsdom lays nothing out, so the window, the button and the note are given
// sizes here; the placing itself is Radix and Floating UI's own, unchanged.
const WINDOW = { width: 1280, height: 800 };
const NOTE_SIZE = { width: 256, height: 120 };

function rect(x: number, y: number, width: number, height: number): DOMRect {
  return {
    x,
    y,
    left: x,
    top: y,
    width,
    height,
    right: x + width,
    bottom: y + height,
    toJSON: () => ({}),
  } as DOMRect;
}

function giveLayout(button: { x: number; y: number }) {
  const sized = (el: Element) =>
    el instanceof HTMLElement &&
    el.hasAttribute("data-radix-popper-content-wrapper");
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
    function (this: Element) {
      if (this.getAttribute("data-slot") === "info-tip")
        return rect(button.x, button.y, 24, 24);
      if (sized(this)) return rect(0, 0, NOTE_SIZE.width, NOTE_SIZE.height);
      if (this === document.documentElement)
        return rect(0, 0, WINDOW.width, WINDOW.height);
      return rect(0, 0, 0, 0);
    },
  );
  for (const [prop, axis] of [
    ["offsetWidth", "width"],
    ["offsetHeight", "height"],
  ] as const)
    vi.spyOn(HTMLElement.prototype, prop, "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return sized(this) ? NOTE_SIZE[axis] : 0;
    });
  for (const el of [document.documentElement, document.body]) {
    vi.spyOn(el, "clientWidth", "get").mockReturnValue(WINDOW.width);
    vi.spyOn(el, "clientHeight", "get").mockReturnValue(WINDOW.height);
  }
}

/** Where the note was placed, once Floating UI has placed it. */
async function placedNote(): Promise<{
  x: number;
  y: number;
  el: HTMLElement;
}> {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
  const wrapper = document.querySelector<HTMLElement>(
    "[data-radix-popper-content-wrapper]",
  );
  if (wrapper === null) throw new Error("the note did not open");
  const at = /translate\((-?[\d.]+)px, (-?[\d.]+)px\)/.exec(
    wrapper.style.transform,
  );
  if (at === null)
    throw new Error(`the note was never placed: ${wrapper.style.transform}`);
  return { x: Number(at[1]), y: Number(at[2]), el: wrapper };
}

function readingLayout(withViewport = true) {
  const viewport = Object.assign(new EventTarget(), {
    offsetTop: 30,
    offsetLeft: 40,
    width: 1000,
    height: 700,
  });
  const windowAdded = vi.spyOn(window, "addEventListener");
  const windowRemoved = vi.spyOn(window, "removeEventListener");
  const viewportAdded = vi.spyOn(viewport, "addEventListener");
  const viewportRemoved = vi.spyOn(viewport, "removeEventListener");
  vi.stubGlobal("visualViewport", withViewport ? viewport : undefined);
  vi.stubGlobal("innerWidth", WINDOW.width);
  vi.stubGlobal("innerHeight", WINDOW.height);
  const observers: BrowserResizeObserver[] = [];
  class BrowserResizeObserver {
    readonly targets = new Set<Element>();
    readonly disconnect = vi.fn(() => this.targets.clear());
    constructor(readonly callback: ResizeObserverCallback) {
      observers.push(this);
    }
    observe(target: Element) {
      this.targets.add(target);
    }
    unobserve(target: Element) {
      this.targets.delete(target);
    }
    resize() {
      this.callback([], this as unknown as ResizeObserver);
    }
  }
  vi.stubGlobal("ResizeObserver", BrowserResizeObserver);
  const view = render(
    <section data-testid="reading-area">
      <div data-testid="scroll-child" />
      <InfoTip
        label="About fonts"
        getCollisionBoundary={(trigger) => trigger.closest("section")}
      >
        {NOTE}
      </InfoTip>
    </section>,
  );
  const boundary = screen.getByTestId("reading-area");
  const boundaryRect = vi.spyOn(boundary, "getBoundingClientRect");
  return {
    ...view,
    boundary,
    boundaryRect,
    viewport,
    observers,
    expectReleased(observer: BrowserResizeObserver) {
      // Radix also subscribes; match the callback that observes this boundary.
      for (const [added, removed, type, capture] of [
        [windowAdded, windowRemoved, "resize", undefined],
        [windowAdded, windowRemoved, "scroll", true],
        [viewportAdded, viewportRemoved, "resize", undefined],
        [viewportAdded, viewportRemoved, "scroll", undefined],
      ] as const) {
        const subscription =
          capture === undefined
            ? [type, observer.callback]
            : [type, observer.callback, capture];
        expect(added.mock.calls).toContainEqual(subscription);
        expect(removed.mock.calls).toContainEqual(subscription);
      }
      expect(observer.disconnect).toHaveBeenCalledTimes(1);
    },
    trigger: screen.getByRole("button", { name: "About fonts" }),
  };
}

describe("reading-area placement arithmetic", () => {
  it.each([
    [
      "panned viewport",
      { top: 150, left: 180, right: 800 },
      { top: 30, left: 40, width: 1000 },
      424,
      4,
      { top: 128, right: 248, bottom: 8, left: 148 },
    ],
    [
      "viewport bounds dominate",
      { top: 0, left: 0, right: 1400 },
      { top: 30, left: 40, width: 1000 },
      424,
      4,
      { top: 8, right: 8, bottom: 8, left: 8 },
    ],
    [
      "area above and beside viewport",
      { top: -20, left: 1100, right: 1200 },
      { top: 30, left: 40, width: 1000 },
      424,
      4,
      { top: 8, right: 8, bottom: 8, left: 1068 },
    ],
    [
      "trigger above panned viewport",
      { top: 0, left: 0, right: 1400 },
      { top: 30, left: 40, width: 1000 },
      10,
      28,
      { top: 8, right: 8, bottom: 8, left: 8 },
    ],
    [
      "trigger above header",
      { top: 150, left: 180, right: 800 },
      { top: 30, left: 40, width: 1000 },
      140,
      18,
      { top: 128, right: 248, bottom: 8, left: 148 },
    ],
    [
      "layout viewport",
      { top: 150, left: 180, right: 800 },
      { top: 0, left: 0, width: 1280 },
      424,
      4,
      { top: 158, right: 488, bottom: 8, left: 188 },
    ],
    [
      "zero trigger bottom",
      { top: 150, left: 180, right: 800 },
      { top: 30, left: 40, width: 1000 },
      0,
      158,
      { top: 128, right: 248, bottom: 8, left: 148 },
    ],
    [
      "missing trigger",
      { top: 150, left: 180, right: 800 },
      { top: 30, left: 40, width: 1000 },
      null,
      4,
      { top: 128, right: 248, bottom: 8, left: 148 },
    ],
  ] as const)("%s", (_name, area, viewport, bottom, sideOffset, collisionPadding) => {
    expect(readingAreaPlacement(area, viewport, bottom)).toEqual({
      sideOffset,
      collisionPadding,
    });
  });
});

describe("the info note inside a reading area", () => {
  it.each([
    true,
    false,
  ])("measures its resolved boundary (visual viewport: %s)", (withViewport) => {
    const layout = readingLayout(withViewport);
    expect(layout.boundaryRect).not.toHaveBeenCalled();
    fireEvent.click(layout.trigger);
    expect(layout.boundaryRect).toHaveBeenCalled();
    const content = screen.getByRole("dialog");
    expect(content.style.minWidth).toBe("0px");
    expect(content.style.maxWidth).toBe(
      "min(var(--radix-popover-content-available-width), calc(100vw - 2rem))",
    );
  });

  it.each([
    "observer",
    "window resize",
    "descendant scroll",
    "viewport resize",
    "viewport scroll",
  ])("remeasures on %s and removes its subscriptions when closed", (event) => {
    const layout = readingLayout();
    fireEvent.click(layout.trigger);
    const observer = layout.observers.find((candidate) =>
      candidate.targets.has(layout.boundary),
    );
    if (!observer) throw new Error("the reading area was not observed");
    const send = () => {
      if (event === "observer") {
        if (observer.targets.has(layout.boundary)) observer.resize();
      } else if (event === "window resize") {
        window.dispatchEvent(new Event("resize"));
      } else if (event === "descendant scroll") {
        screen
          .getByTestId("scroll-child")
          .dispatchEvent(new Event("scroll", { bubbles: false }));
      } else {
        layout.viewport.dispatchEvent(
          new Event(event === "viewport resize" ? "resize" : "scroll"),
        );
      }
    };
    layout.boundaryRect.mockClear();
    act(send);
    expect(layout.boundaryRect).toHaveBeenCalled();
    fireEvent.click(layout.trigger);
    layout.expectReleased(observer);
    layout.boundaryRect.mockClear();
    act(send);
    expect(layout.boundaryRect).not.toHaveBeenCalled();
    fireEvent.click(layout.trigger);
    expect(layout.boundaryRect).toHaveBeenCalled();
    const reopenedObserver = layout.observers.find((candidate) =>
      candidate.targets.has(layout.boundary),
    );
    if (!reopenedObserver)
      throw new Error("the reopened note was not observed");
    layout.unmount();
    layout.expectReleased(reopenedObserver);
    layout.boundaryRect.mockClear();
    act(() => {
      window.dispatchEvent(new Event("resize"));
      window.dispatchEvent(new Event("scroll"));
      layout.viewport.dispatchEvent(new Event("resize"));
      layout.viewport.dispatchEvent(new Event("scroll"));
    });
    expect(layout.boundaryRect).not.toHaveBeenCalled();
  });

  it("switches to a new resolver while open and releases the old reading area", () => {
    const layout = readingLayout();
    fireEvent.click(layout.trigger);
    const oldObserver = layout.observers.find((candidate) =>
      candidate.targets.has(layout.boundary),
    );
    const replacement = document.createElement("section");
    const replacementRect = vi.spyOn(replacement, "getBoundingClientRect");
    layout.rerender(
      <section data-testid="reading-area">
        <div />
        <InfoTip label="About fonts" getCollisionBoundary={() => replacement}>
          {NOTE}
        </InfoTip>
      </section>,
    );
    if (!oldObserver) throw new Error("the old reading area was not observed");
    layout.expectReleased(oldObserver);
    expect(replacementRect).toHaveBeenCalled();
    layout.boundaryRect.mockClear();
    replacementRect.mockClear();
    fireEvent(window, new Event("resize"));
    expect(layout.boundaryRect).not.toHaveBeenCalled();
    expect(replacementRect).toHaveBeenCalled();
    layout.rerender(
      <section data-testid="reading-area">
        <div />
        <InfoTip label="About fonts" getCollisionBoundary={() => null}>
          {NOTE}
        </InfoTip>
      </section>,
    );
    expect(screen.getByRole("dialog").style.minWidth).toBe("");
    expect(screen.getByRole("dialog").style.maxWidth).toBe("");
  });
});

// Seen in the real app: a note by the window's right edge had its border cut
// off, and a note taller than a short window ran out of it.
describe("the info note near the window's edge", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("stays a gap away from the window's edge, never against it", async () => {
    giveLayout({ x: WINDOW.width - 30, y: 400 });
    fireEvent.click(draw());
    const { x } = await placedNote();
    // Pushed back inside, a clear 8px from the right-hand edge.
    expect(x + NOTE_SIZE.width).toBeLessThanOrEqual(WINDOW.width - 8);
    expect(x).toBeGreaterThanOrEqual(8);
  });

  it("is told the room it has, and scrolls inside it", async () => {
    giveLayout({ x: 600, y: 400 });
    fireEvent.click(draw());
    await placedNote();
    const note = screen.getByRole("dialog");
    // Radix measures the room left and hands it to the note by this name.
    const room = note.style.getPropertyValue(
      "--radix-popover-content-available-height",
    );
    expect(room).not.toBe("");
    // The note's own classes, compiled by Tailwind, cap it to that room and
    // scroll what does not fit.
    const css = design
      .candidatesToCss(note.className.split(/\s+/).filter(Boolean))
      .filter((rule): rule is string => rule !== null)
      .join("\n");
    expect(css).toMatch(
      /max-height:\s*var\(--radix-popover-content-available-height\)/,
    );
    expect(css).toMatch(/overflow-y:\s*auto/);
  });
});
