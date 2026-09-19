// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import type { Tab } from "./lib/useTabs";
import { TabBar } from "./TabBar";

const noop = () => {};

function tabs(): Tab[] {
  return [
    {
      id: 1,
      kind: "terminal",
      spaceId: "default",
      title: "a-very-long-working-directory-name",
      paneTree: { kind: "leaf", id: 2 },
      activeLeafId: 2,
    },
  ];
}

function bar(compact: boolean) {
  return render(
    <TabBar
      tabs={tabs()}
      activeId={1}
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
      compact={compact}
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

describe("TabBar new-tab button", () => {
  it("compact_new_tab_button_stays_outside_the_scrolling_strip", () => {
    bar(true);
    const plus = screen.getByTitle("New tab");
    const strip = screen.getByRole("group", { name: "Open tabs" });
    const scroller = strip.closest(".overflow-x-auto");
    expect(scroller).not.toBeNull();
    expect(scroller?.contains(plus)).toBe(false);
  });

  it("desktop_new_tab_button_keeps_its_place_after_the_tabs", () => {
    bar(false);
    const plus = screen.getByTitle("New tab");
    const strip = screen.getByRole("group", { name: "Open tabs" });
    expect(strip.closest(".overflow-x-auto")?.contains(plus)).toBe(true);
  });
});
