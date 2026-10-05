// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SearchInlineHandle } from "./SearchInline";

// `Header` pulls in the terminal module, which registers a Tauri event listener
// at IMPORT time. Hoisted so the shell exists before that import runs.
vi.hoisted(() => {
  (globalThis as Record<string, unknown>).__TAURI_INTERNALS__ = {
    transformCallback: (cb: unknown) => cb,
    invoke: async () => null,
    metadata: {
      currentWindow: { label: "main" },
      currentWebview: { windowLabel: "main", label: "main" },
    },
  };
  (globalThis as Record<string, unknown>).__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener: () => {},
  };
  (globalThis as Record<string, unknown>).ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
  // jsdom ships no scrollIntoView; the desktop tab strip reveals its active tab.
  Element.prototype.scrollIntoView = () => {};
});

const { Header } = await import("./Header");

afterEach(cleanup);

const tabs = [
  {
    id: 1,
    kind: "terminal" as const,
    spaceId: "s",
    title: "zsh",
    customTitle: "zsh",
    paneTree: { kind: "leaf" as const, id: 11 },
    activeLeafId: 11,
  },
  {
    id: 2,
    kind: "terminal" as const,
    spaceId: "s",
    title: "desktop 4",
    customTitle: "desktop 4",
    paneTree: { kind: "leaf" as const, id: 12 },
    activeLeafId: 12,
  },
];

const props = () => ({
  tabs,
  activeId: 2,
  onSelect: vi.fn(),
  onNew: vi.fn(),
  onNewBlock: vi.fn(),
  onNewPrivate: vi.fn(),
  onNewPreview: vi.fn(),
  onNewEditor: vi.fn(),
  onNewGitGraph: vi.fn(),
  onClose: vi.fn(),
  onPin: vi.fn(),
  onRename: vi.fn(),
  onReorder: vi.fn(),
  onToggleSidebar: vi.fn(),
  onOpenCommandPalette: vi.fn(),
  onOpenGraph: vi.fn(),
  onActivateAgent: vi.fn(),
  onActivateLocalAgent: vi.fn(),
  onOpenSettings: vi.fn(),
  onOpenSpaces: vi.fn(),
  spaceSwitcher: () => <div data-testid="space-switcher" />,
  searchTarget: null as never,
  searchRef: createRef<SearchInlineHandle>(),
});

describe("the phone header is not the desktop header", () => {
  it("names the open tab and drops the desktop-only chrome", () => {
    render(<Header {...props()} touch />);

    // Where you are, in words, not a strip of tabs to squint at.
    expect(screen.getByRole("button", { name: "Tabs (2)" }).textContent).toBe(
      "desktop 4",
    );
    // The space switcher and the tab strip's own new-tab control are desktop.
    expect(screen.queryByTestId("space-switcher")).toBeNull();
    expect(screen.queryByRole("button", { name: "Open the graph" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Settings" })).toBeNull();
  });

  // The tab bar at the bottom is the one way to the sidebar and the graph; an
  // icon-only sidebar button up here was the second, odd route to it.
  it("carries no sidebar or graph route; More carries the rest, labelled", () => {
    const p = props();
    render(<Header {...p} touch />);

    expect(screen.queryByRole("button", { name: "Menu" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "More" }));
    expect(screen.queryByRole("button", { name: "Open the graph" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Commands" }));
    expect(p.onOpenCommandPalette).toHaveBeenCalledTimes(1);
    expect(p.onToggleSidebar).not.toHaveBeenCalled();
  });

  // The phone's strip under the screen holds no Status button: on the board
  // it was a whole row for one icon. Status is a word in More, on every
  // screen, and opens what the button did.
  it("More holds Status, which opens the status details", async () => {
    render(
      <Header
        {...props()}
        touch
        status={<p data-testid="status-details">Nothing to report</p>}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    fireEvent.click(screen.getByRole("button", { name: "Status" }));
    // Once More has handed focus back, which Radix does a task later.
    const sheet = await screen.findByRole("dialog", { name: "Status" });
    expect(sheet.contains(screen.getByTestId("status-details"))).toBe(true);
    expect(screen.queryByRole("dialog", { name: "More" })).toBeNull();
  });

  it("More holds no Status where the app gives none", () => {
    render(<Header {...props()} touch />);
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    expect(screen.queryByRole("button", { name: "Status" })).toBeNull();
  });

  // A fixed 192 px field overran the row at 150% zoom (268 CSS px wide) and
  // pushed More off the screen; the tab name steps aside instead.
  it("an open search takes the tab name's room, never a fixed width", () => {
    const p = props();
    const { container } = render(<Header {...p} touch />);
    fireEvent.click(screen.getByRole("button", { name: /^Search/ }));

    const field = container.querySelector("input");
    expect(field).not.toBeNull();
    const box = field?.closest(".relative.h-7") as HTMLElement;
    expect(box.className).toMatch(/\bflex-1\b/);
    expect(box.style.width).toBe("");
    expect(
      screen.getByRole("button", { name: "Tabs (2)", hidden: true }).className,
    ).toMatch(/(^|\s)hidden(\s|$)/);
    // What the row must keep reachable while typing.
    expect(screen.getByRole("button", { name: "More" })).toBeTruthy();
  });

  // A phone has no Ctrl key: a name that sends a reader looking for one is noise.
  it("names search without a key, on the button and in the field", () => {
    const { container } = render(<Header {...props()} touch />);
    const button = screen.getByRole("button", { name: "Search" });
    fireEvent.click(button);
    expect(container.querySelector("input")?.placeholder).toBe("Search");
  });

  it("the desktop search keeps its key in its name", () => {
    render(<Header {...props()} />);
    expect(document.querySelector("input")?.placeholder).toMatch(
      /^Search \(.+F\)$/,
    );
  });

  it("the desktop header keeps its own chrome", () => {
    const p = props();
    render(<Header {...p} />);

    expect(screen.getByTestId("space-switcher")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Open the graph" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "More" })).toBeNull();
  });
});

/** Reads the one size that keeps 44 pt on the glass at every page zoom. */
const touchSized = (el: Element) =>
  (el.getAttribute("class") ?? "")
    .split(/\s+/)
    .some((c) => /^(?:min-)?(?:h|size)-\(--touch-target\)$/.test(c));

describe("the notification bell", () => {
  it("is a finger's size in the phone header", () => {
    render(<Header {...props()} touch />);
    const bell = screen.getByRole("button", { name: "Agent notifications" });
    expect(touchSized(bell)).toBe(true);
  });

  it("keeps the desktop's size where a pointer uses it", () => {
    render(<Header {...props()} />);
    const bell = screen.getByRole("button", { name: "Agent notifications" });
    expect(touchSized(bell)).toBe(false);
  });
});
