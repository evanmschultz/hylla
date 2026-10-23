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

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

const phoneBuild = () => vi.stubEnv("MODE", "mobile");

function dirtyEditorBar(compact: boolean) {
  const editor = {
    id: 3,
    kind: "editor",
    spaceId: "default",
    title: "a-long-file-name-that-the-phone-strip-clips.txt",
    path: "/w/a-long-file-name-that-the-phone-strip-clips.txt",
    dirty: true,
    preview: false,
  } as unknown as Tab;
  return render(
    <TabBar
      tabs={[editor]}
      activeId={3}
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

/** True when the unsaved marker sits before the tab's label text. */
function markerLeadsLabel(): boolean {
  const marker = screen.getByText("Unsaved changes");
  const label = screen.getByText(/a-long-file-name/);
  return Boolean(
    marker.compareDocumentPosition(label) & Node.DOCUMENT_POSITION_FOLLOWING,
  );
}

describe("TabBar unsaved marker", () => {
  // The phone strip is narrower than one long label, so a trailing marker is
  // scrolled out of view exactly when it matters.
  it("compact_unsaved_marker_leads_the_label", () => {
    phoneBuild();
    dirtyEditorBar(true);
    expect(markerLeadsLabel()).toBe(true);
  });

  it("desktop_build_narrow_header_keeps_the_marker_trailing", () => {
    dirtyEditorBar(true);
    expect(markerLeadsLabel()).toBe(false);
  });

  it("desktop_unsaved_marker_trails_the_label", () => {
    dirtyEditorBar(false);
    expect(markerLeadsLabel()).toBe(false);
  });
});

// The tab strip is shared chrome: every label follows the window's base, never
// the own size of the view it opens, so one strip holds one size.
describe("TabBar tabs follow the window's text size", () => {
  it("a terminal's, an editor's and any other tab sit in no view's own size", () => {
    const all = [
      tabs()[0],
      {
        id: 3,
        kind: "editor",
        spaceId: "default",
        title: "notes.txt",
        path: "/w/notes.txt",
        dirty: false,
        preview: false,
      },
      {
        id: 4,
        kind: "preview",
        spaceId: "default",
        title: "localhost",
        url: "http://localhost:3000",
      },
    ] as unknown as Tab[];
    render(
      <TabBar
        tabs={all}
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
        compact={false}
      />,
    );
    const surfaceOf = (id: number) =>
      document
        .querySelector(`[data-tab-id="${id}"]`)
        ?.closest("[data-font-surface]")
        ?.getAttribute("data-font-surface") ?? null;
    expect([surfaceOf(1), surfaceOf(3), surfaceOf(4)]).toEqual([
      null,
      null,
      null,
    ]);
  });
});

describe("TabBar close buttons", () => {
  // A close that shows only under a pointer is invisible to a keyboard and
  // to anyone reading the strip: the active tab always shows its own, and
  // any tab shows it while focus is inside it.
  it("the active tab shows its close, and another shows it on focus", () => {
    const two: Tab[] = [
      ...tabs(),
      {
        id: 5,
        kind: "terminal",
        spaceId: "default",
        title: "second",
        paneTree: { kind: "leaf", id: 6 },
        activeLeafId: 6,
      },
    ];
    render(
      <TabBar
        tabs={two}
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
      />,
    );
    const [active, other] = screen
      .getAllByRole("button", { name: "Close tab" })
      .map((b) => (b.getAttribute("class") ?? "").split(/\s+/));
    expect({
      activeHidden: active.includes("opacity-0"),
      otherHidden: other.includes("opacity-0"),
      otherOnFocus: other.includes("group-focus-within:opacity-100"),
    }).toEqual({ activeHidden: false, otherHidden: true, otherOnFocus: true });
  });
});

describe("TabBar new-tab button", () => {
  it("desktop_build_narrow_header_keeps_the_button_after_the_tabs", () => {
    bar(true);
    const plus = screen.getByTitle("New tab");
    const strip = screen.getByRole("group", { name: "Open tabs" });
    expect(strip.closest(".overflow-x-auto")?.contains(plus)).toBe(true);
  });

  it("compact_new_tab_button_stays_outside_the_scrolling_strip", () => {
    phoneBuild();
    bar(true);
    const plus = screen.getByTitle("New tab");
    const strip = screen.getByRole("group", { name: "Open tabs" });
    const scroller = strip.closest(".overflow-x-auto");
    expect(scroller).not.toBeNull();
    expect(scroller?.contains(plus)).toBe(false);
  });

  // An icon-only button: a title is only a hover tip, and VoiceOver on a
  // phone does not always read it, so the name is its own label.
  it("new_tab_button_has_an_accessible_name_of_its_own", () => {
    for (const phone of [false, true]) {
      if (phone) phoneBuild();
      bar(phone);
      const plus = screen.getByRole("button", { name: "New tab" });
      expect(plus.getAttribute("aria-label")).toBe("New tab");
      expect(plus.getAttribute("aria-haspopup")).toBe("menu");
      cleanup();
    }
  });

  // A click that comes with no pointer press, as WebDriver and a screen
  // reader's press send it, opens the menu too; a pointer's press then its
  // click open it once, never open and shut.
  it("new_tab_menu_opens_on_a_click_alone_and_once_on_a_press_and_click", async () => {
    const opened = async (press: boolean) => {
      bar(false);
      const plus = screen.getByRole("button", { name: "New tab" });
      if (press) {
        fireEvent.pointerDown(plus, { button: 0, ctrlKey: false });
        fireEvent.mouseDown(plus, { button: 0 });
        fireEvent.pointerUp(plus, { button: 0 });
        fireEvent.mouseUp(plus, { button: 0 });
      }
      fireEvent.click(plus);
      await act(async () => {});
      const open = screen.queryByRole("menu") !== null;
      cleanup();
      return open;
    };
    expect({
      clickAlone: await opened(false),
      pressed: await opened(true),
    }).toEqual({ clickAlone: true, pressed: true });
  });

  it("desktop_new_tab_button_keeps_its_place_after_the_tabs", () => {
    bar(false);
    const plus = screen.getByTitle("New tab");
    const strip = screen.getByRole("group", { name: "Open tabs" });
    expect(strip.closest(".overflow-x-auto")?.contains(plus)).toBe(true);
  });
});
