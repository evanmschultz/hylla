// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { Tab } from "./lib/useTabs";
import { TabBar } from "./TabBar";

const noop = () => {};

function terminal(id: number): Tab {
  return {
    id,
    kind: "terminal",
    spaceId: "default",
    title: `tab ${id}`,
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
  };
}

/** Every observer made, with what it watches, so a test can resize a box. */
const observers: { cb: ResizeObserverCallback; targets: Element[] }[] = [];

beforeAll(() => {
  globalThis.ResizeObserver = class {
    private entry: { cb: ResizeObserverCallback; targets: Element[] };
    constructor(cb: ResizeObserverCallback) {
      this.entry = { cb, targets: [] };
      observers.push(this.entry);
    }
    observe(t: Element) {
      this.entry.targets.push(t);
    }
    unobserve() {}
    disconnect() {
      this.entry.targets = [];
    }
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(() => {
  cleanup();
  observers.length = 0;
});

function resized(el: Element) {
  act(() => {
    for (const o of observers) {
      if (o.targets.includes(el)) o.cb([], {} as ResizeObserver);
    }
  });
}

describe("the active tab under a zoom", () => {
  // Zooming in shrinks the strip in CSS px with no change of tab, and left
  // the active tab scrolled out of sight with none shown as selected.
  it("is scrolled back into view when the strip's width changes", () => {
    const tabs = [1, 2, 3, 4].map(terminal);
    render(
      <TabBar
        tabs={tabs}
        activeId={4}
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
      />,
    );
    const strip = screen
      .getByRole("group", { name: "Open tabs" })
      .closest(".overflow-x-auto") as HTMLElement;
    const active = document.querySelector('[data-tab-id="4"]') as HTMLElement;
    const other = document.querySelector('[data-tab-id="1"]') as HTMLElement;
    const intoView = vi.fn();
    const wrong = vi.fn();
    active.scrollIntoView = intoView;
    other.scrollIntoView = wrong;

    resized(strip);

    expect(intoView).toHaveBeenCalledTimes(1);
    expect(intoView).toHaveBeenCalledWith({
      block: "nearest",
      inline: "nearest",
    });
    expect(wrong).not.toHaveBeenCalled();
  });
});
