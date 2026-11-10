// @vitest-environment jsdom

/**
 * A window narrowing while a sidebar's props change must fold by the declared
 * rule (the first sidebar in screen order), never by the shares drawn for the
 * old width. Runs the real layout library: jsdom has no layout, so panel
 * widths are drawn here from the styles the library sets, as flexbox would.
 */

import { act, cleanup, render } from "@testing-library/react";
import { createRef } from "react";
import type { PanelImperativeHandle } from "react-resizable-panels";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type DockedSidebar, WorkspaceLayout } from "./WorkspaceLayout";

/** The width of the row the panels share, px. */
let row = 0;

/** A panel's drawn width: px bases first, the rest shared by flex-grow. */
function panelWidth(el: HTMLElement): number {
  const panels = Array.from(el.parentElement?.children ?? []).filter(
    (c): c is HTMLElement =>
      c instanceof HTMLElement && c.hasAttribute("data-panel"),
  );
  const basis = (p: HTMLElement): number | null => {
    if (p.style.flexGrow !== "") return null;
    const b = p.style.flexBasis;
    if (b.endsWith("px")) return Number.parseFloat(b);
    if (b.endsWith("%")) return (Number.parseFloat(b) / 100) * row;
    return null;
  };
  const grow = (p: HTMLElement) => Number.parseFloat(p.style.flexGrow) || 0;
  const fixed = panels.reduce((s, p) => s + (basis(p) ?? 0), 0);
  const growSum = panels.reduce(
    (s, p) => s + (basis(p) === null ? grow(p) : 0),
    0,
  );
  const own = basis(el);
  if (own !== null) return own;
  return growSum > 0 ? (grow(el) / growSum) * Math.max(0, row - fixed) : 0;
}

type Observer = { cb: ResizeObserverCallback; targets: Set<Element> };
let observers: Observer[] = [];
let frames: FrameRequestCallback[] = [];

/**
 * What the browser does after the window moves: observers, then frames, each
 * followed by React drawing, so a frame reads the widths the layout drew.
 */
function settle() {
  for (let pass = 0; pass < 8; pass++) {
    act(() => {
      for (const o of [...observers]) {
        const entries = [...o.targets].map(
          (target) =>
            ({
              target,
              borderBoxSize: [{ inlineSize: 1, blockSize: 1 }],
            }) as unknown as ResizeObserverEntry,
        );
        if (entries.length > 0) o.cb(entries, {} as ResizeObserver);
      }
    });
    act(() => {
      const now = frames;
      frames = [];
      for (const f of now) f(0);
    });
  }
}

beforeEach(() => {
  observers = [];
  frames = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      private o: Observer;
      constructor(cb: ResizeObserverCallback) {
        this.o = { cb, targets: new Set() };
        observers.push(this.o);
      }
      observe(t: Element) {
        this.o.targets.add(t);
      }
      unobserve(t: Element) {
        this.o.targets.delete(t);
      }
      disconnect() {
        this.o.targets.clear();
        observers = observers.filter((x) => x !== this.o);
      }
    },
  );
  let next = 0;
  vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => {
    frames.push(f);
    return ++next;
  });
  vi.stubGlobal("cancelAnimationFrame", () => {});
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(
    function (this: HTMLElement) {
      if (this.hasAttribute("data-panel")) return panelWidth(this);
      if (this.hasAttribute("data-group")) return row;
      return 0;
    },
  );
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const MIN_PX = 220;

function dock(
  id: string,
  collapsedSize: number,
  panelRef: React.RefObject<PanelImperativeHandle | null>,
  defaultSize: string,
): DockedSidebar {
  return {
    id,
    panelRef,
    defaultSize,
    minPx: MIN_PX,
    maxSize: "480px",
    collapsedSize,
    onResize: () => {},
    onSizedByPerson: () => {},
    wantedPx: () => MIN_PX,
    openByPerson: () => true,
    content: <div>{id}</div>,
  };
}

describe("a window narrowing while a sidebar's props change", () => {
  it("folds the first sidebar in screen order, never the second", () => {
    const first = createRef<PanelImperativeHandle>();
    const second = createRef<PanelImperativeHandle>();
    const view = (firstDefault: string, secondDefault: string) => (
      <WorkspaceLayout
        compact={false}
        drawerOpen={false}
        onDrawerOpenChange={() => {}}
        docked={[
          dock("sidebar-primary", 1, first, firstDefault),
          dock("sidebar-secondary", 28, second, secondDefault),
        ]}
        drawer={null}
        workspace={<div>workspace</div>}
      />
    );

    // The app draws a sidebar's start size from its folded state, so every
    // fold or unfold the window causes draws the panel again.
    row = 800;
    const { rerender } = render(view("220px", "220px"));
    settle();
    row = 420;
    settle();
    expect(first.current?.isCollapsed()).toBe(true);
    rerender(view("1px", "220px"));
    settle();
    row = 800;
    settle();
    expect(first.current?.isCollapsed()).toBe(false);
    expect(second.current?.isCollapsed()).toBe(false);

    // The window narrows again before the app has drawn the unfold it
    // reported at the wide width.
    row = 420;
    rerender(view("220px", "220px"));
    settle();

    expect(first.current?.isCollapsed()).toBe(true);
    expect(second.current?.isCollapsed()).toBe(false);
    expect(
      Math.round(second.current?.getSize().inPixels ?? 0),
    ).toBeGreaterThanOrEqual(MIN_PX);
  });

  it("control: the window narrowing alone folds the first sidebar", () => {
    const first = createRef<PanelImperativeHandle>();
    const second = createRef<PanelImperativeHandle>();
    const view = (
      <WorkspaceLayout
        compact={false}
        drawerOpen={false}
        onDrawerOpenChange={() => {}}
        docked={[
          dock("sidebar-primary", 1, first, "220px"),
          dock("sidebar-secondary", 28, second, "220px"),
        ]}
        drawer={null}
        workspace={<div>workspace</div>}
      />
    );
    row = 800;
    render(view);
    settle();
    row = 420;
    settle();
    expect(first.current?.isCollapsed()).toBe(true);
    expect(second.current?.isCollapsed()).toBe(false);
  });
});
