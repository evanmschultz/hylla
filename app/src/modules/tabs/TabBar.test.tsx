// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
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

// DL-599: a terminal's or an editor's own size reaches its tab too, so the
// tab is drawn from the same base as what it shows.
describe("TabBar tabs take their view's own text size", () => {
  it("a terminal tab is the terminal's, an editor's the editor's, and others neither", () => {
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
      "terminal",
      "editor",
      null,
    ]);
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

  it("desktop_new_tab_button_keeps_its_place_after_the_tabs", () => {
    bar(false);
    const plus = screen.getByTitle("New tab");
    const strip = screen.getByRole("group", { name: "Open tabs" });
    expect(strip.closest(".overflow-x-auto")?.contains(plus)).toBe(true);
  });
});
